//! Inspección y extracción segura de archivos comprimidos (ADR 0024, A4 y M14).
//!
//! Protege tanto a Branches como al Escritorio frente a:
//! - ataques de 2 entradas con enlaces simbólicos (Zip Slip / Tar Slip / 7z);
//! - enlaces simbólicos encadenados colgantes y archivos especiales (FIFO, dispositivos);
//! - nombres de entrada con bytes de control PTY (`\x15`, `\x1b`, `\r`, `\n`);
//! - bombas de descompresión (límite de entradas, suma sin desbordamiento y espacio libre);
//! - carpetas temporales predecibles (`create_staging_dir`, `0700` aleatorio).
//!
//! Tanto la inspección previa como la extracción se lanzan dentro de [`crate::sandbox`] (`bwrap`),
//! montando en lectura solo el archivo comprimido y en escritura únicamente el directorio staging.

use crate::sandbox::{self, DecoderLimits};
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileTypeExt;
use std::path::Path;
use std::process::Command;

/// Tope máximo de entradas por archivo comprimido para frenar bombas de inodos.
pub const MAX_ARCHIVE_ENTRIES: usize = 20_000;

/// Margen mínimo de espacio libre a conservar en el sistema de archivos destino (512 MiB).
pub const MIN_FREE_SPACE_MARGIN_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    SevenZip,
    Tar,
}

impl ArchiveKind {
    pub fn from_path(path: &Path) -> Self {
        let lower = path.to_string_lossy().to_ascii_lowercase();
        if lower.ends_with(".zip") {
            Self::Zip
        } else if lower.ends_with(".7z") {
            Self::SevenZip
        } else {
            Self::Tar
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveSummary {
    pub entry_count: usize,
    pub total_uncompressed_bytes: u64,
    pub max_allowed_bytes: Option<u64>,
}

/// Valida que una ruta declarada dentro de un archivo comprimido sea relativa, sin traversal,
/// sin barras invertidas y sin caracteres de control (`< 0x20`, `0x7f` o `\0`).
pub fn is_safe_archive_entry_path(raw: &str) -> bool {
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        return false;
    }
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return false;
    }
    if raw.contains('\\') {
        return false;
    }
    let p = Path::new(raw);
    if p.is_absolute() {
        return false;
    }
    for comp in p.components() {
        if matches!(
            comp,
            std::path::Component::RootDir
                | std::path::Component::ParentDir
                | std::path::Component::Prefix(_)
        ) {
            return false;
        }
    }
    true
}

/// Espacio disponible para el usuario actual en la partición de `dir` (`statvfs`).
pub fn available_disk_bytes(dir: &Path) -> Option<u64> {
    let c_path = CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return None;
    }
    (stat.f_bavail as u64).checked_mul(stat.f_frsize as u64)
}

fn is_forbidden_unix_mode_char(first: char) -> bool {
    matches!(first, 'l' | 'h' | 'c' | 'b' | 'p' | 's')
}

/// Parsea la salida de `unzip -Z -T -- <archivo>` validando cada entrada.
pub fn parse_zipinfo_output(stdout: &str) -> Result<(usize, u64), String> {
    let mut count = 0usize;
    let mut total_bytes = 0u64;

    for line in stdout.lines() {
        if line.is_empty()
            || line.starts_with("Archive:")
            || line.starts_with("Zip file size:")
            || line.starts_with("Empty zipfile")
        {
            continue;
        }
        // Línea final de resumen: «2 files, 14 bytes uncompressed, ...»
        if (line.contains(" files, ") || line.contains(" file, "))
            && line.contains(" uncompressed")
            && line.as_bytes()[0].is_ascii_digit()
        {
            continue;
        }

        // Formato de `unzip -Z -T`:
        // <mode> <ver> <os> <size> <flags> <method> <YYYYMMDD.HHMMSS> <filename...>
        let mut rest = line;
        let mut fields = [""; 7];
        let mut parsed_ok = true;
        for slot in &mut fields {
            rest = rest.trim_start_matches(' ');
            let Some(pos) = rest.find(' ') else {
                parsed_ok = false;
                break;
            };
            *slot = &rest[..pos];
            rest = &rest[pos + 1..];
        }
        if !parsed_ok || rest.is_empty() {
            continue;
        }
        let mode = fields[0];
        let size_str = fields[3];
        let name = rest;

        if let Some(first) = mode.chars().next() {
            if is_forbidden_unix_mode_char(first) {
                return Err(format!(
                    "Entrada rechazada (enlace o archivo especial en ZIP): {name}"
                ));
            }
        }
        if !is_safe_archive_entry_path(name) {
            return Err(format!("Ruta insegura dentro del ZIP: {name}"));
        }
        let size: u64 = size_str
            .parse()
            .map_err(|_| format!("Tamaño inválido en ZIP para «{name}»: {size_str}"))?;
        count += 1;
        if count > MAX_ARCHIVE_ENTRIES {
            return Err(format!(
                "El archivo comprimido supera el límite de {MAX_ARCHIVE_ENTRIES} entradas"
            ));
        }
        total_bytes = total_bytes
            .checked_add(size)
            .ok_or_else(|| "Tamaño descomprimido desbordado en ZIP".to_string())?;
    }

    Ok((count, total_bytes))
}

/// Parsea la salida de `tar --force-local -tvf <archivo>` validando cada entrada.
pub fn parse_tar_tvf_output(stdout: &str) -> Result<(usize, u64), String> {
    let mut count = 0usize;
    let mut total_bytes = 0u64;

    for line in stdout.lines() {
        if line.is_empty() {
            continue;
        }
        // Formato GNU tar `-tvf`:
        // <mode> <owner/group> <size> <YYYY-MM-DD> <HH:MM> <name...>
        let mut rest = line;
        let mut fields = [""; 5];
        let mut parsed_ok = true;
        for slot in &mut fields {
            rest = rest.trim_start_matches(' ');
            let Some(pos) = rest.find(' ') else {
                parsed_ok = false;
                break;
            };
            *slot = &rest[..pos];
            rest = &rest[pos + 1..];
        }
        if !parsed_ok || rest.is_empty() {
            return Err(format!("Línea de listado TAR no reconocida: {line}"));
        }
        let mode = fields[0];
        let size_str = fields[2];
        let name = rest;

        if let Some(first) = mode.chars().next() {
            if is_forbidden_unix_mode_char(first) {
                return Err(format!(
                    "Entrada rechazada (enlace o archivo especial en TAR): {name}"
                ));
            }
        }
        if !is_safe_archive_entry_path(name) {
            return Err(format!("Ruta insegura dentro del TAR: {name}"));
        }
        let size: u64 = size_str
            .parse()
            .map_err(|_| format!("Tamaño inválido en TAR para «{name}»: {size_str}"))?;
        count += 1;
        if count > MAX_ARCHIVE_ENTRIES {
            return Err(format!(
                "El archivo comprimido supera el límite de {MAX_ARCHIVE_ENTRIES} entradas"
            ));
        }
        total_bytes = total_bytes
            .checked_add(size)
            .ok_or_else(|| "Tamaño descomprimido desbordado en TAR".to_string())?;
    }

    Ok((count, total_bytes))
}

/// Parsea la salida de `7z l -slt -- <archivo>` validando rutas, enlaces y tamaños.
pub fn parse_7z_slt_output(stdout: &str) -> Result<(usize, u64), String> {
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    let mut seen_sep = false;

    let mut cur_path: Option<String> = None;
    let mut cur_size: u64 = 0;
    let mut cur_is_link = false;

    let flush = |cur_path: &mut Option<String>,
                 cur_size: &mut u64,
                 cur_is_link: &mut bool,
                 count: &mut usize,
                 total_bytes: &mut u64|
     -> Result<(), String> {
        let Some(path) = cur_path.take() else {
            return Ok(());
        };
        let is_link = *cur_is_link;
        let size = *cur_size;
        *cur_size = 0;
        *cur_is_link = false;

        if is_link {
            return Err(format!(
                "Entrada rechazada (enlace o archivo especial en 7z): {path}"
            ));
        }
        if !is_safe_archive_entry_path(&path) {
            return Err(format!("Ruta insegura dentro del 7z: {path}"));
        }
        *count += 1;
        if *count > MAX_ARCHIVE_ENTRIES {
            return Err(format!(
                "El archivo comprimido supera el límite de {MAX_ARCHIVE_ENTRIES} entradas"
            ));
        }
        *total_bytes = total_bytes
            .checked_add(size)
            .ok_or_else(|| "Tamaño descomprimido desbordado en 7z".to_string())?;
        Ok(())
    };

    for line in stdout.lines() {
        if !seen_sep {
            if line.trim() == "----------" {
                seen_sep = true;
            }
            continue;
        }
        if line.trim().is_empty() {
            flush(
                &mut cur_path,
                &mut cur_size,
                &mut cur_is_link,
                &mut count,
                &mut total_bytes,
            )?;
            continue;
        }
        if let Some(p) = line.strip_prefix("Path = ") {
            // Si el formato no separó bloques por línea vacía, volcamos el anterior.
            if cur_path.is_some() {
                flush(
                    &mut cur_path,
                    &mut cur_size,
                    &mut cur_is_link,
                    &mut count,
                    &mut total_bytes,
                )?;
            }
            cur_path = Some(p.to_string());
        } else if let Some(s) = line.strip_prefix("Size = ") {
            let s = s.trim();
            if !s.is_empty() {
                cur_size = s
                    .parse()
                    .map_err(|_| format!("Tamaño inválido en 7z: {s}"))?;
            }
        } else if let Some(v) = line.strip_prefix("Symbolic Link = ") {
            if !v.trim().is_empty() {
                cur_is_link = true;
            }
        } else if let Some(v) = line.strip_prefix("Hard Link = ") {
            if !v.trim().is_empty() {
                cur_is_link = true;
            }
        } else if let Some(attrs) = line.strip_prefix("Attributes = ") {
            for token in attrs.split_whitespace() {
                if token.len() == 10 {
                    if let Some(first) = token.chars().next() {
                        if is_forbidden_unix_mode_char(first) {
                            cur_is_link = true;
                        }
                    }
                } else if token.chars().all(|c| c.is_ascii_uppercase() || c == '_')
                    && token.contains('L')
                {
                    // Atributo Windows/7z REPARSE_POINT / Symlink ('L')
                    cur_is_link = true;
                }
            }
        }
    }
    flush(
        &mut cur_path,
        &mut cur_size,
        &mut cur_is_link,
        &mut count,
        &mut total_bytes,
    )?;

    Ok((count, total_bytes))
}

/// Inspecciona el archivo comprimido dentro de `bwrap` antes de extraerlo, rechazando rutas
/// inseguras, enlaces simbólicos/duros, archivos especiales y bombas de descompresión.
pub fn inspect_archive_before_extract(
    archive: &Path,
    dest_dir: &Path,
) -> Result<ArchiveSummary, String> {
    let kind = ArchiveKind::from_path(archive);
    let out = match kind {
        ArchiveKind::Zip => sandbox::decoder_command("unzip", archive, None, DecoderLimits::ONE_SHOT)
            .args(["-Z", "-T", "--"])
            .arg(archive)
            .output()
            .map_err(|e| format!("No se pudo inspeccionar el archivo ZIP: {e}"))?,
        ArchiveKind::SevenZip => {
            sandbox::decoder_command("7z", archive, None, DecoderLimits::ONE_SHOT)
                .args(["l", "-slt", "--"])
                .arg(archive)
                .output()
                .map_err(|e| format!("No se pudo inspeccionar el archivo 7z: {e}"))?
        }
        ArchiveKind::Tar => sandbox::decoder_command("tar", archive, None, DecoderLimits::ONE_SHOT)
            .args(["--force-local", "-tvf"])
            .arg(archive)
            .output()
            .map_err(|e| format!("No se pudo inspeccionar el archivo TAR: {e}"))?,
    };
    if !out.status.success() {
        return Err("No se pudo validar el contenido del archivo comprimido".to_string());
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let (entry_count, total_uncompressed_bytes) = match kind {
        ArchiveKind::Zip => parse_zipinfo_output(&stdout)?,
        ArchiveKind::SevenZip => parse_7z_slt_output(&stdout)?,
        ArchiveKind::Tar => parse_tar_tvf_output(&stdout)?,
    };

    let max_allowed_bytes = available_disk_bytes(dest_dir)
        .map(|avail| avail.saturating_sub(MIN_FREE_SPACE_MARGIN_BYTES));
    if let Some(budget) = max_allowed_bytes {
        if total_uncompressed_bytes > budget {
            return Err(format!(
                "El archivo descomprimido ({} MiB) excede el espacio disponible en disco",
                total_uncompressed_bytes / (1024 * 1024)
            ));
        }
    }

    Ok(ArchiveSummary {
        entry_count,
        total_uncompressed_bytes,
        max_allowed_bytes,
    })
}

/// Construye la orden aislada con `bwrap` para extraer `archive` dentro de `staging_dir`.
pub fn build_extract_command(
    archive: &Path,
    staging_dir: &Path,
    max_file_bytes: Option<u64>,
) -> Command {
    let limits = DecoderLimits::for_extract(max_file_bytes);
    match ArchiveKind::from_path(archive) {
        ArchiveKind::Zip => {
            let mut c = sandbox::extractor_command("unzip", archive, staging_dir, limits);
            c.arg("-q")
                .arg("-o")
                .arg("-d")
                .arg(staging_dir)
                .arg("--")
                .arg(archive);
            c
        }
        ArchiveKind::SevenZip => {
            let mut c = sandbox::extractor_command("7z", archive, staging_dir, limits);
            c.arg("x")
                .arg("-y")
                .arg("-snl-")
                .arg("-snh-")
                .arg(format!("-o{}", staging_dir.display()))
                .arg("--")
                .arg(archive);
            c
        }
        ArchiveKind::Tar => {
            let mut c = sandbox::extractor_command("tar", archive, staging_dir, limits);
            c.arg("--force-local")
                .arg("--no-same-owner")
                .arg("--no-same-permissions")
                .arg("-xf")
                .arg(archive)
                .arg("-C")
                .arg(staging_dir);
            c
        }
    }
}

/// Comprueba el árbol recién extraído antes de moverlo al destino final:
/// - rechaza cualquier enlace simbólico o archivo especial (FIFO, socket, dispositivo),
///   eliminando tanto symlinks directos como cadenas de symlinks colgantes;
/// - rechaza nombres con caracteres de control;
/// - verifica que el número real de entradas y el tamaño total no excedan los límites.
pub fn verify_extracted_tree_safe(root: &Path, max_total_bytes: Option<u64>) -> Result<(), String> {
    let canonical_root = fs::canonicalize(root)
        .map_err(|e| format!("No se pudo resolver la carpeta temporal de extracción: {e}"))?;
    let mut stack = vec![canonical_root];
    let mut count = 0usize;
    let mut total_bytes = 0u64;

    while let Some(dir) = stack.pop() {
        let rd = fs::read_dir(&dir)
            .map_err(|e| format!("No se pudo inspeccionar el contenido extraído: {e}"))?;
        for entry in rd.flatten() {
            let p = entry.path();
            if entry
                .file_name()
                .as_bytes()
                .iter()
                .any(|&b| b < 0x20 || b == 0x7f)
            {
                return Err(format!(
                    "Nombre de archivo con caracteres de control rechazado: {}",
                    p.display()
                ));
            }
            let meta = fs::symlink_metadata(&p)
                .map_err(|e| format!("No se pudieron leer metadatos de {}: {e}", p.display()))?;
            let ft = meta.file_type();
            if ft.is_symlink() {
                return Err(format!(
                    "Enlace simbólico rechazado dentro del archivo comprimido: {}",
                    p.display()
                ));
            }
            if ft.is_fifo() || ft.is_socket() || ft.is_char_device() || ft.is_block_device() {
                return Err(format!(
                    "Archivo especial rechazado dentro del archivo comprimido: {}",
                    p.display()
                ));
            }
            count += 1;
            if count > MAX_ARCHIVE_ENTRIES {
                return Err(format!(
                    "El contenido extraído supera el límite de {MAX_ARCHIVE_ENTRIES} entradas"
                ));
            }
            if ft.is_file() {
                total_bytes = total_bytes
                    .checked_add(meta.len())
                    .ok_or_else(|| "Tamaño total extraído desbordado".to_string())?;
                if let Some(budget) = max_total_bytes {
                    if total_bytes > budget {
                        return Err("El contenido extraído excede el espacio permitido".to_string());
                    }
                }
            } else if ft.is_dir() {
                stack.push(p);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;

    #[test]
    fn safe_entry_path_blocks_traversal_and_control_bytes() {
        assert!(is_safe_archive_entry_path("proyecto/src/main.rs"));
        assert!(is_safe_archive_entry_path("carpeta con espacios/hola ñ.txt"));
        assert!(!is_safe_archive_entry_path(""));
        assert!(!is_safe_archive_entry_path("/etc/passwd"));
        assert!(!is_safe_archive_entry_path("../.bashrc"));
        assert!(!is_safe_archive_entry_path("a/../../fuera"));
        assert!(!is_safe_archive_entry_path("a\\b.txt"));
        assert!(!is_safe_archive_entry_path("dir/\x15rm -rf ~\r"));
        assert!(!is_safe_archive_entry_path("dir/esc\x1b[201~"));
        assert!(!is_safe_archive_entry_path("dir/nul\0name"));
    }

    #[test]
    fn zipinfo_parser_rejects_symlinks_and_counts_bytes() {
        let ok = "\
Archive:  /tmp/a.zip
Zip file size: 200 bytes, number of entries: 2
-rw-r--r--  2.0 unx       10 b- stor 20261221.105348 dir/my file.txt
-rw-r--r--  2.0 unx       25 b- stor 20261221.105348 readme.md
2 files, 35 bytes uncompressed, 35 bytes compressed:  0.0%
";
        assert_eq!(parse_zipinfo_output(ok), Ok((2, 35)));

        let with_symlink = "\
Archive:  /tmp/evil.zip
Zip file size: 200 bytes, number of entries: 2
lrwxrwxrwx  2.0 unx       11 b- stor 19800101.000000 a
-rw-r--r--  2.0 unx       25 b- stor 20261221.105348 a/payload.desktop
";
        assert!(parse_zipinfo_output(with_symlink).is_err());
    }

    #[test]
    fn tar_parser_rejects_symlinks_and_hardlinks() {
        let ok = "-rw-r--r-- 0/0 42 2026-12-21 10:00 dir/my file.txt\n";
        assert_eq!(parse_tar_tvf_output(ok), Ok((1, 42)));

        let sym = "lrwxrwxrwx 0/0 0 2026-12-21 10:00 a -> /tmp/escape\n";
        assert!(parse_tar_tvf_output(sym).is_err());

        let hard = "hrw-r--r-- 0/0 0 2026-12-21 10:00 b link to /etc/passwd\n";
        assert!(parse_tar_tvf_output(hard).is_err());
    }

    #[test]
    fn sevenz_parser_rejects_symlinks_and_counts_bytes() {
        let ok = "\
----------
Path = carpeta/doc.txt
Size = 120
Attributes = -rw-r--r--

";
        assert_eq!(parse_7z_slt_output(ok), Ok((1, 120)));

        let sym = "\
----------
Path = enlace
Size = 11
Attributes = lrwxrwxrwx

";
        assert!(parse_7z_slt_output(sym).is_err());

        let sym_field = "\
----------
Path = enlace
Size = 0
Symbolic Link = ../fuera

";
        assert!(parse_7z_slt_output(sym_field).is_err());
    }

    #[test]
    fn verify_tree_rejects_chained_dangling_symlinks_and_size_overruns() {
        let root = sandbox::create_staging_dir(&std::env::temp_dir(), "malus_arch_test").unwrap();
        let nested = root.join("a/b/c/d");
        fs::create_dir_all(&nested).unwrap();
        // Cadena de symlinks que engañaba al fallback léxico previo:
        std::os::unix::fs::symlink("../../../..", nested.join("l1")).unwrap();
        std::os::unix::fs::symlink("l1/../../fuera", nested.join("l2")).unwrap();
        assert!(verify_extracted_tree_safe(&root, None).is_err());
        let _ = fs::remove_dir_all(&root);

        let root2 = sandbox::create_staging_dir(&std::env::temp_dir(), "malus_arch_size").unwrap();
        fs::write(root2.join("big.bin"), vec![0u8; 1024]).unwrap();
        assert!(verify_extracted_tree_safe(&root2, Some(512)).is_err());
        assert!(verify_extracted_tree_safe(&root2, Some(2048)).is_ok());
        let _ = fs::remove_dir_all(&root2);
    }

    #[test]
    fn real_two_entry_symlink_zip_is_rejected_and_safe_zip_extracts_in_sandbox() {
        let has_python = Command::new("python3")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        let has_unzip = Command::new("unzip")
            .arg("-v")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !has_python || !has_unzip {
            return;
        }

        let work = sandbox::create_staging_dir(&std::env::temp_dir(), "malus_zip_e2e").unwrap();
        let evil_zip = work.join("evil.zip");
        let good_zip = work.join("good.zip");
        let script = r#"
import sys, zipfile
evil, good = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(evil, "w") as zf:
    info = zipfile.ZipInfo("a")
    info.external_attr = (0o120777 << 16)
    zf.writestr(info, "/tmp")
    zf.writestr("a/payload.txt", "pwned")
with zipfile.ZipFile(good, "w") as zf:
    zf.writestr("sub/hola mundo.txt", "contenido seguro")
"#;
        let st = Command::new("python3")
            .args(["-c", script])
            .arg(&evil_zip)
            .arg(&good_zip)
            .status()
            .unwrap();
        assert!(st.success());

        // 1. El ZIP con ataque de 2 entradas con symlink es rechazado antes de extraer.
        assert!(inspect_archive_before_extract(&evil_zip, &work).is_err());

        // 2. El ZIP benigno pasa la inspección y se extrae dentro de bwrap en staging 0700.
        let summary = inspect_archive_before_extract(&good_zip, &work).unwrap();
        assert_eq!(summary.entry_count, 1);
        let staging = sandbox::create_staging_dir(&work, "stage").unwrap();
        let status = build_extract_command(&good_zip, &staging, summary.max_allowed_bytes)
            .status()
            .unwrap();
        assert!(status.success());
        assert!(verify_extracted_tree_safe(&staging, summary.max_allowed_bytes).is_ok());
        assert_eq!(
            fs::read_to_string(staging.join("sub/hola mundo.txt")).unwrap(),
            "contenido seguro"
        );

        let _ = fs::remove_dir_all(&work);
    }
}

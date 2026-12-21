//! Decodificadores (`ffmpeg`, `ffprobe`, `pdftoppm`) aislados con `bwrap` (ADR 0024, M3).
//!
//! Las miniaturas y la vista rápida procesan archivos descargados o recibidos con solo abrir
//! la carpeta, y estos decodificadores tienen fallos explotables con frecuencia. Dentro del
//! aislamiento el proceso:
//! - no tiene red ni ve otros procesos (`--unshare-all`);
//! - ve `/usr` (y los enlaces `/lib`, `/bin`…) en solo lectura, sin `$HOME` ni `/etc`;
//! - lee solo el archivo de entrada y escribe solo un archivo de salida creado antes;
//! - muere con su padre y tiene límites de memoria y, si se pide, de CPU.
//!
//! Sin `bwrap`, o si no funciona (espacios de nombres de usuario desactivados), se ejecuta
//! sin aislar, con los mismos límites, y se avisa una vez en el registro.

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

const BWRAP: &str = "bwrap";
/// Límite de tamaño del `/tmp` aislado dentro de `bwrap` (128 MiB).
const SANDBOX_TMPFS_BYTES: &str = "134217728";

/// Límites de recursos del decodificador o extractor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecoderLimits {
    /// Segundos de CPU; `None` para la reproducción continua de la vista rápida.
    pub cpu_secs: Option<u64>,
    /// Espacio de direcciones máximo.
    pub memory_bytes: u64,
    /// Tamaño máximo de archivo que puede crear el proceso (`RLIMIT_FSIZE`).
    pub file_size_bytes: Option<u64>,
}

impl DecoderLimits {
    /// Una miniatura, un fotograma o una página.
    pub const ONE_SHOT: Self = Self {
        cpu_secs: Some(30),
        memory_bytes: 4 << 30,
        file_size_bytes: Some(128 << 20),
    };
    /// Vídeo de la vista rápida, que decodifica mientras se reproduce.
    pub const STREAM: Self = Self {
        cpu_secs: None,
        memory_bytes: 4 << 30,
        file_size_bytes: Some(128 << 20),
    };
    /// Extracción de archivos comprimidos en carpeta de staging aislada.
    pub fn for_extract(max_file_bytes: Option<u64>) -> Self {
        Self {
            cpu_secs: Some(120),
            memory_bytes: 2 << 30,
            file_size_bytes: Some(max_file_bytes.unwrap_or(4 << 30).max(16 << 20)),
        }
    }
}

/// Crea una carpeta temporal de staging con nombre aleatorio criptográfico y permisos `0700`
/// dentro de `parent`. Usa `mkdir` atómico (`create`, nunca `create_dir_all`), así que falla
/// si otro usuario hubiera plantado un archivo o enlace simbólico en la ruta.
pub fn create_staging_dir(parent: &Path, prefix: &str) -> io::Result<PathBuf> {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    for _ in 0..8 {
        let mut bytes = [0u8; 16];
        let got_random = fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut bytes))
            .is_ok();
        let suffix = if got_random {
            bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
        } else {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            format!("{}_{nanos:x}_{n:x}", std::process::id())
        };
        let dir = parent.join(format!(".{prefix}_{suffix}"));
        match DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no se pudo crear un directorio temporal único",
    ))
}

/// Crea vacío el archivo de salida del decodificador. `create_new` falla si ya existe
/// (también si es un enlace plantado en `/tmp`), y el aislamiento solo puede escribir en él.
pub fn create_output_file(path: &Path) -> io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map(drop)
}

/// Raíz del sistema que ve el decodificador: `/usr` y lo que en cada distribución cuelga de
/// él (`/lib` es enlace a `usr/lib` en Fedora, Arch y Debian 12; en otras, una carpeta).
fn root_args() -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["--ro-bind".into(), "/usr".into(), "/usr".into()];
    for dir in ["/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32"] {
        match fs::symlink_metadata(dir) {
            Ok(meta) if meta.file_type().is_symlink() => {
                if let Ok(target) = fs::read_link(dir) {
                    args.extend(["--symlink".into(), target.into_os_string(), dir.into()]);
                }
            }
            Ok(meta) if meta.is_dir() => {
                args.extend(["--ro-bind".into(), dir.into(), dir.into()]);
            }
            _ => {}
        }
    }
    // Lo mínimo de /etc para cargar bibliotecas y fuentes; nada de usuarios ni redes.
    for file in [
        "/etc/ld.so.cache",
        "/etc/ld.so.conf",
        "/etc/fonts",
        "/etc/alternatives",
    ] {
        args.extend(["--ro-bind-try".into(), file.into(), file.into()]);
    }
    args
}

/// Argumentos de `bwrap` para ejecutar `program` leyendo `input` y escribiendo `output`.
fn bwrap_args(
    program: &str,
    input: Option<&Path>,
    output: Option<&Path>,
    chdir: &Path,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--clearenv",
        "--setenv",
        "PATH",
        "/usr/bin:/bin",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--size",
        SANDBOX_TMPFS_BYTES,
        "--tmpfs",
        "/tmp",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    args.extend(root_args());
    if let Some(input) = input {
        // La fuente es la ruta real; el destino, la que recibe el decodificador.
        let real = fs::canonicalize(input).unwrap_or_else(|_| input.to_path_buf());
        args.extend(["--ro-bind".into(), real.into_os_string(), input.into()]);
    }
    if let Some(output) = output {
        args.extend(["--bind".into(), output.into(), output.into()]);
    }
    args.extend(["--chdir".into(), chdir.into(), "--".into(), program.into()]);
    args
}

/// `bwrap` está instalado y puede crear un aislamiento (se comprueba una vez).
pub fn sandbox_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let ok = Command::new(BWRAP)
            .args(bwrap_args("true", None, None, Path::new("/")))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            tracing::warn!(
                "bwrap no está disponible: miniaturas, vista rápida y extracción se ejecutan sin aislamiento"
            );
        }
        ok
    })
}

fn apply_limits(cmd: &mut Command, limits: DecoderLimits) {
    // SAFETY: entre fork y exec solo se llama a setrlimit, que es seguro en ese punto.
    unsafe {
        cmd.pre_exec(move || {
            let set = |resource, value: u64| {
                let lim = libc::rlimit {
                    rlim_cur: value as libc::rlim_t,
                    rlim_max: value as libc::rlim_t,
                };
                if libc::setrlimit(resource, &lim) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            };
            set(libc::RLIMIT_AS, limits.memory_bytes)?;
            if let Some(cpu) = limits.cpu_secs {
                set(libc::RLIMIT_CPU, cpu)?;
            }
            if let Some(fsize) = limits.file_size_bytes {
                set(libc::RLIMIT_FSIZE, fsize)?;
            }
            // Un volcado de memoria podría contener el archivo decodificado.
            set(libc::RLIMIT_CORE, 0)?;
            Ok(())
        });
    }
}

/// Orden para ejecutar el decodificador `program` sobre `input`, escribiendo como mucho en
/// `output` (que debe existir: ver [`create_output_file`]). Los argumentos del decodificador
/// se añaden después con `.arg()`/`.args()`, igual que con `Command::new(program)`.
pub fn decoder_command(
    program: &str,
    input: &Path,
    output: Option<&Path>,
    limits: DecoderLimits,
) -> Command {
    let input = absolute(input);
    let output = output.map(absolute);
    let mut cmd = if sandbox_available() {
        let mut cmd = Command::new(BWRAP);
        cmd.args(bwrap_args(
            program,
            Some(&input),
            output.as_deref(),
            Path::new("/"),
        ));
        cmd
    } else {
        Command::new(program)
    };
    apply_limits(&mut cmd, limits);
    cmd
}

/// Orden para ejecutar un extractor (`unzip`, `tar`, `7z`) leyendo únicamente `archive` en solo
/// lectura y escribiendo únicamente dentro de `staging_dir` (creado con [`create_staging_dir`]).
pub fn extractor_command(
    program: &str,
    archive: &Path,
    staging_dir: &Path,
    limits: DecoderLimits,
) -> Command {
    let archive = absolute(archive);
    let staging = absolute(staging_dir);
    let mut cmd = if sandbox_available() {
        let mut cmd = Command::new(BWRAP);
        cmd.args(bwrap_args(program, Some(&archive), Some(&staging), &staging));
        cmd
    } else {
        let mut cmd = Command::new(program);
        cmd.current_dir(&staging);
        cmd
    };
    apply_limits(&mut cmd, limits);
    cmd
}

/// Dimensión máxima (ancho o alto) aceptada al decodificar imágenes no confiables (ADR 0024, M8).
pub const MAX_UNTRUSTED_IMAGE_DIM: i32 = 16_384;
/// Número máximo de píxeles totales aceptados al decodificar imágenes no confiables (64 MP).
pub const MAX_UNTRUSTED_IMAGE_PIXELS: u64 = 64_000_000;
/// Tamaño máximo por defecto de un archivo de imagen no confiable en memoria (32 MiB).
pub const MAX_UNTRUSTED_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

/// Identifica mediante firmas mágicas si `bytes` corresponde a un formato rasterizado seguro
/// (nunca SVG/XML ni archivos comprimidos `.svgz`), impidiendo que `gdk-pixbuf` invoque
/// `librsvg` o cargadores oscuros con contenido no confiable (ADR 0024, M8).
pub fn detect_safe_raster_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 4 {
        return None;
    }
    if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some("image/jpeg");
    }
    if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.starts_with(b"BM") {
        return Some("image/bmp");
    }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return Some("image/tiff");
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if matches!(brand, b"avif" | b"avis") {
            return Some("image/avif");
        }
        if matches!(brand, b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1") {
            return Some("image/heif");
        }
    }
    None
}

/// Modo de ajuste al decodificar miniaturas acotadas de imágenes no confiables.
#[cfg(feature = "gtk-ui")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbnailFit {
    /// Ajusta la imagen dentro de un cuadrado `target_px × target_px` (sin ampliar).
    FitInside,
    /// Escala para que el lado corto sea al menos `target_px` (sin ampliar), útil antes de recortar a cuadrado.
    CoverShortSide,
    /// Mantiene las dimensiones originales sin escalar (solo aplica límites de seguridad).
    Original,
}

/// Decodifica una imagen rasterizada no confiable desde memoria usando `PixbufLoader::with_mime_type`
/// (excluyendo SVG/XML) y acotando dimensiones/píxeles antes de asignar el búfer (ADR 0024, M8).
/// Devuelve `(pixbuf, ancho_original, alto_original)`.
#[cfg(feature = "gtk-ui")]
pub fn decode_untrusted_image_bytes(
    bytes: &[u8],
    target_px: i32,
    fit: ThumbnailFit,
) -> Option<(gtk4::gdk_pixbuf::Pixbuf, i32, i32)> {
    use gtk4::gdk_pixbuf::prelude::PixbufLoaderExt;
    use gtk4::gdk_pixbuf::PixbufLoader;
    use std::cell::Cell;
    use std::rc::Rc;

    if bytes.is_empty() || (bytes.len() as u64) > MAX_UNTRUSTED_IMAGE_BYTES {
        return None;
    }
    let mime = detect_safe_raster_mime(bytes)?;
    let loader = PixbufLoader::with_mime_type(mime).ok()?;
    let original = Rc::new(Cell::new((0i32, 0i32)));
    let rejected = Rc::new(Cell::new(false));
    {
        let original = original.clone();
        let rejected = rejected.clone();
        loader.connect_size_prepared(move |l, w, h| {
            original.set((w, h));
            let pixels = u64::try_from(w)
                .ok()
                .and_then(|wu| u64::try_from(h).ok().and_then(|hu| wu.checked_mul(hu)));
            if w <= 0
                || h <= 0
                || w > MAX_UNTRUSTED_IMAGE_DIM
                || h > MAX_UNTRUSTED_IMAGE_DIM
                || pixels.is_none_or(|p| p > MAX_UNTRUSTED_IMAGE_PIXELS)
            {
                rejected.set(true);
                l.set_size(1, 1);
                return;
            }
            match fit {
                ThumbnailFit::FitInside if target_px > 0 => {
                    let scale = (target_px as f64 / w.max(h) as f64).min(1.0);
                    let nw = ((w as f64 * scale).round() as i32).max(1);
                    let nh = ((h as f64 * scale).round() as i32).max(1);
                    l.set_size(nw, nh);
                }
                ThumbnailFit::CoverShortSide if target_px > 0 => {
                    let scale = (target_px as f64 / w.min(h).max(1) as f64).min(1.0);
                    let nw = ((w as f64 * scale).round() as i32).max(1).min(target_px * 8);
                    let nh = ((h as f64 * scale).round() as i32).max(1).min(target_px * 8);
                    l.set_size(nw, nh);
                }
                _ => {}
            }
        });
    }
    let fed = loader.write(bytes).is_ok();
    let closed = loader.close().is_ok();
    if !(fed && closed) || rejected.get() {
        return None;
    }
    let pixbuf = loader.pixbuf()?;
    let (ow, oh) = original.get();
    if ow <= 0 || oh <= 0 {
        return None;
    }
    Some((pixbuf, ow, oh))
}

/// Lee un archivo regular local con tope estricto de bytes y lo decodifica con
/// [`decode_untrusted_image_bytes`], bloqueando dispositivos especiales (`/dev/zero`, FIFOs) y SVG.
#[cfg(feature = "gtk-ui")]
pub fn decode_untrusted_image_file(
    path: &Path,
    target_px: i32,
    max_file_bytes: u64,
    fit: ThumbnailFit,
) -> Option<(gtk4::gdk_pixbuf::Pixbuf, i32, i32)> {
    let limit = max_file_bytes.min(MAX_UNTRUSTED_IMAGE_BYTES);
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    if (bytes.len() as u64) > limit {
        return None;
    }
    decode_untrusted_image_bytes(&bytes, target_px, fit)
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("malus_sandbox_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn output_file_is_never_reused() {
        let dir = scratch("output");
        let out = dir.join("thumb.png");
        create_output_file(&out).unwrap();
        // Un archivo o un enlace que ya existe no se reutiliza.
        assert!(create_output_file(&out).is_err());
        let planted = dir.join("planted.png");
        std::os::unix::fs::symlink(dir.join("victima"), &planted).unwrap();
        assert!(create_output_file(&planted).is_err());
        assert!(!dir.join("victima").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sandbox_reads_only_input_and_writes_only_output() {
        if !sandbox_available() {
            eprintln!("bwrap no disponible: prueba omitida");
            return;
        }
        let dir = scratch("io");
        let input = dir.join("entrada.mp4");
        let secret = dir.join("secreto.txt");
        let output = dir.join("salida.png");
        fs::write(&input, b"video").unwrap();
        fs::write(&secret, b"no debe verse").unwrap();
        create_output_file(&output).unwrap();

        let script = format!(
            // `touch` puede crear el archivo dentro del aislamiento (bwrap crea en su tmpfs
            // las carpetas de los montajes), pero no debe aparecer en el disco real.
            "cat '{i}' > '{o}'; cat '{s}' 2>/dev/null && exit 3; \
             touch '{d}/nuevo' 2>/dev/null; \
             ls /home/* >/dev/null 2>&1 && exit 5; exit 0",
            i = input.display(),
            o = output.display(),
            s = secret.display(),
            d = dir.display(),
        );
        let status = decoder_command("sh", &input, Some(&output), DecoderLimits::ONE_SHOT)
            .args(["-c", &script])
            .status()
            .unwrap();
        assert_eq!(
            status.code(),
            Some(0),
            "el aislamiento dejó leer o escribir de más"
        );
        assert_eq!(fs::read(&output).unwrap(), b"video");
        assert!(!dir.join("nuevo").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sandbox_has_no_network() {
        if !sandbox_available() {
            eprintln!("bwrap no disponible: prueba omitida");
            return;
        }
        let dir = scratch("net");
        let input = dir.join("entrada");
        fs::write(&input, b"x").unwrap();
        // Solo existe la interfaz de bucle local, sin conexión al exterior.
        let out = decoder_command("sh", &input, None, DecoderLimits::ONE_SHOT)
            .args(["-c", "tail -n +3 /proc/net/dev | cut -d: -f1 | tr -d ' '"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "lo");
        let _ = fs::remove_dir_all(&dir);
    }

    fn tool_available(tool: &str) -> bool {
        Command::new(tool)
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok()
    }

    /// Los decodificadores reales cargan sus bibliotecas y trabajan dentro del aislamiento.
    #[test]
    fn real_decoders_work_inside_sandbox() {
        if !sandbox_available() || !tool_available("ffmpeg") {
            eprintln!("bwrap o ffmpeg no disponibles: prueba omitida");
            return;
        }
        let dir = scratch("real");

        // Vídeo de dos segundos generado sin aislar; miniatura y sondeo aislados.
        let video = dir.join("video.mp4");
        let made = Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x240:rate=10",
                "-t",
                "2",
            ])
            .arg(&video)
            .status()
            .unwrap();
        assert!(made.success());
        let thumb = dir.join("thumb.png");
        create_output_file(&thumb).unwrap();
        let mut input_arg = OsString::from("file:");
        input_arg.push(&video);
        let ok = decoder_command("ffmpeg", &video, Some(&thumb), DecoderLimits::ONE_SHOT)
            .args(["-y", "-loglevel", "error", "-ss", "1", "-i"])
            .arg(&input_arg)
            .args(["-frames:v", "1", "-vf", "scale=128:-1"])
            .arg(&thumb)
            .status()
            .unwrap();
        assert!(ok.success(), "ffmpeg falló dentro del aislamiento");
        assert!(fs::read(&thumb).unwrap().starts_with(b"\x89PNG"));

        let probe = decoder_command("ffprobe", &video, None, DecoderLimits::ONE_SHOT)
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=width,height",
                "-of",
                "csv=p=0:s=x",
            ])
            .arg(&input_arg)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "320x240");

        if !tool_available("pdftoppm") {
            eprintln!("pdftoppm no disponible: parte del PDF omitida");
            let _ = fs::remove_dir_all(&dir);
            return;
        }

        // PDF mínimo de una página.
        let pdf = dir.join("doc.pdf");
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
        ];
        let mut body = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (i, obj) in objects.iter().enumerate() {
            offsets.push(body.len());
            body.push_str(&format!("{} 0 obj\n{obj}\nendobj\n", i + 1));
        }
        let xref = body.len();
        body.push_str(&format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        ));
        for off in offsets {
            body.push_str(&format!("{off:010} 00000 n \n"));
        }
        body.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        ));
        fs::write(&pdf, body).unwrap();
        let prefix = dir.join("page");
        let page = dir.join("page.png");
        create_output_file(&page).unwrap();
        let ok = decoder_command("pdftoppm", &pdf, Some(&page), DecoderLimits::ONE_SHOT)
            .args([
                "-png",
                "-f",
                "1",
                "-l",
                "1",
                "-singlefile",
                "-scale-to",
                "100",
            ])
            .arg(&pdf)
            .arg(&prefix)
            .status()
            .unwrap();
        assert!(ok.success(), "pdftoppm falló dentro del aislamiento");
        assert!(fs::read(&page).unwrap().starts_with(b"\x89PNG"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detect_safe_raster_mime_accepts_rasters_and_rejects_svg_and_xml() {
        assert_eq!(
            detect_safe_raster_mime(b"\x89PNG\r\n\x1a\n\x00\x00"),
            Some("image/png")
        );
        assert_eq!(
            detect_safe_raster_mime(b"\xff\xd8\xff\xe0\x00\x10JFIF"),
            Some("image/jpeg")
        );
        assert_eq!(
            detect_safe_raster_mime(b"RIFF\x12\x00\x00\x00WEBP"),
            Some("image/webp")
        );
        assert_eq!(detect_safe_raster_mime(b"GIF89a\x01\x00"), Some("image/gif"));
        assert_eq!(
            detect_safe_raster_mime(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
            None
        );
        assert_eq!(
            detect_safe_raster_mime(b"<?xml version=\"1.0\"?><svg/>"),
            None
        );
        assert_eq!(detect_safe_raster_mime(b"\x1f\x8b\x08\x00svgz"), None);
    }
}

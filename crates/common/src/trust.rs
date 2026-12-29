//! Si un proceso es un componente de Malus: un binario `malus-de-…` instalado junto a este, en la carpeta de la
//! sesión (`MALUS_DE_BIN_DIR`) o en `/usr{,/local}/bin`, y en el mismo espacio de montaje (un aislamiento ve otro
//! `/usr`).

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Prefijo de los binarios de Malus.
const BINARY_PREFIX: &str = "malus-de-";
/// El de la pantalla bloqueada: el único que puede bloquear la sesión y leer lo que se enseña en ella.
pub const SESSION_LOCK_BINARY: &str = "malus-de-session-lock";

/// El binario de Malus que ejecuta `pid`, o `None` si no es un componente de Malus.
pub fn component(pid: i32) -> Option<String> {
    if !same_mount_namespace(pid) {
        return None;
    }
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    binary_name(&exe, &binary_dirs())
}

/// Carpetas desde las que se aceptan binarios de Malus.
fn binary_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        dirs.push(dir);
    }
    // `malus-session` exporta la carpeta de la que lanza todos los componentes.
    let session_dir = std::env::var_os("MALUS_DE_BIN_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute());
    let fixed = ["/usr/local/bin", "/usr/bin"].map(PathBuf::from);
    dirs.extend(session_dir.into_iter().chain(fixed));
    // `/proc/<pid>/exe` da la ruta real: se compara con las carpetas ya resueltas
    // (en Fedora Atomic, p. ej., `/home` es un enlace a `/var/home`).
    let mut resolved: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
        if !resolved.contains(&dir) {
            resolved.push(dir);
        }
    }
    resolved
}

/// Nombre del binario de Malus que es `exe`, si está en una de `dirs`.
/// `exe` es la lectura de `/proc/<pid>/exe`: un binario reemplazado mientras corría
/// lleva el sufijo ` (deleted)`, y se acepta porque su ruta era de confianza.
fn binary_name(exe: &Path, dirs: &[PathBuf]) -> Option<String> {
    let raw = exe.to_str()?;
    let exe = Path::new(raw.strip_suffix(" (deleted)").unwrap_or(raw));
    let name = exe.file_name()?.to_str()?;
    if !name.starts_with(BINARY_PREFIX) {
        return None;
    }
    let parent = exe.parent()?;
    dirs.iter()
        .any(|dir| dir == parent)
        .then(|| name.to_string())
}

/// El proceso `pid` comparte espacio de montaje con este. Dentro de un
/// aislamiento las rutas como `/usr/bin/…` son las de otro sistema de archivos.
fn same_mount_namespace(pid: i32) -> bool {
    let ours = std::fs::metadata("/proc/self/ns/mnt");
    let theirs = std::fs::metadata(format!("/proc/{pid}/ns/mnt"));
    match (ours, theirs) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malus_binaries_only_from_trusted_dirs() {
        let dirs = vec![
            PathBuf::from("/home/u/malus-de/target/release"),
            PathBuf::from("/usr/local/bin"),
        ];
        let name = |p: &str| binary_name(Path::new(p), &dirs);

        assert_eq!(name("/usr/local/bin/malus-de-session-lock").as_deref(), Some("malus-de-session-lock"));
        assert_eq!(name("/home/u/malus-de/target/release/malus-de-top-bar").as_deref(), Some("malus-de-top-bar"));
        // Reemplazado durante una actualización mientras corría.
        assert_eq!(name("/usr/local/bin/malus-de-dock (deleted)").as_deref(), Some("malus-de-dock"));

        // Mismo nombre en otra carpeta, o binario ajeno en una carpeta de confianza.
        assert_eq!(name("/tmp/malus-de-session-lock"), None);
        assert_eq!(name("/home/u/Descargas/malus-de-top-bar"), None);
        assert_eq!(name("/usr/local/bin/firefox"), None);
        // Una subcarpeta no es la carpeta de confianza.
        assert_eq!(name("/usr/local/bin/x/malus-de-dock"), None);
    }

    #[test]
    fn own_process_shares_mount_namespace() {
        assert!(same_mount_namespace(std::process::id() as i32));
        // Un PID que no existe no cuenta como del mismo espacio.
        assert!(!same_mount_namespace(i32::MAX));
    }
}

//! Qué clientes Wayland pueden usar los protocolos con privilegios (ADR 0024, A2).
//!
//! - **Aislados** (Flatpak u otro motor que use `wp_security_context_v1`): no ven
//!   `wlr-data-control`, `wlr-layer-shell` ni `ext-session-lock`.
//! - **Sin aislar:** como siempre; herramientas como `wl-clipboard` siguen funcionando.
//! - **Componentes de Malus:** las capas con nombre `malus-…` y el bloqueo de sesión solo se
//!   aceptan de un binario `malus-de-…` instalado junto al compositor, en la carpeta de la
//!   sesión (`MALUS_DE_BIN_DIR`) o en `/usr{,/local}/bin`,
//!   y que corre en el mismo espacio de montaje (un aislamiento ve otro `/usr`).

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use smithay::reexports::wayland_server::{Client, DisplayHandle};
use smithay::wayland::security_context::SecurityContext;

use crate::state::ClientState;

/// Prefijo de los nombres de capa que reciben trato especial en el compositor.
pub const MALUS_LAYER_PREFIX: &str = "malus-";
/// Capa de la pantalla de bloqueo.
pub const MALUS_LOCK_NAMESPACE: &str = "malus-lock";
/// Único binario que puede bloquear la sesión o crear la capa `malus-lock`.
pub const SESSION_LOCK_BINARY: &str = "malus-de-session-lock";
/// Prefijo de los binarios de Malus.
const MALUS_BINARY_PREFIX: &str = "malus-de-";

/// Contexto de seguridad del cliente, si entró por el socket de un aislamiento.
pub fn security_context(client: &Client) -> Option<&SecurityContext> {
    client
        .get_data::<ClientState>()
        .and_then(|data| data.security_context.as_ref())
}

/// El cliente viene de un aislamiento (Flatpak).
pub fn is_sandboxed(client: &Client) -> bool {
    security_context(client).is_some()
}

/// Carpetas desde las que se aceptan binarios de Malus.
fn trusted_binary_dirs() -> Vec<PathBuf> {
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

/// Nombre del binario de Malus que es `exe`, si está en una de `trusted_dirs`.
/// `exe` es la lectura de `/proc/<pid>/exe`: un binario reemplazado mientras corría
/// lleva el sufijo ` (deleted)`, y se acepta porque su ruta era de confianza.
pub fn malus_binary_name(exe: &Path, trusted_dirs: &[PathBuf]) -> Option<String> {
    let raw = exe.to_str()?;
    let exe = Path::new(raw.strip_suffix(" (deleted)").unwrap_or(raw));
    let name = exe.file_name()?.to_str()?;
    if !name.starts_with(MALUS_BINARY_PREFIX) {
        return None;
    }
    let parent = exe.parent()?;
    trusted_dirs
        .iter()
        .any(|dir| dir == parent)
        .then(|| name.to_string())
}

/// El proceso `pid` comparte espacio de montaje con el compositor. Dentro de un
/// aislamiento las rutas como `/usr/bin/…` son las de otro sistema de archivos.
fn same_mount_namespace(pid: i32) -> bool {
    let ours = std::fs::metadata("/proc/self/ns/mnt");
    let theirs = std::fs::metadata(format!("/proc/{pid}/ns/mnt"));
    match (ours, theirs) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Binario de Malus que ejecuta el cliente, o `None` si no es un componente de Malus.
pub fn malus_component(display: &DisplayHandle, client: &Client) -> Option<String> {
    if is_sandboxed(client) {
        return None;
    }
    let pid = client.get_credentials(display).ok()?.pid;
    if !same_mount_namespace(pid) {
        return None;
    }
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    malus_binary_name(&exe, &trusted_binary_dirs())
}

/// El cliente puede crear una capa con este nombre. Las que no empiezan por `malus-`
/// son de cualquiera; las de Malus exigen su binario, y `malus-lock` el del bloqueo.
pub fn may_create_layer(display: &DisplayHandle, client: &Client, namespace: &str) -> bool {
    if !namespace.starts_with(MALUS_LAYER_PREFIX) {
        return true;
    }
    match malus_component(display, client) {
        Some(binary) if namespace == MALUS_LOCK_NAMESPACE => binary == SESSION_LOCK_BINARY,
        Some(_) => true,
        None => false,
    }
}

/// El cliente puede bloquear la sesión con `ext-session-lock`.
pub fn may_lock_session(display: &DisplayHandle, client: &Client) -> bool {
    malus_component(display, client).as_deref() == Some(SESSION_LOCK_BINARY)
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
        let name = |p: &str| malus_binary_name(Path::new(p), &dirs);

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

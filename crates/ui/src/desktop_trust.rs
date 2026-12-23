//! Confianza de lanzadores `.desktop` vía atributos GIO (`metadata::trusted`).
//!
//! La lógica pura (`classify_desktop_trust`, `DesktopTrust`, `DESKTOP_TRUSTED_ATTRIBUTE`)
//! vive en [`malus_de_common::apps`]; este módulo aporta la lectura/escritura del atributo
//! `metadata::trusted` mediante `gtk4::gio`.

pub use malus_de_common::apps::{
    classify_desktop_trust, DesktopTrust, DESKTOP_TRUSTED_ATTRIBUTE,
};
use malus_de_common::apps::{application_dirs, parse_desktop_file_any};
use malus_de_common::config::DockAppConfig;
use std::fs;
use std::path::Path;

fn has_trusted_mark(path: &Path) -> bool {
    use gtk4::gio;
    use gtk4::prelude::FileExt;
    gio::File::for_path(path)
        .query_info(
            DESKTOP_TRUSTED_ATTRIBUTE,
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .ok()
        .and_then(|info| info.attribute_string(DESKTOP_TRUSTED_ATTRIBUTE))
        .is_some_and(|value| value == "true")
}

/// Confianza de un lanzador `.desktop` para el usuario actual.
pub fn desktop_entry_trust(path: &Path) -> DesktopTrust {
    let uid = unsafe { libc::geteuid() };
    classify_desktop_trust(path, &application_dirs(), uid, has_trusted_mark(path))
}

/// Marca `path` como de confianza tras confirmarlo el usuario: permiso de ejecución
/// para su dueño y [`DESKTOP_TRUSTED_ATTRIBUTE`] = `true`.
pub fn mark_desktop_entry_trusted(path: &Path) -> Result<(), String> {
    use gtk4::gio;
    use gtk4::prelude::FileExt;
    use std::os::unix::fs::PermissionsExt;

    let real = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let mut perms = fs::metadata(&real).map_err(|e| e.to_string())?.permissions();
    perms.set_mode(perms.mode() | 0o100);
    fs::set_permissions(&real, perms).map_err(|e| e.to_string())?;
    gio::File::for_path(path)
        .set_attribute_string(
            DESKTOP_TRUSTED_ATTRIBUTE,
            "true",
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .map_err(|e| e.to_string())
}

/// Convierte un `.desktop` en entrada del Dock solo si es de confianza (`System` o `Trusted`),
/// para impedir anclar y ejecutar lanzadores descargados sin pasar por A1 (ADR 0024, M5).
pub fn desktop_file_to_dock_app(path: &Path) -> Option<DockAppConfig> {
    if path.extension().and_then(|s| s.to_str()) != Some("desktop") {
        return None;
    }
    if desktop_entry_trust(path) == DesktopTrust::Untrusted {
        tracing::warn!(
            "🔒 [SECURITY] Se bloqueó anclar al Dock un lanzador .desktop sin confianza: {:?}",
            path
        );
        return None;
    }
    parse_desktop_file_any(path).map(|entry| entry.to_dock_app())
}

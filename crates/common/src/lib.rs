//! Biblioteca compartida para Malus DE (`malus-de-common`)
//!
//! Contiene estructuras de configuración serializables, tipos de mensajes IPC
//! para sockets Unix, gestión de temas y configuración de logging estructurado.

pub mod accessibility;
pub mod accounts;
pub mod alert_sound;
pub mod app_audio;
pub mod apps;
pub mod assistant;
pub mod archive;
pub mod audio;
pub mod autostart;
pub mod battery;
pub mod calc;
pub mod canopy;
pub mod clipboard;
#[cfg(feature = "dbus")]
pub mod bluetooth;
#[cfg(feature = "dbus")]
pub mod dbus;
pub mod config;
pub mod controls;
pub mod crash;
pub mod display_layout;
pub mod edid;
pub mod field_css;
pub mod file_chooser;
pub mod focus;
pub mod graft;
pub mod phone;
pub mod spatial;
pub mod sun;
pub mod i18n;
pub mod icc;
pub mod light_sensor;
pub mod icon_tile;
pub mod housekeeping;
pub mod ipc;
pub mod screencast;
pub mod keyboard_layouts;
pub mod link;
pub mod logging;
pub mod login_window;
#[cfg(feature = "dbus")]
pub mod media;
pub mod memory;
pub mod menubar_apps;
pub mod night_shift;
pub mod pam_auth;
pub mod paths;
pub mod sandbox;
pub mod shelf;
pub mod shortcuts;
pub mod screenshot;
pub mod popup_arrow;
pub mod privacy;
pub mod screen_time;
pub mod session_restore;
pub mod software_rendering;
pub mod speech;
pub mod system_proxy;
pub mod usage;
pub mod vpn_prefs;
pub mod theme;
pub mod trust;
pub mod wayland;
pub mod widgets;
#[cfg(feature = "dbus")]
pub mod wifi;

/// Versión actual de Branches (compartida con el cuadro «Acerca de Branches» en la barra superior).
pub const BRANCHES_VERSION: &str = "0.2.0-beta.1";

/// Detecta si el idioma activo de Malus DE corresponde a español (`es`).
pub fn is_spanish_locale() -> bool {
    i18n::current_language() == i18n::Language::Es
}

/// Ruta privada del ancla de arrastre bajo `XDG_RUNTIME_DIR`; nunca usa `/tmp` compartido
/// (ADR 0024, B9).
fn drag_anchor_path() -> Option<std::path::PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)?;
    let uid = unsafe { libc::geteuid() };
    let meta = std::fs::symlink_metadata(&runtime_dir).ok()?;
    if !meta.file_type().is_dir() || meta.uid() != uid {
        return None;
    }
    Some(runtime_dir.join("malus-de-drag-anchor.txt"))
}

/// Guarda temporalmente el punto de agarre del arrastre actual para alinear con precisión
/// sueltas entre procesos (p. ej. Branches <-> Escritorio).
pub fn write_drag_anchor(path: &std::path::Path, offset_x: f64, offset_y: f64) {
    write_drag_anchors(&[(path.to_path_buf(), (offset_x, offset_y))]);
}

/// Guarda temporalmente los puntos de agarre de uno o varios elementos arrastrados simultáneamente,
/// preservando sus desplazamientos relativos entre procesos (Branches <-> Escritorio).
pub fn write_drag_anchors(anchors: &[(std::path::PathBuf, (f64, f64))]) {
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    let Some(candidate) = drag_anchor_path() else {
        return;
    };
    let uid = unsafe { libc::geteuid() };
    if let Ok(meta) = std::fs::symlink_metadata(&candidate) {
        if !meta.file_type().is_file() || meta.uid() != uid {
            return;
        }
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut payload = format!("v2:{}\n", now_ms);
    for (path, (ox, oy)) in anchors {
        payload.push_str(&format!("{},{}\t{}\n", ox, oy, path.to_string_lossy()));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&candidate)
    {
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
        let _ = file.write_all(payload.as_bytes());
    }
}

fn paths_match(stored_path: &str, expected_path: &std::path::Path) -> bool {
    if std::path::Path::new(stored_path) == expected_path {
        return true;
    }
    let can_stored = std::fs::canonicalize(stored_path).ok();
    let can_expected = std::fs::canonicalize(expected_path).ok();
    can_stored.is_some() && can_stored == can_expected
}

/// Lee el punto de agarre compartido si corresponde a `expected_path` y fue registrado recientemente (< 60 s).
pub fn read_drag_anchor(expected_path: &std::path::Path) -> Option<(f64, f64)> {
    use std::os::unix::fs::MetadataExt;
    let candidate = drag_anchor_path()?;
    let uid = unsafe { libc::geteuid() };
    let meta = std::fs::symlink_metadata(&candidate).ok()?;
    if !meta.file_type().is_file() || meta.uid() != uid {
        return None;
    }
    let raw = std::fs::read_to_string(&candidate).ok()?;

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);

    if let Some(rest) = raw.strip_prefix("v2:") {
        let mut lines = rest.lines();
        let ts_ms: u128 = lines.next()?.trim().parse().ok()?;
        if now_ms.saturating_sub(ts_ms) > 60_000 {
            return None;
        }
        for line in lines {
            let (coords_part, stored_path) = line.split_once('\t')?;
            if paths_match(stored_path.trim(), expected_path) {
                let mut xy = coords_part.split(',');
                let ox: f64 = xy.next()?.trim().parse().ok()?;
                let oy: f64 = xy.next()?.trim().parse().ok()?;
                return Some((ox, oy));
            }
        }
        return None;
    }

    let mut lines = raw.splitn(3, '\n');
    let ts_ms: u128 = lines.next()?.trim().parse().ok()?;
    let coords_line = lines.next()?;
    let stored_path = lines.next()?.trim();

    if now_ms.saturating_sub(ts_ms) > 60_000 {
        return None;
    }
    if !paths_match(stored_path, expected_path) {
        return None;
    }

    let mut xy = coords_line.split(',');
    let ox: f64 = xy.next()?.trim().parse().ok()?;
    let oy: f64 = xy.next()?.trim().parse().ok()?;
    Some((ox, oy))
}

/// Formatea la fecha y hora local al estilo macOS (p. ej. `"Jue 5 Nov  00:23"`)
/// directamente en proceso vía `libc::localtime_r` + `libc::strftime`, sin lanzar `date`.
pub fn format_macos_clock_now() -> String {
    let mut now: libc::time_t = 0;
    unsafe {
        libc::time(&mut now);
    }
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&now, &mut tm).is_null() };
    if ok {
        let mut buf = [0u8; 64];
        let fmt = c"%a %-d %b  %H:%M";
        let len = unsafe {
            libc::strftime(
                buf.as_mut_ptr() as *mut libc::c_char,
                buf.len(),
                fmt.as_ptr(),
                &tm,
            )
        };
        if len > 0 {
            let s = String::from_utf8_lossy(&buf[..len]).trim().to_string();
            let mut chars = s.chars();
            if let Some(first) = chars.next() {
                return first.to_uppercase().collect::<String>() + chars.as_str();
            }
        }
        return format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_drag_anchor_roundtrips_single_and_multi_paths() {
        let p1 = std::path::PathBuf::from("/tmp/malus_drag_anchor_test_1.txt");
        let p2 = std::path::PathBuf::from("/tmp/malus_drag_anchor_test_2.txt");
        write_drag_anchors(&[(p1.clone(), (38.0, 44.0)), (p2.clone(), (-78.0, -56.0))]);
        assert_eq!(read_drag_anchor(&p1), Some((38.0, 44.0)));
        assert_eq!(read_drag_anchor(&p2), Some((-78.0, -56.0)));
        assert_eq!(
            read_drag_anchor(std::path::Path::new("/tmp/other_file.txt")),
            None
        );
    }
}

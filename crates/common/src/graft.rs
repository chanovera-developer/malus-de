//! Tipos y validadores compartidos de **Graft** (continuidad entre equipos Malus DE, ADR 0018).
//!
//! Todos los datos recibidos de otro equipo —incluso de un equipo propio emparejado— se tratan
//! como entrada no confiable (ADR 0018 §Riesgos y ADR 0024): se validan esquemas de URL,
//! longitudes, ausencia de bytes de control, tamaño de estado JSON y bloqueo de `.desktop`.

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// Longitud máxima del título visible en la ayuda emergente del Dock.
pub const MAX_GRAFT_TITLE_LEN: usize = 200;
/// Longitud máxima de `app_id` y `activity_type`.
pub const MAX_GRAFT_ID_LEN: usize = 128;
/// Longitud máxima de una URL o ruta portátil.
pub const MAX_GRAFT_TARGET_LEN: usize = 2048;
/// Tamaño máximo serializado de `state` JSON (16 KiB).
pub const MAX_GRAFT_STATE_BYTES: usize = 16 * 1024;
/// Caducidad de una actividad sin cambios (8 minutos, ADR 0018 §5).
pub const GRAFT_ACTIVITY_TTL_SECS: u64 = 8 * 60;
/// Caducidad del Portapapeles Universal (2 minutos, ADR 0018 §7).
pub const GRAFT_CLIPBOARD_TTL_SECS: u64 = 2 * 60;
/// Tamaño máximo de carga automática inmediata del Portapapeles Universal (4 MiB).
pub const MAX_UNIVERSAL_CLIPBOARD_BYTES: usize = 4 * 1024 * 1024;

/// Recurso al que apunta una actividad de Graft.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GraftTarget {
    None,
    Url {
        url: String,
    },
    File {
        /// Ruta portátil: `~/...` si está bajo `$HOME`, o ruta absoluta.
        path: String,
        #[serde(default)]
        size: u64,
        #[serde(default)]
        mtime: u64,
        #[serde(default)]
        is_dir: bool,
    },
}

/// Actividad compartida de la aplicación activa (ADR 0018 §5).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GraftActivity {
    pub activity_type: String,
    pub app_id: String,
    pub title: String,
    pub target: GraftTarget,
    #[serde(default)]
    pub state: serde_json::Value,
    pub updated_at: u64,
}

/// Oferta remota recibida de un equipo perteneciente a «Mis equipos».
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteGraftOffer {
    pub device_fingerprint: String,
    pub device_alias: String,
    pub device_model: String,
    pub device_type: String,
    pub activity: GraftActivity,
}

/// Metadatos de un equipo emparejado en «Mis equipos» (`my_devices.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MyDevice {
    pub fingerprint: String,
    pub alias: String,
    pub device_model: String,
    pub device_type: String,
    /// Segundos UNIX en los que se completó el emparejamiento.
    pub added: i64,
    /// Identificador opcional de grupo (preparado para Fase 6, ADR 0018 §4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
}

/// Convierte una ruta local absoluta bajo `$HOME` a formato portátil `~/...` para poder
/// localizar el mismo archivo/carpeta entre equipos con distinto nombre de usuario.
pub fn to_portable_path(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if path == home {
            return "~".to_string();
        }
        if let Ok(rel) = path.strip_prefix(&home) {
            return format!("~/{}", rel.to_string_lossy());
        }
    }
    path.to_string_lossy().into_owned()
}

/// Resuelve una ruta portátil (`~` o `~/...`) o absoluta, rechazando traversal (`..`) y bytes NUL.
pub fn resolve_portable_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_GRAFT_TARGET_LEN
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return None;
    }
    let expanded = if trimmed == "~" {
        std::env::var_os("HOME").map(PathBuf::from)?
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        let rel = Path::new(rest);
        if rel.is_absolute()
            || rel
                .components()
                .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
        {
            return None;
        }
        std::env::var_os("HOME").map(PathBuf::from)?.join(rel)
    } else {
        let p = PathBuf::from(trimmed);
        if !p.is_absolute()
            || p.components()
                .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_)))
        {
            return None;
        }
        p
    };
    Some(expanded)
}

/// Comprueba si `id` es un identificador seguro (`[A-Za-z0-9._-]`).
pub fn is_valid_graft_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_GRAFT_ID_LEN
        && !id.starts_with('.')
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Valida que una URL de Graft sea estrictamente `http://` o `https://` sin bytes de control
/// ni credenciales incrustadas (`user:pass@`).
pub fn is_valid_graft_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_GRAFT_TARGET_LEN
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return false;
    }
    let rest = if let Some(r) = trimmed.strip_prefix("https://") {
        r
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    !authority.is_empty()
        && !authority.contains('@')
        && !authority.chars().any(char::is_whitespace)
}

/// Comprueba si una ruta apunta a un lanzador `.desktop` (bloqueado en Graft por ADR 0024 A1/M5).
pub fn is_desktop_entry_path(raw: &str) -> bool {
    Path::new(raw)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("desktop"))
}

impl GraftActivity {
    /// Valida estrictamente todos los campos antes de anunciar o aceptar una actividad.
    pub fn validate(&self) -> Result<(), String> {
        if !is_valid_graft_id(&self.activity_type) {
            return Err("activity_type inválido".to_string());
        }
        if !is_valid_graft_id(&self.app_id) {
            return Err("app_id inválido".to_string());
        }
        if self.title.trim().is_empty()
            || self.title.chars().count() > MAX_GRAFT_TITLE_LEN
            || self.title.bytes().any(|b| b < 0x20 || b == 0x7f)
        {
            return Err("title inválido".to_string());
        }
        match &self.target {
            GraftTarget::None => {}
            GraftTarget::Url { url } => {
                if !is_valid_graft_url(url) {
                    return Err("URL de Graft no permitida (solo http/https)".to_string());
                }
            }
            GraftTarget::File { path, .. } => {
                if resolve_portable_path(path).is_none() {
                    return Err("ruta de archivo de Graft inválida".to_string());
                }
                if is_desktop_entry_path(path) {
                    return Err("los lanzadores .desktop no se permiten en Graft".to_string());
                }
            }
        }
        let state_len = serde_json::to_vec(&self.state)
            .map(|v| v.len())
            .unwrap_or(usize::MAX);
        if state_len > MAX_GRAFT_STATE_BYTES {
            return Err("estado JSON de Graft demasiado grande".to_string());
        }
        Ok(())
    }

    /// Devuelve `true` si la actividad aún no superó [`GRAFT_ACTIVITY_TTL_SECS`].
    pub fn is_fresh(&self, now_secs: u64) -> bool {
        now_secs.saturating_sub(self.updated_at) <= GRAFT_ACTIVITY_TTL_SECS
    }
}

/// Publica una actividad de Graft en `org.malus_de.Link` (vía D-Bus de sesión) de forma segura.
/// Pensado para llamarse desde un hilo de fondo en las apps nativas (Branches, Terminal, etc.).
#[cfg(feature = "dbus")]
pub fn publish_activity_blocking(activity: &GraftActivity) -> Result<(), String> {
    activity.validate()?;
    let json = serde_json::to_string(activity).map_err(|e| e.to_string())?;
    let conn = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
    conn.call_method(
        Some("org.malus_de.Link"),
        "/org/malus_de/Link",
        Some("org.malus_de.Link"),
        "PublishGraftActivity",
        &(activity.app_id.as_str(), json.as_str()),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Retira la actividad publicada para `app_id` en `org.malus_de.Link`.
#[cfg(feature = "dbus")]
pub fn clear_activity_blocking(app_id: &str) -> Result<(), String> {
    if !is_valid_graft_id(app_id) {
        return Err("app_id inválido".to_string());
    }
    let conn = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
    conn.call_method(
        Some("org.malus_de.Link"),
        "/org/malus_de/Link",
        Some("org.malus_de.Link"),
        "ClearGraftActivity",
        &(app_id,),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Ruta segura para guardar temporalmente un archivo `--graft` bajo `XDG_RUNTIME_DIR` (`0600`).
pub fn write_graft_handoff_file(activity: &GraftActivity) -> std::io::Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

    let uid = unsafe { libc::geteuid() };
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|d| {
            std::fs::symlink_metadata(d).is_ok_and(|m| m.file_type().is_dir() && m.uid() == uid)
        })
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "XDG_RUNTIME_DIR no disponible",
            )
        })?;
    let dir = base.join("malus-graft");
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = std::fs::symlink_metadata(&dir)?;
            if !meta.file_type().is_dir() || meta.uid() != uid {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "directorio malus-graft no confiable",
                ));
            }
        }
        Err(e) => return Err(e),
    }

    let mut rand_bytes = [0u8; 8];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| {
        use std::io::Read;
        f.read_exact(&mut rand_bytes)
    });
    let suffix: String = rand_bytes.iter().map(|b| format!("{b:02x}")).collect();
    let path = dir.join(format!("handoff-{suffix}.json"));
    let payload = serde_json::to_vec(activity)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    file.write_all(&payload)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_activity(target: GraftTarget) -> GraftActivity {
        GraftActivity {
            activity_type: "malus.branches.folder".to_string(),
            app_id: "dev.malus.Branches".to_string(),
            title: "Documentos".to_string(),
            target,
            state: serde_json::json!({"view_mode": "icons"}),
            updated_at: 1_700_000_000,
        }
    }

    #[test]
    fn validates_urls_paths_and_rejects_unsafe_targets() {
        assert!(sample_activity(GraftTarget::Url {
            url: "https://malus-de.site/docs".into()
        })
        .validate()
        .is_ok());

        assert!(sample_activity(GraftTarget::Url {
            url: "javascript:alert(1)".into()
        })
        .validate()
        .is_err());

        assert!(sample_activity(GraftTarget::Url {
            url: "file:///etc/passwd".into()
        })
        .validate()
        .is_err());

        assert!(sample_activity(GraftTarget::Url {
            url: "https://user:secret@example.com/".into()
        })
        .validate()
        .is_err());

        assert!(sample_activity(GraftTarget::File {
            path: "~/Documentos/notas.md".into(),
            size: 120,
            mtime: 100,
            is_dir: false,
        })
        .validate()
        .is_ok());

        assert!(sample_activity(GraftTarget::File {
            path: "~/../../etc/passwd".into(),
            size: 0,
            mtime: 0,
            is_dir: false,
        })
        .validate()
        .is_err());

        assert!(sample_activity(GraftTarget::File {
            path: "~/Descargas/evil.desktop".into(),
            size: 10,
            mtime: 10,
            is_dir: false,
        })
        .validate()
        .is_err());
    }

    #[test]
    fn rejects_oversized_state_and_bad_ids() {
        let mut a = sample_activity(GraftTarget::None);
        a.state = serde_json::json!({ "blob": "x".repeat(MAX_GRAFT_STATE_BYTES + 100) });
        assert!(a.validate().is_err());

        let mut b = sample_activity(GraftTarget::None);
        b.app_id = "../evil".to_string();
        assert!(b.validate().is_err());
    }
}

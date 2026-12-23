//! Estado de **Graft** (canal privado de actividad y Portapapeles Universal, ADR 0018 Fases 2 y 5).

use malus_de_common::graft::{
    GraftActivity, RemoteGraftOffer, GRAFT_CLIPBOARD_TTL_SECS, MAX_UNIVERSAL_CLIPBOARD_BYTES,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Elemento del Portapapeles Universal almacenado en memoria (caduca a los 2 minutos).
#[derive(Debug, Clone)]
pub struct LocalClipboardPayload {
    pub mime_type: String,
    pub data: Vec<u8>,
    pub sha256: String,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraftClipboardDto {
    pub mime_type: String,
    pub sha256: String,
    pub updated_at: u64,
    pub data_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraftFileRequest {
    pub path: String,
}

pub struct GraftState {
    pub enabled: bool,
    pub universal_clipboard_enabled: bool,
    pub session_locked: bool,
    pub focused_app_id: Option<String>,
    pub local_activities: HashMap<String, GraftActivity>,
    pub local_graft_seq: u64,
    pub remote_offers: HashMap<String, RemoteGraftOffer>,
    pub remote_seen_graft_seq: HashMap<String, u64>,
    pub offer_changed_tx: Option<async_channel::Sender<String>>,
    /// Portapapeles Universal (Fase 5).
    pub local_clipboard: Option<LocalClipboardPayload>,
    pub local_clip_seq: u64,
    pub remote_seen_clip_seq: HashMap<String, u64>,
    pub last_injected_clip: Option<(String, Instant)>,
}

impl Default for GraftState {
    fn default() -> Self {
        let (enabled, universal_clipboard_enabled) = load_graft_prefs_from_general_settings();
        Self {
            enabled,
            universal_clipboard_enabled,
            session_locked: false,
            focused_app_id: None,
            local_activities: HashMap::new(),
            local_graft_seq: 0,
            remote_offers: HashMap::new(),
            remote_seen_graft_seq: HashMap::new(),
            offer_changed_tx: None,
            local_clipboard: None,
            local_clip_seq: 0,
            remote_seen_clip_seq: HashMap::new(),
            last_injected_clip: None,
        }
    }
}

/// Lee `handoff_enabled` y `universal_clipboard_enabled` desde `~/.config/malus-de/general-settings.toml`.
fn load_graft_prefs_from_general_settings() -> (bool, bool) {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return (true, true);
    };
    let path = home.join(".config/malus-de/general-settings.toml");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return (true, true);
    };
    let mut handoff = true;
    let mut clip = true;
    for line in raw.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if key == "handoff_enabled" {
                if val == "true" {
                    handoff = true;
                } else if val == "false" {
                    handoff = false;
                }
            } else if key == "universal_clipboard_enabled" {
                if val == "true" {
                    clip = true;
                } else if val == "false" {
                    clip = false;
                }
            }
        }
    }
    (handoff, clip)
}

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Normaliza un `app_id` de ventana del compositor o `.desktop` para emparejar con actividades.
fn app_id_matches(focused: &str, registered: &str) -> bool {
    let f = focused.trim().to_ascii_lowercase();
    let r = registered.trim().to_ascii_lowercase();
    if f == r {
        return true;
    }
    let f_tail = f.rsplit('.').next().unwrap_or(&f);
    let r_tail = r.rsplit('.').next().unwrap_or(&r);
    !f_tail.is_empty()
        && (f_tail == r_tail
            || f == format!("malus-de-{r_tail}")
            || r == format!("malus-de-{f_tail}"))
}

impl GraftState {
    pub fn publish_local_activity(&mut self, mut activity: GraftActivity) -> Result<bool, String> {
        activity.validate()?;
        if activity.updated_at == 0 {
            activity.updated_at = unix_now_secs();
        }
        let key = activity.app_id.clone();
        self.local_activities.insert(key, activity);
        self.bump_graft_seq();
        Ok(self.enabled && !self.session_locked)
    }

    pub fn clear_local_activity(&mut self, app_id: &str) {
        if self.local_activities.remove(app_id).is_some() {
            self.bump_graft_seq();
        }
    }

    pub fn set_focused_app(&mut self, app_id: Option<String>) -> bool {
        let cleaned = app_id.filter(|s| !s.trim().is_empty());
        if self.focused_app_id == cleaned {
            return false;
        }
        self.focused_app_id = cleaned;
        self.bump_graft_seq();
        true
    }

    pub fn set_session_locked(&mut self, locked: bool) -> bool {
        if self.session_locked == locked {
            return false;
        }
        self.session_locked = locked;
        if locked {
            self.local_clipboard = None;
            self.bump_clip_seq();
        }
        self.bump_graft_seq();
        true
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if !enabled {
            self.remote_offers.clear();
            self.emit_offer_changed();
        }
        self.bump_graft_seq();
    }

    pub fn bump_graft_seq(&mut self) {
        self.local_graft_seq = self.local_graft_seq.wrapping_add(1).max(1);
    }

    pub fn bump_clip_seq(&mut self) {
        self.local_clip_seq = self.local_clip_seq.wrapping_add(1).max(1);
    }

    /// Actividad local actualmente anunciable (solo la de la app con foco, fresca y sin bloqueo).
    pub fn active_local_activity(&self, now_secs: u64) -> Option<&GraftActivity> {
        if !self.enabled || self.session_locked {
            return None;
        }
        if let Some(ref focused) = self.focused_app_id {
            return self
                .local_activities
                .values()
                .find(|act| act.is_fresh(now_secs) && app_id_matches(focused, &act.app_id));
        }
        // Si todavía no llegó ningún `ActiveAppChanged` (p. ej. pruebas sin compositor),
        // devolver la actividad fresca más reciente.
        self.local_activities
            .values()
            .filter(|act| act.is_fresh(now_secs))
            .max_by_key(|act| act.updated_at)
    }

    /// Contador `graft_seq` a publicar en el multicast (nunca el contenido de la actividad).
    pub fn advertised_graft_seq(&self, now_secs: u64) -> Option<u64> {
        if !self.enabled || self.session_locked {
            return None;
        }
        if self.local_graft_seq > 0 {
            // Publicar el contador también cuando se retiró la actividad para que el otro equipo
            // consulte `GET /api/malus/v1/graft/activity` y reciba 204 para ocultar el icono.
            let _ = now_secs;
            Some(self.local_graft_seq)
        } else {
            None
        }
    }

    /// Contador `clip_seq` a publicar en el multicast para el Portapapeles Universal.
    pub fn advertised_clip_seq(&self, now_secs: u64) -> Option<u64> {
        if !self.enabled || !self.universal_clipboard_enabled || self.session_locked {
            return None;
        }
        self.active_local_clipboard(now_secs)
            .map(|_| self.local_clip_seq)
            .filter(|&seq| seq > 0)
    }

    pub fn set_remote_offer(&mut self, device_fp: &str, offer: Option<RemoteGraftOffer>) {
        let changed = match offer {
            Some(o) => {
                let prev = self.remote_offers.insert(device_fp.to_string(), o.clone());
                prev.as_ref() != Some(&o)
            }
            None => self.remote_offers.remove(device_fp).is_some(),
        };
        if changed {
            self.emit_offer_changed();
        }
    }

    pub fn remove_device_state(&mut self, device_fp: &str) {
        self.remote_seen_graft_seq.remove(device_fp);
        self.remote_seen_clip_seq.remove(device_fp);
        if self.remote_offers.remove(device_fp).is_some() {
            self.emit_offer_changed();
        }
    }

    pub fn prune_expired(&mut self, now_secs: u64) {
        let before = self.remote_offers.len();
        self.remote_offers
            .retain(|_, o| o.activity.is_fresh(now_secs));
        if self.remote_offers.len() != before {
            self.emit_offer_changed();
        }
        if let Some(ref clip) = self.local_clipboard {
            if now_secs.saturating_sub(clip.updated_at) > GRAFT_CLIPBOARD_TTL_SECS {
                self.local_clipboard = None;
            }
        }
    }

    pub fn freshest_remote_offer(&mut self, now_secs: u64) -> Option<RemoteGraftOffer> {
        if !self.enabled {
            return None;
        }
        self.prune_expired(now_secs);
        self.remote_offers
            .values()
            .max_by_key(|o| o.activity.updated_at)
            .cloned()
    }

    pub fn emit_offer_changed(&mut self) {
        let now = unix_now_secs();
        self.remote_offers.retain(|_, o| o.activity.is_fresh(now));
        let json = if self.enabled {
            self.remote_offers
                .values()
                .max_by_key(|o| o.activity.updated_at)
                .and_then(|o| serde_json::to_string(o).ok())
                .unwrap_or_default()
        } else {
            String::new()
        };
        if let Some(ref tx) = self.offer_changed_tx {
            let _ = tx.try_send(json);
        }
    }

    /// Publica un contenido del portapapeles local para el Portapapeles Universal (Fase 5).
    /// Rechaza SVG, tamaños > 4 MiB y contenido que acabamos de inyectar desde otro equipo.
    pub fn publish_local_clipboard(
        &mut self,
        mime_type: String,
        data: Vec<u8>,
    ) -> Result<bool, String> {
        if !self.enabled || !self.universal_clipboard_enabled || self.session_locked {
            return Ok(false);
        }
        let mime_lower = mime_type.trim().to_ascii_lowercase();
        if mime_lower.is_empty()
            || mime_lower.len() > 128
            || mime_lower.contains("svg")
            || data.is_empty()
            || data.len() > MAX_UNIVERSAL_CLIPBOARD_BYTES
        {
            return Err("Contenido de portapapeles no elegible para Graft".to_string());
        }
        let digest = sha256_hex(&data);
        if let Some((ref prev_hash, at)) = self.last_injected_clip {
            if prev_hash == &digest && at.elapsed() < Duration::from_secs(15) {
                return Ok(false);
            }
        }
        if self
            .local_clipboard
            .as_ref()
            .is_some_and(|c| c.sha256 == digest && c.mime_type == mime_type)
        {
            return Ok(false);
        }
        self.local_clipboard = Some(LocalClipboardPayload {
            mime_type,
            data,
            sha256: digest,
            updated_at: unix_now_secs(),
        });
        self.bump_clip_seq();
        Ok(true)
    }

    pub fn active_local_clipboard(&self, now_secs: u64) -> Option<&LocalClipboardPayload> {
        if !self.enabled || !self.universal_clipboard_enabled || self.session_locked {
            return None;
        }
        self.local_clipboard
            .as_ref()
            .filter(|c| now_secs.saturating_sub(c.updated_at) <= GRAFT_CLIPBOARD_TTL_SECS)
    }

    pub fn mark_remote_clipboard_injected(&mut self, sha256: String) {
        self.last_injected_clip = Some((sha256, Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use malus_de_common::graft::GraftTarget;

    #[test]
    fn focus_lock_and_expiry_control_active_activity() {
        let mut st = GraftState {
            enabled: true,
            universal_clipboard_enabled: true,
            ..Default::default()
        };
        let now = unix_now_secs();
        st.publish_local_activity(GraftActivity {
            activity_type: "malus.branches.folder".into(),
            app_id: "dev.malus.Branches".into(),
            title: "Proyectos".into(),
            target: GraftTarget::File {
                path: "~/Proyectos".into(),
                size: 0,
                mtime: 0,
                is_dir: true,
            },
            state: serde_json::Value::Null,
            updated_at: now,
        })
        .unwrap();

        st.set_focused_app(Some("dev.malus.Terminal".into()));
        assert!(st.active_local_activity(now).is_none());

        st.set_focused_app(Some("malus-de-branches".into()));
        assert_eq!(
            st.active_local_activity(now).map(|a| a.title.as_str()),
            Some("Proyectos")
        );

        // Al bloquear la sesión, deja de ofrecerse.
        st.set_session_locked(true);
        assert!(st.active_local_activity(now).is_none());
        st.set_session_locked(false);

        // Tras 8 minutos caduca.
        assert!(st.active_local_activity(now + 481).is_none());
    }

    #[test]
    fn universal_clipboard_anti_loop_and_svg_rejection() {
        let mut st = GraftState {
            enabled: true,
            universal_clipboard_enabled: true,
            ..Default::default()
        };
        assert!(st
            .publish_local_clipboard("image/svg+xml".into(), b"<svg/>".to_vec())
            .is_err());

        let data = b"hola desde equipo A".to_vec();
        let hash = sha256_hex(&data);
        st.mark_remote_clipboard_injected(hash);
        // No debe republicar inmediatamente lo que acabamos de inyectar desde otro equipo.
        assert!(!st
            .publish_local_clipboard("text/plain".into(), data)
            .unwrap());

        assert!(st
            .publish_local_clipboard("text/plain".into(), b"nuevo texto".to_vec())
            .unwrap());
        let now = unix_now_secs();
        assert!(st.active_local_clipboard(now).is_some());
        assert!(st.active_local_clipboard(now + 121).is_none());
    }
}

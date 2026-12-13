//! Utilidades compartidas de PipeWire / PulseAudio (`pactl`) para Malus DE.
//!
//! Resuelve el fallo de `pactl --format=json` en locales no ASCII (como `es_MX.UTF-8`
//! en Fedora), donde `pactl` reemplaza descripciones con acentos (p. ej. «Estéreo»)
//! por `"(null)"`, además de centralizar la activación de perfiles A2DP Bluetooth
//! y el enrutamiento inmediato de flujos activos (`sink-inputs`).

use std::collections::HashMap;
use std::process::Command;

/// Crea un `Command::new("pactl")` con `LC_ALL=C` para estabilizar los textos de
/// disponibilidad (`available` / `not available`) independientemente del idioma del sistema.
pub fn pactl_command() -> Command {
    let mut cmd = Command::new("pactl");
    cmd.env("LC_ALL", "C");
    cmd
}

/// Detecta marcadores vacíos o nulos devueltos por `pactl` / PipeWire.
pub fn is_null_placeholder(raw: &str) -> bool {
    let low = raw.trim().to_ascii_lowercase();
    low.is_empty()
        || matches!(
            low.as_str(),
            "null" | "(null)" | "<null>" | "none" | "(none)" | "n/a"
        )
}

/// Detecta nombres de dispositivos virtuales/ficticios (auto_null, dummy, null-sink).
/// Nota: No debe usarse sobre `description` sin antes resolver fallbacks de `properties`,
/// porque `pactl --format=json` puede emitir `"description": "(null)"` para hardware real
/// cuando PipeWire genera textos con acentos.
pub fn is_null_audio_name(raw: &str) -> bool {
    if is_null_placeholder(raw) {
        return true;
    }
    let low = raw.trim().to_ascii_lowercase();
    if low.contains("auto_null")
        || low.contains("null-sink")
        || low.contains("null_sink")
        || low.contains("null-output")
        || low.contains("null_output")
        || low.contains("null output")
        || low.contains("null sink")
        || low.contains("null audio")
        || low.contains("salida nula")
        || low.contains("dummy")
        || low.contains("salida ficticia")
    {
        return true;
    }
    low.split(|c: char| matches!(c, ' ' | '-' | '_' | '.' | '/' | ':' | '(' | ')'))
        .any(|tok| tok == "null")
}

/// Comprueba si la disponibilidad de un puerto `pactl` indica que está desconectado.
/// Soporta tanto inglés (`LC_ALL=C`) como español por robustez.
pub fn is_port_unavailable(avail: &str) -> bool {
    let low = avail.trim().to_ascii_lowercase();
    low == "not available" || low == "no disponible"
}

/// Comprueba si la disponibilidad de un puerto `pactl` indica conexión física confirmada.
pub fn is_port_available(avail: &str) -> bool {
    let low = avail.trim().to_ascii_lowercase();
    low == "available" || low == "disponible"
}

/// Resuelve un nombre legible para un sink/source JSON de `pactl`, recuperándose cuando
/// `pactl --format=json` reemplaza descripciones con acentos (p. ej. «Estéreo») por `"(null)"`.
pub fn resolve_pactl_device_description(item: &serde_json::Value, fallback_name: &str) -> String {
    let valid_str = |v: Option<&serde_json::Value>| -> Option<String> {
        let s = v?.as_str()?.trim();
        if is_null_placeholder(s) {
            None
        } else {
            Some(s.to_string())
        }
    };

    if let Some(desc) = valid_str(item.get("description")) {
        return desc;
    }

    let props = item.get("properties");
    let prop = |key: &str| valid_str(props.and_then(|p| p.get(key)));

    if let Some(node_desc) = prop("node.description") {
        return node_desc;
    }

    let name_low = fallback_name.to_ascii_lowercase();
    let is_bluetooth = name_low.contains("bluez")
        || prop("device.bus")
            .map(|b| b.eq_ignore_ascii_case("bluetooth"))
            .unwrap_or(false)
        || prop("device.api")
            .map(|a| a.to_ascii_lowercase().starts_with("bluez"))
            .unwrap_or(false);

    if is_bluetooth {
        if let Some(alias) = prop("device.alias")
            .or_else(|| prop("device.description"))
            .or_else(|| prop("media.name"))
        {
            return alias;
        }
    }

    let nick = prop("node.nick").or_else(|| prop("alsa.name"));
    let dev_desc = prop("device.description").or_else(|| prop("device.product.name"));
    let active_port = valid_str(item.get("active_port")).unwrap_or_default();
    let is_hdmi = name_low.contains("hdmi")
        || name_low.contains("displayport")
        || active_port.to_ascii_lowercase().contains("hdmi");

    match (nick, dev_desc) {
        (Some(n), Some(d)) => {
            if is_hdmi {
                if n.to_ascii_lowercase().contains("hdmi")
                    || n.to_ascii_lowercase().contains("displayport")
                {
                    n
                } else {
                    format!("{n} (HDMI)")
                }
            } else if n.eq_ignore_ascii_case(&d)
                || d.to_ascii_lowercase().contains(&n.to_ascii_lowercase())
            {
                d
            } else if n.to_ascii_lowercase().contains(&d.to_ascii_lowercase()) {
                n
            } else {
                format!("{d} — {n}")
            }
        }
        (Some(n), None) => {
            if is_hdmi && !n.to_ascii_lowercase().contains("hdmi") {
                format!("{n} (HDMI)")
            } else {
                n
            }
        }
        (None, Some(d)) => {
            if is_hdmi && !d.to_ascii_lowercase().contains("hdmi") {
                format!("{d} (HDMI)")
            } else {
                d
            }
        }
        (None, None) => prop("device.alias")
            .or_else(|| prop("media.name"))
            .unwrap_or_else(|| {
                // Si tanto `description` como las propiedades de hardware están vacías o en `(null)`,
                // conservar el marcador nulo para que el filtro descarte salidas fantasma.
                let raw_desc = item
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if is_null_placeholder(raw_desc) && !raw_desc.trim().is_empty() {
                    raw_desc.trim().to_string()
                } else {
                    fallback_name.to_string()
                }
            }),
    }
}

/// Resuelve una etiqueta legible para un perfil de tarjeta PipeWire cuando `pactl --format=json`
/// devolvió `"(null)"` por contener caracteres no ASCII.
pub fn resolve_pactl_profile_description(profile_name: &str, raw_desc: Option<&str>) -> String {
    if let Some(desc) = raw_desc {
        let trimmed = desc.trim();
        if !is_null_placeholder(trimmed) {
            return trimmed.to_string();
        }
    }
    let es = crate::is_spanish_locale();
    match profile_name {
        "off" => if es { "Apagado" } else { "Off" }.to_string(),
        "pro-audio" => "Pro Audio".to_string(),
        "output:hdmi-stereo" => {
            if es {
                "Estéreo digital (HDMI)"
            } else {
                "Digital Stereo (HDMI)"
            }
            .to_string()
        }
        "output:hdmi-stereo-extra1" => {
            if es {
                "Estéreo digital (HDMI 2)"
            } else {
                "Digital Stereo (HDMI 2)"
            }
            .to_string()
        }
        "output:analog-stereo" => {
            if es {
                "Salida estéreo analógica"
            } else {
                "Analog Stereo Output"
            }
            .to_string()
        }
        "input:analog-stereo" => {
            if es {
                "Entrada estéreo analógica"
            } else {
                "Analog Stereo Input"
            }
            .to_string()
        }
        "output:analog-stereo+input:analog-stereo" => {
            if es {
                "Dúplex estéreo analógico"
            } else {
                "Analog Stereo Duplex"
            }
            .to_string()
        }
        "output:iec958-stereo" => {
            if es {
                "Salida estéreo digital (S/PDIF)"
            } else {
                "Digital Stereo (S/PDIF) Output"
            }
            .to_string()
        }
        "output:iec958-stereo+input:analog-stereo" => {
            if es {
                "Salida digital (S/PDIF) + Entrada analógica"
            } else {
                "Digital Stereo (S/PDIF) + Analog Input"
            }
            .to_string()
        }
        other if other.starts_with("a2dp-sink") => {
            if es {
                format!("Audio de alta fidelidad ({other})")
            } else {
                format!("High Fidelity Playback ({other})")
            }
        }
        other if other.starts_with("headset-head-unit") => {
            if es {
                format!("Manos libres ({other})")
            } else {
                format!("Headset Head Unit ({other})")
            }
        }
        other => other.to_string(),
    }
}

/// Convierte una dirección MAC Bluetooth (`7C:E9:13:75:73:E1`) al sufijo PipeWire (`7C_E9_13_75_73_E1`).
pub fn mac_to_bluez_suffix(mac: &str) -> String {
    mac.trim().to_ascii_uppercase().replace(':', "_")
}

/// Establece el sink predeterminado en PipeWire/PulseAudio y mueve inmediatamente todos
/// los flujos de reproducción activos (`sink-inputs`) hacia ese dispositivo.
pub fn set_default_sink_and_move_streams(sink_name: &str) -> bool {
    if sink_name.is_empty() || sink_name.starts_with('@') {
        return false;
    }
    let ok = pactl_command()
        .args(["set-default-sink", sink_name])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);

    // Mover todos los flujos activos (navegador, VLC, Spotify, etc.) al nuevo dispositivo.
    if let Ok(out) = pactl_command()
        .args(["list", "short", "sink-inputs"])
        .output()
    {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                if let Some(id_str) = line.split_whitespace().next() {
                    if id_str.chars().all(|c| c.is_ascii_digit()) {
                        let _ = pactl_command()
                            .args(["move-sink-input", id_str, sink_name])
                            .status();
                    }
                }
            }
        }
    }

    ok
}

/// Devuelve un mapa `MAC_MAYÚSCULAS -> nombre_sink_pipewire` para todos los dispositivos
/// Bluetooth que actualmente tienen un sink de audio activo (`bluez_output.*`).
pub fn list_active_bluez_sinks() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(out) = pactl_command()
        .args(["--format=json", "list", "sinks"])
        .output()
    else {
        return map;
    };
    if !out.status.success() {
        return map;
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(&raw)
    else {
        return map;
    };

    for item in items {
        let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        if !name.starts_with("bluez_output.") {
            continue;
        }
        let mac = item
            .get("properties")
            .and_then(|p| p.get("api.bluez5.address").or_else(|| p.get("device.string")))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| s.contains(':'))
            .or_else(|| {
                let rest = name.strip_prefix("bluez_output.")?;
                let mac_part = rest.split('.').next()?;
                let candidate = mac_part.replace('_', ":").to_ascii_uppercase();
                if candidate.len() == 17 {
                    Some(candidate)
                } else {
                    None
                }
            });
        if let Some(mac) = mac {
            map.insert(mac, name.to_string());
        }
    }
    map
}

/// Busca el sink activo de PipeWire (`bluez_output.<MAC>*`) para una dirección MAC Bluetooth.
pub fn find_bluez_sink_for_mac(mac: &str) -> Option<String> {
    let normalized = mac.trim().to_ascii_uppercase();
    if normalized.is_empty() {
        return None;
    }
    list_active_bluez_sinks().remove(&normalized)
}

/// Elige el mejor perfil de salida disponible de una tarjeta `bluez_card.*` a partir de su
/// objeto `profiles` en `pactl --format=json list cards`, priorizando A2DP de alta fidelidad
/// (`a2dp-sink*`) sobre HSP/HFP (`headset-head-unit*`).
pub fn select_best_bluez_output_profile(
    profiles: &serde_json::Map<String, serde_json::Value>,
) -> Option<String> {
    let mut best: Option<(i64, String)> = None;
    for (name, val) in profiles {
        if name == "off" {
            continue;
        }
        let available = val
            .get("available")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let sinks = val.get("sinks").and_then(|v| v.as_u64()).unwrap_or(0);
        if !available || sinks == 0 {
            continue;
        }
        let base_priority = val.get("priority").and_then(|v| v.as_i64()).unwrap_or(0);
        let score = if name.starts_with("a2dp-sink") {
            100_000 + base_priority
        } else if name.starts_with("headset-head-unit") {
            10_000 + base_priority
        } else {
            base_priority
        };
        if best.as_ref().is_none_or(|(b_score, _)| score > *b_score) {
            best = Some((score, name.clone()));
        }
    }
    best.map(|(_, name)| name)
}

/// Comprueba si existe una `bluez_card.<MAC>` en PipeWire y, si está apagada (`off`) o sin
/// perfil de salida, la cambia al mejor perfil A2DP disponible.
/// Devuelve `Some(card_name)` si la tarjeta existe y quedó en un perfil con salida activa.
pub fn activate_bluez_card_audio_profile(mac: &str) -> Option<String> {
    let mac_upper = mac.trim().to_ascii_uppercase();
    if mac_upper.is_empty() {
        return None;
    }
    let suffix = mac_to_bluez_suffix(&mac_upper);
    let expected_card = format!("bluez_card.{suffix}");

    let out = pactl_command()
        .args(["--format=json", "list", "cards"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let serde_json::Value::Array(cards) = serde_json::from_str::<serde_json::Value>(&raw).ok()?
    else {
        return None;
    };

    let card = cards.iter().find(|c| {
        let name = c.get("name").and_then(|v| v.as_str()).unwrap_or_default();
        let addr = c
            .get("properties")
            .and_then(|p| p.get("api.bluez5.address").or_else(|| p.get("device.string")))
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        name.eq_ignore_ascii_case(&expected_card) || addr.eq_ignore_ascii_case(&mac_upper)
    })?;

    let card_name = card.get("name").and_then(|v| v.as_str())?.to_string();
    let active_profile = card
        .get("active_profile")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let profiles = card.get("profiles").and_then(|v| v.as_object())?;

    let active_has_sink = !active_profile.is_empty()
        && active_profile != "off"
        && profiles
            .get(active_profile)
            .and_then(|p| p.get("sinks"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
            > 0;

    if active_has_sink {
        return Some(card_name);
    }

    let best_profile = select_best_bluez_output_profile(profiles)?;
    tracing::info!(
        "🎧 [Audio] Activando perfil PipeWire '{}' en tarjeta Bluetooth '{}' (antes '{}')",
        best_profile,
        card_name,
        active_profile
    );
    let ok = pactl_command()
        .args(["set-card-profile", &card_name, &best_profile])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        Some(card_name)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recovers_real_alsa_hdmi_and_spdif_descriptions_when_pactl_emits_null() {
        let hdmi = json!({
            "name": "alsa_output.pci-0000_08_00.1.hdmi-stereo",
            "description": "(null)",
            "active_port": "hdmi-output-0",
            "properties": {
                "node.nick": "Mi Monitor",
                "device.description": "Renoir/Cezanne HDMI/DP Audio Controller"
            }
        });
        assert_eq!(
            resolve_pactl_device_description(&hdmi, "alsa_output.pci-0000_08_00.1.hdmi-stereo"),
            "Mi Monitor (HDMI)"
        );

        let spdif = json!({
            "name": "alsa_output.pci-0000_08_00.6.iec958-stereo",
            "description": "(null)",
            "active_port": "iec958-stereo-output",
            "properties": {
                "node.nick": "ALC897 Digital",
                "device.description": "Ryzen HD Audio Controller"
            }
        });
        assert_eq!(
            resolve_pactl_device_description(&spdif, "alsa_output.pci-0000_08_00.6.iec958-stereo"),
            "Ryzen HD Audio Controller — ALC897 Digital"
        );
    }

    #[test]
    fn selects_a2dp_profile_over_headset_hfp() {
        let profiles = json!({
            "off": { "sinks": 0, "priority": 0, "available": true },
            "headset-head-unit": { "sinks": 1, "priority": 6, "available": true },
            "a2dp-sink-sbc": { "sinks": 1, "priority": 132, "available": true },
            "a2dp-sink": { "sinks": 1, "priority": 133, "available": true }
        });
        let best = select_best_bluez_output_profile(profiles.as_object().unwrap());
        assert_eq!(best.as_deref(), Some("a2dp-sink"));
    }

    #[test]
    fn recognizes_spanish_and_english_port_availability() {
        assert!(is_port_unavailable("not available"));
        assert!(is_port_unavailable("no disponible"));
        assert!(is_port_available("available"));
        assert!(is_port_available("disponible"));
        assert!(!is_port_available("disponibilidad desconocida"));
    }
}

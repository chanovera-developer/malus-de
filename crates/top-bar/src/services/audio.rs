use std::collections::HashMap;
use std::process::Command;
use malus_de_common::app_audio::{self, AppStream};
use tracing::info;
use zbus::zvariant::{OwnedValue, Value};
use zbus::Connection;

/// Dispositivo de salida de audio gestionado por PipeWire / PulseAudio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioOutputDevice {
    pub index: Option<u32>,
    pub name: String,
    pub description: String,
    pub icon_name: &'static str,
    pub is_default: bool,
}

pub fn infer_output_device_icon(
    name: &str,
    description: &str,
    bus: &str,
    active_port: &str,
    form_factor: &str,
) -> &'static str {
    let combined = format!(
        "{} {} {} {} {}",
        name.to_ascii_lowercase(),
        description.to_ascii_lowercase(),
        bus.to_ascii_lowercase(),
        active_port.to_ascii_lowercase(),
        form_factor.to_ascii_lowercase()
    );
    if combined.contains("headphone")
        || combined.contains("headset")
        || combined.contains("auricular")
        || combined.contains("airpods")
        || combined.contains("buds")
        || combined.contains("space one")
    {
        "audio-headset-symbolic"
    } else if combined.contains("hdmi")
        || combined.contains("displayport")
        || combined.contains("monitor")
        || combined.contains("-dp")
        || combined.contains("dp-")
    {
        "video-display-symbolic"
    } else if combined.contains("bluetooth") || combined.contains("bluez") || combined.contains("usb")
    {
        "audio-speakers-symbolic"
    } else {
        "computer-symbolic"
    }
}

fn is_null_placeholder(raw: &str) -> bool {
    malus_de_common::audio::is_null_placeholder(raw)
}

fn is_null_audio_name(raw: &str) -> bool {
    malus_de_common::audio::is_null_audio_name(raw)
}

fn is_connected_real_sink(item: &serde_json::Value, name: &str, description: &str, _is_default: bool) -> bool {
    let name_low = name.to_ascii_lowercase();
    let desc_low = description.to_ascii_lowercase();
    let driver = item
        .get("driver")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let props = item.get("properties");
    let str_prop = |k: &str| {
        props
            .and_then(|p| p.get(k))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
    };

    // Descartar salidas nulas, virtuales, ficticias (dummy/null), filtros y receptores de red RAOP
    if is_null_audio_name(name)
        || is_null_audio_name(description)
        || (!driver.trim().is_empty() && is_null_audio_name(driver))
        || name_low.starts_with("easyeffects_")
        || name_low.starts_with("effect_input.")
        || name_low.starts_with("effect_output.")
        || name_low.starts_with("loopback")
        || name_low.starts_with("raop_sink")
        || name_low.contains(".raop.")
        || desc_low.contains("dummy output")
        || desc_low.contains("salida ficticia")
    {
        return false;
    }
    let node_name = str_prop("node.name");
    let node_desc = str_prop("node.description");
    if (!node_name.is_empty() && is_null_audio_name(&node_name))
        || (!node_desc.is_empty() && !is_null_placeholder(&node_desc) && is_null_audio_name(&node_desc))
    {
        return false;
    }

    if str_prop("node.virtual") == "true" {
        return false;
    }
    let dev_api = str_prop("device.api");
    if dev_api == "raop" {
        return false;
    }
    let factory = str_prop("factory.name");
    if factory.contains("null") || factory.contains("raop") {
        return false;
    }
    let dev_class = str_prop("device.class");
    if dev_class == "abstract" || dev_class == "virtual" {
        return false;
    }
    let media_class = str_prop("media.class");
    if !media_class.is_empty() && media_class != "audio/sink" {
        return false;
    }

    // Comprobar disponibilidad física de los puertos (HDMI/DP/auriculares desconectados)
    let active_port = item
        .get("active_port")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let mut active_availability: Option<String> = None;
    if let Some(ports) = item.get("ports").and_then(|v| v.as_array()) {
        if !ports.is_empty() {
            if !active_port.is_empty() {
                if let Some(port) = ports
                    .iter()
                    .find(|p| p.get("name").and_then(|v| v.as_str()) == Some(active_port))
                {
                    let avail = port
                        .get("availability")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if malus_de_common::audio::is_port_unavailable(&avail) {
                        return false;
                    }
                    active_availability = Some(avail);
                }
            } else {
                let all_unavailable = ports.iter().all(|p| {
                    let avail = p
                        .get("availability")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    malus_de_common::audio::is_port_unavailable(avail)
                });
                if all_unavailable {
                    return false;
                }
            }
        }
    }

    // Salidas digitales S/PDIF (IEC958) sin detección física: conservarlas si es el único
    // dispositivo interno o está seleccionado, pero no ocultarlas si tienen disponibilidad desconocida
    // cuando el sistema solo expone S/PDIF + Bluetooth/HDMI (en muchas placas Realtek ALC897
    // PipeWire reporta «availability unknown» para la salida digital integrada).
    let _ = active_availability;

    true
}

pub fn parse_output_devices_json(raw_json: &str, default_sink: &str) -> Vec<AudioOutputDevice> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(raw_json)
    else {
        return Vec::new();
    };
    let mut devices = Vec::new();
    for item in items {
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if name.is_empty() {
            continue;
        }
        let description = malus_de_common::audio::resolve_pactl_device_description(&item, &name);
        let is_default = !default_sink.is_empty() && name == default_sink;
        if !is_connected_real_sink(&item, &name, &description, is_default) {
            continue;
        }
        let props = item.get("properties");
        let bus = props
            .and_then(|p| p.get("device.bus"))
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let form_factor = props
            .and_then(|p| p.get("device.form_factor"))
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let active_port = item
            .get("active_port")
            .and_then(|v| v.as_str())
            .unwrap_or_default();

        let index = item.get("index").and_then(|v| v.as_u64()).map(|n| n as u32);
        devices.push(AudioOutputDevice {
            index,
            is_default,
            icon_name: infer_output_device_icon(&name, &description, bus, active_port, form_factor),
            name,
            description,
        });
    }
    if !devices.is_empty() && !devices.iter().any(|d| d.is_default) {
        devices[0].is_default = true;
    }
    devices
}

/// Servicio para controlar el volumen del sistema gestionado por PipeWire / WirePlumber
pub struct AudioService;

impl AudioService {
    /// Obtiene de forma asíncrona (sin bloquear el hilo de GTK) el volumen actual y si está silenciado.
    pub async fn get_volume() -> (f64, bool) {
        let (sender, receiver) = async_channel::bounded::<(f64, bool)>(1);

        std::thread::spawn(move || {
            let mut vol_val = 75.0;
            let mut is_muted = false;

            if let Ok(out) = Command::new("wpctl")
                .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
                .output()
            {
                let s = String::from_utf8_lossy(&out.stdout);
                is_muted = s.contains("[MUTED]");

                for part in s.split_whitespace() {
                    if let Ok(v) = part.parse::<f64>() {
                        vol_val = (v * 100.0).clamp(0.0, 100.0);
                        break;
                    }
                }
            }

            let _ = sender.send_blocking((vol_val, is_muted));
        });

        receiver.recv().await.unwrap_or((75.0, false))
    }

    /// Establece el volumen en WirePlumber/PipeWire (0.0 a 100.0)
    pub fn set_volume(pct: f64) {
        let normalized = (pct / 100.0).clamp(0.0, 1.5);
        let arg = format!("{:.2}", normalized);
        app_audio::run_latest("volume".into(), move || {
            let _ = Command::new("wpctl")
                .args(["set-volume", "@DEFAULT_AUDIO_SINK@", &arg])
                .status();
        });
    }

    /// Alterna el estado de silencio (mute) en WirePlumber/PipeWire
    pub fn toggle_mute() {
        std::thread::spawn(|| {
            let _ = Command::new("wpctl")
                .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
                .status();
        });
    }

    /// Obtiene el nombre del dispositivo de salida de audio activo
    pub async fn get_active_sink_name() -> String {
        let (sender, receiver) = async_channel::bounded::<String>(1);
        let default_label = malus_de_common::i18n::t("audio.speakers").to_string();
        let fallback_label = default_label.clone();
        std::thread::spawn(move || {
            let mut name = default_label;
            if let Ok(out) = Command::new("wpctl")
                .args(["inspect", "@DEFAULT_AUDIO_SINK@"])
                .output()
            {
                let s = String::from_utf8_lossy(&out.stdout);
                for line in s.lines() {
                    let trimmed = line.trim();
                    if trimmed.contains("node.description =") {
                        if let Some((_, val)) = trimmed.split_once('=') {
                            let clean = val.trim().trim_matches('"');
                            if !clean.is_empty() {
                                name = clean.to_string();
                                break;
                            }
                        }
                    }
                }
            }
            let _ = sender.send_blocking(name);
        });
        receiver
            .recv()
            .await
            .unwrap_or(fallback_label)
    }

    /// Lista todos los dispositivos de salida de audio disponibles en PipeWire / PulseAudio.
    pub async fn list_output_devices() -> Vec<AudioOutputDevice> {
        let (sender, receiver) = async_channel::bounded::<Vec<AudioOutputDevice>>(1);
        let default_builtin = malus_de_common::i18n::t("audio.builtin_speakers").to_string();
        std::thread::spawn(move || {
            let default_sink = malus_de_common::audio::pactl_command()
                .arg("get-default-sink")
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();

            let mut devices = malus_de_common::audio::pactl_command()
                .args(["--format=json", "list", "sinks"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| {
                    let raw = String::from_utf8_lossy(&o.stdout);
                    parse_output_devices_json(&raw, &default_sink)
                })
                .unwrap_or_default();

            if devices.is_empty() {
                let mut fallback_name = default_builtin;
                if let Ok(out) = Command::new("wpctl")
                    .args(["inspect", "@DEFAULT_AUDIO_SINK@"])
                    .output()
                {
                    for line in String::from_utf8_lossy(&out.stdout).lines() {
                        let trimmed = line.trim();
                        if trimmed.contains("node.description =") {
                            if let Some((_, val)) = trimmed.split_once('=') {
                                let clean = val.trim().trim_matches('"');
                                if !clean.is_empty() {
                                    fallback_name = clean.to_string();
                                    break;
                                }
                            }
                        }
                    }
                }
                devices.push(AudioOutputDevice {
                    index: None,
                    icon_name: infer_output_device_icon("", &fallback_name, "", "", ""),
                    name: "@DEFAULT_AUDIO_SINK@".to_string(),
                    description: fallback_name,
                    is_default: true,
                });
            }

            let _ = sender.send_blocking(devices);
        });
        receiver.recv().await.unwrap_or_default()
    }

    /// Selecciona el dispositivo de salida predeterminado en PipeWire / PulseAudio
    /// y mueve inmediatamente todos los flujos de reproducción activos (`sink-inputs`).
    pub async fn set_default_sink(sink_name: String) {
        if sink_name.is_empty() || sink_name.starts_with('@') {
            return;
        }
        let (sender, receiver) = async_channel::bounded::<()>(1);
        std::thread::spawn(move || {
            let _ = malus_de_common::audio::set_default_sink_and_move_streams(&sink_name);
            let _ = sender.send_blocking(());
        });
        let _ = receiver.recv().await;
    }

    /// Lo que suena, por aplicación.
    pub async fn list_app_streams() -> Vec<AppStream> {
        gtk4::gio::spawn_blocking(app_audio::streams).await.unwrap_or_default()
    }

    /// Indica si hay reproducción activa (al menos un `sink-input` de aplicación no pausado)
    /// o si la salida predeterminada está silenciada (para Sonido → «Mostrar cuando se haya activado»).
    pub async fn is_sound_active() -> bool {
        gtk4::gio::spawn_blocking(|| {
            if let Ok(out) = Command::new("wpctl")
                .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
                .output()
            {
                if String::from_utf8_lossy(&out.stdout).contains("[MUTED]") {
                    return true;
                }
            }
            let Ok(out) = malus_de_common::audio::pactl_command()
                .args(["--format=json", "list", "sink-inputs"])
                .output()
            else {
                return false;
            };
            has_active_sink_input(&String::from_utf8_lossy(&out.stdout))
        })
        .await
        .unwrap_or(false)
    }
}

/// Comprueba en la salida JSON de `pactl --format=json list sink-inputs` si alguna aplicación
/// reproduce audio actualmente (flujo no pausado ni de sistema/evento).
fn has_active_sink_input(json: &str) -> bool {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str(json) else {
        return false;
    };
    items.iter().any(|item| {
        if item.get("corked").and_then(serde_json::Value::as_bool).unwrap_or(false) {
            return false;
        }
        let props = item.get("properties");
        let prop = |key: &str| {
            props
                .and_then(|p| p.get(key))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
        };
        if prop("node.virtual") == "true" {
            return false;
        }
        if matches!(prop("media.role").to_ascii_lowercase().as_str(), "event" | "test") {
            return false;
        }
        let binary = prop("application.process.binary");
        if matches!(binary, "pw-play" | "paplay" | "pw-cat") {
            return false;
        }
        let node = prop("node.name");
        if is_null_audio_name(node)
            || node.to_ascii_lowercase().starts_with("loopback")
            || node.to_ascii_lowercase().starts_with("easyeffects_")
        {
            return false;
        }
        true
    })
}

/// Información del reproductor multimedia activo vía MPRIS D-Bus
#[derive(Clone, Debug)]
pub struct MprisMediaInfo {
    pub player_bus: String,
    pub player_name: String,
    pub title: String,
    pub artist: String,
    pub is_playing: bool,
    /// Portada (`mpris:artUrl`): `file://` en los navegadores, `https://` en otros reproductores.
    pub art_url: Option<String>,
}

/// Servicio D-Bus para integración con reproductores multimedia (MPRIS)
pub struct MprisService;

/// Quita las capas de variant (`v`) que envuelven un valor D-Bus.
fn unwrap_variant<'a>(mut value: &'a Value<'a>) -> &'a Value<'a> {
    while let Value::Value(inner) = value {
        value = inner;
    }
    value
}

impl MprisService {
    async fn shared_session_connection() -> Option<Connection> {
        malus_de_common::dbus::session().await.ok()
    }

    /// Obtiene información de la pista y estado del reproductor multimedia activo
    /// Avisa con `on_change` cada vez que un reproductor MPRIS aparece o desaparece, o cambia
    /// su estado o lo que suena (p. ej. al empezar un video en el navegador). Los avisos que
    /// llegan seguidos se agrupan en uno.
    pub fn watch_changes(on_change: impl Fn() + 'static) {
        use zbus::export::futures_util::{stream, StreamExt};
        let on_change = std::rc::Rc::new(on_change);
        glib::MainContext::default().spawn_local(async move {
            let Some(conn) = Self::shared_session_connection().await else {
                return;
            };
            let rules = (|| -> zbus::Result<_> {
                let props = zbus::MatchRule::builder()
                    .msg_type(zbus::message::Type::Signal)
                    .interface("org.freedesktop.DBus.Properties")?
                    .member("PropertiesChanged")?
                    .path("/org/mpris/MediaPlayer2")?
                    .arg(0, "org.mpris.MediaPlayer2.Player")?
                    .build();
                let owners = zbus::MatchRule::builder()
                    .msg_type(zbus::message::Type::Signal)
                    .sender("org.freedesktop.DBus")?
                    .interface("org.freedesktop.DBus")?
                    .member("NameOwnerChanged")?
                    .arg0ns("org.mpris.MediaPlayer2")?
                    .build();
                Ok((props, owners))
            })();
            let Ok((props, owners)) = rules else {
                return;
            };
            let (Ok(props), Ok(owners)) = (
                zbus::MessageStream::for_match_rule(props, &conn, Some(64)).await,
                zbus::MessageStream::for_match_rule(owners, &conn, Some(64)).await,
            ) else {
                tracing::warn!("No se pudo vigilar los reproductores MPRIS");
                return;
            };
            let mut signals = stream::select(props, owners);
            let pending = std::rc::Rc::new(std::cell::Cell::new(false));
            while signals.next().await.is_some() {
                if pending.replace(true) {
                    continue;
                }
                let (pending, on_change) = (pending.clone(), on_change.clone());
                glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
                    pending.set(false);
                    on_change();
                });
            }
        });
    }

    pub async fn get_current_media() -> Option<MprisMediaInfo> {
        let conn = Self::shared_session_connection().await?;

        // Listar nombres en el bus de sesión
        let reply = conn
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "ListNames",
                &(),
            )
            .await
            .ok()?;

        let names: Vec<String> = reply.body().deserialize().ok()?;
        let mut candidates = Vec::new();

        for name in names {
            if name.starts_with("org.mpris.MediaPlayer2.") {
                if let Some(info) = Self::get_player_info(&conn, &name).await {
                    // Si está reproduciendo, darle máxima prioridad inmediata
                    if info.is_playing {
                        return Some(info);
                    }
                    candidates.push(info);
                }
            }
        }

        candidates.into_iter().next()
    }

    async fn get_player_info(conn: &Connection, bus_name: &str) -> Option<MprisMediaInfo> {
        // Consultar PlaybackStatus
        let status_reply = conn
            .call_method(
                Some(bus_name),
                "/org/mpris/MediaPlayer2",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.mpris.MediaPlayer2.Player", "PlaybackStatus"),
            )
            .await
            .ok()?;

        let status_val: OwnedValue = status_reply.body().deserialize().ok()?;
        let is_playing = match unwrap_variant(&status_val) {
            Value::Str(s) => s.as_str() == "Playing",
            _ => false,
        };

        // Consultar Metadata
        let meta_reply = conn
            .call_method(
                Some(bus_name),
                "/org/mpris/MediaPlayer2",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.mpris.MediaPlayer2.Player", "Metadata"),
            )
            .await
            .ok()?;

        let meta_val: OwnedValue = meta_reply.body().deserialize().ok()?;
        let meta_map = match unwrap_variant(&meta_val) {
            Value::Dict(d) => {
                let mut map = HashMap::new();
                for (k, v) in d.iter() {
                    // Las entradas de `a{sv}` llegan envueltas en un variant (`Value::Value`).
                    if let Value::Str(ks) = unwrap_variant(k) {
                        map.insert(ks.as_str(), unwrap_variant(v));
                    }
                }
                map
            }
            _ => HashMap::new(),
        };

        let title = meta_map
            .get("xesam:title")
            .and_then(|v| match v {
                Value::Str(s) => Some(s.as_str().to_string()),
                _ => None,
            })
            .unwrap_or_default();

        let artist = meta_map
            .get("xesam:artist")
            .and_then(|v| match v {
                Value::Array(arr) => {
                    let artists: Vec<String> = arr
                        .iter()
                        .filter_map(|item| match unwrap_variant(item) {
                            Value::Str(s) => Some(s.as_str().to_string()),
                            _ => None,
                        })
                        .collect();
                    if artists.is_empty() {
                        None
                    } else {
                        Some(artists.join(", "))
                    }
                }
                Value::Str(s) => Some(s.as_str().to_string()),
                _ => None,
            })
            .unwrap_or_default();

        if title.is_empty() && artist.is_empty() {
            return None;
        }

        let art_url = meta_map
            .get("mpris:artUrl")
            .and_then(|v| match v {
                Value::Str(s) => Some(s.as_str().trim().to_string()),
                _ => None,
            })
            .filter(|u| !u.is_empty());

        // Nombre amigable del reproductor (ej: "org.mpris.MediaPlayer2.brave.instance..." -> "Brave")
        let raw_suffix = bus_name.trim_start_matches("org.mpris.MediaPlayer2.");
        let clean_name = raw_suffix.split('.').next().unwrap_or(raw_suffix);
        let player_name = capitalize_first_letter(clean_name);

        Some(MprisMediaInfo {
            player_bus: bus_name.to_string(),
            player_name,
            title,
            artist,
            is_playing,
            art_url,
        })
    }

    /// Alterna reproducción/pausa en el reproductor vía D-Bus
    pub async fn play_pause(player_bus: &str) -> bool {
        if let Ok(conn) = malus_de_common::dbus::session().await {
            info!("Enviando PlayPause a {}", player_bus);
            let res = conn
                .call_method(
                    Some(player_bus),
                    "/org/mpris/MediaPlayer2",
                    Some("org.mpris.MediaPlayer2.Player"),
                    "PlayPause",
                    &(),
                )
                .await;
            return res.is_ok();
        }
        false
    }

    /// Avanza a la siguiente pista vía D-Bus
    pub async fn next(player_bus: &str) -> bool {
        if let Ok(conn) = malus_de_common::dbus::session().await {
            let res = conn
                .call_method(
                    Some(player_bus),
                    "/org/mpris/MediaPlayer2",
                    Some("org.mpris.MediaPlayer2.Player"),
                    "Next",
                    &(),
                )
                .await;
            return res.is_ok();
        }
        false
    }

    /// Retrocede a la pista anterior vía D-Bus
    pub async fn previous(player_bus: &str) -> bool {
        if let Ok(conn) = malus_de_common::dbus::session().await {
            let res = conn
                .call_method(
                    Some(player_bus),
                    "/org/mpris/MediaPlayer2",
                    Some("org.mpris.MediaPlayer2.Player"),
                    "Previous",
                    &(),
                )
                .await;
            return res.is_ok();
        }
        false
    }
}

fn capitalize_first_letter(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        None => String::new(),
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_output_devices_selects_default_and_assigns_macos_icons() {
        let json = r#"[
            {
                "name": "alsa_output.pci-0000_00_1f.3.analog-stereo",
                "description": "Altavoces del MacBook Air",
                "active_port": "analog-output-speaker",
                "properties": { "device.bus": "pci" }
            },
            {
                "name": "bluez_output.AA_BB_CC.1",
                "description": "Space One",
                "active_port": "headset-output",
                "properties": { "device.bus": "bluetooth" }
            },
            {
                "name": "alsa_output.pci-0000_01_00.1.hdmi-stereo",
                "description": "Mi Monitor",
                "active_port": "hdmi-output-0",
                "ports": [
                    { "name": "hdmi-output-0", "availability": "available" }
                ],
                "properties": { "device.bus": "pci" }
            },
            {
                "name": "alsa_output.pci-0000_01_00.1.hdmi-stereo-extra1",
                "description": "HDMI desconectado",
                "active_port": "hdmi-output-1",
                "ports": [
                    { "name": "hdmi-output-1", "availability": "not available" }
                ],
                "properties": { "device.bus": "pci" }
            },
            {
                "name": "raop_sink.HomePod.local.7000",
                "description": "HomePod AirPlay",
                "properties": { "device.api": "raop" }
            },
            {
                "name": "auto_null",
                "description": "Dummy Output",
                "properties": { "node.virtual": "true" }
            },
            {
                "name": "my_null_output",
                "description": "Null Output",
                "properties": {}
            },
            {
                "name": "alsa_output.0",
                "description": "(null)",
                "properties": {}
            }
        ]"#;

        let devs = parse_output_devices_json(json, "alsa_output.pci-0000_00_1f.3.analog-stereo");
        assert_eq!(devs.len(), 3);
        assert!(devs[0].is_default);
        assert_eq!(devs[0].icon_name, "computer-symbolic");
        assert!(!devs[1].is_default);
        assert_eq!(devs[1].icon_name, "audio-headset-symbolic");
        assert_eq!(devs[2].icon_name, "video-display-symbolic");
    }

    #[test]
    fn preserves_real_hdmi_spdif_and_bluetooth_sinks_when_pactl_returns_null_description() {
        let json = r#"[
            {
                "index": 102,
                "name": "alsa_output.pci-0000_08_00.1.hdmi-stereo",
                "description": "(null)",
                "driver": "PipeWire",
                "active_port": "hdmi-output-0",
                "ports": [{"name": "hdmi-output-0", "availability": "disponible"}],
                "properties": {
                    "device.bus": "pci",
                    "media.class": "Audio/Sink",
                    "node.nick": "Mi Monitor",
                    "device.description": "Renoir/Cezanne HDMI/DP Audio Controller"
                }
            },
            {
                "index": 103,
                "name": "alsa_output.pci-0000_08_00.6.iec958-stereo",
                "description": "(null)",
                "driver": "PipeWire",
                "active_port": "iec958-stereo-output",
                "ports": [{"name": "iec958-stereo-output", "availability": "disponibilidad desconocida"}],
                "properties": {
                    "device.bus": "pci",
                    "media.class": "Audio/Sink",
                    "node.nick": "ALC897 Digital",
                    "device.description": "Ryzen HD Audio Controller"
                }
            },
            {
                "index": 142,
                "name": "bluez_output.7C_E9_13_75_73_E1.1",
                "description": "soundcore Space One",
                "driver": "PipeWire",
                "active_port": "headset-output",
                "ports": [{"name": "headset-output", "availability": "disponible"}],
                "properties": {
                    "device.bus": "bluetooth",
                    "device.form_factor": "headset",
                    "media.class": "Audio/Sink"
                }
            },
            {
                "index": 999,
                "name": "auto_null",
                "description": "Salida ficticia",
                "driver": "PipeWire",
                "properties": {"media.class": "Audio/Sink"}
            }
        ]"#;

        let devs = parse_output_devices_json(json, "bluez_output.7C_E9_13_75_73_E1.1");
        assert_eq!(devs.len(), 3);
        assert_eq!(devs[0].description, "Mi Monitor (HDMI)");
        assert_eq!(devs[1].description, "Ryzen HD Audio Controller — ALC897 Digital");
        assert_eq!(devs[2].description, "soundcore Space One");
        assert!(devs[2].is_default);
        assert_eq!(devs[2].icon_name, "audio-headset-symbolic");
    }

    #[test]
    fn mpris_values_are_read_through_variant_wrappers() {
        let wrapped = Value::Value(Box::new(Value::Value(Box::new(Value::from("Playing")))));
        assert!(matches!(unwrap_variant(&wrapped), Value::Str(s) if s.as_str() == "Playing"));
        let plain = Value::from("Paused");
        assert!(matches!(unwrap_variant(&plain), Value::Str(s) if s.as_str() == "Paused"));
    }

    #[test]
    fn active_sink_input_ignores_corked_and_system_events() {
        let idle = r#"[
            {"corked": true, "properties": {"application.name": "Brave"}},
            {"corked": false, "properties": {"media.role": "event", "application.process.binary": "paplay"}},
            {"corked": false, "properties": {"node.virtual": "true", "node.name": "easyeffects_sink"}}
        ]"#;
        assert!(!has_active_sink_input(idle));

        let playing = r#"[
            {"corked": true, "properties": {"application.name": "Firefox"}},
            {"corked": false, "properties": {"application.name": "Spotify", "node.name": "spotify"}}
        ]"#;
        assert!(has_active_sink_input(playing));
    }
}

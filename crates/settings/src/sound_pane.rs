use malus_de_ui::{button, popover, segmented, surface};
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, Image, Label, Orientation, PolicyType,
    Popover, PositionType, Scale, ScrolledWindow,
};
use malus_de_common::app_audio::{self, AppStream, AudioEvent, AudioWatcher};
use malus_de_common::config::SoundConfig;
use malus_de_common::i18n::t;
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use crate::screentime_pane::app_image;
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;

pub const SOUND_PANEL_ID: &str = "sound";

fn default_effects_device_label() -> &'static str {
    t("settings_sound.selected_output_device")
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioDeviceInfo {
    pub index: Option<u32>,
    pub name: String,
    pub description: String,
    pub device_type: String,
    pub is_default: bool,
    pub volume_pct: f64,
    pub muted: bool,
    /// Balance estéreo `[-1.0 ..= 1.0]` (`-1.0` izquierda, `0.0` centro, `+1.0` derecha).
    pub balance: f64,
    pub card_index: Option<u32>,
    pub card_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioCardProfile {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioCardInfo {
    pub index: u32,
    pub name: String,
    pub description: String,
    pub active_profile: String,
    pub profiles: Vec<AudioCardProfile>,
}

#[derive(Debug, Clone, Default)]
struct SoundSystemSnapshot {
    outputs: Vec<AudioDeviceInfo>,
    inputs: Vec<AudioDeviceInfo>,
    cards: Vec<AudioCardInfo>,
    app_streams: Vec<AppStream>,
    linked_bt_audio: Vec<malus_de_common::bluetooth::BtDeviceInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IoTab {
    Output,
    Input,
}

/// Calcula los porcentajes de canal izquierdo y derecho a partir de un volumen maestro y balance `[-1, 1]`.
pub fn channel_volumes_for_balance(master_pct: f64, balance: f64) -> (u32, u32) {
    let m = master_pct.clamp(0.0, 100.0);
    let b = balance.clamp(-1.0, 1.0);
    let (left, right) = if b < 0.0 {
        (m, m * (1.0 + b))
    } else if b > 0.0 {
        (m * (1.0 - b), m)
    } else {
        (m, m)
    };
    (left.round() as u32, right.round() as u32)
}

/// Deduce el volumen maestro y el balance estéreo `[-1.0 ..= 1.0]` a partir de los canales L/R.
pub fn master_and_balance_from_channels(left_pct: f64, right_pct: f64) -> (f64, f64) {
    let l = left_pct.clamp(0.0, 150.0);
    let r = right_pct.clamp(0.0, 150.0);
    let max_v = l.max(r);
    if max_v <= 0.5 {
        return (0.0, 0.0);
    }
    let balance = if (l - r).abs() < 0.5 {
        0.0
    } else if l > r {
        -((l - r) / l).clamp(0.0, 1.0)
    } else {
        ((r - l) / r).clamp(0.0, 1.0)
    };
    (max_v.clamp(0.0, 100.0), balance)
}

pub fn infer_audio_device_type(
    name: &str,
    description: &str,
    bus: &str,
    active_port: &str,
    form_factor: &str,
) -> String {
    let combined = format!(
        "{} {} {} {} {}",
        name.to_ascii_lowercase(),
        description.to_ascii_lowercase(),
        bus.to_ascii_lowercase(),
        active_port.to_ascii_lowercase(),
        form_factor.to_ascii_lowercase()
    );
    if combined.contains("displayport") || combined.contains("-dp") || combined.contains("dp-") {
        "DisplayPort".to_string()
    } else if combined.contains("hdmi") {
        "HDMI".to_string()
    } else if combined.contains("bluetooth") || combined.contains("bluez") {
        "Bluetooth".to_string()
    } else if combined.contains("usb") {
        "USB".to_string()
    } else if combined.contains("raop") || combined.contains("airplay") {
        "AirPlay".to_string()
    } else if combined.contains("null")
        || combined.contains("dummy")
        || combined.contains("virtual")
    {
        t("settings_sound.device_type_virtual").to_string()
    } else if combined.contains("pci")
        || combined.contains("internal")
        || combined.contains("analog")
        || combined.contains("speaker")
        || combined.contains("headphone")
        || combined.contains("mic")
        || combined.contains("hda")
    {
        t("settings_sound.device_type_builtin").to_string()
    } else {
        t("settings_sound.device_type_audio").to_string()
    }
}

fn parse_percent_str(raw: &str) -> Option<f64> {
    raw.trim().trim_end_matches('%').trim().parse::<f64>().ok()
}

fn is_null_placeholder(raw: &str) -> bool {
    malus_de_common::audio::is_null_placeholder(raw)
}

fn is_null_audio_name(raw: &str) -> bool {
    malus_de_common::audio::is_null_audio_name(raw)
}

fn is_connected_real_device(
    item: &serde_json::Value,
    name: &str,
    description: &str,
    is_default: bool,
) -> bool {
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
    if str_prop("node.virtual") == "true" || str_prop("device.api") == "raop" {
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

    let active_port = item
        .get("active_port")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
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
                        .unwrap_or_default();
                    if malus_de_common::audio::is_port_unavailable(avail) {
                        return false;
                    }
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

    let _ = is_default;
    true
}

fn parse_pactl_devices_json(
    raw_json: &str,
    default_name: &str,
    skip_monitors: bool,
) -> Vec<AudioDeviceInfo> {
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
        if skip_monitors && name.ends_with(".monitor") {
            continue;
        }
        let description = malus_de_common::audio::resolve_pactl_device_description(&item, &name);
        let is_default = !default_name.is_empty() && name == default_name;
        if !is_connected_real_device(&item, &name, &description, is_default) {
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
        let muted = item.get("mute").and_then(|v| v.as_bool()).unwrap_or(false);

        let mut left_pct: Option<f64> = None;
        let mut right_pct: Option<f64> = None;
        let mut any_pct: Option<f64> = None;
        if let Some(vol_map) = item.get("volume").and_then(|v| v.as_object()) {
            for (chan, entry) in vol_map {
                let pct = entry
                    .get("value_percent")
                    .and_then(|v| v.as_str())
                    .and_then(parse_percent_str);
                if let Some(p) = pct {
                    if any_pct.is_none() {
                        any_pct = Some(p);
                    }
                    let c_low = chan.to_ascii_lowercase();
                    if c_low.contains("left") && left_pct.is_none() {
                        left_pct = Some(p);
                    } else if c_low.contains("right") && right_pct.is_none() {
                        right_pct = Some(p);
                    }
                }
            }
        }
        let (volume_pct, balance) = match (left_pct, right_pct) {
            (Some(l), Some(r)) => master_and_balance_from_channels(l, r),
            _ => (any_pct.unwrap_or(75.0).clamp(0.0, 100.0), 0.0),
        };

        let dev_index = item.get("index").and_then(|v| v.as_u64()).map(|n| n as u32);
        let card_index = item.get("card").and_then(|v| v.as_u64()).map(|n| n as u32);
        let card_name = props
            .and_then(|p| p.get("device.name"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !is_null_placeholder(s));

        devices.push(AudioDeviceInfo {
            index: dev_index,
            is_default: !default_name.is_empty() && name == default_name,
            device_type: infer_audio_device_type(&name, &description, bus, active_port, form_factor),
            name,
            description,
            volume_pct,
            muted,
            balance,
            card_index,
            card_name,
        });
    }

    if !devices.is_empty() && !devices.iter().any(|d| d.is_default) {
        devices[0].is_default = true;
    }
    devices
}

fn query_wpctl_fallback(target: &str, fallback_desc: &str) -> Option<AudioDeviceInfo> {
    let out = Command::new("wpctl")
        .args(["get-volume", target])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    let muted = s.contains("[MUTED]");
    let mut vol = 75.0;
    for tok in s.split_whitespace() {
        if let Ok(v) = tok.parse::<f64>() {
            vol = (v * 100.0).clamp(0.0, 100.0);
            break;
        }
    }
    let mut description = fallback_desc.to_string();
    if let Ok(insp) = Command::new("wpctl").args(["inspect", target]).output() {
        for line in String::from_utf8_lossy(&insp.stdout).lines() {
            let t = line.trim();
            if t.contains("node.description =") {
                if let Some((_, val)) = t.split_once('=') {
                    let clean = val.trim().trim_matches('"');
                    if !clean.is_empty() {
                        description = clean.to_string();
                        break;
                    }
                }
            }
        }
    }
    Some(AudioDeviceInfo {
        index: None,
        name: target.to_string(),
        device_type: infer_audio_device_type(target, &description, "", "", ""),
        description,
        is_default: true,
        volume_pct: vol,
        muted,
        balance: 0.0,
        card_index: None,
        card_name: None,
    })
}

/// Parsea `pactl --format=json list cards` extrayendo los perfiles disponibles por tarjeta.
pub fn parse_pactl_cards_json(raw_json: &str) -> Vec<AudioCardInfo> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(raw_json)
    else {
        return Vec::new();
    };
    let mut cards = Vec::new();
    for item in items {
        let Some(index) = item.get("index").and_then(|v| v.as_u64()).map(|n| n as u32) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if name.is_empty() {
            continue;
        }
        let description = item
            .get("properties")
            .and_then(|p| p.get("device.description"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&name)
            .to_string();
        let active_profile = item
            .get("active_profile")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();

        let mut profiles = Vec::new();
        if let Some(prof_map) = item.get("profiles").and_then(|v| v.as_object()) {
            for (prof_name, prof_val) in prof_map {
                let available = prof_val
                    .get("available")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if !available && prof_name != &active_profile {
                    continue;
                }
                let prof_desc = malus_de_common::audio::resolve_pactl_profile_description(
                    prof_name,
                    prof_val.get("description").and_then(|v| v.as_str()),
                );
                let priority = prof_val
                    .get("priority")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                profiles.push((
                    priority,
                    AudioCardProfile {
                        name: prof_name.clone(),
                        description: prof_desc,
                    },
                ));
            }
        }
        profiles.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.description.cmp(&b.1.description)));
        let profiles: Vec<AudioCardProfile> = profiles.into_iter().map(|(_, p)| p).collect();
        if profiles.is_empty() {
            continue;
        }

        cards.push(AudioCardInfo {
            index,
            name,
            description,
            active_profile,
            profiles,
        });
    }
    cards
}

/// Calcula el nivel normalizado `[0.0 ..= 1.0]` desde muestras PCM `s16le` para el medidor de micrófono.
pub fn rms_level_from_pcm_s16le(bytes: &[u8]) -> f64 {
    let sample_count = bytes.len() / 2;
    if sample_count == 0 {
        return 0.0;
    }
    let mut sum_sq = 0.0_f64;
    for chunk in bytes.chunks_exact(2) {
        let s = i16::from_le_bytes([chunk[0], chunk[1]]) as f64 / 32768.0;
        sum_sq += s * s;
    }
    let rms = (sum_sq / sample_count as f64).sqrt();
    // Escala perceptual suave (ganancia visual de habla normal ~0.04..0.25 -> 0.25..1.0)
    (rms * 4.2).powf(0.72).clamp(0.0, 1.0)
}

fn query_sound_system_snapshot() -> SoundSystemSnapshot {
    let default_sink = malus_de_common::audio::pactl_command()
        .arg("get-default-sink")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    let default_source = malus_de_common::audio::pactl_command()
        .arg("get-default-source")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    let mut outputs = malus_de_common::audio::pactl_command()
        .args(["--format=json", "list", "sinks"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            let raw = String::from_utf8_lossy(&o.stdout);
            parse_pactl_devices_json(&raw, &default_sink, false)
        })
        .unwrap_or_default();

    if outputs.is_empty() {
        if let Some(fb) = query_wpctl_fallback("@DEFAULT_AUDIO_SINK@", t("settings_sound.builtin_speakers")) {
            outputs.push(fb);
        }
    }

    let mut inputs = malus_de_common::audio::pactl_command()
        .args(["--format=json", "list", "sources"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            let raw = String::from_utf8_lossy(&o.stdout);
            parse_pactl_devices_json(&raw, &default_source, true)
        })
        .unwrap_or_default();

    if inputs.is_empty() {
        if let Some(fb) = query_wpctl_fallback("@DEFAULT_AUDIO_SOURCE@", t("settings_sound.builtin_microphone")) {
            inputs.push(fb);
        }
    }

    let cards = malus_de_common::audio::pactl_command()
        .args(["--format=json", "list", "cards"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            let raw = String::from_utf8_lossy(&o.stdout);
            parse_pactl_cards_json(&raw)
        })
        .unwrap_or_default();

    SoundSystemSnapshot {
        outputs,
        inputs,
        cards,
        app_streams: app_audio::streams(),
        linked_bt_audio: Vec::new(),
    }
}

fn apply_sink_volume_and_balance(sink_name: String, master_pct: f64, balance: f64) {
    let (left, right) = channel_volumes_for_balance(master_pct, balance);
    app_audio::run_latest("sink".into(), move || {
        let target = if sink_name.is_empty() || sink_name.starts_with('@') {
            "@DEFAULT_SINK@".to_string()
        } else {
            sink_name
        };
        let status = Command::new("pactl")
            .args([
                "set-sink-volume",
                &target,
                &format!("{}%", left),
                &format!("{}%", right),
            ])
            .status();
        if !matches!(status, Ok(s) if s.success()) {
            let _ = Command::new("wpctl")
                .args([
                    "set-volume",
                    "@DEFAULT_AUDIO_SINK@",
                    &format!("{}%", master_pct.round() as u32),
                ])
                .status();
        }
    });
}

fn apply_sink_mute(sink_name: String, muted: bool) {
    std::thread::spawn(move || {
        let target = if sink_name.is_empty() || sink_name.starts_with('@') {
            "@DEFAULT_SINK@".to_string()
        } else {
            sink_name
        };
        let flag = if muted { "1" } else { "0" };
        let status = Command::new("pactl")
            .args(["set-sink-mute", &target, flag])
            .status();
        if !matches!(status, Ok(s) if s.success()) {
            let _ = Command::new("wpctl")
                .args(["set-mute", "@DEFAULT_AUDIO_SINK@", flag])
                .status();
        }
    });
}

fn apply_source_volume(source_name: String, pct: f64) {
    let pct_u = pct.clamp(0.0, 100.0).round() as u32;
    app_audio::run_latest("source".into(), move || {
        let target = if source_name.is_empty() || source_name.starts_with('@') {
            "@DEFAULT_SOURCE@".to_string()
        } else {
            source_name
        };
        let status = Command::new("pactl")
            .args(["set-source-volume", &target, &format!("{}%", pct_u)])
            .status();
        if !matches!(status, Ok(s) if s.success()) {
            let _ = Command::new("wpctl")
                .args(["set-volume", "@DEFAULT_AUDIO_SOURCE@", &format!("{}%", pct_u)])
                .status();
        }
    });
}

fn apply_source_mute(source_name: String, muted: bool) {
    std::thread::spawn(move || {
        let target = if source_name.is_empty() || source_name.starts_with('@') {
            "@DEFAULT_SOURCE@".to_string()
        } else {
            source_name
        };
        let flag = if muted { "1" } else { "0" };
        let status = Command::new("pactl")
            .args(["set-source-mute", &target, flag])
            .status();
        if !matches!(status, Ok(s) if s.success()) {
            let _ = Command::new("wpctl")
                .args(["set-mute", "@DEFAULT_AUDIO_SOURCE@", flag])
                .status();
        }
    });
}

fn play_alert_preview(cfg: &SoundConfig) {
    if !malus_de_common::alert_sound::play(cfg) {
        if let Some(display) = gtk4::gdk::Display::default() {
            display.beep();
        }
    }
}

/// Con auriculares Bluetooth, abrir su micrófono los pasa del modo de música al de llamada: el sonido se
/// corta un momento y queda en mono hasta que se cierra.
fn switches_to_call_mode(source: &str) -> bool {
    source.starts_with("bluez_input")
}

/// El micrófono abierto con `parec`, y el nivel que se pinta. Al soltarlo se cierra.
struct MicMeter {
    source: String,
    child: Arc<Mutex<Option<Child>>>,
    segments: Rc<Vec<GtkBox>>,
    timer: Option<glib::SourceId>,
}

impl MicMeter {
    fn start(source: String, segments: Rc<Vec<GtkBox>>) -> Option<Self> {
        let mut parec = Command::new("parec");
        parec.args(["--format=s16le", "--channels=1", "--rate=8000", "--latency-msec=50"]);
        if !source.is_empty() && !source.starts_with('@') {
            parec.args(["-d", &source]);
        }
        let spawned = parec.stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let mut child = spawned.map_err(|err| tracing::warn!("No se puede medir el micrófono: {err}")).ok()?;
        let mut stdout = child.stdout.take()?;
        let child = Arc::new(Mutex::new(Some(child)));
        let level = Arc::new(AtomicU32::new(0));
        {
            let (child, level) = (child.clone(), level.clone());
            std::thread::spawn(move || {
                let mut buf = [0u8; 800]; // 50 ms a 8 kHz
                let mut smoothed = 0.0_f64;
                while let Ok(n @ 1..) = stdout.read(&mut buf) {
                    let raw = rms_level_from_pcm_s16le(&buf[..n]);
                    let keep = if raw > smoothed { 0.35 } else { 0.72 };
                    smoothed = smoothed * keep + raw * (1.0 - keep);
                    level.store((smoothed * 1000.0).clamp(0.0, 1000.0) as u32, Ordering::Relaxed);
                }
                level.store(0, Ordering::Relaxed);
                close(&child);
            });
        }
        let painted = segments.clone();
        let timer = glib::timeout_add_local(std::time::Duration::from_millis(60), move || {
            paint_level(&painted, f64::from(level.load(Ordering::Relaxed)) / 1000.0);
            glib::ControlFlow::Continue
        });
        Some(Self { source, child, segments, timer: Some(timer) })
    }

    fn is_running(&self) -> bool {
        self.child.lock().is_ok_and(|child| child.is_some())
    }
}

impl Drop for MicMeter {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        close(&self.child);
        paint_level(&self.segments, 0.0);
    }
}

fn close(child: &Mutex<Option<Child>>) {
    let child = child.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn paint_level(segments: &[GtkBox], level: f64) {
    let lit = (level * segments.len() as f64).round() as usize;
    for (i, segment) in segments.iter().enumerate() {
        for (class, on) in [("sound-level-seg-active", i < lit && i < 12), ("sound-level-seg-peak", i < lit && i >= 12)] {
            if on {
                segment.add_css_class(class);
            } else {
                segment.remove_css_class(class);
            }
        }
    }
}

/// Hace algo cuando una barra lleva un momento quieta.
struct Settled {
    action: Rc<dyn Fn()>,
    waiting: Rc<Cell<Option<glib::SourceId>>>,
}

impl Settled {
    fn new(action: impl Fn() + 'static) -> Self {
        Self { action: Rc::new(action), waiting: Rc::default() }
    }

    /// La barra se ha movido.
    fn poke(&self) {
        if let Some(waiting) = self.waiting.take() {
            waiting.remove();
        }
        let (action, slot) = (self.action.clone(), self.waiting.clone());
        self.waiting.set(Some(glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            slot.set(None);
            action();
        })));
    }
}

/// Construye el panel «Sonido» estilo macOS Tahoe y devuelve `(widget, refresher)`.
pub fn create_sound_pane() -> (ScrolledWindow, Rc<dyn Fn()>) {
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .build();

    let pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .css_classes(["wifi-content-pane"])
        .valign(Align::Start)
        .vexpand(false)
        .build();
    scrolled.set_child(Some(&pane));

    let cfg = Rc::new(RefCell::new(SoundConfig::load()));
    let snapshot = Rc::new(RefCell::new(SoundSystemSnapshot::default()));
    let active_tab = Rc::new(Cell::new(IoTab::Output));
    let syncing_ui = Rc::new(Cell::new(false));
    // Lo último que se ha cambiado desde aquí: PipeWire avisa también de eso y no hay que releerlo.
    let last_local_write = Rc::new(RefCell::new(
        std::time::Instant::now() - std::time::Duration::from_secs(5),
    ));

    // =========================================================================
    // SECCIÓN 1: Efectos de sonido
    // =========================================================================
    pane.append(
        &Label::builder()
            .label(t("settings_sound.section_sound_effects"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_start(2)
            .build(),
    );

    let effects_card = GtkBox::builder().orientation(Orientation::Vertical).build();

    // 1.1 Sonido de alerta (dropdown + botón circular ▶)
    let alert_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .css_classes(["wifi-pref-row"])
        .build();
    alert_row.append(
        &Label::builder()
            .label(t("settings_sound.alert_sound"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    let sounds: Vec<&str> = malus_de_common::alert_sound::ALERT_SOUNDS.iter().map(|(name, _)| *name).collect();
    let current = sounds.iter().position(|name| name.eq_ignore_ascii_case(&cfg.borrow().alert_sound)).unwrap_or(0);
    let labels: Vec<&str> = sounds.iter().map(|name| t(&format!("settings_sound.alert_{}", name.to_lowercase()))).collect();
    let (alert_menu, _) = crate::select_row::compact(&labels, current, {
        let c = cfg.clone();
        let sounds = sounds.clone();
        move |i| {
            c.borrow_mut().alert_sound = sounds[i].to_string();
            let _ = c.borrow().save();
            play_alert_preview(&c.borrow());
        }
    });
    alert_row.append(&alert_menu);

    let play_btn = Button::builder()
        .css_classes(["sound-play-btn"])
        .has_frame(false)
        .valign(Align::Center)
        .tooltip_text(t("settings_sound.play_alert_tooltip"))
        .build();
    play_btn.set_child(Some(
        &Image::builder()
            .icon_name("media-playback-start-symbolic")
            .pixel_size(11)
            .build(),
    ));
    {
        let c = cfg.clone();
        play_btn.connect_clicked(move |_| {
            play_alert_preview(&c.borrow());
        });
    }
    alert_row.append(&play_btn);
    effects_card.append(&alert_row);
    effects_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // 1.2 Reproducir efectos a través de
    let effects_dev_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .build();
    effects_dev_row.append(
        &Label::builder()
            .label(t("settings_sound.play_effects_through"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    let effects_dev_lbl = Label::builder()
        .label(default_effects_device_label())
        .css_classes(["wifi-row-title"])
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(34)
        .valign(Align::Center)
        .build();
    let effects_dev_pop_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .build();
    let effects_dev_popover = Popover::builder()
        .autohide(true)
        .child(&effects_dev_pop_box)
        .build();
    popover::style(&effects_dev_popover);
    let effects_dev_menu_btn = crate::select_row::dropdown(&effects_dev_lbl, &effects_dev_popover);
    effects_dev_row.append(&effects_dev_menu_btn);
    effects_card.append(&effects_dev_row);
    effects_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // 1.3 Volumen de alerta
    let alert_vol_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    alert_vol_row.append(
        &Label::builder()
            .label(t("settings_sound.alert_volume"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    let alert_slider_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    alert_slider_box.append(
        &Image::builder()
            .icon_name("audio-volume-low-symbolic")
            .pixel_size(14)
            .css_classes(["sound-vol-icon"])
            .build(),
    );
    let alert_vol_slider = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    alert_vol_slider.set_draw_value(false);
    alert_vol_slider.set_width_request(236);
    alert_vol_slider.set_value(cfg.borrow().alert_volume);
    alert_vol_slider.set_css_classes(&["bat-limit-slider"]);
    malus_de_ui::range::style(&alert_vol_slider);
    {
        let c = cfg.clone();
        // Al dejar de moverla suena, para oír cómo queda.
        let preview = Settled::new({
            let c = cfg.clone();
            move || play_alert_preview(&c.borrow())
        });
        alert_vol_slider.connect_value_changed(move |s| {
            c.borrow_mut().alert_volume = s.value().clamp(0.0, 100.0);
            let _ = c.borrow().save();
            preview.poke();
        });
    }
    alert_slider_box.append(&alert_vol_slider);
    alert_slider_box.append(
        &Image::builder()
            .icon_name("audio-volume-high-symbolic")
            .pixel_size(14)
            .css_classes(["sound-vol-icon"])
            .build(),
    );
    alert_vol_row.append(&alert_slider_box);
    effects_card.append(&alert_vol_row);
    effects_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // 1.4 Reproducir sonido durante el arranque (conectado a scripts/malus-session)
    effects_card.append(&make_sound_switch_row(
        t("settings_sound.play_startup_sound"),
        cfg.borrow().play_startup_sound,
        {
            let c = cfg.clone();
            move |active| {
                c.borrow_mut().play_startup_sound = active;
                let _ = c.borrow().save();
            }
        },
    ));
    effects_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // 1.5 Reproducir los sonidos de la interfaz de usuario (`alert_sound::Effect`)
    effects_card.append(&make_sound_switch_row(
        t("settings_sound.play_ui_sound_effects"),
        cfg.borrow().play_ui_sound_effects,
        {
            let c = cfg.clone();
            move |active| {
                c.borrow_mut().play_ui_sound_effects = active;
                let _ = c.borrow().save();
            }
        },
    ));
    effects_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // 1.6 Emitir sonido al cambiar el volumen (conectado a compositor y top-bar)
    effects_card.append(&make_sound_switch_row(
        t("settings_sound.volume_change_feedback"),
        cfg.borrow().volume_change_feedback,
        {
            let c = cfg.clone();
            move |active| {
                c.borrow_mut().volume_change_feedback = active;
                let _ = c.borrow().save();
            }
        },
    ));

    pane.append(&surface::section_card(
        &effects_card,
        WIFI_CARD_SQUIRCLE_RADIUS,
    ));

    // =========================================================================
    // SECCIÓN 2: Entrada y salida
    // =========================================================================
    let io_title = Label::builder()
        .label(t("settings_sound.section_output_input"))
        .css_classes(["wifi-section-title"])
        .xalign(0.0)
        .margin_top(6)
        .margin_start(2)
        .build();
    pane.append(&io_title);

    // Tabla de dispositivos (Nombre | Tipo)
    let devices_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let table_hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .css_classes(["sound-table-header"])
        .build();
    table_hdr.append(
        &Label::builder()
            .label(t("settings_sound.col_name"))
            .css_classes(["sound-table-header-lbl"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    table_hdr.append(
        &Label::builder()
            .label(t("settings_sound.col_type"))
            .css_classes(["sound-table-header-lbl"])
            .xalign(0.0)
            .width_request(140)
            .build(),
    );
    devices_card.append(&table_hdr);
    devices_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let devices_list_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .css_classes(["sound-devices-list"])
        .build();
    devices_card.append(&devices_list_box);
    pane.append(&surface::section_card(
        &devices_card,
        WIFI_CARD_SQUIRCLE_RADIUS,
    ));

    // Tarjeta de controles de Salida (Volumen de salida + Silencio + Balance)
    let output_controls_card = GtkBox::builder().orientation(Orientation::Vertical).build();

    let out_vol_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    out_vol_row.append(
        &Label::builder()
            .label(t("settings_sound.output_volume"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Start)
            .margin_top(4)
            .build(),
    );
    let out_vol_right = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .valign(Align::Center)
        .build();
    let out_slider_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    out_slider_row.append(
        &Image::builder()
            .icon_name("audio-volume-low-symbolic")
            .pixel_size(14)
            .css_classes(["sound-vol-icon"])
            .build(),
    );
    let out_vol_slider = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    out_vol_slider.set_draw_value(false);
    out_vol_slider.set_width_request(236);
    out_vol_slider.set_value(75.0);
    out_vol_slider.set_css_classes(&["bat-limit-slider"]);
    malus_de_ui::range::style(&out_vol_slider);
    out_slider_row.append(&out_vol_slider);
    out_slider_row.append(
        &Image::builder()
            .icon_name("audio-volume-high-symbolic")
            .pixel_size(14)
            .css_classes(["sound-vol-icon"])
            .build(),
    );
    out_vol_right.append(&out_slider_row);

    let out_mute_check = CheckButton::builder()
        .label(t("settings_sound.mute"))
        .css_classes(["sound-mute-check"])
        .halign(Align::End)
        .build();
    out_vol_right.append(&out_mute_check);
    out_vol_row.append(&out_vol_right);
    output_controls_card.append(&out_vol_row);
    output_controls_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Fila Balance
    let balance_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    balance_row.append(
        &Label::builder()
            .label(t("settings_sound.balance"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Start)
            .margin_top(4)
            .build(),
    );
    let balance_right = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .width_request(276)
        .valign(Align::Center)
        .build();
    let balance_slider = Scale::with_range(Orientation::Horizontal, -1.0, 1.0, 0.02);
    balance_slider.set_draw_value(false);
    balance_slider.set_value(0.0);
    balance_slider.add_mark(0.0, PositionType::Bottom, None);
    balance_slider.set_css_classes(&["sound-balance-slider"]);
    malus_de_ui::range::style(&balance_slider);
    balance_right.append(&balance_slider);

    let balance_labels = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .build();
    balance_labels.append(
        &Label::builder()
            .label(t("settings_sound.balance_left"))
            .css_classes(["sound-balance-caption"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    balance_labels.append(
        &Label::builder()
            .label(t("settings_sound.balance_right"))
            .css_classes(["sound-balance-caption"])
            .xalign(1.0)
            .build(),
    );
    balance_right.append(&balance_labels);
    balance_row.append(&balance_right);
    output_controls_card.append(&balance_row);

    // Fila Perfil de audio (PipeWire card profile)
    let profile_sep = GtkBox::builder()
        .css_classes(["wifi-hairline-sep"])
        .visible(false)
        .build();
    let profile_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .visible(false)
        .build();
    profile_row.append(
        &Label::builder()
            .label(t("settings_sound.audio_profile"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let profile_val_lbl = Label::builder()
        .label(t("settings_sound.profile_analog_stereo"))
        .css_classes(["wifi-inline-dropdown-val"])
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(30)
        .build();
    let profile_pop_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .build();
    let profile_popover = Popover::builder()
        .autohide(true)
        .child(&profile_pop_box)
        .build();
    popover::style(&profile_popover);
    let profile_menu_btn = crate::select_row::dropdown(&profile_val_lbl, &profile_popover);
    profile_row.append(&profile_menu_btn);
    output_controls_card.append(&profile_sep);
    output_controls_card.append(&profile_row);

    let output_controls_wrap =
        surface::section_card(&output_controls_card, WIFI_CARD_SQUIRCLE_RADIUS);
    pane.append(&output_controls_wrap);

    // Tarjeta de controles de Entrada (Volumen de entrada + Silencio + Nivel de entrada)
    let input_controls_card = GtkBox::builder().orientation(Orientation::Vertical).build();

    let in_vol_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    in_vol_row.append(
        &Label::builder()
            .label(t("settings_sound.input_volume"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Start)
            .margin_top(4)
            .build(),
    );
    let in_vol_right = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .valign(Align::Center)
        .build();
    let in_slider_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    in_slider_row.append(
        &Image::builder()
            .icon_name("microphone-sensitivity-low-symbolic")
            .pixel_size(14)
            .css_classes(["sound-vol-icon"])
            .build(),
    );
    let in_vol_slider = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    in_vol_slider.set_draw_value(false);
    in_vol_slider.set_width_request(236);
    in_vol_slider.set_value(75.0);
    in_vol_slider.set_css_classes(&["bat-limit-slider"]);
    malus_de_ui::range::style(&in_vol_slider);
    in_slider_row.append(&in_vol_slider);
    in_slider_row.append(
        &Image::builder()
            .icon_name("microphone-sensitivity-high-symbolic")
            .pixel_size(14)
            .css_classes(["sound-vol-icon"])
            .build(),
    );
    in_vol_right.append(&in_slider_row);

    let in_mute_check = CheckButton::builder()
        .label(t("settings_sound.mute"))
        .css_classes(["sound-mute-check"])
        .halign(Align::End)
        .build();
    in_vol_right.append(&in_mute_check);
    in_vol_row.append(&in_vol_right);
    input_controls_card.append(&in_vol_row);
    input_controls_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Fila Nivel de entrada (medidor VU en tiempo real vía parec)
    let level_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .build();
    let level_text = GtkBox::builder().orientation(Orientation::Vertical).hexpand(true).valign(Align::Center).build();
    level_text.append(&Label::builder().label(t("settings_sound.input_level")).css_classes(["wifi-row-title"]).xalign(0.0).build());
    let level_note = Label::builder()
        .label(t("settings_sound.input_level_bluetooth"))
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    level_text.append(&level_note);
    level_row.append(&level_text);

    let level_meter = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(5)
        .valign(Align::Center)
        .build();
    let mut level_segments: Vec<GtkBox> = Vec::with_capacity(15);
    for _ in 0..15 {
        let seg = GtkBox::builder().css_classes(["sound-level-seg"]).build();
        level_meter.append(&seg);
        level_segments.push(seg);
    }
    let level_segments = Rc::new(level_segments);
    level_row.append(&level_meter);
    let measure_btn = Button::with_label(t("settings_sound.input_level_measure"));
    let measure = surface::pill(&measure_btn, surface::Pill::Soft);
    measure.set_valign(Align::Center);
    measure.set_visible(false);
    level_row.append(&measure);
    input_controls_card.append(&level_row);

    let input_controls_wrap = surface::section_card(&input_controls_card, WIFI_CARD_SQUIRCLE_RADIUS);
    input_controls_wrap.set_visible(false);
    pane.append(&input_controls_wrap);

    // =========================================================================
    // SECCIÓN 3: Mezclador por aplicación (PipeWire sink-inputs)
    // =========================================================================
    let mixer_header_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_top(6)
        .margin_start(2)
        .build();
    mixer_header_row.append(
        &Label::builder()
            .label(t("settings_sound.section_app_mixer"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let mixer_refresh_btn = Button::builder()
        .css_classes(["sound-mixer-refresh-btn"])
        .has_frame(false)
        .tooltip_text(t("settings_sound.mixer_refresh_tooltip"))
        .build();
    mixer_refresh_btn.set_child(Some(
        &Image::builder()
            .icon_name("view-refresh-symbolic")
            .pixel_size(14)
            .build(),
    ));
    mixer_header_row.append(&mixer_refresh_btn);
    pane.append(&mixer_header_row);

    let mixer_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    pane.append(&surface::section_card(&mixer_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // Botón de ayuda `?` inferior derecho
    let help_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .halign(Align::End)
        .margin_top(2)
        .build();
    let (help_wrap, help_btn) = button::help(t("settings_sound.help_tooltip"));
    let help_pop = Popover::builder()
        .autohide(true)
        .child(
            &Label::builder()
                .label(t("settings_sound.help_body"))
                .wrap(true)
                .max_width_chars(38)
                .xalign(0.0)
                .margin_top(8)
                .margin_bottom(8)
                .margin_start(10)
                .margin_end(10)
                .build(),
        )
        .build();
    popover::style(&help_pop);
    help_btn.set_popover(Some(&help_pop));
    help_row.append(&help_wrap);
    pane.append(&help_row);

    // =========================================================================
    // CONEXIÓN DE CONTROLES INTERACTIVOS (PipeWire / PulseAudio)
    // =========================================================================
    {
        let snap_c = snapshot.clone();
        let sync_c = syncing_ui.clone();
        let bal_c = balance_slider.clone();
        let feedback = Settled::new(malus_de_common::alert_sound::play_volume_feedback);
        let lw = last_local_write.clone();
        out_vol_slider.connect_value_changed(move |s| {
            if sync_c.get() {
                return;
            }
            *lw.borrow_mut() = std::time::Instant::now();
            let vol = s.value().clamp(0.0, 100.0);
            let bal = bal_c.value().clamp(-1.0, 1.0);
            let sink_name = {
                let mut guard = snap_c.borrow_mut();
                if let Some(dev) = guard.outputs.iter_mut().find(|d| d.is_default) {
                    if channel_volumes_for_balance(vol, bal) == channel_volumes_for_balance(dev.volume_pct, dev.balance) {
                        return;
                    }
                    dev.volume_pct = vol;
                    dev.balance = bal;
                    dev.name.clone()
                } else {
                    String::new()
                }
            };
            apply_sink_volume_and_balance(sink_name, vol, bal);
            feedback.poke();
        });
    }

    {
        let snap_c = snapshot.clone();
        let sync_c = syncing_ui.clone();
        let vol_c = out_vol_slider.clone();
        let lw = last_local_write.clone();
        balance_slider.connect_value_changed(move |s| {
            if sync_c.get() {
                return;
            }
            *lw.borrow_mut() = std::time::Instant::now();
            let bal = if s.value().abs() < 0.04 {
                0.0
            } else {
                s.value().clamp(-1.0, 1.0)
            };
            let vol = vol_c.value().clamp(0.0, 100.0);
            let sink_name = {
                let mut guard = snap_c.borrow_mut();
                if let Some(dev) = guard.outputs.iter_mut().find(|d| d.is_default) {
                    dev.balance = bal;
                    dev.volume_pct = vol;
                    dev.name.clone()
                } else {
                    String::new()
                }
            };
            apply_sink_volume_and_balance(sink_name, vol, bal);
        });
    }

    {
        let snap_c = snapshot.clone();
        let sync_c = syncing_ui.clone();
        out_mute_check.connect_toggled(move |chk| {
            if sync_c.get() {
                return;
            }
            let muted = chk.is_active();
            let sink_name = {
                let mut guard = snap_c.borrow_mut();
                if let Some(dev) = guard.outputs.iter_mut().find(|d| d.is_default) {
                    dev.muted = muted;
                    dev.name.clone()
                } else {
                    String::new()
                }
            };
            apply_sink_mute(sink_name, muted);
        });
    }

    {
        let snap_c = snapshot.clone();
        let sync_c = syncing_ui.clone();
        let lw = last_local_write.clone();
        in_vol_slider.connect_value_changed(move |s| {
            if sync_c.get() {
                return;
            }
            *lw.borrow_mut() = std::time::Instant::now();
            let vol = s.value().clamp(0.0, 100.0);
            let source_name = {
                let mut guard = snap_c.borrow_mut();
                if let Some(dev) = guard.inputs.iter_mut().find(|d| d.is_default) {
                    if vol.round() == dev.volume_pct.round() {
                        return;
                    }
                    dev.volume_pct = vol;
                    dev.name.clone()
                } else {
                    String::new()
                }
            };
            apply_source_volume(source_name, vol);
        });
    }

    {
        let snap_c = snapshot.clone();
        let sync_c = syncing_ui.clone();
        in_mute_check.connect_toggled(move |chk| {
            if sync_c.get() {
                return;
            }
            let muted = chk.is_active();
            let source_name = {
                let mut guard = snap_c.borrow_mut();
                if let Some(dev) = guard.inputs.iter_mut().find(|d| d.is_default) {
                    dev.muted = muted;
                    dev.name.clone()
                } else {
                    String::new()
                }
            };
            apply_source_mute(source_name, muted);
        });
    }

    // El medidor del micrófono, solo con la pestaña Entrada a la vista.
    let meter: Rc<RefCell<Option<MicMeter>>> = Rc::default();
    let stop_mic_meter: Rc<dyn Fn()> = {
        let meter = meter.clone();
        Rc::new(move || drop(meter.take()))
    };
    // `true` si se ha pedido con el botón.
    let start_mic_meter: Rc<dyn Fn(bool)> = {
        let (meter, segments, snapshot) = (meter.clone(), level_segments.clone(), snapshot.clone());
        let (level_meter, level_note, measure) = (level_meter.clone(), level_note.clone(), measure.clone());
        Rc::new(move |asked| {
            let source = snapshot.borrow().inputs.iter().find(|d| d.is_default).map(|d| d.name.clone()).unwrap_or_default();
            // Ya se está midiendo: reiniciarlo abriría y cerraría el micrófono sin motivo.
            if meter.borrow().as_ref().is_some_and(|m| m.source == source && m.is_running()) {
                return;
            }
            meter.take();
            let bluetooth = switches_to_call_mode(&source);
            level_note.set_visible(bluetooth);
            level_meter.set_visible(!bluetooth || asked);
            measure.set_visible(bluetooth && !asked);
            if !bluetooth || asked {
                meter.replace(MicMeter::start(source, segments.clone()));
            }
        })
    };
    {
        let start = start_mic_meter.clone();
        measure_btn.connect_clicked(move |_| start(true));
    }

    // Detener medidor del micrófono si el usuario abandona el panel o cierra Ajustes
    {
        let stop_c = stop_mic_meter.clone();
        scrolled.connect_unmap(move |_| {
            stop_c();
        });
    }

    // Reconstrucción reactiva de tabla de dispositivos + controles + perfiles + mezclador
    let refresh_trigger: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    let render_ui: Rc<dyn Fn()> = {
        let snap_c = snapshot.clone();
        let tab_c = active_tab.clone();
        let sync_c = syncing_ui.clone();
        let cfg_c = cfg.clone();
        let list_box_c = devices_list_box.clone();
        let out_wrap_c = output_controls_wrap.clone();
        let in_wrap_c = input_controls_wrap.clone();
        let out_vol_c = out_vol_slider.clone();
        let out_mute_c = out_mute_check.clone();
        let bal_c = balance_slider.clone();
        let in_vol_c = in_vol_slider.clone();
        let in_mute_c = in_mute_check.clone();
        let eff_lbl_c = effects_dev_lbl.clone();
        let eff_pop_box_c = effects_dev_pop_box.clone();
        let eff_pop_c = effects_dev_popover.clone();
        let prof_sep_c = profile_sep.clone();
        let prof_row_c = profile_row.clone();
        let prof_lbl_c = profile_val_lbl.clone();
        let prof_pop_box_c = profile_pop_box.clone();
        let prof_pop_c = profile_popover.clone();
        let mixer_card_c = mixer_card.clone();
        let refresh_ref = refresh_trigger.clone();
        let last_write_c = last_local_write.clone();

        Rc::new(move || {
            let tab = tab_c.get();
            out_wrap_c.set_visible(tab == IoTab::Output);
            in_wrap_c.set_visible(tab == IoTab::Input);

            let snap = snap_c.borrow().clone();

            // 1. Actualizar menú "Reproducir efectos a través de"
            while let Some(child) = eff_pop_box_c.first_child() {
                eff_pop_box_c.remove(&child);
            }
            let selected_eff = cfg_c.borrow().effects_device.clone();
            let selected_eff_label = if selected_eff.is_empty() {
                default_effects_device_label().to_string()
            } else {
                snap.outputs
                    .iter()
                    .find(|d| d.name == selected_eff)
                    .map(|d| d.description.clone())
                    .unwrap_or_else(|| default_effects_device_label().to_string())
            };
            eff_lbl_c.set_label(&selected_eff_label);

            let mut eff_choices: Vec<(String, String)> =
                vec![(default_effects_device_label().to_string(), String::new())];
            for dev in &snap.outputs {
                eff_choices.push((dev.description.clone(), dev.name.clone()));
            }
            for (label, dev_name) in eff_choices {
                let is_sel = dev_name == selected_eff;
                let item_btn = button::check_row(&label, is_sel);
                let cfg_i = cfg_c.clone();
                let lbl_i = eff_lbl_c.clone();
                let pop_i = eff_pop_c.clone();
                let label_c = label.clone();
                item_btn.connect_clicked(move |_| {
                    cfg_i.borrow_mut().effects_device = dev_name.clone();
                    let _ = cfg_i.borrow().save();
                    lbl_i.set_label(&label_c);
                    pop_i.popdown();
                });
                eff_pop_box_c.append(&item_btn);
            }

            // 2. Reconstruir filas de dispositivos de la pestaña activa
            while let Some(child) = list_box_c.first_child() {
                list_box_c.remove(&child);
            }
            let devs = match tab {
                IoTab::Output => &snap.outputs,
                IoTab::Input => &snap.inputs,
            };
            if devs.is_empty() {
                let empty_msg = match tab {
                    IoTab::Output => t("settings_sound.no_output_devices"),
                    IoTab::Input => t("settings_sound.no_input_devices"),
                };
                list_box_c.append(
                    &Label::builder()
                        .label(empty_msg)
                        .css_classes(["card-section-sub"])
                        .xalign(0.0)
                        .margin_start(8)
                        .margin_top(6)
                        .margin_bottom(6)
                        .build(),
                );
            } else {
                for dev in devs {
                    let row_btn = Button::builder()
                        .css_classes(if dev.is_default {
                            ["sound-device-row", "sound-device-row-active"].as_slice()
                        } else {
                            ["sound-device-row"].as_slice()
                        })
                        .has_frame(false)
                        .hexpand(true)
                        .build();

                    let row_box = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .spacing(8)
                        .hexpand(true)
                        .build();
                    row_box.append(
                        &Label::builder()
                            .label(&dev.description)
                            .css_classes(["sound-device-name"])
                            .xalign(0.0)
                            .hexpand(true)
                            .ellipsize(gtk4::pango::EllipsizeMode::End)
                            .build(),
                    );
                    row_box.append(
                        &Label::builder()
                            .label(&dev.device_type)
                            .css_classes(["sound-device-type"])
                            .xalign(0.0)
                            .width_request(140)
                            .ellipsize(gtk4::pango::EllipsizeMode::End)
                            .build(),
                    );
                    row_btn.set_child(Some(&row_box));

                    let target_name = dev.name.clone();
                    let rf_holder = refresh_ref.clone();
                    row_btn.connect_clicked(move |_| {
                        let name_bg = target_name.clone();
                        let (tx, rx) = async_channel::bounded::<()>(1);
                        std::thread::spawn(move || {
                            match tab {
                                IoTab::Output => {
                                    let _ = malus_de_common::audio::set_default_sink_and_move_streams(
                                        &name_bg,
                                    );
                                }
                                IoTab::Input => {
                                    let _ = malus_de_common::audio::pactl_command()
                                        .args(["set-default-source", &name_bg])
                                        .status();
                                }
                            }
                            let _ = tx.send_blocking(());
                        });
                        let rf_c = rf_holder.clone();
                        glib::MainContext::default().spawn_local(async move {
                            let _ = rx.recv().await;
                            if let Some(rf) = rf_c.borrow().as_ref() {
                                rf();
                            }
                        });
                    });
                    list_box_c.append(&row_btn);
                }

                // En la pestaña Salida, mostrar también dispositivos de audio Bluetooth vinculados
                // que todavía no tienen sink activo para conectarlos y enrutar el audio en 1 clic.
                if tab == IoTab::Output {
                    for bt in &snap.linked_bt_audio {
                        let row_btn = Button::builder()
                            .css_classes(["sound-device-row"])
                            .has_frame(false)
                            .hexpand(true)
                            .build();

                        let row_box = GtkBox::builder()
                            .orientation(Orientation::Horizontal)
                            .spacing(8)
                            .hexpand(true)
                            .build();
                        row_box.append(
                            &Label::builder()
                                .label(&bt.name)
                                .css_classes(["sound-device-name"])
                                .xalign(0.0)
                                .hexpand(true)
                                .ellipsize(gtk4::pango::EllipsizeMode::End)
                                .build(),
                        );
                        let type_lbl = Label::builder()
                            .label(if bt.has_audio_profile_issue {
                                t("tray.sound_bt_activate_audio")
                            } else {
                                t("tray.sound_bt_connect")
                            })
                            .css_classes(["sound-device-type"])
                            .xalign(0.0)
                            .width_request(140)
                            .ellipsize(gtk4::pango::EllipsizeMode::End)
                            .build();
                        row_box.append(&type_lbl);
                        row_btn.set_child(Some(&row_box));

                        let bt_c = bt.clone();
                        let rf_holder = refresh_ref.clone();
                        let btn_c = row_btn.clone();
                        let tl_c = type_lbl.clone();
                        row_btn.connect_clicked(move |_| {
                            btn_c.set_sensitive(false);
                            tl_c.set_label(t("tray.sound_bt_connecting"));
                            let d = bt_c.clone();
                            let rf_c = rf_holder.clone();
                            glib::MainContext::default().spawn_local(async move {
                                if d.has_audio_profile_issue {
                                    let _ = malus_de_common::bluetooth::reconnect_audio_device(
                                        &d.path, &d.address,
                                    )
                                    .await;
                                } else {
                                    let _ =
                                        malus_de_common::bluetooth::connect_device_and_ensure_audio(
                                            &d.path, &d.address, true,
                                        )
                                        .await;
                                }
                                if let Some(rf) = rf_c.borrow().as_ref() {
                                    rf();
                                }
                            });
                        });
                        list_box_c.append(&row_btn);
                    }
                }
            }

            // 3. Sincronizar sliders, casillas y perfil de tarjeta de audio PipeWire
            sync_c.set(true);
            let active_out = snap.outputs.iter().find(|d| d.is_default);
            if let Some(out_dev) = active_out {
                out_vol_c.set_value(out_dev.volume_pct);
                out_mute_c.set_active(out_dev.muted);
                bal_c.set_value(out_dev.balance);
            }
            if let Some(active_in) = snap.inputs.iter().find(|d| d.is_default) {
                in_vol_c.set_value(active_in.volume_pct);
                in_mute_c.set_active(active_in.muted);
            }
            sync_c.set(false);

            // Actualizar selector de Perfil de audio (PipeWire card profile)
            while let Some(child) = prof_pop_box_c.first_child() {
                prof_pop_box_c.remove(&child);
            }
            let target_card = active_out
                .and_then(|d| {
                    d.card_name
                        .as_deref()
                        .and_then(|cname| snap.cards.iter().find(|c| c.name == cname))
                        .or_else(|| {
                            d.card_index
                                .and_then(|idx| snap.cards.iter().find(|c| c.index == idx))
                        })
                })
                .or_else(|| snap.cards.first());
            if let Some(card) = target_card {
                let active_desc = card
                    .profiles
                    .iter()
                    .find(|p| p.name == card.active_profile)
                    .map(|p| p.description.as_str())
                    .unwrap_or(&card.active_profile);
                prof_lbl_c.set_label(active_desc);
                for prof in &card.profiles {
                    let is_sel = prof.name == card.active_profile;
                    let item_btn = button::check_row(&prof.description, is_sel);
                    let card_name = card.name.clone();
                    let prof_name = prof.name.clone();
                    let pop_i = prof_pop_c.clone();
                    let rf_holder = refresh_ref.clone();
                    item_btn.connect_clicked(move |_| {
                        pop_i.popdown();
                        let c_bg = card_name.clone();
                        let p_bg = prof_name.clone();
                        let (tx, rx) = async_channel::bounded::<()>(1);
                        std::thread::spawn(move || {
                            let _ = Command::new("pactl")
                                .args(["set-card-profile", &c_bg, &p_bg])
                                .status();
                            let _ = tx.send_blocking(());
                        });
                        let rf_c = rf_holder.clone();
                        glib::MainContext::default().spawn_local(async move {
                            let _ = rx.recv().await;
                            if let Some(rf) = rf_c.borrow().as_ref() {
                                rf();
                            }
                        });
                    });
                    prof_pop_box_c.append(&item_btn);
                }
                prof_sep_c.set_visible(true);
                prof_row_c.set_visible(true);
            } else {
                prof_sep_c.set_visible(false);
                prof_row_c.set_visible(false);
            }

            // 4. Reconstruir tarjeta de Mezclador por aplicación (PipeWire sink-inputs)
            while let Some(child) = mixer_card_c.first_child() {
                mixer_card_c.remove(&child);
            }
            if snap.app_streams.is_empty() {
                let empty_row = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .css_classes(["wifi-pref-row"])
                    .build();
                empty_row.append(
                    &Label::builder()
                        .label(t("settings_sound.mixer_empty"))
                        .css_classes(["card-section-sub"])
                        .xalign(0.0)
                        .hexpand(true)
                        .build(),
                );
                mixer_card_c.append(&empty_row);
            } else {
                for (idx_pos, stream) in snap.app_streams.iter().enumerate() {
                    if idx_pos > 0 {
                        mixer_card_c.append(
                            &GtkBox::builder()
                                .css_classes(["wifi-hairline-sep"])
                                .build(),
                        );
                    }
                    let app_container = GtkBox::builder()
                        .orientation(Orientation::Vertical)
                        .spacing(6)
                        .css_classes(["wifi-pref-row"])
                        .build();

                    let row = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .spacing(10)
                        .build();

                    let icon = app_image(&stream.icon, 24);
                    icon.add_css_class("sound-mixer-app-icon");
                    icon.set_valign(Align::Center);
                    row.append(&icon);

                    let title_col = GtkBox::builder()
                        .orientation(Orientation::Vertical)
                        .spacing(1)
                        .hexpand(true)
                        .valign(Align::Center)
                        .build();
                    title_col.append(
                        &Label::builder()
                            .label(&stream.name)
                            .css_classes(["wifi-row-title"])
                            .xalign(0.0)
                            .ellipsize(gtk4::pango::EllipsizeMode::End)
                            .build(),
                    );
                    if let Some(ref media) = stream.media {
                        title_col.append(
                            &Label::builder()
                                .label(media)
                                .css_classes(["card-section-sub"])
                                .xalign(0.0)
                                .ellipsize(gtk4::pango::EllipsizeMode::End)
                                .build(),
                        );
                    }
                    row.append(&title_col);

                    let muted_cell = Rc::new(Cell::new(stream.muted));
                    let mute_btn = Button::builder()
                        .css_classes(["sound-play-btn"])
                        .has_frame(false)
                        .valign(Align::Center)
                        .tooltip_text(t("settings_sound.mixer_mute_tooltip"))
                        .build();
                    let mute_ico = Image::builder()
                        .icon_name(if stream.muted {
                            "audio-volume-muted-symbolic"
                        } else {
                            "audio-volume-medium-symbolic"
                        })
                        .pixel_size(12)
                        .build();
                    mute_btn.set_child(Some(&mute_ico));

                    let app_slider = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
                    app_slider.set_draw_value(false);
                    app_slider.set_width_request(156);
                    app_slider.set_value(stream.volume().clamp(0.0, 100.0));
                    app_slider.set_css_classes(&["bat-limit-slider"]);
                    malus_de_ui::range::style(&app_slider);

                    let pct_lbl = Label::builder()
                        .label(if stream.muted {
                            t("settings_sound.mute").to_string()
                        } else {
                            format!("{}%", stream.volume().round() as i32)
                        })
                        .css_classes(["sound-mixer-pct-label"])
                        .xalign(1.0)
                        .valign(Align::Center)
                        .build();

                    row.append(&mute_btn);
                    row.append(&app_slider);
                    row.append(&pct_lbl);

                    let has_multi_channels = stream.channels.len() >= 2;
                    let channels_unbalanced = stream.is_uneven();

                    let channels_box = GtkBox::builder()
                        .orientation(Orientation::Vertical)
                        .spacing(4)
                        .margin_start(28)
                        .visible(channels_unbalanced)
                        .css_classes(["sound-mixer-channels-box"])
                        .build();

                    if has_multi_channels {
                        let ch_btn = Button::builder()
                            .css_classes(["sound-mixer-refresh-btn"])
                            .has_frame(false)
                            .valign(Align::Center)
                            .tooltip_text(t("settings_sound.mixer_split_channels_tooltip"))
                            .build();
                        let ch_ico = Image::builder()
                            .icon_name(if channels_unbalanced {
                                "pan-up-symbolic"
                            } else {
                                "pan-down-symbolic"
                            })
                            .pixel_size(13)
                            .build();
                        ch_btn.set_child(Some(&ch_ico));
                        let cb = channels_box.clone();
                        let ico = ch_ico.clone();
                        ch_btn.connect_clicked(move |_| {
                            let next = !cb.is_visible();
                            cb.set_visible(next);
                            ico.set_icon_name(Some(if next {
                                "pan-up-symbolic"
                            } else {
                                "pan-down-symbolic"
                            }));
                        });
                        row.append(&ch_btn);
                    }

                    app_container.append(&row);

                    let stream_id = stream.index;
                    let syncing_ch = Rc::new(Cell::new(false));
                    let ch_values: Rc<RefCell<Vec<f64>>> = Rc::new(RefCell::new(
                        stream
                            .channels
                            .iter()
                            .map(|(_, v)| v.clamp(0.0, 100.0))
                            .collect(),
                    ));
                    let ch_widgets: Rc<RefCell<Vec<(Scale, Label)>>> =
                        Rc::new(RefCell::new(Vec::new()));

                    if has_multi_channels {
                        for (ch_idx, (ch_name, ch_val)) in stream.channels.iter().enumerate() {
                            let ch_row = GtkBox::builder()
                                .orientation(Orientation::Horizontal)
                                .spacing(8)
                                .valign(Align::Center)
                                .build();
                            ch_row.append(
                                &Label::builder()
                                    .label(&app_audio::channel_label(ch_name))
                                    .css_classes(["card-section-sub"])
                                    .xalign(0.0)
                                    .hexpand(true)
                                    .build(),
                            );
                            let ch_slider =
                                Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
                            ch_slider.set_draw_value(false);
                            ch_slider.set_width_request(156);
                            ch_slider.set_value(ch_val.clamp(0.0, 100.0));
                            ch_slider.set_css_classes(&["bat-limit-slider"]);
                            malus_de_ui::range::style(&ch_slider);
                            let ch_pct = Label::builder()
                                .label(format!("{}%", ch_val.round() as i32))
                                .css_classes(["sound-mixer-pct-label"])
                                .xalign(1.0)
                                .build();
                            ch_row.append(&ch_slider);
                            ch_row.append(&ch_pct);
                            channels_box.append(&ch_row);
                            ch_widgets
                                .borrow_mut()
                                .push((ch_slider.clone(), ch_pct.clone()));

                            let vals_c = ch_values.clone();
                            let sync_c = syncing_ch.clone();
                            let master_sl = app_slider.clone();
                            let master_pct = pct_lbl.clone();
                            let master_ico = mute_ico.clone();
                            let mc = muted_cell.clone();
                            let lw = last_write_c.clone();
                            let ch_pct_c = ch_pct.clone();
                            ch_slider.connect_value_changed(move |s| {
                                if sync_c.get() {
                                    return;
                                }
                                let val = s.value().clamp(0.0, 100.0);
                                *lw.borrow_mut() = std::time::Instant::now();
                                ch_pct_c.set_label(&format!("{}%", val.round() as i32));
                                let updated = {
                                    let mut guard = vals_c.borrow_mut();
                                    if let Some(slot) = guard.get_mut(ch_idx) {
                                        *slot = val;
                                    }
                                    guard.clone()
                                };
                                if mc.get() && val > 0.5 {
                                    mc.set(false);
                                    app_audio::set_muted(stream_id, false);
                                }
                                let avg = if updated.is_empty() {
                                    val
                                } else {
                                    updated.iter().sum::<f64>() / updated.len() as f64
                                };
                                sync_c.set(true);
                                master_sl.set_value(avg.clamp(0.0, 100.0));
                                sync_c.set(false);
                                master_pct.set_label(&format!("{}%", avg.round() as i32));
                                master_ico.set_icon_name(Some(if avg < 1.0 {
                                    "audio-volume-muted-symbolic"
                                } else {
                                    "audio-volume-medium-symbolic"
                                }));
                                app_audio::set_volume(stream_id, &updated);
                            });
                        }
                        app_container.append(&channels_box);
                    }

                    // Selector de dispositivo de salida independiente por aplicación (cuando hay 2+ salidas)
                    if snap.outputs.len() >= 2 {
                        let route_row = GtkBox::builder()
                            .orientation(Orientation::Horizontal)
                            .spacing(8)
                            .margin_start(28)
                            .valign(Align::Center)
                            .build();
                        route_row.append(
                            &Label::builder()
                                .label(t("settings_sound.tab_output"))
                                .css_classes(["card-section-sub"])
                                .xalign(0.0)
                                .hexpand(true)
                                .build(),
                        );
                        let current_out_label = stream
                            .sink
                            .and_then(|s_idx| snap.outputs.iter().find(|d| d.index == Some(s_idx)))
                            .or_else(|| snap.outputs.iter().find(|d| d.is_default))
                            .map(|d| d.description.as_str())
                            .unwrap_or(t("settings_sound.default_output"));
                        let route_val_lbl = Label::builder()
                            .label(current_out_label)
                            .css_classes(["wifi-inline-dropdown-val"])
                            .ellipsize(gtk4::pango::EllipsizeMode::End)
                            .max_width_chars(28)
                            .build();
                        let route_pop_box = GtkBox::builder()
                            .orientation(Orientation::Vertical)
                            .spacing(2)
                            .build();
                        let route_popover = Popover::builder()
                            .autohide(true)
                            .child(&route_pop_box)
                            .build();
                        popover::style(&route_popover);
                        for dev in &snap.outputs {
                            let is_sel = stream
                                .sink
                                .is_some_and(|s_idx| dev.index == Some(s_idx));
                            let item_btn = button::check_row(&dev.description, is_sel);
                            let sink_target = dev.name.clone();
                            let pop_i = route_popover.clone();
                            let rf_h = refresh_ref.clone();
                            let lw = last_write_c.clone();
                            item_btn.connect_clicked(move |_| {
                                pop_i.popdown();
                                *lw.borrow_mut() = std::time::Instant::now();
                                let s_bg = sink_target.clone();
                                let (tx, rx) = async_channel::bounded::<()>(1);
                                std::thread::spawn(move || {
                                    app_audio::move_to(stream_id, &s_bg);
                                    let _ = tx.send_blocking(());
                                });
                                let rf_c = rf_h.clone();
                                glib::MainContext::default().spawn_local(async move {
                                    let _ = rx.recv().await;
                                    if let Some(rf) = rf_c.borrow().as_ref() {
                                        rf();
                                    }
                                });
                            });
                            route_pop_box.append(&item_btn);
                        }
                        let route_btn = crate::select_row::dropdown(&route_val_lbl, &route_popover);
                        route_row.append(&route_btn);
                        app_container.append(&route_row);
                    }

                    {
                        let pct_c = pct_lbl.clone();
                        let ico_c = mute_ico.clone();
                        let mc = muted_cell.clone();
                        let sync_c = syncing_ch.clone();
                        let vals_c = ch_values.clone();
                        let ws_c = ch_widgets.clone();
                        let lw = last_write_c.clone();
                        app_slider.connect_value_changed(move |s| {
                            if sync_c.get() {
                                return;
                            }
                            let val = s.value().clamp(0.0, 100.0);
                            *lw.borrow_mut() = std::time::Instant::now();
                            if mc.get() && val > 0.5 {
                                mc.set(false);
                                app_audio::set_muted(stream_id, false);
                            }
                            pct_c.set_label(&format!("{}%", val.round() as i32));
                            ico_c.set_icon_name(Some(if val < 1.0 {
                                "audio-volume-muted-symbolic"
                            } else {
                                "audio-volume-medium-symbolic"
                            }));
                            sync_c.set(true);
                            for slot in vals_c.borrow_mut().iter_mut() {
                                *slot = val;
                            }
                            for (ch_s, ch_p) in ws_c.borrow().iter() {
                                ch_s.set_value(val);
                                ch_p.set_label(&format!("{}%", val.round() as i32));
                            }
                            sync_c.set(false);
                            app_audio::set_volume(stream_id, &[val]);
                        });
                    }
                    {
                        let pct_c = pct_lbl.clone();
                        let ico_c = mute_ico.clone();
                        let mc = muted_cell.clone();
                        let sl_c = app_slider.clone();
                        let lw = last_write_c.clone();
                        mute_btn.connect_clicked(move |_| {
                            *lw.borrow_mut() = std::time::Instant::now();
                            let next = !mc.get();
                            mc.set(next);
                            app_audio::set_muted(stream_id, next);
                            ico_c.set_icon_name(Some(if next {
                                "audio-volume-muted-symbolic"
                            } else {
                                "audio-volume-medium-symbolic"
                            }));
                            pct_c.set_label(&if next {
                                t("settings_sound.mute").to_string()
                            } else {
                                format!("{}%", sl_c.value().round() as i32)
                            });
                        });
                    }

                    mixer_card_c.append(&app_container);
                }
            }
        })
    };

    // Control segmentado Salida | Entrada
    let io_tabs = {
        let tab = active_tab.clone();
        let render = render_ui.clone();
        let (start_meter, stop_meter) = (start_mic_meter.clone(), stop_mic_meter.clone());
        segmented::new(
            &[t("settings_sound.tab_output"), t("settings_sound.tab_input")],
            0,
            move |index| {
                if index == 0 {
                    tab.set(IoTab::Output);
                    stop_meter();
                    render();
                } else {
                    tab.set(IoTab::Input);
                    render();
                    start_meter(false);
                }
            },
        )
    };
    io_tabs.set_margin_top(10);
    io_tabs.set_margin_bottom(10);
    io_tabs.set_margin_start(12);
    io_tabs.set_margin_end(12);
    devices_card.prepend(&io_tabs);

    // Refresco asíncrono sin bloquear el hilo GTK
    let refresher: Rc<dyn Fn()> = {
        let snap_c = snapshot.clone();
        let render_c = render_ui.clone();
        let tab_c = active_tab.clone();
        let start_m = start_mic_meter.clone();
        let sc_ref = scrolled.clone();
        Rc::new(move || {
            let (tx, rx) = async_channel::bounded::<SoundSystemSnapshot>(1);
            std::thread::spawn(move || {
                let data = query_sound_system_snapshot();
                let _ = tx.send_blocking(data);
            });
            let snap_ui = snap_c.clone();
            let render_ui = render_c.clone();
            let tab_ui = tab_c.clone();
            let start_ui = start_m.clone();
            let sc_ui = sc_ref.clone();
            glib::MainContext::default().spawn_local(async move {
                if let Ok(mut data) = rx.recv().await {
                    let bt_snap = malus_de_common::bluetooth::collect_bluetooth_snapshot().await;
                    if bt_snap.adapter.as_ref().is_some_and(|a| a.powered) {
                        data.linked_bt_audio = bt_snap
                            .my_devices
                            .into_iter()
                            .filter(|d| d.is_audio && d.audio_sink_name.is_none())
                            .collect();
                    }
                    *snap_ui.borrow_mut() = data;
                    render_ui();
                    if tab_ui.get() == IoTab::Input && sc_ui.is_mapped() {
                        start_ui(false);
                    }
                }
            });
        })
    };
    *refresh_trigger.borrow_mut() = Some(refresher.clone());

    {
        let rf = refresher.clone();
        mixer_refresh_btn.connect_clicked(move |_| {
            rf();
        });
    }

    // Suscripción reactiva en vivo (`pactl subscribe`) mientras el panel Sonido esté visible
    let pactl_watcher: Rc<RefCell<Option<AudioWatcher>>> = Rc::new(RefCell::new(None));
    {
        let pw_c = pactl_watcher.clone();
        let rf_c = refresher.clone();
        let lw_c = last_local_write.clone();
        let sc_weak = scrolled.downgrade();
        scrolled.connect_map(move |_| {
            if pw_c.borrow().is_some() {
                return;
            }
            let (tx, rx) = async_channel::bounded::<AudioEvent>(32);
            let watcher = AudioWatcher::start(move |event| tx.send_blocking(event).is_ok());
            *pw_c.borrow_mut() = Some(watcher);
            let rf_loop = rf_c.clone();
            let lw_loop = lw_c.clone();
            let sc_w = sc_weak.clone();
            let pending_debounce = Rc::new(Cell::new(false));
            glib::MainContext::default().spawn_local(async move {
                while let Ok(kind) = rx.recv().await {
                    if !sc_w.upgrade().is_some_and(|w| w.is_mapped()) {
                        continue;
                    }
                    if matches!(kind, AudioEvent::Change)
                        && std::time::Instant::now().duration_since(*lw_loop.borrow())
                            < std::time::Duration::from_millis(500)
                    {
                        continue;
                    }
                    if pending_debounce.get() {
                        continue;
                    }
                    pending_debounce.set(true);
                    let pd = pending_debounce.clone();
                    let rf_fire = rf_loop.clone();
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(200),
                        move || {
                            pd.set(false);
                            rf_fire();
                        },
                    );
                }
            });
        });
    }
    {
        let pw_stop = pactl_watcher.clone();
        scrolled.connect_unmap(move |_| {
            *pw_stop.borrow_mut() = None;
        });
    }

    // Render inicial + sondeo asíncrono de dispositivos PipeWire
    render_ui();
    refresher();

    (scrolled, refresher)
}

fn make_sound_switch_row(
    title: &str,
    initial: bool,
    on_toggle: impl Fn(bool) + 'static,
) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );

    let sw = Switch::new(initial);
    sw.widget().set_valign(Align::Center);
    sw.connect_state_set(move |_, active| {
        on_toggle(active);
        glib::Propagation::Proceed
    });
    row.append(sw.widget());
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_balance_channel_math_roundtrips_cleanly() {
        assert_eq!(channel_volumes_for_balance(80.0, 0.0), (80, 80));
        assert_eq!(channel_volumes_for_balance(80.0, -1.0), (80, 0));
        assert_eq!(channel_volumes_for_balance(80.0, 1.0), (0, 80));
        assert_eq!(channel_volumes_for_balance(80.0, -0.5), (80, 40));
        assert_eq!(channel_volumes_for_balance(80.0, 0.5), (40, 80));

        let (m, b) = master_and_balance_from_channels(80.0, 40.0);
        assert!((m - 80.0).abs() < 1e-6);
        assert!((b - (-0.5)).abs() < 1e-6);

        let (m2, b2) = master_and_balance_from_channels(40.0, 80.0);
        assert!((m2 - 80.0).abs() < 1e-6);
        assert!((b2 - 0.5).abs() < 1e-6);
    }

    #[test]
    fn parse_pactl_json_extracts_devices_types_and_filters_monitors() {
        let sample = r#"[
            {
                "name": "alsa_output.pci-0000_00_1f.3.analog-stereo",
                "description": "Bocinas de MacBook Air",
                "mute": false,
                "active_port": "analog-output-speaker",
                "volume": {
                    "front-left": { "value_percent": "72%" },
                    "front-right": { "value_percent": "72%" }
                },
                "properties": { "device.bus": "pci" }
            },
            {
                "name": "alsa_output.pci-0000_01_00.1.hdmi-stereo",
                "description": "Mi Monitor",
                "mute": true,
                "active_port": "hdmi-output-0",
                "volume": {
                    "front-left": { "value_percent": "50%" },
                    "front-right": { "value_percent": "25%" }
                },
                "properties": { "device.bus": "pci", "device.form_factor": "displayport" }
            },
            {
                "name": "alsa_output.pci-0000_00_1f.3.analog-stereo.monitor",
                "description": "Monitor of Bocinas",
                "mute": false,
                "volume": {}
            }
        ]"#;

        let sinks = parse_pactl_devices_json(
            sample,
            "alsa_output.pci-0000_00_1f.3.analog-stereo",
            false,
        );
        assert_eq!(sinks.len(), 3);
        assert!(sinks[0].is_default);
        assert_eq!(sinks[0].device_type, "Integrado");
        assert!((sinks[0].volume_pct - 72.0).abs() < 1e-6);
        assert!((sinks[0].balance).abs() < 1e-6);
        assert_eq!(sinks[1].device_type, "DisplayPort");
        assert!(sinks[1].muted);
        assert!((sinks[1].balance - (-0.5)).abs() < 1e-6);

        let sources = parse_pactl_devices_json(sample, "", true);
        assert_eq!(sources.len(), 2);
        assert!(!sources.iter().any(|s| s.name.ends_with(".monitor")));
    }

    #[test]
    fn parse_pactl_cards_extracts_available_profiles() {
        let sample = r#"[
            {
                "index": 46,
                "name": "alsa_card.pci-0000_00_1f.3",
                "active_profile": "output:analog-stereo+input:analog-stereo",
                "properties": { "device.description": "Audio integrado" },
                "profiles": {
                    "output:analog-stereo+input:analog-stereo": {
                        "description": "Dúplex estéreo analógico",
                        "priority": 6565,
                        "available": true
                    },
                    "output:hdmi-stereo": {
                        "description": "Salida HDMI",
                        "priority": 5900,
                        "available": false
                    },
                    "off": {
                        "description": "Apagado",
                        "priority": 0,
                        "available": true
                    }
                }
            }
        ]"#;

        let cards = parse_pactl_cards_json(sample);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].index, 46);
        assert_eq!(cards[0].profiles.len(), 2);
        assert_eq!(
            cards[0].profiles[0].name,
            "output:analog-stereo+input:analog-stereo"
        );
        assert_eq!(cards[0].profiles[1].name, "off");
    }

    #[test]
    fn silence_has_no_level() {
        assert_eq!(rms_level_from_pcm_s16le(&[0, 0, 0, 0]), 0.0);
        let loud: Vec<u8> = [8000i16; 16]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        assert!(rms_level_from_pcm_s16le(&loud) > 0.5);
    }

    #[test]
    fn recovers_null_descriptions_and_matches_bluez_card_name() {
        let sample = r#"[
            {
                "index": 102,
                "name": "alsa_output.pci-0000_08_00.1.hdmi-stereo",
                "description": "(null)",
                "driver": "PipeWire",
                "mute": false,
                "active_port": "hdmi-output-0",
                "ports": [{"name": "hdmi-output-0", "availability": "disponible"}],
                "volume": {"front-left": {"value_percent": "40%"}, "front-right": {"value_percent": "40%"}},
                "properties": {
                    "device.bus": "pci",
                    "device.name": "alsa_card.pci-0000_08_00.1",
                    "node.nick": "Mi Monitor",
                    "device.description": "Renoir/Cezanne HDMI/DP Audio Controller"
                }
            },
            {
                "index": 142,
                "name": "bluez_output.7C_E9_13_75_73_E1.1",
                "description": "soundcore Space One",
                "driver": "PipeWire",
                "mute": false,
                "active_port": "headset-output",
                "ports": [{"name": "headset-output", "availability": "disponible"}],
                "volume": {"front-left": {"value_percent": "62%"}, "front-right": {"value_percent": "62%"}},
                "properties": {
                    "device.bus": "bluetooth",
                    "device.name": "bluez_card.7C_E9_13_75_73_E1",
                    "device.form_factor": "headset"
                }
            }
        ]"#;
        let devs = parse_pactl_devices_json(sample, "bluez_output.7C_E9_13_75_73_E1.1", false);
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].description, "Mi Monitor (HDMI)");
        assert_eq!(devs[0].card_name.as_deref(), Some("alsa_card.pci-0000_08_00.1"));
        assert_eq!(devs[1].description, "soundcore Space One");
        assert_eq!(devs[1].card_name.as_deref(), Some("bluez_card.7C_E9_13_75_73_E1"));
        assert!(devs[1].is_default);
    }
}

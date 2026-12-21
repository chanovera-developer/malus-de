use malus_de_ui::surface;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, Image, Label, MenuButton, Orientation, PolicyType,
    Popover, PositionType, Scale, ScrolledWindow,
};
use malus_de_common::config::SoundConfig;
use malus_de_common::i18n::t;
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use crate::general_pane::make_pending_badge;
use crate::wifi_pane::{make_help_circle_button, make_popover_action_row, WIFI_CARD_SQUIRCLE_RADIUS};

pub const SOUND_PANEL_ID: &str = "sound";

const ALERT_SOUNDS: [(&str, &str); 9] = [
    ("Boop", "bell.oga"),
    ("Breeze", "message.oga"),
    ("Bubble", "message-new-instant.oga"),
    ("Crystal", "complete.oga"),
    ("Funk", "dialog-warning.oga"),
    ("Glass", "dialog-information.oga"),
    ("Hero", "device-added.oga"),
    ("Pop", "audio-volume-change.oga"),
    ("Sosumi", "alarm-clock-elapsed.oga"),
];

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

#[derive(Debug, Clone, PartialEq)]
pub struct AppAudioStreamInfo {
    pub index: u32,
    pub sink_index: Option<u32>,
    pub app_name: String,
    pub media_name: Option<String>,
    pub icon_name: String,
    pub volume_pct: f64,
    pub muted: bool,
    pub channels: Vec<(String, f64)>,
}

pub fn format_channel_label(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "front-left" | "left" => t("settings_sound.channel_left").to_string(),
        "front-right" | "right" => t("settings_sound.channel_right").to_string(),
        "front-center" | "center" => t("settings_sound.channel_center").to_string(),
        "mono" => t("settings_sound.channel_mono").to_string(),
        "lfe" | "subwoofer" => t("settings_sound.channel_subwoofer").to_string(),
        "rear-left" => t("settings_sound.channel_rear_left").to_string(),
        "rear-right" => t("settings_sound.channel_rear_right").to_string(),
        "rear-center" => t("settings_sound.channel_rear_center").to_string(),
        "side-left" => t("settings_sound.channel_side_left").to_string(),
        "side-right" => t("settings_sound.channel_side_right").to_string(),
        other => other.replace('-', " "),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PactlEventKind {
    Structural,
    Change,
}

fn classify_pactl_event(line: &str) -> Option<PactlEventKind> {
    let low = line.to_ascii_lowercase();
    let relevant = low.contains(" on sink-input ")
        || low.contains(" on sink ")
        || low.contains(" on source ")
        || low.contains(" on card ")
        || low.contains(" on server ");
    if !relevant {
        return None;
    }
    if low.contains("'new'") || low.contains("'remove'") || low.contains(" on server ") {
        Some(PactlEventKind::Structural)
    } else if low.contains("'change'") {
        Some(PactlEventKind::Change)
    } else {
        None
    }
}

struct SettingsPactlWatcher {
    stop: Arc<AtomicBool>,
    child_pid: Arc<Mutex<Option<u32>>>,
}

impl SettingsPactlWatcher {
    fn start(on_event: async_channel::Sender<PactlEventKind>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let child_pid: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));
        let stop_bg = stop.clone();
        let pid_bg = child_pid.clone();

        std::thread::spawn(move || {
            let Ok(mut child) = Command::new("pactl")
                .arg("subscribe")
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                return;
            };
            let pid = child.id();
            if let Ok(mut guard) = pid_bg.lock() {
                *guard = Some(pid);
            }
            if stop_bg.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            if let Some(stdout) = child.stdout.take() {
                let reader = BufReader::new(stdout);
                for line in reader.lines() {
                    if stop_bg.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(text) = line else { break };
                    if let Some(kind) = classify_pactl_event(&text) {
                        if on_event.send_blocking(kind).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            if let Ok(mut guard) = pid_bg.lock() {
                *guard = None;
            }
        });

        Self { stop, child_pid }
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = self.child_pid.lock() {
            if let Some(pid) = guard.take() {
                let _ = Command::new("kill")
                    .args(["-TERM", &pid.to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }
}

impl Drop for SettingsPactlWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug, Clone, Default)]
struct SoundSystemSnapshot {
    outputs: Vec<AudioDeviceInfo>,
    inputs: Vec<AudioDeviceInfo>,
    cards: Vec<AudioCardInfo>,
    app_streams: Vec<AppAudioStreamInfo>,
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

fn infer_app_stream_icon(raw_icon: &str, app_name: &str) -> String {
    let trimmed = raw_icon.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    let low = app_name.to_ascii_lowercase();
    if low.contains("firefox")
        || low.contains("chrome")
        || low.contains("chromium")
        || low.contains("brave")
        || low.contains("zen")
    {
        "web-browser-symbolic".to_string()
    } else if low.contains("spotify")
        || low.contains("vlc")
        || low.contains("mpv")
        || low.contains("rhythmbox")
    {
        "audio-x-generic-symbolic".to_string()
    } else if low.contains("discord")
        || low.contains("telegram")
        || low.contains("slack")
        || low.contains("zoom")
    {
        "chat-symbolic".to_string()
    } else if low.contains("steam") || low.contains("wine") || low.contains("proton") {
        "input-gaming-symbolic".to_string()
    } else {
        "multimedia-volume-control-symbolic".to_string()
    }
}

/// Parsea `pactl --format=json list sink-inputs` para el mezclador por aplicación.
pub fn parse_pactl_sink_inputs_json(raw_json: &str) -> Vec<AppAudioStreamInfo> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(raw_json)
    else {
        return Vec::new();
    };
    let mut streams = Vec::new();
    for item in items {
        let Some(index) = item.get("index").and_then(|v| v.as_u64()).map(|n| n as u32) else {
            continue;
        };
        let props = item.get("properties");
        let str_prop = |k: &str| {
            props
                .and_then(|p| p.get(k))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !is_null_placeholder(s))
        };
        if str_prop("node.virtual").as_deref() == Some("true") {
            continue;
        }
        let driver = item
            .get("driver")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if !driver.trim().is_empty() && is_null_audio_name(driver) {
            continue;
        }
        let role = str_prop("media.role")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if role == "event" || role == "test" {
            continue;
        }
        let binary = str_prop("application.process.binary")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(binary.as_str(), "pw-play" | "paplay" | "pw-cat") {
            continue;
        }
        if let Some(node_name) = str_prop("node.name") {
            let nl = node_name.to_ascii_lowercase();
            if is_null_audio_name(&nl)
                || nl.starts_with("loopback")
                || nl.starts_with("easyeffects_")
            {
                continue;
            }
        }

        let Some(app_name) = str_prop("application.name")
            .or_else(|| str_prop("node.name"))
            .or_else(|| str_prop("media.name"))
        else {
            continue;
        };
        if is_null_audio_name(&app_name) {
            continue;
        }
        let media_name = str_prop("media.name")
            .filter(|m| !m.eq_ignore_ascii_case(&app_name) && !is_null_audio_name(m));
        let raw_icon = str_prop("application.icon_name")
            .or_else(|| str_prop("media.icon_name"))
            .unwrap_or_default();
        let icon_name = infer_app_stream_icon(&raw_icon, &app_name);
        let muted = item.get("mute").and_then(|v| v.as_bool()).unwrap_or(false);
        let sink_index = item.get("sink").and_then(|v| v.as_u64()).map(|n| n as u32);

        let mut channels: Vec<(String, f64)> = Vec::new();
        if let Some(vol_map) = item.get("volume").and_then(|v| v.as_object()) {
            let ordered_keys: Vec<String> = item
                .get("channel_map")
                .and_then(|v| v.as_str())
                .map(|cm| {
                    cm.split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                })
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| vol_map.keys().cloned().collect());

            for key in ordered_keys {
                if let Some(pct) = vol_map
                    .get(&key)
                    .and_then(|ch| ch.get("value_percent"))
                    .and_then(|v| v.as_str())
                    .and_then(parse_percent_str)
                {
                    channels.push((key, pct.clamp(0.0, 150.0)));
                }
            }
            if channels.is_empty() {
                for (key, ch) in vol_map {
                    if let Some(pct) = ch
                        .get("value_percent")
                        .and_then(|v| v.as_str())
                        .and_then(parse_percent_str)
                    {
                        channels.push((key.clone(), pct.clamp(0.0, 150.0)));
                    }
                }
            }
        }
        let volume_pct = if channels.is_empty() {
            100.0
        } else {
            (channels.iter().map(|(_, v)| *v).sum::<f64>() / channels.len() as f64)
                .clamp(0.0, 150.0)
        };

        streams.push(AppAudioStreamInfo {
            index,
            sink_index,
            app_name,
            media_name,
            icon_name,
            volume_pct,
            muted,
            channels,
        });
    }
    streams.sort_by(|a, b| {
        a.app_name
            .to_ascii_lowercase()
            .cmp(&b.app_name.to_ascii_lowercase())
            .then_with(|| a.index.cmp(&b.index))
    });
    streams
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

    let app_streams = malus_de_common::audio::pactl_command()
        .args(["--format=json", "list", "sink-inputs"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            let raw = String::from_utf8_lossy(&o.stdout);
            parse_pactl_sink_inputs_json(&raw)
        })
        .unwrap_or_default();

    SoundSystemSnapshot {
        outputs,
        inputs,
        cards,
        app_streams,
        linked_bt_audio: Vec::new(),
    }
}

fn apply_app_stream_volume(index: u32, pct: f64) {
    let clamped = pct.round().clamp(0.0, 150.0) as u32;
    std::thread::spawn(move || {
        let _ = Command::new("pactl")
            .args([
                "set-sink-input-volume",
                &index.to_string(),
                &format!("{clamped}%"),
            ])
            .status();
    });
}

fn apply_app_stream_channel_volumes(index: u32, channel_pcts: Vec<f64>) {
    if channel_pcts.is_empty() {
        return;
    }
    let args_pct: Vec<String> = channel_pcts
        .into_iter()
        .map(|v| format!("{}%", v.round().clamp(0.0, 150.0) as u32))
        .collect();
    std::thread::spawn(move || {
        let mut cmd = Command::new("pactl");
        cmd.arg("set-sink-input-volume").arg(index.to_string());
        for pct in &args_pct {
            cmd.arg(pct);
        }
        let _ = cmd.status();
    });
}

fn apply_app_stream_mute(index: u32, muted: bool) {
    std::thread::spawn(move || {
        let _ = Command::new("pactl")
            .args([
                "set-sink-input-mute",
                &index.to_string(),
                if muted { "1" } else { "0" },
            ])
            .status();
    });
}

fn apply_sink_volume_and_balance(sink_name: String, master_pct: f64, balance: f64) {
    let (left, right) = channel_volumes_for_balance(master_pct, balance);
    std::thread::spawn(move || {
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
    std::thread::spawn(move || {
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

fn resolve_alert_sound_file(alert_name: &str) -> Option<PathBuf> {
    let file_name = ALERT_SOUNDS
        .iter()
        .find(|(label, _)| label.eq_ignore_ascii_case(alert_name))
        .map(|(_, f)| *f)
        .unwrap_or("bell.oga");

    let base_dirs = [
        "/usr/share/sounds/freedesktop/stereo",
        "/usr/share/sounds/gnome/default/alerts",
    ];
    for dir in base_dirs {
        let candidate = PathBuf::from(dir).join(file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let fallback = PathBuf::from("/usr/share/sounds/freedesktop/stereo/bell.oga");
    fallback.is_file().then_some(fallback)
}

fn play_alert_preview(alert_name: String, volume_pct: f64, effects_device: String) {
    let Some(path) = resolve_alert_sound_file(&alert_name) else {
        if let Some(display) = gtk4::gdk::Display::default() {
            display.beep();
        }
        return;
    };
    let clamped_pct = volume_pct.clamp(0.0, 100.0);
    std::thread::spawn(move || {
        let pa_vol = ((clamped_pct / 100.0) * 65536.0).round() as u32;
        let mut cmd = Command::new("paplay");
        cmd.arg(format!("--volume={}", pa_vol));
        if !effects_device.trim().is_empty() {
            cmd.arg(format!("--device={}", effects_device));
        }
        cmd.arg(&path);
        if matches!(cmd.status(), Ok(s) if s.success()) {
            return;
        }
        let mut pw = Command::new("pw-play");
        pw.arg(format!("--volume={:.2}", clamped_pct / 100.0));
        if !effects_device.trim().is_empty() {
            pw.arg("--target").arg(&effects_device);
        }
        pw.arg(&path);
        let _ = pw.status();
    });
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
    let alert_lbl = Label::builder()
        .label(&cfg.borrow().alert_sound)
        .css_classes(["wifi-row-title"])
        .valign(Align::Center)
        .build();
    let alert_menu = build_alert_sound_popover(&alert_lbl, &cfg);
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
            let guard = c.borrow();
            play_alert_preview(
                guard.alert_sound.clone(),
                guard.alert_volume,
                guard.effects_device.clone(),
            );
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
        .has_arrow(false)
        .autohide(true)
        .css_classes(["wifi-menu-popover"])
        .child(&effects_dev_pop_box)
        .build();
    let effects_dev_menu_btn = build_inline_menu_button(&effects_dev_lbl, &effects_dev_popover);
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
        alert_vol_slider.connect_value_changed(move |s| {
            let val = s.value().clamp(0.0, 100.0);
            c.borrow_mut().alert_volume = val;
            let _ = c.borrow().save();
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

    // 1.5 Reproducir los sonidos de la interfaz de usuario (Por implementar)
    effects_card.append(&make_sound_pending_switch_row(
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
    pane.append(
        &Label::builder()
            .label(t("settings_sound.section_output_input"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .margin_start(2)
            .build(),
    );

    // Control segmentado Salida | Entrada
    let seg_track = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .homogeneous(true)
        .spacing(2)
        .hexpand(true)
        .css_classes(["bat-segmented-track"])
        .build();
    let btn_output_tab = Button::builder()
        .label(t("settings_sound.tab_output"))
        .css_classes(["bat-seg-tab", "bat-seg-tab-active"])
        .has_frame(false)
        .hexpand(true)
        .build();
    let btn_input_tab = Button::builder()
        .label(t("settings_sound.tab_input"))
        .css_classes(["bat-seg-tab"])
        .has_frame(false)
        .hexpand(true)
        .build();
    seg_track.append(&btn_output_tab);
    seg_track.append(&btn_input_tab);
    pane.append(&seg_track);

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
        .has_arrow(false)
        .autohide(true)
        .css_classes(["wifi-menu-popover"])
        .child(&profile_pop_box)
        .build();
    let profile_menu_btn = build_inline_menu_button(&profile_val_lbl, &profile_popover);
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
    level_row.append(
        &Label::builder()
            .label(t("settings_sound.input_level"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );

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
    let (help_wrap, help_btn) = make_help_circle_button(t("settings_sound.help_tooltip"));
    let help_pop = Popover::builder()
        .has_arrow(true)
        .autohide(true)
        .css_classes(["wifi-menu-popover"])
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
        out_vol_slider.connect_value_changed(move |s| {
            if sync_c.get() {
                return;
            }
            let vol = s.value().clamp(0.0, 100.0);
            let bal = bal_c.value().clamp(-1.0, 1.0);
            let sink_name = {
                let mut guard = snap_c.borrow_mut();
                if let Some(dev) = guard.outputs.iter_mut().find(|d| d.is_default) {
                    dev.volume_pct = vol;
                    dev.balance = bal;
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
        let vol_c = out_vol_slider.clone();
        balance_slider.connect_value_changed(move |s| {
            if sync_c.get() {
                return;
            }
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
        in_vol_slider.connect_value_changed(move |s| {
            if sync_c.get() {
                return;
            }
            let vol = s.value().clamp(0.0, 100.0);
            let source_name = {
                let mut guard = snap_c.borrow_mut();
                if let Some(dev) = guard.inputs.iter_mut().find(|d| d.is_default) {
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

    // Control del medidor VU en vivo del micrófono (solo activo en la pestaña Entrada y mientras el panel está visible)
    let mic_meter_stop: Rc<RefCell<Option<Arc<AtomicBool>>>> = Rc::new(RefCell::new(None));
    let stop_mic_meter: Rc<dyn Fn()> = {
        let stop_slot = mic_meter_stop.clone();
        let segs = level_segments.clone();
        Rc::new(move || {
            if let Some(flag) = stop_slot.borrow_mut().take() {
                flag.store(true, Ordering::Relaxed);
            }
            for seg in segs.iter() {
                seg.remove_css_class("sound-level-seg-active");
                seg.remove_css_class("sound-level-seg-peak");
            }
        })
    };
    let start_mic_meter: Rc<dyn Fn()> = {
        let stop_slot = mic_meter_stop.clone();
        let stop_prev = stop_mic_meter.clone();
        let segs = level_segments.clone();
        let snap_c = snapshot.clone();
        Rc::new(move || {
            stop_prev();
            let stop_flag = Arc::new(AtomicBool::new(false));
            let level_atomic = Arc::new(AtomicU32::new(0));
            *stop_slot.borrow_mut() = Some(stop_flag.clone());

            let source_name = snap_c
                .borrow()
                .inputs
                .iter()
                .find(|d| d.is_default)
                .map(|d| d.name.clone())
                .filter(|n| !n.is_empty() && !n.starts_with('@'));

            let stop_bg = stop_flag.clone();
            let lvl_bg = level_atomic.clone();
            std::thread::spawn(move || {
                let mut cmd = Command::new("parec");
                cmd.args([
                    "--format=s16le",
                    "--channels=1",
                    "--rate=8000",
                    "--latency-msec=50",
                ]);
                if let Some(ref src) = source_name {
                    cmd.args(["-d", src]);
                }
                cmd.stdout(Stdio::piped()).stderr(Stdio::null());
                let Ok(mut child) = cmd.spawn() else {
                    return;
                };
                let Some(mut stdout) = child.stdout.take() else {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                };
                let mut buf = [0u8; 800]; // 50ms a 8kHz mono s16le
                let mut smoothed = 0.0_f64;
                while !stop_bg.load(Ordering::Relaxed) {
                    match stdout.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let raw = rms_level_from_pcm_s16le(&buf[..n]);
                            smoothed = if raw > smoothed {
                                smoothed * 0.35 + raw * 0.65
                            } else {
                                smoothed * 0.72 + raw * 0.28
                            };
                            lvl_bg.store(
                                (smoothed * 1000.0).round().clamp(0.0, 1000.0) as u32,
                                Ordering::Relaxed,
                            );
                        }
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            });

            let stop_ui = stop_flag;
            let lvl_ui = level_atomic;
            let segs_ui = segs.clone();
            glib::timeout_add_local(std::time::Duration::from_millis(60), move || {
                if stop_ui.load(Ordering::Relaxed) {
                    return glib::ControlFlow::Break;
                }
                let level = lvl_ui.load(Ordering::Relaxed) as f64 / 1000.0;
                let lit = (level * segs_ui.len() as f64).round() as usize;
                for (i, seg) in segs_ui.iter().enumerate() {
                    if i < lit {
                        if i >= 12 {
                            seg.remove_css_class("sound-level-seg-active");
                            seg.add_css_class("sound-level-seg-peak");
                        } else {
                            seg.remove_css_class("sound-level-seg-peak");
                            seg.add_css_class("sound-level-seg-active");
                        }
                    } else {
                        seg.remove_css_class("sound-level-seg-active");
                        seg.remove_css_class("sound-level-seg-peak");
                    }
                }
                glib::ControlFlow::Continue
            });
        })
    };

    // Detener medidor del micrófono si el usuario abandona el panel o cierra Ajustes
    {
        let stop_c = stop_mic_meter.clone();
        scrolled.connect_unmap(move |_| {
            stop_c();
        });
    }

    // Reconstrucción reactiva de tabla de dispositivos + controles + perfiles + mezclador
    let refresh_trigger: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let last_local_mixer_write = Rc::new(RefCell::new(
        std::time::Instant::now() - std::time::Duration::from_secs(5),
    ));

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
        let last_write_c = last_local_mixer_write.clone();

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
                let (item_wrap, item_btn) = make_popover_action_row(&label, is_sel, None);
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
                eff_pop_box_c.append(&item_wrap);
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
                    let (item_wrap, item_btn) =
                        make_popover_action_row(&prof.description, is_sel, None);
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
                    prof_pop_box_c.append(&item_wrap);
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

                    let icon = Image::builder()
                        .icon_name(&stream.icon_name)
                        .pixel_size(18)
                        .css_classes(["sound-mixer-app-icon"])
                        .valign(Align::Center)
                        .build();
                    row.append(&icon);

                    let title_col = GtkBox::builder()
                        .orientation(Orientation::Vertical)
                        .spacing(1)
                        .hexpand(true)
                        .valign(Align::Center)
                        .build();
                    title_col.append(
                        &Label::builder()
                            .label(&stream.app_name)
                            .css_classes(["wifi-row-title"])
                            .xalign(0.0)
                            .ellipsize(gtk4::pango::EllipsizeMode::End)
                            .build(),
                    );
                    if let Some(ref media) = stream.media_name {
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
                    app_slider.set_value(stream.volume_pct.clamp(0.0, 100.0));
                    app_slider.set_css_classes(&["bat-limit-slider"]);
                    malus_de_ui::range::style(&app_slider);

                    let pct_lbl = Label::builder()
                        .label(if stream.muted {
                            t("settings_sound.mute").to_string()
                        } else {
                            format!("{}%", stream.volume_pct.round() as i32)
                        })
                        .css_classes(["sound-mixer-pct-label"])
                        .xalign(1.0)
                        .valign(Align::Center)
                        .build();

                    row.append(&mute_btn);
                    row.append(&app_slider);
                    row.append(&pct_lbl);

                    let has_multi_channels = stream.channels.len() >= 2;
                    let channels_unbalanced = has_multi_channels
                        && (stream
                            .channels
                            .iter()
                            .map(|(_, v)| *v)
                            .fold(f64::NEG_INFINITY, f64::max)
                            - stream
                                .channels
                                .iter()
                                .map(|(_, v)| *v)
                                .fold(f64::INFINITY, f64::min))
                            >= 2.0;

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
                                    .label(&format_channel_label(ch_name))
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
                                    apply_app_stream_mute(stream_id, false);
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
                                apply_app_stream_channel_volumes(stream_id, updated);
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
                            .sink_index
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
                            .has_arrow(false)
                            .autohide(true)
                            .css_classes(["wifi-menu-popover"])
                            .child(&route_pop_box)
                            .build();
                        for dev in &snap.outputs {
                            let is_sel = stream
                                .sink_index
                                .is_some_and(|s_idx| dev.index == Some(s_idx));
                            let (item_wrap, item_btn) =
                                make_popover_action_row(&dev.description, is_sel, None);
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
                                    let _ = Command::new("pactl")
                                        .args(["move-sink-input", &stream_id.to_string(), &s_bg])
                                        .status();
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
                            route_pop_box.append(&item_wrap);
                        }
                        let route_btn = build_inline_menu_button(&route_val_lbl, &route_popover);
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
                                apply_app_stream_mute(stream_id, false);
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
                            apply_app_stream_volume(stream_id, val);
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
                            apply_app_stream_mute(stream_id, next);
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

    // Cambio de pestaña Salida / Entrada
    {
        let tab_c = active_tab.clone();
        let btn_out = btn_output_tab.clone();
        let btn_in = btn_input_tab.clone();
        let render_c = render_ui.clone();
        let stop_m = stop_mic_meter.clone();
        btn_output_tab.connect_clicked(move |_| {
            if tab_c.get() == IoTab::Output {
                return;
            }
            tab_c.set(IoTab::Output);
            btn_out.add_css_class("bat-seg-tab-active");
            btn_in.remove_css_class("bat-seg-tab-active");
            stop_m();
            render_c();
        });
    }
    {
        let tab_c = active_tab.clone();
        let btn_out = btn_output_tab.clone();
        let btn_in = btn_input_tab.clone();
        let render_c = render_ui.clone();
        let start_m = start_mic_meter.clone();
        btn_input_tab.connect_clicked(move |_| {
            if tab_c.get() == IoTab::Input {
                return;
            }
            tab_c.set(IoTab::Input);
            btn_in.add_css_class("bat-seg-tab-active");
            btn_out.remove_css_class("bat-seg-tab-active");
            render_c();
            start_m();
        });
    }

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
                        start_ui();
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
    let pactl_watcher: Rc<RefCell<Option<SettingsPactlWatcher>>> = Rc::new(RefCell::new(None));
    {
        let pw_c = pactl_watcher.clone();
        let rf_c = refresher.clone();
        let lw_c = last_local_mixer_write.clone();
        let sc_weak = scrolled.downgrade();
        scrolled.connect_map(move |_| {
            if pw_c.borrow().is_some() {
                return;
            }
            let (tx, rx) = async_channel::bounded::<PactlEventKind>(32);
            let watcher = SettingsPactlWatcher::start(tx);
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
                    if matches!(kind, PactlEventKind::Change)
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

fn build_inline_menu_button(value_label: &Label, popover: &Popover) -> MenuButton {
    let content = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    content.append(value_label);

    let arrows_pill = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["wifi-chevron-pill"])
        .valign(Align::Center)
        .halign(Align::Center)
        .build();
    arrows_pill.append(
        &Image::builder()
            .icon_name("pan-up-symbolic")
            .pixel_size(11)
            .css_classes(["wifi-chevron-icon"])
            .build(),
    );
    content.append(&arrows_pill);

    MenuButton::builder()
        .child(&content)
        .popover(popover)
        .css_classes(["wifi-inline-dropdown"])
        .has_frame(false)
        .valign(Align::Center)
        .build()
}

fn build_alert_sound_popover(value_label: &Label, cfg: &Rc<RefCell<SoundConfig>>) -> MenuButton {
    let pop_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .build();
    let popover = Popover::builder()
        .has_arrow(false)
        .autohide(true)
        .css_classes(["wifi-menu-popover"])
        .child(&pop_box)
        .build();

    let current = cfg.borrow().alert_sound.clone();
    for (name, _) in ALERT_SOUNDS {
        let is_active = name.eq_ignore_ascii_case(&current);
        let (item_wrap, item_btn) = make_popover_action_row(name, is_active, None);
        let c = cfg.clone();
        let lbl = value_label.clone();
        let pop = popover.clone();
        item_btn.connect_clicked(move |_| {
            let (vol, dev) = {
                let mut guard = c.borrow_mut();
                guard.alert_sound = name.to_string();
                let _ = guard.save();
                (guard.alert_volume, guard.effects_device.clone())
            };
            lbl.set_label(name);
            pop.popdown();
            play_alert_preview(name.to_string(), vol, dev);
        });
        pop_box.append(&item_wrap);
    }

    build_inline_menu_button(value_label, &popover)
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

fn make_sound_pending_switch_row(
    title: &str,
    initial: bool,
    on_toggle: impl Fn(bool) + 'static,
) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .build();

    let left = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    left.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .build(),
    );
    left.append(&make_pending_badge());
    row.append(&left);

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
    fn parse_pactl_sink_inputs_and_pcm_rms_work() {
        let sample = r#"[
            {
                "index": 99,
                "sink": 52,
                "mute": false,
                "channel_map": "front-left,front-right",
                "volume": {
                    "front-left": { "value_percent": "60%" },
                    "front-right": { "value_percent": "68%" }
                },
                "properties": {
                    "application.name": "Discord",
                    "media.name": "Voice"
                }
            },
            {
                "index": 100,
                "mute": false,
                "volume": { "mono": { "value_percent": "100%" } },
                "properties": {
                    "application.name": "(null)",
                    "media.name": "null"
                }
            }
        ]"#;
        let streams = parse_pactl_sink_inputs_json(sample);
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].app_name, "Discord");
        assert_eq!(streams[0].sink_index, Some(52));
        assert_eq!(streams[0].icon_name, "chat-symbolic");
        assert!((streams[0].volume_pct - 64.0).abs() < 0.01);
        assert_eq!(streams[0].channels.len(), 2);
        assert_eq!(streams[0].channels[0].0, "front-left");
        assert!((streams[0].channels[0].1 - 60.0).abs() < 0.01);
        assert_eq!(streams[0].channels[1].0, "front-right");
        assert!((streams[0].channels[1].1 - 68.0).abs() < 0.01);
        assert_eq!(format_channel_label("front-left"), "Izquierdo");
        assert_eq!(format_channel_label("front-right"), "Derecho");
        assert_eq!(
            classify_pactl_event("Event 'remove' on sink-input #99"),
            Some(PactlEventKind::Structural)
        );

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

//! Tipos y preferencias compartidas de **Teléfono Android** (ADR 0019):
//! - Duplicación de pantalla (`adb` + `scrcpy`)
//! - Cámara del teléfono como webcam (`v4l2loopback` + respaldo PipeWire)
//! - Continuidad con el protocolo KDE Connect nativo en Rust

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Transporte por el que ADB ve conectado el teléfono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdbTransport {
    Usb,
    Wifi,
}

/// Teléfono Android detectado por `adb track-devices` / `adb devices -l`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AndroidAdbDevice {
    pub serial: String,
    /// Estado ADB: `device`, `unauthorized`, `offline`, etc.
    pub state: String,
    pub model: String,
    pub transport: AdbTransport,
    #[serde(default)]
    pub mirroring_active: bool,
    #[serde(default)]
    pub camera_active: bool,
}

/// Estado resumido del subsistema ADB/scrcpy (devuelto por `GetAndroidStatusJson`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AndroidMirrorStatus {
    pub adb_available: bool,
    pub scrcpy_available: bool,
    pub devices: Vec<AndroidAdbDevice>,
    #[serde(default)]
    pub wireless_pairing_active: bool,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// Lado de cámara del teléfono para usar como webcam.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PhoneCameraFacing {
    #[default]
    Back,
    Front,
}

impl PhoneCameraFacing {
    pub fn as_str(self) -> &'static str {
        match self {
            PhoneCameraFacing::Back => "back",
            PhoneCameraFacing::Front => "front",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("front") {
            PhoneCameraFacing::Front
        } else {
            PhoneCameraFacing::Back
        }
    }
}

/// Estado del módulo de cámara virtual `v4l2loopback`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum V4l2LoopbackState {
    Ready,
    #[default]
    ModuleMissing,
    SecureBootBlocked,
    DeviceMissing,
}

/// Backend activo de la cámara del teléfono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PhoneCameraBackend {
    #[default]
    None,
    V4l2,
    PipeWire,
}

/// Archivo efímero bajo `$XDG_RUNTIME_DIR/malus-de/` que señala que la cámara del teléfono está
/// emitiendo por PipeWire (sin `v4l2loopback`) para el indicador de privacidad de la barra.
pub const PHONE_CAMERA_MARKER_FILE: &str = "phone-camera.active";

/// Directorio en tiempo de ejecución donde vive el marcador de la cámara del teléfono.
pub fn phone_camera_marker_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(|d| std::path::PathBuf::from(d).join("malus-de"))
}

/// Ruta completa al marcador efímero de cámara del teléfono en modo PipeWire.
pub fn phone_camera_marker_path() -> Option<std::path::PathBuf> {
    Some(phone_camera_marker_dir()?.join(PHONE_CAMERA_MARKER_FILE))
}

/// Estado vivo de la cámara del teléfono como webcam (`GetPhoneCameraStatusJson`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PhoneCameraStatus {
    pub active: bool,
    pub device_serial: Option<String>,
    pub backend: PhoneCameraBackend,
    pub v4l2_device: Option<String>,
    pub v4l2_state: V4l2LoopbackState,
    pub pipewire_fallback_available: bool,
    pub mic_active: bool,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// Estado de un teléfono descubierto o emparejado por KDE Connect (`ListKdeConnectDevicesJson`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdeConnectDeviceInfo {
    pub device_id: String,
    pub name: String,
    pub device_type: String,
    pub paired: bool,
    pub reachable: bool,
    pub pending_incoming_pair: bool,
    pub cert_fingerprint: String,
    /// Clave de verificación humana compartida (SHA-256 ordenada de ambos certificados) durante emparejamiento.
    #[serde(default)]
    pub verification_key: String,
    /// Nivel de batería (`0..=100`), o `-1` si aún no se recibió.
    #[serde(default = "default_unknown_battery")]
    pub battery_charge: i32,
    #[serde(default)]
    pub battery_charging: bool,
    #[serde(default)]
    pub now_playing_title: Option<String>,
    #[serde(default)]
    pub now_playing_artist: Option<String>,
    #[serde(default)]
    pub now_playing_playing: bool,
}

fn default_unknown_battery() -> i32 {
    -1
}

/// Estado global del motor KDE Connect dentro de `malus-de-link`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KdeConnectStatus {
    pub enabled: bool,
    pub running: bool,
    /// `true` si `kdeconnectd` o GSConnect ya ocupan el puerto 1716 o el bus `org.kde.kdeconnect`.
    pub conflict_detected: bool,
    pub conflict_reason: Option<String>,
    pub our_device_id: String,
    pub our_device_name: String,
    pub devices: Vec<KdeConnectDeviceInfo>,
}

/// Preferencias persistidas de Teléfono Android (`~/.config/malus-de/phone-settings.toml`, `0600`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneContinuityPrefs {
    #[serde(default = "default_true")]
    pub kdeconnect_enabled: bool,
    #[serde(default = "default_true")]
    pub share_clipboard: bool,
    #[serde(default = "default_true")]
    pub sync_notifications: bool,
    #[serde(default = "default_true")]
    pub sync_media: bool,
    #[serde(default)]
    pub mirror_turn_off_screen: bool,
    #[serde(default)]
    pub camera_facing: PhoneCameraFacing,
    /// `0` = 1080p, `1` = 720p
    #[serde(default)]
    pub camera_resolution_idx: u8,
    /// `30` o `60`
    #[serde(default = "default_30")]
    pub camera_fps: u32,
    #[serde(default)]
    pub camera_mic_enabled: bool,
}

fn default_true() -> bool {
    true
}

fn default_30() -> u32 {
    30
}

impl Default for PhoneContinuityPrefs {
    fn default() -> Self {
        Self {
            kdeconnect_enabled: true,
            share_clipboard: true,
            sync_notifications: true,
            sync_media: true,
            mirror_turn_off_screen: false,
            camera_facing: PhoneCameraFacing::Back,
            camera_resolution_idx: 0,
            camera_fps: 30,
            camera_mic_enabled: false,
        }
    }
}

impl PhoneContinuityPrefs {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/phone-settings.toml")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|raw| toml::from_str::<Self>(&raw).ok())
            .map(|mut p| {
                p.camera_fps = if p.camera_fps >= 60 { 60 } else { 30 };
                p.camera_resolution_idx = p.camera_resolution_idx.min(1);
                p
            })
            .unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&Self::config_path())
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let raw = toml::to_string_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("toml.tmp");
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
        f.write_all(raw.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    }

    pub fn camera_dimensions(&self) -> (u32, u32) {
        if self.camera_resolution_idx == 1 {
            (1280, 720)
        } else {
            (1920, 1080)
        }
    }
}

/// Valida un número de serie ADB (USB o `host:puerto` Wi-Fi) para impedir inyección de flags.
pub fn is_valid_adb_serial(serial: &str) -> bool {
    let s = serial.trim();
    if s.is_empty() || s.len() > 128 || s.starts_with('-') {
        return false;
    }
    s.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'_' | b'-' | b'[' | b']')
    })
}

/// Valida un `deviceId` de KDE Connect (caracteres alfanuméricos, guiones y guiones bajos).
pub fn is_valid_kdeconnect_id(id: &str) -> bool {
    let s = id.trim();
    if s.len() < 4 || s.len() > 128 || s.starts_with('-') {
        return false;
    }
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Valida una dirección `IP:puerto` de depuración inalámbrica Android.
pub fn is_valid_adb_host_port(addr: &str) -> bool {
    let s = addr.trim();
    if s.is_empty() || s.len() > 96 || s.starts_with('-') {
        return false;
    }
    let Some((host, port_str)) = s.rsplit_once(':') else {
        return false;
    };
    let Ok(port) = port_str.parse::<u16>() else {
        return false;
    };
    if port == 0 {
        return false;
    }
    host.parse::<std::net::IpAddr>().is_ok()
        || (!host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_adb_serials_host_ports_and_kdeconnect_ids() {
        assert!(is_valid_adb_serial("R5CT123456A"));
        assert!(is_valid_adb_serial("192.168.1.44:37421"));
        assert!(is_valid_adb_serial("adb-R5CT123456A-aBcDeF._adb-tls-connect._tcp"));
        assert!(!is_valid_adb_serial(""));
        assert!(!is_valid_adb_serial("--help"));
        assert!(!is_valid_adb_serial("abc;rm -rf /"));
        assert!(!is_valid_adb_serial("abc\ndef"));

        assert!(is_valid_adb_host_port("192.168.1.50:41235"));
        assert!(!is_valid_adb_host_port("192.168.1.50"));
        assert!(!is_valid_adb_host_port("192.168.1.50:0"));
        assert!(!is_valid_adb_host_port("-evil:5555"));

        assert!(is_valid_kdeconnect_id("a1b2c3d4_e5f6_7890"));
        assert!(!is_valid_kdeconnect_id("../etc/passwd"));
        assert!(!is_valid_kdeconnect_id("-flag"));
    }

    #[test]
    fn phone_prefs_roundtrip_uses_0600_permissions() {
        let dir = std::env::temp_dir().join(format!("malus-phone-prefs-{}", std::process::id()));
        let path = dir.join("phone-settings.toml");
        let prefs = PhoneContinuityPrefs {
            kdeconnect_enabled: true,
            share_clipboard: false,
            sync_notifications: true,
            sync_media: false,
            mirror_turn_off_screen: true,
            camera_facing: PhoneCameraFacing::Front,
            camera_resolution_idx: 1,
            camera_fps: 60,
            camera_mic_enabled: true,
        };
        prefs.save_to(&path).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let loaded = PhoneContinuityPrefs::load_from(&path);
        assert_eq!(loaded, prefs);
        assert_eq!(loaded.camera_dimensions(), (1280, 720));
        let _ = fs::remove_dir_all(&dir);
    }
}

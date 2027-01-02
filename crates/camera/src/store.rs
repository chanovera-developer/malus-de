//! Preferencias persistentes de Cámara (`~/.config/malus-de/camera.toml`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::devices::Resolution;
use crate::filters::ColorFilter;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraPrefs {
    #[serde(default = "default_true")]
    pub mirror: bool,
    #[serde(default)]
    pub show_grid: bool,
    #[serde(default)]
    pub timer_secs: u8,
    #[serde(default = "default_true")]
    pub mic_enabled: bool,
    #[serde(default)]
    pub filter: ColorFilter,
    #[serde(default)]
    pub preferred_device: Option<String>,
    #[serde(default)]
    pub preferred_width: Option<u32>,
    #[serde(default)]
    pub preferred_height: Option<u32>,
}

const fn default_true() -> bool {
    true
}

impl Default for CameraPrefs {
    fn default() -> Self {
        Self {
            mirror: true,
            show_grid: false,
            timer_secs: 0,
            mic_enabled: true,
            filter: ColorFilter::Normal,
            preferred_device: None,
            preferred_width: None,
            preferred_height: None,
        }
    }
}

impl CameraPrefs {
    pub fn preferred_resolution(&self) -> Option<Resolution> {
        match (self.preferred_width, self.preferred_height) {
            (Some(w), Some(h)) if w >= 320 && h >= 180 => Some(Resolution::new(w, h)),
            _ => None,
        }
    }

    pub fn set_preferred_resolution(&mut self, res: Resolution) {
        self.preferred_width = Some(res.width);
        self.preferred_height = Some(res.height);
    }

    pub fn cycle_timer(&mut self) -> u8 {
        self.timer_secs = match self.timer_secs {
            0 => 3,
            3 => 10,
            _ => 0,
        };
        self.timer_secs
    }
}

pub fn config_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let p = PathBuf::from(xdg);
        if p.file_name().is_some_and(|n| n == "malus-de") {
            return p.join("camera.toml");
        }
        return p.join("malus-de").join("camera.toml");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config/malus-de/camera.toml")
}

pub fn load() -> CameraPrefs {
    let path = config_path();
    let Ok(raw) = std::fs::read_to_string(path) else {
        return CameraPrefs::default();
    };
    let mut prefs: CameraPrefs = toml::from_str(&raw).unwrap_or_default();
    if !matches!(prefs.timer_secs, 0 | 3 | 10) {
        prefs.timer_secs = 0;
    }
    prefs
}

pub fn save(prefs: &CameraPrefs) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = toml::to_string_pretty(prefs) {
        let _ = std::fs::write(path, text);
    }
}

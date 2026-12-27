//! Night Shift: colores más cálidos (`~/.config/malus-de/night-shift.toml`). Lo aplica el compositor
//! en la curva de gamma de cada pantalla.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightShiftConfig {
    pub enabled: bool,
    /// Temperatura de color en kelvin.
    pub temperature: u32,
}

impl Default for NightShiftConfig {
    fn default() -> Self {
        Self { enabled: false, temperature: 4000 }
    }
}

impl NightShiftConfig {
    /// De «más cálidos» a «menos cálidos».
    pub const MIN_TEMPERATURE: u32 = 2700;
    pub const MAX_TEMPERATURE: u32 = 5500;

    fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/night-shift.toml")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    fn load_from(path: &Path) -> Self {
        let mut cfg: Self = std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| toml::from_str(&raw).ok())
            .unwrap_or_default();
        cfg.temperature = cfg.temperature.clamp(Self::MIN_TEMPERATURE, Self::MAX_TEMPERATURE);
        cfg
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let raw = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, raw)
    }

    /// Lo que hay que multiplicar cada canal (rojo, verde, azul); `[1, 1, 1]` si está apagado.
    pub fn channel_gains(&self) -> [f64; 3] {
        if self.enabled {
            white_point(self.temperature)
        } else {
            [1.0; 3]
        }
    }
}

/// Blanco de un cuerpo negro a `kelvin`, con el canal mayor a 1 y 6500 K como blanco neutro
/// (aproximación de Tanner Helland).
fn white_point(kelvin: u32) -> [f64; 3] {
    let raw = |kelvin: f64| {
        let t = kelvin / 100.0;
        let green = 99.470_802_586_1 * t.ln() - 161.119_568_166_1;
        let blue = if t <= 19.0 { 0.0 } else { 138.517_731_223_1 * (t - 10.0).ln() - 305.044_792_730_7 };
        [255.0, green.clamp(0.0, 255.0), blue.clamp(0.0, 255.0)]
    };
    let (own, neutral) = (raw(f64::from(kelvin.min(6500))), raw(6500.0));
    std::array::from_fn(|i| (own[i] / neutral[i]).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_and_neutral_leave_the_colours_alone() {
        assert_eq!(NightShiftConfig::default().channel_gains(), [1.0; 3]);
        assert!(white_point(6500).iter().all(|g| (g - 1.0).abs() < 1e-9));
    }

    #[test]
    fn warmer_means_less_blue_than_green_and_red_untouched() {
        let mut previous = [0.0; 3];
        for temperature in [2700, 3400, 4000, 5500] {
            let gains = NightShiftConfig { enabled: true, temperature }.channel_gains();
            assert_eq!(gains[0], 1.0);
            assert!(gains[1] < 1.0 && gains[2] < gains[1], "{temperature}: {gains:?}");
            assert!(gains[2] > previous[2] && gains[1] > previous[1], "{temperature}: {gains:?}");
            previous = gains;
        }
    }

    #[test]
    fn a_broken_or_out_of_range_file_is_harmless() {
        let path = std::env::temp_dir().join(format!("malus-night-shift-{}.toml", std::process::id()));
        std::fs::write(&path, "enabled = true\ntemperature = 90").unwrap();
        let cfg = NightShiftConfig::load_from(&path);
        assert_eq!(cfg, NightShiftConfig { enabled: true, temperature: 2700 });
        std::fs::write(&path, "no es toml").unwrap();
        assert_eq!(NightShiftConfig::load_from(&path), NightShiftConfig::default());
        let _ = std::fs::remove_file(&path);
    }
}

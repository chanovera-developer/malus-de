//! Luz del teclado: se apaga tras un rato sin usarlo y, si hay sensor de luz ambiental, se enciende
//! solo cuando hace falta. En un equipo sin una cosa u otra no hace nada.

use crate::state::MalusState;
use malus_de_common::config::{read_keyboard_backlight_pct, set_keyboard_backlight_pct, KeyboardPrefsConfig};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SAMPLE_EVERY: Duration = Duration::from_secs(3);
/// Por debajo de esto cuesta ver las teclas; el margen evita que parpadee en el límite.
const DARK_LUX: f64 = 30.0;
const BRIGHT_LUX: f64 = 60.0;

#[derive(Debug, Default)]
pub struct KeyboardLight {
    /// `None` hasta la primera comprobación.
    present: Option<bool>,
    sensor: Option<PathBuf>,
    sampled_at: Option<Instant>,
    /// Nivel que tenía antes de apagarla por inactividad.
    before_idle: Option<f64>,
    dark: Option<bool>,
}

impl KeyboardLight {
    pub fn prefs_changed(&mut self) {
        self.dark = None;
        self.sampled_at = None;
    }

    fn is_present(&mut self) -> bool {
        if self.present.is_none() {
            self.present = Some(read_keyboard_backlight_pct().is_some());
            self.sensor = light_sensor();
        }
        self.present == Some(true)
    }

    /// `idle`: tiempo sin usar el teclado ni el puntero.
    fn tick(&mut self, prefs: &KeyboardPrefsConfig, idle: Duration, now: Instant) {
        if !self.is_present() {
            return;
        }
        let limit = prefs.backlight_idle_secs().map(Duration::from_secs);
        match (limit.is_some_and(|limit| idle >= limit), self.before_idle) {
            (true, None) => {
                let level = read_keyboard_backlight_pct().unwrap_or(0.0);
                self.before_idle = Some(level);
                if level > 0.0 {
                    set_keyboard_backlight_pct(0.0);
                }
            }
            (false, Some(level)) => {
                self.before_idle = None;
                if level > 0.0 {
                    set_keyboard_backlight_pct(level);
                }
            }
            _ => {}
        }
        let due = self.sampled_at.is_none_or(|at| now.duration_since(at) >= SAMPLE_EVERY);
        if !prefs.adjust_backlight_low_light || self.before_idle.is_some() || !due {
            return;
        }
        let Some(lux) = self.sensor.as_ref().and_then(read_lux) else { return };
        self.sampled_at = Some(now);
        let dark = is_dark(lux, self.dark);
        if self.dark != Some(dark) {
            self.dark = Some(dark);
            set_keyboard_backlight_pct(if dark { f64::from(prefs.backlight_level_pct) } else { 0.0 });
        }
    }
}

fn is_dark(lux: f64, was_dark: Option<bool>) -> bool {
    lux < if was_dark == Some(true) { BRIGHT_LUX } else { DARK_LUX }
}

fn light_sensor() -> Option<PathBuf> {
    std::fs::read_dir("/sys/bus/iio/devices")
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|dir| dir.join("in_illuminance_raw").exists() || dir.join("in_illuminance_input").exists())
}

fn read_lux(dir: &PathBuf) -> Option<f64> {
    let number = |name: &str| std::fs::read_to_string(dir.join(name)).ok()?.trim().parse::<f64>().ok();
    number("in_illuminance_input")
        .or_else(|| Some(number("in_illuminance_raw")? * number("in_illuminance_scale").unwrap_or(1.0)))
}

impl MalusState {
    pub fn tick_keyboard_light(&mut self, now: Instant) {
        let idle = self.idle.time_idle(now);
        self.keyboard_light.tick(&self.key_remap.prefs, idle, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_does_not_flicker_at_the_limit() {
        assert!(is_dark(10.0, None));
        assert!(!is_dark(45.0, None));
        assert!(is_dark(45.0, Some(true)));
        assert!(!is_dark(45.0, Some(false)));
        assert!(!is_dark(80.0, Some(true)));
    }
}

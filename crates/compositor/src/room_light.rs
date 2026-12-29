//! La pantalla sigue a la luz de la sala: el brillo de la integrada y el tono de blanco. Sin sensor
//! no hace nada.

use std::time::{Duration, Instant};

use malus_de_common::config::{apply_hardware_backlight_pct, read_sysfs_backlight_pct, DisplaysConfig};
use malus_de_common::light_sensor::{comfortable_brightness, LightSensor};
use malus_de_common::night_shift::white_point;

const SAMPLE_EVERY: Duration = Duration::from_secs(3);
/// Diferencia de brillo que merece la pena corregir.
const STEP: f64 = 4.0;
/// Cuánto se acerca el blanco al de la sala: del todo se vería naranja con una bombilla.
const TONE_PART: f64 = 0.35;

#[derive(Default)]
pub struct RoomLight {
    /// `None` hasta la primera comprobación.
    sensor: Option<Option<LightSensor>>,
    sampled_at: Option<Instant>,
    /// Luz suavizada, para no seguir a cada sombra.
    lux: Option<f64>,
    /// Último brillo puesto desde aquí.
    applied: Option<f64>,
    /// Cuánto más o menos brillo que el recomendado prefiere quien la usa.
    preference: f64,
}

impl RoomLight {
    /// Devuelve el tono que pide la sala cuando toca mirarlo (`Some(None)`: ninguno).
    pub fn tick(&mut self, cfg: &DisplaysConfig, now: Instant) -> Option<Option<[f64; 3]>> {
        if self.sampled_at.is_some_and(|at| now.duration_since(at) < SAMPLE_EVERY) {
            return None;
        }
        self.sampled_at = Some(now);
        let sensor = self.sensor.get_or_insert_with(LightSensor::find).clone()?;
        if cfg.auto_brightness {
            if let (Some(lux), Some(level)) = (sensor.lux(), read_sysfs_backlight_pct()) {
                if let Some(level) = self.follow(lux, level) {
                    std::thread::spawn(move || apply_hardware_backlight_pct(level));
                }
            }
        } else {
            (self.lux, self.applied) = (None, None);
        }
        Some(sensor.kelvin().filter(|_| cfg.true_tone).map(tone))
    }

    /// El brillo que hay que poner con esa luz, si es que hay que cambiarlo.
    fn follow(&mut self, lux: f64, level: f64) -> Option<f64> {
        let lux = self.lux.map_or(lux, |before| before + (lux - before) * 0.5);
        self.lux = Some(lux);
        let comfortable = comfortable_brightness(lux);
        // Si no está como se dejó es que se cambió a mano: se respeta y se aprende.
        if self.applied.is_none_or(|applied| (applied - level).abs() > 2.0) {
            self.preference = level - comfortable;
            self.applied = Some(level);
            return None;
        }
        let wanted = (comfortable + self.preference).clamp(5.0, 100.0);
        if (wanted - level).abs() < STEP {
            return None;
        }
        self.applied = Some(wanted);
        Some(wanted)
    }
}

fn tone(kelvin: f64) -> [f64; 3] {
    let kelvin = 6500.0 + (kelvin.clamp(2700.0, 9000.0) - 6500.0) * TONE_PART;
    // En saltos de 100 K: menos no se nota y obligaría a reescribir las curvas todo el rato.
    white_point((kelvin / 100.0).round() as u32 * 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_light_and_learns_from_the_user() {
        let mut room = RoomLight::default();
        assert_eq!(room.follow(100.0, 50.0), None);
        assert_eq!(room.follow(100.0, 50.0), None);
        let brighter = room.follow(2000.0, 50.0).unwrap();
        assert!(brighter > 70.0);
        // Lo baja a mano: ahí se queda con la misma luz.
        let lux = room.lux.unwrap();
        assert_eq!(room.follow(lux, 40.0), None);
        assert_eq!(room.follow(lux, 40.0), None);
        assert!(room.follow(0.0, 40.0).unwrap() < 40.0);
    }

    #[test]
    fn a_warm_room_warms_the_white_a_little() {
        let [r, g, b] = tone(2700.0);
        assert!(r == 1.0 && g < 1.0 && b > 0.7 && b < g);
        assert!(tone(6500.0).iter().all(|g| (g - 1.0).abs() < 1e-9));
    }
}

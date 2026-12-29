//! Sensor de luz ambiental del equipo: cuánta hay y de qué color. La mayoría de los de sobremesa no
//! tienen; en ese caso no se ofrece nada de lo que depende de él.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightSensor(PathBuf);

impl LightSensor {
    pub fn find() -> Option<Self> {
        Self::find_in(Path::new("/sys/bus/iio/devices"))
    }

    fn find_in(root: &Path) -> Option<Self> {
        std::fs::read_dir(root).ok()?.flatten().map(|entry| Self(entry.path())).find(|s| s.lux().is_some())
    }

    fn number(&self, name: &str) -> Option<f64> {
        std::fs::read_to_string(self.0.join(name)).ok()?.trim().parse().ok()
    }

    /// El valor ya convertido o, si el sensor lo da en bruto, con su escala.
    fn channel(&self, name: &str) -> Option<f64> {
        self.number(&format!("in_{name}_input")).or_else(|| {
            let raw = self.number(&format!("in_{name}_raw"))?;
            Some(raw * self.number(&format!("in_{name}_scale")).unwrap_or(1.0))
        })
    }

    pub fn lux(&self) -> Option<f64> {
        self.channel("illuminance")
    }

    /// Temperatura del color de la luz, en kelvin; `None` si el sensor no lo distingue.
    pub fn kelvin(&self) -> Option<f64> {
        self.channel("colortemp")
            .or_else(|| {
                // Aproximación de McCamy a partir de las coordenadas de color.
                let (x, y) = (self.channel("chromaticity_x")?, self.channel("chromaticity_y")?);
                let n = (x - 0.332) / (0.1858 - y);
                Some(449.0 * n.powi(3) + 3525.0 * n.powi(2) + 6823.3 * n + 5520.33)
            })
            .filter(|kelvin| (1000.0..=20_000.0).contains(kelvin))
    }
}

/// Brillo cómodo, en porcentaje, para esa cantidad de luz: el ojo la nota en proporción, no en suma.
pub fn comfortable_brightness(lux: f64) -> f64 {
    (15.0 + 28.0 * (1.0 + lux.max(0.0) / 5.0).log10()).clamp(5.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_raw_and_ready_values() {
        let root = std::env::temp_dir().join(format!("malus-luz-{}", std::process::id()));
        let dir = root.join("iio:device0");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(LightSensor::find_in(&root), None);
        std::fs::write(dir.join("in_illuminance_raw"), "250\n").unwrap();
        std::fs::write(dir.join("in_illuminance_scale"), "0.1\n").unwrap();
        let sensor = LightSensor::find_in(&root).unwrap();
        assert_eq!((sensor.lux(), sensor.kelvin()), (Some(25.0), None));
        std::fs::write(dir.join("in_chromaticity_x_input"), "0.3127").unwrap();
        std::fs::write(dir.join("in_chromaticity_y_input"), "0.3290").unwrap();
        assert!((sensor.kelvin().unwrap() - 6500.0).abs() < 60.0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn more_light_means_more_brightness() {
        let steps: Vec<f64> = [0.0, 10.0, 200.0, 1000.0, 50_000.0].map(comfortable_brightness).to_vec();
        assert!(steps.is_sorted() && steps[0] == 15.0 && steps[4] == 100.0, "{steps:?}");
    }
}

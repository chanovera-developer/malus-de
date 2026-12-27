//! Color de las pantallas: Night Shift e «Invertir colores», aplicados con el brillo en la curva
//! de gamma de la gráfica. No cuestan nada por fotograma y no salen en las capturas.

use std::sync::Mutex;

use malus_de_common::accessibility::AccessibilityConfig;
use malus_de_common::night_shift::NightShiftConfig;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayColor {
    /// Factor de cada canal: rojo, verde y azul.
    pub gains: [f64; 3],
    pub invert: bool,
}

/// Lo elegido por el usuario; `None` hasta que se lee por primera vez. El fundido al atenuar por
/// inactividad reescribe la curva varias veces y no debe volver al disco en cada una.
static CURRENT: Mutex<Option<DisplayColor>> = Mutex::new(None);

impl DisplayColor {
    fn load() -> Self {
        Self {
            gains: NightShiftConfig::load().channel_gains(),
            invert: AccessibilityConfig::load().invert_colors,
        }
    }

    pub fn current() -> Self {
        let mut current = CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *current.get_or_insert_with(Self::load)
    }

    /// Vuelve a leer los ajustes.
    pub fn reload() {
        *CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Self::load());
    }

    /// Curvas de `len` puntos para rojo, verde y azul, con el brillo (`0..=1`) ya aplicado.
    pub fn gamma_ramps(self, len: usize, brightness: f64) -> [Vec<u16>; 3] {
        let last = len.saturating_sub(1).max(1) as f64;
        self.gains.map(|gain| {
            (0..len)
                .map(|i| {
                    let level = i as f64 / last;
                    let level = if self.invert { 1.0 - level } else { level };
                    (level * gain * brightness * 65535.0).round().clamp(0.0, 65535.0) as u16
                })
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: DisplayColor = DisplayColor { gains: [1.0; 3], invert: false };

    #[test]
    fn plain_colour_is_the_brightness_ramp() {
        let [r, g, b] = PLAIN.gamma_ramps(256, 1.0);
        assert_eq!((r[0], r[255]), (0, 65535));
        assert_eq!(r[128], 128 * 257);
        assert!(r == g && g == b);
        assert_eq!(PLAIN.gamma_ramps(256, 0.4)[0][255], 26214);
    }

    #[test]
    fn night_shift_only_lowers_green_and_blue() {
        let warm = DisplayColor { gains: [1.0, 0.8, 0.5], ..PLAIN };
        let [r, g, b] = warm.gamma_ramps(1024, 1.0);
        assert_eq!((r[1023], g[1023], b[1023]), (65535, 52428, 32768));
        assert!([r, g, b].iter().all(|ramp| ramp[0] == 0 && ramp.is_sorted()));
    }

    #[test]
    fn inverting_swaps_black_and_white_and_keeps_the_brightness() {
        let inverted = DisplayColor { invert: true, ..PLAIN };
        let [r, ..] = inverted.gamma_ramps(256, 0.5);
        assert_eq!((r[0], r[255]), (32768, 0));
    }
}

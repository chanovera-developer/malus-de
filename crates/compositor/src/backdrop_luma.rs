//! Brillo medio del fondo detrás del cristal del Centro de Control y del OSD de volumen/brillo.
//!
//! El render lo mide justo después de capturar el fondo para el desenfoque (ver
//! `GaussianBlur::sample_luma`), como mucho cada `SAMPLE_INTERVAL` para no frenar la GPU. El
//! tinte de legibilidad de los widgets (`glass_legibility_tint`) se ajusta con este valor.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use malus_de_common::config::DEFAULT_BACKDROP_LUMA;

/// Cada cuánto se vuelve a medir, como mucho, mientras el cristal está visible.
const SAMPLE_INTERVAL: Duration = Duration::from_millis(200);
/// Cambio mínimo para avisar a la barra superior (evita redibujar por ruido de vídeo).
const BROADCAST_STEP: f32 = 0.04;
/// Suavizado de cada medida nueva (0 = no cambia, 1 = salto directo).
const SMOOTHING: f32 = 0.5;

/// Superficie de cristal cuyo fondo se mide.
#[derive(Clone, Copy)]
pub enum Glass {
    ControlCenter = 0,
    Osd = 1,
}

struct Slot {
    luma: AtomicU32,
    /// Milisegundos desde `epoch()` de la última medida (0 = nunca).
    sampled_at_ms: AtomicU64,
}

impl Slot {
    const fn new() -> Self {
        Self {
            // Bits de `DEFAULT_BACKDROP_LUMA` (0.5) como f32.
            luma: AtomicU32::new(0x3F00_0000),
            sampled_at_ms: AtomicU64::new(0),
        }
    }
}

static SLOTS: [Slot; 2] = [Slot::new(), Slot::new()];
/// Último valor del Centro de Control enviado a la barra superior.
static CC_BROADCAST: AtomicU32 = AtomicU32::new(0x3F00_0000);

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn now_ms() -> u64 {
    epoch().elapsed().as_millis() as u64 + 1
}

/// `true` si toca medir el fondo de `glass` en este fotograma.
pub fn due(glass: Glass) -> bool {
    let last = SLOTS[glass as usize].sampled_at_ms.load(Ordering::Relaxed);
    last == 0 || now_ms().saturating_sub(last) >= SAMPLE_INTERVAL.as_millis() as u64
}

/// Registra una medida nueva (`0` negro … `1` blanco).
pub fn record(glass: Glass, sample: f32) {
    let slot = &SLOTS[glass as usize];
    let first = slot.sampled_at_ms.swap(now_ms(), Ordering::Relaxed) == 0;
    let sample = sample.clamp(0.0, 1.0);
    let prev = f32::from_bits(slot.luma.load(Ordering::Relaxed));
    let next = if first { sample } else { prev + (sample - prev) * SMOOTHING };
    slot.luma.store(next.to_bits(), Ordering::Relaxed);
}

/// Brillo actual del fondo de `glass`.
pub fn current(glass: Glass) -> f64 {
    let v = f32::from_bits(SLOTS[glass as usize].luma.load(Ordering::Relaxed));
    if v.is_finite() {
        v as f64
    } else {
        DEFAULT_BACKDROP_LUMA
    }
}

/// Valor del Centro de Control a enviar a la barra superior si ha cambiado lo bastante.
pub fn take_control_center_broadcast() -> Option<f32> {
    let v = current(Glass::ControlCenter) as f32;
    let sent = f32::from_bits(CC_BROADCAST.load(Ordering::Relaxed));
    if (v - sent).abs() < BROADCAST_STEP {
        return None;
    }
    CC_BROADCAST.store(v.to_bits(), Ordering::Relaxed);
    Some(v)
}

/// Luminancia media (BT.709 sobre valores sRGB) de píxeles RGBA de 8 bits.
pub fn average_luma(rgba: &[u8]) -> Option<f32> {
    let mut sum = 0.0f64;
    let mut n = 0u32;
    for px in rgba.chunks_exact(4) {
        sum += 0.2126 * px[0] as f64 + 0.7152 * px[1] as f64 + 0.0722 * px[2] as f64;
        n += 1;
    }
    (n > 0).then(|| (sum / n as f64 / 255.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn average_luma_of_black_white_and_gray() {
        assert_eq!(average_luma(&[]), None);
        assert!(average_luma(&[0, 0, 0, 255]).unwrap().abs() < 1e-6);
        assert!((average_luma(&[255, 255, 255, 255]).unwrap() - 1.0).abs() < 1e-6);
        let mixed = average_luma(&[0, 0, 0, 255, 255, 255, 255, 255]).unwrap();
        assert!((mixed - 0.5).abs() < 1e-6);
    }

    #[test]
    fn default_bits_match_default_luma() {
        assert_eq!(f32::from_bits(0x3F00_0000) as f64, DEFAULT_BACKDROP_LUMA);
    }
}

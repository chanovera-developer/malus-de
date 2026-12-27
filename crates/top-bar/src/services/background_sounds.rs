//! «Sonidos de fondo» de Accesibilidad: lluvia, océano, arroyo y ruidos, generados aquí mismo y
//! enviados a `pw-cat`. Manda el archivo de ajustes, así que da igual desde dónde se activen.

use std::cell::RefCell;
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

use gtk4::prelude::*;
use malus_de_common::accessibility::AccessibilityConfig;

const RATE: u32 = 48_000;
/// Fotogramas estéreo por escritura.
const BLOCK: usize = 2048;

/// Generador de un canal: ruido blanco pasado por filtros sencillos.
struct Voice {
    seed: u64,
    low: f32,
    lower: f32,
    /// Segundos sonando. En `f32` dejaría de avanzar a los pocos minutos.
    clock: f64,
    drift: f32,
}

impl Voice {
    fn new(seed: u64) -> Self {
        Self { seed, low: 0.0, lower: 0.0, clock: (seed % 7) as f64, drift: 0.0 }
    }

    /// Ruido blanco en `-1..1` (xorshift).
    fn white(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1u32 << 23) as f32 - 1.0
    }

    /// Una muestra del sonido `index` de Ajustes: lluvia, océano, arroyo, ruido blanco, equilibrado.
    fn next(&mut self, index: usize) -> f32 {
        let white = self.white();
        self.clock += 1.0 / f64::from(RATE);
        // Filtros paso bajo de un polo: a unos 800 Hz y 150 Hz.
        self.low += 0.1 * (white - self.low);
        self.lower += 0.02 * (white - self.lower);
        match index {
            // Lluvia: lo agudo, más un fondo grave.
            0 => (white - self.low) * 0.22 + self.lower * 0.5,
            // Océano: olas de unos 9 s sobre un rumor constante.
            1 => {
                let wave = 0.5 - 0.5 * (self.clock * std::f64::consts::TAU / 9.0).cos() as f32;
                self.lower * 1.1 + self.low * (0.1 + 1.05 * wave * wave)
            }
            // Arroyo: medios que borbotean.
            2 => {
                self.drift += 0.0004 * (white - self.drift);
                let bubble = 1.0 + 0.5 * (((self.clock * 11.0) % std::f64::consts::TAU) as f32 + self.drift * 900.0).sin();
                (self.low - self.lower) * 1.1 * bubble
            }
            3 => white * 0.28,
            _ => self.low * 0.75 + self.lower * 0.9,
        }
    }
}

struct Playing {
    child: Child,
    index: Arc<AtomicUsize>,
    /// Volumen `0..=1`, en bits de `f32`.
    volume: Arc<AtomicU32>,
}

thread_local! {
    static PLAYING: RefCell<Option<Playing>> = const { RefCell::new(None) };
    static MONITOR: RefCell<Option<gtk4::gio::FileMonitor>> = const { RefCell::new(None) };
}

/// Pone lo que digan los ajustes y sigue sus cambios.
pub fn watch() {
    sync();
    let file = gtk4::gio::File::for_path(AccessibilityConfig::config_path());
    let monitor = file.monitor_file(gtk4::gio::FileMonitorFlags::NONE, gtk4::gio::Cancellable::NONE);
    if let Ok(monitor) = monitor {
        monitor.connect_changed(|_, _, _, _| {
            sync();
            crate::ui::cc_controls::refresh();
        });
        MONITOR.set(Some(monitor));
    }
}

/// Los pone, los quita o los cambia según los ajustes guardados.
pub fn sync() {
    let cfg = AccessibilityConfig::load();
    PLAYING.with_borrow_mut(|slot| {
        // `pw-cat` pudo cerrarse solo, p. ej. al reiniciar PipeWire.
        if slot.as_mut().is_some_and(|p| !matches!(p.child.try_wait(), Ok(None))) {
            *slot = None;
        }
        if !cfg.background_sounds {
            if let Some(mut playing) = slot.take() {
                let _ = playing.child.kill();
                let _ = playing.child.wait();
            }
            return;
        }
        let volume = (cfg.background_sound_volume as f32).clamp(0.0, 1.0).to_bits();
        match slot {
            Some(playing) => {
                playing.index.store(cfg.background_sound_idx, Ordering::Relaxed);
                playing.volume.store(volume, Ordering::Relaxed);
            }
            None => match start(cfg.background_sound_idx, volume) {
                Ok(playing) => *slot = Some(playing),
                Err(err) => tracing::error!("No se pudieron reproducir los sonidos de fondo: {err}"),
            },
        }
    });
}

fn start(index: usize, volume: u32) -> std::io::Result<Playing> {
    let mut child = Command::new("pw-cat")
        .args(["--playback", "--raw", "--format", "s16", "--rate", &RATE.to_string()])
        .args(["--channels", "2", "--media-role", "Accessibility", "-"])
        .stdin(Stdio::piped())
        .spawn()?;
    let mut pipe = child.stdin.take().ok_or_else(|| std::io::Error::other("sin tubería"))?;
    let (index, volume) = (Arc::new(AtomicUsize::new(index)), Arc::new(AtomicU32::new(volume)));
    let (which, level) = (index.clone(), volume.clone());
    std::thread::Builder::new().name("sonidos-de-fondo".into()).spawn(move || {
        let mut voices = [Voice::new(0x9E37_79B9_7F4A_7C15), Voice::new(0xD1B5_4A32_D192_ED03)];
        // Entra poco a poco y sin saltos al mover el volumen.
        let mut gain = 0.0f32;
        let mut bytes = Vec::with_capacity(BLOCK * 4);
        // Termina cuando `pw-cat` cierra su extremo.
        loop {
            bytes.clear();
            let (index, target) =
                (which.load(Ordering::Relaxed), f32::from_bits(level.load(Ordering::Relaxed)));
            for _ in 0..BLOCK {
                gain += 0.00005 * (target - gain);
                for voice in &mut voices {
                    let sample = (voice.next(index) * gain).clamp(-1.0, 1.0);
                    bytes.extend_from_slice(&((sample * 32767.0) as i16).to_le_bytes());
                }
            }
            if pipe.write_all(&bytes).is_err() {
                break;
            }
        }
    })?;
    Ok(Playing { child, index, volume })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_is_audible_and_does_not_clip() {
        for index in 0..5 {
            let mut voice = Voice::new(0x9E37_79B9_7F4A_7C15);
            let samples: Vec<f32> = (0..RATE * 9).map(|_| voice.next(index)).collect();
            let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
            let peak = samples.iter().fold(0.0f32, |p, s| p.max(s.abs()));
            assert!((0.03..0.35).contains(&rms), "sonido {index}: rms {rms}");
            assert!(peak <= 1.0, "sonido {index}: pico {peak}");
        }
    }

    #[test]
    fn the_waves_keep_moving_after_a_day() {
        let mut voice = Voice::new(1);
        voice.clock = 86_400.0;
        for _ in 0..RATE {
            voice.next(1);
        }
        assert!((voice.clock - 86_401.0).abs() < 0.01);
    }
}

//! Sonido de alerta elegido en Ajustes → Sonido (`sound.toml`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::SoundConfig;

/// Nombre en Ajustes y archivo del tema de sonidos.
pub const ALERT_SOUNDS: [(&str, &str); 9] = [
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

fn file_name(alert_name: &str) -> &'static str {
    ALERT_SOUNDS
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(alert_name))
        .map_or(ALERT_SOUNDS[0].1, |(_, file)| file)
}

fn resolve(alert_name: &str) -> Option<PathBuf> {
    let file = file_name(alert_name);
    [
        format!("sounds/freedesktop/stereo/{file}"),
        format!("sounds/gnome/default/alerts/{file}"),
        format!("sounds/freedesktop/stereo/{}", ALERT_SOUNDS[0].1),
    ]
    .iter()
    .find_map(|file| crate::paths::system_data_file(file))
}

/// Reproduce la alerta en otro hilo. Devuelve `false` si el sistema no tiene los sonidos.
pub fn play(cfg: &SoundConfig) -> bool {
    start(cfg, || {})
}

/// La alerta de una notificación, con las preferencias del momento. Si ya suena una no se
/// superpone otra: varios avisos seguidos suenan una vez.
pub fn play_for_notification() -> bool {
    static PLAYING: AtomicBool = AtomicBool::new(false);
    if PLAYING.swap(true, Ordering::AcqRel) {
        return true;
    }
    let done = || PLAYING.store(false, Ordering::Release);
    let started = start(&SoundConfig::load(), done);
    if !started {
        done();
    }
    started
}

fn start(cfg: &SoundConfig, done: impl FnOnce() + Send + 'static) -> bool {
    let Some(path) = resolve(&cfg.alert_sound) else {
        return false;
    };
    let volume = cfg.alert_volume.clamp(0.0, 100.0) / 100.0;
    let device = cfg.effects_device.trim().to_string();
    std::thread::spawn(move || {
        if volume > 0.0 {
            run_player(&path, volume, &device);
        }
        done();
    });
    true
}

/// Con un dispositivo que ya no está, los dos reproductores usan la salida predeterminada.
fn run_player(path: &Path, volume: f64, device: &str) {
    let mut paplay = Command::new("paplay");
    paplay.arg(format!("--volume={}", (volume * 65536.0).round() as u32));
    if !device.is_empty() {
        paplay.arg(format!("--device={device}"));
    }
    if paplay.arg(path).status().is_ok_and(|status| status.success()) {
        return;
    }
    let mut pw_play = Command::new("pw-play");
    pw_play.arg(format!("--volume={volume:.2}"));
    if !device.is_empty() {
        pw_play.arg("--target").arg(device);
    }
    if let Err(err) = pw_play.arg(path).status() {
        tracing::warn!("No se pudo reproducir el sonido de alerta: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_names_fall_back_to_the_default_sound() {
        assert_eq!(file_name("glass"), "dialog-information.oga");
        assert_eq!(file_name("Otro"), "bell.oga");
        assert_eq!(file_name(&SoundConfig::default().alert_sound), "bell.oga");
    }
}

//! Los sonidos del escritorio, según lo elegido en Ajustes → Sonido (`sound.toml`): la alerta, los
//! efectos de la interfaz y el toque al cambiar el volumen.

use std::path::PathBuf;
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

/// Reproduce la alerta sin esperar. Devuelve `false` si el sistema no tiene los sonidos.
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
    play_file(path, cfg.alert_volume / 100.0, &cfg.effects_device, done);
    true
}

/// Lo que suena al usar el escritorio, si está activado «Reproducir efectos de sonido de la interfaz».
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    MoveToTrash,
    EmptyTrash,
    /// Ha terminado de copiarse o moverse algo.
    TransferDone,
    RemoveFromDock,
    Screenshot,
}

impl Effect {
    /// Archivos del tema de sonidos, por orden de preferencia.
    fn files(self) -> &'static [&'static str] {
        match self {
            Effect::MoveToTrash | Effect::EmptyTrash => &["trash-empty.oga"],
            Effect::TransferDone => &["complete.oga"],
            Effect::RemoveFromDock => &["audio-volume-change.oga"],
            Effect::Screenshot => &["screen-capture.oga", "camera-shutter.oga"],
        }
    }
}

/// Suena aunque el proceso termine enseguida.
pub fn play_effect(effect: Effect) {
    let cfg = SoundConfig::load();
    if !cfg.play_ui_sound_effects {
        return;
    }
    if let Some(path) = effect.files().iter().find_map(|file| theme_file(file)) {
        play_file(path, cfg.alert_volume / 100.0, &cfg.effects_device, || {});
    }
}

/// El toque al cambiar el volumen, si está activado. Va por la salida que se está cambiando, no por la
/// de los efectos, y se oye aunque el volumen de alerta esté muy bajo.
pub fn play_volume_feedback() {
    let cfg = SoundConfig::load();
    if !cfg.volume_change_feedback {
        return;
    }
    if let Some(path) = theme_file("audio-volume-change.oga") {
        play_file(path, (cfg.alert_volume / 100.0).max(0.25), "", || {});
    }
}

fn theme_file(file: &str) -> Option<PathBuf> {
    crate::paths::system_data_file(&format!("sounds/freedesktop/stereo/{file}"))
}

/// Con un dispositivo que ya no está, los dos reproductores usan la salida predeterminada.
fn play_file(path: PathBuf, volume: f64, device: &str, done: impl FnOnce() + Send + 'static) {
    let volume = volume.clamp(0.0, 1.0);
    if volume <= 0.0 {
        return done();
    }
    let mut paplay = Command::new("paplay");
    paplay.arg(format!("--volume={}", (volume * 65536.0).round() as u32));
    let mut pw_play = Command::new("pw-play");
    pw_play.arg(format!("--volume={volume:.2}"));
    if !device.is_empty() {
        paplay.arg(format!("--device={device}"));
        pw_play.arg("--target").arg(device);
    }
    // Se lanza aquí y no en el hilo: si el proceso acaba ahora, el sonido sigue.
    let playing = paplay.arg(&path).spawn();
    std::thread::spawn(move || {
        if !playing.and_then(|mut child| child.wait()).is_ok_and(|status| status.success()) {
            if let Err(err) = pw_play.arg(&path).status() {
                tracing::warn!("No se pudo reproducir {}: {err}", path.display());
            }
        }
        done();
    });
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

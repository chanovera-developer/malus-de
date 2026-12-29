//! Notas de voz: graba el micrófono en un WAV con `pw-record`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::{Child, Command};

use malus_de_common::i18n::t;

thread_local! {
    static RECORDING: RefCell<Option<Child>> = const { RefCell::new(None) };
}

/// Si se está grabando. Se da cuenta también de si `pw-record` terminó por su cuenta.
pub fn is_recording() -> bool {
    RECORDING.with_borrow_mut(|slot| {
        let alive = slot.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(None)));
        if !alive {
            *slot = None;
        }
        alive
    })
}

fn notes_dir() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Music)
        .unwrap_or_else(glib::home_dir)
        .join(t("control_center.voice_notes_folder"))
}

/// Empieza a grabar o termina la nota en curso.
pub fn toggle() {
    if is_recording() {
        stop();
    } else if let Err(err) = start() {
        tracing::error!("No se pudo grabar la nota de voz: {err}");
    }
}

fn start() -> std::io::Result<()> {
    let dir = notes_dir();
    std::fs::create_dir_all(&dir)?;
    let name = malus_de_common::screenshot::dated_file_name(t("config_ui.widget_voice_note"));
    let child = Command::new("pw-record")
        .args(["--rate", "48000", "--channels", "1"])
        // Con su nombre, el aviso de privacidad dice quién graba y no se le puede quitar el micrófono.
        .args(["--properties", r#"{ "application.name": "Malus DE" }"#])
        .arg(dir.join(format!("{name}.wav")))
        .spawn()?;
    RECORDING.with_borrow_mut(|slot| *slot = Some(child));
    Ok(())
}

fn stop() {
    let Some(mut child) = RECORDING.with_borrow_mut(Option::take) else {
        return;
    };
    // Con SIGINT cierra bien el archivo; con SIGKILL quedaría sin su cabecera.
    // SAFETY: el proceso es hijo nuestro y aún no se le ha hecho `wait`, así que su PID es suyo.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGINT) };
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    let folder = notes_dir();
    let _ = Command::new("notify-send")
        .args(["--app-name", t("config_ui.widget_voice_note"), "--icon", "audio-input-microphone-symbolic"])
        .args(["--", t("control_center.voice_note_saved"), &folder.to_string_lossy()])
        .spawn()
        .map(|mut child| std::thread::spawn(move || child.wait()));
}

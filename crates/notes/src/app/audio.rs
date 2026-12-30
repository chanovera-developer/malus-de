//! Grabar con el micrófono (`pw-record`) y oír lo grabado (`ffplay`).

use gtk4::glib;
use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Ruta que `ffmpeg` no puede tomar por una opción ni por otro protocolo.
fn input(path: &Path) -> std::ffi::OsString {
    malus_de_ui::video_thumb::safe_ffmpeg_input_arg(path)
}

fn quiet(program: &str) -> Command {
    let mut c = Command::new(program);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c
}

/// Lo que dura un audio, en segundos. Tarda: fuera del hilo de la ventana.
pub fn duration(path: &Path) -> Option<f64> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1:nokey=1"])
        .arg(input(path))
        .stdin(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok().filter(|d: &f64| d.is_finite() && *d >= 0.0)
}

/// `1:05`.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Un sonido que se está oyendo. Al soltarlo, se calla.
pub struct Playing {
    child: Child,
    from: f64,
    at: Instant,
}

impl Playing {
    pub fn start(path: &Path, from: f64) -> io::Result<Self> {
        let child = quiet("ffplay").args(["-nodisp", "-autoexit", "-loglevel", "quiet", "-ss", &format!("{from:.2}")]).arg(input(path)).spawn()?;
        Ok(Self { child, from, at: Instant::now() })
    }

    pub fn position(&self) -> f64 {
        self.from + self.at.elapsed().as_secs_f64()
    }

    pub fn is_over(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

thread_local! {
    static RECORDING: RefCell<Option<Recording>> = const { RefCell::new(None) };
}

struct Recording {
    child: Child,
    path: PathBuf,
    at: Instant,
}

pub fn is_recording() -> bool {
    RECORDING.with_borrow(Option::is_some)
}

pub fn elapsed() -> Duration {
    RECORDING.with_borrow(|r| r.as_ref().map_or(Duration::ZERO, |r| r.at.elapsed()))
}

/// Si `pw-record` se ha ido por su cuenta (sin micrófono, por ejemplo).
pub fn has_failed() -> bool {
    RECORDING.with_borrow_mut(|r| r.as_mut().is_some_and(|r| !matches!(r.child.try_wait(), Ok(None))))
}

pub fn start() -> io::Result<()> {
    let dir = glib::user_runtime_dir().join("malus-de-notes");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.wav", notes_core::new_id()));
    let child = quiet("pw-record")
        .args(["--rate", "48000", "--channels", "1"])
        // Con su nombre, el aviso de privacidad dice quién graba.
        .args(["--properties", r#"{ "application.name": "Notas" }"#])
        .arg(&path)
        .spawn()?;
    RECORDING.set(Some(Recording { child, path, at: Instant::now() }));
    Ok(())
}

/// Termina de grabar. Lo que devuelve se llama fuera del hilo de la ventana y da el archivo: Opus si se
/// puede, que ocupa veinte veces menos que el WAV.
pub fn stop() -> Option<impl FnOnce() -> Option<PathBuf> + Send + 'static> {
    let Recording { mut child, path, .. } = RECORDING.take()?;
    // Con SIGINT cierra bien el archivo; con SIGKILL quedaría sin su cabecera.
    let _ = Command::new("kill").args(["-INT", &child.id().to_string()]).status();
    Some(move || {
        let _ = child.wait();
        // Una cabecera sola no es un sonido.
        if std::fs::metadata(&path).map_or(0, |m| m.len()) <= 4096 {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        let small = path.with_extension("ogg");
        let ok = quiet("ffmpeg").args(["-y", "-i"]).arg(input(&path)).args(["-c:a", "libopus", "-b:a", "48k"]).arg(&small).status().is_ok_and(|s| s.success());
        if ok {
            let _ = std::fs::remove_file(&path);
            return Some(small);
        }
        let _ = std::fs::remove_file(&small);
        Some(path)
    })
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn clocks() {
        assert_eq!((clock(0.4), clock(65.9), clock(3723.0), clock(-1.0)), ("0:00".into(), "1:05".into(), "1:02:03".into(), "0:00".into()));
    }
}

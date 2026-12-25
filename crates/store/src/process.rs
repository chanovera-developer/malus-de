//! Órdenes externas: las cortas, con su salida entera; las largas, en una terminal virtual, que es
//! donde Flatpak y los gestores de paquetes escriben su avance.

use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

/// Salida de una orden corta, o lo que haya escrito como error.
pub fn output(program: &str, args: &[&str]) -> Result<String, String> {
    output_with(program, args, &[])
}

/// [`output`] con unas variables de entorno más.
pub fn output_with(program: &str, args: &[&str], env: &[(&str, &str)]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(last_error(&String::from_utf8_lossy(&out.stderr)))
    }
}

/// Dónde está un programa del `PATH`.
pub fn find(program: &str) -> Option<std::path::PathBuf> {
    if program.contains('/') {
        let path = std::path::PathBuf::from(program);
        return path.is_file().then_some(path);
    }
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(program)).find(|p| p.is_file())
}

/// La última línea con algo que decir.
fn last_error(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines
        .iter()
        .rev()
        // «E:» es de APT.
        .find(|l| l.to_lowercase().starts_with("error") || l.starts_with("E: "))
        .or(lines.last())
        .map(|l| l.trim_start_matches("error: ").trim_start_matches("Error: ").trim_start_matches("E: ").to_string())
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// La canceló el usuario, desde la app o en el diálogo de contraseña.
    Cancelled,
    /// No tiene permiso para hacerlo.
    Denied,
    NoNetwork,
    NoSpace,
    /// Lo que se pide ya no está en el servidor: el sistema lleva tiempo sin actualizarse.
    Outdated,
    Other(String),
}

impl Failure {
    /// `code` es el de salida, y 126 y 127 los que reserva `pkexec`.
    fn from_exit(program: &str, code: i32, text: &str) -> Self {
        let text = plain(text);
        let low = text.to_lowercase();
        if program == "pkexec" && code == 126 || low.contains("request dismissed") {
            Failure::Cancelled
        } else if program == "pkexec" && code == 127 || low.contains("not authorized") || low.contains("not allowed for user") {
            Failure::Denied
        } else if low.contains("could not resolve host")
            || low.contains("couldn't resolve host")
            || low.contains("temporary failure resolving")
            || low.contains("network is unreachable")
            || low.contains("while fetching") && low.contains("resolve")
        {
            Failure::NoNetwork
        } else if low.contains("no space left") || low.contains("not enough disk space") || low.contains("enough free") || low.contains("needs") && low.contains("more space") {
            Failure::NoSpace
        } else if low.contains("failed to retrieve some files") || low.contains("target not found") {
            Failure::Outdated
        } else {
            Failure::Other(last_error(&text))
        }
    }
}

/// En qué va una operación.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// La orden aún no ha empezado: puede estar pidiendo la contraseña.
    Asking,
    /// En marcha, sin saber cuánto le falta.
    Starting,
    /// Fracción del total. Se puede detener.
    Downloading(f64),
    /// Fracción del total, ya cambiando el sistema: no conviene interrumpirla.
    Installing(f64),
}

impl Step {
    pub fn fraction(self) -> Option<f64> {
        match self {
            Step::Asking | Step::Starting => None,
            Step::Downloading(f) | Step::Installing(f) => Some(f),
        }
    }

    /// Lo mismo, a ojos del usuario: avisos de uno por ciento en uno por ciento.
    pub fn same(self, other: Self) -> bool {
        let percent = |s: Self| s.fraction().map(|f| (f * 100.0) as u32);
        std::mem::discriminant(&self) == std::mem::discriminant(&other) && percent(self) == percent(other)
    }
}

/// Para interrumpir una orden en marcha desde otro hilo.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Mutex<CancelState>>);

#[derive(Default)]
struct CancelState {
    asked: bool,
    terminal: Option<OwnedFd>,
}

impl Cancel {
    /// Un Ctrl+C en su terminal: así llega también a una orden que corre como administrador, a la
    /// que no se le pueden mandar señales, y es ella quien decide cuándo es seguro parar.
    pub fn cancel(&self) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.asked = true;
        if let Some(fd) = &state.terminal {
            let _ = write_fd(fd, b"\x03");
        }
    }

    pub fn asked(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).asked
    }

    fn set_terminal(&self, fd: Option<OwnedFd>) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // Se pidió mientras la orden arrancaba, cuando aún no había a quién avisar.
        if let (true, Some(fd)) = (state.asked, &fd) {
            let _ = write_fd(fd, b"\x03");
        }
        state.terminal = fd;
    }
}

fn write_fd(fd: &OwnedFd, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::File::from(fd.try_clone()?).write_all(bytes)
}

/// Terminal virtual de 200 columnas: el extremo nuestro y el de la orden.
fn open_terminal() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let (mut ours, mut theirs) = (0, 0);
    let mut size = libc::winsize { ws_row: 50, ws_col: 200, ws_xpixel: 0, ws_ypixel: 0 };
    let r = unsafe { libc::openpty(&mut ours, &mut theirs, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) };
    if r != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // Que la orden no herede nuestro extremo: si lo tuviera, nunca se vería el final.
    unsafe { libc::fcntl(ours, libc::F_SETFD, libc::FD_CLOEXEC) };
    Ok(unsafe { (OwnedFd::from_raw_fd(ours), OwnedFd::from_raw_fd(theirs)) })
}

/// Ejecuta una orden larga y entrega a `each` lo que va escribiendo. Devuelve cuando termina.
pub fn run(program: &str, args: &[String], cancel: &Cancel, mut each: impl FnMut(&str)) -> Result<(), Failure> {
    let other = |e: std::io::Error| Failure::Other(format!("{program}: {e}"));
    if cancel.asked() {
        return Err(Failure::Cancelled);
    }
    let (ours, theirs) = open_terminal().map_err(other)?;
    let stdio = || theirs.try_clone().map(Stdio::from);
    let mut command = Command::new(program);
    command
        .args(args)
        .env("LC_ALL", "C.UTF-8")
        .env("TERM", "xterm-256color")
        .stdin(stdio().map_err(other)?)
        .stdout(stdio().map_err(other)?)
        .stderr(stdio().map_err(other)?);
    let slave = theirs.as_raw_fd();
    unsafe {
        // Sesión propia, con esta terminal como la suya, para que el Ctrl+C le llegue.
        command.pre_exec(move || {
            if libc::setsid() < 0 || libc::ioctl(slave, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // Si quien abrió la Tienda lo ignoraba, la orden lo heredaría y no se podría parar.
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(other)?;
    drop(command);
    drop(theirs);
    cancel.set_terminal(ours.try_clone().ok());

    let mut terminal = std::fs::File::from(ours);
    let mut tail = String::new();
    let mut pending = Vec::new();
    let mut buf = [0u8; 8192];
    // Al cerrarse el otro extremo, leer da error: es el final.
    while let Ok(n @ 1..) = terminal.read(&mut buf) {
        pending.extend_from_slice(&buf[..n]);
        let valid = match std::str::from_utf8(&pending) {
            Ok(_) => pending.len(),
            // Un carácter a medias se queda para la próxima lectura.
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => pending.len(),
        };
        let text = String::from_utf8_lossy(&pending[..valid]).into_owned();
        pending.drain(..valid);
        // Flatpak pregunta dónde está el cursor y espera la respuesta.
        for _ in 0..text.matches("\x1b[6n").count() {
            let _ = terminal.write_all(b"\x1b[1;1R");
        }
        each(&text);
        tail.push_str(&text);
        if tail.len() > 16384 {
            let cut = (tail.len() - 8192..).find(|i| tail.is_char_boundary(*i)).unwrap_or(0);
            tail.drain(..cut);
        }
    }
    cancel.set_terminal(None);
    let status = child.wait().map_err(other)?;
    if status.success() {
        Ok(())
    } else if cancel.asked() {
        Err(Failure::Cancelled)
    } else {
        Err(Failure::from_exit(program, status.code().unwrap_or(-1), &tail))
    }
}

/// Quita las secuencias de terminal y convierte los retornos en saltos de línea.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                // CSI: hasta la letra final.
                Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                // OSC: hasta BEL o ESC \.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => out.push('\n'),
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// Porcentajes que anuncia un programa a la terminal (`ESC ] 9 ; 4 ; 1 ; N ESC \`).
pub fn announced(text: &str) -> impl Iterator<Item = f64> + '_ {
    text.split("\x1b]9;4;1;").skip(1).filter_map(|s| s.split(['\x1b', '\x07']).next()?.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str, cancel: &Cancel) -> (Result<(), Failure>, String) {
        let mut out = String::new();
        let r = run("sh", &["-c".into(), script.into()], cancel, |t| out.push_str(t));
        (r, plain(&out))
    }

    #[test]
    fn long_commands_have_a_terminal() {
        let (r, out) = sh("test -t 1 && echo sí; printf '\\033]9;4;1;42\\033\\\\ñ'", &Cancel::default());
        assert_eq!(r, Ok(()));
        assert_eq!(out.trim(), "sí\n\nñ");
        assert_eq!(announced("a\x1b]9;4;1;42\x1b\\b\x1b]9;4;1;43\x07").collect::<Vec<_>>(), [42.0, 43.0]);
    }

    #[test]
    fn failures_say_why() {
        let (r, _) = sh("echo preparando; echo 'error: No such ref' >&2; exit 1", &Cancel::default());
        assert_eq!(r, Err(Failure::Other("No such ref".into())));
        assert_eq!(Failure::from_exit("pkexec", 126, ""), Failure::Cancelled);
        assert_eq!(Failure::from_exit("pkexec", 127, ""), Failure::Denied);
        assert_eq!(Failure::from_exit("dnf5", 1, "Could not resolve host: x"), Failure::NoNetwork);
        for (text, want) in [
            ("W: Failed to fetch http://x  Temporary failure resolving 'x'\r\nE: Unable to fetch some archives", Failure::NoNetwork),
            ("E: You don't have enough free space in /var/cache/apt/archives/.", Failure::NoSpace),
            ("E: Unable to locate package x\r\n", Failure::Other("Unable to locate package x".into())),
            ("error: failed retrieving file 'a' from b : The requested URL returned error: 404\r\nerror: failed to commit transaction (failed to retrieve some files)", Failure::Outdated),
            ("error: failed retrieving file 'a' from b : Could not resolve host: b\r\nerror: failed to commit transaction (failed to retrieve some files)", Failure::NoNetwork),
            ("error: target not found: x", Failure::Outdated),
        ] {
            assert_eq!(Failure::from_exit("pkexec", 1, text), want, "{text}");
        }
    }

    #[test]
    fn cancelling_while_it_starts_is_not_lost() {
        let cancel = Cancel::default();
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        cancel.cancel();
        cancel.set_terminal(Some(ours.into()));
        cancel.set_terminal(None);
        let mut got = Vec::new();
        theirs.read_to_end(&mut got).unwrap();
        assert_eq!(got, b"\x03");
    }

    #[test]
    fn cancelling_interrupts_the_command() {
        let cancel = Cancel::default();
        let other = cancel.clone();
        let start = std::time::Instant::now();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            other.cancel();
        });
        let (r, _) = sh("sleep 20", &cancel);
        assert_eq!(r, Err(Failure::Cancelled));
        assert!(start.elapsed().as_secs() < 5);
        assert_eq!(sh("true", &cancel).0, Err(Failure::Cancelled), "ni siquiera empieza");
    }
}

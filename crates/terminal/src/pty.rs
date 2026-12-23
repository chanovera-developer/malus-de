//! Sesión PTY POSIX (openpty, tamaño, lectura no bloqueante, detección de `ECHO` y proceso activo).

use crate::shell_integration::build_shell_launch_spec;
use std::ffi::CString;
use std::fs;
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};
use std::ptr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PtyReadStatus {
    Data(usize),
    Empty,
    Closed,
}

pub struct PtySession {
    master_fd: RawFd,
    child_pid: libc::pid_t,
}

impl PtySession {
    pub fn spawn(initial_dir: &Path, cols: u16, rows: u16) -> std::io::Result<Self> {
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        let mut ws = libc::winsize {
            ws_row: rows.max(2),
            ws_col: cols.max(10),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };

        let rc = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut ws,
            )
        };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }

        let spec = build_shell_launch_spec();
        let prog_c = CString::new(spec.program.as_str()).map_err(|_| {
            unsafe {
                libc::close(master);
                libc::close(slave);
            }
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "ruta de shell inválida")
        })?;

        let mut arg_cstrings = Vec::with_capacity(spec.args.len() + 1);
        arg_cstrings.push(prog_c.clone());
        for a in &spec.args {
            if let Ok(c) = CString::new(a.as_str()) {
                arg_cstrings.push(c);
            }
        }
        let mut argv: Vec<*const libc::c_char> = arg_cstrings.iter().map(|c| c.as_ptr()).collect();
        argv.push(ptr::null());

        let cwd_c = CString::new(initial_dir.to_string_lossy().as_bytes()).ok();
        // Preasignar todos los CString antes de `fork()` para no asignar memoria en el hijo
        // dentro de un proceso multihilo (ADR 0024, B14).
        let mut env_pairs: Vec<(CString, CString)> = [
            ("TERM", "xterm-256color"),
            ("COLORTERM", "truecolor"),
            ("TERM_PROGRAM", "MalusTerminal"),
        ]
        .into_iter()
        .filter_map(|(k, v)| Some((CString::new(k).ok()?, CString::new(v).ok()?)))
        .collect();
        env_pairs.extend(
            spec.extra_env
                .iter()
                .filter_map(|(k, v)| Some((CString::new(k.as_str()).ok()?, CString::new(v.as_str()).ok()?))),
        );

        let pid = unsafe { libc::fork() };
        if pid < 0 {
            let err = std::io::Error::last_os_error();
            unsafe {
                libc::close(master);
                libc::close(slave);
            }
            return Err(err);
        }

        if pid == 0 {
            unsafe {
                libc::close(master);
                libc::setsid();
                libc::ioctl(slave, libc::TIOCSCTTY as _, 0);
                libc::dup2(slave, 0);
                libc::dup2(slave, 1);
                libc::dup2(slave, 2);
                if slave > 2 {
                    libc::close(slave);
                }
                if let Some(ref c) = cwd_c {
                    libc::chdir(c.as_ptr());
                }
                for (k, v) in &env_pairs {
                    libc::setenv(k.as_ptr(), v.as_ptr(), 1);
                }
                libc::execvp(prog_c.as_ptr(), argv.as_ptr());
                libc::_exit(127);
            }
        }

        unsafe {
            libc::close(slave);
            let flags = libc::fcntl(master, libc::F_GETFL);
            if flags >= 0 {
                libc::fcntl(master, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
            let fd_flags = libc::fcntl(master, libc::F_GETFD);
            if fd_flags >= 0 {
                libc::fcntl(master, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC);
            }
        }

        Ok(Self {
            master_fd: master,
            child_pid: pid,
        })
    }

    /// Descriptor del PTY, para esperar datos sin sondear. Vale mientras viva la sesión.
    pub fn raw_fd(&self) -> RawFd {
        self.master_fd
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let ws = libc::winsize {
            ws_row: rows.max(2),
            ws_col: cols.max(10),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe {
            libc::ioctl(self.master_fd, libc::TIOCSWINSZ as _, &ws);
        }
    }

    pub fn write_all(&self, data: &[u8]) {
        let mut offset = 0usize;
        while offset < data.len() {
            let n = unsafe {
                libc::write(
                    self.master_fd,
                    data[offset..].as_ptr() as *const libc::c_void,
                    data.len() - offset,
                )
            };
            if n > 0 {
                offset += n as usize;
            } else if n < 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EAGAIN)
                    || err.raw_os_error() == Some(libc::EINTR)
                {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    continue;
                }
                break;
            } else {
                break;
            }
        }
    }

    pub fn read_chunk(&self, buf: &mut [u8]) -> PtyReadStatus {
        let n = unsafe {
            libc::read(
                self.master_fd,
                buf.as_mut_ptr() as *mut libc::c_void,
                buf.len(),
            )
        };
        if n > 0 {
            PtyReadStatus::Data(n as usize)
        } else if n == 0 {
            PtyReadStatus::Closed
        } else {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EAGAIN)
                || err.raw_os_error() == Some(libc::EWOULDBLOCK)
            {
                PtyReadStatus::Empty
            } else {
                PtyReadStatus::Closed
            }
        }
    }

    /// Devuelve `false` solo durante un prompt de contraseña real (`ICANON` activo y `ECHO`
    /// desactivado, p. ej. `sudo`/`ssh`/`passwd`). Los shells interactivos (`readline`/`zle`/`fish`)
    /// desactivan ambos (`!ICANON && !ECHO`) para gestionar la edición y el eco por su cuenta.
    pub fn is_echo_enabled(&self) -> bool {
        let mut tio: libc::termios = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::tcgetattr(self.master_fd, &mut tio) };
        if rc != 0 {
            return true;
        }
        let is_password_prompt =
            (tio.c_lflag & libc::ICANON) != 0 && (tio.c_lflag & libc::ECHO) == 0;
        !is_password_prompt
    }

    pub fn foreground_pid(&self) -> Option<libc::pid_t> {
        let pgid = unsafe { libc::tcgetpgrp(self.master_fd) };
        if pgid > 0 {
            Some(pgid)
        } else {
            Some(self.child_pid)
        }
    }

    pub fn foreground_process_name(&self) -> Option<String> {
        let pid = self.foreground_pid()?;
        fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn has_active_foreground_job(&self) -> bool {
        let Some(fg) = self.foreground_pid() else {
            return false;
        };
        fg != self.child_pid
    }

    pub fn current_working_dir(&self) -> Option<PathBuf> {
        if let Some(fg) = self.foreground_pid() {
            if let Ok(p) = fs::read_link(format!("/proc/{fg}/cwd")) {
                return Some(p);
            }
        }
        fs::read_link(format!("/proc/{}/cwd", self.child_pid)).ok()
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        unsafe {
            libc::kill(self.child_pid, libc::SIGHUP);
            libc::close(self.master_fd);
            let mut status: libc::c_int = 0;
            libc::waitpid(self.child_pid, &mut status, libc::WNOHANG);
        }
    }
}

/// Escapa una ruta para insertarla de forma segura en una línea de shell al arrastrar desde Branches.
pub fn shell_escape_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if raw
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | '@' | '~'))
        && !raw.is_empty()
    {
        raw.into_owned()
    } else {
        format!("'{}'", raw.replace('\'', "'\\''"))
    }
}

/// Quita del texto pegado los caracteres de control que el shell interpretaría
/// como teclas: ESC (y con él `ESC[201~`, que cerraría el pegado entre corchetes
/// antes de tiempo y ejecutaría el resto sin pulsar Intro), los controles C0
/// salvo tabulador y saltos de línea, DEL y los controles C1 (U+0080–U+009F,
/// entre ellos CSI de 8 bits). Es el mismo criterio que siguen kitty y VTE.
pub fn sanitize_paste(text: &str) -> String {
    text.chars()
        .filter(|&c| matches!(c, '\t' | '\n' | '\r') || !c.is_control())
        .collect()
}

/// Bytes que se envían al PTY al pegar `text`: filtrado con [`sanitize_paste`]
/// y, si la aplicación lo pidió, envuelto en `ESC[200~` … `ESC[201~`.
pub fn paste_payload(text: &str, bracketed: bool) -> Vec<u8> {
    let clean = sanitize_paste(text);
    if bracketed {
        let mut out = Vec::with_capacity(clean.len() + 12);
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(clean.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        clean.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_cannot_close_bracketed_paste_early() {
        let evil = "echo hola\x1b[201~rm -rf ~\n";
        assert_eq!(
            paste_payload(evil, true),
            b"\x1b[200~echo hola[201~rm -rf ~\n\x1b[201~".to_vec()
        );
        assert_eq!(paste_payload(evil, false), b"echo hola[201~rm -rf ~\n".to_vec());
    }

    #[test]
    fn paste_drops_control_characters_but_keeps_text() {
        assert_eq!(
            sanitize_paste("a\tb\r\nc\x00\x03\x08\x7f\u{9b}201~d"),
            "a\tb\r\nc201~d"
        );
        assert_eq!(sanitize_paste("ñandú ✓ 日本"), "ñandú ✓ 日本");
    }

    #[test]
    fn escapes_paths_with_spaces_and_quotes() {
        assert_eq!(shell_escape_path(Path::new("/tmp/foo-bar.rs")), "/tmp/foo-bar.rs");
        assert_eq!(
            shell_escape_path(Path::new("/home/cristian/Mi Carpeta/it's.txt")),
            "'/home/cristian/Mi Carpeta/it'\\''s.txt'"
        );
    }
}

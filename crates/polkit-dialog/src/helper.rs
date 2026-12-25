//! Conversación PAM con `polkit-agent-helper-1`, el ayudante estándar de polkit que valida la
//! contraseña (o la huella, si la pila PAM incluye `pam_fprintd`) y responde a polkit como root.
//!
//! Protocolo por líneas: el ayudante escribe `PAM_PROMPT_ECHO_OFF <texto>`, `PAM_PROMPT_ECHO_ON`,
//! `PAM_ERROR_MSG`, `PAM_TEXT_INFO` y termina con `SUCCESS` o `FAILURE`; el agente contesta cada
//! pregunta con una línea.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};

const HELPER_PATHS: &[&str] = &[
    "/usr/lib/polkit-1/polkit-agent-helper-1",
    "/usr/libexec/polkit-agent-helper-1",
    "/usr/lib/policykit-1/polkit-agent-helper-1",
    // NixOS: los programas con setuid no pueden estar en /nix/store.
    "/run/wrappers/bin/polkit-agent-helper-1",
];
/// Ayudante activado por socket de systemd (polkit ≥ 126), si está en uso.
const HELPER_SOCKET: &str = "/run/polkit/agent-helper.socket";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperEvent {
    /// El ayudante pide un dato (`echo` = se puede mostrar, p. ej. un usuario).
    Prompt { echo: bool, text: String },
    Info(String),
    Error(String),
    /// Fin de la conversación: `true` si la autenticación tuvo éxito.
    Done(bool),
}

pub fn parse_helper_line(line: &str) -> Option<HelperEvent> {
    let line = line.trim_end_matches(['\r', '\n']);
    let rest = |prefix: &str| line.strip_prefix(prefix).map(|r| r.trim_start().to_string());
    if let Some(text) = rest("PAM_PROMPT_ECHO_OFF") {
        Some(HelperEvent::Prompt { echo: false, text })
    } else if let Some(text) = rest("PAM_PROMPT_ECHO_ON") {
        Some(HelperEvent::Prompt { echo: true, text })
    } else if let Some(text) = rest("PAM_ERROR_MSG") {
        Some(HelperEvent::Error(text))
    } else if let Some(text) = rest("PAM_TEXT_INFO") {
        Some(HelperEvent::Info(text))
    } else if line == "SUCCESS" {
        Some(HelperEvent::Done(true))
    } else if line == "FAILURE" {
        Some(HelperEvent::Done(false))
    } else {
        None
    }
}

enum Channel {
    Process(Child, std::process::ChildStdin),
    Socket(UnixStream),
}

pub struct HelperSession {
    channel: Option<Channel>,
}

impl HelperSession {
    /// Inicia la conversación para `user`. Los eventos llegan etiquetados con `generation` para
    /// descartar los de una conversación anterior ya cerrada.
    pub fn start(
        user: &str,
        cookie: &str,
        generation: u64,
        tx: async_channel::Sender<(u64, HelperEvent)>,
    ) -> std::io::Result<Self> {
        let (channel, reader): (Channel, Box<dyn std::io::Read + Send>) =
            if std::path::Path::new(HELPER_SOCKET).exists() {
                let mut stream = UnixStream::connect(HELPER_SOCKET)?;
                writeln!(stream, "{user}")?;
                writeln!(stream, "{cookie}")?;
                let reader = stream.try_clone()?;
                (Channel::Socket(stream), Box::new(reader))
            } else {
                let helper = HELPER_PATHS
                    .iter()
                    .find(|p| std::path::Path::new(p).exists())
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            "polkit-agent-helper-1 no encontrado",
                        )
                    })?;
                let mut child = Command::new(helper)
                    .arg(user)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()?;
                let mut stdin = child.stdin.take().expect("stdin del ayudante");
                let stdout = child.stdout.take().expect("stdout del ayudante");
                writeln!(stdin, "{cookie}")?;
                stdin.flush()?;
                (Channel::Process(child, stdin), Box::new(stdout))
            };

        std::thread::spawn(move || {
            let mut finished = false;
            for line in BufReader::new(reader).lines() {
                let Ok(line) = line else { break };
                if let Some(ev) = parse_helper_line(&line) {
                    finished = matches!(ev, HelperEvent::Done(_));
                    if tx.send_blocking((generation, ev)).is_err() || finished {
                        break;
                    }
                }
            }
            if !finished {
                let _ = tx.send_blocking((generation, HelperEvent::Done(false)));
            }
        });

        Ok(Self {
            channel: Some(channel),
        })
    }

    pub fn respond(&mut self, text: &str) {
        let res = match self.channel.as_mut() {
            Some(Channel::Process(_, stdin)) => {
                writeln!(stdin, "{text}").and_then(|_| stdin.flush())
            }
            Some(Channel::Socket(stream)) => writeln!(stream, "{text}"),
            None => Ok(()),
        };
        if let Err(err) = res {
            tracing::warn!("🛡️ [Polkit] No se pudo responder al ayudante: {err}");
        }
    }

    pub fn stop(&mut self) {
        match self.channel.take() {
            Some(Channel::Process(mut child, stdin)) => {
                drop(stdin);
                let _ = child.kill();
                let _ = child.wait();
            }
            Some(Channel::Socket(stream)) => {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            None => {}
        }
    }
}

impl Drop for HelperSession {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_helper_protocol_lines() {
        assert_eq!(
            parse_helper_line("PAM_PROMPT_ECHO_OFF Contraseña: \n"),
            Some(HelperEvent::Prompt {
                echo: false,
                text: "Contraseña: ".into()
            })
        );
        assert_eq!(
            parse_helper_line("PAM_PROMPT_ECHO_ON login:"),
            Some(HelperEvent::Prompt {
                echo: true,
                text: "login:".into()
            })
        );
        assert_eq!(
            parse_helper_line("PAM_TEXT_INFO Place your finger on the reader"),
            Some(HelperEvent::Info("Place your finger on the reader".into()))
        );
        assert_eq!(
            parse_helper_line("PAM_ERROR_MSG Failed to match fingerprint"),
            Some(HelperEvent::Error("Failed to match fingerprint".into()))
        );
        assert_eq!(parse_helper_line("SUCCESS"), Some(HelperEvent::Done(true)));
        assert_eq!(parse_helper_line("FAILURE"), Some(HelperEvent::Done(false)));
        assert_eq!(parse_helper_line("ruido"), None);
    }
}

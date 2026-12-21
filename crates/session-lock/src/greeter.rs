//! Cliente IPC para `greetd` sobre socket Unix (`$GREETD_SOCK`).
//!
//! Protocolo oficial de `greetd`:
//! Cada mensaje (tanto petición como respuesta) se enmarca con un entero de 32 bits
//! sin signo en little-endian (`u32::to_le_bytes`) seguido del payload JSON UTF-8.

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_IPC_FRAME_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GreetdRequest {
    CreateSession { username: String },
    PostAuthMessageResponse { response: Option<String> },
    StartSession { cmd: Vec<String>, env: Vec<String> },
    CancelSession,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GreetdResponse {
    Success,
    Error {
        error_type: String,
        description: String,
    },
    AuthMessage {
        auth_message_type: String,
        auth_message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GreeterAuthOutcome {
    /// Sesión autenticada e iniciada correctamente; el greeter y el compositor deben cerrar.
    SessionStarted,
    /// Credenciales rechazadas por PAM/greetd (se muestra error y se permite reintentar).
    AuthFailed(String),
    /// Fallo de comunicación o error técnico del socket de `greetd`.
    TransportError(String),
}

/// Resuelve la ruta del socket de `greetd` desde la variable de entorno `GREETD_SOCK`.
pub fn greetd_socket_path() -> Option<PathBuf> {
    std::env::var_os("GREETD_SOCK")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn write_frame<W: Write>(stream: &mut W, req: &GreetdRequest) -> Result<(), String> {
    let mut payload =
        serde_json::to_vec(req).map_err(|e| format!("Error serializando JSON: {e}"))?;
    let len = match u32::try_from(payload.len()) {
        Ok(n) => n,
        Err(_) => {
            malus_de_common::pam_auth::zeroize_bytes(&mut payload);
            return Err("Mensaje IPC demasiado grande".to_string());
        }
    };
    let write_res = stream
        .write_all(&len.to_le_bytes())
        .map_err(|e| format!("Error escribiendo longitud IPC: {e}"))
        .and_then(|()| {
            stream
                .write_all(&payload)
                .map_err(|e| format!("Error escribiendo payload IPC: {e}"))
        })
        .and_then(|()| {
            stream
                .flush()
                .map_err(|e| format!("Error vaciando stream IPC: {e}"))
        });
    // Sobrescribir el búfer JSON (puede contener la contraseña) antes de liberarlo (ADR 0024, B13).
    malus_de_common::pam_auth::zeroize_bytes(&mut payload);
    write_res
}

fn read_frame<R: Read>(stream: &mut R) -> Result<GreetdResponse, String> {
    let mut len_buf = [0u8; 4];
    stream
        .read_exact(&mut len_buf)
        .map_err(|e| format!("Error leyendo longitud IPC: {e}"))?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_IPC_FRAME_BYTES {
        return Err(format!("Tamaño de frame IPC inválido: {len} bytes"));
    }
    let mut payload = vec![0u8; len];
    stream
        .read_exact(&mut payload)
        .map_err(|e| format!("Error leyendo payload IPC: {e}"))?;
    serde_json::from_slice::<GreetdResponse>(&payload)
        .map_err(|e| format!("Error deserializando respuesta de greetd: {e}"))
}

fn exchange(stream: &mut UnixStream, req: &GreetdRequest) -> Result<GreetdResponse, String> {
    write_frame(stream, req)?;
    read_frame(stream)
}

fn try_cancel_session(stream: &mut UnixStream) {
    let _ = exchange(stream, &GreetdRequest::CancelSession);
}

/// Ejecuta el ciclo completo de autenticación e inicio de sesión contra `greetd`:
/// `create_session -> (auth_message -> post_auth_message_response)* -> start_session`.
pub fn authenticate_and_start_session(
    socket_path: &Path,
    username: &str,
    password: &str,
    session_cmd: &[String],
    session_env: &[String],
) -> GreeterAuthOutcome {
    if username.trim().is_empty() {
        return GreeterAuthOutcome::AuthFailed("Nombre de usuario vacío".to_string());
    }
    if session_cmd.is_empty() {
        return GreeterAuthOutcome::TransportError("Comando de sesión vacío".to_string());
    }

    let mut stream = match UnixStream::connect(socket_path) {
        Ok(s) => s,
        Err(err) => {
            return GreeterAuthOutcome::TransportError(format!(
                "No se pudo conectar a {}: {err}",
                socket_path.display()
            ));
        }
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let mut response = match exchange(
        &mut stream,
        &GreetdRequest::CreateSession {
            username: username.trim().to_string(),
        },
    ) {
        Ok(r) => r,
        Err(err) => return GreeterAuthOutcome::TransportError(err),
    };

    let mut sent_password = false;
    // Bucle acotado para conversaciones PAM (mensajes info/error/secret)
    for _step in 0..8 {
        match response {
            GreetdResponse::Success => {
                // PAM autenticó la sesión; ahora lanzar el comando de escritorio elegido.
                match exchange(
                    &mut stream,
                    &GreetdRequest::StartSession {
                        cmd: session_cmd.to_vec(),
                        env: session_env.to_vec(),
                    },
                ) {
                    Ok(GreetdResponse::Success) => return GreeterAuthOutcome::SessionStarted,
                    Ok(GreetdResponse::Error { description, .. }) => {
                        try_cancel_session(&mut stream);
                        return GreeterAuthOutcome::TransportError(description);
                    }
                    Ok(other) => {
                        try_cancel_session(&mut stream);
                        return GreeterAuthOutcome::TransportError(format!(
                            "Respuesta inesperada tras start_session: {other:?}"
                        ));
                    }
                    Err(err) => return GreeterAuthOutcome::TransportError(err),
                }
            }
            GreetdResponse::AuthMessage {
                auth_message_type,
                auth_message,
            } => {
                let reply = match auth_message_type.as_str() {
                    "secret" => {
                        if sent_password {
                            // Evitar bucle infinito si PAM vuelve a pedir secreto tras un rechazo
                            try_cancel_session(&mut stream);
                            return GreeterAuthOutcome::AuthFailed(auth_message);
                        }
                        sent_password = true;
                        Some(password.to_string())
                    }
                    "visible" => Some(username.trim().to_string()),
                    "info" | "error" => None,
                    _ => None,
                };
                let mut req = GreetdRequest::PostAuthMessageResponse { response: reply };
                let exchange_res = exchange(&mut stream, &req);
                if let GreetdRequest::PostAuthMessageResponse {
                    response: Some(ref mut secret),
                } = req
                {
                    malus_de_common::pam_auth::zeroize_string(secret);
                }
                response = match exchange_res {
                    Ok(r) => r,
                    Err(err) => return GreeterAuthOutcome::TransportError(err),
                };
            }
            GreetdResponse::Error {
                error_type,
                description,
            } => {
                try_cancel_session(&mut stream);
                if error_type == "auth_error" {
                    return GreeterAuthOutcome::AuthFailed(description);
                }
                return GreeterAuthOutcome::TransportError(format!("{error_type}: {description}"));
            }
        }
    }

    try_cancel_session(&mut stream);
    GreeterAuthOutcome::TransportError(
        "La conversación PAM excedió el máximo de pasos permitidos".to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::thread;

    fn read_req(stream: &mut UnixStream) -> GreetdRequest {
        let mut len_buf = [0u8; 4];
        stream.read_exact(&mut len_buf).unwrap();
        let len = u32::from_le_bytes(len_buf) as usize;
        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf).unwrap();
        serde_json::from_slice(&buf).unwrap()
    }

    fn write_resp(stream: &mut UnixStream, resp: &GreetdResponse) {
        let payload = serde_json::to_vec(resp).unwrap();
        let len = (payload.len() as u32).to_le_bytes();
        stream.write_all(&len).unwrap();
        stream.write_all(&payload).unwrap();
        stream.flush().unwrap();
    }

    #[test]
    fn greetd_ipc_happy_path_authenticates_and_starts_session() {
        let sock_path = std::env::temp_dir().join(format!(
            "malus-greetd-test-ok-{}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path).unwrap();

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            assert_eq!(
                read_req(&mut conn),
                GreetdRequest::CreateSession {
                    username: "cristian".into()
                }
            );
            write_resp(
                &mut conn,
                &GreetdResponse::AuthMessage {
                    auth_message_type: "secret".into(),
                    auth_message: "Password:".into(),
                },
            );
            assert_eq!(
                read_req(&mut conn),
                GreetdRequest::PostAuthMessageResponse {
                    response: Some("s3cr3t".into())
                }
            );
            write_resp(&mut conn, &GreetdResponse::Success);
            assert_eq!(
                read_req(&mut conn),
                GreetdRequest::StartSession {
                    cmd: vec!["/usr/local/bin/malus-session".into()],
                    env: vec!["XDG_SESSION_TYPE=wayland".into()],
                }
            );
            write_resp(&mut conn, &GreetdResponse::Success);
        });

        let outcome = authenticate_and_start_session(
            &sock_path,
            "cristian",
            "s3cr3t",
            &["/usr/local/bin/malus-session".into()],
            &["XDG_SESSION_TYPE=wayland".into()],
        );
        server.join().unwrap();
        let _ = std::fs::remove_file(&sock_path);

        assert_eq!(outcome, GreeterAuthOutcome::SessionStarted);
    }

    #[test]
    fn greetd_ipc_cancels_session_on_auth_error() {
        let sock_path = std::env::temp_dir().join(format!(
            "malus-greetd-test-fail-{}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path).unwrap();

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _ = read_req(&mut conn);
            write_resp(
                &mut conn,
                &GreetdResponse::AuthMessage {
                    auth_message_type: "secret".into(),
                    auth_message: "Password:".into(),
                },
            );
            let _ = read_req(&mut conn);
            write_resp(
                &mut conn,
                &GreetdResponse::Error {
                    error_type: "auth_error".into(),
                    description: "Authentication failure".into(),
                },
            );
            assert_eq!(read_req(&mut conn), GreetdRequest::CancelSession);
            write_resp(&mut conn, &GreetdResponse::Success);
        });

        let outcome = authenticate_and_start_session(
            &sock_path,
            "cristian",
            "wrong",
            &["/usr/local/bin/malus-session".into()],
            &[],
        );
        server.join().unwrap();
        let _ = std::fs::remove_file(&sock_path);

        assert_eq!(
            outcome,
            GreeterAuthOutcome::AuthFailed("Authentication failure".into())
        );
    }
}

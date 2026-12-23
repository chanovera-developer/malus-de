//! Demonio headless del agente de autenticación de polkit de Malus DE (ADR 0026).
//!
//! No enlaza GTK4 ni GLib: permanece residente escuchando `org.freedesktop.PolicyKit1`
//! por D-Bus y solo lanza `malus-de-polkit-dialog` bajo demanda cuando llega una petición,
//! pasando el `AuthRequest` por tubería `stdin` (nunca en argumentos CLI).

mod agent;

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};

use agent::{AgentEvent, AuthRequest};

enum LoopEvent {
    Agent(AgentEvent),
    DialogFinished { cookie: String, success: bool },
}

struct ActiveDialog {
    cookie: String,
    pid: u32,
    /// Mantener `stdin` abierto permite al diálogo detectar cancelación o muerte del padre por EOF.
    stdin: Option<ChildStdin>,
    reply: async_channel::Sender<bool>,
}

fn resolve_dialog_binary() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("malus-de-polkit-dialog");
            if sibling.is_file() {
                return sibling;
            }
        }
    }
    let system = PathBuf::from("/usr/local/bin/malus-de-polkit-dialog");
    if system.is_file() {
        return system;
    }
    PathBuf::from("malus-de-polkit-dialog")
}

fn spawn_dialog(
    request: AuthRequest,
    reply: async_channel::Sender<bool>,
    loop_tx: async_channel::Sender<LoopEvent>,
) -> Option<ActiveDialog> {
    let cookie = request.cookie.clone();
    let payload = match serde_json::to_string(&request) {
        Ok(json) => json,
        Err(err) => {
            tracing::error!("🛡️ [Polkit] No se pudo serializar la petición: {err}");
            let _ = reply.try_send(false);
            return None;
        }
    };

    let bin = resolve_dialog_binary();
    let mut child = match Command::new(&bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(err) => {
            tracing::error!("🛡️ [Polkit] No se pudo lanzar {:?}: {err}", bin);
            let _ = reply.try_send(false);
            return None;
        }
    };

    let pid = child.id();
    let mut stdin = child.stdin.take();
    if let Some(ref mut pipe) = stdin {
        if let Err(err) = writeln!(pipe, "{payload}").and_then(|_| pipe.flush()) {
            tracing::error!("🛡️ [Polkit] Error enviando petición al diálogo: {err}");
            let _ = child.kill();
            let _ = child.wait();
            let _ = reply.try_send(false);
            return None;
        }
    }

    let cookie_wait = cookie.clone();
    std::thread::spawn(move || {
        let success = child.wait().is_ok_and(|s| s.success());
        let _ = loop_tx.send_blocking(LoopEvent::DialogFinished {
            cookie: cookie_wait,
            success,
        });
    });

    Some(ActiveDialog {
        cookie,
        pid,
        stdin,
        reply,
    })
}

fn cancel_active(active: &mut ActiveDialog) {
    // Cerrar stdin + SIGTERM permite al diálogo liberar FprintClaim y detener polkit-agent-helper-1.
    drop(active.stdin.take());
    unsafe {
        libc::kill(active.pid as libc::pid_t, libc::SIGTERM);
    }
}

fn main() {
    malus_de_common::logging::init_logging("malus_de_polkit_agent");

    let (agent_tx, agent_rx) = async_channel::unbounded::<AgentEvent>();
    let (loop_tx, loop_rx) = async_channel::unbounded::<LoopEvent>();
    agent::spawn(agent_tx);

    let forward_tx = loop_tx.clone();
    std::thread::spawn(move || {
        while let Ok(ev) = agent_rx.recv_blocking() {
            if forward_tx.send_blocking(LoopEvent::Agent(ev)).is_err() {
                break;
            }
        }
    });

    let mut queue: VecDeque<(AuthRequest, async_channel::Sender<bool>)> = VecDeque::new();
    let mut active: Option<ActiveDialog> = None;

    tracing::info!("🛡️ [Polkit] Agente headless en espera de solicitudes");
    while let Ok(ev) = loop_rx.recv_blocking() {
        match ev {
            LoopEvent::Agent(AgentEvent::Begin { request, reply }) => {
                queue.push_back((request, reply));
                if active.is_none() {
                    while let Some((req, rep)) = queue.pop_front() {
                        if let Some(dlg) = spawn_dialog(req, rep, loop_tx.clone()) {
                            active = Some(dlg);
                            break;
                        }
                    }
                }
            }
            LoopEvent::Agent(AgentEvent::Cancel { cookie }) => {
                queue.retain(|(req, reply)| {
                    let keep = req.cookie != cookie;
                    if !keep {
                        let _ = reply.try_send(false);
                    }
                    keep
                });
                if let Some(ref mut dlg) = active {
                    if dlg.cookie == cookie {
                        cancel_active(dlg);
                    }
                }
            }
            LoopEvent::DialogFinished { cookie, success } => {
                if active.as_ref().is_some_and(|d| d.cookie == cookie) {
                    if let Some(dlg) = active.take() {
                        let _ = dlg.reply.try_send(success);
                    }
                }
                if active.is_none() {
                    while let Some((req, rep)) = queue.pop_front() {
                        if let Some(dlg) = spawn_dialog(req, rep, loop_tx.clone()) {
                            active = Some(dlg);
                            break;
                        }
                    }
                }
            }
        }
    }
}

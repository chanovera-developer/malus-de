//! Bloqueo antes de suspender (M18).
//!
//! logind avisa con `PrepareForSleep` y espera a quien tenga un inhibidor `delay` de `sleep`
//! (5 s como mucho, `InhibitDelayMaxSec`). El compositor tiene uno y lo suelta cuando la sesión
//! está bloqueada y ninguna pantalla muestra ya el escritorio: el equipo despierta con el último
//! fotograma que quedó en la gráfica.
//!
//! El escritorio se oculta en cuanto llega el aviso, sin esperar al programa de bloqueo. Si ese
//! programa falla o tarda, el equipo despierta en negro y se relanza, pero nunca abierto.

use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use smithay::reexports::calloop::channel::{channel, Event, Sender};
use smithay::reexports::calloop::LoopHandle;

use crate::state::MalusState;

/// Menos que el plazo de logind, que suspendería igualmente al agotarse.
const MAX_HOLD: Duration = Duration::from_secs(4);

#[derive(Debug)]
enum SleepEvent {
    /// El equipo va a suspenderse; espera mientras el inhibidor siga abierto.
    Preparing(Option<OwnedFd>),
    /// Despertó, o la suspensión se canceló.
    Resumed,
}

#[derive(Debug)]
struct Pending {
    since: Instant,
    _inhibitor: Option<OwnedFd>,
}

#[derive(Debug, Default)]
pub struct SleepState {
    pending: Option<Pending>,
}

impl SleepState {
    /// La suspensión espera a que se oculte el escritorio.
    pub fn is_waiting(&self) -> bool {
        self.pending.is_some()
    }
}

impl MalusState {
    /// Sigue las suspensiones de logind. La pantalla de acceso no lo necesita: no hay sesión.
    pub fn enable_lock_on_sleep(&mut self, handle: &LoopHandle<'static, MalusState>) {
        let (sender, events) = channel();
        let added = handle.insert_source(events, |event, _, state: &mut MalusState| {
            if let Event::Msg(event) = event {
                state.on_sleep_event(event);
            }
        });
        if let Err(err) = added {
            tracing::error!("No se bloqueará al suspender: {err}");
            return;
        }
        std::thread::spawn(move || {
            if let Err(err) = zbus::block_on(logind::watch(&sender)) {
                tracing::error!("No se bloqueará al suspender: {err}");
            }
        });
    }

    fn on_sleep_event(&mut self, event: SleepEvent) {
        match event {
            SleepEvent::Preparing(inhibitor) => {
                tracing::info!("😴 El equipo va a suspenderse");
                self.sleep.pending = Some(Pending {
                    since: Instant::now(),
                    _inhibitor: inhibitor,
                });
                self.lock_before_sleep();
            }
            SleepEvent::Resumed => {
                tracing::info!("⏰ El equipo despertó");
                self.sleep.pending = None;
            }
        }
    }

    /// Deja suspender cuando ya es seguro. `desktop_hidden`: ninguna pantalla muestra el
    /// escritorio. Va en cada vuelta del bucle mientras `is_waiting`.
    pub fn tick_sleep(&mut self, now: Instant, desktop_hidden: bool) {
        let Some(since) = self.sleep.pending.as_ref().map(|pending| pending.since) else {
            return;
        };
        // Se desbloqueó justo al suspender.
        self.lock_before_sleep();
        let waited = now.saturating_duration_since(since);
        let lock_screen_up = self.lock_focus_surface().is_some();
        if desktop_hidden && lock_screen_up {
            tracing::info!("🔒 Listo para suspender ({} ms)", waited.as_millis());
        } else if waited >= MAX_HOLD {
            tracing::warn!(
                "🔒 Se suspende sin terminar de bloquear (oculto={desktop_hidden}, bloqueo={lock_screen_up})"
            );
        } else {
            return;
        }
        self.sleep.pending = None;
    }
}

mod logind {
    use super::*;
    use futures_lite::StreamExt;

    pub(super) async fn watch(events: &Sender<SleepEvent>) -> zbus::Result<()> {
        let connection = zbus::Connection::system().await?;
        let manager = zbus::Proxy::new(
            &connection,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )
        .await?;
        // Antes de pedir el inhibidor, para no perder ningún aviso.
        let mut signals = manager.receive_signal("PrepareForSleep").await?;
        let mut inhibitor = inhibit(&manager).await;
        while let Some(signal) = signals.next().await {
            let sent = if signal.body().deserialize::<bool>()? {
                events.send(SleepEvent::Preparing(inhibitor.take()))
            } else {
                inhibitor = inhibit(&manager).await;
                events.send(SleepEvent::Resumed)
            };
            // El compositor se está cerrando.
            if sent.is_err() {
                break;
            }
        }
        Ok(())
    }

    /// Sin él también se bloquea, pero el equipo puede suspenderse antes de que se dibuje.
    pub(super) async fn inhibit(manager: &zbus::Proxy<'_>) -> Option<OwnedFd> {
        let args = ("sleep", "Malus DE", "Lock the session before sleeping", "delay");
        match manager.call::<_, _, zbus::zvariant::OwnedFd>("Inhibit", &args).await {
            Ok(fd) => {
                let fd = OwnedFd::from(fd);
                // zbus lo recibe sin CLOEXEC: la pantalla de bloqueo lo heredaría y soltarlo aquí
                // no serviría de nada.
                if let Err(err) = rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC) {
                    tracing::warn!("El inhibidor de suspensión se puede heredar: {err}");
                }
                Some(fd)
            }
            Err(err) => {
                tracing::warn!("logind no concede el inhibidor de suspensión: {err}");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Con el logind real, sin suspender: `cargo test -p malus-de-compositor real_logind -- --ignored`
    #[test]
    #[ignore = "necesita logind y una sesión activa"]
    fn real_logind_grants_and_releases_the_inhibitor() {
        let listed = || {
            let out = std::process::Command::new("systemd-inhibit")
                .args(["--list", "--no-pager", "--no-legend"])
                .output()
                .unwrap();
            let pid = std::process::id().to_string();
            String::from_utf8_lossy(&out.stdout).lines().any(|line| {
                line.contains("Malus DE") && line.contains("delay") && line.contains(&pid)
            })
        };
        let inhibitor = zbus::block_on(async {
            let connection = zbus::Connection::system().await.unwrap();
            let manager = zbus::Proxy::new(
                &connection,
                "org.freedesktop.login1",
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
            )
            .await
            .unwrap();
            logind::inhibit(&manager).await
        });
        assert!(inhibitor.is_some() && listed());
        drop(inhibitor);
        std::thread::sleep(Duration::from_millis(200));
        assert!(!listed());
    }
}

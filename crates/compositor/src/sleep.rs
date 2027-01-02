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
    Lid(bool),
}

#[derive(Debug)]
struct Pending {
    since: Instant,
    _inhibitor: Option<OwnedFd>,
}

#[derive(Debug, Default)]
pub struct SleepState {
    pending: Option<Pending>,
    pub lid: Lid,
}

/// logind ya suspende al cerrar la tapa sin pantallas externas. Con un
/// monitor conectado suele ignorarla: ahí Malus decide según el adaptador.
#[derive(Debug, Default)]
pub struct Lid {
    pub closed: bool,
    pub external_only: bool,
    requested: bool,
}

impl Lid {
    /// Devuelve si hay que suspender. También se evalúa al desenchufar el
    /// cargador o retirar la última pantalla sin abrir la tapa.
    pub fn update(&mut self, on_battery: bool, external: bool) -> bool {
        let was_external = self.external_only;
        self.external_only = self.closed && external && !on_battery;
        if !self.closed || self.external_only {
            self.requested = false;
            return false;
        }
        (external || was_external) && !std::mem::replace(&mut self.requested, true)
    }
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
        let lid = sender.clone();
        std::thread::spawn(move || {
            if let Err(err) = zbus::block_on(logind::watch_lid(&lid)) {
                tracing::warn!("No se pudo seguir la tapa: {err}");
                let _ = lid.send(SleepEvent::Lid(false));
            }
        });
        std::thread::spawn(move || {
            if let Err(err) = zbus::block_on(logind::watch(&sender)) {
                tracing::error!("No se bloqueará al suspender: {err}");
            }
        });
    }

    fn on_sleep_event(&mut self, event: SleepEvent) {
        match event {
            SleepEvent::Lid(closed) => {
                if self.sleep.lid.closed != closed {
                    self.sleep.lid.closed = closed;
                    self.idle.refresh_power_soon();
                    if !closed { self.note_user_activity(); }
                }
            }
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
                self.note_user_activity();
            }
        }
    }

    /// La petición pasa por logind, nunca fuerza la suspensión ni pide
    /// autenticación interactiva. PrepareForSleep sigue la ruta de bloqueo habitual.
    pub fn request_suspend(&mut self, lid: bool) {
        if self.sleep.is_waiting() || self.greeter_mode { return }
        self.lock_before_sleep();
        std::thread::spawn(move || {
            if let Err(err) = zbus::block_on(logind::suspend(lid)) {
                tracing::warn!("No se pudo suspender el equipo: {err}");
            }
        });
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

    async fn manager(bus: &zbus::Connection) -> zbus::Result<zbus::Proxy<'_>> {
        zbus::Proxy::new(bus, "org.freedesktop.login1", "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager").await
    }

    pub(super) async fn watch_lid(events: &Sender<SleepEvent>) -> zbus::Result<()> {
        let bus = malus_de_common::dbus::system().await?;
        let service = manager(&bus).await?;
        let mut changes = service.receive_property_changed::<bool>("LidClosed").await;
        while let Some(change) = changes.next().await {
            if events.send(SleepEvent::Lid(change.get().await?)).is_err() { break }
        }
        Ok(())
    }

    pub(super) async fn suspend(lid: bool) -> zbus::Result<()> {
        let bus = malus_de_common::dbus::system().await?;
        let service = manager(&bus).await?;
        suspend_with(&service, lid).await
    }

    pub(super) async fn suspend_with(service: &zbus::Proxy<'_>, lid: bool) -> zbus::Result<()> {
        if service.get_property::<bool>("PreparingForSleep").await?
            || (lid && !service.get_property::<bool>("LidClosed").await?)
        {
            return Ok(());
        }
        let blocked: String = service.get_property("BlockInhibited").await?;
        if blocked.split(':').any(|what| what == "sleep" || (!lid && what == "idle")) {
            return Ok(());
        }
        service.call("Suspend", &(false,)).await
    }

    pub(super) async fn watch(events: &Sender<SleepEvent>) -> zbus::Result<()> {
        let connection = malus_de_common::dbus::system().await?;
        let manager = manager(&connection).await?;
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

    #[test]
    fn lid_keeps_the_external_desktop_only_while_powered() {
        let mut lid = Lid::default();
        assert!(!lid.update(false, true));
        lid.closed = true;
        assert!(!lid.update(false, true));
        assert!(lid.external_only);
        assert!(lid.update(true, true));
        assert!(!lid.external_only);
        assert!(!lid.update(true, true));
        lid.closed = false;
        assert!(!lid.update(true, true));
        lid.closed = true;
        assert!(!lid.update(false, true));
        assert!(lid.update(false, false));
        assert!(!lid.update(false, false));
    }

    #[test]
    fn normal_closure_is_left_to_logind_and_reopening_restores_the_panel() {
        let mut lid = Lid { closed: true, ..Default::default() };
        assert!(!lid.update(true, false));
        assert!(!lid.external_only);
        assert!(!lid.update(false, true));
        assert!(lid.external_only);
        lid.closed = false;
        assert!(!lid.update(false, true));
        assert!(!lid.external_only);
    }

    struct FakePower {
        blocked: String,
        requests: std::sync::Arc<std::sync::atomic::AtomicU32>,
    }

    #[zbus::interface(name = "org.malus_de.TestPower")]
    impl FakePower {
        #[zbus(property)]
        fn preparing_for_sleep(&self) -> bool { false }

        #[zbus(property)]
        fn lid_closed(&self) -> bool { false }

        #[zbus(property)]
        fn block_inhibited(&self) -> String { self.blocked.clone() }

        fn suspend(&self, interactive: bool) {
            assert!(!interactive);
            self.requests.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    #[test]
    #[ignore = "requiere dbus-run-session"]
    fn simulated_suspend_respects_inhibitors_and_rechecks_lid() {
        use std::sync::{Arc, atomic::{AtomicU32, Ordering}};
        let requests = Arc::new(AtomicU32::new(0));
        zbus::block_on(async {
            let mut builder = zbus::connection::Builder::session().unwrap();
            for (path, blocked) in [("/free", ""), ("/busy", "shutdown:sleep"), ("/idle", "idle")] {
                builder = builder.serve_at(path, FakePower {
                    blocked: blocked.into(), requests: requests.clone(),
                }).unwrap();
            }
            let server = builder.build().await.unwrap();
            let bus = zbus::Connection::session().await.unwrap();
            for (path, lid, count) in [("/busy", false, 0), ("/idle", false, 0),
                ("/free", true, 0), ("/free", false, 1)] {
                let proxy = zbus::Proxy::new(&bus, server.unique_name().unwrap().as_str(), path,
                    "org.malus_de.TestPower").await.unwrap();
                logind::suspend_with(&proxy, lid).await.unwrap();
                assert_eq!(requests.load(Ordering::Relaxed), count);
            }
        })
    }

    #[test]
    #[ignore = "necesita logind con sensor de tapa"]
    fn real_logind_reports_lid() {
        use futures_lite::StreamExt;
        zbus::block_on(async {
            let bus = zbus::Connection::system().await.unwrap();
            let manager = zbus::Proxy::new(&bus, "org.freedesktop.login1", "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager").await.unwrap();
            let mut changes = manager.receive_property_changed::<bool>("LidClosed").await;
            let lid = changes.next().await.unwrap().get().await.unwrap();
            assert_eq!(lid, manager.get_property::<bool>("LidClosed").await.unwrap());
        })
    }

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

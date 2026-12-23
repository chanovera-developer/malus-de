//! Proxies de la VPN conectada: los aplica al sistema mientras la VPN está activa y restaura
//! los anteriores al desconectarse (ver `malus_de_common::vpn_prefs`), como en macOS, donde los
//! proxies pertenecen al servicio VPN.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4::gio;
use gtk4::prelude::*;
use malus_de_common::vpn_prefs::{active_vpn_uuids, VpnPreferences};
use malus_de_ui::system_proxy::sync_vpn_proxy;
use tracing::warn;

/// Espera tras el último cambio antes de sincronizar (NetworkManager emite varias señales
/// seguidas al conectar).
const DEBOUNCE: Duration = Duration::from_millis(400);

#[derive(Default)]
struct SyncState {
    running: Cell<bool>,
    pending: Cell<bool>,
    timer: RefCell<Option<glib::SourceId>>,
}

thread_local! {
    /// Objetos que deben seguir vivos mientras corre la barra (monitor del archivo y
    /// suscripción a NetworkManager).
    static KEEP_ALIVE: RefCell<Vec<glib::Object>> = const { RefCell::new(Vec::new()) };
}

/// Empieza a vigilar las conexiones activas de NetworkManager y las preferencias de VPN.
pub fn start() {
    let state = Rc::new(SyncState::default());
    schedule(&state);

    if let Ok(bus) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) {
        let st = state.clone();
        // La suscripción vive lo que la conexión (que se guarda abajo).
        let _ = bus.signal_subscribe(
            Some("org.freedesktop.NetworkManager"),
            Some("org.freedesktop.DBus.Properties"),
            Some("PropertiesChanged"),
            Some("/org/freedesktop/NetworkManager"),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, params| {
                let changed = params
                    .try_child_get::<glib::VariantDict>(1)
                    .ok()
                    .flatten()
                    .is_some_and(|d| d.contains("ActiveConnections"));
                if changed {
                    schedule(&st);
                }
            },
        );
        KEEP_ALIVE.with(|k| k.borrow_mut().push(bus.upcast()));
    }

    let file = gio::File::for_path(VpnPreferences::path());
    if let Ok(monitor) = file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
        let st = state.clone();
        monitor.connect_changed(move |_, _, _, _| schedule(&st));
        KEEP_ALIVE.with(|k| k.borrow_mut().push(monitor.upcast()));
    }
}

fn schedule(state: &Rc<SyncState>) {
    if let Some(id) = state.timer.borrow_mut().take() {
        id.remove();
    }
    let st = state.clone();
    let id = glib::timeout_add_local_once(DEBOUNCE, move || {
        st.timer.borrow_mut().take();
        run(&st);
    });
    *state.timer.borrow_mut() = Some(id);
}

fn run(state: &Rc<SyncState>) {
    if state.running.replace(true) {
        state.pending.set(true);
        return;
    }
    let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(sync_vpn_proxy(&active_vpn_uuids()));
    });
    let st = state.clone();
    glib::spawn_future_local(async move {
        if let Ok(Err(err)) = rx.recv().await {
            warn!("[TopBar] No se pudieron aplicar los proxies de la VPN: {err}");
        }
        st.running.set(false);
        if st.pending.replace(false) {
            schedule(&st);
        }
    });
}

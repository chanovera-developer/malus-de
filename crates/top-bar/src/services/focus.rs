//! Lleva el Enfoque: observa lo que activa un perfil sin que nadie lo pida (la app que se usa, la red, una
//! pantalla completa), aplica sus filtros mientras dura y se lo cuenta a las apps y al teléfono. Las reglas están
//! en `malus_de_common::focus`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use malus_de_common::config::{is_dark_mode_active, write_file_atomic_if_changed};
use malus_de_common::focus::{Context, FocusConfig, FocusModeConfig, Triggered, When, DO_NOT_DISTURB};
use malus_de_common::housekeeping::state_dir;
use malus_de_common::ipc::AppSwitcherItem;
use malus_de_common::usage::{self, Moment};
use serde::{Deserialize, Serialize};

use super::focus_phone;
use super::network::NetworkService;
use crate::ui::power_profile::PowerMode;
use crate::ui::{cc_controls, control_center, status_tray};

/// Lo que tiene que durar algo para que cuente: pasar un momento por otra app no quita el enfoque.
const STEADY: Duration = Duration::from_secs(2);
/// Cada cuánto se mira la red, y solo si algún perfil depende de ella.
const NETWORK_EVERY: Duration = Duration::from_secs(10);

/// Un valor que solo se da por bueno cuando lleva un rato igual.
struct Steady<T> {
    now: T,
    since: Instant,
    settled: T,
}

impl<T: Clone + PartialEq + Default> Steady<T> {
    fn new() -> Self {
        Self { now: T::default(), since: Instant::now(), settled: T::default() }
    }

    fn see(&mut self, value: T, at: Instant) {
        if self.now != value {
            self.now = value;
            self.since = at;
        }
    }

    fn settle(&mut self, at: Instant) -> T {
        if at.duration_since(self.since) >= STEADY {
            self.settled = self.now.clone();
        }
        self.settled.clone()
    }
}

/// Lo que había antes de que un filtro lo cambiara.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Kept<T> {
    was: T,
    set: T,
}

/// Qué poner para que quede lo que pide el enfoque, o lo que había cuando deja de pedirlo. Si entretanto se ha
/// cambiado a mano, se respeta.
fn adjust<T: Copy + PartialEq>(now: T, wanted: Option<T>, kept: &mut Option<Kept<T>>) -> Option<T> {
    match (wanted, *kept) {
        (Some(set), Some(known)) if known.set == set => None,
        (Some(set), known) => {
            let was = known.filter(|known| known.set == now).map_or(now, |known| known.was);
            *kept = Some(Kept { was, set });
            (now != set).then_some(set)
        }
        (None, Some(known)) => {
            *kept = None;
            (now == known.set && known.was != now).then_some(known.was)
        }
        (None, None) => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Power {
    Performance,
    Balanced,
    Saver,
}

impl From<PowerMode> for Power {
    fn from(mode: PowerMode) -> Self {
        match mode {
            PowerMode::Performance => Self::Performance,
            PowerMode::Balanced => Self::Balanced,
            PowerMode::PowerSaver => Self::Saver,
        }
    }
}

impl From<Power> for PowerMode {
    fn from(mode: Power) -> Self {
        match mode {
            Power::Performance => Self::Performance,
            Power::Balanced => Self::Balanced,
            Power::Saver => Self::PowerSaver,
        }
    }
}

/// Lo que han cambiado los filtros, guardado por si el shell se reinicia con un enfoque activo.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Filters {
    dark: Option<Kept<bool>>,
    power: Option<Kept<Power>>,
}

impl Filters {
    fn path() -> Option<PathBuf> {
        state_dir().map(|dir| dir.join("focus-filters.json"))
    }

    fn load() -> Self {
        let text = Self::path().and_then(|path| std::fs::read_to_string(path).ok());
        text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    fn save(&self) {
        let (Some(path), Ok(text)) = (Self::path(), serde_json::to_string(self)) else { return };
        if let Err(err) = write_file_atomic_if_changed(&path, &text) {
            tracing::warn!("No se pudo guardar lo que cambian los filtros de Enfoque: {err}");
        }
    }

    fn apply(&mut self, mode: Option<&FocusModeConfig>) {
        let before = self.clone();
        let dark = adjust(is_dark_mode_active(), mode.and_then(|m| m.dark), &mut self.dark);
        let saver = mode.filter(|m| m.power_saver).map(|_| Power::Saver);
        let power = adjust(cc_controls::power_mode().into(), saver, &mut self.power);
        // Se guarda antes de cambiar nada: si algo falla por el camino, se sabe a qué volver.
        if *self != before {
            self.save();
        }
        if let Some(dark) = dark {
            control_center::apply_system_appearance_mode(dark);
        }
        if let Some(power) = power {
            cc_controls::set_power_mode(power.into());
        }
    }
}

struct Watcher {
    config: FocusConfig,
    config_read: Option<SystemTime>,
    app: Steady<Option<String>>,
    presenting: Steady<bool>,
    fullscreen: bool,
    recording: bool,
    network: Option<String>,
    network_read: Option<Instant>,
    /// Sin valor hasta la primera vuelta.
    triggered: Option<Triggered>,
    /// El perfil con el que está todo puesto.
    applied: Option<Option<FocusModeConfig>>,
    filters: Filters,
    phone: async_channel::Sender<bool>,
}

type Listener = Rc<dyn Fn()>;

thread_local! {
    static WATCHER: RefCell<Option<Watcher>> = const { RefCell::new(None) };
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

/// A quién avisar cuando cambia el enfoque.
pub fn on_change(listener: impl Fn() + 'static) {
    LISTENER.set(Some(Rc::new(listener)));
}

fn watcher(act: impl FnOnce(&mut Watcher)) {
    WATCHER.with_borrow_mut(|watcher| watcher.as_mut().map(act));
}

fn config_time() -> Option<SystemTime> {
    std::fs::metadata(FocusConfig::path()).and_then(|m| m.modified()).ok()
}

pub fn start() {
    let (phone, from_phone) = focus_phone::start();
    let watcher = Watcher {
        config: FocusConfig::load(),
        config_read: config_time(),
        app: Steady::new(),
        presenting: Steady::new(),
        fullscreen: false,
        recording: false,
        network: None,
        network_read: None,
        triggered: None,
        applied: None,
        filters: Filters::load(),
        phone,
    };
    WATCHER.set(Some(watcher));
    glib::timeout_add_seconds_local(1, || {
        tick();
        glib::ControlFlow::Continue
    });
    glib::spawn_future_local(async move {
        while let Ok(silent) = from_phone.recv().await {
            let config = FocusConfig::load();
            if config.share_across_devices && config.is_active_now() != silent {
                turn(silent.then_some(DO_NOT_DISTURB), None);
            }
        }
    });
}

/// La app que se está usando.
pub fn see_app(app_id: Option<&str>) {
    let key = app_id.and_then(usage::app).map(|app| app.key);
    watcher(|w| w.app.see(key, Instant::now()));
}

pub fn see_windows(windows: &[AppSwitcherItem]) {
    watcher(|w| w.fullscreen = windows.iter().any(|window| window.fullscreen && window.on_screen));
}

pub fn see_recording(on: bool) {
    watcher(|w| w.recording = on);
}

/// Activa un perfil (o ninguno) y lo aplica sin esperar a la siguiente vuelta.
pub fn turn(id: Option<&str>, until: Option<i64>) {
    if let Err(err) = FocusConfig::turn(id, until) {
        tracing::warn!("No se pudo cambiar el enfoque: {err}");
    }
    tick();
}

fn needs_network(config: &FocusConfig) -> bool {
    config.modes.iter().flat_map(|m| &m.schedules).any(|s| s.enabled && matches!(s.when, When::Network { .. }))
}

fn tick() {
    let mut changed: Option<Option<FocusModeConfig>> = None;
    watcher(|w| {
        let at = Instant::now();
        let read = config_time();
        if read != w.config_read {
            w.config_read = read;
            w.config = FocusConfig::load();
        }
        if needs_network(&w.config) && w.network_read.is_none_or(|last| at.duration_since(last) >= NETWORK_EVERY) {
            w.network_read = Some(at);
            glib::spawn_future_local(async {
                let network = NetworkService::get_active_wifi_ssid().await;
                watcher(|w| w.network = network);
            });
        }
        w.presenting.see(w.fullscreen || w.recording, at);
        let context = Context { app: w.app.settle(at), network: w.network.clone(), presenting: w.presenting.settle(at) };
        let triggered = Triggered::find(&w.config, &context);
        if w.triggered.as_ref() != Some(&triggered) {
            if let Err(err) = triggered.save() {
                tracing::warn!("No se pudo apuntar lo que activa un enfoque: {err}");
            }
            w.triggered = Some(triggered.clone());
        }
        let now = Moment::now();
        if w.config.settle(now, &triggered) {
            if let Err(err) = w.config.save() {
                tracing::warn!("No se pudo guardar el final de un enfoque: {err}");
            }
            w.config_read = config_time();
        }
        let active = w.config.active_mode(now, &triggered).cloned();
        if w.applied.as_ref() == Some(&active) {
            return;
        }
        let silent = active.is_some();
        // Al arrancar solo se toca el teléfono si hay un enfoque: apagárselo a quien lo puso allí no toca.
        let was_silent = w.applied.as_ref().is_some_and(Option::is_some);
        if silent != was_silent {
            let _ = w.phone.try_send(silent);
        }
        w.applied = Some(active.clone());
        changed = Some(active);
    });
    let Some(active) = changed else { return };
    tell_apps();
    // Cambiar la apariencia repinta la barra, que puede volver a preguntar por el enfoque: fuera del préstamo.
    let mut filters = Filters::default();
    watcher(|w| filters = w.filters.clone());
    filters.apply(active.as_ref());
    watcher(|w| w.filters = filters);
    control_center::refresh_focus();
    status_tray::refresh_tray_visibility();
}

/// La preferencia de GNOME que miran algunas apps para no sonar.
fn tell_apps() {
    const SCHEMA: &str = "org.gnome.desktop.notifications";
    let known = gio::SettingsSchemaSource::default().and_then(|source| source.lookup(SCHEMA, true));
    if known.is_some() {
        let shared = FocusConfig::load().shared_mode_now().is_some();
        let _ = gio::prelude::SettingsExt::set_boolean(&gio::Settings::new(SCHEMA), "show-banners", !shared);
    }
    if let Some(listener) = LISTENER.with_borrow(Clone::clone) {
        listener();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_puts_back_what_there_was() {
        let mut kept = None;
        assert_eq!(adjust(false, Some(true), &mut kept), Some(true));
        assert_eq!(adjust(true, Some(true), &mut kept), None);
        assert_eq!(adjust(true, None, &mut kept), Some(false));
        assert_eq!(kept, None);
        assert_eq!(adjust(true, None, &mut kept), None);
    }

    #[test]
    fn what_was_already_so_stays_so() {
        let mut kept = None;
        assert_eq!(adjust(true, Some(true), &mut kept), None);
        assert_eq!(adjust(true, None, &mut kept), None);
    }

    #[test]
    fn a_change_made_by_hand_is_respected() {
        let mut kept = None;
        adjust(false, Some(true), &mut kept);
        assert_eq!(adjust(false, Some(true), &mut kept), None);
        assert_eq!(adjust(false, None, &mut kept), None);
    }

    #[test]
    fn going_from_one_focus_to_another_keeps_the_first_value() {
        let mut kept = None;
        assert_eq!(adjust(1, Some(2), &mut kept), Some(2));
        assert_eq!(adjust(2, Some(3), &mut kept), Some(3));
        assert_eq!(adjust(3, None, &mut kept), Some(1));
    }

    #[test]
    fn a_moment_in_another_app_does_not_count() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut app = Steady::<Option<&str>> { now: None, since: start, settled: None };
        app.see(Some("libros"), at(0));
        assert_eq!(app.settle(at(1000)), None);
        assert_eq!(app.settle(at(2000)), Some("libros"));
        app.see(None, at(3000));
        app.see(Some("libros"), at(3500));
        assert_eq!(app.settle(at(4000)), Some("libros"));
        app.see(None, at(5000));
        assert_eq!(app.settle(at(7000)), None);
    }
}

//! Tiempo en pantalla, dentro del shell: apunta cuánto se usa cada app y tapa la que está bloqueada, fuera de
//! su horario o sin tiempo. Las reglas están en `malus_de_common::screen_time`.

mod shield;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use gtk4::prelude::*;
use gtk4::Application;
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{connect_ipc_socket, AppSwitcherItem, IpcMessage};
use malus_de_common::screen_time::{ScreenTimeConfig, Verdict};
use malus_de_common::usage::{self, ByApp, Day, Log, Moment};

use shield::Shield;

/// Cada cuánto se guarda lo apuntado.
const SAVE_EVERY: Duration = Duration::from_secs(30);
/// Con cuánto tiempo se avisa de que se acaba, en segundos.
const WARN_AT: u32 = 300;
/// Lo que se da a un guardado para acabar antes de creer que el archivo se ha vaciado.
const CLEAR_CHECK: Duration = Duration::from_secs(2);
/// Un hueco mayor entre dos vueltas es que el equipo estuvo suspendido: no cuenta.
const LONGEST_TICK: Duration = Duration::from_secs(5);

/// Lo que cuenta el compositor, con las apps ya buscadas.
enum Event {
    Active(Option<usage::App>),
    Windows(Vec<(AppSwitcherItem, usage::App)>),
    Locked(bool),
    DisplaysOff(bool),
    Theme,
}

fn translate(message: IpcMessage) -> Option<Event> {
    Some(match message {
        IpcMessage::ActiveAppChanged { app_id, .. } => Event::Active(app_id.as_deref().and_then(usage::app)),
        IpcMessage::OpenWindowsChanged { windows } => {
            Event::Windows(windows.into_iter().filter_map(|w| usage::app(&w.app_id).map(|app| (w, app))).collect())
        }
        IpcMessage::SessionLockChanged { locked } => Event::Locked(locked),
        IpcMessage::DisplaysOffChanged { off } => Event::DisplaysOff(off),
        IpcMessage::ThemeChanged { .. } => Event::Theme,
        _ => return None,
    })
}

struct Monitor {
    app: Application,
    config: ScreenTimeConfig,
    config_read: Option<SystemTime>,
    /// El día de hoy, con lo que aún no se ha guardado.
    day: Day,
    day_key: String,
    unsaved: ByApp,
    saved: Instant,
    ticked: Instant,
    /// Segundos que faltan por apuntar, con sus fracciones.
    carry: Duration,
    active: Option<usage::App>,
    windows: Vec<(AppSwitcherItem, usage::App)>,
    locked: bool,
    displays_off: bool,
    /// Se acaba de desbloquear y todavía no se ha usado ninguna app.
    picked_up: bool,
    shields: HashMap<u64, Shield>,
    /// De qué se ha avisado ya: la app y por qué se le acaba.
    warned: HashSet<(String, bool)>,
}

pub fn attach(app: &Application) {
    let (tx, rx) = async_channel::unbounded();
    let listen = move || loop {
        if let Ok(stream) = connect_ipc_socket() {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let Some(event) = serde_json::from_str(&line).ok().and_then(translate) else { continue };
                if tx.send_blocking(event).is_err() {
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    };
    if let Err(err) = std::thread::Builder::new().name("malus-screen-time-ipc".into()).spawn(listen) {
        tracing::error!("No se pudo escuchar al compositor para Tiempo en pantalla: {err}");
        return;
    }
    let now = Moment::now();
    let monitor = Rc::new(RefCell::new(Monitor {
        app: app.clone(),
        config: ScreenTimeConfig::load(),
        config_read: config_time(),
        day: Log::load().on(now),
        day_key: now.key(),
        unsaved: ByApp::new(),
        saved: Instant::now(),
        ticked: Instant::now(),
        carry: Duration::ZERO,
        active: None,
        windows: Vec::new(),
        locked: false,
        displays_off: false,
        picked_up: false,
        shields: HashMap::new(),
        warned: HashSet::new(),
    }));
    if is_first_run() {
        monitor.borrow_mut().pick_up();
    }
    let here = monitor.clone();
    glib::spawn_future_local(async move {
        while let Ok(event) = rx.recv().await {
            here.borrow_mut().handle(event);
            enforce(&here);
        }
    });
    let here = monitor.clone();
    glib::timeout_add_seconds_local(1, move || {
        here.borrow_mut().tick();
        enforce(&here);
        glib::ControlFlow::Continue
    });
    app.connect_shutdown(move |_| {
        if let Ok(mut monitor) = monitor.try_borrow_mut() {
            monitor.save(true);
        }
    });
}

fn config_time() -> Option<SystemTime> {
    std::fs::metadata(ScreenTimeConfig::path()).and_then(|m| m.modified()).ok()
}

/// La primera vez desde que se entró en la sesión: si el shell se reinicia, no es otra consulta.
fn is_first_run() -> bool {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return false };
    std::fs::OpenOptions::new().write(true).create_new(true).open(std::path::Path::new(&dir).join("malus-de-screen-time")).is_ok()
}

impl Monitor {
    fn handle(&mut self, event: Event) {
        match event {
            Event::Active(app) => {
                self.tick();
                self.active = app;
                self.first_app();
            }
            Event::Windows(windows) => self.windows = windows,
            Event::Locked(locked) => {
                self.tick();
                if self.locked && !locked {
                    self.pick_up();
                }
                self.locked = locked;
                self.save(true);
            }
            Event::DisplaysOff(off) => {
                self.tick();
                self.displays_off = off;
            }
            Event::Theme => self.shields.values().for_each(Shield::sync_theme),
        }
    }

    /// Cuenta una consulta: alguien ha desbloqueado el equipo.
    fn pick_up(&mut self) {
        self.picked_up = true;
        if self.config.activity_tracking {
            self.change(|day, hour| *day.pickups.entry(hour).or_default() += 1);
        }
        self.first_app();
    }

    fn first_app(&mut self) {
        let Some(key) = self.active.as_ref().map(|a| a.key.clone()).filter(|_| self.picked_up && !self.locked) else { return };
        self.picked_up = false;
        if self.config.activity_tracking {
            self.change(move |day, hour| *day.first.entry(key.clone()).or_default().entry(hour).or_default() += 1);
        }
    }

    /// Cambia el día ya, en memoria y, en otro hilo, en el archivo.
    fn change(&mut self, edit: impl Fn(&mut Day, u8) + Send + 'static) {
        let now = Moment::now();
        edit(&mut self.day, now.hour());
        gio::spawn_blocking(move || Log::change(now, |day| edit(day, now.hour())));
    }

    /// Apunta lo que ha pasado desde la última vuelta a la app que está delante.
    fn tick(&mut self) {
        let passed = self.ticked.elapsed();
        self.ticked = Instant::now();
        let read = config_time();
        if read != self.config_read {
            self.config_read = read;
            self.config = ScreenTimeConfig::load();
            self.warned.clear();
        }
        let now = Moment::now();
        if now.key() != self.day_key {
            self.save(true);
            self.day_key = now.key();
            self.day = Log::load().on(now);
            self.warned.clear();
        }
        if self.day != Day::default() && self.saved.elapsed() >= CLEAR_CHECK && Log::is_cleared() {
            // Se ha borrado el historial en Ajustes: los límites de hoy empiezan de cero.
            self.unsaved.clear();
            self.day = Day::default();
            self.warned.clear();
            self.saved = Instant::now();
        }
        let using = self.config.activity_tracking && !self.locked && !self.displays_off && passed <= LONGEST_TICK;
        if let Some(app) = self.active.as_ref().filter(|_| using) {
            // Una app tapada no se está usando.
            if self.config.verdict(&app.key, &self.day, now) == Verdict::Allowed || !app.listed {
                self.carry += passed;
                let whole = self.carry.as_secs() as u32;
                self.carry -= Duration::from_secs(whole.into());
                if whole > 0 {
                    for by_app in [&mut self.day.used, &mut self.unsaved] {
                        *by_app.entry(app.key.clone()).or_default().entry(now.hour()).or_default() += whole;
                    }
                }
            }
        }
        self.warn(now);
        self.save(false);
    }

    fn save(&mut self, now: bool) {
        if self.unsaved.is_empty() || !(now || self.saved.elapsed() >= SAVE_EVERY) {
            return;
        }
        self.saved = Instant::now();
        let used = std::mem::take(&mut self.unsaved);
        let work = move || {
            // Al pasar la medianoche, lo que quedaba es del día anterior: cabe en unos segundos de diferencia.
            Log::change(Moment::now(), |day| {
                for (key, hours) in used {
                    let known = day.used.entry(key).or_default();
                    hours.into_iter().for_each(|(hour, seconds)| *known.entry(hour).or_default() += seconds);
                }
            });
        };
        if now { work() } else { drop(gio::spawn_blocking(work)) }
    }

    /// Avisa una vez de que a la app que se está usando se le acaba el tiempo.
    fn warn(&mut self, now: Moment) {
        let Some(app) = self.active.as_ref().filter(|app| app.listed && !self.locked) else { return };
        let Some((left, why)) = self.config.time_left(&app.key, &self.day, now).filter(|(left, _)| *left <= WARN_AT && *left > 0) else { return };
        let limit = matches!(why, Verdict::Limit(_));
        if !self.warned.insert((app.key.clone(), limit)) {
            return;
        }
        let minutes = left.div_ceil(60);
        let left = if minutes == 1 { t("screen_time.left_one").to_string() } else { tf("screen_time.left_many", &[("n", &minutes.to_string())]) };
        let body = tf(if limit { "screen_time.warn_limit" } else { "screen_time.warn_downtime" }, &[("left", &left), ("app", &app.name)]);
        let sent = std::process::Command::new("notify-send")
            .args(["--app-name", t("screen_time.title"), "--icon", "hourglass-symbolic", "--", t("screen_time.title"), &body])
            .spawn();
        match sent {
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(err) => tracing::warn!("No se pudo avisar del tiempo que queda: {err}"),
        }
    }

    /// Las ventanas que hay que tapar, y por qué.
    fn covered(&self) -> BTreeMap<u64, (AppSwitcherItem, usage::App, Verdict)> {
        let now = Moment::now();
        let open = self.windows.iter().filter(|(w, app)| w.on_screen && !w.is_minimized && app.listed);
        let judged = open.map(|(w, app)| (w, app, self.config.verdict(&app.key, &self.day, now)));
        judged.filter(|(.., v)| *v != Verdict::Allowed).map(|(w, app, v)| (w.window_id, (w.clone(), app.clone(), v))).collect()
    }

    /// Deja usar `key` hasta `until`.
    fn grant(&mut self, key: &str, until: i64) {
        let key = key.to_string();
        self.warned.retain(|(k, _)| *k != key);
        self.change(move |day, _| {
            day.extra.insert(key.clone(), until);
        });
    }
}

/// Pone y quita las pantallas que tapan apps, según toque ahora.
fn enforce(monitor: &Rc<RefCell<Monitor>>) {
    let (app, covered) = {
        let m = monitor.borrow();
        if m.shields.is_empty() && m.windows.is_empty() {
            return;
        }
        (m.app.clone(), m.covered())
    };
    let gone: Vec<Shield> = {
        let mut m = monitor.borrow_mut();
        let stale: Vec<u64> = m.shields.iter().filter(|(id, s)| covered.get(id).is_none_or(|(.., v)| *v != s.verdict)).map(|(id, _)| *id).collect();
        stale.into_iter().filter_map(|id| m.shields.remove(&id)).collect()
    };
    gone.into_iter().for_each(Shield::close);
    for (id, (window, owner, verdict)) in covered {
        if monitor.borrow().shields.contains_key(&id) {
            continue;
        }
        let (config, short_used) = {
            let m = monitor.borrow();
            (m.config.clone(), m.day.extra.contains_key(&owner.key))
        };
        let (weak, key) = (Rc::downgrade(monitor), owner.key.clone());
        let grant = move |until: i64| {
            // Fuera del clic: conceder tiempo cierra la ventana que lo pide.
            let (weak, key) = (weak.clone(), key.clone());
            glib::idle_add_local_once(move || {
                if let Some(monitor) = weak.upgrade() {
                    monitor.borrow_mut().grant(&key, until);
                    enforce(&monitor);
                }
            });
        };
        let shield = Shield::open(&app, &window, &owner, verdict, &config, !short_used, grant);
        monitor.borrow_mut().shields.insert(id, shield);
    }
}

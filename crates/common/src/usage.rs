//! El uso del equipo: cuánto está delante cada app, las veces que se desbloquea y los avisos que llegan.
//!
//! Se queda en el equipo (`~/.local/state/malus-de/usage.json`, unas semanas) y solo lo puede leer su usuario.
//! Lo escribe el shell; lo leen el widget de actividad y Ajustes › Tiempo en pantalla.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::housekeeping::state_dir;

/// Cinco semanas: la de ahora y las cuatro con las que se compara.
const KEEP_DAYS: usize = 35;

/// Una cantidad por hora del día (0–23).
pub type Hours = BTreeMap<u8, u32>;
/// Lo mismo, por app.
pub type ByApp = BTreeMap<String, Hours>;

/// Un instante, en la hora del equipo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    /// Segundos desde 1970.
    pub unix: i64,
    pub year: i32,
    pub month: u8,
    pub day: u8,
    /// 0 es domingo.
    pub weekday: u8,
    /// Minuto del día.
    pub minute: u16,
}

impl Moment {
    pub fn now() -> Self {
        // SAFETY: con un puntero nulo, `time` solo devuelve la hora.
        Self::at(unsafe { libc::time(std::ptr::null_mut()) })
    }

    pub fn at(unix: i64) -> Self {
        // SAFETY: `tm` es una estructura de enteros (y un puntero que no se lee); `localtime_r` la rellena.
        let tm = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&unix, &mut tm);
            tm
        };
        Self {
            unix,
            year: tm.tm_year + 1900,
            month: (tm.tm_mon + 1) as u8,
            day: tm.tm_mday as u8,
            weekday: tm.tm_wday as u8,
            minute: (tm.tm_hour * 60 + tm.tm_min) as u16,
        }
    }

    /// El mismo rato de `days` días después (o antes). Pasa por el mediodía para que los cambios de hora no
    /// salten un día.
    pub fn plus_days(self, days: i64) -> Self {
        let noon = self.unix + (720 - i64::from(self.minute)) * 60;
        Self { minute: self.minute, ..Self::at(noon + days * 86_400) }
    }

    pub fn hour(self) -> u8 {
        (self.minute / 60) as u8
    }

    /// Con la que se guarda el día.
    pub fn key(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Los segundos que faltan para la medianoche.
    pub fn until_midnight(self) -> i64 {
        i64::from(1440 - self.minute) * 60 - self.unix.rem_euclid(60)
    }
}

/// Lo guardado de un día.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    /// Segundos con cada app delante.
    pub used: ByApp,
    /// Veces que se desbloqueó el equipo.
    pub pickups: Hours,
    /// La primera app que se usó tras cada desbloqueo.
    pub first: ByApp,
    /// Avisos de cada app.
    pub notified: ByApp,
    /// Hasta cuándo se deja usar una app aunque no le toque (segundos desde 1970).
    pub extra: BTreeMap<String, i64>,
    /// Los formatos anteriores: minutos por hora y por app.
    #[serde(skip_serializing)]
    hours: Vec<u32>,
    #[serde(skip_serializing)]
    apps: BTreeMap<String, u32>,
}

pub fn sum(hours: &Hours) -> u32 {
    hours.values().sum()
}

impl Day {
    pub fn seconds(&self) -> u32 {
        self.used.values().map(sum).sum()
    }

    pub fn seconds_of(&self, key: &str) -> u32 {
        self.used.get(key).map_or(0, sum)
    }

    /// Segundos de cada hora, entre todas las apps.
    pub fn by_hour(&self) -> [u32; 24] {
        let mut hours = [0; 24];
        for (hour, seconds) in self.used.values().flatten() {
            if let Some(slot) = hours.get_mut(usize::from(*hour)) {
                *slot += seconds;
            }
        }
        hours
    }

    /// Reparte los minutos por app del formato anterior en las horas en que se usó el equipo.
    fn upgrade(&mut self, key: &impl Fn(&str) -> Option<String>) {
        let mut slots: Vec<(u8, u32)> = std::mem::take(&mut self.hours).into_iter().enumerate().map(|(h, m)| (h as u8, m * 60)).collect();
        for (app, minutes) in std::mem::take(&mut self.apps) {
            let Some(app) = key(&app) else { continue };
            let mut left = minutes * 60;
            for (hour, free) in slots.iter_mut().filter(|slot| slot.1 > 0) {
                let part = left.min(*free);
                if part > 0 {
                    *self.used.entry(app.clone()).or_default().entry(*hour).or_default() += part;
                    *free -= part;
                    left -= part;
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Log(pub BTreeMap<String, Day>);

/// Quien escribe y quien lee están en hilos distintos.
static FILE: Mutex<()> = Mutex::new(());

fn path() -> Option<PathBuf> {
    state_dir().map(|d| d.join("usage.json"))
}

fn read() -> Log {
    let raw = path().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    let mut log: Log = serde_json::from_slice(&raw).unwrap_or_default();
    for day in log.0.values_mut().filter(|day| !day.apps.is_empty()) {
        day.upgrade(&|app| app_key(app));
    }
    log
}

/// Solo lo puede leer su usuario.
fn write(path: &Path, log: &Log) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    file.write_all(&serde_json::to_vec(log).map_err(std::io::Error::other)?)?;
    drop(file);
    std::fs::rename(tmp, path)
}

impl Log {
    pub fn load() -> Self {
        let _lock = FILE.lock();
        read()
    }

    /// Cambia el día de `now`. Bloquea.
    pub fn change(now: Moment, edit: impl FnOnce(&mut Day)) {
        let Some(path) = path() else { return };
        let _lock = FILE.lock();
        let mut log = read();
        edit(log.0.entry(now.key()).or_default());
        while log.0.len() > KEEP_DAYS {
            log.0.pop_first();
        }
        if let Err(err) = write(&path, &log) {
            tracing::warn!("No se pudo guardar el uso de las apps: {err}");
        }
    }

    /// Lo olvida todo. Bloquea.
    pub fn clear() -> std::io::Result<()> {
        let Some(path) = path() else { return Ok(()) };
        let _lock = FILE.lock();
        crate::battery::impact::Log::clear();
        write(&path, &Self::default())
    }

    /// Si se acaba de olvidar todo: el archivo está, pero vacío. Solo mira lo que ocupa.
    pub fn is_cleared() -> bool {
        path().and_then(|p| std::fs::metadata(p).ok()).is_some_and(|m| m.len() <= "{}".len() as u64)
    }

    pub fn on(&self, day: Moment) -> Day {
        self.0.get(&day.key()).cloned().unwrap_or_default()
    }
}

/// Un aviso más de la app `name`, tal como se llama o como se llama su lanzador. Bloquea.
pub fn count_notification(name: &str) {
    if name.trim().is_empty() || !crate::screen_time::ScreenTimeConfig::load().activity_tracking {
        return;
    }
    let (now, key) = (Moment::now(), app_key(name).unwrap_or_else(|| name.trim().to_lowercase()));
    Log::change(now, |day| *day.notified.entry(key).or_default().entry(now.hour()).or_default() += 1);
}

// ---- Las apps ----------------------------------------------------------------------------

/// Una app, tal como sale en las listas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub key: String,
    pub name: String,
    pub icon: String,
    pub kind: Kind,
    /// Tiene lanzador: se puede elegir en una lista y se puede bloquear.
    pub listed: bool,
}

/// De qué va una app, por las categorías de su lanzador.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Games,
    Social,
    Creativity,
    Entertainment,
    Development,
    Productivity,
    Reading,
    Utilities,
    Other,
}

impl Kind {
    pub fn title_key(self) -> &'static str {
        match self {
            Self::Games => "usage.games",
            Self::Social => "usage.social",
            Self::Creativity => "usage.creativity",
            Self::Entertainment => "usage.entertainment",
            Self::Development => "usage.development",
            Self::Productivity => "usage.productivity",
            Self::Reading => "usage.reading",
            Self::Utilities => "usage.utilities",
            Self::Other => "usage.other",
        }
    }

    fn of(categories: &str) -> Self {
        let has = |any: &[&str]| categories.split(';').any(|c| any.iter().any(|a| c.trim().eq_ignore_ascii_case(a)));
        // Una app lleva varias a la vez: manda la más concreta.
        match () {
            () if has(&["Game"]) => Self::Games,
            () if has(&["InstantMessaging", "Chat", "IRCClient", "VideoConference", "Telephony"]) => Self::Social,
            () if has(&["Development", "IDE"]) => Self::Development,
            () if has(&["Graphics", "Photography", "AudioVideoEditing", "Recorder"]) => Self::Creativity,
            () if has(&["AudioVideo", "Audio", "Video", "Player", "Music"]) => Self::Entertainment,
            () if has(&["News", "Documentation", "Dictionary", "Education", "Science", "Viewer"]) => Self::Reading,
            () if has(&["Office", "Finance", "Calendar", "Email", "ProjectManagement"]) => Self::Productivity,
            () if has(&["Utility", "System", "Settings", "TerminalEmulator", "FileManager"]) => Self::Utilities,
            () => Self::Other,
        }
    }
}

/// El lanzador de la ventana `app_id`. Las ventanas auxiliares de Malus (`dev.malus.Branches.Info`) son de su
/// app; el panel Abrir/Guardar, de la que lo pide, y no se sabe cuál es.
fn launcher(app_id: &str) -> Option<crate::apps::DesktopAppEntry> {
    crate::apps::application_for_window(app_id).or_else(|| {
        let (owner, _) = app_id.strip_prefix("dev.malus.")?.split_once('.')?;
        crate::apps::application_for_window(&format!("dev.malus.{owner}"))
    })
}

/// La app de la ventana `app_id`. Buscarla recorre los lanzadores, así que se recuerdan.
pub fn app(app_id: &str) -> Option<App> {
    static KNOWN: Mutex<BTreeMap<String, App>> = Mutex::new(BTreeMap::new());
    let app_id = app_id.trim();
    let lower = app_id.to_lowercase();
    if app_id.is_empty() || lower.contains("branches.filechooser") || lower.contains("branches.panel") {
        return None;
    }
    if let Some(found) = KNOWN.lock().ok().and_then(|k| k.get(&lower).cloned()) {
        return Some(found);
    }
    let found = match launcher(app_id) {
        Some(entry) => App::from_launcher(entry),
        None => App {
            name: app_id.rsplit('.').next().unwrap_or(app_id).to_string(),
            icon: app_id.to_string(),
            kind: Kind::Other,
            key: lower.clone(),
            listed: false,
        },
    };
    if let Ok(mut known) = KNOWN.lock() {
        known.insert(lower, found.clone());
    }
    Some(found)
}

/// El lanzador de quien manda un aviso: por su `desktop-entry` o por el nombre que da, que puede ser el de sus
/// ventanas y no el del lanzador. `None` si no tiene.
pub fn sender(desktop_entry: &str, app_name: &str) -> Option<App> {
    static KNOWN: Mutex<BTreeMap<String, Option<App>>> = Mutex::new(BTreeMap::new());
    let names = [desktop_entry.trim(), app_name.trim()];
    if let Some(found) = names.into_iter().filter_map(app).find(|app| app.listed) {
        return Some(found);
    }
    names.into_iter().filter(|name| !name.is_empty()).find_map(|name| {
        let key = name.to_lowercase();
        if let Some(found) = KNOWN.lock().ok().and_then(|k| k.get(&key).cloned()) {
            return found;
        }
        let found = crate::apps::application_for_wm_class(name).map(App::from_launcher);
        if let Ok(mut known) = KNOWN.lock() {
            known.insert(key, found.clone());
        }
        found
    })
}

pub fn app_key(app_id: &str) -> Option<String> {
    app(app_id).map(|app| app.key)
}

impl App {
    fn from_launcher(entry: crate::apps::DesktopAppEntry) -> Self {
        Self {
            key: crate::privacy::app_key(Some(&entry.desktop_file), &entry.name),
            kind: Kind::of(&entry.categories),
            name: entry.name,
            icon: entry.icon,
            listed: true,
        }
    }

    /// Todas las que tienen lanzador, por nombre.
    pub fn all() -> Vec<Self> {
        crate::apps::index_applications().into_iter().map(Self::from_launcher).collect()
    }
}

/// «1 h 23 min», «44 min», «9 s».
pub fn duration(seconds: u32) -> String {
    use crate::i18n::tf;
    let n = |n: u32| n.to_string();
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, s) => tf("config_ui.duration_s", &[("s", &n(s))]),
        (0, m, _) => tf("config_ui.duration_min", &[("m", &n(m))]),
        (h, 0, _) => tf("config_ui.duration_hr", &[("h", &n(h))]),
        (h, m, _) => tf("config_ui.duration_hr_min", &[("h", &n(h)), ("m", &n(m))]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_minutes_keep_their_totals() {
        let raw = br#"{"2026-01-01":{"hours":[0,30,60],"apps":{"a":50,"b":40}},"2026-01-02":{}}"#;
        let mut log: Log = serde_json::from_slice(raw).unwrap();
        for day in log.0.values_mut() {
            day.upgrade(&|app| Some(app.to_string()));
        }
        let day = &log.0["2026-01-01"];
        assert_eq!((day.seconds_of("a"), day.seconds_of("b"), day.seconds()), (3000, 2400, 5400));
        assert_eq!(day.by_hour()[..3], [0, 1800, 3600]);
        assert_eq!(log.0["2026-01-02"], Day::default());
        // Lo que se guarda ya es del formato nuevo.
        let saved = serde_json::to_string(&log).unwrap();
        assert!(!saved.contains("hours") && !saved.contains("apps"));
        assert_eq!(serde_json::from_str::<Log>(&saved).unwrap(), log);
        assert!(serde_json::from_slice::<Log>(b"[]").is_err());
    }

    #[test]
    fn days_go_by_the_clock_of_the_computer() {
        let now = Moment::now();
        assert_eq!(now.plus_days(0).key(), now.key());
        assert_eq!(now.plus_days(7).weekday, now.weekday);
        assert_eq!(now.plus_days(-3).plus_days(3).key(), now.key());
        assert!(now.until_midnight() > 0 && now.until_midnight() <= 86_400);
        assert_eq!(Moment::at(now.unix + now.until_midnight()).minute, 0);
    }

    #[test]
    fn the_most_specific_category_wins() {
        assert_eq!(Kind::of("Game;Network;"), Kind::Games);
        assert_eq!(Kind::of("Network;InstantMessaging;"), Kind::Social);
        assert_eq!(Kind::of("Utility;TextEditor;Development;IDE;"), Kind::Development);
        assert_eq!(Kind::of("GTK;Utility;"), Kind::Utilities);
        assert_eq!(Kind::of("Network;WebBrowser;"), Kind::Other);
    }
}

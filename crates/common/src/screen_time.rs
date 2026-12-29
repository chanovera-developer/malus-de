//! Tiempo en pantalla: qué apps se pueden usar, cuándo y cuánto (`~/.config/malus-de/screentime.toml`).
//!
//! Aquí están las reglas; las hace cumplir el shell (`malus-de-screen-time`). El archivo es de quien usa el
//! equipo, así que el código es un recordatorio para uno mismo o para un menor, no una barrera contra quien
//! sepa borrarlo.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::i18n::t;
use crate::usage::{Day, Moment};

/// La categoría de las apps que no están en otra.
pub const ALL: &str = "all";
/// El último minuto del día.
pub const LAST_MINUTE: u16 = 1439;
/// Ajustes no se bloquea nunca: es donde se deshace todo.
const EXEMPT: &str = "dev.malus.settings";

/// Si una app no se bloquea nunca, y por eso no se ofrece en ninguna lista.
pub fn is_exempt(key: &str) -> bool {
    key == EXEMPT
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    All,
    Entertainment,
    Games,
    Social,
    Custom,
}

/// Un grupo de apps que comparten límite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub group: Group,
    /// Solo la llevan las personalizadas.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub apps: Vec<String>,
    /// Minutos al día; 0 es sin límite.
    #[serde(default)]
    pub limit: u32,
}

impl Category {
    pub fn title(&self) -> String {
        match self.group {
            Group::All => t("screen_time.all").to_string(),
            Group::Entertainment => t("usage.entertainment").to_string(),
            Group::Games => t("usage.games").to_string(),
            Group::Social => t("usage.social").to_string(),
            Group::Custom => self.name.clone(),
        }
    }
}

/// Un rato del día en que se pueden usar unas categorías.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Span {
    pub name: String,
    /// Minutos del día. El último también cuenta, y si acaba antes de empezar, pasa por la medianoche.
    pub start: u16,
    pub end: u16,
    pub categories: Vec<String>,
}

impl Default for Span {
    fn default() -> Self {
        Self { name: String::new(), start: 0, end: LAST_MINUTE, categories: vec![ALL.into()] }
    }
}

impl Span {
    pub fn is_all_day(&self) -> bool {
        self.start == 0 && self.end == LAST_MINUTE
    }

    fn holds(&self, minute: u16) -> bool {
        if self.start <= self.end {
            (self.start..=self.end).contains(&minute)
        } else {
            minute >= self.start || minute <= self.end
        }
    }
}

/// Lo que vale para unos días de la semana. Cada día está en uno solo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    /// De domingo a sábado.
    pub days: [bool; 7],
    pub spans: Vec<Span>,
    /// Límites propios de estos días, por categoría.
    pub limits: BTreeMap<String, u32>,
}

impl Default for Schedule {
    fn default() -> Self {
        Self { days: [true; 7], spans: vec![Span::default()], limits: BTreeMap::new() }
    }
}

/// Lo que no se puede hacer aunque la app esté permitida.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Restrictions {
    pub on: bool,
    pub no_install: bool,
    pub no_remove: bool,
    pub no_capture: bool,
    pub no_sharing: bool,
    /// Edad a partir de la que la Tienda no deja instalar una app; 0 es todas.
    pub max_age: u8,
    /// Secciones de Ajustes que no se pueden abrir.
    pub locked_panels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenTimeConfig {
    /// Sin ella no se apunta nada, y tampoco hay horario ni límites.
    pub activity_tracking: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passcode_hash: Option<String>,
    /// Las apps van por su clave (`usage::app_key`).
    pub always_allowed: Vec<String>,
    pub blocked: Vec<String>,
    /// Minutos al día de las apps sin categoría; 0 es sin límite.
    pub all_limit: u32,
    pub downtime: bool,
    pub adjust_to_schedule: bool,
    pub categories: Vec<Category>,
    pub schedules: Vec<Schedule>,
    pub restrictions: Restrictions,
}

impl Default for ScreenTimeConfig {
    fn default() -> Self {
        Self {
            activity_tracking: true,
            passcode_hash: None,
            always_allowed: Vec::new(),
            blocked: Vec::new(),
            all_limit: 0,
            downtime: false,
            adjust_to_schedule: true,
            categories: Vec::new(),
            schedules: vec![Schedule::default()],
            restrictions: Restrictions::default(),
        }
    }
}

/// Si una app se puede usar ahora.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    Blocked,
    /// Fuera del horario.
    Downtime,
    /// Se acabó el tiempo de esta categoría.
    Limit(String),
}

impl ScreenTimeConfig {
    pub fn path() -> PathBuf {
        // La sesión de Malus pone su propia carpeta en `XDG_CONFIG_HOME`.
        let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into())).join(".config")
        });
        let own = base.file_name().is_some_and(|n| n == "malus-de");
        if own { base } else { base.join("malus-de") }.join("screentime.toml")
    }

    pub fn load() -> Self {
        let read = std::fs::read_to_string(Self::path()).ok();
        let mut config: Self = read.and_then(|raw| toml::from_str(&raw).ok()).unwrap_or_default();
        if config.schedules.is_empty() {
            config.schedules.push(Schedule::default());
        }
        config
    }

    pub fn save(&self) -> std::io::Result<()> {
        let raw = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::config::write_file_atomic_if_changed(&Self::path(), &raw).map(drop)
    }

    // ---- Categorías ----

    /// Todas, con la de las apps sin categoría al principio.
    pub fn all_categories(&self) -> Vec<Category> {
        let all = Category { id: ALL.into(), group: Group::All, name: String::new(), apps: Vec::new(), limit: self.all_limit };
        std::iter::once(all).chain(self.categories.iter().cloned()).collect()
    }

    pub fn category_of(&self, key: &str) -> &str {
        self.categories.iter().find(|c| c.apps.iter().any(|a| a == key)).map_or(ALL, |c| &c.id)
    }

    /// Mueve una app a otra categoría; las que se quedan sin apps se conservan.
    pub fn move_to(&mut self, key: &str, category: &str) {
        for c in &mut self.categories {
            c.apps.retain(|a| a != key);
            if c.id == category {
                c.apps.push(key.to_string());
            }
        }
    }

    /// Agrega una categoría y devuelve su identificador. De las que trae Malus solo hay una de cada.
    pub fn add_category(&mut self, group: Group, name: &str) -> String {
        if let Some(known) = self.categories.iter().find(|c| c.group == group && group != Group::Custom) {
            return known.id.clone();
        }
        let base = match group {
            Group::Entertainment => "entertainment",
            Group::Games => "games",
            Group::Social => "social",
            Group::All | Group::Custom => "custom",
        };
        let free = |id: &String| self.categories.iter().all(|c| &c.id != id);
        let id = std::iter::once(base.to_string()).chain((2..).map(|n| format!("{base}-{n}"))).find(free).unwrap_or_default();
        self.categories.push(Category { id: id.clone(), group, name: name.trim().to_string(), apps: Vec::new(), limit: 0 });
        // Entra donde ya valía «Todo»: sus apps no pierden el permiso al cambiar de grupo.
        for span in self.schedules.iter_mut().flat_map(|s| &mut s.spans).filter(|s| s.categories.iter().any(|c| c == ALL)) {
            span.categories.push(id.clone());
        }
        id
    }

    /// Quita una categoría; sus apps vuelven a «Todo».
    pub fn remove_category(&mut self, id: &str) {
        self.categories.retain(|c| c.id != id);
        for schedule in &mut self.schedules {
            schedule.limits.remove(id);
            schedule.spans.iter_mut().for_each(|s| s.categories.retain(|c| c != id));
        }
    }

    // ---- Horario ----

    /// El de un día de la semana (0 es domingo).
    pub fn schedule_on(&self, weekday: u8) -> Option<&Schedule> {
        self.schedules.iter().find(|s| s.days.get(usize::from(weekday)) == Some(&true))
    }

    /// Hace que el horario `index` valga justo esos días. Los que deja se los queda otro; si no hay otro, uno
    /// igual.
    pub fn set_days(&mut self, index: usize, days: [bool; 7]) {
        if index >= self.schedules.len() || days.iter().all(|d| !d) {
            return;
        }
        let left: Vec<usize> = (0..7).filter(|d| self.schedules[index].days[*d] && !days[*d]).collect();
        for (i, schedule) in self.schedules.iter_mut().enumerate() {
            for d in 0..7 {
                schedule.days[d] = if i == index { days[d] } else { schedule.days[d] && !days[d] };
            }
        }
        if !left.is_empty() {
            let heir = match (0..self.schedules.len()).find(|i| *i != index) {
                Some(other) => other,
                None => {
                    self.schedules.push(Schedule { days: [false; 7], ..self.schedules[index].clone() });
                    self.schedules.len() - 1
                }
            };
            for d in left {
                self.schedules[heir].days[d] = true;
            }
        }
        self.schedules.retain(|s| s.days.iter().any(|d| *d));
    }

    /// Un horario nuevo para esos días, igual que el que tenía el primero de ellos.
    pub fn add_schedule(&mut self, days: [bool; 7]) {
        let Some(first) = (0..7).find(|d| days[*d]) else { return };
        let copy = self.schedule_on(first as u8).cloned().unwrap_or_default();
        for schedule in &mut self.schedules {
            (0..7).for_each(|d| schedule.days[d] &= !days[d]);
        }
        self.schedules.retain(|s| s.days.iter().any(|d| *d));
        self.schedules.push(Schedule { days, ..copy });
        self.schedules.sort_by_key(|s| s.days.iter().position(|d| *d));
    }

    /// Los límites van con el horario: cada grupo de días puede tener los suyos.
    pub fn limits_by_schedule(&self) -> bool {
        self.downtime && self.adjust_to_schedule && self.schedules.len() > 1
    }

    /// Minutos al día de una categoría; 0 es sin límite.
    pub fn limit(&self, category: &str, weekday: u8) -> u32 {
        let own = self.limits_by_schedule().then(|| self.schedule_on(weekday)?.limits.get(category).copied()).flatten();
        own.unwrap_or_else(|| match self.categories.iter().find(|c| c.id == category) {
            Some(c) => c.limit,
            None => self.all_limit,
        })
    }

    // ---- Veredicto ----

    fn in_schedule(&self, category: &str, weekday: u8, minute: u16) -> bool {
        let Some(schedule) = self.schedule_on(weekday) else { return true };
        schedule.spans.iter().any(|s| s.holds(minute) && s.categories.iter().any(|c| c == category))
    }

    /// Segundos usados hoy de una categoría. Las apps que se permiten siempre no gastan.
    pub fn used(&self, category: &str, day: &Day) -> u32 {
        let counts = |key: &str| self.category_of(key) == category && key != EXEMPT && !self.is_always(key);
        day.used.iter().filter(|(key, _)| counts(key)).map(|(_, hours)| crate::usage::sum(hours)).sum()
    }

    pub fn is_always(&self, key: &str) -> bool {
        self.always_allowed.iter().any(|a| a == key)
    }

    /// Si `key` se puede usar ahora, con lo que lleva usado el día.
    pub fn verdict(&self, key: &str, day: &Day, now: Moment) -> Verdict {
        if key == EXEMPT || day.extra.get(key).is_some_and(|until| *until > now.unix) {
            return Verdict::Allowed;
        }
        if self.blocked.iter().any(|b| b == key) {
            return Verdict::Blocked;
        }
        if !self.activity_tracking || self.is_always(key) {
            return Verdict::Allowed;
        }
        let category = self.category_of(key);
        if self.downtime && !self.in_schedule(category, now.weekday, now.minute) {
            return Verdict::Downtime;
        }
        match self.limit(category, now.weekday) {
            0 => Verdict::Allowed,
            limit if self.used(category, day) >= limit * 60 => Verdict::Limit(category.to_string()),
            _ => Verdict::Allowed,
        }
    }

    /// Lo que le queda a una app que ahora se puede usar, en segundos, y por qué se acaba. Solo mira la próxima
    /// hora.
    pub fn time_left(&self, key: &str, day: &Day, now: Moment) -> Option<(u32, Verdict)> {
        if self.verdict(key, day, now) != Verdict::Allowed || !self.activity_tracking || key == EXEMPT || self.is_always(key) {
            return None;
        }
        if day.extra.get(key).is_some_and(|until| *until > now.unix) {
            return None;
        }
        let category = self.category_of(key);
        let limit = match self.limit(category, now.weekday) {
            0 => None,
            limit => Some(((limit * 60).saturating_sub(self.used(category, day)), Verdict::Limit(category.to_string()))),
        };
        let closes = self.downtime.then(|| {
            let minutes = (1..=60).find(|n| {
                let at = now.minute + n;
                let (weekday, minute) = if at > LAST_MINUTE { ((now.weekday + 1) % 7, at - 1440) } else { (now.weekday, at) };
                !self.in_schedule(category, weekday, minute)
            })?;
            Some((u32::from(minutes) * 60 - now.unix.rem_euclid(60) as u32, Verdict::Downtime))
        });
        limit.into_iter().chain(closes.flatten()).min_by_key(|(left, _)| *left)
    }

    // ---- Código ----

    pub fn set_passcode(&mut self, pin: &str) -> bool {
        let valid = pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit());
        if valid {
            self.passcode_hash = Some(hash(pin));
        }
        valid
    }

    pub fn verify_passcode(&self, pin: &str) -> bool {
        self.passcode_hash.as_deref() == Some(hash(pin).as_str())
    }

    pub fn has_passcode(&self) -> bool {
        self.passcode_hash.is_some()
    }
}

/// Que el código no se lea al abrir el archivo. Con cuatro cifras no da para más.
fn hash(pin: &str) -> String {
    let mix = |hash: u64, b: &u8| (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
    format!("{:016x}", pin.as_bytes().iter().fold(0xcbf2_9ce4_8422_2325, mix))
}

/// Las restricciones que valen ahora. Para sitios que lo preguntan a menudo: lee el archivo como mucho una vez
/// por segundo.
pub fn restrictions() -> Restrictions {
    static LAST: Mutex<Option<(Instant, Restrictions)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    match &*last {
        Some((at, known)) if at.elapsed() < Duration::from_secs(1) => known.clone(),
        _ => {
            let read = ScreenTimeConfig::load().restrictions;
            // La edad es de Apps y sitios, y vale siempre.
            let now = if read.on { read } else { Restrictions { max_age: read.max_age, ..Default::default() } };
            *last = Some((Instant::now(), now.clone()));
            now
        }
    }
}

/// Si están bloqueadas las capturas, y en ese caso lo dice en una notificación.
pub fn capture_refused() -> bool {
    let refused = restrictions().no_capture;
    if refused {
        let _ = std::process::Command::new("notify-send")
            .args(["-a", t("settings_screentime.panel_title"), "-i", "preferences-system-time", "--", t("settings_screentime.capture"), t("screen_time.restricted_capture")])
            .spawn();
    }
    refused
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(weekday: u8, minute: u16) -> Moment {
        Moment { unix: 1_000_020 * 60, year: 2026, month: 1, day: 1, weekday, minute }
    }

    fn day(used: &[(&str, u32)]) -> Day {
        let mut day = Day::default();
        for (key, minutes) in used {
            day.used.entry((*key).into()).or_default().insert(9, minutes * 60);
        }
        day
    }

    #[test]
    fn a_limit_is_shared_by_its_category() {
        let mut cfg = ScreenTimeConfig { all_limit: 60, ..Default::default() };
        let games = cfg.add_category(Group::Games, "");
        cfg.move_to("chess", &games);
        cfg.categories[0].limit = 30;
        let day = day(&[("chess", 29), ("editor", 40), ("mail", 20), ("music", 90)]);
        cfg.always_allowed = vec!["music".into()];
        assert_eq!(cfg.verdict("chess", &day, at(1, 600)), Verdict::Allowed);
        assert_eq!(cfg.time_left("chess", &day, at(1, 600)), Some((60, Verdict::Limit(games.clone()))));
        assert_eq!(cfg.verdict("new", &day, at(1, 600)), Verdict::Limit(ALL.into()));
        assert_eq!(cfg.verdict("music", &day, at(1, 600)), Verdict::Allowed);
        assert_eq!(cfg.verdict(EXEMPT, &day, at(1, 600)), Verdict::Allowed);
        cfg.remove_category(&games);
        assert_eq!(cfg.category_of("chess"), ALL);
        cfg.activity_tracking = false;
        assert_eq!(cfg.verdict("editor", &day, at(1, 600)), Verdict::Allowed);
    }

    #[test]
    fn more_time_opens_even_a_blocked_app_for_a_while() {
        let cfg = ScreenTimeConfig { blocked: vec!["a".into()], activity_tracking: false, ..Default::default() };
        let mut day = Day::default();
        let now = at(1, 600);
        assert_eq!(cfg.verdict("a", &day, now), Verdict::Blocked);
        day.extra.insert("a".into(), now.unix + 60);
        assert_eq!(cfg.verdict("a", &day, now), Verdict::Allowed);
        assert_eq!(cfg.verdict("a", &day, Moment { unix: now.unix + 60, ..now }), Verdict::Blocked);
    }

    #[test]
    fn the_schedule_closes_what_it_does_not_name() {
        let mut cfg = ScreenTimeConfig { downtime: true, ..Default::default() };
        assert_eq!(cfg.verdict("a", &Day::default(), at(3, 1439)), Verdict::Allowed);
        assert_eq!(cfg.time_left("a", &Day::default(), at(3, 1410)), None);
        cfg.schedules[0].spans = vec![Span { start: 540, end: 1019, ..Default::default() }];
        assert_eq!(cfg.verdict("a", &Day::default(), at(3, 539)), Verdict::Downtime);
        assert_eq!(cfg.verdict("a", &Day::default(), at(3, 1019)), Verdict::Allowed);
        assert_eq!(cfg.time_left("a", &Day::default(), at(3, 1010)), Some((600, Verdict::Downtime)));
        let fun = cfg.add_category(Group::Entertainment, "");
        cfg.move_to("tv", &fun);
        assert_eq!(cfg.verdict("tv", &Day::default(), at(3, 600)), Verdict::Allowed);
        cfg.schedules[0].spans[0].categories.retain(|c| c == ALL);
        assert_eq!(cfg.verdict("tv", &Day::default(), at(3, 600)), Verdict::Downtime);
        // Un rato que pasa por la medianoche.
        cfg.schedules[0].spans[0] = Span { start: 1320, end: 60, ..Default::default() };
        assert_eq!(cfg.verdict("a", &Day::default(), at(3, 30)), Verdict::Allowed);
        assert_eq!(cfg.verdict("a", &Day::default(), at(3, 90)), Verdict::Downtime);
    }

    #[test]
    fn every_day_belongs_to_one_schedule() {
        let mut cfg = ScreenTimeConfig { downtime: true, all_limit: 60, ..Default::default() };
        let weekend = [true, false, false, false, false, false, true];
        cfg.add_schedule(weekend);
        assert_eq!(cfg.schedules.len(), 2);
        let one_each = |cfg: &ScreenTimeConfig| (0..7).all(|d| cfg.schedules.iter().filter(|s| s.days[d]).count() == 1);
        assert!(one_each(&cfg) && cfg.limits_by_schedule());
        let rest = cfg.schedules.iter().position(|s| s.days == weekend).unwrap();
        cfg.schedules[rest].limits.insert(ALL.into(), 120);
        assert_eq!((cfg.limit(ALL, 0), cfg.limit(ALL, 1)), (120, 60));
        cfg.adjust_to_schedule = false;
        assert_eq!(cfg.limit(ALL, 0), 60);
        // El viernes se va al fin de semana y el sábado vuelve.
        cfg.set_days(rest, [true, false, false, false, false, true, false]);
        assert!(one_each(&cfg));
        assert!(!cfg.schedule_on(6).unwrap().days[0]);
        cfg.set_days(0, [true; 7]);
        assert!(one_each(&cfg) && cfg.schedules.len() == 1);
        // Con uno solo, los días que se quitan se van a otro igual.
        cfg.set_days(0, weekend);
        assert!(one_each(&cfg) && cfg.schedules.len() == 2);
        cfg.set_days(0, [false; 7]);
        assert!(one_each(&cfg));
    }

    #[test]
    fn an_old_file_starts_without_limits() {
        let old = "activity_tracking = true\nblocked_apps = [\"X\"]\nschedule_enabled = true\nall_limit_hours = 2\n[daily_minutes]\n2026-01-01 = 5\n";
        let cfg: ScreenTimeConfig = toml::from_str(old).unwrap();
        assert_eq!(cfg, ScreenTimeConfig::default());
        let mut cfg = cfg;
        cfg.add_category(Group::Custom, " Lectura ");
        cfg.schedules[0].limits.insert(ALL.into(), 5);
        assert_eq!(toml::from_str::<ScreenTimeConfig>(&toml::to_string_pretty(&cfg).unwrap()).unwrap(), cfg);
        assert_eq!(cfg.categories[0].title(), "Lectura");
    }

    #[test]
    fn the_passcode_has_four_digits() {
        let mut cfg = ScreenTimeConfig::default();
        assert!(!cfg.set_passcode("12") && !cfg.set_passcode("abcd") && !cfg.has_passcode());
        assert!(cfg.set_passcode("4829") && cfg.verify_passcode("4829") && !cfg.verify_passcode("0000"));
    }
}

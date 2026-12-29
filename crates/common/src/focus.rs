//! Enfoque: qué avisos pasan, cuándo se activa cada perfil y qué cambia mientras dura
//! (`~/.config/malus-de/focus.toml`).
//!
//! Aquí están las reglas. Las horas se calculan al vuelo; lo que depende de lo que se esté haciendo (la app que
//! se usa, la red Wi-Fi, una pantalla completa) lo observa la barra superior y lo deja apuntado en
//! [`Triggered`], para que todos los procesos vean el mismo enfoque.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::write_file_atomic_if_changed;
use crate::i18n::t;
use crate::usage::{self, Kind, Moment};

pub const DO_NOT_DISTURB: &str = "do-not-disturb";
pub const REDUCE_INTERRUPTIONS: &str = "reduce-interruptions";

/// Un perfil que se puede añadir ya preparado.
pub struct Preset {
    pub id: &'static str,
    pub icon: &'static str,
    pub color: &'static str,
}

pub const PRESETS: [Preset; 6] = [
    Preset { id: "gaming", icon: "focus-gaming-symbolic", color: "blue" },
    Preset { id: "reading", icon: "focus-reading-symbolic", color: "orange" },
    Preset { id: "personal", icon: "focus-personal-symbolic", color: "purple" },
    Preset { id: "sleep", icon: "focus-sleep-symbolic", color: "teal" },
    Preset { id: "work", icon: "focus-work-symbolic", color: "teal" },
    Preset { id: "fitness", icon: "focus-fitness-symbolic", color: "green" },
];

/// El nombre de los perfiles que trae Malus, en el idioma de ahora.
pub fn known_name(id: &str) -> Option<&'static str> {
    Some(match id {
        DO_NOT_DISTURB => t("focus.dnd"),
        REDUCE_INTERRUPTIONS => t("focus.reduce_interruptions"),
        "gaming" => t("focus.gaming"),
        "reading" => t("focus.reading"),
        "personal" => t("focus.personal"),
        "sleep" => t("focus.sleep"),
        "work" => t("focus.work"),
        "fitness" => t("focus.fitness"),
        _ => return None,
    })
}

// ---- Cuándo --------------------------------------------------------------------------------

/// Lo que activa un perfil sin que nadie lo pida.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum When {
    /// Minutos del día, y los días en que empieza (0 es domingo). Si acaba antes de empezar, pasa por la
    /// medianoche; si empieza y acaba a la vez, dura todo el día.
    Time { start: u16, end: u16, days: [bool; 7] },
    /// Mientras se usa una app (su clave de [`crate::usage`]).
    App { app: String },
    /// Mientras el equipo está en una red Wi-Fi.
    Network { name: String },
    /// Con una app a pantalla completa o al grabar la pantalla.
    Smart,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(flatten)]
    pub when: When,
}

impl Trigger {
    pub fn new(when: When) -> Self {
        Self { enabled: true, when }
    }

    fn is_time_now(&self, now: Moment) -> bool {
        let When::Time { start, end, days } = &self.when else { return false };
        let (today, before) = (usize::from(now.weekday) % 7, usize::from(now.weekday + 6) % 7);
        let inside = match start.cmp(end) {
            std::cmp::Ordering::Equal => days[today],
            std::cmp::Ordering::Less => days[today] && (*start..*end).contains(&now.minute),
            std::cmp::Ordering::Greater => (days[today] && now.minute >= *start) || (days[before] && now.minute < *end),
        };
        self.enabled && inside
    }
}

/// Lo que está pasando ahora, para lo que no es una hora.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Context {
    pub app: Option<String>,
    pub network: Option<String>,
    /// Hay una app a pantalla completa o se está grabando.
    pub presenting: bool,
}

/// Los perfiles que cumplen ahora algo que no es una hora.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Triggered(BTreeSet<String>);

impl Triggered {
    pub fn find(config: &FocusConfig, context: &Context) -> Self {
        let met = |trigger: &Trigger| {
            trigger.enabled
                && match &trigger.when {
                    When::Time { .. } => false,
                    When::App { app } => context.app.as_ref() == Some(app),
                    When::Network { name } => context.network.as_ref() == Some(name),
                    When::Smart => context.presenting,
                }
        };
        Self(config.modes.iter().filter(|mode| mode.schedules.iter().any(met)).map(|mode| mode.id.clone()).collect())
    }

    fn path() -> Option<PathBuf> {
        Some(Path::new(&std::env::var_os("XDG_RUNTIME_DIR")?).join("malus-de-focus"))
    }

    pub fn load() -> Self {
        let text = Self::path().and_then(|path| std::fs::read_to_string(path).ok()).unwrap_or_default();
        Self(text.lines().map(str::to_string).collect())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = Self::path() else { return Ok(()) };
        let lines: Vec<&str> = self.0.iter().map(String::as_str).collect();
        write_file_atomic_if_changed(&path, &lines.join("\n")).map(drop)
    }
}

// ---- Qué avisos pasan ----------------------------------------------------------------------

/// Quiénes pasan o quiénes no: según `silence`, manda una lista o la otra.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FocusList {
    /// Pasan todos menos los de `silenced`; si no, solo los de `allowed`.
    pub silence: bool,
    pub allowed: Vec<String>,
    pub silenced: Vec<String>,
}

impl FocusList {
    /// La lista que manda.
    pub fn active(&self) -> &[String] {
        if self.silence { &self.silenced } else { &self.allowed }
    }

    pub fn active_mut(&mut self) -> &mut Vec<String> {
        if self.silence { &mut self.silenced } else { &mut self.allowed }
    }

    /// Si dice algo de quien cumple `is`: `true`, que pase.
    fn verdict(&self, is: impl Fn(&str) -> bool) -> Option<bool> {
        self.active().iter().any(|name| is(name)).then_some(!self.silence)
    }
}

/// Un aviso que llega.
#[derive(Debug, Clone, Copy, Default)]
pub struct Incoming<'a> {
    pub app_name: &'a str,
    pub desktop_entry: &'a str,
    pub category: Option<&'a str>,
    pub urgency: u8,
    pub summary: &'a str,
    pub body: &'a str,
    /// Una llamada de quien ya había llamado hace menos de [`REPEATED_CALL`] segundos.
    pub repeated_call: bool,
}

pub const REPEATED_CALL: u64 = 180;

impl Incoming<'_> {
    pub fn is_call(&self) -> bool {
        self.category.is_some_and(|c| c.starts_with("call") || c.starts_with("x-gnome.call"))
    }

    /// Lo escribe una persona, y no una app.
    pub fn is_message(&self) -> bool {
        self.category.is_some_and(|c| c.starts_with("im") || c.starts_with("email"))
            || self.apps().any(|app| app.kind == Kind::Social)
    }

    fn apps(&self) -> impl Iterator<Item = usage::App> + '_ {
        [self.desktop_entry, self.app_name].into_iter().filter_map(usage::app)
    }

    /// `known` es la clave de una app o, en lo guardado antes, su nombre.
    fn is_from(&self, known: &str) -> bool {
        let known = known.trim().to_lowercase();
        let named = [self.desktop_entry, self.app_name].into_iter().map(|name| name.trim().to_lowercase());
        let similar = |name: String| name == known || (name.len() > 3 && known.len() > 3 && (name.contains(&known) || known.contains(&name)));
        !known.is_empty() && (self.apps().any(|app| app.key == known) || named.into_iter().any(similar))
    }

    /// Si parece que no puede esperar: una llamada, un aviso crítico, un código de un solo uso, algo de la agenda
    /// o un mensaje que dice que es urgente.
    pub fn is_priority(&self) -> bool {
        let soon = |c: &str| ["call", "x-gnome.call", "appointment", "x-gnome.alarm", "device.error", "network.error"].iter().any(|p| c.starts_with(p));
        if self.urgency >= 2 || self.category.is_some_and(soon) {
            return true;
        }
        let words = words(&format!("{} {}", self.summary, self.body));
        let says = |list: &[&str]| words.iter().any(|word| list.contains(&word.as_str()));
        let has_code = words.iter().any(|w| (4..=8).contains(&w.len()) && w.chars().filter(char::is_ascii_digit).count() >= 4);
        says(&["urgente", "urgent", "urgencia", "emergencia", "emergency", "asap"]) || (has_code && says(&["codigo", "code", "otp", "pin", "clave", "verificacion", "verification"]))
    }
}

/// Las palabras de un texto, en minúsculas y sin acentos.
fn words(text: &str) -> Vec<String> {
    let plain = |c: char| match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        other => other,
    };
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.chars().map(plain).collect()).collect()
}

/// Si `text` nombra a `person`, con todas las palabras seguidas: «Ana» está en «Ana López», pero no en «Anabel».
fn names(text: &str, person: &str) -> bool {
    let (text, person) = (words(text), words(person));
    !person.is_empty() && text.windows(person.len()).any(|w| w == person)
}

/// De quién se dejan pasar las llamadas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Calls {
    Everyone,
    #[default]
    Allowed,
}

// ---- Perfiles ------------------------------------------------------------------------------

/// Un perfil de Enfoque: «No molestar», «Menos interrupciones» o uno añadido.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FocusModeConfig {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub color: String,
    /// Sin valor, lo que traiga el perfil: solo «Menos interrupciones» lo trae puesto.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smart: Option<bool>,
    pub allow_urgent: bool,
    pub calls: Calls,
    pub repeated_calls: bool,
    /// Se puede contar a las apps que este perfil está activo.
    pub shares_status: bool,
    /// Filtros: qué cambia mientras dura.
    pub silence_badges: bool,
    pub dim_lock_screen: bool,
    pub power_saver: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<bool>,
    pub people: FocusList,
    pub apps: FocusList,
    pub schedules: Vec<Trigger>,
    /// Lo que guardaban las versiones anteriores.
    #[serde(skip_serializing)]
    #[doc(hidden)]
    pub allowed_apps: Vec<String>,
    #[serde(skip_serializing)]
    #[doc(hidden)]
    pub schedule: Option<OldSchedule>,
}

/// El único horario que había antes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct OldSchedule {
    enabled: bool,
    start_hour: u16,
    start_minute: u16,
    end_hour: u16,
    end_minute: u16,
}

fn yes() -> bool {
    true
}

impl Default for FocusModeConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            icon: "focus-sleep-symbolic".into(),
            color: "indigo".into(),
            smart: None,
            allow_urgent: false,
            calls: Calls::default(),
            repeated_calls: false,
            shares_status: true,
            silence_badges: false,
            dim_lock_screen: false,
            power_saver: false,
            dark: None,
            people: FocusList::default(),
            apps: FocusList::default(),
            schedules: Vec::new(),
            allowed_apps: Vec::new(),
            schedule: None,
        }
    }
}

impl FocusModeConfig {
    fn known(id: &str, icon: &str, color: &str) -> Self {
        Self { id: id.into(), name: known_name(id).unwrap_or_default().into(), icon: icon.into(), color: color.into(), ..Self::default() }
    }

    fn do_not_disturb() -> Self {
        Self::known(DO_NOT_DISTURB, "weather-clear-night-symbolic", "indigo")
    }

    fn reduce_interruptions() -> Self {
        Self { allow_urgent: true, ..Self::known(REDUCE_INTERRUPTIONS, "starred-symbolic", "pink") }
    }

    /// El nombre que se ve: el de los perfiles de Malus cambia con el idioma.
    pub fn display_name(&self) -> &str {
        known_name(&self.id).unwrap_or(&self.name)
    }

    /// Uno hecho desde cero, que se puede retocar.
    pub fn is_custom(&self) -> bool {
        known_name(&self.id).is_none()
    }

    pub fn is_smart(&self) -> bool {
        self.smart.unwrap_or(self.id == REDUCE_INTERRUPTIONS)
    }

    /// Lo que se ha elegido de una persona o de una app manda sobre lo demás; lo que no está en ninguna lista
    /// pasa si es de los que solo se silencian algunos, o si el control inteligente lo ve prioritario.
    pub fn lets_through(&self, notice: &Incoming) -> bool {
        if self.allow_urgent && notice.urgency >= 2 {
            return true;
        }
        let person = self.people.verdict(|name| names(notice.summary, name));
        if notice.is_call() && person.is_none() && (self.calls == Calls::Everyone || (self.repeated_calls && notice.repeated_call)) {
            return true;
        }
        if let Some(verdict) = person.or_else(|| self.apps.verdict(|app| notice.is_from(app))) {
            return verdict;
        }
        let others = if notice.is_call() || notice.is_message() {
            // Con personas elegidas, un mensaje de otra no pasa por venir de una app que no está silenciada.
            self.people.silence || (self.apps.silence && self.people.allowed.is_empty())
        } else {
            self.apps.silence
        };
        others || (self.is_smart() && notice.is_priority())
    }

    /// Pasa a los campos de ahora lo que guardó una versión anterior.
    fn upgrade(&mut self) {
        let old = std::mem::take(&mut self.allowed_apps);
        for app in old {
            if !self.apps.allowed.contains(&app) {
                self.apps.allowed.push(app);
            }
        }
        if let Some(old) = self.schedule.take().filter(|old| old.enabled && self.schedules.is_empty()) {
            let minute = |hour: u16, minute: u16| hour.min(23) * 60 + minute.min(59);
            self.schedules.push(Trigger::new(When::Time { start: minute(old.start_hour, old.start_minute), end: minute(old.end_hour, old.end_minute), days: [true; 7] }));
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FocusConfig {
    /// El perfil que se ha activado a mano, que manda sobre los horarios.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_focus_id: Option<String>,
    /// Hasta cuándo dura `active_focus_id` (segundos Unix); sin valor, hasta que se apague.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_until: Option<i64>,
    /// Los perfiles que se han apagado mientras uno de sus horarios los tenía activos: no vuelven hasta el siguiente.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dismissed: Vec<String>,
    pub share_across_devices: bool,
    pub share_focus_status: bool,
    pub modes: Vec<FocusModeConfig>,
}

impl Default for FocusConfig {
    fn default() -> Self {
        Self {
            active_focus_id: None,
            active_until: None,
            dismissed: Vec::new(),
            share_across_devices: true,
            share_focus_status: true,
            modes: vec![FocusModeConfig::do_not_disturb(), FocusModeConfig::reduce_interruptions()],
        }
    }
}

impl FocusConfig {
    pub fn path() -> PathBuf {
        let malus = |base: PathBuf| if base.file_name().is_some_and(|n| n == "malus-de") { base } else { base.join("malus-de") };
        let base = match std::env::var_os("XDG_CONFIG_HOME") {
            Some(base) => malus(base.into()),
            None => Path::new(&std::env::var_os("HOME").unwrap_or_else(|| ".".into())).join(".config/malus-de"),
        };
        base.join("focus.toml")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|text| Self::parse(&text)).unwrap_or_default()
    }

    fn parse(text: &str) -> Option<Self> {
        let mut config: Self = toml::from_str(text).ok()?;
        config.modes.iter_mut().for_each(FocusModeConfig::upgrade);
        // «No molestar» está siempre: es el que activan la tecla y el clic derecho.
        if config.mode_by_id(DO_NOT_DISTURB).is_none() {
            config.modes.insert(0, FocusModeConfig::do_not_disturb());
        }
        Some(config)
    }

    pub fn save(&self) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        write_file_atomic_if_changed(&Self::path(), &text).map(drop)
    }

    pub fn mode_by_id(&self, id: &str) -> Option<&FocusModeConfig> {
        self.modes.iter().find(|m| m.id == id)
    }

    pub fn mode_by_id_mut(&mut self, id: &str) -> Option<&mut FocusModeConfig> {
        self.modes.iter_mut().find(|m| m.id == id)
    }

    fn manual_mode(&self, now: Moment) -> Option<&FocusModeConfig> {
        let lasts = self.active_until.is_none_or(|until| until > now.unix);
        self.mode_by_id(self.active_focus_id.as_deref()?).filter(|_| lasts)
    }

    /// Si alguno de los horarios del perfil se cumple ahora, se le haya apagado o no.
    fn is_due(mode: &FocusModeConfig, now: Moment, triggered: &Triggered) -> bool {
        triggered.0.contains(&mode.id) || mode.schedules.iter().any(|trigger| trigger.is_time_now(now))
    }

    pub fn active_mode(&self, now: Moment, triggered: &Triggered) -> Option<&FocusModeConfig> {
        let due = |mode: &&FocusModeConfig| !self.dismissed.contains(&mode.id) && Self::is_due(mode, now, triggered);
        self.manual_mode(now).or_else(|| self.modes.iter().find(due))
    }

    pub fn active_mode_now(&self) -> Option<&FocusModeConfig> {
        self.active_mode(Moment::now(), &Triggered::load())
    }

    pub fn is_active_now(&self) -> bool {
        self.active_mode_now().is_some()
    }

    /// El perfil activo si se les puede contar a las apps.
    pub fn shared_mode_now(&self) -> Option<&FocusModeConfig> {
        self.active_mode_now().filter(|mode| self.share_focus_status && mode.shares_status)
    }

    /// Activa un perfil a mano, para siempre o hasta `until`; sin él, apaga el que haya, también si es de un horario.
    pub fn switch_to(&mut self, id: Option<&str>, until: Option<i64>) {
        self.switch(id, until, Moment::now(), &Triggered::load());
    }

    fn switch(&mut self, id: Option<&str>, until: Option<i64>, now: Moment, triggered: &Triggered) {
        self.active_focus_id = id.map(str::to_string);
        self.active_until = until.filter(|_| id.is_some());
        match id {
            Some(id) => self.dismissed.retain(|known| known != id),
            None => self.dismissed = self.modes.iter().filter(|mode| Self::is_due(mode, now, triggered)).map(|mode| mode.id.clone()).collect(),
        }
    }

    /// Lo mismo, guardado.
    pub fn turn(id: Option<&str>, until: Option<i64>) -> std::io::Result<()> {
        let mut config = Self::load();
        config.switch_to(id, until);
        config.save()
    }

    /// Quita lo que ya ha pasado: lo que duraba hasta una hora y lo que se apagó de un horario que ha acabado.
    /// Devuelve si ha cambiado algo.
    pub fn settle(&mut self, now: Moment, triggered: &Triggered) -> bool {
        let before = (self.active_focus_id.is_some(), self.dismissed.len());
        if self.active_focus_id.is_some() && self.manual_mode(now).is_none() {
            self.active_focus_id = None;
            self.active_until = None;
        }
        let mut dismissed = std::mem::take(&mut self.dismissed);
        dismissed.retain(|id| self.mode_by_id(id).is_some_and(|mode| Self::is_due(mode, now, triggered)));
        self.dismissed = dismissed;
        before != (self.active_focus_id.is_some(), self.dismissed.len())
    }

    /// Añade uno de los que trae Malus.
    pub fn add_preset(&mut self, preset: &Preset) -> String {
        if self.mode_by_id(preset.id).is_none() {
            self.modes.push(FocusModeConfig::known(preset.id, preset.icon, preset.color));
        }
        preset.id.to_string()
    }

    /// Vuelve a poner «Menos interrupciones», que se puede borrar.
    pub fn add_reduce_interruptions(&mut self) -> String {
        if self.mode_by_id(REDUCE_INTERRUPTIONS).is_none() {
            self.modes.push(FocusModeConfig::reduce_interruptions());
        }
        REDUCE_INTERRUPTIONS.to_string()
    }

    pub fn add_custom(&mut self, name: &str, icon: &str, color: &str) -> String {
        let id = (1..).map(|n| format!("custom-{n}")).find(|id| self.mode_by_id(id).is_none()).unwrap_or_default();
        self.modes.push(FocusModeConfig { id: id.clone(), name: name.trim().into(), icon: icon.into(), color: color.into(), ..FocusModeConfig::default() });
        id
    }

    /// Todos se pueden borrar menos «No molestar».
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.modes.len();
        self.modes.retain(|mode| mode.id != id || id == DO_NOT_DISTURB);
        if self.modes.len() == before {
            return false;
        }
        self.dismissed.retain(|known| known != id);
        if self.active_focus_id.as_deref() == Some(id) {
            self.active_focus_id = None;
        }
        true
    }
}

/// Próxima vez que el reloj local marque `hour`:00, en segundos Unix.
pub fn next_local_hour_unix(hour: u8) -> i64 {
    let now = Moment::now();
    let at = |day: Moment| day.unix - day.unix.rem_euclid(60) + (i64::from(hour) * 60 - i64::from(day.minute)) * 60;
    let today = at(now);
    let next = if today > now.unix { today } else { at(Moment { minute: 720, ..now.plus_days(1) }) };
    // El cambio de hora puede caer por medio: se corrige con lo que marque el reloj entonces.
    next + (i64::from(hour) * 60 - i64::from(Moment::at(next).minute)) * 60
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERY_DAY: [bool; 7] = [true; 7];

    /// Un momento cualquiera de un día de la semana (0 es domingo).
    fn at(weekday: u8, hour: u16, minute: u16) -> Moment {
        Moment { unix: 1_000_000, year: 2026, month: 1, day: 1, weekday, minute: hour * 60 + minute }
    }

    fn time(start: u16, end: u16, days: [bool; 7]) -> Trigger {
        Trigger::new(When::Time { start: start * 60, end: end * 60, days })
    }

    fn message<'a>(app: &'a str, from: &'a str, body: &'a str) -> Incoming<'a> {
        Incoming { app_name: app, category: Some("im.received"), urgency: 1, summary: from, body, ..Incoming::default() }
    }

    fn mode(edit: impl FnOnce(&mut FocusModeConfig)) -> FocusModeConfig {
        let mut mode = FocusModeConfig::do_not_disturb();
        edit(&mut mode);
        mode
    }

    #[test]
    fn what_an_older_version_saved_still_works() {
        let old = r#"
active_focus_id = "trabajo"
share_across_devices = false
share_focus_status = true
[[modes]]
id = "trabajo"
name = "Trabajo"
icon = "applications-office-symbolic"
color = "blue"
builtin = false
allow_urgent = true
silence_badges = true
dim_lock_screen = true
allowed_apps = ["Signal"]
[modes.schedule]
enabled = true
start_hour = 22
start_minute = 30
end_hour = 7
end_minute = 0
"#;
        let config = FocusConfig::parse(old).unwrap();
        assert_eq!(config.modes[0].id, DO_NOT_DISTURB);
        assert!(config.mode_by_id(REDUCE_INTERRUPTIONS).is_none());
        let mode = config.mode_by_id("trabajo").unwrap();
        assert!(mode.is_custom() && mode.allow_urgent && mode.silence_badges && mode.dim_lock_screen);
        assert_eq!(mode.apps.allowed, ["Signal"]);
        assert_eq!(mode.schedules, [Trigger::new(When::Time { start: 1350, end: 420, days: EVERY_DAY })]);
        let again = FocusConfig::parse(&toml::to_string_pretty(&config).unwrap()).unwrap();
        assert_eq!(again, config);
    }

    #[test]
    fn every_kind_of_schedule_is_saved() {
        let mut config = FocusConfig::default();
        let all = [
            time(9, 17, [false, true, true, true, true, true, false]),
            Trigger { enabled: false, when: When::App { app: "org.gnome.epiphany".into() } },
            Trigger::new(When::Network { name: "Oficina".into() }),
            Trigger::new(When::Smart),
        ];
        config.modes[0].schedules = all.to_vec();
        config.modes[0].dark = Some(true);
        assert_eq!(FocusConfig::parse(&toml::to_string_pretty(&config).unwrap()).unwrap(), config);
    }

    #[test]
    fn a_night_schedule_belongs_to_the_day_it_starts() {
        let mut only_friday = [false; 7];
        only_friday[5] = true;
        let night = time(22, 7, only_friday);
        assert!(night.is_time_now(at(5, 23, 0)));
        assert!(night.is_time_now(at(6, 6, 59)));
        assert!(!night.is_time_now(at(6, 7, 0)));
        assert!(!night.is_time_now(at(5, 6, 0)));
        assert!(!night.is_time_now(at(6, 23, 0)));
        assert!(time(9, 9, EVERY_DAY).is_time_now(at(2, 3, 0)));
        assert!(!Trigger { enabled: false, ..time(9, 9, EVERY_DAY) }.is_time_now(at(2, 3, 0)));
    }

    #[test]
    fn what_is_going_on_activates_a_focus() {
        let mut config = FocusConfig::default();
        config.modes[1].schedules = vec![Trigger::new(When::App { app: "libros".into() }), Trigger::new(When::Network { name: "Oficina".into() })];
        config.modes[0].schedules = vec![Trigger::new(When::Smart)];
        let find = |context: Context| {
            let triggered = Triggered::find(&config, &context);
            config.active_mode(at(1, 12, 0), &triggered).map(|m| m.id.clone())
        };
        assert_eq!(find(Context::default()), None);
        assert_eq!(find(Context { app: Some("libros".into()), ..Context::default() }).as_deref(), Some(REDUCE_INTERRUPTIONS));
        assert_eq!(find(Context { network: Some("Oficina".into()), ..Context::default() }).as_deref(), Some(REDUCE_INTERRUPTIONS));
        assert_eq!(find(Context { network: Some("Casa".into()), presenting: true, ..Context::default() }).as_deref(), Some(DO_NOT_DISTURB));
    }

    #[test]
    fn a_scheduled_focus_can_be_turned_off_until_the_next_time() {
        let mut config = FocusConfig::default();
        config.modes.iter_mut().for_each(|mode| mode.schedules = vec![time(9, 17, EVERY_DAY)]);
        let none = Triggered::default();
        assert!(config.active_mode(at(1, 10, 0), &none).is_some());
        config.switch(None, None, at(1, 10, 0), &none);
        assert!(config.active_mode(at(1, 10, 1), &none).is_none());
        assert!(!config.settle(at(1, 16, 0), &none));
        assert!(config.settle(at(1, 17, 0), &none));
        assert!(config.active_mode(at(2, 9, 0), &none).is_some());

        config.switch(None, None, at(2, 9, 0), &none);
        config.switch(Some(DO_NOT_DISTURB), None, at(2, 9, 1), &none);
        assert_eq!(config.dismissed, [REDUCE_INTERRUPTIONS]);
    }

    #[test]
    fn a_focus_with_an_end_goes_away() {
        let mut config = FocusConfig::default();
        let (now, none) = (at(1, 10, 0), Triggered::default());
        config.switch(Some(REDUCE_INTERRUPTIONS), Some(now.unix + 60), now, &none);
        assert!(!config.settle(now, &none));
        let later = Moment { unix: now.unix + 60, ..now };
        assert!(config.active_mode(later, &none).is_none());
        assert!(config.settle(later, &none));
        assert_eq!((config.active_focus_id, config.active_until), (None, None));
    }

    #[test]
    fn chosen_people_and_apps_win() {
        let quiet = mode(|_| {});
        assert!(!quiet.lets_through(&message("Signal", "Ana López", "hola")));
        let some = mode(|m| {
            m.people.allowed = vec!["ana".into()];
            m.apps.allowed = vec!["signal".into()];
        });
        assert!(some.lets_through(&message("Otra", "Ana López", "hola")));
        assert!(!some.lets_through(&message("Otra", "Anabel", "hola")));
        assert!(some.lets_through(&message("Signal", "Anabel", "hola")));

        let most = mode(|m| {
            m.people = FocusList { silence: true, silenced: vec!["José".into()], allowed: vec!["Ana".into()] };
            m.apps = FocusList { silence: true, silenced: vec!["navegador".into()], ..FocusList::default() };
        });
        assert!(!most.lets_through(&message("Otra", "Jose Luis", "hola")));
        assert!(most.lets_through(&message("Otra", "Marta", "hola")));
        assert!(!most.lets_through(&Incoming { app_name: "Navegador", urgency: 1, summary: "Oferta", ..Incoming::default() }));
        assert!(most.lets_through(&Incoming { app_name: "Impresoras", urgency: 1, summary: "Listo", ..Incoming::default() }));
    }

    #[test]
    fn with_chosen_people_the_rest_do_not_get_in_through_the_apps() {
        let both = mode(|m| {
            m.people.allowed = vec!["Ana".into()];
            m.apps.silence = true;
        });
        assert!(!both.lets_through(&message("Otra", "Marta", "hola")));
        assert!(both.lets_through(&Incoming { app_name: "Impresoras", urgency: 1, summary: "Listo", ..Incoming::default() }));
    }

    #[test]
    fn urgent_and_priority_notices() {
        let urgent = Incoming { urgency: 2, ..message("Otra", "Batería", "") };
        assert!(!mode(|_| {}).lets_through(&urgent));
        assert!(mode(|m| m.allow_urgent = true).lets_through(&urgent));
        let smart = mode(|m| m.smart = Some(true));
        assert!(smart.lets_through(&urgent));
        assert!(smart.lets_through(&message("Otra", "Banco", "Tu código es 482913")));
        assert!(smart.lets_through(&message("Otra", "Marta", "¿Puedes llamarme? Es URGENTE")));
        assert!(!smart.lets_through(&message("Otra", "Marta", "Nos vemos en 2026")));
        assert!(!smart.lets_through(&message("Otra", "Marta", "hola")));
        assert!(FocusModeConfig::reduce_interruptions().is_smart() && !mode(|_| {}).is_smart());
    }

    #[test]
    fn calls_have_their_own_rules() {
        let call = Incoming { app_name: "Teléfono", category: Some("call.incoming"), urgency: 1, summary: "Marta", ..Incoming::default() };
        assert!(!mode(|_| {}).lets_through(&call));
        assert!(mode(|m| m.calls = Calls::Everyone).lets_through(&call));
        assert!(mode(|m| m.people.allowed = vec!["Marta".into()]).lets_through(&call));
        let twice = mode(|m| m.repeated_calls = true);
        assert!(!twice.lets_through(&call));
        assert!(twice.lets_through(&Incoming { repeated_call: true, ..call }));
        let not_her = mode(|m| {
            m.calls = Calls::Everyone;
            m.people = FocusList { silence: true, silenced: vec!["Marta".into()], ..FocusList::default() };
        });
        assert!(!not_her.lets_through(&call));
    }

    #[test]
    fn only_do_not_disturb_stays() {
        let mut config = FocusConfig::default();
        let own = config.add_custom("  Taller ", "focus-work-symbolic", "red");
        assert_eq!((own.as_str(), config.mode_by_id(&own).unwrap().display_name()), ("custom-1", "Taller"));
        assert_eq!(config.add_custom("Otro", "focus-work-symbolic", "red"), "custom-2");
        assert_eq!(config.add_preset(&PRESETS[0]), "gaming");
        config.active_focus_id = Some(own.clone());
        assert!(config.remove(&own) && config.remove(REDUCE_INTERRUPTIONS) && !config.remove(DO_NOT_DISTURB) && !config.remove("nada"));
        assert_eq!(config.active_focus_id, None);
        assert_eq!(config.modes.len(), 3);
    }

    #[test]
    fn the_next_hour_is_always_ahead() {
        for hour in [0, 7, 19, 23] {
            let next = next_local_hour_unix(hour);
            let ahead = next - Moment::now().unix;
            assert!((1..=90_000).contains(&ahead), "{hour}: {ahead}");
            assert_eq!(Moment::at(next).minute, u16::from(hour) * 60);
        }
    }
}

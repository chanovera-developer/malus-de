//! Modelos de datos y lógica pura de la app Reloj (Reloj mundial, Alarmas, Cronómetro y Temporizadores).

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Pestañas principales de la ventana de Reloj (idénticas a macOS Reloj).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    #[default]
    WorldClock,
    Alarms,
    Stopwatch,
    Timers,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::WorldClock, Tab::Alarms, Tab::Stopwatch, Tab::Timers];

    pub fn index(self) -> usize {
        match self {
            Tab::WorldClock => 0,
            Tab::Alarms => 1,
            Tab::Stopwatch => 2,
            Tab::Timers => 3,
        }
    }

    pub fn from_index(i: usize) -> Self {
        match i {
            1 => Tab::Alarms,
            2 => Tab::Stopwatch,
            3 => Tab::Timers,
            _ => Tab::WorldClock,
        }
    }
}

/// Modo de visualización del cronómetro (menú Visualización).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StopwatchStyle {
    #[default]
    Digital,
    Analog,
}

/// Ciudad guardada en Reloj mundial.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldCity {
    pub name: String,
    pub zone: String,
    pub lat: f64,
    pub lon: f64,
}

impl WorldCity {
    /// Nombre corto sin región/país para mostrar en el pin y la tarjeta («Ciudad de México»).
    pub fn display_name(&self) -> &str {
        self.name.split(',').next().unwrap_or(&self.name).trim()
    }
}

/// Días de la semana en el orden de macOS en español (`D L M M J V S`, domingo = 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Weekday {
    Sun = 0,
    Mon = 1,
    Tue = 2,
    Wed = 3,
    Thu = 4,
    Fri = 5,
    Sat = 6,
}

impl Weekday {
    pub const ALL: [Weekday; 7] = [
        Weekday::Sun,
        Weekday::Mon,
        Weekday::Tue,
        Weekday::Wed,
        Weekday::Thu,
        Weekday::Fri,
        Weekday::Sat,
    ];

    /// Convierte el día ISO de `glib::DateTime::day_of_week()` (1 = lunes .. 7 = domingo).
    pub fn from_glib_dow(dow: i32) -> Self {
        match dow {
            1 => Weekday::Mon,
            2 => Weekday::Tue,
            3 => Weekday::Wed,
            4 => Weekday::Thu,
            5 => Weekday::Fri,
            6 => Weekday::Sat,
            _ => Weekday::Sun,
        }
    }

    pub fn letter(self, spanish: bool) -> &'static str {
        if spanish {
            match self {
                Weekday::Sun => "D",
                Weekday::Mon => "L",
                Weekday::Tue => "M",
                Weekday::Wed => "M",
                Weekday::Thu => "J",
                Weekday::Fri => "V",
                Weekday::Sat => "S",
            }
        } else {
            match self {
                Weekday::Sun => "S",
                Weekday::Mon => "M",
                Weekday::Tue => "T",
                Weekday::Wed => "W",
                Weekday::Thu => "T",
                Weekday::Fri => "F",
                Weekday::Sat => "S",
            }
        }
    }

    pub fn short(self, spanish: bool) -> &'static str {
        if spanish {
            match self {
                Weekday::Sun => "dom.",
                Weekday::Mon => "lun.",
                Weekday::Tue => "mar.",
                Weekday::Wed => "mié.",
                Weekday::Thu => "jue.",
                Weekday::Fri => "vie.",
                Weekday::Sat => "sáb.",
            }
        } else {
            match self {
                Weekday::Sun => "Sun",
                Weekday::Mon => "Mon",
                Weekday::Tue => "Tue",
                Weekday::Wed => "Wed",
                Weekday::Thu => "Thu",
                Weekday::Fri => "Fri",
                Weekday::Sat => "Sat",
            }
        }
    }
}

/// Catálogo completo de sonidos (idéntico al selector de macOS Reloj).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SoundId(pub usize);

pub struct SoundDef {
    pub id: &'static str,
    pub es: &'static str,
    pub en: &'static str,
    /// Frecuencias (Hz) de la melodía sintetizada.
    pub notes: &'static [(f32, f32)],
    /// Duración de cada nota (ms).
    pub step_ms: u32,
}

pub const SOUND_NONE_ID: &str = "none";
pub const DEFAULT_SOUND_ID: &str = "radial";

pub const SOUNDS: &[SoundDef] = &[
    SoundDef { id: "radial", es: "Radial (predeterminado)", en: "Radial (Default)", notes: &[(880.0, 0.7), (1174.66, 0.5), (880.0, 0.7), (1318.51, 0.6)], step_ms: 150 },
    SoundDef { id: "alba", es: "Alba", en: "Daybreak", notes: &[(523.25, 0.5), (659.25, 0.6), (783.99, 0.7), (1046.50, 0.8)], step_ms: 210 },
    SoundDef { id: "arbolada", es: "Arbolada", en: "Canopy", notes: &[(587.33, 0.6), (739.99, 0.6), (880.0, 0.6), (1174.66, 0.7)], step_ms: 180 },
    SoundDef { id: "arpegio", es: "Arpegio", en: "Arpeggio", notes: &[(440.0, 0.5), (554.37, 0.6), (659.25, 0.65), (880.0, 0.75)], step_ms: 130 },
    SoundDef { id: "cazatesoros", es: "Cazatesoros", en: "Scavenger", notes: &[(659.25, 0.6), (783.99, 0.6), (987.77, 0.7), (783.99, 0.5)], step_ms: 165 },
    SoundDef { id: "chalet", es: "Chalet", en: "Chalet", notes: &[(493.88, 0.6), (659.25, 0.6), (739.99, 0.7), (987.77, 0.7)], step_ms: 200 },
    SoundDef { id: "cuadruple", es: "Cuádruple", en: "Quad", notes: &[(783.99, 0.7), (783.99, 0.6), (1046.50, 0.7), (1046.50, 0.6)], step_ms: 140 },
    SoundDef { id: "cuento", es: "Cuento", en: "Storytime", notes: &[(523.25, 0.5), (587.33, 0.55), (783.99, 0.65), (659.25, 0.6)], step_ms: 220 },
    SoundDef { id: "desenredo", es: "Desenredo", en: "Unfolding", notes: &[(440.0, 0.5), (523.25, 0.55), (659.25, 0.65), (783.99, 0.7)], step_ms: 195 },
    SoundDef { id: "despegue", es: "Despegue", en: "Departure", notes: &[(392.0, 0.5), (523.25, 0.6), (659.25, 0.7), (1046.50, 0.8)], step_ms: 175 },
    SoundDef { id: "espolvoreo", es: "Espolvoreo", en: "Sprinkle", notes: &[(1046.50, 0.5), (1318.51, 0.5), (1567.98, 0.55), (1318.51, 0.45)], step_ms: 120 },
    SoundDef { id: "gorjeo", es: "Gorjeo", en: "Chirp", notes: &[(1174.66, 0.55), (1396.91, 0.65), (1174.66, 0.55), (1567.98, 0.6)], step_ms: 115 },
    SoundDef { id: "inclinacion", es: "Inclinación", en: "Tilt", notes: &[(622.25, 0.6), (783.99, 0.65), (932.33, 0.7), (622.25, 0.5)], step_ms: 170 },
    SoundDef { id: "malteada", es: "Malteada", en: "Milky", notes: &[(554.37, 0.55), (659.25, 0.6), (830.61, 0.65), (659.25, 0.55)], step_ms: 185 },
    SoundDef { id: "mercurio", es: "Mercurio", en: "Mercury", notes: &[(698.46, 0.6), (880.0, 0.65), (1046.50, 0.7), (1396.91, 0.65)], step_ms: 155 },
    SoundDef { id: "pasos", es: "Pasos", en: "Steps", notes: &[(440.0, 0.55), (493.88, 0.6), (554.37, 0.65), (659.25, 0.7)], step_ms: 160 },
    SoundDef { id: "picoteo", es: "Picoteo", en: "Dollop", notes: &[(739.99, 0.6), (987.77, 0.6), (739.99, 0.6), (1174.66, 0.65)], step_ms: 135 },
    SoundDef { id: "reflejo", es: "Reflejo", en: "Reflection", notes: &[(659.25, 0.6), (880.0, 0.7), (987.77, 0.6), (1318.51, 0.7)], step_ms: 190 },
    SoundDef { id: "refugio", es: "Refugio", en: "Shelter", notes: &[(392.0, 0.55), (493.88, 0.6), (587.33, 0.65), (783.99, 0.7)], step_ms: 215 },
    SoundDef { id: "semillero", es: "Semillero", en: "Seedling", notes: &[(587.33, 0.55), (783.99, 0.65), (880.0, 0.7), (1174.66, 0.65)], step_ms: 175 },
    SoundDef { id: "tetera", es: "Tetera", en: "Kettle", notes: &[(987.77, 0.6), (1174.66, 0.65), (1318.51, 0.7), (987.77, 0.55)], step_ms: 145 },
    SoundDef { id: "titulares", es: "Titulares", en: "Breaking", notes: &[(880.0, 0.75), (880.0, 0.75), (1174.66, 0.8), (880.0, 0.7)], step_ms: 125 },
    SoundDef { id: "travesia", es: "Travesía", en: "Journey", notes: &[(466.16, 0.55), (587.33, 0.6), (698.46, 0.65), (932.33, 0.7)], step_ms: 210 },
    SoundDef { id: "valle", es: "Valle", en: "Valley", notes: &[(440.0, 0.55), (587.33, 0.6), (739.99, 0.65), (880.0, 0.7)], step_ms: 225 },
    SoundDef { id: "via_lactea", es: "Vía Láctea", en: "Milky Way", notes: &[(659.25, 0.5), (783.99, 0.55), (1046.50, 0.65), (1318.51, 0.7)], step_ms: 190 },
    SoundDef { id: SOUND_NONE_ID, es: "Ninguno", en: "None", notes: &[], step_ms: 0 },
];

pub fn sound_label(id: &str, spanish: bool) -> &'static str {
    let def = SOUNDS.iter().find(|s| s.id == id).unwrap_or(&SOUNDS[0]);
    if spanish { def.es } else { def.en }
}

pub fn sound_short_label(id: &str, spanish: bool) -> String {
    let full = sound_label(id, spanish);
    full.split(" (").next().unwrap_or(full).to_string()
}

pub fn sound_index(id: &str) -> usize {
    SOUNDS.iter().position(|s| s.id == id).unwrap_or(0)
}

pub const SNOOZE_OPTIONS_MIN: &[u32] = &[1, 5, 9, 10, 15];

/// Alarma persistente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alarm {
    pub id: u64,
    /// Hora en formato 24h (0..=23).
    pub hour: u8,
    /// Minuto (0..=59).
    pub minute: u8,
    pub enabled: bool,
    pub label: String,
    pub repeat: Vec<Weekday>,
    pub sound: String,
    pub snooze: bool,
    #[serde(default = "default_snooze_min")]
    pub snooze_minutes: u32,
}

fn default_snooze_min() -> u32 {
    9
}

impl Alarm {
    pub fn should_ring_at(&self, hour: u8, minute: u8, dow: Weekday) -> bool {
        self.enabled
            && self.hour == hour
            && self.minute == minute
            && (self.repeat.is_empty() || self.repeat.contains(&dow))
    }

    pub fn repeat_summary(&self, spanish: bool) -> String {
        if self.repeat.is_empty() {
            return String::new();
        }
        let mut days = self.repeat.clone();
        days.sort();
        days.dedup();
        if days.len() == 7 {
            return if spanish { "Todos los días".into() } else { "Every day".into() };
        }
        let weekdays = [Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri];
        if days.as_slice() == weekdays {
            return if spanish { "Días laborables".into() } else { "Weekdays".into() };
        }
        let weekend = [Weekday::Sun, Weekday::Sat];
        if days.as_slice() == weekend {
            return if spanish { "Fines de semana".into() } else { "Weekends".into() };
        }
        // En macOS en español el resumen empieza por lunes y deja domingo al final si está mezclado.
        let ordered: Vec<Weekday> = [
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
            Weekday::Sat,
            Weekday::Sun,
        ]
        .into_iter()
        .filter(|d| days.contains(d))
        .collect();
        let parts: Vec<&str> = ordered.iter().map(|d| d.short(spanish)).collect();
        let joined = match parts.as_slice() {
            [] => String::new(),
            [one] => (*one).to_string(),
            [head @ .., last] => {
                let conj = if spanish { " y " } else { " and " };
                format!("{}{conj}{last}", head.join(", "))
            }
        };
        if spanish {
            format!("Repetir: {joined}")
        } else {
            format!("Repeat: {joined}")
        }
    }
}

/// Vuelta registrada en el cronómetro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lap {
    pub number: usize,
    pub split_ms: u64,
    pub total_ms: u64,
}

/// Estado en memoria del cronómetro.
#[derive(Debug, Default)]
pub struct StopwatchState {
    pub running: bool,
    started_at: Option<Instant>,
    accumulated_ms: u64,
    lap_start_ms: u64,
    /// Vueltas completadas, de la más antigua a la más reciente.
    pub laps: Vec<Lap>,
}

impl StopwatchState {
    pub fn total_ms(&self) -> u64 {
        let extra = self
            .started_at
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);
        self.accumulated_ms.saturating_add(extra)
    }

    pub fn current_lap_ms(&self) -> u64 {
        self.total_ms().saturating_sub(self.lap_start_ms)
    }

    pub fn is_pristine(&self) -> bool {
        !self.running && self.accumulated_ms == 0 && self.laps.is_empty()
    }

    pub fn start(&mut self) {
        if !self.running {
            self.running = true;
            self.started_at = Some(Instant::now());
        }
    }

    pub fn stop(&mut self) {
        if self.running {
            self.accumulated_ms = self.total_ms();
            self.started_at = None;
            self.running = false;
        }
    }

    pub fn lap(&mut self) {
        if !self.running {
            return;
        }
        let total = self.total_ms();
        let split = total.saturating_sub(self.lap_start_ms);
        let number = self.laps.len() + 1;
        self.laps.push(Lap { number, split_ms: split, total_ms: total });
        self.lap_start_ms = total;
    }

    pub fn reset(&mut self) {
        self.running = false;
        self.started_at = None;
        self.accumulated_ms = 0;
        self.lap_start_ms = 0;
        self.laps.clear();
    }

    /// Devuelve `(número_más_rápida, número_más_lenta)` cuando hay al menos 2 vueltas completadas.
    pub fn best_and_worst_laps(&self) -> Option<(usize, usize)> {
        if self.laps.len() < 2 {
            return None;
        }
        let best = self.laps.iter().min_by_key(|l| l.split_ms)?.number;
        let worst = self.laps.iter().max_by_key(|l| l.split_ms)?.number;
        if best == worst {
            None
        } else {
            Some((best, worst))
        }
    }
}

/// Formatea milisegundos del cronómetro como `MM:SS.cc` (o `H:MM:SS.cc` si pasa de una hora).
pub fn format_stopwatch(ms: u64) -> String {
    let cs = (ms / 10) % 100;
    let total_secs = ms / 1000;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = total_secs / 3600;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}.{cs:02}")
    } else {
        format!("{mins:02}:{secs:02}.{cs:02}")
    }
}

/// Preconfiguraciones del botón `+` de Temporizadores (idénticas a macOS Reloj).
pub const TIMER_PRESETS_SECS: &[u64] = &[
    60,
    120,
    180,
    240,
    300,
    600,
    900,
    1200,
    1800,
    2700,
    3600,
    7200,
];

/// Temporizador reciente guardado en disco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentTimer {
    pub duration_secs: u64,
    pub label: String,
    pub sound: String,
}

/// Fase activa dentro de una sesión Pomodoro.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PomodoroPhase {
    Focus,
    ShortBreak,
    LongBreak,
}

impl PomodoroPhase {
    pub fn is_break(self) -> bool {
        !matches!(self, PomodoroPhase::Focus)
    }
}

/// Preferencias persistentes de Pomodoro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PomodoroConfig {
    pub focus_minutes: u32,
    pub short_break_minutes: u32,
    pub long_break_minutes: u32,
    pub cycles_before_long: u32,
    pub auto_advance: bool,
    pub enable_focus_mode: bool,
    pub sound: String,
}

impl Default for PomodoroConfig {
    fn default() -> Self {
        Self {
            focus_minutes: 25,
            short_break_minutes: 5,
            long_break_minutes: 15,
            cycles_before_long: 4,
            auto_advance: true,
            enable_focus_mode: true,
            sound: DEFAULT_SOUND_ID.to_string(),
        }
    }
}

impl PomodoroConfig {
    pub fn classic() -> Self {
        Self::default()
    }

    pub fn deep() -> Self {
        Self {
            focus_minutes: 50,
            short_break_minutes: 10,
            long_break_minutes: 20,
            cycles_before_long: 4,
            ..Self::default()
        }
    }

    pub fn sprint() -> Self {
        Self {
            focus_minutes: 15,
            short_break_minutes: 3,
            long_break_minutes: 10,
            cycles_before_long: 4,
            ..Self::default()
        }
    }

    pub fn duration_secs(&self, phase: PomodoroPhase) -> u64 {
        let mins = match phase {
            PomodoroPhase::Focus => self.focus_minutes.clamp(1, 180),
            PomodoroPhase::ShortBreak => self.short_break_minutes.clamp(1, 60),
            PomodoroPhase::LongBreak => self.long_break_minutes.clamp(1, 90),
        };
        u64::from(mins) * 60
    }
}

/// Estado en curso de un temporizador Pomodoro cíclico.
#[derive(Debug, Clone)]
pub struct PomodoroSession {
    pub config: PomodoroConfig,
    pub phase: PomodoroPhase,
    /// Ciclo actual (`1..=config.cycles_before_long`).
    pub cycle: u32,
}

impl PomodoroSession {
    pub fn new(config: PomodoroConfig) -> Self {
        Self {
            config,
            phase: PomodoroPhase::Focus,
            cycle: 1,
        }
    }

    /// Avanza a la siguiente fase y devuelve `(nueva_fase, duración_s, completó_enfoque)`.
    pub fn advance(&mut self) -> (PomodoroPhase, u64, bool) {
        let total_cycles = self.config.cycles_before_long.clamp(1, 8);
        let (next, completed_focus) = match self.phase {
            PomodoroPhase::Focus => {
                if self.cycle >= total_cycles {
                    (PomodoroPhase::LongBreak, true)
                } else {
                    (PomodoroPhase::ShortBreak, true)
                }
            }
            PomodoroPhase::ShortBreak => {
                self.cycle = (self.cycle + 1).min(total_cycles);
                (PomodoroPhase::Focus, false)
            }
            PomodoroPhase::LongBreak => {
                self.cycle = 1;
                (PomodoroPhase::Focus, false)
            }
        };
        self.phase = next;
        (next, self.config.duration_secs(next), completed_focus)
    }
}

/// Temporizador activo o en pausa.
#[derive(Debug, Clone)]
pub struct ActiveTimer {
    pub id: u64,
    pub duration_secs: u64,
    pub label: String,
    pub sound: String,
    pub running: bool,
    pub pomodoro: Option<PomodoroSession>,
    remaining_ms: u64,
    resumed_at: Option<Instant>,
}

impl ActiveTimer {
    pub fn start_new(id: u64, duration_secs: u64, label: String, sound: String) -> Self {
        Self {
            id,
            duration_secs: duration_secs.max(1),
            label,
            sound,
            running: true,
            pomodoro: None,
            remaining_ms: duration_secs.max(1) * 1000,
            resumed_at: Some(Instant::now()),
        }
    }

    pub fn start_pomodoro(id: u64, config: PomodoroConfig) -> Self {
        let duration_secs = config.duration_secs(PomodoroPhase::Focus);
        let sound = config.sound.clone();
        Self {
            id,
            duration_secs,
            label: String::new(),
            sound,
            running: true,
            pomodoro: Some(PomodoroSession::new(config)),
            remaining_ms: duration_secs * 1000,
            resumed_at: Some(Instant::now()),
        }
    }

    pub fn reset_phase(&mut self, duration_secs: u64, auto_start: bool) {
        self.duration_secs = duration_secs.max(1);
        self.remaining_ms = self.duration_secs * 1000;
        self.running = auto_start;
        self.resumed_at = auto_start.then(Instant::now);
    }

    pub fn is_pomodoro_focus_running(&self) -> bool {
        self.running
            && self
                .pomodoro
                .as_ref()
                .is_some_and(|p| p.phase == PomodoroPhase::Focus && p.config.enable_focus_mode)
    }

    pub fn remaining_ms(&self) -> u64 {
        if !self.running {
            return self.remaining_ms;
        }
        let elapsed = self
            .resumed_at
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);
        self.remaining_ms.saturating_sub(elapsed)
    }

    pub fn progress(&self) -> f64 {
        let total = (self.duration_secs.max(1) * 1000) as f64;
        (self.remaining_ms() as f64 / total).clamp(0.0, 1.0)
    }

    pub fn is_finished(&self) -> bool {
        self.running && self.remaining_ms() == 0
    }

    pub fn pause(&mut self) {
        if self.running {
            self.remaining_ms = self.remaining_ms();
            self.resumed_at = None;
            self.running = false;
        }
    }

    pub fn resume(&mut self) {
        if !self.running && self.remaining_ms > 0 {
            self.running = true;
            self.resumed_at = Some(Instant::now());
        }
    }

    pub fn toggle(&mut self) {
        if self.running {
            self.pause();
        } else {
            self.resume();
        }
    }

    pub fn finish_time_label(&self, clock_24h: bool) -> String {
        let rem_secs = self.remaining_ms().div_ceil(1000) as i64;
        let Ok(now) = glib::DateTime::now_local() else {
            return String::new();
        };
        let target = now.add_seconds(rem_secs as f64).unwrap_or(now);
        format_hm(target.hour() as u8, target.minute() as u8, clock_24h)
    }
}

/// Formatea los segundos restantes de un temporizador en marcha (`01:27`, `14:59`, `1:05:00`).
pub fn format_timer_countdown(remaining_ms: u64) -> String {
    let total_secs = remaining_ms.div_ceil(1000);
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Formatea una duración reciente para la lista lateral (`1:30`, `1:00`, `15:00`, `1:00:00`).
pub fn format_timer_compact(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Subtítulo humano de duración (`1 min y 30 s`, `15 min`, `2 h`).
pub fn format_duration_short(secs: u64, spanish: bool) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(if spanish { format!("{h} h") } else { format!("{h} hr") });
    }
    if m > 0 {
        parts.push(format!("{m} min"));
    }
    if s > 0 || parts.is_empty() {
        parts.push(if spanish { format!("{s} s") } else { format!("{s} sec") });
    }
    match parts.as_slice() {
        [one] => one.clone(),
        [a, b] => {
            let conj = if spanish { " y " } else { ", " };
            format!("{a}{conj}{b}")
        }
        _ => parts.join(", "),
    }
}

/// Descripción larga de duración para menús (`1 minuto y 30 segundos`, `15 minutos`, `1 hora`).
pub fn format_duration_long(secs: u64, spanish: bool) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(if spanish {
            if h == 1 { "1 hora".into() } else { format!("{h} horas") }
        } else if h == 1 {
            "1 hour".into()
        } else {
            format!("{h} hours")
        });
    }
    if m > 0 {
        parts.push(if spanish {
            if m == 1 { "1 minuto".into() } else { format!("{m} minutos") }
        } else if m == 1 {
            "1 minute".into()
        } else {
            format!("{m} minutes")
        });
    }
    if s > 0 || parts.is_empty() {
        parts.push(if spanish {
            if s == 1 { "1 segundo".into() } else { format!("{s} segundos") }
        } else if s == 1 {
            "1 second".into()
        } else {
            format!("{s} seconds")
        });
    }
    match parts.as_slice() {
        [one] => one.clone(),
        [head @ .., last] => {
            let conj = if spanish { " y " } else { " and " };
            format!("{}{conj}{last}", head.join(", "))
        }
        [] => String::new(),
    }
}

/// Formatea `hour:minute` según el formato de 24h o 12h (`10:54 am`, `22:54`).
pub fn format_hm(hour: u8, minute: u8, clock_24h: bool) -> String {
    if clock_24h {
        format!("{hour:02}:{minute:02}")
    } else {
        let (h12, suffix) = to_12h(hour);
        format!("{h12}:{minute:02} {suffix}")
    }
}

pub fn to_12h(hour24: u8) -> (u8, &'static str) {
    let suffix = if hour24 >= 12 { "pm" } else { "am" };
    let h12 = match hour24 % 12 {
        0 => 12,
        n => n,
    };
    (h12, suffix)
}

pub fn from_12h(hour12: u8, pm: bool) -> u8 {
    let h = hour12.clamp(1, 12) % 12;
    if pm { h + 12 } else { h }
}

/// Estado persistente de la aplicación Reloj (`~/.config/malus-de/clock.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockData {
    pub active_tab: Tab,
    pub stopwatch_style: StopwatchStyle,
    pub cities: Vec<WorldCity>,
    pub alarms: Vec<Alarm>,
    pub recent_timers: Vec<RecentTimer>,
    pub last_timer_secs: u64,
    pub last_timer_sound: String,
    pub last_alarm_sound: String,
    pub pomodoro: PomodoroConfig,
    pub pomodoro_day: i64,
    pub pomodoro_completed_today: u32,
    pub next_id: u64,
}

impl Default for ClockData {
    fn default() -> Self {
        Self {
            active_tab: Tab::WorldClock,
            stopwatch_style: StopwatchStyle::Digital,
            cities: Vec::new(),
            alarms: Vec::new(),
            recent_timers: Vec::new(),
            last_timer_secs: 15 * 60,
            last_timer_sound: DEFAULT_SOUND_ID.to_string(),
            last_alarm_sound: DEFAULT_SOUND_ID.to_string(),
            pomodoro: PomodoroConfig::default(),
            pomodoro_day: 0,
            pomodoro_completed_today: 0,
            next_id: 1,
        }
    }
}

impl ClockData {
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        id
    }

    pub fn push_recent_timer(&mut self, duration_secs: u64, label: String, sound: String) {
        self.recent_timers.retain(|r| r.duration_secs != duration_secs || r.label != label);
        self.recent_timers.insert(0, RecentTimer { duration_secs, label, sound });
        self.recent_timers.truncate(12);
    }

    pub fn record_pomodoro_completed(&mut self, today_day: i64) -> u32 {
        if self.pomodoro_day != today_day {
            self.pomodoro_day = today_day;
            self.pomodoro_completed_today = 0;
        }
        self.pomodoro_completed_today += 1;
        self.pomodoro_completed_today
    }

    pub fn pomodoros_today(&self, today_day: i64) -> u32 {
        if self.pomodoro_day == today_day {
            self.pomodoro_completed_today
        } else {
            0
        }
    }
}

/// Retardo mínimo antes de que una alarma vuelva a sonar en el mismo minuto.
pub fn duration_until_next_tick() -> Duration {
    Duration::from_millis(16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alarm_repeat_summary_matches_macos_spanish() {
        let mut alarm = Alarm {
            id: 1,
            hour: 6,
            minute: 0,
            enabled: true,
            label: "Despertar".into(),
            repeat: vec![
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
                Weekday::Sat,
            ],
            sound: "semillero".into(),
            snooze: true,
            snooze_minutes: 9,
        };
        assert_eq!(alarm.repeat_summary(true), "Repetir: lun., mar., mié., jue., vie. y sáb.");
        alarm.repeat = Weekday::ALL.to_vec();
        assert_eq!(alarm.repeat_summary(true), "Todos los días");
    }

    #[test]
    fn stopwatch_formats_and_marks_best_and_worst() {
        assert_eq!(format_stopwatch(0), "00:00.00");
        assert_eq!(format_stopwatch(16_150), "00:16.15");
        let mut sw = StopwatchState::default();
        sw.laps.push(Lap { number: 1, split_ms: 6810, total_ms: 6810 });
        sw.laps.push(Lap { number: 2, split_ms: 7480, total_ms: 14290 });
        assert_eq!(sw.best_and_worst_laps(), Some((1, 2)));
    }

    #[test]
    fn duration_formatting_matches_spanish_presets() {
        assert_eq!(format_duration_short(90, true), "1 min y 30 s");
        assert_eq!(format_duration_long(90, true), "1 minuto y 30 segundos");
        assert_eq!(format_duration_long(60, true), "1 minuto");
        assert_eq!(format_duration_long(3600, true), "1 hora");
        assert_eq!(format_timer_compact(90), "1:30");
        assert_eq!(format_timer_countdown(86_100), "01:27");
    }

    #[test]
    fn twelve_hour_roundtrip() {
        for h in 0..24u8 {
            let (h12, suf) = to_12h(h);
            assert_eq!(from_12h(h12, suf == "pm"), h);
        }
    }

    #[test]
    fn pomodoro_cycles_through_focus_short_and_long_breaks() {
        let cfg = PomodoroConfig { cycles_before_long: 2, ..PomodoroConfig::default() };
        let mut p = PomodoroSession::new(cfg);
        assert_eq!((p.phase, p.cycle), (PomodoroPhase::Focus, 1));
        assert_eq!(p.advance(), (PomodoroPhase::ShortBreak, 300, true));
        assert_eq!(p.advance(), (PomodoroPhase::Focus, 1500, false));
        assert_eq!(p.cycle, 2);
        assert_eq!(p.advance(), (PomodoroPhase::LongBreak, 900, true));
        assert_eq!(p.advance(), (PomodoroPhase::Focus, 1500, false));
        assert_eq!(p.cycle, 1);
    }
}

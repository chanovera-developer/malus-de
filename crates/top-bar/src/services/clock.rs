//! Temporizador, cronómetro y alarma: uno de cada, compartidos por el Centro de Control y la barra
//! de menús. Van con la hora del sistema, así que lo que dure una suspensión también cuenta.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use malus_de_common::i18n::t;
use serde::{Deserialize, Serialize};

/// La alarma se guarda en `~/.config/malus-de/alarm.toml`: sigue puesta al reiniciar la sesión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alarm {
    pub enabled: bool,
    pub hour: u8,
    pub minute: u8,
}

impl Default for Alarm {
    fn default() -> Self {
        Self { enabled: false, hour: 7, minute: 0 }
    }
}

impl Alarm {
    fn path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/alarm.toml")
    }

    fn load() -> Self {
        let mut alarm: Self = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|raw| toml::from_str(&raw).ok())
            .unwrap_or_default();
        alarm.hour %= 24;
        alarm.minute %= 60;
        alarm
    }

    fn save(self) {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let saved = toml::to_string_pretty(&self)
            .map_err(std::io::Error::other)
            .and_then(|raw| std::fs::write(path, raw));
        if let Err(err) = saved {
            tracing::warn!("No se pudo guardar la alarma: {err}");
        }
    }

    pub fn label(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    fn minute_of_day(self) -> i32 {
        i32::from(self.hour) * 60 + i32::from(self.minute)
    }

    /// Si toca sonar al pasar del minuto del día `before` al `now` (también cruzando medianoche).
    fn is_due(self, before: i32, now: i32) -> bool {
        let ahead = |minute: i32| (minute - before).rem_euclid(24 * 60);
        self.enabled && (1..=ahead(now)).contains(&ahead(self.minute_of_day()))
    }
}

/// Cronómetro: lo acumulado hasta la última pausa y desde cuándo corre.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Stopwatch {
    before: Duration,
    since: Option<SystemTime>,
}

impl Stopwatch {
    fn elapsed(self, now: SystemTime) -> Duration {
        self.before + self.since.and_then(|s| now.duration_since(s).ok()).unwrap_or_default()
    }

    fn toggle(&mut self, now: SystemTime) {
        self.before = self.elapsed(now);
        self.since = if self.since.is_some() { None } else { Some(now) };
    }
}

thread_local! {
    static TIMER_END: Cell<Option<SystemTime>> = const { Cell::new(None) };
    static STOPWATCH: Cell<Stopwatch> = const { Cell::new(Stopwatch { before: Duration::ZERO, since: None }) };
    static ALARM: Cell<Option<Alarm>> = const { Cell::new(None) };
    static LAST_MINUTE: Cell<i32> = const { Cell::new(0) };
    static TICKING: Cell<bool> = const { Cell::new(false) };
    static LISTENERS: RefCell<Vec<Rc<dyn Fn() -> bool>>> = const { RefCell::new(Vec::new()) };
}

/// Llama a `f` ahora, con cada cambio y una vez por segundo mientras algo esté en marcha. Deja de
/// llamarla cuando devuelve `false`.
pub fn on_change(f: impl Fn() -> bool + 'static) {
    if f() {
        LISTENERS.with_borrow_mut(|l| l.push(Rc::new(f)));
    }
    ensure_ticking();
}

fn notify() {
    let current = LISTENERS.with_borrow(Clone::clone);
    for f in current {
        if !f() {
            LISTENERS.with_borrow_mut(|l| l.retain(|other| !Rc::ptr_eq(other, &f)));
        }
    }
}

fn local_minute() -> i32 {
    glib::DateTime::now_local().map_or(0, |d| d.hour() * 60 + d.minute())
}

fn is_busy() -> bool {
    TIMER_END.get().is_some() || STOPWATCH.get().since.is_some() || alarm().enabled
}

fn ensure_ticking() {
    if !is_busy() || TICKING.replace(true) {
        return;
    }
    LAST_MINUTE.set(local_minute());
    glib::timeout_add_seconds_local(1, || {
        tick();
        let busy = is_busy();
        TICKING.set(busy);
        if busy { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
    });
}

fn tick() {
    if TIMER_END.get().is_some() && timer_left().is_none() {
        TIMER_END.set(None);
        ring(t("tray.timer_finished"));
    }
    let now = local_minute();
    let before = LAST_MINUTE.replace(now);
    let mut own = alarm();
    if own.is_due(before, now) {
        // Suena una vez, como una alarma sin días de repetición.
        ring(&format!("{} {}", t("control_center.alarm_ringing"), own.label()));
        own.enabled = false;
        own.save();
        ALARM.set(Some(own));
    }
    // Con solo la alarma puesta no cambia nada en pantalla de un segundo a otro.
    if TIMER_END.get().is_some() || STOPWATCH.get().since.is_some() || before != now || !is_busy() {
        notify();
    }
}

fn ring(text: &str) {
    let sent = std::process::Command::new("notify-send")
        .args(["--app-name", t("control_center.clock_app"), "--icon", "alarm-symbolic"])
        .args(["--urgency", "critical", "--", text])
        .spawn();
    match sent {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(err) => tracing::warn!("No se pudo avisar de «{text}»: {err}"),
    }
    malus_de_common::alert_sound::play(&malus_de_common::config::SoundConfig::load());
}

/// Segundos que le quedan al temporizador; `None` si no está puesto.
pub fn timer_left() -> Option<u64> {
    let left = TIMER_END.get()?.duration_since(SystemTime::now()).ok()?;
    let secs = left.as_secs() + u64::from(left.subsec_millis() > 0);
    (secs > 0).then_some(secs)
}

pub fn start_timer(secs: u64) {
    TIMER_END.set(Some(SystemTime::now() + Duration::from_secs(secs)));
    ensure_ticking();
    notify();
}

pub fn stop_timer() {
    TIMER_END.set(None);
    notify();
}

pub fn stopwatch_elapsed() -> Duration {
    STOPWATCH.get().elapsed(SystemTime::now())
}

pub fn stopwatch_running() -> bool {
    STOPWATCH.get().since.is_some()
}

pub fn toggle_stopwatch() {
    let mut watch = STOPWATCH.get();
    watch.toggle(SystemTime::now());
    STOPWATCH.set(watch);
    ensure_ticking();
    notify();
}

pub fn reset_stopwatch() {
    STOPWATCH.set(Stopwatch::default());
    notify();
}

pub fn alarm() -> Alarm {
    ALARM.get().unwrap_or_else(|| {
        let alarm = Alarm::load();
        ALARM.set(Some(alarm));
        alarm
    })
}

pub fn set_alarm(alarm: Alarm) {
    ALARM.set(Some(alarm));
    alarm.save();
    ensure_ticking();
    notify();
}

/// «4:05», o «1:04:05» a partir de una hora.
pub fn format_secs(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_like_a_clock() {
        assert_eq!(format_secs(5), "0:05");
        assert_eq!(format_secs(605), "10:05");
        assert_eq!(format_secs(3845), "1:04:05");
    }

    #[test]
    fn the_alarm_rings_once_even_if_the_minute_was_skipped() {
        let alarm = Alarm { enabled: true, hour: 7, minute: 30 };
        let at = |h: i32, m: i32| h * 60 + m;
        assert!(alarm.is_due(at(7, 29), at(7, 30)));
        assert!(!alarm.is_due(at(7, 30), at(7, 30)));
        assert!(!alarm.is_due(at(7, 30), at(7, 31)));
        assert!(!alarm.is_due(at(7, 28), at(7, 29)));
        // El equipo estuvo suspendido a esa hora.
        assert!(alarm.is_due(at(6, 0), at(9, 0)));
        let midnight = Alarm { hour: 0, minute: 5, ..alarm };
        assert!(midnight.is_due(at(23, 59), at(0, 10)));
        assert!(!midnight.is_due(at(23, 50), at(23, 59)));
        assert!(!Alarm { enabled: false, ..alarm }.is_due(at(7, 29), at(7, 30)));
    }

    #[test]
    fn the_stopwatch_keeps_its_time_across_pauses() {
        let t0 = SystemTime::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut watch = Stopwatch::default();
        watch.toggle(at(0));
        assert_eq!(watch.elapsed(at(10)), Duration::from_secs(10));
        watch.toggle(at(10));
        assert_eq!(watch.elapsed(at(60)), Duration::from_secs(10));
        watch.toggle(at(60));
        assert_eq!(watch.elapsed(at(65)), Duration::from_secs(15));
    }
}

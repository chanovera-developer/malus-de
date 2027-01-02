//! Una lectura para todas las barras y el Centro de Control, incluso con el icono oculto.
mod alerts;
mod apps;
mod policy;

use malus_de_common::battery::{self, charging, history, settings::BatterySettingsConfig, Battery};
use malus_de_common::usage::Moment;
use std::sync::mpsc;
use std::cell::RefCell;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub used_pct: u32,
    pub screen_minutes: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub battery: Option<Battery>,
    pub usage: Option<Usage>,
    pub charge: charging::Status,
    pub apps: Vec<(String, u64)>,
}

thread_local! {
    static OVERRIDE: RefCell<Option<mpsc::SyncSender<()>>> = const { RefCell::new(None) };
    static LATEST: RefCell<Reading> = RefCell::default();
}

pub fn charge_now() {
    OVERRIDE.with_borrow(|sender| {
        if let Some(sender) = sender { let _ = sender.try_send(()); }
    });
}

pub fn latest() -> Reading {
    LATEST.with_borrow(Clone::clone)
}

struct Screen {
    locked: bool,
    off: bool,
    since: Instant,
    active: Duration,
}

impl Screen {
    fn advance(&mut self, now: Instant) {
        // CLOCK_MONOTONIC en Linux excluye el tiempo en suspensión.
        if !self.locked && !self.off {
            self.active += now.saturating_duration_since(self.since);
        }
        self.since = now;
    }

    fn take_minutes(&mut self, now: Instant) -> f64 {
        self.advance(now);
        std::mem::take(&mut self.active).as_secs_f64() / 60.0
    }
}

static SCREEN: LazyLock<Mutex<Screen>> = LazyLock::new(|| Mutex::new(Screen {
    locked: false,
    off: false,
    since: Instant::now(),
    active: Duration::ZERO,
}));

pub fn set_locked(locked: bool) {
    let mut screen = SCREEN.lock().unwrap();
    screen.advance(Instant::now());
    screen.locked = locked;
}

pub fn set_displays_off(off: bool) {
    let mut screen = SCREEN.lock().unwrap();
    screen.advance(Instant::now());
    screen.off = off;
}

fn usage(samples: &[history::Sample], now: i64) -> Option<Usage> {
    let start = now - 86400;
    let recent = &samples[samples.partition_point(|s| s.ts_secs < start)..];
    if recent.len() < 2 {
        return None;
    }
    let minutes: f64 = recent.iter().map(|s| s.screen_on_mins).sum();
    Some(Usage {
        used_pct: history::used(samples, start, now + 1),
        screen_minutes: minutes.round() as u32,
    })
}

pub fn start(on_change: impl Fn() + 'static) {
    let (tx, rx) = async_channel::bounded::<Reading>(1);
    glib::spawn_future_local(async move {
        while let Ok(next) = rx.recv().await {
            if LATEST.replace(next.clone()) != next {
                on_change();
            }
        }
    });

    let (now_tx, now_rx) = mpsc::sync_channel(1);
    OVERRIDE.replace(Some(now_tx));
    std::thread::spawn(move || {
        let mut alerts = alerts::Alerts::default();
        let mut energy = policy::Policy::default();
        let mut meter = apps::Meter::default();
        let mut ranking = Vec::new();
        let mut skip = false;
        let mut departure = None;
        let mut last_sample = None;
        let mut recorder = history::Recorder::default();
        let mut summary = None;
        loop {
            let battery = battery::read();
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
            if last_sample.is_none_or(|ts| !(0..60).contains(&(now - ts))) {
                ranking = meter.tick(battery.as_ref(), now);
                let elapsed = SCREEN.lock().unwrap().take_minutes(Instant::now());
                if let Some(pack) = &battery {
                    let sample = history::Sample {
                        ts_secs: now,
                        level_pct: pack.level,
                        charging: pack.charging(),
                        plugged: Some(pack.plugged),
                        screen_on_mins: if last_sample.is_some() { elapsed } else { 0.0 },
                    };
                    summary = match recorder.record(sample) {
                        Ok(samples) => {
                            let start = samples.partition_point(|s| s.ts_secs < now - 10 * 86400);
                            departure = charging::routine(&samples[start..]);
                            usage(samples, now)
                        }
                        Err(err) => {
                            tracing::warn!("Historial de batería: {err}");
                            None
                        }
                    };
                    last_sample = Some(now);
                } else {
                    last_sample = None;
                    departure = None;
                    summary = None;
                }
            }
            let cfg = BatterySettingsConfig::load();
            energy.update(&cfg, battery.as_ref());
            let charge = if let Some(pack) = &battery {
                alerts.check(pack, cfg.low_battery_alerts);
                skip &= pack.plugged;
                charging::update(pack, &cfg, departure, Moment::at(now).minute, skip)
            } else {
                charging::Status::Off
            };
            let reading = Reading { battery, usage: summary.clone(), apps: ranking.clone(), charge };
            if tx.send_blocking(reading).is_err() { break; }
            match now_rx.recv_timeout(Duration::from_secs(15)) {
                Ok(()) => skip = true,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_screen_minutes_exclude_lock_and_display_off_even_when_overlapping() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut screen = Screen { locked: false, off: false, since: start, active: Duration::ZERO };
        screen.advance(at(15));
        screen.locked = true;
        screen.advance(at(20));
        screen.off = true;
        screen.advance(at(35));
        screen.locked = false;
        screen.advance(at(45));
        screen.off = false;
        assert_eq!(screen.take_minutes(at(60)), 0.5);
        assert_eq!(screen.take_minutes(at(60)), 0.0);
    }

    #[test]
    fn battery_usage_requires_a_second_reading_and_expires_old_screen_time() {
        let sample = |ts_secs, level_pct, screen_on_mins| history::Sample {
            ts_secs, level_pct, screen_on_mins, charging: false, plugged: Some(false),
        };
        let samples = [sample(100, 80, 5.0), sample(90000, 57, 0.0), sample(90060, 56, 1.0)];
        assert_eq!(usage(&samples[..2], 90060), None);
        assert_eq!(usage(&samples, 90060), Some(Usage { used_pct: 1, screen_minutes: 1 }));
    }

    #[test]
    #[ignore = "Requiere GTK, batería física y el indicador habilitado"]
    fn battery_menu_hardware_smoke() {
        use crate::ui::{bar_registry, menubar_extras};
        use gtk4::prelude::*;

        libadwaita::init().unwrap();
        crate::load_css();
        let button = menubar_extras::create_menubar_extra_widgets().battery;
        assert!(!button.is_visible());
        let pack = battery::read().expect("batería del equipo");
        let pct = format!("{}%", pack.level);
        if let Some(path) = &pack.path {
            println!("UPower 80%: {}", charging::supported(path));
        }
        LATEST.replace(Reading { battery: Some(pack), ..Default::default() });
        bar_registry::call(bar_registry::Hook::Battery);
        assert!(button.is_visible());
        let tooltip = button.tooltip_text().unwrap();
        println!("{tooltip}");
        assert!(tooltip.contains(&pct));
        let window = gtk4::Window::builder().child(&button).build();
        window.present();
        button.popup();
        assert!(button.popover().unwrap().is_visible());
        button.popdown();
        let mut mock = latest();
        let pack = mock.battery.as_mut().unwrap();
        pack.plugged = true;
        pack.status = "Not charging".into();
        pack.level = 80;
        pack.watts = None;
        pack.minutes = None;
        mock.charge = charging::Status::Holding(360);
        mock.apps = vec![("Malus".to_string(), 120_000)];
        mock.usage = Some(Usage { used_pct: 17, screen_minutes: 135 });
        LATEST.replace(mock);
        bar_registry::call(bar_registry::Hook::Battery);
        button.popup();
        let popover = button.popover().unwrap();
        assert!(popover.is_visible());
        fn has_label(widget: &gtk4::Widget, text: &str) -> bool {
            if let Some(label) = widget.downcast_ref::<gtk4::Label>() {
                return label.label().contains(text) && label.is_visible();
            }
            let mut child = widget.first_child();
            while let Some(node) = child {
                if has_label(&node, text) { return true; }
                child = node.next_sibling();
            }
            false
        }
        for text in ["06:00", "0.12 Wh", "17%", "2 h 15 min"] {
            assert!(has_label(popover.upcast_ref(), text), "{text}");
        }
        button.popdown();
        LATEST.replace(Reading::default());
        bar_registry::call(bar_registry::Hook::Battery);
        assert!(!button.is_visible());
        window.close();
    }
}

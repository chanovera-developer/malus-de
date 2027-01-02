//! Recarga adaptativa mediante UPower. No pedir autorización interactiva en segundo plano.
use super::{history::Sample, settings::BatterySettingsConfig, Battery};
use crate::usage::Moment;
use std::{collections::BTreeMap, fs, path::Path};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedObjectPath;

const SERVICE: &str = "org.freedesktop.UPower";
const LEAD: u16 = 120;

/// Una desconexión tras al menos dos horas enchufado, por fecha local. Un hueco
/// de suspensión entre la última lectura con corriente y la primera sin ella
/// no permite conocer la hora de desconexión.
pub fn routine(samples: &[Sample]) -> Option<u16> {
    let mut days = BTreeMap::new();
    let mut since = None;
    let mut last = 0;
    for s in samples {
        if s.plugged == Some(true) {
            if s.ts_secs - last > 12 * 3600 { since = None; }
            since.get_or_insert(s.ts_secs);
            last = s.ts_secs;
        } else if let Some(start) = since.take() {
            if s.plugged == Some(false) && last - start >= 7200 && (1..=600).contains(&(s.ts_secs - last)) {
                let when = Moment::at(s.ts_secs);
                days.entry(when.key()).or_insert(when.minute);
            }
        }
    }
    typical_time(&days.values().copied().collect::<Vec<_>>())
}

/// Mediana en una ventana circular de ±60 minutos. Exigir tres días y mayoría.
fn typical_time(times: &[u16]) -> Option<u16> {
    let mut best = Vec::new();
    for &base in times {
        let group: Vec<_> = times.iter().map(|&minute| {
            let diff = (i32::from(minute) - i32::from(base) + 720).rem_euclid(1440) - 720;
            i32::from(base) + diff
        }).filter(|&v| (v - i32::from(base)).abs() <= 60).collect();
        if group.len() > best.len() {
            best = group;
        }
    }
    if best.len() < 3 || best.len() * 2 <= times.len() {
        return None;
    }
    best.sort_unstable();
    Some(best[best.len() / 2].rem_euclid(1440) as u16)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Off,
    Learning,
    Scheduled(u16),
    Holding(u16),
    Override,
    Unavailable,
    Failed,
}

impl Status {
    pub fn text(self) -> String {
        use crate::i18n::{t, tf};
        let time = |m: u16| format!("{:02}:{:02}", m / 60, m % 60);
        match self {
            Self::Off => String::new(),
            Self::Learning => t("settings_battery.learning").into(),
            Self::Scheduled(m) => tf("settings_battery.planned", &[("time", &time(m))]),
            Self::Holding(m) => tf("settings_battery.holding", &[("time", &time(m))]),
            Self::Override => t("settings_battery.override").into(),
            Self::Unavailable => t("settings_battery.unavailable").into(),
            Self::Failed => t("settings_battery.charge_failed").into(),
        }
    }
}

fn schedule(cfg: &BatterySettingsConfig, departure: Option<u16>, now: u16, plugged: bool, skip: bool) -> Status {
    if !cfg.optimized_charging || cfg.charge_limit_pct != 100 {
        return Status::Off;
    }
    if skip && plugged {
        return Status::Override;
    }
    let Some(time) = departure else { return Status::Learning };
    let left = (time + 1440 - now) % 1440;
    if plugged && (LEAD + 1..=720).contains(&left) {
        Status::Holding((time + 1440 - LEAD) % 1440)
    } else {
        Status::Scheduled(time)
    }
}

/// Usar el dispositivo físico, nunca el DisplayDevice agregado ni otra batería.
fn device(path: &Path) -> Option<Proxy<'static>> {
    let native = path.file_name()?.to_str()?;
    let bus = Connection::system().ok()?;
    let service = Proxy::new(&bus, SERVICE, "/org/freedesktop/UPower", SERVICE).ok()?;
    let devices: Vec<OwnedObjectPath> = service.call("EnumerateDevices", &()).ok()?;
    devices.into_iter().find_map(|id| {
        let dev = Proxy::new(&bus, SERVICE, id, "org.freedesktop.UPower.Device").ok()?;
        let name = dev.get_property::<String>("NativePath").ok()?;
        (name == native && dev.get_property::<u32>("Type").ok()? == 2
            && dev.get_property::<bool>("ChargeThresholdSupported").ok()?
            && dev.get_property::<u32>("ChargeEndThreshold").ok()? == 80).then_some(dev)
    })
}

pub fn supported(path: &Path) -> bool {
    device(path).is_some()
}

fn threshold(path: &Path) -> Option<u8> {
    fs::read_to_string(path.join("charge_control_end_threshold")).ok()?.trim().parse().ok()
}

fn set_limit(dev: &Proxy<'_>, path: &Path, enabled: bool) -> bool {
    let set: zbus::Result<()> = dev.call("EnableChargeThreshold", &(enabled,));
    set.is_ok() && threshold(path) == Some(if enabled { 80 } else { 100 })
}

fn name(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()
}

pub fn managed(path: &Path) -> bool {
    let Some(root) = crate::housekeeping::state_dir() else { return false };
    fs::read_to_string(root.join("charge-hold")).is_ok_and(|s| Some(s.as_str()) == name(path))
}

/// Al reiniciar el shell se recupera la propiedad del límite. No quitar un límite
/// configurado por otra herramienta o por el usuario.
pub fn update(pack: &Battery, cfg: &BatterySettingsConfig, departure: Option<u16>, now: u16, skip: bool) -> Status {
    let plan = schedule(cfg, departure, now, pack.plugged, skip);
    let Some(path) = pack.path.as_deref() else { return Status::Unavailable };
    let Some(root) = crate::housekeeping::state_dir() else { return Status::Unavailable };
    apply(plan, path, &root.join("charge-hold"), cfg.charge_limit_pct, |want| {
        let dev = device(path)?;
        if want && dev.get_property::<bool>("ChargeThresholdEnabled").ok()? {
            return None;
        }
        Some(set_limit(&dev, path, want))
    })
}

fn apply(plan: Status, path: &Path, marker: &Path, limit: u8,
    change: impl FnOnce(bool) -> Option<bool>) -> Status {
    let Some(id) = name(path) else { return Status::Unavailable };
    let owned = fs::read_to_string(marker).is_ok_and(|s| s == id);
    let want = matches!(plan, Status::Holding(_));
    if !owned && !want {
        return plan;
    }
    let Some(current) = threshold(path) else { return Status::Unavailable };
    if owned && (limit != 100 || current != 80) {
        // El usuario ha sustituido el límite temporal por uno manual.
        let _ = fs::remove_file(marker);
        return Status::Off;
    }
    if owned == want {
        return plan;
    }
    if want && current != 100 {
        return Status::Off;
    }
    if want && crate::config::write_file_atomic_if_changed(marker, id).is_err() {
        return Status::Failed;
    }
    let result = change(want);
    // Si el controlador aplicó el límite a pesar del error, conservar la marca para
    // poder retirarlo. Un fallo al reanudar se vuelve a intentar en el próximo ciclo.
    if threshold(path).is_some_and(|value| value != 80) {
        let _ = fs::remove_file(marker);
    }
    match result {
        Some(true) => plan,
        Some(false) => Status::Failed,
        None => Status::Unavailable,
    }
}

/// Aplicar un cambio explícito en Ajustes. Los límites intermedios conservan
/// el mecanismo manual del controlador.
pub fn manual_limit(path: &Path, limit: u8) -> bool {
    let Some(dev) = device(path) else { return false };
    if limit != 80 && dev.get_property::<bool>("ChargeThresholdEnabled").unwrap_or(false)
        && !set_limit(&dev, path, false) {
        return false;
    }
    (limit == 80 && set_limit(&dev, path, true)) || (limit == 100 && threshold(path) == Some(100))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_a_consistent_routine_even_around_midnight() {
        assert_eq!(typical_time(&[450, 460]), None);
        assert_eq!(typical_time(&[450, 460, 470, 900]), Some(460));
        assert_eq!(typical_time(&[1435, 2, 12]), Some(2));
        assert_eq!(typical_time(&[450, 700, 1300]), None);
    }

    #[test]
    fn battery_routine_requires_observed_unplugs_on_distinct_days() {
        let mut samples = Vec::new();
        for day in 0..3 {
            for (offset, plugged) in [(0, true), (7500, true), (7560, false)] {
                samples.push(Sample {
                    ts_secs: day * 86400 + offset, plugged: Some(plugged),
                    level_pct: 90, charging: false, screen_on_mins: 0.0,
                });
            }
        }
        assert_eq!(routine(&samples), Some(Moment::at(7560).minute));
        samples.last_mut().unwrap().ts_secs += 7200;
        assert_eq!(routine(&samples), None);
    }

    #[test]
    fn manual_limit_unplug_and_override_take_precedence() {
        let mut cfg = BatterySettingsConfig::default();
        assert_eq!(schedule(&cfg, None, 60, true, false), Status::Learning);
        assert_eq!(schedule(&cfg, Some(480), 1380, true, false), Status::Holding(360));
        assert_eq!(schedule(&cfg, Some(480), 360, true, false), Status::Scheduled(480));
        assert_eq!(schedule(&cfg, Some(480), 60, false, false), Status::Scheduled(480));
        assert_eq!(schedule(&cfg, Some(480), 60, true, true), Status::Override);
        cfg.charge_limit_pct = 90;
        assert_eq!(schedule(&cfg, Some(480), 60, true, false), Status::Off);
        cfg.charge_limit_pct = 100;
        cfg.optimized_charging = false;
        assert_eq!(schedule(&cfg, Some(480), 60, true, false), Status::Off);
    }

    #[test]
    fn battery_hold_only_restores_a_limit_set_by_malus() {
        let dir = std::env::temp_dir().join(format!("malus-charge-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let node = dir.join("charge_control_end_threshold");
        let marker = dir.join("charge-hold");
        let set = |hold| {
            fs::write(&node, if hold { "80" } else { "100" }).unwrap();
            Some(true)
        };
        let plan = Status::Holding(360);
        fs::write(&node, "90").unwrap();
        assert_eq!(apply(plan, &dir, &marker, 100, |_| panic!()), Status::Off);
        fs::write(&node, "100").unwrap();
        assert_eq!(apply(plan, &dir, &marker, 100, |_| None), Status::Unavailable);
        assert!(!marker.exists());
        assert_eq!(apply(plan, &dir, &marker, 100, set), plan);
        assert_eq!(threshold(&dir), Some(80));
        assert_eq!(apply(plan, &dir, &marker, 100, |_| panic!()), plan);
        assert_eq!(apply(Status::Off, &dir, &marker, 100, |_| Some(false)), Status::Failed);
        assert!(marker.exists());
        assert_eq!(apply(Status::Override, &dir, &marker, 100, set), Status::Override);
        assert_eq!(threshold(&dir), Some(100));
        assert!(!marker.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}

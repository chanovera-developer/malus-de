//! Telemetría de la batería del equipo. Las consultas de hardware son bloqueantes.

use std::fs;
use std::path::{Path, PathBuf};

pub mod history;
pub mod settings;
pub mod wake;
pub mod impact;
#[cfg(feature = "dbus")]
pub mod charging;

#[derive(Debug, Clone, PartialEq)]
pub struct Battery {
    pub path: Option<PathBuf>,
    pub level: u8,
    pub status: String,
    pub plugged: bool,
    /// Potencia que entra o sale de la batería, no consumo total del adaptador.
    pub watts: Option<f64>,
    /// Hasta completar la carga o agotar la batería, según el estado.
    pub minutes: Option<u32>,
}

impl Battery {
    pub fn charging(&self) -> bool {
        self.status == "Charging"
    }
}

fn field(dir: &Path, name: &str) -> Option<String> {
    Some(fs::read_to_string(dir.join(name)).ok()?.trim().to_owned())
}

fn number(dir: &Path, name: &str) -> Option<f64> {
    let n = field(dir, name)?.parse::<i64>().ok()?;
    Some(n as f64)
}

fn minutes(seconds: f64) -> Option<u32> {
    // Algunos controladores devuelven cero o un entero centinela sin estimación.
    (seconds > 0.0 && seconds <= 7.0 * 86400.0).then(|| (seconds / 60.0).ceil() as u32)
}

fn read_pack(dir: PathBuf, online: Option<bool>) -> Option<Battery> {
    if field(&dir, "present").as_deref() == Some("0") {
        return None;
    }
    let get = |name| number(&dir, name);
    let positive = |name| get(name).filter(|v| *v > 0.0);
    let level = get("capacity")
        .or_else(|| Some(100.0 * get("energy_now")? / positive("energy_full")?))
        .or_else(|| Some(100.0 * get("charge_now")? / positive("charge_full")?))
        .filter(|n| *n >= 0.0)?.round().min(100.0) as u8;
    let status = field(&dir, "status").unwrap_or_else(|| "Unknown".into());
    let plugged = online.unwrap_or(matches!(status.as_str(), "Charging" | "Full" | "Not charging"));
    let (watts, estimate) = match status.as_str() {
        "Charging" | "Discharging" => {
            let charging = status == "Charging";
            let current = || get("current_now").map(f64::abs).filter(|v| *v > 0.0);
            let power = get("power_now").map(f64::abs).filter(|v| *v > 0.0)
                .or_else(|| Some(current()? * positive("voltage_now")? / 1e6));
            let remaining = |now, full| {
                if charging { Some(positive(full)? - get(now)?) } else { get(now) }
            };
            let time = if charging { "time_to_full_now" } else { "time_to_empty_now" };
            let estimate = positive(time).and_then(minutes)
                .or_else(|| minutes(3600.0 * remaining("energy_now", "energy_full")? / power?))
                .or_else(|| minutes(3600.0 * remaining("charge_now", "charge_full")? / current()?));
            (power.map(|p| p / 1e6), estimate)
        }
        _ => (None, None),
    };
    Some(Battery { path: Some(dir), level, status, plugged, watts, minutes: estimate })
}

/// El nombre depende del controlador (BAT0, macsmc-battery…). Ignorar periféricos y
/// ranuras vacías y mantener estable la elección cuando hay varias baterías.
pub fn from_sysfs(root: &Path) -> Option<Battery> {
    let mut packs = Vec::new();
    let mut online = None;
    for entry in fs::read_dir(root).ok()?.flatten() {
        let dir = entry.path();
        if field(&dir, "scope").as_deref() == Some("Device") {
            continue;
        }
        match field(&dir, "type").as_deref() {
            Some("Battery") => packs.push(dir),
            Some(_) => {
                if let Some(v) = number(&dir, "online") {
                    online = Some(online.unwrap_or(false) || v > 0.0);
                }
            }
            None => {}
        }
    }
    packs.sort();
    packs.into_iter().find_map(|dir| read_pack(dir, online))
}

#[cfg(feature = "dbus")]
pub fn read() -> Option<Battery> {
    from_sysfs(Path::new("/sys/class/power_supply")).or_else(from_upower)
}

#[cfg(feature = "dbus")]
fn from_upower() -> Option<Battery> {
    use zbus::blocking::{Connection, Proxy};
    let bus = Connection::system().ok()?;
    let dev = Proxy::new(
        &bus, "org.freedesktop.UPower", "/org/freedesktop/UPower/devices/DisplayDevice",
        "org.freedesktop.UPower.Device",
    ).ok()?;
    if dev.get_property::<u32>("Type").ok()? != 2 || !dev.get_property::<bool>("IsPresent").ok()? {
        return None;
    }
    let level = dev.get_property::<f64>("Percentage").ok()?;
    if !(0.0..=100.0).contains(&level) {
        return None;
    }
    let (status, time) = match dev.get_property::<u32>("State").ok()? {
        1 => ("Charging", Some("TimeToFull")),
        2 => ("Discharging", Some("TimeToEmpty")),
        4 => ("Full", None),
        5 => ("Not charging", None),
        _ => ("Unknown", None),
    };
    Some(Battery {
        path: None,
        level: level.round() as u8,
        status: status.into(),
        plugged: matches!(status, "Charging" | "Full" | "Not charging"),
        watts: time.and_then(|_| dev.get_property::<f64>("EnergyRate").ok())
            .filter(|p| p.is_finite() && *p > 0.0),
        minutes: time.and_then(|key| minutes(dev.get_property::<i64>(key).ok()? as f64)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_detection_uses_type_and_scope_and_skips_empty_slots() {
        let root = std::env::temp_dir().join(format!("malus-battery-{}", std::process::id()));
        let supply = |name: &str, files: &[(&str, &str)]| {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            for (f, v) in files { fs::write(dir.join(f), v).unwrap(); }
        };
        supply("BAT0", &[("type", "Battery"), ("present", "0"), ("capacity", "50")]);
        supply("BAT1", &[("type", "Battery"), ("capacity", "?")]);
        supply("hid", &[("type", "Battery"), ("scope", "Device"), ("capacity", "30")]);
        assert!(from_sysfs(&root).is_none());
        supply("macsmc-ac", &[("type", "Mains"), ("online", "1")]);
        supply("macsmc-battery", &[
            ("type", "Battery\n"), ("scope", "System"), ("status", "Full\n"),
            ("capacity", "100\n"), ("power_now", "0"), ("time_to_full_now", "0"),
        ]);
        let full = from_sysfs(&root).unwrap();
        assert!(full.plugged && !full.charging());
        assert_eq!((full.level, full.watts, full.minutes), (100, None, None));
        supply("macsmc-battery", &[
            ("status", "Charging"), ("energy_full", "40000000"), ("energy_now", "30000000"),
            ("capacity", "75"), ("power_now", "20000000"),
        ]);
        let charging = from_sysfs(&root).unwrap();
        assert_eq!((charging.watts, charging.minutes), (Some(20.0), Some(30)));
        supply("macsmc-ac", &[("online", "0")]);
        supply("BAT0", &[
            ("present", "1"), ("status", "Discharging"), ("charge_now", "2000000"),
            ("voltage_now", "12000000"), ("current_now", "-1000000"),
        ]);
        let battery = from_sysfs(&root).unwrap();
        assert!(!battery.plugged);
        assert_eq!((battery.watts, battery.minutes), (Some(12.0), Some(120)));
        supply("BAT0", &[("time_to_empty_now", "3600")]);
        assert_eq!(from_sysfs(&root).unwrap().minutes, Some(60));
        fs::remove_dir_all(root).unwrap();
    }
}

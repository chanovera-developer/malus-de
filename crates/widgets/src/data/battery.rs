//! Carga del equipo (`/sys/class/power_supply`) y de los accesorios que conoce UPower.

use std::path::Path;

use malus_de_common::i18n::t;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedObjectPath;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Computer,
    Mouse,
    Keyboard,
    Headphones,
    Phone,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Power {
    pub name: String,
    pub device: Device,
    pub level: u8,
    pub charging: bool,
}

pub fn read() -> Vec<Power> {
    let mut all: Vec<Power> = computer(Path::new("/sys/class/power_supply")).into_iter().collect();
    all.extend(accessories().unwrap_or_default());
    all
}

/// Batería del propio equipo. Las de los accesorios también salen aquí, con `scope` = `Device`.
fn computer(root: &Path) -> Option<Power> {
    let entries = std::fs::read_dir(root).ok()?;
    entries.flatten().find_map(|entry| {
        let get = |file: &str| {
            std::fs::read_to_string(entry.path().join(file)).ok().map(|s| s.trim().to_string())
        };
        if get("type")? != "Battery" || get("scope").as_deref() == Some("Device") {
            return None;
        }
        let level = get("capacity")?.parse::<u8>().ok()?.min(100);
        let charging = matches!(get("status").as_deref(), Some("Charging" | "Full"));
        Some(Power { name: t("widgets.this_computer").into(), device: Device::Computer, level, charging })
    })
}

/// Tipos de dispositivo de UPower.
fn device_of(kind: u32) -> Option<Device> {
    Some(match kind {
        5 => Device::Mouse,
        6 => Device::Keyboard,
        8 => Device::Phone,
        17..=19 => Device::Headphones,
        // Corriente, batería del equipo, SAI y monitor.
        0..=4 => return None,
        _ => Device::Other,
    })
}

fn accessories() -> zbus::Result<Vec<Power>> {
    let bus = Connection::system()?;
    let upower = Proxy::new(
        &bus,
        "org.freedesktop.UPower",
        "/org/freedesktop/UPower",
        "org.freedesktop.UPower",
    )?;
    let paths: Vec<OwnedObjectPath> = upower.call("EnumerateDevices", &())?;
    let mut out = Vec::new();
    for path in paths {
        let dev = Proxy::new(&bus, "org.freedesktop.UPower", path, "org.freedesktop.UPower.Device")?;
        let Some(device) = dev.get_property("Type").ok().and_then(device_of) else { continue };
        let Ok(level) = dev.get_property::<f64>("Percentage") else { continue };
        let name: String = dev.get_property("Model").unwrap_or_default();
        let state: u32 = dev.get_property("State").unwrap_or(0);
        out.push(Power {
            name: if name.is_empty() { "—".into() } else { name },
            device,
            level: level.round().clamp(0.0, 100.0) as u8,
            charging: matches!(state, 1 | 4),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_battery_of_a_mouse_is_not_the_computer_s() {
        let root = std::env::temp_dir().join(format!("malus-psu-{}", std::process::id()));
        let supply = |name: &str, files: &[(&str, &str)]| {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            files.iter().for_each(|(f, v)| std::fs::write(dir.join(f), v).unwrap());
        };
        supply("AC", &[("type", "Mains\n")]);
        supply("hidpp", &[("type", "Battery\n"), ("scope", "Device\n"), ("capacity", "30\n")]);
        assert_eq!(computer(&root), None);
        supply("BAT0", &[("type", "Battery\n"), ("capacity", "91\n"), ("status", "Charging\n")]);
        let got = computer(&root).unwrap();
        assert_eq!((got.level, got.charging, got.device), (91, true, Device::Computer));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_accessories_are_taken_from_upower() {
        assert_eq!(device_of(2), None);
        assert_eq!(device_of(5), Some(Device::Mouse));
        assert_eq!(device_of(17), Some(Device::Headphones));
    }
}

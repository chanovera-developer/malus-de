//! Un aviso por umbral, con histéresis para evitar repeticiones cerca del límite.
use malus_de_common::battery::Battery;
use malus_de_common::config::PowerConfig;
use malus_de_common::i18n::{t, tf};
use std::collections::HashMap;
use zbus::blocking::Proxy;
use zbus::zvariant::Value;

const CRITICAL: u8 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    #[default]
    Normal,
    Low,
    Critical,
}

#[derive(Default)]
pub(super) struct Alerts {
    sent: Level,
}

impl Alerts {
    fn pending(&mut self, percent: u8, on_battery: bool, low: u8) -> Option<Level> {
        if percent >= low.saturating_add(3) {
            self.sent = Level::Normal;
        } else if percent >= CRITICAL + 3 && self.sent == Level::Critical {
            self.sent = Level::Low;
        }
        if !on_battery { return None }
        let next = if percent <= CRITICAL {
            Level::Critical
        } else if percent <= low {
            Level::Low
        } else {
            Level::Normal
        };
        (next > self.sent).then_some(next)
    }

    pub(super) fn check(&mut self, pack: &Battery, enabled: bool) {
        let low = PowerConfig::default().low_battery_threshold;
        let draining = enabled && !pack.plugged && pack.status == "Discharging";
        if let Some(level) = self.pending(pack.level, draining, low) {
            match notify(level, pack.level) {
                Ok(()) => self.sent = level,
                Err(e) => tracing::warn!("Aviso de batería: {e}"),
            }
        }
    }
}

fn notify(level: Level, pct: u8) -> zbus::Result<()> {
    let bus = malus_de_common::dbus::session_blocking()?;
    let service = Proxy::new(&bus, "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications", "org.freedesktop.Notifications")?;
    let critical = level == Level::Critical;
    let title = t(if critical { "tray.charge_critical" } else { "tray.charge_low" });
    let body = tf("tray.charge_warning", &[("pct", &pct.to_string())]);
    let hints = HashMap::from([
        ("urgency", Value::U8(if critical { 2 } else { 1 })),
        ("category", Value::from("device.battery")),
    ]);
    let _: u32 = service.call("Notify", &(
        t("tray.battery_title"), 0u32, "battery-caution-symbolic", title, body,
        Vec::<String>::new(), hints, if critical { 0i32 } else { -1i32 },
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_alerts_skip_ac_and_do_not_repeat_on_jitter() {
        let mut alerts = Alerts::default();
        let mut tick = |n, battery| {
            let next = alerts.pending(n, battery, 20);
            if let Some(level) = next { alerts.sent = level; }
            next
        };
        assert_eq!(tick(12, false), None);
        assert_eq!(tick(20, true), Some(Level::Low));
        assert_eq!(tick(21, true), None);
        assert_eq!(tick(19, true), None);
        assert_eq!(tick(5, true), Some(Level::Critical));
        assert_eq!(tick(4, true), None);
        assert_eq!(tick(3, false), None);
        assert_eq!(tick(12, false), None);
        assert_eq!(tick(5, true), Some(Level::Critical));
        assert_eq!(tick(26, false), None);
        assert_eq!(tick(19, true), Some(Level::Low));
    }
}

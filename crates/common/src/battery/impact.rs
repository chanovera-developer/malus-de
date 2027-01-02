//! Energía estimada en µWh, agrupada por hora y aplicación. No se guardan PID,
//! argumentos, rutas de ejecutables ni títulos de ventanas.
use crate::{housekeeping::state_dir, screen_time::ScreenTimeConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;

pub const SYSTEM: &str = "";
pub type Energy = BTreeMap<String, u64>;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Log(BTreeMap<i64, Energy>);

pub fn enabled() -> bool {
    ScreenTimeConfig::load().activity_tracking
}

impl Log {
    pub fn load() -> Self {
        state_dir().and_then(|dir| fs::read(dir.join("battery-apps.json")).ok())
            .and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default()
    }

    pub fn add(&mut self, now: i64, amounts: Energy) {
        let slot = self.0.entry(now / 3600).or_default();
        for (app, energy) in amounts {
            *slot.entry(app).or_default() += energy;
        }
    }

    pub fn prune(&mut self, now: i64) -> bool {
        let before = self.0.len();
        self.0.retain(|hour, _| ((now - 10 * 86400) / 3600..=now / 3600).contains(hour));
        before != self.0.len()
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(dir) = state_dir() else { return Ok(()) };
        fs::create_dir_all(&dir)?;
        let path = dir.join("battery-apps.json");
        let tmp = dir.join(format!(".battery-apps-{}.tmp", std::process::id()));
        let mut file = fs::OpenOptions::new().create(true).truncate(true).write(true)
            .mode(0o600).custom_flags(libc::O_NOFOLLOW).open(&tmp)?;
        file.write_all(&serde_json::to_vec(self).map_err(io::Error::other)?)?;
        fs::rename(tmp, path)
    }

    pub fn clear() {
        if let Some(dir) = state_dir() {
            let _ = fs::remove_file(dir.join("battery-apps.json"));
        }
    }

    pub fn ranking(&self, start: i64, now: i64) -> Vec<(String, u64)> {
        let mut total = Energy::new();
        for (_, values) in self.0.range(start / 3600..=now / 3600) {
            for (app, amount) in values {
                *total.entry(app.clone()).or_default() += amount;
            }
        }
        let mut rows: Vec<_> = total.into_iter().filter(|(_, amount)| *amount > 0).collect();
        rows.sort_by_key(|(name, amount)| (name == SYSTEM, std::cmp::Reverse(*amount)));
        rows
    }
}

pub fn format_energy(uwh: u64) -> String {
    match uwh {
        0..1000 => "<1 mWh".into(),
        1000..100_000 => format!("{} mWh", uwh / 1000),
        _ => format!("{:.2} Wh", uwh as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_app_totals_are_bounded_and_ranked_with_system_last() {
        let mut log = Log::default();
        let now = 1_800_000;
        log.add(now - 11 * 86400, Energy::from([("Old".into(), 900)]));
        log.add(now - 2 * 86400, Energy::from([("B".into(), 150)]));
        log.add(now, Energy::from([("A".into(), 75), ("B".into(), 5), ("".into(), 800)]));
        assert!(log.prune(now));
        assert_eq!(log.ranking(now - 86399, now)[0], ("A".into(), 75));
        assert_eq!(log.ranking(now - 864000, now)[0], ("B".into(), 155));
        assert_eq!(log.ranking(0, now).len(), 3);
    }
}

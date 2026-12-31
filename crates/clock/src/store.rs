//! Persistencia atómica del estado de la app Reloj en `~/.config/malus-de/clock.json`.

use crate::model::{ClockData, WorldCity};
use std::path::PathBuf;

pub fn config_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config/malus-de/clock.json")
}

pub fn load() -> ClockData {
    let path = config_path();
    let mut data: ClockData = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();

    if data.cities.is_empty() {
        let local = malus_de_widgets::cities::here()
            .unwrap_or_else(|| malus_de_widgets::cities::default_city(0));
        data.cities.push(WorldCity {
            name: local.name,
            zone: local.zone,
            lat: local.lat,
            lon: local.lon,
        });
    }
    data
}

pub fn save(data: &ClockData) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(json) = serde_json::to_string_pretty(data) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

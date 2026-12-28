//! Cuánto se usa cada app al día. Se queda en el equipo (`~/.local/state/malus-de/usage.json`, una
//! semana) y respeta el interruptor de actividad de Tiempo en pantalla.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use malus_de_common::config::ScreenTimeConfig;
use malus_de_common::housekeeping::state_dir;
use serde::{Deserialize, Serialize};

const KEEP_DAYS: usize = 7;

/// Lo guardado de un día, en minutos.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    hours: [u32; 24],
    apps: BTreeMap<String, u32>,
}

type Log = BTreeMap<String, Stored>;

/// La de hoy, lista para enseñar.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Day {
    /// La actividad está activada en Ajustes.
    pub enabled: bool,
    pub minutes: u32,
    pub hours: [u32; 24],
    /// Nombre, icono y minutos, de la más usada a la menos.
    pub apps: Vec<(String, String, u32)>,
}

/// Quien escribe y quien lee están en hilos distintos.
static FILE: Mutex<()> = Mutex::new(());

fn path() -> Option<PathBuf> {
    state_dir().map(|d| d.join("usage.json"))
}

fn load() -> Log {
    let raw = path().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    serde_json::from_slice(&raw).unwrap_or_default()
}

/// Un minuto más de `app_id`, la app activa. Se llama una vez por minuto con la sesión desbloqueada.
pub fn add_minute(app_id: &str) {
    let app_id = app_id.trim();
    if app_id.is_empty() || !ScreenTimeConfig::load().activity_tracking {
        return;
    }
    let (Ok(now), Some(path)) = (glib::DateTime::now_local(), path()) else { return };
    let Ok(day) = now.format("%Y-%m-%d") else { return };
    let _lock = FILE.lock();
    let mut log = load();
    count(&mut log, &day, now.hour() as usize, app_id);
    let saved = serde_json::to_vec(&log).map_err(std::io::Error::other).and_then(|raw| write(&path, &raw));
    if let Err(err) = saved {
        tracing::warn!("No se pudo guardar el uso de las apps: {err}");
    }
}

/// Solo lo puede leer su usuario.
fn write(path: &std::path::Path, raw: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    file.write_all(raw)?;
    drop(file);
    std::fs::rename(tmp, path)
}

fn count(log: &mut Log, day: &str, hour: usize, app_id: &str) {
    let today = log.entry(day.to_string()).or_default();
    // Al atrasar el reloj una hora puede tener más de sesenta.
    if let Some(minutes) = today.hours.get_mut(hour) {
        *minutes = (*minutes + 1).min(60);
    }
    *today.apps.entry(app_id.to_string()).or_default() += 1;
    while log.len() > KEEP_DAYS {
        log.pop_first();
    }
}

pub fn today() -> Day {
    let enabled = ScreenTimeConfig::load().activity_tracking;
    let day = glib::DateTime::now_local().ok().and_then(|d| d.format("%Y-%m-%d").ok()).unwrap_or_default();
    let stored = {
        let _lock = FILE.lock();
        load().remove(day.as_str()).unwrap_or_default()
    };
    let mut apps: Vec<(String, u32)> = stored.apps.into_iter().collect();
    let minutes = apps.iter().map(|a| a.1).sum();
    apps.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    // Solo se busca el nombre de las que caben.
    let named = apps.into_iter().take(6).map(|(id, minutes)| {
        let (name, icon) = known(&id);
        (name, icon, minutes)
    });
    Day { enabled, minutes, hours: stored.hours, apps: named.collect() }
}

/// Nombre e icono de una app; buscarla recorre todos los lanzadores, así que se recuerdan.
fn known(app_id: &str) -> (String, String) {
    static KNOWN: Mutex<BTreeMap<String, (String, String)>> = Mutex::new(BTreeMap::new());
    if let Some(found) = KNOWN.lock().ok().and_then(|k| k.get(app_id).cloned()) {
        return found;
    }
    let found = match malus_de_common::apps::application_for_window(app_id) {
        Some(app) => (app.name, app.icon),
        None => (app_id.rsplit('.').next().unwrap_or(app_id).to_string(), app_id.to_string()),
    };
    if let Ok(mut known) = KNOWN.lock() {
        known.insert(app_id.to_string(), found.clone());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes_add_up_and_old_days_go_away() {
        let mut log = Log::new();
        for _ in 0..70 {
            count(&mut log, "2026-01-01", 9, "a");
        }
        count(&mut log, "2026-01-01", 10, "b");
        let day = &log["2026-01-01"];
        assert_eq!((day.hours[9], day.hours[10], day.apps["a"]), (60, 1, 70));
        for d in 2..=9 {
            count(&mut log, &format!("2026-01-0{d}"), 0, "a");
        }
        assert_eq!(log.len(), KEEP_DAYS);
        assert!(!log.contains_key("2026-01-01") && log.contains_key("2026-01-09"));
        count(&mut log, "2026-01-09", 99, "a");
    }

    #[test]
    fn a_broken_file_is_an_empty_day() {
        let log: Log = serde_json::from_slice(b"{\"2026-01-01\":{}}").unwrap();
        assert_eq!(log["2026-01-01"], Stored::default());
        assert!(serde_json::from_slice::<Log>(b"[]").is_err());
    }
}

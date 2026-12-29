//! Qué apps avisan sin que nadie abra sus avisos, para preguntar «¿Seguir recibiendo
//! notificaciones de…?» como macOS.
//!
//! Por app se guardan solo el nombre, una cuenta y dos fechas, en `notification-habits.toml`, junto
//! a la configuración de notificaciones. Nada del contenido de los avisos.

use malus_de_common::config::{write_file_atomic_if_changed, NotificationsConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Avisos seguidos sin abrir ninguno, y días desde el primero, para preguntar.
const ASK_AFTER: u32 = 10;
const ASK_AFTER_SECS: i64 = 3 * 86_400;
/// Apps recordadas como mucho; al pasarse se olvida la que lleva más tiempo.
const MAX_APPS: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Habit {
    /// Avisos desde la última vez que se abrió uno.
    unopened: u32,
    /// Cuándo llegó el primero de ellos (segundos Unix).
    since: i64,
    /// Cuándo llegó el último, abierto o no. En Ajustes, quien no tiene lanzador sale mientras avise.
    last: i64,
    /// Ya se contestó que sí: no se vuelve a preguntar.
    kept: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Habits {
    apps: BTreeMap<String, Habit>,
}

impl Habits {
    fn path() -> PathBuf {
        NotificationsConfig::habits_path()
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|raw| toml::from_str(&raw).ok())
            .unwrap_or_default()
    }

    /// Aplica `change` a lo guardado.
    pub fn update(change: impl FnOnce(&mut Self)) {
        let mut habits = Self::load();
        change(&mut habits);
        let saved = toml::to_string_pretty(&habits)
            .map_err(std::io::Error::other)
            .and_then(|raw| write_file_atomic_if_changed(&Self::path(), &raw));
        if let Err(e) = saved {
            tracing::warn!("No se pudo guardar el uso de las notificaciones: {e}");
        }
    }

    pub fn arrived(&mut self, app: &str, now: i64) {
        let key = NotificationsConfig::normalize_app_key(app);
        if key.is_empty() {
            return;
        }
        let habit = self.apps.entry(key.clone()).or_default();
        if habit.unopened == 0 {
            habit.since = now;
        }
        habit.last = now;
        habit.unopened = habit.unopened.saturating_add(1);
        if self.apps.len() > MAX_APPS {
            let oldest = self
                .apps
                .iter()
                .filter(|(k, h)| **k != key && !h.kept)
                .min_by_key(|(_, h)| h.since)
                .or_else(|| self.apps.iter().find(|(k, _)| **k != key))
                .map(|(k, _)| k.clone());
            if let Some(oldest) = oldest {
                self.apps.remove(&oldest);
            }
        }
    }

    pub fn opened(&mut self, app: &str) {
        if let Some(h) = self
            .apps
            .get_mut(&NotificationsConfig::normalize_app_key(app))
        {
            h.unopened = 0;
        }
    }

    pub fn keep(&mut self, app: &str) {
        let key = NotificationsConfig::normalize_app_key(app);
        if !key.is_empty() {
            self.apps.entry(key).or_default().kept = true;
        }
    }

    /// Al desactivarla: si se vuelve a activar en Ajustes, se empieza de cero.
    pub fn forget(&mut self, app: &str) {
        self.apps
            .remove(&NotificationsConfig::normalize_app_key(app));
    }

    pub fn should_ask(&self, app: &str, now: i64) -> bool {
        self.apps
            .get(&NotificationsConfig::normalize_app_key(app))
            .is_some_and(|h| !h.kept && h.unopened >= ASK_AFTER && now - h.since >= ASK_AFTER_SECS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;

    #[test]
    fn asks_only_after_many_ignored_notices_over_several_days() {
        let mut h = Habits::default();
        for i in 0..20 {
            h.arrived("Ruidosa", i);
        }
        assert!(!h.should_ask("Ruidosa", 60), "una ráfaga no basta");
        assert!(h.should_ask(" ruidosa ", 3 * DAY));
        h.arrived("Callada", 0);
        assert!(
            !h.should_ask("Callada", 30 * DAY),
            "un aviso suelto tampoco"
        );
    }

    #[test]
    fn opening_one_or_answering_stops_the_question() {
        let mut h = Habits::default();
        let ignore = |h: &mut Habits| (0..10).for_each(|i| h.arrived("App", i));
        ignore(&mut h);
        h.opened("App");
        assert!(!h.should_ask("App", 9 * DAY));
        ignore(&mut h);
        assert!(h.should_ask("App", 9 * DAY));
        h.keep("App");
        ignore(&mut h);
        assert!(!h.should_ask("App", 99 * DAY));
        h.forget("App");
        ignore(&mut h);
        assert!(h.should_ask("App", 9 * DAY));
    }

    #[test]
    fn remembers_a_bounded_number_of_apps_and_survives_the_file() {
        let mut h = Habits::default();
        for i in 0..(MAX_APPS as i64 + 5) {
            h.arrived(&format!("App {i}"), i);
        }
        assert_eq!(h.apps.len(), MAX_APPS);
        assert!(!h.apps.contains_key("app 0"));
        let raw = toml::to_string_pretty(&h).unwrap();
        assert_eq!(toml::from_str::<Habits>(&raw).unwrap(), h);
    }
}

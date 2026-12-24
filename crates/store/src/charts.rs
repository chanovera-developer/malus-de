//! Las listas que publica Flathub: lo popular, lo que sube, lo nuevo y la selección semanal.

use crate::http;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;

const API: &str = "https://flathub.org/api/v2";
const DAY: i64 = 86_400;

/// Un documento de la red que se guarda `max_age` segundos. Sin red vale el que hubiera.
pub fn cached(file: &str, url: &str, max_age: i64) -> Option<Vec<u8>> {
    let path: PathBuf = crate::cache_dir().join(file);
    let old = std::fs::read(&path).ok();
    let age = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map_or(i64::MAX, |d| d.as_secs() as i64);
    if old.is_some() && age < max_age {
        return old;
    }
    match http::get(url, 30) {
        Ok(bytes) => {
            let _ = std::fs::create_dir_all(path.parent()?);
            let part = path.with_extension(format!("part{}", std::process::id()));
            if std::fs::write(&part, &bytes).is_ok() {
                let _ = std::fs::rename(&part, &path);
            }
            Some(bytes)
        }
        Err(e) => {
            tracing::warn!("{url}: {e}");
            old
        }
    }
}

#[derive(Deserialize)]
struct Hits {
    hits: Vec<Hit>,
}

#[derive(Deserialize)]
struct Hit {
    app_id: String,
    #[serde(default)]
    installs_last_month: Option<u64>,
}

#[derive(Deserialize)]
struct Picks {
    apps: Vec<Pick>,
}

#[derive(Deserialize)]
struct Pick {
    app_id: String,
}

#[derive(Debug, Clone, Default)]
pub struct Charts {
    pub popular: Vec<String>,
    pub trending: Vec<String>,
    pub added: Vec<String>,
    pub updated: Vec<String>,
    /// Selección de la semana.
    pub picks: Vec<String>,
    pub today: Option<String>,
    /// Instalaciones del último mes, para ordenar.
    pub installs: HashMap<String, u64>,
}

fn ids(json: Option<Vec<u8>>, installs: &mut HashMap<String, u64>) -> Vec<String> {
    let hits = json.and_then(|j| serde_json::from_slice::<Hits>(&j).ok()).map_or_else(Vec::new, |h| h.hits);
    hits.into_iter()
        .map(|h| {
            if let Some(n) = h.installs_last_month {
                installs.insert(h.app_id.clone(), n);
            }
            h.app_id
        })
        .collect()
}

/// Fecha de `t` como `AAAA-MM-DD`.
fn date(t: i64) -> String {
    glib::DateTime::from_unix_utc(t).and_then(|d| d.format("%Y-%m-%d")).map(|s| s.to_string()).unwrap_or_default()
}

const CATEGORIES: [&str; 11] =
    ["audiovideo", "development", "education", "game", "graphics", "network", "office", "science", "system", "utility", "healthfitness"];

pub fn load() -> Charts {
    let today = date(crate::now_unix());
    let get = |file: String, path: String, age: i64| cached(&file, &format!("{API}/{path}"), age);
    std::thread::scope(|s| {
        let list = |name: &'static str| {
            s.spawn(move || get(format!("chart-{name}.json"), format!("collection/{name}?page=1&per_page=250"), DAY))
        };
        let (popular, trending, added, updated) = (list("popular"), list("trending"), list("recently-added"), list("recently-updated"));
        let categories = CATEGORIES
            .map(|c| s.spawn(move || get(format!("chart-cat-{c}.json"), format!("collection/category/{c}?page=1&per_page=250"), 7 * DAY)));
        let week = today.clone();
        let picks = s.spawn(move || get("picks.json".into(), format!("app-picks/apps-of-the-week/{week}"), DAY / 2));
        let day = today.clone();
        let app = s.spawn(move || get("today.json".into(), format!("app-picks/app-of-the-day/{day}"), DAY / 4));

        let mut c = Charts::default();
        for part in categories {
            ids(part.join().ok().flatten(), &mut c.installs);
        }
        c.popular = ids(popular.join().ok().flatten(), &mut c.installs);
        c.trending = ids(trending.join().ok().flatten(), &mut c.installs);
        c.added = ids(added.join().ok().flatten(), &mut c.installs);
        c.updated = ids(updated.join().ok().flatten(), &mut c.installs);
        c.picks = picks
            .join()
            .ok()
            .flatten()
            .and_then(|j| serde_json::from_slice::<Picks>(&j).ok())
            .map_or_else(Vec::new, |p| p.apps.into_iter().map(|a| a.app_id).collect());
        c.today = app.join().ok().flatten().and_then(|j| serde_json::from_slice::<Pick>(&j).ok()).map(|p| p.app_id);
        c
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_keep_order_and_installs() {
        let mut installs = HashMap::new();
        let list = ids(Some(br#"{"hits":[{"app_id":"b","installs_last_month":7},{"app_id":"a"}]}"#.to_vec()), &mut installs);
        assert_eq!(list, ["b", "a"]);
        assert_eq!(installs["b"], 7);
        assert!(ids(Some(b"no".to_vec()), &mut installs).is_empty());
        assert_eq!(date(1_798_070_400), "2026-12-24");
    }
}

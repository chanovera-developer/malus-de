//! Lo que se ha instalado, actualizado o quitado desde la Tienda, para «Actualizadas
//! recientemente».

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const MAX: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub when: i64,
}

fn path() -> PathBuf {
    glib::user_data_dir().join("malus-de/store-history.json")
}

pub fn load() -> Vec<Entry> {
    std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Apunta una app al principio, sin repetirla.
fn with(mut list: Vec<Entry>, entry: Entry) -> Vec<Entry> {
    list.retain(|e| e.id != entry.id);
    list.insert(0, entry);
    list.truncate(MAX);
    list
}

pub fn record(entry: Entry) {
    save(&with(load(), entry));
}

pub fn forget(id: &str) {
    let mut list = load();
    list.retain(|e| e.id != id);
    save(&list);
}

fn save(list: &[Entry]) {
    let path = path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = serde_json::to_vec(list).map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
        tracing::warn!("No se pudo guardar el historial: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_appears_once_and_first() {
        let e = |id: &str, when| Entry { id: id.into(), name: id.into(), version: "1".into(), when };
        let list = with(with(with(Vec::new(), e("a", 1)), e("b", 2)), e("a", 3));
        assert_eq!(list, [e("a", 3), e("b", 2)]);
    }
}

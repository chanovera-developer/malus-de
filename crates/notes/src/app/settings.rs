//! Configuración de Notas y cómo se dejó la ventana.

use notes_core::doc::Style;
use notes_core::library::Order;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MathMode {
    Insert,
    #[default]
    Suggest,
    Off,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub order: Order,
    pub by_date: bool,
    /// Estilo de la primera línea de una nota nueva.
    pub new_style: Style,
    pub resume_quick: bool,
    /// Lo marcado en una lista de control pasa al final.
    pub sort_checked: bool,
    /// Tamaño del texto (1 = normal).
    pub text_size: f64,
    pub math_mode: MathMode,
    pub lock_biometrics: bool,
    pub sidebar: bool,
    pub counts: bool,
    pub gallery: bool,
    /// Ya se ha dicho a dónde van las notas eliminadas.
    pub trash_told: bool,
    pub welcomed: bool,
    pub folder: Option<String>,
    pub note: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            order: Order::default(),
            by_date: true,
            new_style: Style::Title,
            resume_quick: true,
            sort_checked: false,
            text_size: 1.0,
            math_mode: MathMode::Suggest,
            lock_biometrics: false,
            sidebar: true,
            counts: true,
            gallery: false,
            trash_told: false,
            welcomed: false,
            folder: None,
            note: None,
        }
    }
}

fn path() -> PathBuf {
    malus_de_common::config::malus_wallpaper_config_dir().join("notes.json")
}

fn load() -> Settings {
    let mut s: Settings = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    s.text_size = if s.text_size.is_finite() { s.text_size.clamp(0.7, 2.5) } else { 1.0 };
    s
}

thread_local! {
    static NOW: RefCell<Settings> = RefCell::new(load());
}

pub fn get() -> Settings {
    NOW.with(|s| s.borrow().clone())
}

pub fn change(f: impl FnOnce(&mut Settings)) {
    let new = NOW.with(|s| {
        let mut s = s.borrow_mut();
        let before = s.clone();
        f(&mut s);
        (*s != before).then(|| s.clone())
    });
    if let Some(bytes) = new.and_then(|s| serde_json::to_vec_pretty(&s).ok()) {
        if let Err(e) = notes_core::store::write_file(&path(), &bytes) {
            tracing::warn!("No se pudo guardar la configuración: {e}");
        }
    }
}

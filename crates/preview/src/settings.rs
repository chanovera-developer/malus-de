//! Preferencias, archivos recientes, marcadores y firmas de Vista Previa.
//!
//! Un solo JSON en `~/.config/malus-de/preview.json` (0600: lleva firmas y rutas).

use crate::annot::{Dash, Style};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_RECENTS: usize = 15;
/// Documentos de los que se recuerda la última página y los marcadores.
const MAX_REMEMBERED: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OpenIn {
    /// Los archivos abiertos a la vez comparten ventana.
    #[default]
    SameWindow,
    OwnWindow,
}

/// Qué es el 100 %.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FullScale {
    /// Un píxel (o punto) del documento es un punto de la pantalla.
    #[default]
    Pixel,
    /// El tamaño que tendría impreso.
    Print,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PageLayout {
    #[default]
    Continuous,
    Single,
    Two,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Hash)]
pub enum Engine {
    /// Luz difusa y brillo con sombras suaves.
    #[default]
    Standard,
    /// Sombreado rápido, sin sombras.
    Fast,
    /// Trazado de rayos progresivo.
    RayTracer,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Signature {
    pub name: String,
    /// Trazos entre 0 y 1 y grosor relativo.
    pub strokes: Vec<Vec<(f64, f64, f64)>>,
    pub aspect: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Remembered {
    pub last_page: usize,
    pub bookmarks: Vec<(usize, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Fondo de la ventana; `None`, el del tema.
    pub background: Option<(f64, f64, f64)>,
    pub sign_annotations: bool,
    pub author: String,
    pub open_in: OpenIn,
    pub image_scale: FullScale,
    pub pdf_scale: FullScale,
    pub resume_last_page: bool,
    pub layout: PageLayout,
    pub slideshow_fullscreen: bool,
    pub logical_pages: bool,
    pub engine: Engine,
    pub double_sided: bool,
    pub style: Style,
    pub highlight: String,
    /// Identificadores de los botones de la barra, en orden; vacío, los de fábrica.
    pub toolbar: Vec<String>,
    pub toolbar_hidden: bool,
    pub sidebar_hidden: bool,
    pub redact_warning_off: bool,
    pub signatures: Vec<Signature>,
    pub recents: Vec<PathBuf>,
    pub documents: BTreeMap<PathBuf, Remembered>,
    /// Lo escrito en formularios, por nombre de campo.
    pub autofill: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            background: None,
            sign_annotations: true,
            author: String::new(),
            open_in: OpenIn::SameWindow,
            image_scale: FullScale::Pixel,
            pdf_scale: FullScale::Pixel,
            resume_last_page: true,
            layout: PageLayout::Continuous,
            slideshow_fullscreen: true,
            logical_pages: true,
            engine: Engine::Standard,
            double_sided: true,
            style: Style { dash: Dash::Solid, ..Style::default() },
            highlight: "yellow".into(),
            toolbar: Vec::new(),
            toolbar_hidden: false,
            sidebar_hidden: false,
            redact_warning_off: false,
            signatures: Vec::new(),
            recents: Vec::new(),
            documents: BTreeMap::new(),
            autofill: BTreeMap::new(),
        }
    }
}

pub fn path() -> PathBuf {
    glib::user_config_dir().join("malus-de/preview.json")
}

impl Settings {
    pub fn load() -> Self {
        Self::load_from(&path())
    }

    pub fn load_from(p: &Path) -> Self {
        std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Err(e) = self.save_to(&path()) {
            tracing::warn!("No se pudieron guardar las preferencias: {e}");
        }
    }

    pub fn save_to(&self, p: &Path) -> std::io::Result<()> {
        write_private(p, &serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)
    }

    pub fn add_recent(&mut self, p: &Path) {
        self.recents.retain(|r| r != p);
        self.recents.insert(0, p.to_path_buf());
        self.recents.truncate(MAX_RECENTS);
    }

    pub fn remember(&mut self, p: &Path, r: Remembered) {
        if r == Remembered::default() {
            self.documents.remove(p);
            return;
        }
        if self.documents.len() >= MAX_REMEMBERED && !self.documents.contains_key(p) {
            // Primero se olvidan los que ya no existen.
            self.documents.retain(|k, _| k.exists());
            if self.documents.len() >= MAX_REMEMBERED {
                self.documents.pop_first();
            }
        }
        self.documents.insert(p.to_path_buf(), r);
    }
}

/// Escribe en un temporal con permisos 0600 y lo pone en su sitio de una vez.
pub fn write_private(p: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let dir = p.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.{}", p.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(&tmp, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recents_are_unique_and_newest_first() {
        let mut s = Settings::default();
        for n in ["/a", "/b", "/a"] {
            s.add_recent(Path::new(n));
        }
        assert_eq!(s.recents, [PathBuf::from("/a"), PathBuf::from("/b")]);
    }

    #[test]
    fn unknown_or_missing_fields_do_not_lose_the_rest() {
        let s: Settings = serde_json::from_str(r#"{"author":"Sol","algo":1}"#).unwrap();
        assert_eq!((s.author.as_str(), s.resume_last_page), ("Sol", true));
    }
}

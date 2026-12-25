//! Núcleo de la Tienda (ADR 0028), sin interfaz: catálogo AppStream, listas de Flathub, reseñas,
//! orígenes de apps, y lo instalado con Flatpak y con el gestor de paquetes del sistema.

pub mod appstream;
pub mod apt;
pub mod catalog;
pub mod charts;
pub mod dep11;
pub mod flatpak;
pub mod history;
pub mod http;
pub mod jobs;
pub mod pacman;
pub mod permissions;
pub mod process;
pub mod reviews;
pub mod rpm;
pub mod sources;
pub mod system;
pub mod text;

use std::path::PathBuf;

/// Carpeta de lo que se puede volver a descargar.
pub fn cache_dir() -> PathBuf {
    glib::user_cache_dir().join("malus-de/store")
}

/// Segundos desde 1970.
pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

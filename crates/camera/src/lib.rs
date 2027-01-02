//! Lógica central de la app Cámara (`malus-de-camera`): descubrimiento de cámaras V4L2,
//! captura en vivo, filtros de color en tiempo real, grabación de vídeo, galería y preferencias.

pub mod capture;
pub mod devices;
pub mod filters;
pub mod gallery;
pub mod recorder;
pub mod store;

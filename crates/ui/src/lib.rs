//! `malus-de-ui`: componentes de interfaz de Malus DE (ADR 0022).
//!
//! - [`tokens`]: valores comunes (forma, radios, texto, opacidades, colores).
//! - [`shape`]: formas squircle y globos, y su pintado.
//!
//! Los controles (botones, interruptor, select, listas, menús, modales…) llegan en las fases
//! siguientes del ADR, desde las copias que hoy tienen Contraseñas, Ajustes y Branches.

pub mod shape;
pub mod tokens;

pub use tokens::Rgba;

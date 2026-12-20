//! `malus-de-ui`: componentes de interfaz de Malus DE (ADR 0022).
//!
//! - [`tokens`]: valores comunes (forma, radios, texto, opacidades, colores).
//! - [`shape`]: formas squircle y globos, y su pintado.
//! - [`paint`]: colores vistos desde un widget (primer plano, tema, acento).
//! - [`surface`]: fondos squircle, tarjetas y la superficie de los menús.
//! - [`button`]: botones suave, de icono y fila de menú.
//! - [`popover`]: menú emergente.
//! - [`list`]: lista con selección, lista agrupada y «copiar al hacer clic».
//! - [`field`]: campos de texto.
//! - [`modal`]: velo detrás de los modales.
//!
//! Cada componente instala solo la hoja CSS del crate la primera vez que se crea. Interruptor,
//! select y globo con pico llegan en las fases 2 y 3 del ADR.

pub mod button;
pub mod field;
pub mod list;
pub mod modal;
pub mod paint;
pub mod popover;
pub mod shape;
mod style;
pub mod surface;
pub mod tokens;

pub use tokens::Rgba;

//! Widgets de Malus DE: los datos que enseñan ([`data`]), cómo se dibujan ([`paint`]) y el widget GTK
//! que los muestra a cualquier tamaño ([`view`]).
//!
//! El catálogo y los que ha puesto el usuario están en `malus_de_common::widgets`. Aquí no se sabe
//! dónde se colocan: hoy, en el centro de notificaciones y su galería.

pub mod cities;
pub mod data;
pub mod draw;
pub mod paint;
pub mod usage;
pub mod view;

pub use view::WidgetView;

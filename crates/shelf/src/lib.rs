//! La bandeja de paso (*drop shelf*): se suelta en ella lo que se va recogiendo por ahí y se saca luego
//! todo junto. El estante flotante ([`panel`]) vive en el shell; el widget y la app Portapapeles usan las
//! mismas piezas: lo que hay ahora ([`hub`]), cómo entra y sale arrastrando ([`drag`]) y qué se puede
//! hacer con ello ([`actions`]).
//!
//! Lo que se guarda está en `malus_de_common::shelf`.

pub mod actions;
pub mod bar;
pub mod drag;
pub mod grid;
pub mod hub;
pub mod panel;

/// Icono de la bandeja.
pub const ICON: &str = "focus-legacy-systray-symbolic";

pub use panel::attach;

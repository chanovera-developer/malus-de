//! Colores vistos desde un widget: primer plano, colores con nombre del tema y acento.

use crate::tokens::{self, Rgba};
use gtk4::prelude::*;

/// Color de primer plano (el del texto) de `widget`, opaco. Se combina con
/// [`Rgba::with_alpha`] y las opacidades de [`tokens::alpha`].
pub fn foreground(widget: &impl IsA<gtk4::Widget>) -> Rgba {
    let c = widget.as_ref().color();
    Rgba::new(c.red() as f64, c.green() as f64, c.blue() as f64, 1.0)
}

/// Color con nombre del tema (`window_bg_color`, `accent_bg_color`, `view_bg_color`…) visto
/// desde `widget`.
pub fn theme_color(widget: &impl IsA<gtk4::Widget>, name: &str) -> Option<Rgba> {
    #[allow(deprecated)]
    let c = widget.as_ref().style_context().lookup_color(name)?;
    Some(Rgba::new(c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64))
}

/// Acento del tema (`accent_bg_color`) o, si el tema no lo define, el de Ajustes.
pub fn theme_accent(widget: &impl IsA<gtk4::Widget>) -> Rgba {
    theme_color(widget, "accent_bg_color").unwrap_or_else(tokens::accent)
}

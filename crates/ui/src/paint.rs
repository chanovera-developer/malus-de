//! Colores vistos desde un widget: primer plano, colores con nombre del tema y acento.

use crate::tokens::{self, Rgba};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::DrawingArea;
use std::cell::RefCell;

thread_local! {
    /// Fondos que se pintan con el acento de Ajustes (`tokens::accent`), para repintarlos cuando
    /// cambia.
    static ACCENT_AREAS: RefCell<Vec<glib::WeakRef<DrawingArea>>> = const { RefCell::new(Vec::new()) };
}

/// Apunta `area` para repintarla en [`accent_changed`]. Los componentes del crate que pintan con
/// el acento se apuntan solos.
pub fn repaint_on_accent_change(area: &DrawingArea) {
    ACCENT_AREAS.with(|areas| {
        let mut areas = areas.borrow_mut();
        areas.retain(|a| a.upgrade().is_some());
        areas.push(area.downgrade());
    });
}

/// Repinta todo lo apuntado con [`repaint_on_accent_change`]. La llama quien cambia el acento
/// (Apariencia, en Ajustes).
pub fn accent_changed() {
    ACCENT_AREAS.with(|areas| {
        areas.borrow_mut().retain(|a| match a.upgrade() {
            Some(area) => {
                area.queue_draw();
                true
            }
            None => false,
        });
    });
}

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

/// Si `color` es lo bastante claro (como el amarillo de Notas) como para pedir tinta oscura encima
/// en lugar de blanca.
pub fn is_light(color: Rgba) -> bool {
    0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b > 0.62
}

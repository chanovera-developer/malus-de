//! Menú emergente squircle.

use crate::surface;
use crate::tokens::radius;
use gtk4::prelude::*;
use gtk4::Popover;

/// Margen entre el borde del menú y sus filas.
const INNER: i32 = 6;

/// Da a `pop` la superficie squircle de los menús de Malus, con sombra y sin flecha (la de
/// GTK no casaría con la curva; el globo con pico de [`crate::shape::bubble`] llega con la
/// fase 3). Se llama después de ponerle el contenido.
pub fn style(pop: &Popover) {
    crate::style::ensure();
    pop.add_css_class("mui-popover");
    pop.set_has_arrow(false);
    if let Some(child) = pop.child() {
        pop.set_child(None::<&gtk4::Widget>);
        child.set_margin_start(child.margin_start() + INNER);
        child.set_margin_end(child.margin_end() + INNER);
        child.set_margin_top(child.margin_top() + INNER);
        child.set_margin_bottom(child.margin_bottom() + INNER);
        pop.set_child(Some(&surface::panel(&child, radius::POPOVER, false, true)));
    }
}

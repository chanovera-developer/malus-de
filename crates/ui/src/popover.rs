//! Menú emergente de cristal sin pico, para un `Popover` ya construido.

use crate::bubble;
use gtk4::prelude::*;
use gtk4::{Orientation, Popover};

/// Da a `pop` el cristal de los menús de Malus (el de [`bubble::Bubble::menu`]): relleno
/// translúcido, reflejo, y desenfoque, sombra y recorte squircle del compositor. Se llama después
/// de ponerle el contenido. Para un globo con pico, [`bubble::Bubble::with_arrow`].
pub fn style(pop: &Popover) {
    crate::style::ensure();
    pop.add_css_class("mui-bubble");
    pop.set_has_arrow(false);
    pop.set_offset(0, 6);
    let Some(child) = pop.child() else { return };
    pop.set_child(None::<&gtk4::Widget>);
    let body = gtk4::Box::builder().orientation(Orientation::Vertical).css_classes(["mui-bubble-body"]).build();
    body.append(&child);
    let content = gtk4::Box::new(Orientation::Vertical, 0);
    content.append(&body);
    bubble::attach(pop, &content, false);
}

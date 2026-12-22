//! Menú emergente de cristal sin pico, para un `Popover` ya construido.

use crate::bubble;
use gtk4::prelude::*;
use gtk4::{Orientation, Popover};

/// Da a `pop` el cristal de los menús de Malus (el de [`bubble::Bubble::menu`]): relleno
/// translúcido, reflejo, y desenfoque, sombra y recorte squircle del compositor. Se llama después
/// de ponerle el contenido. Para un globo con pico, [`bubble::Bubble::with_arrow`].
pub fn style(pop: &Popover) {
    style_with(pop, None);
}

/// [`style`] con el radio del cuerpo `radius` (sin él, el concéntrico con la ventana).
fn style_with(pop: &Popover, radius: Option<f64>) {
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
    bubble::attach(pop, &content, false, radius);
}

/// Pone `content` en `pop` como menú de cristal. La primera vez lo viste con [`style`]; las
/// siguientes solo cambia el contenido del cuerpo, para los menús que se rehacen al abrirse o al
/// elegir una opción.
pub fn set_content(pop: &Popover, content: &impl IsA<gtk4::Widget>) {
    set_content_with(pop, content, None);
}

/// [`set_content`] para un menú hecho de botones sueltos: cada botón de `menu` pasa a ser una fila de
/// menú ([`crate::button::style_menu_row`]) y cada separador, la línea entre grupos.
pub fn set_menu_content(pop: &Popover, menu: &gtk4::Box) {
    let mut child = menu.first_child();
    while let Some(c) = child {
        if let Some(button) = c.downcast_ref::<gtk4::Button>() {
            crate::button::style_menu_row(button, 10, 4);
        } else if let Some(line) = c.downcast_ref::<gtk4::Separator>() {
            bubble::style_separator(line);
        }
        child = c.next_sibling();
    }
    set_content(pop, menu);
}

/// Como [`set_content`], pero con el radio de los paneles de la bandeja de la barra
/// ([`crate::tokens::radius::PANEL`]): Sonido, Wi-Fi, Bluetooth… El relleno del panel lo pone
/// cada uno como margen de `content` (el cuerpo trae [`bubble::BODY_PADDING`]).
pub fn set_panel_content(pop: &Popover, content: &impl IsA<gtk4::Widget>) {
    set_content_with(pop, content, Some(crate::tokens::radius::PANEL));
}

fn set_content_with(pop: &Popover, content: &impl IsA<gtk4::Widget>, radius: Option<f64>) {
    let Some(body) = find_body(pop.upcast_ref()) else {
        pop.set_child(Some(content));
        style_with(pop, radius);
        return;
    };
    while let Some(child) = body.first_child() {
        body.remove(&child);
    }
    body.append(content);
}

/// El cuerpo (`box.mui-bubble-body`) de un menú ya vestido.
fn find_body(widget: &gtk4::Widget) -> Option<gtk4::Box> {
    let mut child = widget.first_child();
    while let Some(c) = child {
        if c.has_css_class("mui-bubble-body") {
            return c.downcast::<gtk4::Box>().ok();
        }
        if let Some(found) = find_body(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

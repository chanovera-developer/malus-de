//! Botones con fondo squircle: suave, de icono y fila de menú.
//!
//! El fondo se dibuja dentro del propio botón, que en CSS queda sin fondo, radio ni relleno
//! (`button.mui-button`). El relleno va como márgenes del contenido.

use crate::paint;
use crate::shape;
use crate::surface;
use crate::tokens::{alpha, radius};
use gtk4::prelude::*;
use gtk4::{Align, Button, DrawingArea, Image, Label, MenuButton, Overlay, StateFlags};

/// Aspecto del fondo de un botón.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Gris suave siempre, más oscuro al pasar el ratón (Mostrar, Listo, Empezar…).
    Soft,
    /// Sin fondo; gris al pasar el ratón (copiar, revelar…).
    Icon,
    /// Fila de menú: sin fondo; acento al pasar el ratón.
    MenuRow,
}

/// Da a `button` el fondo squircle de `look`. El contenido (su hijo, o una etiqueta con su
/// texto) lleva `pad_x` y `pad_y` de margen. Para cambiar el texto después, [`set_text`].
pub fn style(button: &Button, look: Look, pad_x: i32, pad_y: i32) {
    crate::style::ensure();
    let content: gtk4::Widget = match button.child() {
        Some(child) => {
            button.set_child(None::<&gtk4::Widget>);
            child
        }
        None => Label::new(button.label().as_deref()).upcast(),
    };
    content.set_margin_start(pad_x);
    content.set_margin_end(pad_x);
    content.set_margin_top(pad_y);
    content.set_margin_bottom(pad_y);
    content.set_halign(Align::Center);
    content.set_valign(Align::Center);
    button.add_css_class("mui-button");
    let bg = DrawingArea::builder().can_target(false).build();
    let weak = button.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let Some(button) = weak.upgrade() else { return };
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let flags = button.state_flags();
        let hover = flags.contains(StateFlags::PRELIGHT);
        let pressed = flags.intersects(StateFlags::ACTIVE | StateFlags::CHECKED);
        let fg = paint::foreground(area);
        let fill = match look {
            Look::Soft => Some(fg.with_alpha(if pressed {
                alpha::SOFT_PRESSED
            } else if hover {
                alpha::SOFT_HOVER
            } else {
                alpha::SOFT
            })),
            Look::Icon if pressed => Some(fg.with_alpha(alpha::ICON_PRESSED)),
            Look::Icon if hover => Some(fg.with_alpha(alpha::ICON_HOVER)),
            Look::MenuRow if hover || pressed => paint::theme_color(area, "accent_bg_color"),
            _ => None,
        };
        if let Some(color) = fill {
            shape::squircle(cr, 0.0, 0.0, w, h, radius::BUTTON);
            shape::fill(cr, color);
        }
        if flags.contains(StateFlags::FOCUS_VISIBLE) {
            shape::focus_ring(cr, 0.0, 0.0, w, h, radius::BUTTON, shape::FOCUS_RING_WIDTH, crate::tokens::accent());
        }
    });
    button.set_child(Some(&surface::layer(&bg, &content)));
    button.connect_state_flags_changed(move |_, _| bg.queue_draw());
}

/// [`style`] para el botón interno de un `MenuButton` (con el icono o la etiqueta ya puestos).
pub fn style_menu_button(menu: &MenuButton, look: Look, pad_x: i32, pad_y: i32) {
    if let Some(inner) = menu.first_child().and_downcast::<Button>() {
        style(&inner, look, pad_x, pad_y);
    }
}

/// El contenido de un botón de [`style`] (su etiqueta o icono, debajo de la capa del fondo).
pub fn content(button: &Button) -> Option<gtk4::Widget> {
    match button.child().and_downcast::<Overlay>() {
        Some(layer) if button.has_css_class("mui-button") => layer.last_child(),
        _ => button.child(),
    }
}

/// Cambia el texto de un botón de [`style`] sin perder su fondo.
pub fn set_text(button: &Button, text: &str) {
    let label = content(button).and_downcast::<Label>();
    match label {
        Some(label) => label.set_label(text),
        None => button.set_label(text),
    }
}

/// Botón suave con texto (Listo, Mostrar, Empezar…).
pub fn soft(text: &str) -> Button {
    let b = Button::builder().label(text).has_frame(false).build();
    style(&b, Look::Soft, 10, 3);
    b
}

/// Botón de icono, de 28 × 28, con su descripción como `tooltip`.
pub fn icon(icon_name: &str, tooltip: &str) -> Button {
    let img = Image::from_icon_name(icon_name);
    img.set_pixel_size(15);
    let b = Button::builder()
        .child(&img)
        .tooltip_text(tooltip)
        .has_frame(false)
        .width_request(28)
        .height_request(28)
        .build();
    style(&b, Look::Icon, 0, 0);
    b
}

/// Fila de menú con texto, alineado a la izquierda, que llena el ancho del menú.
pub fn menu_row(text: &str) -> Button {
    let label = Label::builder().label(text).xalign(0.0).hexpand(true).build();
    let b = Button::builder().child(&label).has_frame(false).build();
    style(&b, Look::MenuRow, 10, 4);
    label.set_halign(Align::Fill);
    b
}

//! Botones con fondo squircle: suave, de icono y fila de menú.
//!
//! La fila de menú se resalta con el acento semitransparente, con radio concéntrico con el
//! globo, y su texto pasa a blanco.
//!
//! El fondo se dibuja dentro del propio botón, que en CSS queda sin fondo, radio ni relleno
//! (`button.mui-button`). El relleno va como márgenes del contenido.

use crate::paint;
use crate::shape;
use crate::surface;
use crate::tokens::{alpha, concentric_radius, motion, radius};
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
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
    content.set_valign(Align::Center);
    if look == Look::MenuRow {
        // Una fila de menú ocupa todo el ancho del menú, con el texto a la izquierda; los demás
        // botones, centrados.
        content.set_hexpand(true);
        content.set_halign(Align::Fill);
        if let Some(label) = content.downcast_ref::<Label>() {
            label.set_xalign(0.0);
        }
    } else {
        content.set_halign(Align::Center);
    }
    button.add_css_class("mui-button");
    if look == Look::MenuRow {
        // El texto pasa a blanco sobre el acento (style.css).
        button.add_css_class("mui-menu-row");
    }
    let bg = DrawingArea::builder().can_target(false).build();
    let fade = Rc::new(Fade::default());
    let weak = button.downgrade();
    let fade_draw = fade.clone();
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
            Look::MenuRow if fade_draw.level.get() > 0.0 => {
                Some(paint::theme_accent(area).with_alpha(alpha::MENU_ROW_HOVER * fade_draw.level.get()))
            }
            _ => None,
        };
        // La fila de menú es concéntrica con el globo que la contiene; los demás, radio de botón.
        let r = match look {
            Look::MenuRow => concentric_radius(crate::bubble::body_radius(), crate::bubble::BODY_PADDING, h),
            _ => radius::BUTTON,
        };
        if let Some(color) = fill {
            shape::squircle(cr, 0.0, 0.0, w, h, r);
            shape::fill(cr, color);
        }
        if flags.contains(StateFlags::FOCUS_VISIBLE) {
            shape::focus_ring(cr, 0.0, 0.0, w, h, r, shape::FOCUS_RING_WIDTH, crate::tokens::accent());
        }
    });
    button.set_child(Some(&surface::layer(&bg, &content)));
    button.connect_state_flags_changed(move |button, _| {
        if look == Look::MenuRow {
            let flags = button.state_flags();
            let lit = flags.intersects(StateFlags::PRELIGHT | StateFlags::ACTIVE | StateFlags::CHECKED);
            fade.go(&bg, if lit { 1.0 } else { 0.0 });
        }
        bg.queue_draw();
    });
}

/// Aparición y desaparición del resaltado de una fila de menú, al ritmo de la transición CSS
/// del color de su texto (`tokens::motion`). Como GTK, cada cambio de destino parte del nivel
/// en que esté y dura el tiempo completo.
#[derive(Default)]
struct Fade {
    /// Opacidad relativa del resaltado ahora (`0..=1`).
    level: Cell<f64>,
    /// Nivel de partida, nivel de destino e inicio (µs del reloj de fotogramas).
    from: Cell<f64>,
    to: Cell<f64>,
    start: Cell<i64>,
    tick: RefCell<Option<gtk4::TickCallbackId>>,
}

impl Fade {
    fn go(self: &Rc<Self>, area: &DrawingArea, to: f64) {
        if (self.to.get() - to).abs() < f64::EPSILON && (self.tick.borrow().is_some() || self.level.get() == to) {
            return;
        }
        self.to.set(to);
        self.from.set(self.level.get());
        let Some(clock) = area.frame_clock().filter(|_| area.is_mapped()) else {
            // Sin pintar no hay nada que animar: se salta al final.
            self.stop();
            self.level.set(to);
            return;
        };
        self.start.set(clock.frame_time());
        if self.tick.borrow().is_some() {
            return;
        }
        let fade = Rc::downgrade(self);
        let id = area.add_tick_callback(move |area, clock| {
            let Some(fade) = fade.upgrade() else { return glib::ControlFlow::Break };
            let elapsed = (clock.frame_time() - fade.start.get()) as f64 / 1000.0;
            let t = (elapsed / motion::MENU_ROW_MS as f64).min(1.0);
            let eased = motion::cubic_bezier(motion::MENU_ROW_CURVE, t);
            fade.level.set(fade.from.get() + (fade.to.get() - fade.from.get()) * eased);
            area.queue_draw();
            if t >= 1.0 {
                fade.tick.borrow_mut().take();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        *self.tick.borrow_mut() = Some(id);
    }

    fn stop(&self) {
        if let Some(id) = self.tick.borrow_mut().take() {
            id.remove();
        }
    }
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

/// Botón de un punto de color (las etiquetas de Branches): círculo de `size` px relleno de
/// `color` con filo negro al 18 %, o solo un anillo gris si no hay color. Sin fondo; crece un
/// poco al pasar el cursor (clase `mui-dot`).
pub fn dot(color: Option<crate::tokens::Rgba>, size: i32, tooltip: Option<&str>) -> Button {
    crate::style::ensure();
    let area = DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .halign(Align::Center)
        .valign(Align::Center)
        .can_target(false)
        .build();
    area.set_draw_func(move |_, cr, w, h| {
        let r = (w.min(h) as f64 / 2.0) - 1.0;
        if r <= 0.5 {
            return;
        }
        cr.arc(w as f64 / 2.0, h as f64 / 2.0, r, 0.0, std::f64::consts::TAU);
        match color {
            Some(c) => {
                cr.set_source_rgba(c.r, c.g, c.b, 1.0);
                let _ = cr.fill_preserve();
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.18);
                cr.set_line_width(1.0);
            }
            None => {
                cr.set_source_rgba(0.55, 0.55, 0.58, 0.75);
                cr.set_line_width(1.3);
            }
        }
        let _ = cr.stroke();
    });
    let b = Button::builder()
        .child(&area)
        .has_frame(false)
        .valign(Align::Center)
        .css_classes(["mui-dot"])
        .build();
    b.set_tooltip_text(tooltip);
    b
}

/// Botón de texto en cápsula squircle ([`surface::pill`]): gris o de acento (el principal de un
/// pie). Devuelve la cápsula, que es lo que se añade, y el botón.
pub fn pill(text: &str, look: surface::Pill) -> (Overlay, Button) {
    let b = Button::builder()
        .label(text)
        .has_frame(false)
        .hexpand(false)
        .vexpand(false)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    (surface::pill(&b, look), b)
}

/// Fila de menú con una columna para la `✓` delante del texto, marcada si `checked` (para un
/// menú con opciones que se activan, como «Conexión automática»). Para cambiar la marca,
/// [`set_checked`].
pub fn check_row(text: &str, checked: bool) -> Button {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    row.append(&Label::builder().label(if checked { "✓" } else { "" }).width_request(14).xalign(0.5).build());
    row.append(&Label::builder().label(text).xalign(0.0).hexpand(true).build());
    let b = Button::builder().child(&row).has_frame(false).hexpand(true).build();
    style_menu_row(&b, 8, 3);
    b
}

/// Pone o quita la `✓` de una fila de [`check_row`].
pub fn set_checked(row: &Button, checked: bool) {
    let check = content(row).and_then(|c| c.first_child()).and_downcast::<Label>();
    if let Some(check) = check {
        check.set_label(if checked { "✓" } else { "" });
    }
}

/// Fila de menú con texto, alineado a la izquierda, que llena el ancho del menú.
pub fn menu_row(text: &str) -> Button {
    let label = Label::builder().label(text).xalign(0.0).build();
    let b = Button::builder().child(&label).has_frame(false).build();
    style_menu_row(&b, 10, 4);
    b
}

/// Da a `button` el aspecto de fila de menú ([`Look::MenuRow`]): lo mismo que
/// `style(button, Look::MenuRow, …)`, que ya pone el contenido a todo el ancho con el texto a
/// la izquierda. Para filas hechas a mano, con icono, atajo o flecha de submenú.
pub fn style_menu_row(button: &Button, pad_x: i32, pad_y: i32) {
    style(button, Look::MenuRow, pad_x, pad_y);
}

/// Botón de ayuda `?`: círculo gris de 22 px ([`surface::Round::Solid`]) que abre un globo
/// (pásale el `Popover` con `set_popover`). Devuelve lo que hay que colocar y el botón.
pub fn help(tooltip: &str) -> (gtk4::Overlay, MenuButton) {
    crate::style::ensure();
    let label = Label::builder().label("?").halign(Align::Center).valign(Align::Center).build();
    let btn = MenuButton::builder()
        .child(&label)
        .css_classes(["mui-help"])
        .has_frame(false)
        .always_show_arrow(false)
        .valign(Align::Center)
        .tooltip_text(tooltip)
        .build();
    (surface::round(&btn, 22, surface::Round::Solid), btn)
}

/// Botón de menú en cápsula gris de 22 px con un icono y `⌄` (`••• ⌄`, `+ ⌄`), como los de las
/// listas de Red y VPN. Devuelve lo que hay que colocar y el botón.
pub fn menu_pill(icon_name: &str, tooltip: &str) -> (gtk4::Overlay, MenuButton) {
    crate::style::ensure();
    let row = gtk4::Box::builder().orientation(gtk4::Orientation::Horizontal).spacing(2).halign(Align::Center).valign(Align::Center).build();
    row.append(&gtk4::Image::builder().icon_name(icon_name).pixel_size(12).build());
    row.append(&gtk4::Image::builder().icon_name("pan-down-symbolic").pixel_size(10).build());
    let btn = MenuButton::builder()
        .child(&row)
        .css_classes(["mui-menu-pill"])
        .has_frame(false)
        .always_show_arrow(false)
        .halign(Align::Center)
        .valign(Align::Center)
        .height_request(22)
        .tooltip_text(tooltip)
        .build();
    (surface::pill(&btn, surface::Pill::Soft), btn)
}

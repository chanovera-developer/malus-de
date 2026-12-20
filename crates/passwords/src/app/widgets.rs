//! Piezas pequeñas de la interfaz: mosaicos, filas, monogramas, estados vacíos y la tarjeta de
//! Grupos compartidos.

use super::glyphs::{self, Glyph, Rgb};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Label, Orientation, Overlay, StateFlags};
use malus_de_common::i18n::{t, tf};
use passwords_core::model::{Item, WifiSecurity};
use std::cell::Cell;
use std::f64::consts::PI;
use std::rc::Rc;

/// Radio squircle de las tarjetas de la barra lateral (mosaicos y «Compartir…»). Con `n = 4.2`
/// la esquina se ve menos redonda que un arco del mismo radio.
pub const CARD_RADIUS: f64 = 32.0;

/// Pone un fondo squircle (`n = 4.2`) de radio `radius` detrás de `child`. `fill` da el color
/// en cada dibujado (RGBA); el `DrawingArea` devuelto se repinta con `queue_draw`.
pub fn squircle_backdrop(
    child: &impl IsA<gtk4::Widget>,
    radius: f64,
    fill: impl Fn(&DrawingArea) -> (f64, f64, f64, f64) + 'static,
) -> (Overlay, DrawingArea) {
    let bg = DrawingArea::builder().can_target(false).build();
    let child_w = child.as_ref().downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let path = |inset: f64| {
            malus_de_common::icon_selection::squircle_path_4corners(
                cr,
                inset,
                inset,
                w - 2.0 * inset,
                h - 2.0 * inset,
                (radius - inset).max(0.0),
                true,
                true,
                true,
                true,
            );
        };
        let (r, g, b, a) = fill(area);
        if a > 0.0 {
            path(0.0);
            cr.set_source_rgba(r, g, b, a);
            let _ = cr.fill();
        }
        // Anillo de foco de teclado, squircle y por dentro (el hueco entre tarjetas es corto),
        // del grosor y el acento de los campos de cristal.
        let focus = child_w.upgrade().is_some_and(|c| c.state_flags().contains(StateFlags::FOCUS_VISIBLE));
        if focus {
            let lw = malus_de_common::glass_pill::INPUT_FOCUS_RING_WIDTH;
            path(lw / 2.0);
            let (ar, ag, ab) = malus_de_common::config::load_accent_color();
            let selected_fill = a >= 1.0;
            // Sobre el relleno de color del seleccionado, el anillo va en blanco.
            if selected_fill {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
            } else {
                cr.set_source_rgba(ar, ag, ab, 0.85);
            }
            cr.set_line_width(lw);
            let _ = cr.stroke();
        }
    });
    {
        let bg = bg.clone();
        child.as_ref().connect_state_flags_changed(move |_, _| bg.queue_draw());
    }
    let child = child.as_ref();
    let overlay = Overlay::builder()
        .child(&bg)
        .hexpand(child.hexpands())
        .vexpand(child.vexpands())
        .valign(child.valign())
        .build();
    overlay.add_overlay(child);
    overlay.set_measure_overlay(child, true);
    (overlay, bg)
}

/// Tarjeta squircle (n = 4.2): relleno del primer plano con opacidad `fill` y, si
/// `border > 0`, un filo de 1 px con esa opacidad. Sustituye al `border-radius` de CSS, que
/// es circular: en Malus todos los bordes redondeados son squircle.
pub fn squircle_card(content: &impl IsA<gtk4::Widget>, radius: f64, fill: f64, border: f64) -> Overlay {
    let bg = DrawingArea::builder().can_target(false).build();
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let c = area.color();
        let path = |inset: f64| {
            malus_de_common::icon_selection::squircle_path_4corners(
                cr,
                inset,
                inset,
                w - 2.0 * inset,
                h - 2.0 * inset,
                (radius - inset).max(0.0),
                true,
                true,
                true,
                true,
            );
        };
        path(0.0);
        cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, fill);
        let _ = cr.fill();
        if border > 0.0 {
            path(0.5);
            cr.set_line_width(1.0);
            cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, border);
            let _ = cr.stroke();
        }
    });
    let overlay = Overlay::builder().child(&bg).build();
    overlay.add_overlay(content);
    overlay.set_measure_overlay(content, true);
    overlay
}

/// Radio squircle de los botones pequeños (antes 6–7 px circulares en CSS).
pub const BUTTON_RADIUS: f64 = 9.0;
/// Radio de los menús emergentes. Los modales no tienen radio propio: el compositor recorta
/// toda ventana con `window_corner_radius`, el mismo que su ventana padre.
pub const POPOVER_RADIUS: f64 = 16.0;
/// Hueco para la sombra de los menús emergentes, dibujada dentro de su superficie.
const POPOVER_SHADOW: f64 = 10.0;

/// Aspecto del fondo squircle de un botón ([`squircle_button`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonLook {
    /// Gris suave siempre, más oscuro al pasar el ratón (Mostrar, Listo, Empezar…).
    Soft,
    /// Sin fondo; gris al pasar el ratón (copiar, revelar…).
    Icon,
    /// Fila de menú: sin fondo; acento al pasar el ratón.
    MenuRow,
}

/// Squircle de un rectángulo con `inset` de margen.
fn squircle_rect(cr: &gtk4::cairo::Context, inset: f64, w: f64, h: f64, radius: f64) {
    malus_de_common::icon_selection::squircle_path_4corners(
        cr,
        inset,
        inset,
        w - 2.0 * inset,
        h - 2.0 * inset,
        radius.min((w - 2.0 * inset) / 2.0).min((h - 2.0 * inset) / 2.0).max(0.0),
        true,
        true,
        true,
        true,
    );
}

/// Color con nombre del tema (`window_bg_color`, `accent_bg_color`…) visto desde `w`.
fn theme_color(w: &impl IsA<gtk4::Widget>, name: &str) -> Option<(f64, f64, f64, f64)> {
    #[allow(deprecated)]
    let c = w.as_ref().style_context().lookup_color(name)?;
    Some((c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64))
}

/// Da a un botón un fondo squircle propio, dibujado dentro de él (el CSS del botón queda sin
/// fondo ni radio: `button.pw-squircle-btn`). El contenido (etiqueta o icono) lleva el relleno
/// como márgenes: `pad_x`, `pad_y`. Para cambiar el texto después, [`set_button_text`].
pub fn squircle_button(button: &Button, look: ButtonLook, pad_x: i32, pad_y: i32) {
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
    button.add_css_class("pw-squircle-btn");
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
        let fill = match look {
            ButtonLook::Soft => Some(fg_alpha(area, if pressed { 0.17 } else if hover { 0.12 } else { 0.07 })),
            ButtonLook::Icon if pressed => Some(fg_alpha(area, 0.14)),
            ButtonLook::Icon if hover => Some(fg_alpha(area, 0.08)),
            ButtonLook::MenuRow if hover || pressed => theme_color(area, "accent_bg_color"),
            _ => None,
        };
        if let Some((r, g, b, a)) = fill {
            squircle_rect(cr, 0.0, w, h, BUTTON_RADIUS);
            cr.set_source_rgba(r, g, b, a);
            let _ = cr.fill();
        }
        if flags.contains(StateFlags::FOCUS_VISIBLE) {
            let lw = 2.0;
            squircle_rect(cr, lw / 2.0, w, h, BUTTON_RADIUS - lw / 2.0);
            let (r, g, b) = malus_de_common::config::load_accent_color();
            cr.set_source_rgba(r, g, b, 0.85);
            cr.set_line_width(lw);
            let _ = cr.stroke();
        }
    });
    let overlay = Overlay::builder().child(&bg).build();
    overlay.add_overlay(&content);
    overlay.set_measure_overlay(&content, true);
    button.set_child(Some(&overlay));
    button.connect_state_flags_changed(move |_, _| bg.queue_draw());
}

/// [`squircle_button`] para el botón interno de un `MenuButton` (se llama con el icono ya
/// puesto).
pub fn squircle_menu_button(menu: &gtk4::MenuButton, look: ButtonLook, pad_x: i32, pad_y: i32) {
    if let Some(inner) = menu.first_child().and_downcast::<Button>() {
        squircle_button(&inner, look, pad_x, pad_y);
    }
}

/// Cambia el texto de un botón de [`squircle_button`] sin perder su fondo.
pub fn set_button_text(button: &Button, text: &str) {
    let label = button
        .child()
        .and_downcast::<Overlay>()
        .and_then(|o| o.last_child())
        .and_downcast::<Label>();
    match label {
        Some(label) => label.set_label(text),
        None => button.set_label(text),
    }
}

/// Superficie squircle opaca para un menú emergente: el fondo de la ventana (o blanco con
/// `light`), filo de 1 px y, con `shadow`, una sombra suave dentro del margen.
pub fn squircle_surface(content: &impl IsA<gtk4::Widget>, radius: f64, light: bool, shadow: bool) -> Overlay {
    let inset = if shadow { POPOVER_SHADOW } else { 0.0 };
    let bg = DrawingArea::builder().can_target(false).build();
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 * inset + 2.0 || h <= 2.0 * inset + 2.0 {
            return;
        }
        if shadow {
            // Capas concéntricas cada vez más tenues: una sombra difusa de ~10 px, más
            // marcada hacia abajo.
            for i in 0..8 {
                let spread = i as f64 * 1.2;
                let k = inset - spread;
                cr.save().ok();
                cr.translate(0.0, 2.0);
                squircle_rect(cr, k, w, h - 2.0, radius + spread);
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.035 * (1.0 - i as f64 / 8.0));
                let _ = cr.fill();
                cr.restore().ok();
            }
        }
        let fill = if light { (1.0, 1.0, 1.0, 1.0) } else { theme_color(area, "window_bg_color").unwrap_or((1.0, 1.0, 1.0, 1.0)) };
        squircle_rect(cr, inset, w, h, radius);
        cr.set_source_rgba(fill.0, fill.1, fill.2, 1.0);
        let _ = cr.fill();
        squircle_rect(cr, inset + 0.5, w, h, radius - 0.5);
        cr.set_line_width(1.0);
        let border = if light { (0.0, 0.0, 0.0, 0.12) } else { fg_alpha(area, 0.12) };
        cr.set_source_rgba(border.0, border.1, border.2, border.3);
        let _ = cr.stroke();
    });
    let content = content.as_ref();
    let m = inset as i32;
    content.set_margin_start(content.margin_start() + m);
    content.set_margin_end(content.margin_end() + m);
    content.set_margin_top(content.margin_top() + m);
    content.set_margin_bottom(content.margin_bottom() + m);
    let overlay = Overlay::builder().child(&bg).build();
    overlay.add_overlay(content);
    overlay.set_measure_overlay(content, true);
    overlay
}

/// Menú emergente con superficie squircle (sin flecha: no casaría con la curva). Se llama
/// después de ponerle el contenido.
pub fn squircle_popover(pop: &gtk4::Popover) {
    pop.add_css_class("pw-squircle-pop");
    pop.set_has_arrow(false);
    if let Some(child) = pop.child() {
        pop.set_child(None::<&gtk4::Widget>);
        child.set_margin_start(child.margin_start() + 6);
        child.set_margin_end(child.margin_end() + 6);
        child.set_margin_top(child.margin_top() + 6);
        child.set_margin_bottom(child.margin_bottom() + 6);
        pop.set_child(Some(&squircle_surface(&child, POPOVER_RADIUS, false, true)));
    }
}

/// Radio squircle de la selección de la lista.
const ROW_RADIUS: f64 = 10.0;

/// Fondo squircle de una fila de la lista: el de «ratón encima», el de seleccionada (gris, o
/// del acento si la lista tiene el foco). La fila de GTK queda transparente (`style.css`).
/// Devuelve también el área, para redibujarla cuando cambie el estado de la fila o el foco.
pub fn row_backdrop(content: &impl IsA<gtk4::Widget>) -> (Overlay, DrawingArea) {
    squircle_backdrop(content, ROW_RADIUS, |area| {
        let Some(row) = area.ancestor(gtk4::ListBoxRow::static_type()) else { return (0.0, 0.0, 0.0, 0.0) };
        let flags = row.state_flags();
        if flags.contains(StateFlags::SELECTED) {
            let focused = row.parent().is_some_and(|l| l.state_flags().contains(StateFlags::FOCUS_WITHIN));
            if focused {
                let (r, g, b) = malus_de_common::config::load_accent_color();
                return (r, g, b, 1.0);
            }
            return fg_alpha(area, 0.10);
        }
        if flags.contains(StateFlags::PRELIGHT) {
            return fg_alpha(area, 0.04);
        }
        (0.0, 0.0, 0.0, 0.0)
    })
}

/// Color de primer plano de un widget con opacidad `alpha`.
fn fg_alpha(area: &DrawingArea, alpha: f64) -> (f64, f64, f64, f64) {
    let c = area.color();
    (c.red() as f64, c.green() as f64, c.blue() as f64, alpha)
}

/// Mosaico de la barra lateral.
pub struct Tile {
    /// Lo que se coloca en la rejilla: el fondo squircle con el botón encima.
    pub root: Overlay,
    pub button: Button,
    pub count: Label,
    selected: Rc<Cell<bool>>,
    badge: DrawingArea,
    backdrop: DrawingArea,
}

impl Tile {
    /// `color` es el del glifo; `fill`, el relleno del mosaico seleccionado.
    pub fn new(title: &str, glyph: Glyph, color: Rgb, fill: Rgb) -> Self {
        let selected = Rc::new(Cell::new(false));
        // Holgura en márgenes del contenido y no en el `padding` del botón, que otras hojas
        // (con más prioridad o más específicas para algún estado) pueden pisar: el texto no
        // debe tocar la curva de la esquina (radio 32, n = 4.2) en ningún mosaico.
        let col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(6)
            .margin_start(12)
            .margin_end(12)
            .margin_top(10)
            .margin_bottom(11)
            .build();
        let top = GtkBox::builder().orientation(Orientation::Horizontal).build();
        let badge = DrawingArea::builder().content_width(26).content_height(26).valign(Align::Start).build();
        {
            let selected = selected.clone();
            badge.set_draw_func(move |_, cr, w, _| {
                let white = (1.0, 1.0, 1.0);
                if selected.get() {
                    glyphs::badge(cr, glyph, w as f64, white, color);
                } else {
                    glyphs::badge(cr, glyph, w as f64, color, white);
                }
            });
        }
        top.append(&badge);
        let count = Label::builder()
            .label("0")
            .hexpand(true)
            .xalign(1.0)
            .valign(Align::Start)
            .css_classes(["pw-tile-count"])
            .build();
        top.append(&count);
        col.append(&top);
        col.append(
            &Label::builder()
                .label(title)
                .xalign(0.0)
                // Solo se parte en espacios («Llaves de acceso»): Pango también corta tras un
                // guion, y «Wi-Fi» se medía con el alto de dos líneas («Wi-» / «Fi») aunque se
                // pintaba en una, así que quedaba desplazada hacia abajo y fuera del mosaico.
                .wrap(title.contains(' '))
                .lines(2)
                .max_width_chars(8)
                .vexpand(true)
                .valign(Align::End)
                .css_classes(["pw-tile-title"])
                .build(),
        );
        let button = Button::builder()
            .child(&col)
            .has_frame(false)
            // El título se estira dentro del mosaico, no hacia la barra lateral.
            .vexpand(false)
            .css_classes(["pw-tile"])
            .build();
        let (root, backdrop) = {
            let selected = selected.clone();
            let btn = button.downgrade();
            squircle_backdrop(&button, CARD_RADIUS, move |area| {
                if selected.get() {
                    return (fill.0, fill.1, fill.2, 1.0);
                }
                let flags = btn.upgrade().map(|b| b.state_flags()).unwrap_or(StateFlags::NORMAL);
                let alpha = if flags.contains(StateFlags::ACTIVE) {
                    0.13
                } else if flags.contains(StateFlags::PRELIGHT) {
                    0.09
                } else {
                    0.055
                };
                fg_alpha(area, alpha)
            })
        };
        Self { root, button, count, selected, badge, backdrop }
    }

    pub fn set_selected(&self, selected: bool) {
        if self.selected.replace(selected) != selected {
            self.badge.queue_draw();
            self.backdrop.queue_draw();
        }
        if selected {
            self.button.add_css_class("selected");
        } else {
            self.button.remove_css_class("selected");
        }
    }
}

/// Holgura alrededor del campo para el anillo de foco.
const FIELD_RING: f64 = 3.0;

/// Envuelve un campo de texto (o un `ScrolledWindow`) con fondo squircle (`n = 4.2`), filo y
/// anillo de foco de acento. `radius` es el del campo; `None` lo hace cápsula (media altura).
/// El campo queda transparente con la clase `pw-sq-field`.
pub fn squircle_field(field: &impl IsA<gtk4::Widget>, radius: Option<f64>) -> Overlay {
    let field = field.as_ref();
    field.add_css_class("pw-sq-field");
    let m = FIELD_RING as i32;
    field.set_margin_top(m);
    field.set_margin_bottom(m);
    field.set_margin_start(m);
    field.set_margin_end(m);
    let bg = DrawingArea::builder().can_target(false).build();
    let field_w = field.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let Some(field) = field_w.upgrade() else { return };
        let (w, h) = (w as f64, h as f64);
        let (iw, ih) = (w - 2.0 * FIELD_RING, h - 2.0 * FIELD_RING);
        if iw <= 2.0 || ih <= 2.0 {
            return;
        }
        let r = radius.unwrap_or(ih / 2.0).min(ih / 2.0);
        let focused = field.state_flags().contains(StateFlags::FOCUS_WITHIN);
        let fg = area.color();
        let (fr, fg_, fb) = (fg.red() as f64, fg.green() as f64, fg.blue() as f64);
        #[allow(deprecated)]
        let accent = area
            .style_context()
            .lookup_color("accent_bg_color")
            .map(|c| (c.red() as f64, c.green() as f64, c.blue() as f64))
            .unwrap_or((0.04, 0.52, 1.0));
        let path = |x: f64, y: f64, w: f64, h: f64, r: f64| {
            malus_de_common::icon_selection::squircle_path_4corners(cr, x, y, w, h, r, true, true, true, true);
        };
        if focused {
            path(0.0, 0.0, w, h, r + FIELD_RING);
            cr.set_source_rgba(accent.0, accent.1, accent.2, 0.45);
            let _ = cr.fill();
        }
        path(FIELD_RING, FIELD_RING, iw, ih, r);
        let alpha = if field.is_sensitive() { 1.0 } else { 0.5 };
        if focused {
            // Sobre el anillo, el campo tiene que ser opaco.
            #[allow(deprecated)]
            let view = area.style_context().lookup_color("view_bg_color");
            match view {
                Some(c) => cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, 1.0),
                None => cr.set_source_rgba(1.0 - fr, 1.0 - fg_, 1.0 - fb, 1.0),
            }
        } else {
            cr.set_source_rgba(fr, fg_, fb, 0.06 * alpha);
        }
        let _ = cr.fill();
        path(FIELD_RING + 0.5, FIELD_RING + 0.5, iw - 1.0, ih - 1.0, (r - 0.5).max(0.0));
        cr.set_line_width(1.0);
        if focused {
            cr.set_source_rgba(accent.0, accent.1, accent.2, 1.0);
        } else {
            cr.set_source_rgba(fr, fg_, fb, 0.10 * alpha);
        }
        let _ = cr.stroke();
    });
    {
        let bg = bg.clone();
        field.connect_state_flags_changed(move |_, _| bg.queue_draw());
    }
    let overlay = Overlay::builder().child(&bg).valign(field.valign()).build();
    overlay.add_overlay(field);
    overlay.set_measure_overlay(field, true);
    overlay
}

/// Estado vacío: glifo, título, texto y un botón opcional.
pub struct Empty {
    pub root: GtkBox,
    pub glyph: DrawingArea,
    pub glyph_kind: Rc<Cell<Glyph>>,
    /// Llave del tema de iconos para `Glyph::Keys` (en lugar del glifo de Cairo).
    icon: gtk4::Image,
    with_glyph: bool,
    pub title: Label,
    pub body: Label,
    pub button: Button,
}

pub fn empty_state(with_glyph: bool) -> Empty {
    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .valign(Align::Center)
        .halign(Align::Center)
        .margin_start(28)
        .margin_end(28)
        .vexpand(true)
        .build();
    let glyph_kind = Rc::new(Cell::new(Glyph::Keys));
    let glyph = DrawingArea::builder()
        .content_width(54)
        .content_height(54)
        .halign(Align::Center)
        .margin_bottom(14)
        .css_classes(["pw-empty-glyph"])
        .visible(with_glyph)
        .build();
    {
        let kind = glyph_kind.clone();
        glyph.set_draw_func(move |a, cr, w, h| {
            let c = a.color();
            let fg = (c.red() as f64, c.green() as f64, c.blue() as f64);
            // El hueco de la llave se pinta con el fondo de la vista.
            let bg = if fg.0 > 0.5 { (0.12, 0.12, 0.12) } else { (1.0, 1.0, 1.0) };
            cr.push_group();
            glyphs::draw(cr, kind.get(), w as f64 / 2.0, h as f64 / 2.0, w as f64, fg, bg);
            let _ = cr.pop_group_to_source();
            let _ = cr.paint_with_alpha(c.alpha() as f64);
        });
    }
    let icon = gtk4::Image::builder()
        .icon_name(KEY_ICON)
        .pixel_size(54)
        .halign(Align::Center)
        .margin_bottom(14)
        .css_classes(["pw-empty-glyph"])
        .visible(false)
        .build();
    let title = Label::builder().css_classes(["pw-empty-title"]).wrap(true).justify(gtk4::Justification::Center).build();
    let body = Label::builder()
        .css_classes(["pw-empty-body"])
        .wrap(true)
        .max_width_chars(38)
        .justify(gtk4::Justification::Center)
        .build();
    let button = Button::builder().halign(Align::Center).margin_top(10).visible(false).css_classes(["pw-soft-button"]).build();
    squircle_button(&button, ButtonLook::Soft, 14, 3);
    root.append(&glyph);
    root.append(&icon);
    root.append(&title);
    root.append(&body);
    root.append(&button);
    let empty = Empty { root, glyph, glyph_kind, icon, with_glyph, title, body, button };
    empty.show_glyph();
    empty
}

/// Llave simbólica del tema de iconos (Malus la hereda de Colloid).
const KEY_ICON: &str = "workspacelistentryicon-key-symbolic";

impl Empty {
    /// Llave del tema si es `Glyph::Keys` y el tema la tiene; si no, el glifo de Cairo.
    fn show_glyph(&self) {
        let themed = self.glyph_kind.get() == Glyph::Keys
            && gtk4::gdk::Display::default()
                .is_some_and(|d| gtk4::IconTheme::for_display(&d).has_icon(KEY_ICON));
        self.icon.set_visible(self.with_glyph && themed);
        self.glyph.set_visible(self.with_glyph && !themed);
    }

    pub fn set(&self, glyph: Option<Glyph>, title: &str, body: &str) {
        if let Some(g) = glyph {
            self.glyph_kind.set(g);
            self.glyph.queue_draw();
            self.show_glyph();
        }
        self.title.set_label(title);
        self.body.set_label(body);
        self.body.set_visible(!body.is_empty());
    }
}

/// Monograma gris con la inicial (los iconos de los sitios llegarán en la fase 4).
pub fn monogram(item: &Item, size: i32) -> DrawingArea {
    let title = item.display_title();
    let letter = title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
    // Las redes Wi-Fi llevan el glifo en vez de la inicial: en el azul de su mosaico la
    // conectada, en gris las demás.
    let wifi = item.is_wifi();
    let connected = item.wifi.as_ref().is_some_and(|w| w.connected);
    let area = DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .valign(Align::Center)
        .css_classes(["pw-monogram"])
        .build();
    area.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let r = w * 0.2;
        cr.new_sub_path();
        cr.arc(w - r, r, r, -PI / 2.0, 0.0);
        cr.arc(w - r, h - r, r, 0.0, PI / 2.0);
        cr.arc(r, h - r, r, PI / 2.0, PI);
        cr.arc(r, r, r, PI, 1.5 * PI);
        cr.close_path();
        let bg = match (wifi, connected) {
            (true, true) => glyphs::hex(0x5ac8fa),
            (true, false) => glyphs::hex(0xe9e9eb),
            _ => (0.56, 0.56, 0.58),
        };
        cr.set_source_rgb(bg.0, bg.1, bg.2);
        let _ = cr.fill();
        if wifi {
            let fg = if connected { (1.0, 1.0, 1.0) } else { glyphs::hex(0xa1a1a6) };
            glyphs::draw(cr, Glyph::Wifi, w / 2.0, h / 2.0 + h * 0.04, w * 0.72, fg, bg);
            return;
        }
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.select_font_face("Sans", gtk4::cairo::FontSlant::Normal, gtk4::cairo::FontWeight::Normal);
        cr.set_font_size(h * 0.62);
        if let Ok(ext) = cr.text_extents(&letter) {
            cr.move_to(w / 2.0 - ext.width() / 2.0 - ext.x_bearing(), h / 2.0 - ext.height() / 2.0 - ext.y_bearing());
            let _ = cr.show_text(&letter);
        }
    });
    area
}

/// Nombre de la seguridad de una red Wi-Fi, como en Ajustes.
pub fn wifi_security_label(security: WifiSecurity) -> &'static str {
    t(match security {
        WifiSecurity::Open => "passwords.wifi_open",
        WifiSecurity::Wep => "passwords.wifi_wep",
        WifiSecurity::WpaPersonal => "passwords.wifi_wpa",
        WifiSecurity::Wpa3Personal => "passwords.wifi_wpa3",
        WifiSecurity::Wpa2Wpa3Personal => "passwords.wifi_wpa2_wpa3",
        WifiSecurity::Owe => "passwords.wifi_owe",
        WifiSecurity::Enterprise => "passwords.wifi_enterprise",
    })
}

/// Qué muestra la segunda línea de una fila.
pub enum RowSubtitle {
    Username,
    /// Aviso de Seguridad: texto y si va en rojo.
    Warning(&'static str, bool),
}

/// Fila de la lista: monograma, título y nombre de usuario (o aviso), con separador.
pub fn list_row(item: &Item, subtitle: RowSubtitle) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["pw-row"])
        .build();
    row.append(&monogram(item, 31));
    let col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .valign(Align::Fill)
        .hexpand(true)
        .css_classes(["pw-row-text"])
        .build();
    col.append(
        &Label::builder()
            .label(item.display_title())
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["pw-row-title"])
            .build(),
    );
    let (text, red) = match subtitle {
        RowSubtitle::Username if item.is_wifi() => {
            let info = item.wifi.clone().unwrap_or_default();
            let security = wifi_security_label(info.security);
            let text = if info.connected { tf("passwords.wifi_connected", &[("security", security)]) } else { security.to_string() };
            (text, false)
        }
        RowSubtitle::Username => {
            let text = if !item.username.is_empty() {
                item.username.clone()
            } else {
                t("passwords.no_username").to_string()
            };
            (text, false)
        }
        RowSubtitle::Warning(text, red) => (text.to_string(), red),
    };
    let sub = Label::builder()
        .label(text)
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["pw-row-subtitle"])
        .build();
    if red {
        sub.add_css_class("pw-red");
    }
    col.append(&sub);
    row.append(&col);
    row
}

/// Tarjeta «Compartir contraseñas y llaves de acceso» de la barra lateral. Los grupos
/// compartidos llegarán con Graft (ADR 0018): «Empezar» queda desactivado.
pub fn share_card(on_close: impl Fn() + 'static) -> Overlay {
    let card = GtkBox::builder().orientation(Orientation::Horizontal).spacing(10).css_classes(["pw-share-card"]).build();
    let icon_box = GtkBox::builder().css_classes(["pw-share-icon"]).valign(Align::Start).build();
    let icon = DrawingArea::builder().content_width(30).content_height(30).build();
    icon.set_draw_func(|_, cr, w, h| {
        squircle_rect(cr, 0.0, w as f64, h as f64, BUTTON_RADIUS);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
        let _ = cr.fill();
        glyphs::draw(cr, Glyph::People, w as f64 / 2.0, h as f64 / 2.0, w as f64 * 0.8, glyphs::hex(0x0a84ff), (1.0, 1.0, 1.0));
    });
    icon_box.append(&icon);
    card.append(&icon_box);
    let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).hexpand(true).build();
    let head = GtkBox::builder().spacing(4).build();
    head.append(
        &Label::builder()
            .label(t("passwords.share_title"))
            .xalign(0.0)
            .wrap(true)
            .max_width_chars(14)
            .hexpand(true)
            .css_classes(["pw-share-title"])
            .build(),
    );
    let close = Button::builder().icon_name("window-close-symbolic").has_frame(false).valign(Align::Start).css_classes(["pw-share-close"]).build();
    close.connect_clicked(move |_| on_close());
    head.append(&close);
    col.append(&head);
    col.append(&Label::builder().label(t("passwords.share_body")).xalign(0.0).wrap(true).max_width_chars(16).css_classes(["pw-share-body"]).build());
    col.append(&gtk4::Separator::builder().css_classes(["pw-share-sep"]).margin_top(6).margin_bottom(6).build());
    col.append(
        &Button::builder()
            .label(t("passwords.share_start"))
            .halign(Align::Start)
            .sensitive(false)
            .tooltip_text(t("passwords.share_later"))
            .css_classes(["pw-soft-button"])
            .build(),
    );
    if let Some(start) = col.last_child().and_downcast::<Button>() {
        squircle_button(&start, ButtonLook::Soft, 14, 3);
    }
    card.append(&col);
    squircle_backdrop(&card, CARD_RADIUS, |area| fg_alpha(area, 0.055)).0
}

/// Formato corto de fecha local («20 dic 2026, 14:05»).
pub fn format_date(unix: i64) -> String {
    glib::DateTime::from_unix_local(unix)
        .and_then(|d| d.format("%e %b %Y, %H:%M"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

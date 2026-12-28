//! Superficies squircle detrás de un contenido: [`backdrop`] (relleno que decide quien llama,
//! con anillo de foco) y [`card`] (tarjeta). Los menús son de cristal: [`crate::bubble`].
//!
//! Todas usan el mismo truco: un `Overlay` con un `DrawingArea` detrás que no recibe eventos y
//! el contenido encima, que es el que mide.

use crate::paint;
use crate::shape;
use crate::tokens::Rgba;
use gtk4::prelude::*;
use gtk4::{DrawingArea, Overlay, StateFlags};

/// Overlay que mide por `content` y dibuja `bg` detrás.
pub(crate) fn layer(bg: &DrawingArea, content: &gtk4::Widget) -> Overlay {
    let overlay = Overlay::builder()
        .child(bg)
        .hexpand(content.hexpands())
        .vexpand(content.vexpands())
        .valign(content.valign())
        .build();
    overlay.add_overlay(content);
    overlay.set_measure_overlay(content, true);
    overlay
}

/// Pone un fondo squircle de radio `radius` detrás de `content`. `fill` da el color en cada
/// dibujado (alfa 0 = nada). Con foco de teclado en `content` se dibuja además el anillo de
/// acento por dentro (en blanco si el relleno es opaco, como un mosaico seleccionado).
///
/// Se repinta solo cuando cambia el estado de `content`; para otros cambios (una selección
/// guardada aparte), `queue_draw` sobre el `DrawingArea` devuelto.
pub fn backdrop(
    content: &impl IsA<gtk4::Widget>,
    radius: f64,
    fill: impl Fn(&DrawingArea) -> Rgba + 'static,
) -> (Overlay, DrawingArea) {
    crate::style::ensure();
    let content = content.as_ref();
    let bg = DrawingArea::builder().can_target(false).build();
    let weak = content.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let color = fill(area);
        if color.a > 0.0 {
            shape::squircle(cr, 0.0, 0.0, w, h, radius);
            shape::fill(cr, color);
        }
        let focused = weak.upgrade().is_some_and(|c| c.state_flags().contains(StateFlags::FOCUS_VISIBLE));
        if focused {
            let ring = if color.a >= 1.0 { Rgba::new(1.0, 1.0, 1.0, 0.9 / 0.85) } else { crate::tokens::accent() };
            shape::focus_ring(cr, 0.0, 0.0, w, h, radius, shape::FOCUS_RING_WIDTH_LARGE, ring);
        }
    });
    {
        let bg = bg.clone();
        content.connect_state_flags_changed(move |_, _| bg.queue_draw());
    }
    (layer(&bg, content), bg)
}

/// Imagen `texture` de `size` × `size` recortada en squircle de radio `radius` (la miniatura
/// de una imagen en una lista). Si no es cuadrada, se recorta al centro para llenar el cuadro.
pub fn picture(texture: &gtk4::gdk::Texture, size: i32, radius: f64) -> DrawingArea {
    let (tw, th) = (texture.width(), texture.height());
    let stride = tw as usize * 4;
    let mut data = vec![0u8; stride * th as usize];
    // El formato de memoria por defecto de GDK es el ARGB32 premultiplicado de Cairo.
    texture.download(&mut data, stride);
    let image = gtk4::cairo::ImageSurface::create_for_data(data, gtk4::cairo::Format::ARgb32, tw, th, stride as i32).ok();
    let area = DrawingArea::builder().content_width(size).content_height(size).can_target(false).build();
    area.set_draw_func(move |_, cr, w, h| {
        let Some(image) = image.as_ref() else { return };
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 || tw <= 0 || th <= 0 {
            return;
        }
        let scale = (w / tw as f64).max(h / th as f64);
        let _ = cr.save();
        shape::squircle(cr, 0.0, 0.0, w, h, radius);
        cr.clip();
        cr.translate((w - tw as f64 * scale) / 2.0, (h - th as f64 * scale) / 2.0);
        cr.scale(scale, scale);
        let _ = cr.set_source_surface(image, 0.0, 0.0);
        cr.source().set_filter(gtk4::cairo::Filter::Good);
        let _ = cr.paint();
        let _ = cr.restore();
    });
    area
}

/// Tarjeta squircle: relleno del primer plano con opacidad `fill` y, si `border > 0`, filo de
/// 1 px con esa opacidad. Valores habituales: [`crate::tokens::alpha::CARD`] y [`crate::tokens::alpha::CARD_BORDER`].
pub fn card(content: &impl IsA<gtk4::Widget>, radius: f64, fill: f64, border: f64) -> Overlay {
    let bg = DrawingArea::builder().can_target(false).build();
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let fg = paint::foreground(area);
        shape::squircle(cr, 0.0, 0.0, w, h, radius);
        shape::fill(cr, fg.with_alpha(fill));
        if border > 0.0 {
            shape::hairline(cr, 0.0, 0.0, w, h, radius, fg.with_alpha(border));
        }
    });
    let overlay = Overlay::builder().child(&bg).build();
    overlay.add_overlay(content.as_ref());
    overlay.set_measure_overlay(content.as_ref(), true);
    overlay
}

/// Rellena el trazo actual con `fill`, lo perfila con un filo de 1 px de `stroke` y lo descarta.
fn fill_and_stroke(cr: &gtk4::cairo::Context, fill: Rgba, stroke: Rgba) {
    cr.set_source_rgba(fill.r, fill.g, fill.b, fill.a);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(stroke.r, stroke.g, stroke.b, stroke.a);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

/// Blanco (tema oscuro) o negro (claro) con opacidad `a`: los grises translúcidos de macOS.
fn ink(dark: bool, a: f64) -> Rgba {
    if dark {
        Rgba::new(1.0, 1.0, 1.0, a)
    } else {
        Rgba::new(0.0, 0.0, 0.0, a)
    }
}

/// Tarjeta de sección de Ajustes: gris translúcido con filo y radio squircle `radius`. Con
/// «Teñir el panel de contenido» (Apariencia) se tiñe con el acento, y se repinta en
/// [`crate::paint::accent_changed`].
pub fn section_card(content: &impl IsA<gtk4::Widget>, radius: f64) -> Overlay {
    crate::style::ensure();
    let content = content.as_ref();
    let overlay = Overlay::builder().hexpand(true).vexpand(false).valign(gtk4::Align::Start).build();
    let bg = DrawingArea::builder().can_target(false).hexpand(true).vexpand(false).valign(gtk4::Align::Fill).build();
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let dark = crate::glass::widget_is_dark(area);
        shape::squircle(cr, 0.5, 0.5, w - 1.0, h - 1.0, radius);
        if malus_de_common::config::load_tint_content_pane() {
            let accent = crate::tokens::accent();
            shape::fill_preserve(cr, ink(dark, if dark { 0.042 } else { 0.025 }));
            shape::fill_preserve(cr, accent.with_alpha(if dark { 0.088 } else { 0.072 }));
            cr.set_line_width(1.0);
            shape::stroke_preserve(cr, ink(dark, if dark { 0.070 } else { 0.055 }));
            shape::stroke_preserve(cr, accent.with_alpha(if dark { 0.19 } else { 0.155 }));
            cr.new_path();
        } else {
            fill_and_stroke(cr, ink(dark, if dark { 0.055 } else { 0.036 }), ink(dark, if dark { 0.095 } else { 0.075 }));
        }
    });
    paint::repaint_on_accent_change(&bg);
    content.set_vexpand(false);
    content.set_valign(gtk4::Align::Start);
    overlay.set_child(Some(&bg));
    overlay.add_overlay(content);
    overlay.set_measure_overlay(content, true);
    overlay
}

/// Aspecto de una cápsula ([`pill`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pill {
    /// Gris translúcido (Avanzado…, Detalles…, `••• ⌄`).
    Soft,
    /// Acento (el botón principal de un pie: Aceptar, Conectar…).
    Accent,
    /// Rojo del sistema, para la acción que borra o no se puede deshacer (Eliminar, Vaciar).
    Destructive,
    /// Gris con el texto en acento y negrita: «Obtener», «Abrir» y «Actualizar» en la Tienda.
    Get,
    /// Blanca con el texto oscuro, sobre una imagen o un color.
    OnColor,
}

/// Clase de una cápsula de acento que, desactivada, se queda en gris: el «Guardar» de macOS cuando aún no
/// hay nada que guardar.
pub const PILL_GRAY_OFF: &str = "mui-pill-gray-off";

/// Radio mínimo de una cápsula: más bajas, se ven como squircle y no como cápsula.
const PILL_MIN_RADIUS: f64 = 11.5;

pub(crate) fn pill_radius(height: f64) -> f64 {
    (height * 0.48).max(PILL_MIN_RADIUS)
}

/// Relleno de una cápsula según el estado de su control.
pub(crate) fn pill_fill(look: Pill, dark: bool, flags: StateFlags) -> Rgba {
    let hover = flags.contains(StateFlags::PRELIGHT);
    let pressed = flags.contains(StateFlags::ACTIVE);
    let solid = |color: Rgba| {
        let a = if flags.contains(StateFlags::INSENSITIVE) { 0.45 } else { 1.0 };
        let fill = if pressed {
            color.scaled(0.8)
        } else if hover {
            color.toward_white(0.08)
        } else {
            color
        };
        fill.with_alpha(a)
    };
    match look {
        Pill::Accent => solid(crate::tokens::accent()),
        Pill::Destructive => solid(crate::tokens::color::RED),
        Pill::Get => ink(
            dark,
            match (dark, pressed, hover) {
                (true, true, _) => 0.24,
                (true, false, true) => 0.18,
                (true, false, false) => 0.13,
                (false, true, _) => 0.14,
                (false, false, true) => 0.095,
                (false, false, false) => 0.06,
            },
        ),
        Pill::OnColor => Rgba::new(1.0, 1.0, 1.0, if pressed { 0.72 } else if hover { 1.0 } else { 0.92 }),
        Pill::Soft => ink(
            dark,
            match (dark, pressed, hover) {
                (true, true, _) => 0.22,
                (true, false, true) => 0.16,
                (true, false, false) => 0.10,
                (false, true, _) => 0.16,
                (false, false, true) => 0.11,
                // Sobre blanco da #ECECEC, y sobre una tarjeta #E4E4E4, como macOS.
                (false, false, false) => 0.075,
            },
        ),
    }
}

/// Pone detrás de `control` (un botón o un `MenuButton`) una cápsula squircle con el aspecto
/// `look`, que sigue su estado (cursor, pulsado, desactivado). `control` lleva la clase
/// `mui-pill` (y `mui-pill-accent` con [`Pill::Accent`] o `mui-pill-destructive` con
/// [`Pill::Destructive`]), cuyo aspecto base (pill.css: 22 px
/// de alto mínimo, 10 px de relleno a los lados y texto de 12 px) cada app puede ajustar. La de
/// acento se repinta en [`crate::paint::accent_changed`]. Para un botón con texto,
/// [`crate::button::pill`].
pub fn pill(control: &impl IsA<gtk4::Widget>, look: Pill) -> Overlay {
    crate::style::ensure();
    crate::style::ensure_pill();
    let control = control.as_ref();
    control.add_css_class("mui-pill");
    match look {
        Pill::Accent => control.add_css_class("mui-pill-accent"),
        Pill::Destructive => control.add_css_class("mui-pill-destructive"),
        Pill::Get => control.add_css_class("mui-pill-get"),
        Pill::OnColor => control.add_css_class("mui-pill-on-color"),
        Pill::Soft => {}
    }
    let bg = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
    let weak = control.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let flags = weak.upgrade().map(|c| c.state_flags()).unwrap_or(StateFlags::empty());
        let hover = flags.contains(StateFlags::PRELIGHT);
        let pressed = flags.contains(StateFlags::ACTIVE);
        let dark = crate::glass::widget_is_dark(area);
        shape::squircle(cr, 0.5, 0.5, w - 1.0, h - 1.0, pill_radius(h - 1.0));
        if flags.contains(StateFlags::INSENSITIVE) && weak.upgrade().is_some_and(|c| c.has_css_class(PILL_GRAY_OFF)) {
            return shape::fill(cr, ink(dark, 0.045));
        }
        let fill = pill_fill(look, dark, flags);
        let a = if flags.contains(StateFlags::INSENSITIVE) { 0.45 } else { 1.0 };
        match look {
            Pill::Accent => fill_and_stroke(cr, fill, crate::tokens::accent().scaled(0.75).with_alpha(0.25 * a)),
            Pill::Destructive => fill_and_stroke(cr, fill, crate::tokens::color::RED.scaled(0.75).with_alpha(0.25 * a)),
            Pill::Get | Pill::OnColor => shape::fill(cr, fill),
            Pill::Soft => {
                let stroke = match (dark, pressed || hover) {
                    (true, _) => 0.14,
                    (false, true) => 0.09,
                    (false, false) => 0.065,
                };
                fill_and_stroke(cr, fill, ink(dark, stroke));
            }
        }
        if flags.contains(StateFlags::FOCUS_VISIBLE) {
            // En acento sobre acento no se vería.
            let ring = match look {
                Pill::Accent | Pill::Destructive => Rgba::new(1.0, 1.0, 1.0, 0.7),
                _ => crate::tokens::accent(),
            };
            shape::focus_ring(cr, 0.0, 0.0, w, h, pill_radius(h), shape::FOCUS_RING_WIDTH, ring);
        }
    });
    {
        let bg = bg.clone();
        control.connect_state_flags_changed(move |_, _| bg.queue_draw());
    }
    if look == Pill::Accent {
        paint::repaint_on_accent_change(&bg);
    }
    let overlay = Overlay::builder().hexpand(false).vexpand(false).halign(gtk4::Align::Center).valign(gtk4::Align::Center).build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(control);
    overlay.set_measure_overlay(control, true);
    overlay
}

/// Aspecto de un control redondo ([`round`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Round {
    /// Círculo gris relleno (el `?` de ayuda).
    Solid,
    /// Círculo con contorno; se rellena al pasar el cursor (el `⋯` de una fila).
    Outline,
    /// Squircle transparente que solo aparece al pasar el cursor (recargar).
    Subtle,
}

/// Pone detrás de `control` un fondo redondo de `size` × `size` con el aspecto `look`, que sigue
/// su estado.
pub fn round(control: &impl IsA<gtk4::Widget>, size: i32, look: Round) -> Overlay {
    crate::style::ensure();
    let control = control.as_ref();
    let overlay = Overlay::builder()
        .width_request(size)
        .height_request(size)
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .build();
    let bg = DrawingArea::builder().content_width(size).content_height(size).can_target(false).build();
    let weak = control.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let flags = weak.upgrade().map(|c| c.state_flags()).unwrap_or(StateFlags::empty());
        let hover = flags.contains(StateFlags::PRELIGHT);
        let pressed = flags.contains(StateFlags::ACTIVE);
        let dark = crate::glass::widget_is_dark(area);
        match look {
            Round::Solid | Round::Outline => {
                cr.new_sub_path();
                cr.arc(w * 0.5, h * 0.5, (w.min(h) - 1.0) * 0.5, 0.0, std::f64::consts::TAU);
                cr.close_path();
            }
            Round::Subtle => {
                shape::squircle(cr, 0.5, 0.5, w - 1.0, h - 1.0, (w.min(h) - 1.0) * 0.48);
            }
        }
        cr.set_line_width(1.0);
        match look {
            Round::Solid => {
                let fill = match (dark, pressed, hover) {
                    (true, true, _) => 0.22,
                    (true, false, true) => 0.16,
                    (true, false, false) => 0.10,
                    (false, true, _) => 0.16,
                    (false, false, true) => 0.11,
                    (false, false, false) => 0.075,
                };
                let stroke = match (dark, pressed || hover) {
                    (true, _) => 0.14,
                    (false, true) => 0.09,
                    (false, false) => 0.065,
                };
                fill_and_stroke(cr, ink(dark, fill), ink(dark, stroke));
            }
            Round::Outline => {
                if hover || pressed {
                    let a = match (dark, pressed) {
                        (true, true) => 0.20,
                        (true, false) => 0.14,
                        (false, true) => 0.14,
                        (false, false) => 0.08,
                    };
                    shape::fill_preserve(cr, ink(dark, a));
                }
                let a = match (dark, pressed) {
                    (true, true) => 0.30,
                    (true, false) => 0.22,
                    (false, true) => 0.26,
                    (false, false) => 0.18,
                };
                shape::stroke_preserve(cr, ink(dark, a));
                cr.new_path();
            }
            Round::Subtle => {
                if hover || pressed {
                    let a = match (dark, pressed) {
                        (true, true) => 0.20,
                        (true, false) => 0.14,
                        (false, true) => 0.14,
                        (false, false) => 0.075,
                    };
                    fill_and_stroke(cr, ink(dark, a), ink(dark, if dark { 0.16 } else { 0.09 }));
                } else {
                    cr.new_path();
                }
            }
        }
    });
    {
        let bg = bg.clone();
        control.connect_state_flags_changed(move |_, _| bg.queue_draw());
    }
    overlay.set_child(Some(&bg));
    overlay.add_overlay(control);
    overlay.set_measure_overlay(control, true);
    overlay
}

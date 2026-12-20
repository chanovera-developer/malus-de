//! Superficies squircle detrás de un contenido: [`backdrop`] (relleno que decide quien llama,
//! con anillo de foco), [`card`] (tarjeta) y [`panel`] (superficie opaca con sombra, la de los
//! menús emergentes).
//!
//! Todas usan el mismo truco: un `Overlay` con un `DrawingArea` detrás que no recibe eventos y
//! el contenido encima, que es el que mide.

use crate::paint;
use crate::shape;
use crate::tokens::{alpha, Rgba};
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

/// Tarjeta squircle: relleno del primer plano con opacidad `fill` y, si `border > 0`, filo de
/// 1 px con esa opacidad. Valores habituales: [`alpha::CARD`] y [`alpha::CARD_BORDER`].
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

/// Hueco alrededor de un [`panel`] con sombra, donde se dibuja la sombra.
pub const PANEL_SHADOW: f64 = 10.0;

/// Superficie opaca: el fondo de la ventana (o blanco con `light`), filo de 1 px y, con
/// `shadow`, una sombra suave en un margen de [`PANEL_SHADOW`] que se suma al del contenido.
pub fn panel(content: &impl IsA<gtk4::Widget>, radius: f64, light: bool, shadow: bool) -> Overlay {
    let inset = if shadow { PANEL_SHADOW } else { 0.0 };
    let bg = DrawingArea::builder().can_target(false).build();
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let (bw, bh) = (w - 2.0 * inset, h - 2.0 * inset);
        if bw <= 2.0 || bh <= 2.0 {
            return;
        }
        if shadow {
            shape::soft_shadow(cr, inset, inset, bw, bh, radius, inset);
        }
        let white = Rgba::new(1.0, 1.0, 1.0, 1.0);
        let fill = if light { white } else { paint::theme_color(area, "window_bg_color").unwrap_or(white) };
        shape::squircle(cr, inset, inset, bw, bh, radius);
        shape::fill(cr, fill.with_alpha(1.0));
        let border = if light { Rgba::new(0.0, 0.0, 0.0, 1.0) } else { paint::foreground(area) };
        shape::hairline(cr, inset, inset, bw, bh, radius, border.with_alpha(alpha::SURFACE_BORDER));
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

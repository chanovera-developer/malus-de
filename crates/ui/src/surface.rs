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

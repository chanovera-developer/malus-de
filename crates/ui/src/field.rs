//! Campos de texto squircle.

use crate::paint;
use crate::shape;
use crate::tokens::Rgba;
use gtk4::prelude::*;
use gtk4::{DrawingArea, Overlay, StateFlags};

/// Holgura alrededor del campo para el halo de foco.
pub const RING: f64 = 3.0;

/// Envuelve un campo (`Entry`, `PasswordEntry` o un `ScrolledWindow` con un `TextView`) con
/// fondo y filo squircle y, con el foco, halo y filo de acento. `radius` es el del campo;
/// `None` lo hace cápsula (media altura).
pub fn wrap(field: &impl IsA<gtk4::Widget>, radius: Option<f64>) -> Overlay {
    crate::style::ensure();
    let field = field.as_ref();
    field.add_css_class("mui-field");
    let m = RING as i32;
    field.set_margin_top(m);
    field.set_margin_bottom(m);
    field.set_margin_start(m);
    field.set_margin_end(m);
    let bg = DrawingArea::builder().can_target(false).build();
    let weak = field.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let Some(field) = weak.upgrade() else { return };
        let (w, h) = (w as f64, h as f64);
        let (iw, ih) = (w - 2.0 * RING, h - 2.0 * RING);
        if iw <= 2.0 || ih <= 2.0 {
            return;
        }
        let r = radius.unwrap_or(ih / 2.0).min(ih / 2.0);
        let focused = field.state_flags().contains(StateFlags::FOCUS_WITHIN);
        let fg = paint::foreground(area);
        let accent = paint::theme_color(area, "accent_bg_color").unwrap_or(Rgba::new(0.04, 0.52, 1.0, 1.0));
        let dim = if field.is_sensitive() { 1.0 } else { 0.5 };
        if focused {
            // Solo el anillo: debajo del campo se vería su relleno teñido. Un fondo opaco tampoco
            // vale: el del tema puede no contrastar con el texto (Terminal oscura en modo claro).
            if cr.save().is_ok() {
                shape::squircle(cr, RING, RING, iw, ih, r);
                cr.rectangle(0.0, 0.0, w, h);
                cr.set_fill_rule(gtk4::cairo::FillRule::EvenOdd);
                cr.clip();
                shape::squircle(cr, 0.0, 0.0, w, h, r + RING);
                shape::fill(cr, accent.with_alpha(0.45));
                let _ = cr.restore();
            }
            shape::squircle(cr, RING, RING, iw, ih, r);
            shape::fill(cr, fg.with_alpha(0.06));
            shape::hairline(cr, RING, RING, iw, ih, r, accent.with_alpha(1.0));
        } else {
            shape::squircle(cr, RING, RING, iw, ih, r);
            shape::fill(cr, fg.with_alpha(0.06 * dim));
            shape::hairline(cr, RING, RING, iw, ih, r, fg.with_alpha(0.10 * dim));
        }
    });
    {
        let bg = bg.clone();
        field.connect_state_flags_changed(move |_, _| bg.queue_draw());
    }
    let overlay = Overlay::builder().child(&bg).valign(field.valign()).hexpand(field.hexpands()).build();
    overlay.add_overlay(field);
    overlay.set_measure_overlay(field, true);
    overlay
}

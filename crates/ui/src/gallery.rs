//! Lo que comparten las galerías de «Editar controles» y «Editar widgets»: el buscador, las filas de la
//! barra lateral y el botón «OK».

use gtk4::cairo::LinearGradient;
use gtk4::prelude::*;
use gtk4::{Align, Button, DrawingArea, Overlay, SearchEntry};

use crate::shape::squircle;

fn is_dark() -> bool {
    malus_de_common::config::is_dark_mode_active()
}

/// Fondo del buscador: más claro que la ventana, con un filo de luz por dentro y otro oscuro por fuera. Con
/// el foco, en su lugar, el anillo de acento de los demás buscadores.
pub fn search_face(entry: &SearchEntry, radius: f64) -> DrawingArea {
    let face = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
    let redraw = face.downgrade();
    entry.connect_state_flags_changed(move |_, _| {
        if let Some(face) = redraw.upgrade() {
            face.queue_draw();
        }
    });
    let entry = entry.downgrade();
    face.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let (fill, dark, light) = if is_dark() { (0.10, 0.34, 0.20) } else { (0.34, 0.22, 0.55) };
        squircle(cr, 0.0, 0.0, w, h, radius);
        cr.set_source_rgba(1.0, 1.0, 1.0, fill);
        let _ = cr.fill();
        if entry.upgrade().is_some_and(|e| e.state_flags().contains(gtk4::StateFlags::FOCUS_WITHIN)) {
            crate::glass::paint_glass_input_outline(cr, w, h, radius, is_dark(), true);
            return;
        }
        cr.set_line_width(0.5);
        squircle(cr, 0.25, 0.25, w - 0.5, h - 0.5, radius - 0.25);
        cr.set_source_rgba(0.0, 0.0, 0.0, dark);
        let _ = cr.stroke();
        let rim = LinearGradient::new(0.0, 0.0, 0.0, h);
        for (at, k) in [(0.0, 1.0), (0.35, 0.15), (0.65, 0.15), (1.0, 1.0)] {
            rim.add_color_stop_rgba(at, 1.0, 1.0, 1.0, light * k);
        }
        cr.set_line_width(0.75);
        squircle(cr, 0.9, 0.9, w - 1.8, h - 1.8, radius - 0.9);
        if cr.set_source(&rim).is_ok() {
            let _ = cr.stroke();
        }
    });
    face
}

/// Fondo squircle de una fila de la barra lateral: marcado si `selected`, y más tenue al pasar el ratón.
pub fn row_back(row: &Button, selected: fn(&Button) -> bool) -> DrawingArea {
    let back = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
    let weak = row.downgrade();
    back.set_draw_func(move |_, cr, w, h| {
        let Some(row) = weak.upgrade() else {
            return;
        };
        let alpha = if selected(&row) {
            0.14
        } else if row.state_flags().contains(gtk4::StateFlags::PRELIGHT) {
            0.07
        } else {
            return;
        };
        let (ink, alpha) = if is_dark() { (1.0, alpha) } else { (0.0, alpha * 0.62) };
        squircle(cr, 0.0, 0.0, w as f64, h as f64, 12.0);
        cr.set_source_rgba(ink, ink, ink, alpha);
        let _ = cr.fill();
    });
    let redraw = back.clone();
    row.connect_state_flags_changed(move |_, _| redraw.queue_draw());
    let redraw = back.clone();
    row.connect_css_classes_notify(move |_| redraw.queue_draw());
    back
}

/// Pone a `btn`, que ya tiene su texto dentro, el fondo squircle del color de acento.
pub fn accent_button(btn: &Button, radius: f64, pad_h: i32) {
    let Some(inner) = btn.child() else {
        return;
    };
    btn.set_child(gtk4::Widget::NONE);
    inner.set_margin_start(pad_h);
    inner.set_margin_end(pad_h);
    inner.set_halign(Align::Center);
    inner.set_valign(Align::Center);

    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);

    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let wf = w as f64;
        let hf = h as f64;
        if wf <= 2.0 || hf <= 2.0 {
            return;
        }
        let (hovered, pressed) = btn_weak
            .upgrade()
            .map(|b| {
                let f = b.state_flags();
                (
                    f.contains(gtk4::StateFlags::PRELIGHT),
                    f.contains(gtk4::StateFlags::ACTIVE),
                )
            })
            .unwrap_or((false, false));

        let (mut r, mut g, mut b_col) = malus_de_common::config::load_accent_color();
        if pressed {
            r *= 0.86;
            g *= 0.86;
            b_col *= 0.86;
        } else if hovered {
            r = (r + 0.08).min(1.0);
            g = (g + 0.08).min(1.0);
            b_col = (b_col + 0.08).min(1.0);
        }

        let _ = cr.save();
        squircle(cr, 0.5, 0.5, wf - 1.0, hf - 1.0, radius);
        cr.set_source_rgba(r, g, b_col, 1.0);
        let _ = cr.fill();
        let _ = cr.restore();
    });

    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    let overlay = Overlay::builder()
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(false)
        .vexpand(false)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&inner);
    overlay.set_measure_overlay(&inner, true);
    btn.set_child(Some(&overlay));
}

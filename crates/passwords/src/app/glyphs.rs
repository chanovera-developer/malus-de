//! Glifos dibujados con Cairo para los mosaicos, la lista y los estados vacíos. El tema de
//! iconos no trae equivalentes de los de macOS y los simbólicos genéricos salían rotos.

use gtk4::cairo::Context;
use std::f64::consts::PI;

/// Firma de los glifos: contexto, ancho, alto y color RGBA.
pub type DrawGlyph = fn(&Context, f64, f64, (f64, f64, f64, f64));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Key,
    PersonKey,
    LockClock,
    Wifi,
    Exclamation,
    Trash,
    People,
    Shield,
    Keys,
}

pub type Rgb = (f64, f64, f64);

fn rounded_rect(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

/// Llave vertical rellena (anillo arriba, paletón abajo) en el cuadro `s` centrado en `cx, cy`.
fn key(cr: &Context, cx: f64, cy: f64, s: f64, fg: Rgb, bg: Rgb) {
    cr.set_source_rgb(fg.0, fg.1, fg.2);
    cr.arc(cx, cy - 0.17 * s, 0.21 * s, 0.0, 2.0 * PI);
    let _ = cr.fill();
    rounded_rect(cr, cx - 0.065 * s, cy - 0.05 * s, 0.13 * s, 0.47 * s, 0.03 * s);
    let _ = cr.fill();
    cr.rectangle(cx + 0.06 * s, cy + 0.2 * s, 0.1 * s, 0.07 * s);
    cr.rectangle(cx + 0.06 * s, cy + 0.32 * s, 0.07 * s, 0.06 * s);
    let _ = cr.fill();
    cr.set_source_rgb(bg.0, bg.1, bg.2);
    cr.arc(cx, cy - 0.22 * s, 0.065 * s, 0.0, 2.0 * PI);
    let _ = cr.fill();
}

fn person(cr: &Context, cx: f64, cy: f64, s: f64) {
    cr.arc(cx, cy - 0.17 * s, 0.15 * s, 0.0, 2.0 * PI);
    let _ = cr.fill();
    cr.new_sub_path();
    cr.arc(cx, cy + 0.33 * s, 0.29 * s, PI, 2.0 * PI);
    cr.close_path();
    let _ = cr.fill();
}

pub fn draw(cr: &Context, glyph: Glyph, cx: f64, cy: f64, s: f64, fg: Rgb, bg: Rgb) {
    cr.set_source_rgb(fg.0, fg.1, fg.2);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    match glyph {
        Glyph::Key => key(cr, cx, cy, s, fg, bg),
        Glyph::PersonKey => {
            person(cr, cx - 0.07 * s, cy, s * 0.95);
            // Llave pequeña a la derecha.
            cr.set_source_rgb(bg.0, bg.1, bg.2);
            cr.arc(cx + 0.2 * s, cy + 0.05 * s, 0.13 * s, 0.0, 2.0 * PI);
            let _ = cr.fill();
            cr.set_source_rgb(fg.0, fg.1, fg.2);
            cr.set_line_width(0.06 * s);
            cr.arc(cx + 0.2 * s, cy + 0.02 * s, 0.07 * s, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            cr.move_to(cx + 0.2 * s, cy + 0.09 * s);
            cr.line_to(cx + 0.2 * s, cy + 0.3 * s);
            cr.move_to(cx + 0.2 * s, cy + 0.22 * s);
            cr.line_to(cx + 0.26 * s, cy + 0.22 * s);
            let _ = cr.stroke();
        }
        Glyph::LockClock => {
            cr.set_line_width(0.085 * s);
            cr.arc(cx - 0.04 * s, cy - 0.08 * s, 0.16 * s, PI, 2.0 * PI);
            let _ = cr.stroke();
            rounded_rect(cr, cx - 0.29 * s, cy - 0.08 * s, 0.5 * s, 0.4 * s, 0.07 * s);
            let _ = cr.fill();
            // Reloj abajo a la derecha.
            cr.set_source_rgb(bg.0, bg.1, bg.2);
            cr.arc(cx + 0.2 * s, cy + 0.2 * s, 0.17 * s, 0.0, 2.0 * PI);
            let _ = cr.fill();
            cr.set_source_rgb(fg.0, fg.1, fg.2);
            cr.arc(cx + 0.2 * s, cy + 0.2 * s, 0.12 * s, 0.0, 2.0 * PI);
            let _ = cr.fill();
            cr.set_source_rgb(bg.0, bg.1, bg.2);
            cr.set_line_width(0.035 * s);
            cr.move_to(cx + 0.2 * s, cy + 0.13 * s);
            cr.line_to(cx + 0.2 * s, cy + 0.2 * s);
            cr.line_to(cx + 0.25 * s, cy + 0.23 * s);
            let _ = cr.stroke();
        }
        Glyph::Wifi => {
            cr.set_line_width(0.085 * s);
            let base = cy + 0.24 * s;
            for r in [0.15, 0.3, 0.45] {
                cr.new_sub_path();
                cr.arc(cx, base, r * s, -0.75 * PI, -0.25 * PI);
                let _ = cr.stroke();
            }
            cr.arc(cx, base, 0.06 * s, 0.0, 2.0 * PI);
            let _ = cr.fill();
        }
        Glyph::Exclamation => {
            cr.set_line_width(0.13 * s);
            cr.move_to(cx, cy - 0.28 * s);
            cr.line_to(cx, cy + 0.07 * s);
            let _ = cr.stroke();
            cr.arc(cx, cy + 0.27 * s, 0.075 * s, 0.0, 2.0 * PI);
            let _ = cr.fill();
        }
        Glyph::Trash => {
            cr.set_line_width(0.07 * s);
            cr.move_to(cx - 0.29 * s, cy - 0.2 * s);
            cr.line_to(cx + 0.29 * s, cy - 0.2 * s);
            cr.move_to(cx - 0.09 * s, cy - 0.29 * s);
            cr.line_to(cx + 0.09 * s, cy - 0.29 * s);
            let _ = cr.stroke();
            rounded_rect(cr, cx - 0.21 * s, cy - 0.13 * s, 0.42 * s, 0.46 * s, 0.06 * s);
            let _ = cr.fill();
            cr.set_source_rgb(bg.0, bg.1, bg.2);
            cr.set_line_width(0.05 * s);
            for dx in [-0.09, 0.0, 0.09] {
                cr.move_to(cx + dx * s, cy - 0.04 * s);
                cr.line_to(cx + dx * s, cy + 0.24 * s);
            }
            let _ = cr.stroke();
        }
        Glyph::People => {
            cr.set_source_rgb(fg.0 * 0.75 + 0.25, fg.1 * 0.75 + 0.25, fg.2 * 0.75 + 0.25);
            person(cr, cx - 0.17 * s, cy - 0.02 * s, s * 0.75);
            cr.set_source_rgb(fg.0, fg.1, fg.2);
            person(cr, cx + 0.12 * s, cy + 0.02 * s, s * 0.9);
        }
        Glyph::Shield => {
            cr.set_line_width(0.045 * s);
            cr.move_to(cx, cy - 0.42 * s);
            cr.curve_to(cx + 0.12 * s, cy - 0.33 * s, cx + 0.24 * s, cy - 0.3 * s, cx + 0.34 * s, cy - 0.3 * s);
            cr.curve_to(cx + 0.36 * s, cy + 0.05 * s, cx + 0.25 * s, cy + 0.3 * s, cx, cy + 0.44 * s);
            cr.curve_to(cx - 0.25 * s, cy + 0.3 * s, cx - 0.36 * s, cy + 0.05 * s, cx - 0.34 * s, cy - 0.3 * s);
            cr.curve_to(cx - 0.24 * s, cy - 0.3 * s, cx - 0.12 * s, cy - 0.33 * s, cx, cy - 0.42 * s);
            cr.close_path();
            let _ = cr.stroke();
        }
        Glyph::Keys => {
            for (angle, dx) in [(-0.35, -0.1), (0.35, 0.1)] {
                let _ = cr.save();
                cr.translate(cx + dx * s, cy);
                cr.rotate(angle);
                key(cr, 0.0, 0.0, s * 0.85, fg, bg);
                let _ = cr.restore();
            }
        }
    }
}

/// Glifo dentro de un círculo de color (los mosaicos).
/// Glifo de la barra lateral (el `sidebar.left` de macOS): ventana redondeada con el panel
/// izquierdo separado por una línea y tres renglones cortos dentro. Trazo en `rgba`, centrado
/// en un área de `w × h`.
pub fn sidebar_toggle(cr: &Context, w: f64, h: f64, rgba: (f64, f64, f64, f64)) {
    let lw = 1.5;
    let (bw, bh) = (17.0, 13.5);
    let x = ((w - bw) / 2.0).round() + lw / 2.0;
    let y = ((h - bh) / 2.0).round() + lw / 2.0;
    let (iw, ih) = (bw - lw, bh - lw);
    cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
    cr.set_line_width(lw);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    rounded_rect(cr, x, y, iw, ih, 3.2);
    let _ = cr.stroke();
    // Separador del panel lateral.
    let sx = x + 5.75;
    cr.move_to(sx, y);
    cr.line_to(sx, y + ih);
    let _ = cr.stroke();
    // Renglones de la barra lateral.
    cr.set_line_width(1.25);
    for i in 0..3 {
        let ly = y + 2.9 + i as f64 * 2.3;
        cr.move_to(x + 2.1, ly);
        cr.line_to(sx - 2.1, ly);
    }
    let _ = cr.stroke();
}

/// Glifo de ordenar (`arrow.up.arrow.down`): flecha arriba a la izquierda y flecha abajo a la
/// derecha, en trazo `rgba`, centrado en `w × h`.
pub fn sort_arrows(cr: &Context, w: f64, h: f64, rgba: (f64, f64, f64, f64)) {
    let (cx, cy) = (w / 2.0, h / 2.0);
    cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
    cr.set_line_width(1.5);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    let (top, bottom, head) = (cy - 6.5, cy + 6.5, 3.2);
    let (l, r) = (cx - 3.25, cx + 3.25);
    cr.move_to(l, bottom);
    cr.line_to(l, top);
    cr.move_to(l - head, top + head);
    cr.line_to(l, top);
    cr.line_to(l + head, top + head);
    cr.move_to(r, top);
    cr.line_to(r, bottom);
    cr.move_to(r - head, bottom - head);
    cr.line_to(r, bottom);
    cr.line_to(r + head, bottom - head);
    let _ = cr.stroke();
}

/// Glifo «+» de trazo `rgba`, centrado en `w × h`.
pub fn plus(cr: &Context, w: f64, h: f64, rgba: (f64, f64, f64, f64)) {
    let (cx, cy, a) = (w / 2.0, h / 2.0, 6.5);
    cr.set_source_rgba(rgba.0, rgba.1, rgba.2, rgba.3);
    cr.set_line_width(1.6);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.move_to(cx - a, cy);
    cr.line_to(cx + a, cy);
    cr.move_to(cx, cy - a);
    cr.line_to(cx, cy + a);
    let _ = cr.stroke();
}

pub fn badge(cr: &Context, glyph: Glyph, size: f64, circle: Rgb, fg: Rgb) {
    let c = size / 2.0;
    cr.set_source_rgb(circle.0, circle.1, circle.2);
    cr.arc(c, c, c, 0.0, 2.0 * PI);
    let _ = cr.fill();
    draw(cr, glyph, c, c, size * 0.62, fg, circle);
}

pub fn hex(rgb: u32) -> Rgb {
    (
        ((rgb >> 16) & 0xff) as f64 / 255.0,
        ((rgb >> 8) & 0xff) as f64 / 255.0,
        (rgb & 0xff) as f64 / 255.0,
    )
}

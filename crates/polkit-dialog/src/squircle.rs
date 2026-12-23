//! Fondos squircle (superelipse `n = 4.2`, como el resto de Malus DE) dibujados con Cairo detrás
//! del cuadro, los botones y los campos de texto, y avatar circular del usuario.

use std::path::{Path, PathBuf};

use gtk4::prelude::*;
use gtk4::{cairo, Align, DrawingArea, Overlay, StateFlags};

const EXPONENT: f64 = 4.2;
const SEGMENTS: usize = 24;

/// Traza un rectángulo squircle de radio `r` en `(x, y, w, h)`.
pub fn squircle_path(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let power = 2.0 / EXPONENT;
    let corner = |cx: f64, cy: f64, from: f64| {
        for i in 0..=SEGMENTS {
            let t = from + (i as f64 / SEGMENTS as f64) * std::f64::consts::FRAC_PI_2;
            let (c, s) = (t.cos(), t.sin());
            cr.line_to(cx + c.abs().powf(power) * r * c.signum(), cy + s.abs().powf(power) * r * s.signum());
        }
    };
    cr.new_sub_path();
    // Esquinas en orden horario empezando por la superior derecha.
    corner(x + w - r, y + r, -std::f64::consts::FRAC_PI_2);
    corner(x + w - r, y + h - r, 0.0);
    corner(x + r, y + h - r, std::f64::consts::FRAC_PI_2);
    corner(x + r, y + r, std::f64::consts::PI);
    cr.close_path();
}

fn rgba(cr: &cairo::Context, c: (f64, f64, f64, f64)) {
    cr.set_source_rgba(c.0, c.1, c.2, c.3);
}

/// Color de acento del tema (`accent_bg_color`), con el azul de macOS como respaldo.
#[allow(deprecated)]
pub fn accent_color(widget: &impl IsA<gtk4::Widget>) -> (f64, f64, f64) {
    widget
        .style_context()
        .lookup_color("accent_bg_color")
        .map(|c| (c.red() as f64, c.green() as f64, c.blue() as f64))
        .unwrap_or((0.0, 0.478, 1.0))
}

/// Radio de las hojas modales: el mismo que las esquinas de ventana de Malus DE.
pub fn modal_radius() -> f64 {
    malus_de_common::config::DisplaysConfig::current_window_corner_radius()
}

/// Fondo de la hoja, igual que los modales de Ajustes: color de vista y filo al 12 %.
pub fn card_background(dark: bool) -> DrawingArea {
    let area = DrawingArea::builder().can_target(false).build();
    area.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        squircle_path(cr, 0.5, 0.5, w - 1.0, h - 1.0, modal_radius());
        rgba(cr, if dark { (0.118, 0.118, 0.118, 1.0) } else { (1.0, 1.0, 1.0, 1.0) });
        let _ = cr.fill_preserve();
        cr.set_line_width(1.0);
        rgba(cr, if dark { (1.0, 1.0, 1.0, 0.12) } else { (0.0, 0.0, 0.024, 0.10) });
        let _ = cr.stroke();
    });
    area
}

/// Capa oscura sobre la ventana de la app que pidió la autorización, con sus esquinas.
pub fn parent_scrim() -> DrawingArea {
    let area = DrawingArea::builder().hexpand(true).vexpand(true).build();
    area.set_draw_func(|_, cr, w, h| {
        squircle_path(cr, 0.0, 0.0, w as f64, h as f64, modal_radius());
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.22);
        let _ = cr.fill();
    });
    area
}

/// Envuelve un botón con un fondo squircle que sigue su estado (normal, cursor encima, pulsado,
/// desactivado). `primary` usa el color de acento.
pub fn squircle_button(button: &gtk4::Button, primary: bool, dark: bool) -> Overlay {
    let bg = DrawingArea::builder().can_target(false).build();
    let btn = button.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let Some(btn) = btn.upgrade() else { return };
        let flags = btn.state_flags();
        let pressed = flags.contains(StateFlags::ACTIVE);
        let hover = flags.contains(StateFlags::PRELIGHT);
        let alpha_mul = if btn.is_sensitive() { 1.0 } else { 0.55 };
        squircle_path(cr, 0.0, 0.0, w as f64, h as f64, h as f64 * 0.5);
        if primary {
            let (r, g, b) = accent_color(area);
            let k = if pressed { 0.88 } else if hover { 1.06 } else { 1.0 };
            cr.set_source_rgba((r * k).min(1.0), (g * k).min(1.0), (b * k).min(1.0), alpha_mul);
        } else {
            let a = if pressed { 0.16 } else if hover { 0.11 } else { 0.07 };
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, (a + 0.05) * alpha_mul);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, a * alpha_mul);
            }
        }
        let _ = cr.fill();
    });
    let bg_c = bg.clone();
    button.connect_state_flags_changed(move |_, _| bg_c.queue_draw());
    let bg_c = bg.clone();
    button.connect_sensitive_notify(move |_| bg_c.queue_draw());
    let overlay = Overlay::builder().child(&bg).build();
    overlay.add_overlay(button);
    overlay.set_measure_overlay(button, true);
    overlay
}

/// Envuelve un campo de texto con un fondo squircle y el anillo de foco de acento.
pub fn squircle_entry(entry: &impl IsA<gtk4::Widget>, dark: bool) -> Overlay {
    let bg = DrawingArea::builder().can_target(false).build();
    let entry_w = entry.as_ref().downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let Some(entry) = entry_w.upgrade() else { return };
        let focused = entry.state_flags().contains(StateFlags::FOCUS_WITHIN);
        let (w, h) = (w as f64, h as f64);
        let ring = 3.0;
        let (x, y, iw, ih) = (ring, ring, w - 2.0 * ring, h - 2.0 * ring);
        if focused {
            let (r, g, b) = accent_color(area);
            squircle_path(cr, 0.0, 0.0, w, h, 11.0);
            cr.set_source_rgba(r, g, b, 0.45);
            let _ = cr.fill();
        }
        squircle_path(cr, x, y, iw, ih, 8.0);
        rgba(cr, if dark { (0.24, 0.24, 0.26, 1.0) } else { (1.0, 1.0, 1.0, 1.0) });
        let _ = cr.fill_preserve();
        cr.set_line_width(1.0);
        if focused {
            let (r, g, b) = accent_color(area);
            cr.set_source_rgba(r, g, b, 1.0);
        } else {
            rgba(cr, if dark { (1.0, 1.0, 1.0, 0.14) } else { (0.0, 0.0, 0.0, 0.12) });
        }
        let _ = cr.stroke();
    });
    let bg_c = bg.clone();
    entry.as_ref().connect_state_flags_changed(move |_, _| bg_c.queue_draw());
    let overlay = Overlay::builder().child(&bg).build();
    overlay.add_overlay(entry);
    overlay.set_measure_overlay(entry, true);
    overlay
}

/// Foto del usuario en los mismos sitios que Ajustes y la pantalla de bloqueo.
pub fn find_avatar(username: &str, home: &str) -> Option<PathBuf> {
    let greeter = Path::new(malus_de_common::config::GREETER_CACHE_DIR);
    [
        PathBuf::from("/var/lib/AccountsService/icons").join(username),
        greeter.join(format!("avatar-{username}.png")),
        greeter.join(format!("avatar-{username}.jpg")),
        greeter.join(format!("avatar-{username}.webp")),
        Path::new(home).join(".face"),
        Path::new(home).join(".face.icon"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// Avatar circular: la foto recortada al centro o, sin foto, la inicial sobre un degradado gris.
pub fn avatar(username: &str, full_name: &str, home: &str, size: i32) -> DrawingArea {
    let pixbuf = find_avatar(username, home).and_then(|p| {
        let pb = gtk4::gdk_pixbuf::Pixbuf::from_file(p).ok()?;
        Some(pb.apply_embedded_orientation().unwrap_or(pb))
    });
    let initial = full_name
        .chars()
        .next()
        .or_else(|| username.chars().next())
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    let area = DrawingArea::builder()
        .width_request(size)
        .height_request(size)
        .halign(Align::Center)
        .valign(Align::Center)
        .can_target(false)
        .build();
    area.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let r = w.min(h) * 0.5;
        let (cx, cy) = (w * 0.5, h * 0.5);
        let _ = cr.save();
        cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
        cr.clip();
        if let Some(pb) = pixbuf.as_ref() {
            let side = pb.width().min(pb.height()).max(1) as f64;
            let scale = 2.0 * r / side;
            cr.translate(cx - r, cy - r);
            cr.scale(scale, scale);
            let ox = (pb.width() as f64 - side) * 0.5;
            let oy = (pb.height() as f64 - side) * 0.5;
            cr.set_source_pixbuf(pb, -ox, -oy);
            let _ = cr.paint();
        } else {
            let grad = cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
            grad.add_color_stop_rgb(0.0, 0.62, 0.65, 0.71);
            grad.add_color_stop_rgb(1.0, 0.45, 0.48, 0.55);
            let _ = cr.set_source(&grad);
            let _ = cr.paint();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
            cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
            cr.set_font_size(r * 0.95);
            if let Ok(ext) = cr.text_extents(&initial) {
                cr.move_to(cx - ext.width() * 0.5 - ext.x_bearing(), cy - ext.height() * 0.5 - ext.y_bearing());
                let _ = cr.show_text(&initial);
            }
        }
        let _ = cr.restore();
    });
    area
}

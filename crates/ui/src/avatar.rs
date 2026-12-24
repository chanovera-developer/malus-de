//! Foto redonda del usuario, o su inicial.

use gtk4::prelude::*;
use gtk4::{cairo, gdk_pixbuf, Align, DrawingArea};
use std::path::{Path, PathBuf};

/// Foto del usuario en los mismos sitios que Ajustes y la pantalla de bloqueo.
pub fn find(username: &str, home: &str) -> Option<PathBuf> {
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

/// Círculo de `size` px con la foto recortada al centro o, sin foto, la inicial sobre gris.
pub fn new(username: &str, full_name: &str, home: &str, size: i32) -> DrawingArea {
    let pixbuf = find(username, home).and_then(|p| {
        let loaded = gdk_pixbuf::Pixbuf::from_file(p).ok()?;
        let pb = loaded.apply_embedded_orientation().unwrap_or(loaded);
        let side = pb.width().min(pb.height()).max(1);
        let square = pb.new_subpixbuf((pb.width() - side) / 2, (pb.height() - side) / 2, side, side);
        square.scale_simple(size * 2, size * 2, gdk_pixbuf::InterpType::Bilinear)
    });
    let name = if full_name.trim().is_empty() { username } else { full_name };
    let initial = name.trim().chars().next().unwrap_or('?').to_uppercase().to_string();
    let area = DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .halign(Align::Center)
        .valign(Align::Center)
        .can_target(false)
        .build();
    area.set_draw_func(move |_, cr, w, h| {
        let side = f64::from(w.min(h));
        cr.arc(f64::from(w) / 2.0, f64::from(h) / 2.0, side / 2.0, 0.0, std::f64::consts::TAU);
        cr.clip();
        if let Some(pb) = &pixbuf {
            cr.scale(side / f64::from(pb.width()), side / f64::from(pb.height()));
            cr.set_source_pixbuf(pb, 0.0, 0.0);
            let _ = cr.paint();
            return;
        }
        let grey = cairo::LinearGradient::new(0.0, 0.0, 0.0, side);
        grey.add_color_stop_rgb(0.0, 0.62, 0.65, 0.71);
        grey.add_color_stop_rgb(1.0, 0.45, 0.48, 0.55);
        let _ = cr.set_source(&grey);
        let _ = cr.paint();
        cr.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(side * 0.46);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        if let Ok(e) = cr.text_extents(&initial) {
            cr.move_to(f64::from(w) / 2.0 - e.width() / 2.0 - e.x_bearing(), f64::from(h) / 2.0 - e.height() / 2.0 - e.y_bearing());
            let _ = cr.show_text(&initial);
        }
    });
    area
}

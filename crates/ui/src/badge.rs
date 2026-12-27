//! Insignia squircle de color con un glifo blanco centrado, como las de las filas de Ajustes de
//! macOS (Wi-Fi, Bluetooth, VPN…).

use crate::shape;
use crate::tokens::Rgba;
use gtk4::prelude::*;
use gtk4::{Align, DrawingArea, Image, Overlay};

/// Degradado azul de las insignias de macOS, muestreado: (66, 144, 249) → (60, 132, 242).
pub const BLUE: (Rgba, Rgba) = (Rgba::new(0.259, 0.565, 0.976, 1.0), Rgba::new(0.235, 0.518, 0.949, 1.0));

/// Insignia azul ([`BLUE`]), la de Wi-Fi, Bluetooth, Red…
pub fn blue(size: i32, icon_name: &str, icon_px: i32, radius: f64) -> Overlay {
    badge(size, icon_name, icon_px, radius, BLUE.0, BLUE.1)
}

/// Insignia de `size` px con radio squircle `radius`, degradado vertical de `top` a `bottom` (un [`Rgba`] o un `(r, g, b)` opaco),
/// filo blanco tenue y el icono `icon_name` a `icon_px` en el centro. El glifo lleva la clase
/// `mui-badge-glyph` (blanco, en style.css).
pub fn badge(size: i32, icon_name: &str, icon_px: i32, radius: f64, top: impl Into<Rgba>, bottom: impl Into<Rgba>) -> Overlay {
    let badge = drawn(size, radius, top, bottom, |_, _| {});
    badge.add_overlay(
        &Image::builder()
            .icon_name(icon_name)
            .pixel_size(icon_px)
            .halign(Align::Center)
            .valign(Align::Center)
            .css_classes(["mui-badge-glyph"])
            .build(),
    );
    badge
}

/// Como [`badge`], con el glifo dibujado por `glyph` (recibe el lado) para los que llevan más de un color.
/// El filo de las claras es oscuro: en blanco no se distinguirían de la tarjeta.
pub fn drawn(
    size: i32,
    radius: f64,
    top: impl Into<Rgba>,
    bottom: impl Into<Rgba>,
    glyph: impl Fn(&gtk4::cairo::Context, f64) + 'static,
) -> Overlay {
    crate::style::ensure();
    let (top, bottom) = (top.into(), bottom.into());
    let light = top.r.min(top.g).min(top.b) > 0.9;
    let overlay = Overlay::builder().width_request(size).height_request(size).halign(Align::Center).valign(Align::Start).build();
    let bg = DrawingArea::builder().content_width(size).content_height(size).can_target(false).build();
    bg.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let grad = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        grad.add_color_stop_rgba(0.0, top.r, top.g, top.b, top.a);
        grad.add_color_stop_rgba(1.0, bottom.r, bottom.g, bottom.b, bottom.a);
        shape::squircle(cr, 0.5, 0.5, w - 1.0, h - 1.0, radius);
        let _ = cr.set_source(&grad);
        let _ = cr.fill_preserve();
        let (rim, alpha) = if light { (0.0, 0.14) } else { (1.0, 0.22) };
        cr.set_source_rgba(rim, rim, rim, alpha);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        glyph(cr, w);
    });
    overlay.set_child(Some(&bg));
    overlay
}

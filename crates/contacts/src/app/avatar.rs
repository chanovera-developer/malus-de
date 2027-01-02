//! Avatar circular de contacto: foto personalizada, monograma tipográfico o silueta,
//! con lente Liquid Glass circular estilo Centro de Control en la Vista Póster.

use super::glass_fx;
use base64::Engine;
use contacts_core::model::Contact;
use gtk4::cairo::{FontSlant, FontWeight, LinearGradient};
use gtk4::prelude::*;
use gtk4::DrawingArea;
use std::f64::consts::TAU;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AvatarStyle {
    /// Miniatura en la lista lateral (34 px, degradado azul-gris suave).
    ListRow,
    /// Póster grande en vista de lectura (138 px, cristal líquido del Centro de Control).
    Poster,
    /// Cabecera en modo edición (68 px, clicable para cambiar imagen).
    Editor,
    /// Silueta de muestra en Configuración → Plantilla (degradado azul-lavanda).
    Template,
}

/// Decodifica una imagen base64 a `gdk_pixbuf::Pixbuf` (o `None` si es inválida).
pub fn decode_photo(b64: &str) -> Option<gdk_pixbuf::Pixbuf> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()?;
    let loader = gdk_pixbuf::PixbufLoader::new();
    loader.write(&bytes).ok()?;
    loader.close().ok()?;
    loader.pixbuf()
}

/// Convierte un archivo de imagen del disco en PNG cuadrado (max 256×256) codificado en Base64.
pub fn encode_image_file(path: &std::path::Path) -> Result<String, String> {
    let pix = gdk_pixbuf::Pixbuf::from_file(path).map_err(|e| e.to_string())?;
    let w = pix.width();
    let h = pix.height();
    let side = w.min(h).max(1);
    let ox = (w - side) / 2;
    let oy = (h - side) / 2;
    let cropped = pix.new_subpixbuf(ox, oy, side, side);
    let target = side.min(256);
    let scaled = cropped
        .scale_simple(target, target, gdk_pixbuf::InterpType::Bilinear)
        .unwrap_or(cropped);
    let png = scaled.save_to_bufferv("png", &[]).map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(png))
}

/// Construye un `DrawingArea` circular con foto, monograma o silueta del contacto.
pub fn build_avatar(contact: &Contact, size: i32, style: AvatarStyle) -> DrawingArea {
    let initials = contact.initials();
    let is_company = contact.is_company;
    let palette_idx = contact.poster_palette;
    let pixbuf = contact.photo_b64.as_deref().and_then(decode_photo);

    let area = DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .build();

    area.set_draw_func(move |widget, cr, w, h| {
        let side = f64::from(w.min(h)).max(1.0);
        let ox = (f64::from(w) - side) * 0.5;
        let oy = (f64::from(h) - side) * 0.5;
        let r = side * 0.5;
        let cx = ox + r;
        let cy = oy + r;

        if style == AvatarStyle::Poster {
            // Contenedor circular con el mismo cristal Liquid Glass del Centro de Control:
            // lente refractiva + realce óptico + filo especular superior/inferior.
            let scale = f64::from(widget.scale_factor()).max(1.0);
            let _ = cr.save();
            cr.translate(ox, oy);
            glass_fx::paint_cc_glass_surface(
                cr,
                side,
                side,
                r,
                2.0,
                palette_idx,
                0.08,
                0.24,
                0.0,
                0.0,
                scale,
            );
            let _ = cr.restore();

            if let Some(ref pix) = pixbuf {
                // Foto recortada dentro del bisel de cristal, preservando el aro luminoso exterior.
                let inner_r = (r - 2.4).max(1.0);
                let _ = cr.save();
                cr.arc(cx, cy, inner_r, 0.0, TAU);
                cr.clip();
                let pw = f64::from(pix.width()).max(1.0);
                let ph = f64::from(pix.height()).max(1.0);
                let sc = ((inner_r * 2.0) / pw).max((inner_r * 2.0) / ph);
                cr.translate(cx - pw * sc * 0.5, cy - ph * sc * 0.5);
                cr.scale(sc, sc);
                cr.set_source_pixbuf(pix, 0.0, 0.0);
                let _ = cr.paint();
                let _ = cr.restore();

                // Re-aplicar filo especular superior/inferior sobre la foto para integrar el vidrio
                let rim = LinearGradient::new(ox, oy, ox, oy + side);
                rim.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.68);
                rim.add_color_stop_rgba(0.28, 1.0, 1.0, 1.0, 0.14);
                rim.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.0);
                rim.add_color_stop_rgba(0.76, 1.0, 1.0, 1.0, 0.14);
                rim.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.54);
                cr.arc(cx, cy, r - 1.1, 0.0, TAU);
                let _ = cr.set_source(&rim);
                cr.set_line_width(1.8);
                let _ = cr.stroke();
            } else {
                draw_glyph_content(cr, cx, cy, side, initials.as_deref(), is_company, true);
            }
            return;
        }

        let _ = cr.save();
        cr.arc(cx, cy, r - 0.5, 0.0, TAU);
        cr.clip();

        if style == AvatarStyle::Template {
            draw_template_silhouette(cr, cx, cy, side);
        } else if let Some(ref pix) = pixbuf {
            let pw = f64::from(pix.width()).max(1.0);
            let ph = f64::from(pix.height()).max(1.0);
            let sc = (side / pw).max(side / ph);
            let _ = cr.save();
            cr.translate(cx - pw * sc * 0.5, cy - ph * sc * 0.5);
            cr.scale(sc, sc);
            cr.set_source_pixbuf(pix, 0.0, 0.0);
            let _ = cr.paint();
            let _ = cr.restore();
        } else {
            let g = LinearGradient::new(ox, oy, ox, oy + side);
            g.add_color_stop_rgb(0.0, 0.635, 0.667, 0.741);
            g.add_color_stop_rgb(1.0, 0.525, 0.561, 0.643);
            let _ = cr.set_source(&g);
            cr.rectangle(ox, oy, side, side);
            let _ = cr.fill();
            draw_glyph_content(cr, cx, cy, side, initials.as_deref(), is_company, false);
        }
        let _ = cr.restore();
    });

    area
}

/// Cabeza y hombros blancos, con los hombros separados del borde del círculo.
fn draw_template_silhouette(cr: &gtk4::cairo::Context, cx: f64, cy: f64, side: f64) {
    let g = LinearGradient::new(cx, cy - side * 0.5, cx, cy + side * 0.5);
    g.add_color_stop_rgb(0.0, 0.725, 0.796, 0.894);
    g.add_color_stop_rgb(1.0, 0.541, 0.565, 0.769);
    let _ = cr.set_source(&g);
    let _ = cr.paint();

    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.arc(cx, cy - side * 0.117, side * 0.188, 0.0, TAU);
    let _ = cr.fill();

    let _ = cr.save();
    cr.arc(cx, cy, side * 0.435, 0.0, TAU);
    cr.clip();
    cr.translate(cx, cy + side * 0.318);
    cr.scale(side * 0.33, side * 0.17);
    cr.arc(0.0, 0.0, 1.0, 0.0, TAU);
    let _ = cr.fill();
    let _ = cr.restore();
}

fn draw_glyph_content(
    cr: &gtk4::cairo::Context,
    cx: f64,
    cy: f64,
    side: f64,
    initials: Option<&str>,
    is_company: bool,
    poster: bool,
) {
    if let Some(mono) = initials {
        let weight = if poster {
            FontWeight::Normal
        } else {
            FontWeight::Bold
        };
        cr.select_font_face("Sans", FontSlant::Normal, weight);
        let font_px = if mono.chars().count() == 1 {
            side * 0.48
        } else {
            side * 0.40
        };
        cr.set_font_size(font_px);
        cr.set_source_rgba(1.0, 1.0, 1.0, if poster { 0.96 } else { 0.98 });
        if let Ok(ext) = cr.text_extents(mono) {
            let tx = cx - ext.width() * 0.5 - ext.x_bearing();
            let ty = cy - ext.height() * 0.5 - ext.y_bearing();
            cr.move_to(tx, ty);
            let _ = cr.show_text(mono);
        }
    } else if is_company {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.92);
        let bw = side * 0.34;
        let bh = side * 0.46;
        cr.rectangle(cx - bw * 0.5, cy - bh * 0.46, bw, bh);
        let _ = cr.fill();
    } else {
        let _ = cr.save();
        cr.arc(cx, cy, side * 0.49, 0.0, TAU);
        cr.clip();
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.92);
        cr.arc(cx, cy - side * 0.12, side * 0.18, 0.0, TAU);
        let _ = cr.fill();
        cr.arc(cx, cy + side * 0.44, side * 0.36, 0.0, TAU);
        let _ = cr.fill();
        let _ = cr.restore();
    }
}

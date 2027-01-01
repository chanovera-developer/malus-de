//! Icono de una app como en el Dock: una baldosa squircle. Los que ya son un cuadro relleno se recortan
//! con la forma del sistema; los de silueta libre van sobre el papel elegido en Apariencia.

use crate::shape;
use crate::tokens::Rgba;
use gtk4::cairo::{Context, Extend, Filter, Format, ImageSurface, LinearGradient};
use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use malus_de_common::icon_tile::{
    dynamic_tile_kind, is_contacts_leather_backdrop_icon, is_predominantly_light, solid_tile,
    style_dynamic_tile_bgra, DynamicTileKind, Paper,
};

/// Radio de la baldosa respecto a su lado, el del Dock.
const RADIUS: f64 = 22.0 / 48.0;
/// Lo que ocupa dentro de la baldosa un icono de silueta libre.
const GLYPH: f64 = 0.80;

/// La baldosa de `pixbuf`, de `side` píxeles, con `pad` más a cada lado para su sombra. Se puede
/// llamar desde cualquier hilo.
pub fn tile(pixbuf: &Pixbuf, side: i32, pad: i32, paper: &Paper, dark: bool) -> Option<gdk::Texture> {
    render_tile(pixbuf, side, pad, dark, false, None, |_, _, _, _, _, _| *paper)
}

/// Igual que [`tile`], pero calcula automáticamente el fondo del contenedor igual que el Dock
/// (azul Malus para iconos claros en modo claro, amarillo ámbar para Notas, cuero coñac con
/// costura para Contactos, tintado dinámico para Branches/Ajustes/Contraseñas, oscuro en modo
/// oscuro y estilos de Ajustes › Aspecto).
pub fn tile_for_app(
    pixbuf: &Pixbuf,
    icon_name: &str,
    side: i32,
    pad: i32,
    dark: bool,
) -> Option<gdk::Texture> {
    let stitched = is_contacts_leather_backdrop_icon(icon_name);
    let dyn_kind = dynamic_tile_kind(icon_name);
    render_tile(
        pixbuf,
        side,
        pad,
        dark,
        stitched,
        dyn_kind,
        |pixels, w, h, channels, stride, has_alpha| {
            let predominantly_light = is_predominantly_light(pixels, w, h, channels, stride, has_alpha);
            Paper::for_app_icon(icon_name, dark, predominantly_light)
        },
    )
}

fn render_tile(
    pixbuf: &Pixbuf,
    side: i32,
    pad: i32,
    dark: bool,
    stitched: bool,
    dyn_kind: Option<DynamicTileKind>,
    paper_for: impl FnOnce(&[u8], usize, usize, usize, usize, bool) -> Paper,
) -> Option<gdk::Texture> {
    let surface = ImageSurface::create(Format::ARgb32, side + 2 * pad, side + 2 * pad).ok()?;
    {
        let cr = Context::new(&surface).ok()?;
        let s = f64::from(side);
        cr.translate(f64::from(pad), f64::from(pad));
        if pad > 0 {
            shape::soft_shadow(&cr, 0.0, 0.0, s, s, s * RADIUS, f64::from(pad) * 0.8);
        }
        cr.save().ok()?;
        let pixels = pixbuf.read_pixel_bytes();
        let (w, h) = (pixbuf.width(), pixbuf.height());
        let channels = pixbuf.n_channels() as usize;
        let stride = pixbuf.rowstride() as usize;
        let has_alpha = pixbuf.has_alpha();
        shape::squircle(&cr, 0.0, 0.0, s, s, s * RADIUS);
        if let Some(t) = solid_tile(&pixels, w as usize, h as usize, channels, stride, has_alpha) {
            let (tw, th) = (t.width as i32, t.height as i32);
            let bgra = if let Some(kind) = dyn_kind {
                style_dynamic_tile_bgra(kind, &t.bgra, dark)
            } else {
                t.bgra
            };
            let image = ImageSurface::create_for_data(bgra, Format::ARgb32, tw, th, tw * 4).ok()?;
            cr.clip();
            cr.scale(s / f64::from(tw), s / f64::from(th));
            cr.set_source_surface(&image, 0.0, 0.0).ok()?;
            cr.source().set_extend(Extend::Pad);
            cr.source().set_filter(Filter::Good);
            cr.paint().ok()?;
        } else {
            let paper = paper_for(&pixels, w as usize, h as usize, channels, stride, has_alpha);
            paint_paper(&cr, &paper, s)?;
            if stitched {
                paint_contacts_stitching(&cr, s, dark);
            }
            let scale = s * GLYPH / f64::from(w.max(h).max(1));
            cr.translate((s - f64::from(w) * scale) / 2.0, (s - f64::from(h) * scale) / 2.0);
            cr.scale(scale, scale);
            cr.set_source_pixbuf(pixbuf, 0.0, 0.0);
            cr.source().set_filter(Filter::Good);
            cr.paint().ok()?;
        }
        cr.restore().ok()?;
        // Sin filo, una baldosa blanca se pierde sobre un fondo blanco.
        let ink = if dark { Rgba::new(1.0, 1.0, 1.0, 0.10) } else { Rgba::new(0.0, 0.0, 0.0, 0.09) };
        shape::hairline(&cr, 0.0, 0.0, s, s, s * RADIUS, ink);
    }
    texture(surface)
}

/// Rellena el trazo actual con el papel y lo descarta.
fn paint_paper(cr: &Context, paper: &Paper, side: f64) -> Option<()> {
    let fill = LinearGradient::new(0.0, 0.0, 0.0, side);
    for (at, [r, g, b, a]) in [0.0, 1.0].into_iter().zip(paper.fill) {
        fill.add_color_stop_rgba(at, r, g, b, a);
    }
    cr.set_source(&fill).ok()?;
    cr.fill_preserve().ok()?;
    if let Some(top) = paper.sheen {
        let sheen = LinearGradient::new(0.0, 0.0, 0.0, side);
        for (at, a) in [(0.0, top), (0.5, 0.04), (1.0, 0.0)] {
            sheen.add_color_stop_rgba(at, 1.0, 1.0, 1.0, a);
        }
        cr.set_source(&sheen).ok()?;
        cr.fill_preserve().ok()?;
    }
    if let Some(alpha) = paper.border {
        cr.set_source_rgba(1.0, 1.0, 1.0, alpha);
        cr.set_line_width(1.0);
        cr.stroke_preserve().ok()?;
    }
    cr.new_path();
    Some(())
}

/// Pespunte perimetral concéntrico y lomo sutil de Contactos sobre la baldosa squircle.
fn paint_contacts_stitching(cr: &Context, side: f64, dark: bool) {
    if side < 16.0 {
        return;
    }
    let _ = cr.save();
    shape::squircle(cr, 0.0, 0.0, side, side, side * RADIUS);
    cr.clip();

    let spine_w = side * (54.0 / 512.0);
    let spine_x = side * (48.0 / 512.0);
    let spine = LinearGradient::new(0.0, 0.0, spine_w, 0.0);
    spine.add_color_stop_rgba(0.0, 0.0, 0.0, 0.0, 0.24);
    spine.add_color_stop_rgba(0.6, 0.0, 0.0, 0.0, 0.09);
    spine.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.0);
    let _ = cr.set_source(&spine);
    cr.rectangle(0.0, 0.0, spine_w, side);
    let _ = cr.fill();

    cr.set_line_width((side * (2.2 / 512.0)).max(0.75));
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.22);
    cr.move_to(spine_x, 0.0);
    cr.line_to(spine_x, side);
    let _ = cr.stroke();
    cr.set_source_rgba(1.0, 0.94, 0.88, 0.16);
    cr.move_to(spine_x + (side * (2.4 / 512.0)).max(0.9), 0.0);
    cr.line_to(spine_x + (side * (2.4 / 512.0)).max(0.9), side);
    let _ = cr.stroke();

    let inset = (side * (15.0 / 512.0)).max(2.0);
    let inner = (side - 2.0 * inset).max(4.0);
    let stitch_r = (side * RADIUS - inset).max(2.0);
    let dash_on = (side * (18.0 / 512.0)).max(2.4);
    let dash_off = (side * (14.0 / 512.0)).max(2.0);
    let stroke_w = (side * (4.8 / 512.0)).max(1.1);
    let groove_off = (side * (2.0 / 512.0)).max(0.5);

    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_dash(&[dash_on, dash_off], 0.0);

    shape::squircle(cr, inset, inset + groove_off, inner, inner, stitch_r);
    cr.set_source_rgba(0.12, 0.05, 0.02, 0.36);
    cr.set_line_width(stroke_w * 1.15);
    let _ = cr.stroke();

    shape::squircle(cr, inset, inset, inner, inner, stitch_r);
    let style_idx = malus_de_common::config::load_icon_widget_style_index();
    if !dark && style_idx == 0 {
        cr.set_source_rgba(1.0, 0.94, 0.87, 0.66);
    } else {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.44);
    }
    cr.set_line_width(stroke_w);
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// `pixbuf` recortado al centro para llenar `width` × `height` píxeles, con esquinas squircle de
/// radio `radius`. Se puede llamar desde cualquier hilo.
pub fn cover(pixbuf: &Pixbuf, width: i32, height: i32, radius: f64) -> Option<gdk::Texture> {
    let surface = ImageSurface::create(Format::ARgb32, width, height).ok()?;
    {
        let cr = Context::new(&surface).ok()?;
        let (w, h) = (f64::from(width), f64::from(height));
        let (iw, ih) = (f64::from(pixbuf.width().max(1)), f64::from(pixbuf.height().max(1)));
        let scale = (w / iw).max(h / ih);
        shape::squircle(&cr, 0.0, 0.0, w, h, radius);
        cr.clip();
        cr.translate((w - iw * scale) / 2.0, (h - ih * scale) / 2.0);
        cr.scale(scale, scale);
        cr.set_source_pixbuf(pixbuf, 0.0, 0.0);
        cr.source().set_filter(Filter::Good);
        cr.source().set_extend(Extend::Pad);
        cr.paint().ok()?;
    }
    texture(surface)
}

fn texture(surface: ImageSurface) -> Option<gdk::Texture> {
    let (w, h, stride) = (surface.width(), surface.height(), surface.stride());
    let data = surface.take_data().ok()?;
    let bytes = glib::Bytes::from_owned(data.to_vec());
    // El formato por defecto de GDK es el ARGB32 premultiplicado de Cairo.
    Some(gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::B8g8r8a8Premultiplied, &bytes, stride as usize).upcast())
}

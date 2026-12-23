//! Decodificación acotada de imágenes rasterizadas no confiables con `gdk_pixbuf::PixbufLoader`
//! (excluyendo SVG/XML, ADR 0024 M8).

use malus_de_common::sandbox::{
    detect_safe_raster_mime, MAX_UNTRUSTED_IMAGE_BYTES, MAX_UNTRUSTED_IMAGE_DIM,
    MAX_UNTRUSTED_IMAGE_PIXELS,
};
use std::fs;
use std::io::Read;
use std::path::Path;

/// Modo de ajuste al decodificar miniaturas acotadas de imágenes no confiables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbnailFit {
    /// Ajusta la imagen dentro de un cuadrado `target_px × target_px` (sin ampliar).
    FitInside,
    /// Escala para que el lado corto sea al menos `target_px` (sin ampliar), útil antes de recortar a cuadrado.
    CoverShortSide,
    /// Mantiene las dimensiones originales sin escalar (solo aplica límites de seguridad).
    Original,
}

/// Decodifica una imagen rasterizada no confiable desde memoria usando `PixbufLoader::with_mime_type`
/// (excluyendo SVG/XML) y acotando dimensiones/píxeles antes de asignar el búfer (ADR 0024, M8).
/// Devuelve `(pixbuf, ancho_original, alto_original)`.
pub fn decode_untrusted_image_bytes(
    bytes: &[u8],
    target_px: i32,
    fit: ThumbnailFit,
) -> Option<(gtk4::gdk_pixbuf::Pixbuf, i32, i32)> {
    use gtk4::gdk_pixbuf::prelude::PixbufLoaderExt;
    use gtk4::gdk_pixbuf::PixbufLoader;
    use std::cell::Cell;
    use std::rc::Rc;

    if bytes.is_empty() || (bytes.len() as u64) > MAX_UNTRUSTED_IMAGE_BYTES {
        return None;
    }
    let mime = detect_safe_raster_mime(bytes)?;
    let loader = PixbufLoader::with_mime_type(mime).ok()?;
    let original = Rc::new(Cell::new((0i32, 0i32)));
    let rejected = Rc::new(Cell::new(false));
    {
        let original = original.clone();
        let rejected = rejected.clone();
        loader.connect_size_prepared(move |l, w, h| {
            original.set((w, h));
            let pixels = u64::try_from(w)
                .ok()
                .and_then(|wu| u64::try_from(h).ok().and_then(|hu| wu.checked_mul(hu)));
            if w <= 0
                || h <= 0
                || w > MAX_UNTRUSTED_IMAGE_DIM
                || h > MAX_UNTRUSTED_IMAGE_DIM
                || pixels.is_none_or(|p| p > MAX_UNTRUSTED_IMAGE_PIXELS)
            {
                rejected.set(true);
                l.set_size(1, 1);
                return;
            }
            match fit {
                ThumbnailFit::FitInside if target_px > 0 => {
                    let scale = (target_px as f64 / w.max(h) as f64).min(1.0);
                    let nw = ((w as f64 * scale).round() as i32).max(1);
                    let nh = ((h as f64 * scale).round() as i32).max(1);
                    l.set_size(nw, nh);
                }
                ThumbnailFit::CoverShortSide if target_px > 0 => {
                    let scale = (target_px as f64 / w.min(h).max(1) as f64).min(1.0);
                    let nw = ((w as f64 * scale).round() as i32).max(1).min(target_px * 8);
                    let nh = ((h as f64 * scale).round() as i32).max(1).min(target_px * 8);
                    l.set_size(nw, nh);
                }
                _ => {}
            }
        });
    }
    let fed = loader.write(bytes).is_ok();
    let closed = loader.close().is_ok();
    if !(fed && closed) || rejected.get() {
        return None;
    }
    let pixbuf = loader.pixbuf()?;
    let (ow, oh) = original.get();
    if ow <= 0 || oh <= 0 {
        return None;
    }
    Some((pixbuf, ow, oh))
}

/// Lee un archivo regular local con tope estricto de bytes y lo decodifica con
/// [`decode_untrusted_image_bytes`], bloqueando dispositivos especiales (`/dev/zero`, FIFOs) y SVG.
pub fn decode_untrusted_image_file(
    path: &Path,
    target_px: i32,
    max_file_bytes: u64,
    fit: ThumbnailFit,
) -> Option<(gtk4::gdk_pixbuf::Pixbuf, i32, i32)> {
    let limit = max_file_bytes.min(MAX_UNTRUSTED_IMAGE_BYTES);
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    if (bytes.len() as u64) > limit {
        return None;
    }
    decode_untrusted_image_bytes(&bytes, target_px, fit)
}

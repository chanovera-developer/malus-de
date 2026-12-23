//! Renderizado GPU nativo del fondo de pantalla dentro de `malus-de-compositor` (ADR 0026).
//!
//! Dibuja `WallpaperConfig` (`Image`, `DynamicPair`, `Gradient` Aurora oscuro/claro y
//! `SolidColor`) con todos los modos de ajuste (`Fill`, `Fit`, `Stretch`, `Center`, `Tile`)
//! directamente en el `GlesFrame` justo después de `frame.clear` y antes de `lower_elements`.
//! La decodificación de disco (PNG/JPEG/WebP/SVG con orientación EXIF vía `gdk-pixbuf`) se
//! ejecuta en un hilo de fondo para no bloquear nunca los commits DRM.

use malus_de_common::config::{
    default_bundled_wallpaper_path, WallpaperConfig, WallpaperFitMode, WallpaperMode,
};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::gles::{GlesFrame, GlesRenderer, GlesTexture};
use smithay::backend::renderer::{Color32F, Frame, ImportMem, Texture};
use smithay::utils::{Buffer, Physical, Point, Rectangle, Size, Transform};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tracing::{info, warn};

/// Lado máximo al decodificar imágenes de fondo para evitar texturas descomunales en GPU.
const MAX_WALLPAPER_TEX_SIDE: i32 = 4096;
/// Color de relleno detrás de modos `Fit` / `Center` (`#0D1424`).
const BACKDROP_FILL: Color32F = Color32F::new(13.0 / 255.0, 20.0 / 255.0, 36.0 / 255.0, 1.0);

enum DecodedKind {
    Solid(Color32F),
    Pixels {
        width: i32,
        height: i32,
        fourcc: Fourcc,
        bytes: Vec<u8>,
        fit: WallpaperFitMode,
    },
}

struct DecodedWallpaper {
    generation: u64,
    kind: DecodedKind,
}

enum ActiveWallpaper {
    Empty,
    Solid(Color32F),
    Texture {
        texture: GlesTexture,
        fit: WallpaperFitMode,
    },
}

/// Estado GPU compartido del fondo de pantalla dentro del backend del compositor.
pub struct CompositorWallpaper {
    active: ActiveWallpaper,
    /// Cambia cada vez que cambia lo que se pinta.
    version: u64,
    last_revision: Option<u64>,
    last_dark: Option<bool>,
    /// Tamaños de pantalla para los que se decodificó la imagen, sin repetir y ordenados.
    last_outputs: Vec<(i32, i32)>,
    generation: u64,
    pending: Arc<Mutex<Option<DecodedWallpaper>>>,
    has_pending: Arc<AtomicBool>,
}

impl Default for CompositorWallpaper {
    fn default() -> Self {
        Self::new()
    }
}

impl CompositorWallpaper {
    pub fn new() -> Self {
        Self {
            active: ActiveWallpaper::Empty,
            version: 0,
            last_revision: None,
            last_dark: None,
            last_outputs: Vec::new(),
            generation: 0,
            pending: Arc::new(Mutex::new(None)),
            has_pending: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Dispara la carga en hilo de fondo si cambió la revisión, el tema o el tamaño de las
    /// pantallas (la imagen se reduce a lo que ellas necesitan), y sube la textura lista a
    /// `renderer`. Devuelve `true` cuando cambió lo que se pinta (para invalidar
    /// `background_dirty` y refrescar el desenfoque `GaussianBlur`).
    pub fn sync(
        &mut self,
        renderer: &mut GlesRenderer,
        revision: u64,
        is_dark: bool,
        output_sizes: &[Size<i32, Physical>],
    ) -> bool {
        let mut outputs: Vec<(i32, i32)> = output_sizes
            .iter()
            .filter(|s| s.w > 0 && s.h > 0)
            .map(|s| (s.w, s.h))
            .collect();
        outputs.sort_unstable();
        outputs.dedup();
        // Sin pantallas (todas desconectadas) se conserva lo cargado.
        let outputs_changed = !outputs.is_empty() && outputs != self.last_outputs;
        if self.last_revision != Some(revision)
            || self.last_dark != Some(is_dark)
            || outputs_changed
        {
            self.last_revision = Some(revision);
            self.last_dark = Some(is_dark);
            if outputs_changed {
                self.last_outputs = outputs;
            }
            let outputs = self.last_outputs.clone();
            self.generation = self.generation.wrapping_add(1);
            let gen = self.generation;
            let pending = self.pending.clone();
            let flag = self.has_pending.clone();
            std::thread::Builder::new()
                .name("malus-wp-decode".to_string())
                .spawn(move || {
                    let decoded = load_wallpaper_cpu(is_dark, &outputs);
                    if let Ok(mut slot) = pending.lock() {
                        *slot = Some(DecodedWallpaper {
                            generation: gen,
                            kind: decoded,
                        });
                        flag.store(true, Ordering::Release);
                    }
                    // Decodificar deja decenas de MB libres en el montón: devolverlos al sistema
                    // cuando el fotograma siguiente ya haya subido la textura.
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    malus_de_common::memory::release_free_heap();
                })
                .ok();
        }

        if !self.has_pending.load(Ordering::Acquire) {
            return false;
        }
        let Ok(mut slot) = self.pending.try_lock() else {
            return false;
        };
        let Some(decoded) = slot.take() else {
            self.has_pending.store(false, Ordering::Release);
            return false;
        };
        self.has_pending.store(false, Ordering::Release);
        drop(slot);

        if decoded.generation != self.generation {
            return false;
        }

        match decoded.kind {
            DecodedKind::Solid(color) => {
                self.active = ActiveWallpaper::Solid(color);
                self.version += 1;
                info!("🖼️ [Wallpaper GPU] Color sólido aplicado");
                true
            }
            DecodedKind::Pixels {
                width,
                height,
                fourcc,
                bytes,
                fit,
            } => match renderer.import_memory(&bytes, fourcc, Size::from((width, height)), false) {
                Ok(texture) => {
                    self.active = ActiveWallpaper::Texture { texture, fit };
                    self.version += 1;
                    info!(
                        "🖼️ [Wallpaper GPU] Textura cargada ({}x{}, modo {:?})",
                        width, height, fit
                    );
                    true
                }
                Err(err) => {
                    warn!("❌ [Wallpaper GPU] Error subiendo textura a GLES: {err:?}");
                    false
                }
            },
        }
    }

    /// Versión de lo que se pinta: si no cambia, el fondo tampoco.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Pinta el fondo en el `frame` para la salida de tamaño físico `output_size`.
    pub fn render(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        output_size: Size<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
    ) {
        if output_size.w <= 0 || output_size.h <= 0 {
            return;
        }
        match &self.active {
            ActiveWallpaper::Empty => {}
            ActiveWallpaper::Solid(color) => {
                let _ = frame.clear(*color, damage);
            }
            ActiveWallpaper::Texture { texture, fit } => {
                let tex_size = texture.size();
                if tex_size.w <= 0 || tex_size.h <= 0 {
                    return;
                }
                match fit {
                    WallpaperFitMode::Fill => {
                        let (src, dst) = compute_fill_rects(tex_size, output_size);
                        let _ = frame.render_texture_from_to(
                            texture,
                            src,
                            dst,
                            &[Rectangle::from_size(dst.size)],
                            &[],
                            Transform::Normal,
                            1.0,
                            None,
                            &[],
                        );
                    }
                    WallpaperFitMode::Stretch => {
                        let src = Rectangle::from_size(tex_size).to_f64();
                        let dst = Rectangle::from_size(output_size);
                        let _ = frame.render_texture_from_to(
                            texture,
                            src,
                            dst,
                            &[Rectangle::from_size(dst.size)],
                            &[],
                            Transform::Normal,
                            1.0,
                            None,
                            &[],
                        );
                    }
                    WallpaperFitMode::Fit => {
                        let _ = frame.clear(BACKDROP_FILL, damage);
                        let (src, dst) = compute_fit_rects(tex_size, output_size);
                        let _ = frame.render_texture_from_to(
                            texture,
                            src,
                            dst,
                            &[Rectangle::from_size(dst.size)],
                            &[],
                            Transform::Normal,
                            1.0,
                            None,
                            &[],
                        );
                    }
                    WallpaperFitMode::Center => {
                        let _ = frame.clear(BACKDROP_FILL, damage);
                        let (src, dst) = compute_center_rects(tex_size, output_size);
                        let _ = frame.render_texture_from_to(
                            texture,
                            src,
                            dst,
                            &[Rectangle::from_size(dst.size)],
                            &[],
                            Transform::Normal,
                            1.0,
                            None,
                            &[],
                        );
                    }
                }
            }
        }
    }
}

fn malus_config_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config/malus-de")
}

fn parse_hex_color(hex: &str) -> Option<(f32, f32, f32)> {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
    Some((r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0))
}

/// Tamaño al que reducir una imagen de `(w, h)` para que cubra sin ampliarse todas las
/// `outputs` con el ajuste `fit`. Nunca la agranda ni pasa de [`MAX_WALLPAPER_TEX_SIDE`].
fn texture_size_for(
    (w, h): (i32, i32),
    fit: WallpaperFitMode,
    outputs: &[(i32, i32)],
) -> (i32, i32) {
    let (wf, hf) = (f64::from(w.max(1)), f64::from(h.max(1)));
    // Proporción de la imagen que pide cada pantalla en cada eje; manda la más exigente.
    let (sx, sy) = outputs
        .iter()
        .map(|&(ow, oh)| {
            let (rx, ry) = (f64::from(ow) / wf, f64::from(oh) / hf);
            match fit {
                WallpaperFitMode::Fill => (rx.max(ry), rx.max(ry)),
                WallpaperFitMode::Fit => (rx.min(ry), rx.min(ry)),
                WallpaperFitMode::Stretch => (rx, ry),
                // Se muestra a tamaño real.
                WallpaperFitMode::Center => (1.0, 1.0),
            }
        })
        .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)))
        .unwrap_or((1.0, 1.0));
    let (tw, th) = (wf * sx.min(1.0), hf * sy.min(1.0));
    let cap = (f64::from(MAX_WALLPAPER_TEX_SIDE) / tw.max(th)).min(1.0);
    (
        ((tw * cap).round() as i32).max(1),
        ((th * cap).round() as i32).max(1),
    )
}

fn decode_image_rgba(
    path: &Path,
    fit: WallpaperFitMode,
    outputs: &[(i32, i32)],
) -> Option<(i32, i32, Vec<u8>)> {
    let raw = gdk_pixbuf::Pixbuf::from_file(path).ok()?;
    let mut pb = raw.apply_embedded_orientation().unwrap_or(raw);
    let (w, h) = (pb.width(), pb.height());
    if w <= 0 || h <= 0 {
        return None;
    }
    let (nw, nh) = texture_size_for((w, h), fit, outputs);
    if (nw, nh) != (w, h) {
        if let Some(scaled) = pb.scale_simple(nw, nh, gdk_pixbuf::InterpType::Bilinear) {
            pb = scaled;
        }
    }
    if !pb.has_alpha() {
        pb = pb.add_alpha(false, 0, 0, 0).ok()?;
    }
    let w = pb.width();
    let h = pb.height();
    let rowstride = pb.rowstride() as usize;
    let src = unsafe { pb.pixels() };
    let tight_row = (w as usize) * 4;
    let mut out = Vec::with_capacity(tight_row * (h as usize));
    for y in 0..(h as usize) {
        let start = y * rowstride;
        out.extend_from_slice(&src[start..start + tight_row]);
    }
    Some((w, h, out))
}

fn build_aurora_gradient_argb(is_dark: bool) -> DecodedKind {
    let (w, h) = (512, 320);
    if let Ok(surface) = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h) {
        if let Ok(cr) = cairo::Context::new(&surface) {
            let cx = w as f64 * 0.35;
            let cy = h as f64 * 0.25;
            let radius = (w as f64 - cx).hypot(h as f64 - cy);
            let grad = cairo::RadialGradient::new(cx, cy, 0.0, cx, cy, radius);
            if is_dark {
                grad.add_color_stop_rgba(0.0, 0x2e as f64 / 255.0, 0x10 as f64 / 255.0, 0x65 as f64 / 255.0, 1.0);
                grad.add_color_stop_rgba(0.35, 0x17 as f64 / 255.0, 0x25 as f64 / 255.0, 0x54 as f64 / 255.0, 1.0);
                grad.add_color_stop_rgba(0.70, 0x0f as f64 / 255.0, 0x17 as f64 / 255.0, 0x2a as f64 / 255.0, 1.0);
                grad.add_color_stop_rgba(1.0, 0x0d as f64 / 255.0, 0x15 as f64 / 255.0, 0x26 as f64 / 255.0, 1.0);
            } else {
                grad.add_color_stop_rgba(0.0, 0x7c as f64 / 255.0, 0xb8 as f64 / 255.0, 0xff as f64 / 255.0, 1.0);
                grad.add_color_stop_rgba(0.38, 0x4f as f64 / 255.0, 0x8a as f64 / 255.0, 0xe8 as f64 / 255.0, 1.0);
                grad.add_color_stop_rgba(0.72, 0x5a as f64 / 255.0, 0x67 as f64 / 255.0, 0xd8 as f64 / 255.0, 1.0);
                grad.add_color_stop_rgba(1.0, 0x2d as f64 / 255.0, 0x3a as f64 / 255.0, 0x8c as f64 / 255.0, 1.0);
            }
            let _ = cr.set_source(&grad);
            let _ = cr.paint();
            drop(cr);
            if let Ok(data) = surface.take_data() {
                return DecodedKind::Pixels {
                    width: w,
                    height: h,
                    fourcc: Fourcc::Argb8888,
                    bytes: data.to_vec(),
                    fit: WallpaperFitMode::Stretch,
                };
            }
        }
    }
    DecodedKind::Solid(BACKDROP_FILL)
}

fn find_legacy_wallpaper_image(dir: &Path) -> Option<PathBuf> {
    for ext in ["png", "jpg", "jpeg", "webp", "svg"] {
        let p = dir.join(format!("wallpaper.{ext}"));
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn load_wallpaper_cpu(is_dark: bool, outputs: &[(i32, i32)]) -> DecodedKind {
    let dir = malus_config_dir();
    let cfg_path = dir.join("wallpaper.toml");
    if cfg_path.is_file() {
        let cfg = WallpaperConfig::load_in(&dir);
        match cfg.mode {
            WallpaperMode::SolidColor => {
                let (r, g, b) = parse_hex_color(&cfg.color_hex)
                    .unwrap_or((0x4D as f32 / 255.0, 0xA6 as f32 / 255.0, 0xC2 as f32 / 255.0));
                return DecodedKind::Solid(Color32F::new(r, g, b, 1.0));
            }
            WallpaperMode::Gradient => {
                return build_aurora_gradient_argb(is_dark);
            }
            WallpaperMode::DynamicPair => {
                let chosen = if is_dark {
                    cfg.dark_image_path.as_deref()
                } else {
                    cfg.light_image_path.as_deref()
                };
                if let Some(p) = chosen.map(Path::new).filter(|p| p.is_file()) {
                    if let Some((w, h, bytes)) = decode_image_rgba(p, cfg.fit_mode, outputs) {
                        return DecodedKind::Pixels {
                            width: w,
                            height: h,
                            fourcc: Fourcc::Abgr8888,
                            bytes,
                            fit: cfg.fit_mode,
                        };
                    }
                }
            }
            WallpaperMode::Image => {
                if let Some(p) = cfg
                    .image_path
                    .as_deref()
                    .map(Path::new)
                    .filter(|p| p.is_file())
                {
                    if let Some((w, h, bytes)) = decode_image_rgba(p, cfg.fit_mode, outputs) {
                        return DecodedKind::Pixels {
                            width: w,
                            height: h,
                            fourcc: Fourcc::Abgr8888,
                            bytes,
                            fit: cfg.fit_mode,
                        };
                    }
                }
            }
        }
    }

    if let Some(p) = find_legacy_wallpaper_image(&dir) {
        if let Some((w, h, bytes)) = decode_image_rgba(&p, WallpaperFitMode::Fill, outputs) {
            return DecodedKind::Pixels {
                width: w,
                height: h,
                fourcc: Fourcc::Abgr8888,
                bytes,
                fit: WallpaperFitMode::Fill,
            };
        }
    }

    if dir.join(".wallpaper-gradient").is_file() {
        return build_aurora_gradient_argb(is_dark);
    }

    if let Some(bundled) = default_bundled_wallpaper_path() {
        if let Some((w, h, bytes)) = decode_image_rgba(&bundled, WallpaperFitMode::Fill, outputs) {
            return DecodedKind::Pixels {
                width: w,
                height: h,
                fourcc: Fourcc::Abgr8888,
                bytes,
                fit: WallpaperFitMode::Fill,
            };
        }
    }

    build_aurora_gradient_argb(is_dark)
}

pub(crate) fn compute_fill_rects(
    tex_size: Size<i32, Buffer>,
    out_size: Size<i32, Physical>,
) -> (Rectangle<f64, Buffer>, Rectangle<i32, Physical>) {
    let tw = tex_size.w.max(1) as f64;
    let th = tex_size.h.max(1) as f64;
    let ow = out_size.w.max(1) as f64;
    let oh = out_size.h.max(1) as f64;
    let tex_aspect = tw / th;
    let out_aspect = ow / oh;
    let (sx, sy, sw, sh) = if tex_aspect > out_aspect {
        let crop_w = th * out_aspect;
        ((tw - crop_w) * 0.5, 0.0, crop_w, th)
    } else {
        let crop_h = tw / out_aspect;
        (0.0, (th - crop_h) * 0.5, tw, crop_h)
    };
    (
        Rectangle::new(Point::from((sx, sy)), Size::from((sw, sh))),
        Rectangle::from_size(out_size),
    )
}

pub(crate) fn compute_fit_rects(
    tex_size: Size<i32, Buffer>,
    out_size: Size<i32, Physical>,
) -> (Rectangle<f64, Buffer>, Rectangle<i32, Physical>) {
    let tw = tex_size.w.max(1) as f64;
    let th = tex_size.h.max(1) as f64;
    let ow = out_size.w.max(1) as f64;
    let oh = out_size.h.max(1) as f64;
    let scale = (ow / tw).min(oh / th);
    let dw = (tw * scale).round().max(1.0) as i32;
    let dh = (th * scale).round().max(1.0) as i32;
    let dx = (out_size.w - dw) / 2;
    let dy = (out_size.h - dh) / 2;
    (
        Rectangle::from_size(tex_size).to_f64(),
        Rectangle::new(Point::from((dx, dy)), Size::from((dw, dh))),
    )
}

pub(crate) fn compute_center_rects(
    tex_size: Size<i32, Buffer>,
    out_size: Size<i32, Physical>,
) -> (Rectangle<f64, Buffer>, Rectangle<i32, Physical>) {
    let copy_w = tex_size.w.min(out_size.w).max(1);
    let copy_h = tex_size.h.min(out_size.h).max(1);
    let sx = ((tex_size.w - copy_w) / 2).max(0) as f64;
    let sy = ((tex_size.h - copy_h) / 2).max(0) as f64;
    let dx = ((out_size.w - copy_w) / 2).max(0);
    let dy = ((out_size.h - copy_h) / 2).max(0);
    (
        Rectangle::new(Point::from((sx, sy)), Size::from((copy_w as f64, copy_h as f64))),
        Rectangle::new(Point::from((dx, dy)), Size::from((copy_w, copy_h))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_fit_and_center_geometry_math_is_exact() {
        // 16:9 image on 4:3 screen: Fill crops width symmetrically
        let (src, dst) = compute_fill_rects(Size::from((1920, 1080)), Size::from((1600, 1200)));
        assert_eq!(dst, Rectangle::from_size(Size::from((1600, 1200))));
        assert!((src.size.w - 1440.0).abs() < 0.01);
        assert!((src.loc.x - 240.0).abs() < 0.01);
        assert_eq!(src.loc.y, 0.0);

        // 16:9 image on 4:3 screen: Fit letterboxes vertically
        let (src, dst) = compute_fit_rects(Size::from((1920, 1080)), Size::from((1600, 1200)));
        assert_eq!(src, Rectangle::from_size(Size::from((1920, 1080))).to_f64());
        assert_eq!(dst.size, Size::from((1600, 900)));
        assert_eq!(dst.loc, Point::from((0, 150)));

        // Smaller image centered 1:1
        let (src, dst) = compute_center_rects(Size::from((800, 600)), Size::from((1920, 1080)));
        assert_eq!(src.size, Size::from((800.0, 600.0)));
        assert_eq!(dst.loc, Point::from((560, 240)));
    }

    #[test]
    fn texture_shrinks_to_the_most_demanding_output_without_upscaling() {
        use WallpaperFitMode::{Center, Fill, Fit, Stretch};
        let photo = (4096, 2726);
        let hd = (1920, 1080);
        assert_eq!(texture_size_for(photo, Fill, &[hd]), (1920, 1278));
        assert_eq!(texture_size_for(photo, Fit, &[hd]), (1623, 1080));
        assert_eq!(texture_size_for(photo, Stretch, &[hd]), hd);
        assert_eq!(texture_size_for(photo, Center, &[hd]), photo);
        // Dos pantallas: manda la que más píxeles necesita, también en vertical.
        assert_eq!(texture_size_for(photo, Fill, &[hd, (3840, 2160)]), (3840, 2556));
        assert_eq!(texture_size_for(photo, Fill, &[hd, (1080, 1920)]), (2885, 1920));
        // Ni ampliar una imagen pequeña ni superar el tope de GPU.
        assert_eq!(texture_size_for((800, 600), Fill, &[hd]), (800, 600));
        assert_eq!(texture_size_for((8000, 4000), Center, &[hd]), (4096, 2048));
        assert_eq!(texture_size_for((5120, 2698), Fill, &[(3840, 2160)]), (4096, 2158));
        assert_eq!(texture_size_for(photo, Fill, &[]), photo);
    }

    #[test]
    fn parses_hex_and_generates_aurora_gradient() {
        assert!(parse_hex_color("#4DA6C2").is_some());
        assert!(parse_hex_color("invalid").is_none());
        match build_aurora_gradient_argb(true) {
            DecodedKind::Pixels { width, height, bytes, .. } => {
                assert_eq!((width, height), (512, 320));
                assert_eq!(bytes.len(), (512 * 320 * 4) as usize);
            }
            _ => panic!("expected aurora pixel buffer"),
        }
    }
}

//! Renderizado GPU nativo del fondo de pantalla dentro de `malus-de-compositor` (ADR 0026).
//!
//! Dibuja `WallpaperConfig` (`Image`, `DynamicPair`, `Gradient` Aurora oscuro/claro y
//! `SolidColor`) con todos los modos de ajuste (`Fill`, `Fit`, `Stretch`, `Center`, `Tile`)
//! directamente en el `GlesFrame` justo después de `frame.clear` y antes de `lower_elements`.
//! La decodificación de disco (PNG/JPEG/WebP/SVG con orientación EXIF vía `gdk-pixbuf`) se
//! ejecuta en un hilo de fondo para no bloquear nunca los commits DRM.
//!
//! Cada resolución física conectada tiene su propia textura, escalada una sola vez desde el
//! original, y se dibuja píxel a píxel: a 4K se ve a 4K y a 1080p, a 1080p. La escala lógica
//! no interviene.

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

/// Lado máximo de la textura cuando no se conoce la pantalla (sesión anidada). Con pantalla no
/// hace falta tope: la textura nunca es mayor que ella.
const MAX_UNSIZED_TEX_SIDE: i32 = 4096;
/// Color de relleno detrás de modos `Fit` / `Center` (`#0D1424`).
const BACKDROP_FILL: Color32F = Color32F::new(13.0 / 255.0, 20.0 / 255.0, 36.0 / 255.0, 1.0);

enum DecodedKind {
    Solid(Color32F),
    Pixels {
        images: Vec<DecodedImage>,
        fourcc: Fourcc,
        fit: WallpaperFitMode,
    },
}

/// Píxeles listos para subir, preparados para una resolución de pantalla.
struct DecodedImage {
    /// Tamaño físico de la pantalla a la que corresponde; `None` si sirve para cualquiera.
    output: Option<(i32, i32)>,
    width: i32,
    height: i32,
    bytes: Vec<u8>,
}

struct DecodedWallpaper {
    generation: u64,
    kind: DecodedKind,
    previews: Vec<WallpaperPreview>,
    show_on_all_spaces: bool,
}

/// Alto de las miniaturas del fondo: los 72 puntos de Mission Control a escala 3.
const PREVIEW_HEIGHT: i32 = 216;

/// El fondo en pequeño, tal como se ve en una pantalla.
#[derive(Clone)]
pub struct WallpaperPreview {
    /// Tamaño físico de la pantalla.
    output: (i32, i32),
    pub width: i32,
    pub height: i32,
    /// Opaco, en el orden de `cairo::Format::ARgb32` y sin relleno entre filas.
    pub argb: Vec<u8>,
}

enum ActiveWallpaper {
    Empty,
    Solid(Color32F),
    Textures {
        /// Una por resolución física, con el tamaño de pantalla al que corresponde.
        textures: Vec<(Option<(i32, i32)>, GlesTexture)>,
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
    last_space: Option<usize>,
    last_all_spaces: bool,
    /// Tamaños de pantalla para los que se decodificó la imagen, sin repetir y ordenados.
    last_outputs: Vec<(i32, i32)>,
    previews: Vec<WallpaperPreview>,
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
            last_space: None,
            last_all_spaces: true,
            last_outputs: Vec::new(),
            previews: Vec::new(),
            generation: 0,
            pending: Arc::new(Mutex::new(None)),
            has_pending: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Dispara la carga en hilo de fondo si cambió la revisión, el tema, el espacio activo
    /// (cuando `show_on_all_spaces == false`) o el tamaño de las pantallas (cada resolución física
    /// tiene su textura), y sube las texturas listas a `renderer`. Devuelve `true` cuando cambió
    /// lo que se pinta (para invalidar `background_dirty` y refrescar el desenfoque `GaussianBlur`).
    pub fn sync(
        &mut self,
        renderer: &mut GlesRenderer,
        revision: u64,
        is_dark: bool,
        space: usize,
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
        let space_changed = !self.last_all_spaces && self.last_space != Some(space);
        if self.last_revision != Some(revision)
            || self.last_dark != Some(is_dark)
            || space_changed
            || outputs_changed
        {
            self.last_revision = Some(revision);
            self.last_dark = Some(is_dark);
            self.last_space = Some(space);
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
                    let (decoded, show_on_all_spaces) = load_wallpaper_cpu(is_dark, space, &outputs);
                    let previews = outputs
                        .iter()
                        .filter_map(|&output| build_preview(&decoded, output))
                        .collect();
                    if let Ok(mut slot) = pending.lock() {
                        *slot = Some(DecodedWallpaper {
                            generation: gen,
                            kind: decoded,
                            previews,
                            show_on_all_spaces,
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
        self.last_all_spaces = decoded.show_on_all_spaces;

        match decoded.kind {
            DecodedKind::Solid(color) => {
                self.active = ActiveWallpaper::Solid(color);
                self.previews = decoded.previews;
                self.version += 1;
                info!("🖼️ [Wallpaper GPU] Color sólido aplicado");
                true
            }
            DecodedKind::Pixels { images, fourcc, fit } => {
                let mut textures = Vec::with_capacity(images.len());
                for image in &images {
                    let size = Size::from((image.width, image.height));
                    match renderer.import_memory(&image.bytes, fourcc, size, false) {
                        Ok(texture) => {
                            info!(
                                "🖼️ [Wallpaper GPU] Textura cargada ({}x{}, modo {:?}, pantalla {:?})",
                                image.width, image.height, fit, image.output
                            );
                            textures.push((image.output, texture));
                        }
                        Err(err) => {
                            warn!("❌ [Wallpaper GPU] Error subiendo textura a GLES: {err:?}");
                        }
                    }
                }
                if textures.is_empty() {
                    return false;
                }
                self.active = ActiveWallpaper::Textures { textures, fit };
                self.previews = decoded.previews;
                self.version += 1;
                true
            }
        }
    }

    /// Versión de lo que se pinta: si no cambia, el fondo tampoco.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Miniatura del fondo en la pantalla de tamaño físico `output`, si ya está lista.
    pub fn preview(&self, output: Size<i32, Physical>) -> Option<&WallpaperPreview> {
        self.previews.iter().find(|p| p.output == (output.w, output.h))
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
            ActiveWallpaper::Textures { textures, fit } => {
                // Tras un cambio de resolución, la más grande sirve hasta que llega la suya.
                let wanted = Some((output_size.w, output_size.h));
                let Some((_, texture)) = textures
                    .iter()
                    .find(|(output, _)| *output == wanted)
                    .or_else(|| textures.iter().max_by_key(|(_, t)| t.width() * t.height()))
                else {
                    return;
                };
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

/// Reduce el fondo ya preparado, con la misma colocación que `CompositorWallpaper::render`.
fn build_preview(kind: &DecodedKind, output: (i32, i32)) -> Option<WallpaperPreview> {
    let k = f64::from(PREVIEW_HEIGHT) / f64::from(output.1);
    let (width, height) = (((f64::from(output.0) * k).round() as i32).max(1), PREVIEW_HEIGHT);
    let back = match kind {
        DecodedKind::Solid(color) => *color,
        DecodedKind::Pixels { .. } => BACKDROP_FILL,
    };
    let back = [back.b(), back.g(), back.r()].map(|c| (c * 255.0).round() as u8);
    let mut argb = [back[0], back[1], back[2], 255].repeat((width * height) as usize);

    if let DecodedKind::Pixels { images, fourcc, fit } = kind {
        let image = images
            .iter()
            .find(|i| i.output == Some(output))
            .or_else(|| images.iter().max_by_key(|i| i.width * i.height))?;
        let (size, screen) = (Size::from((image.width, image.height)), Size::from(output));
        let (src, dst) = match fit {
            WallpaperFitMode::Fill => compute_fill_rects(size, screen),
            WallpaperFitMode::Fit => compute_fit_rects(size, screen),
            WallpaperFitMode::Center => compute_center_rects(size, screen),
            WallpaperFitMode::Stretch => (Rectangle::from_size(size).to_f64(), Rectangle::from_size(screen)),
        };
        let at = |v: i32, max: i32| ((f64::from(v) * k).round() as i32).clamp(0, max);
        let (x0, y0) = (at(dst.loc.x, width - 1), at(dst.loc.y, height - 1));
        let x1 = at(dst.loc.x + dst.size.w, width).max(x0 + 1);
        let y1 = at(dst.loc.y + dst.size.h, height).max(y0 + 1);
        let pb = gdk_pixbuf::Pixbuf::from_mut_slice(
            image.bytes.clone(),
            gdk_pixbuf::Colorspace::Rgb,
            true,
            8,
            image.width,
            image.height,
            image.width * 4,
        );
        let small = tight_rgba(&crop_and_scale(&pb, src, (x1 - x0, y1 - y0))?)?;
        // Los degradados vienen de cairo, ya en su orden.
        let order = if *fourcc == Fourcc::Argb8888 { [0, 1, 2] } else { [2, 1, 0] };
        for (row, y) in small.chunks_exact(((x1 - x0) * 4) as usize).zip(y0..) {
            let start = ((y * width + x0) * 4) as usize;
            for (from, to) in row.chunks_exact(4).zip(argb[start..].chunks_exact_mut(4)) {
                let a = u32::from(from[3]);
                for (c, &o) in order.iter().enumerate() {
                    to[c] = ((u32::from(from[o]) * a + u32::from(to[c]) * (255 - a) + 127) / 255) as u8;
                }
            }
        }
    }
    Some(WallpaperPreview { output, width, height, argb })
}

pub(crate) fn malus_config_dir() -> PathBuf {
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

/// Zona de una imagen de `(w, h)` que se ve en una pantalla de tamaño físico `output` con el
/// ajuste `fit`, y tamaño de la textura que la contiene. Al dibujarla no hay que reescalar,
/// salvo que la imagen tenga menos píxeles que la pantalla: nunca se amplía aquí.
fn texture_plan(
    (w, h): (i32, i32),
    fit: WallpaperFitMode,
    output: (i32, i32),
) -> (Rectangle<f64, Buffer>, (i32, i32)) {
    let (image, out) = (Size::from((w, h)), Size::from(output));
    let (src, dst) = match fit {
        WallpaperFitMode::Fill => compute_fill_rects(image, out),
        WallpaperFitMode::Fit => compute_fit_rects(image, out),
        WallpaperFitMode::Stretch => (
            Rectangle::from_size(image).to_f64(),
            Rectangle::from_size(out),
        ),
        WallpaperFitMode::Center => compute_center_rects(image, out),
    };
    (
        src,
        (
            dst.size.w.min(src.size.w.round() as i32).max(1),
            dst.size.h.min(src.size.h.round() as i32).max(1),
        ),
    )
}

/// Recorta `src` de `pb` y lo deja en `(tw, th)` con un solo reescalado, o ninguno si ya mide eso.
fn crop_and_scale(
    pb: &gdk_pixbuf::Pixbuf,
    src: Rectangle<f64, Buffer>,
    (tw, th): (i32, i32),
) -> Option<gdk_pixbuf::Pixbuf> {
    let same_size = src.size.w.round() as i32 == tw && src.size.h.round() as i32 == th;
    if same_size {
        // Copia exacta: con un desplazamiento fraccionario se emborronaría.
        let x = (src.loc.x.round() as i32).clamp(0, pb.width() - tw);
        let y = (src.loc.y.round() as i32).clamp(0, pb.height() - th);
        return Some(pb.new_subpixbuf(x, y, tw, th));
    }
    let dest = gdk_pixbuf::Pixbuf::new(pb.colorspace(), pb.has_alpha(), 8, tw, th)?;
    let (sx, sy) = (f64::from(tw) / src.size.w, f64::from(th) / src.size.h);
    pb.scale(
        &dest,
        0,
        0,
        tw,
        th,
        -src.loc.x * sx,
        -src.loc.y * sy,
        sx,
        sy,
        // Al reducir promedia toda el área de cada píxel, así que no produce dientes de sierra.
        gdk_pixbuf::InterpType::Bilinear,
    );
    Some(dest)
}

/// Píxeles RGBA de `pb`, sin relleno al final de cada fila.
fn tight_rgba(pb: &gdk_pixbuf::Pixbuf) -> Option<Vec<u8>> {
    let with_alpha;
    let pb = if pb.has_alpha() {
        pb
    } else {
        with_alpha = pb.add_alpha(false, 0, 0, 0).ok()?;
        &with_alpha
    };
    let (w, h) = (pb.width() as usize, pb.height() as usize);
    let rowstride = pb.rowstride() as usize;
    let src = unsafe { pb.pixels() };
    let mut out = Vec::with_capacity(w * 4 * h);
    for y in 0..h {
        let start = y * rowstride;
        out.extend_from_slice(&src[start..start + w * 4]);
    }
    Some(out)
}

/// Decodifica `path` una vez y prepara una imagen por cada resolución física de `outputs`.
fn decode_image(path: &Path, fit: WallpaperFitMode, outputs: &[(i32, i32)]) -> Option<DecodedKind> {
    let raw = gdk_pixbuf::Pixbuf::from_file(path).ok()?;
    let pb = raw.apply_embedded_orientation().unwrap_or(raw);
    prepare_images(&pb, fit, outputs)
}

fn prepare_images(
    pb: &gdk_pixbuf::Pixbuf,
    fit: WallpaperFitMode,
    outputs: &[(i32, i32)],
) -> Option<DecodedKind> {
    let (w, h) = (pb.width(), pb.height());
    if w <= 0 || h <= 0 {
        return None;
    }
    let plans: Vec<_> = if outputs.is_empty() {
        let cap = (f64::from(MAX_UNSIZED_TEX_SIDE) / f64::from(w.max(h))).min(1.0);
        let side = |v: i32| ((f64::from(v) * cap).round() as i32).max(1);
        let whole = Rectangle::from_size(Size::from((w, h))).to_f64();
        vec![(None, whole, (side(w), side(h)))]
    } else {
        outputs
            .iter()
            .map(|&output| {
                let (src, size) = texture_plan((w, h), fit, output);
                (Some(output), src, size)
            })
            .collect()
    };
    let images: Vec<_> = plans
        .into_iter()
        .filter_map(|(output, src, size)| {
            let bytes = tight_rgba(&crop_and_scale(pb, src, size)?)?;
            Some(DecodedImage {
                output,
                width: size.0,
                height: size.1,
                bytes,
            })
        })
        .collect();
    (!images.is_empty()).then_some(DecodedKind::Pixels {
        images,
        fourcc: Fourcc::Abgr8888,
        fit,
    })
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
                    images: vec![DecodedImage {
                        output: None,
                        width: w,
                        height: h,
                        bytes: data.to_vec(),
                    }],
                    fourcc: Fourcc::Argb8888,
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

fn load_wallpaper_cpu(is_dark: bool, space: usize, outputs: &[(i32, i32)]) -> (DecodedKind, bool) {
    let dir = malus_config_dir();
    let cfg_path = dir.join("wallpaper.toml");
    if cfg_path.is_file() {
        let raw = WallpaperConfig::load_in(&dir);
        let all_spaces = raw.show_on_all_spaces;
        let cfg = raw.effective_for_space(space);
        match cfg.mode {
            WallpaperMode::SolidColor => {
                let (r, g, b) = parse_hex_color(&cfg.color_hex)
                    .unwrap_or((0x4D as f32 / 255.0, 0xA6 as f32 / 255.0, 0xC2 as f32 / 255.0));
                return (DecodedKind::Solid(Color32F::new(r, g, b, 1.0)), all_spaces);
            }
            WallpaperMode::Gradient => {
                return (build_aurora_gradient_argb(is_dark), all_spaces);
            }
            WallpaperMode::DynamicPair => {
                let chosen = if is_dark {
                    cfg.dark_image_path.as_deref()
                } else {
                    cfg.light_image_path.as_deref()
                };
                if let Some(p) = chosen.map(Path::new).filter(|p| p.is_file()) {
                    if let Some(decoded) = decode_image(p, cfg.fit_mode, outputs) {
                        return (decoded, all_spaces);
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
                    if let Some(decoded) = decode_image(p, cfg.fit_mode, outputs) {
                        return (decoded, all_spaces);
                    }
                }
            }
        }
        return (load_fallback_wallpaper(is_dark, outputs), all_spaces);
    }
    (load_fallback_wallpaper(is_dark, outputs), true)
}

fn load_fallback_wallpaper(is_dark: bool, outputs: &[(i32, i32)]) -> DecodedKind {
    let dir = malus_config_dir();

    if let Some(p) = find_legacy_wallpaper_image(&dir) {
        if let Some(decoded) = decode_image(&p, WallpaperFitMode::Fill, outputs) {
            return decoded;
        }
    }

    if dir.join(".wallpaper-gradient").is_file() {
        return build_aurora_gradient_argb(is_dark);
    }

    if let Some(bundled) = default_bundled_wallpaper_path() {
        if let Some(decoded) = decode_image(&bundled, WallpaperFitMode::Fill, outputs) {
            return decoded;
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
    fn texture_matches_the_physical_output_without_upscaling() {
        use WallpaperFitMode::{Center, Fill, Fit, Stretch};
        let size = |image, fit, output| texture_plan(image, fit, output).1;
        let photo = (5120, 2698);
        for output in [(1920, 1080), (2560, 1440), (3840, 2160), (1080, 1920), (3440, 1440)] {
            assert_eq!(size(photo, Fill, output), output);
            assert_eq!(size(photo, Stretch, output), output);
            assert_eq!(size(photo, Center, output), output);
        }
        assert_eq!(size((7680, 4320), Fill, (5120, 2880)), (5120, 2880));
        assert_eq!(size(photo, Fit, (3840, 2160)), (3840, 2024));
        // Una imagen con menos píxeles que la pantalla conserva los suyos.
        assert_eq!(size((800, 450), Fill, (1920, 1080)), (800, 450));
        assert_eq!(size((800, 600), Center, (1920, 1080)), (800, 600));
        assert_eq!(size((20000, 1000), Fill, (3840, 2160)), (1778, 1000));
    }

    #[test]
    fn prepared_texture_is_drawn_pixel_for_pixel() {
        use WallpaperFitMode::{Center, Fill, Fit, Stretch};
        for image in [(5120, 2698), (4096, 2726), (2726, 4096), (3840, 2160), (6001, 4003)] {
            for output in [(1920, 1080), (2560, 1440), (3840, 2160), (1080, 1920)] {
                for fit in [Fill, Fit, Center, Stretch] {
                    let (_, tex) = texture_plan(image, fit, output);
                    let (tex_size, out) = (Size::from(tex), Size::from(output));
                    let (src, dst) = match fit {
                        Fill => compute_fill_rects(tex_size, out),
                        Fit => compute_fit_rects(tex_size, out),
                        Center => compute_center_rects(tex_size, out),
                        Stretch => continue,
                    };
                    if tex.0 < output.0 && tex.1 < output.1 {
                        continue; // imagen menor que la pantalla
                    }
                    assert_eq!(src, Rectangle::from_size(tex_size).to_f64(), "{image:?} {output:?} {fit:?}");
                    assert_eq!((dst.size.w, dst.size.h), tex, "{image:?} {output:?} {fit:?}");
                }
            }
        }
    }

    #[test]
    fn each_output_gets_its_own_pixels() {
        // Cada píxel guarda su posición, para reconocer el recorte.
        let (w, h) = (400, 300);
        let pb = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                pb.put_pixel(x as u32, y as u32, (x / 2) as u8, (y / 2) as u8, 7, 255);
            }
        }
        let outputs = [(200, 100), (400, 200)];
        let Some(DecodedKind::Pixels { images, .. }) =
            prepare_images(&pb, WallpaperFitMode::Fill, &outputs)
        else {
            panic!("sin imágenes");
        };
        assert_eq!(images.len(), 2);
        for (image, output) in images.iter().zip(outputs) {
            assert_eq!(image.output, Some(output));
            assert_eq!((image.width, image.height), output);
            assert_eq!(image.bytes.len(), (output.0 * output.1 * 4) as usize);
        }
        // Mismo ancho que la imagen: recorte exacto desde la fila 50.
        assert_eq!(images[1].bytes[..4], [0, 25, 7, 255]);
        // A la mitad: el centro sigue siendo el centro.
        let center = (50 * 200 + 100) * 4;
        assert!(images[0].bytes[center].abs_diff(100) <= 1);
        assert!(images[0].bytes[center + 1].abs_diff(75) <= 1);
        // Sin pantalla conocida, la imagen entera.
        let Some(DecodedKind::Pixels { images, .. }) =
            prepare_images(&pb, WallpaperFitMode::Fill, &[])
        else {
            panic!("sin imágenes");
        };
        assert_eq!((images[0].output, images[0].width, images[0].height), (None, w, h));
    }

    #[test]
    fn preview_shows_the_wallpaper_as_the_screen_does() {
        // Mitad izquierda roja y derecha azul, en 4:3.
        let pb = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, 800, 600).unwrap();
        for y in 0..600 {
            for x in 0..800 {
                pb.put_pixel(x, y, if x < 400 { 200 } else { 0 }, 0, if x < 400 { 0 } else { 200 }, 255);
            }
        }
        let output = (1920, 1080);
        let preview = |fit| build_preview(&prepare_images(&pb, fit, &[output]).unwrap(), output).unwrap();
        let at = |p: &WallpaperPreview, x: i32, y: i32| {
            let i = ((y * p.width + x) * 4) as usize;
            <[u8; 4]>::try_from(&p.argb[i..i + 4]).unwrap()
        };
        let (red, blue, back) = ([0, 0, 200, 255], [200, 0, 0, 255], [36, 20, 13, 255]);
        let fill = preview(WallpaperFitMode::Fill);
        assert_eq!((fill.width, fill.height, fill.argb.len()), (384, 216, 384 * 216 * 4));
        assert_eq!((at(&fill, 2, 2), at(&fill, 381, 213)), (red, blue));
        // Encajada: franjas a los lados.
        let fit = preview(WallpaperFitMode::Fit);
        assert_eq!((at(&fit, 20, 100), at(&fit, 60, 100), at(&fit, 370, 100)), (back, red, back));

        let solid = build_preview(&DecodedKind::Solid(Color32F::new(1.0, 0.0, 0.0, 1.0)), (1080, 1920)).unwrap();
        assert_eq!((solid.width, solid.height), (122, 216));
        assert_eq!(at(&solid, 60, 100), [0, 0, 255, 255]);
    }

    /// Dibuja el fondo en la GPU para varias pantallas y compara cada píxel con el preparado.
    #[test]
    #[ignore = "necesita una gráfica"]
    fn drawn_wallpaper_is_identical_to_the_prepared_pixels() {
        use smithay::backend::allocator::gbm::GbmDevice;
        use smithay::backend::egl::{EGLContext, EGLDisplay};
        use smithay::backend::renderer::{Bind, ExportMem, Offscreen, Renderer};

        let node = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128").unwrap();
        let display = unsafe { EGLDisplay::new(GbmDevice::new(node).unwrap()) }.unwrap();
        let mut renderer = unsafe { GlesRenderer::new(EGLContext::new(&display).unwrap()) }.unwrap();

        // Ruido: cualquier reescalado o desplazamiento cambia los píxeles.
        let (w, h) = (5120, 2698);
        let mut seed = 7u32;
        let noise: Vec<u8> = (0..w * h * 3)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        let pb = gdk_pixbuf::Pixbuf::from_mut_slice(
            noise, gdk_pixbuf::Colorspace::Rgb, false, 8, w, h, w * 3,
        );
        let outputs = [(1920, 1080), (2560, 1440), (3840, 2160)];
        let Some(DecodedKind::Pixels { images, fourcc, fit }) =
            prepare_images(&pb, WallpaperFitMode::Fill, &outputs)
        else {
            panic!("sin imágenes");
        };
        let mut wallpaper = CompositorWallpaper::new();
        let textures = images
            .iter()
            .map(|i| {
                let size = Size::from((i.width, i.height));
                (i.output, renderer.import_memory(&i.bytes, fourcc, size, false).unwrap())
            })
            .collect();
        wallpaper.active = ActiveWallpaper::Textures { textures, fit };

        for (image, output) in images.iter().zip(outputs) {
            let screen: Size<i32, Physical> = output.into();
            let mut target: GlesTexture =
                renderer.create_buffer(Fourcc::Abgr8888, output.into()).unwrap();
            let mut bound = renderer.bind(&mut target).unwrap();
            let mut frame = renderer.render(&mut bound, screen, Transform::Normal).unwrap();
            wallpaper.render(&mut frame, screen, &[Rectangle::from_size(screen)]);
            let _ = frame.finish().unwrap();
            let mapping = renderer
                .copy_framebuffer(&bound, Rectangle::from_size(output.into()), Fourcc::Abgr8888)
                .unwrap();
            let drawn = renderer.map_texture(&mapping).unwrap();
            assert!(drawn == image.bytes.as_slice(), "{output:?} no coincide");
        }
    }

    #[test]
    fn parses_hex_and_generates_aurora_gradient() {
        assert!(parse_hex_color("#4DA6C2").is_some());
        assert!(parse_hex_color("invalid").is_none());
        match build_aurora_gradient_argb(true) {
            DecodedKind::Pixels { images, .. } => {
                assert_eq!((images[0].width, images[0].height), (512, 320));
                assert_eq!(images[0].bytes.len(), (512 * 320 * 4) as usize);
            }
            _ => panic!("expected aurora pixel buffer"),
        }
    }
}

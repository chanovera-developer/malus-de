use anyhow::Result;
use clap::Parser;
use gio::prelude::*;
use gtk4::gdk::prelude::{DisplayExt, MonitorExt};
use gtk4::gdk::Key;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, Entry,
    EventControllerKey, Fixed, GestureClick, GestureDrag, Image, Label, Orientation, Overlay,
    Picture, Popover,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use malus_de_common::{
    config::{
        parse_wallpaper_hex_color, DesktopIconsConfig, DisplaysConfig, WallpaperConfig,
        WallpaperFitMode, WallpaperMode,
    },
    i18n::{t, tf},
    logging::init_logging,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use tracing::{info, warn};

#[derive(Parser, Debug)]
#[command(name = "malus-de-wallpaper")]
#[command(
    about = "Demonio de Fondo de Pantalla y Superficie de Escritorio de Malus DE (Layer Shell)"
)]
struct Args {
    /// Ruta a la imagen de fondo de pantalla
    #[arg(short, long)]
    image: Option<PathBuf>,
}

const DEFAULT_GRADIENT_CSS: &str = include_str!("styles/default-gradient.css");

/// Margen superior de la cuadrícula de iconos del escritorio para dejar respiración bajo la Top Bar (36px).
pub const DESKTOP_TOP_MARGIN: f64 = 56.0;
/// Margen superior estándar de la cuadrícula en pantallas secundarias (sin Top Bar).
pub const DESKTOP_SECONDARY_TOP_MARGIN: f64 = 16.0;
/// Duración de la animación de reorganización del escritorio (alineada con `GRID_REORDER_ANIM_MS` de Branches).
const DESKTOP_ORGANIZE_ANIM_MS: i64 = 240;

#[inline]
pub fn compute_cover_crop_geometry(
    src_w: i32,
    src_h: i32,
    target_w: i32,
    target_h: i32,
) -> (i32, i32, i32, i32) {
    let target_w = target_w.max(1);
    let target_h = target_h.max(1);
    if src_w <= 0 || src_h <= 0 {
        return (target_w, target_h, 0, 0);
    }
    let scale = (target_w as f64 / src_w as f64).max(target_h as f64 / src_h as f64);
    let scaled_w = ((src_w as f64 * scale).ceil() as i32).max(target_w);
    let scaled_h = ((src_h as f64 * scale).ceil() as i32).max(target_h);
    let crop_x = ((scaled_w - target_w) / 2).max(0);
    let crop_y = ((scaled_h - target_h) / 2).max(0);
    (scaled_w, scaled_h, crop_x, crop_y)
}

const WALLPAPER_CACHE_MAGIC: &[u8; 4] = b"MLWP";
const WALLPAPER_CACHE_VERSION: u32 = 1;
const WALLPAPER_CACHE_HEADER_LEN: usize = 16;
const WALLPAPER_CACHE_MAX_ENTRIES: usize = 6;

fn wallpaper_cache_dir() -> PathBuf {
    if let Ok(xdg_cache) = std::env::var("XDG_CACHE_HOME") {
        if !xdg_cache.trim().is_empty() {
            return PathBuf::from(xdg_cache).join("malus-de/wallpaper-cache");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".cache/malus-de/wallpaper-cache")
}

fn wallpaper_cache_filename(
    path: &Path,
    mtime_secs: u64,
    mtime_nanos: u32,
    file_len: u64,
    target_w: i32,
    target_h: i32,
    fit_tag: &str,
) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    feed(path.to_string_lossy().as_bytes());
    feed(b"|");
    feed(fit_tag.as_bytes());
    feed(&mtime_secs.to_le_bytes());
    feed(&mtime_nanos.to_le_bytes());
    feed(&file_len.to_le_bytes());
    feed(&target_w.to_le_bytes());
    feed(&target_h.to_le_bytes());
    format!("{:016x}_{}x{}_{}.bin", hash, target_w, target_h, fit_tag)
}

fn wallpaper_cache_path_for(
    cache_dir: &Path,
    img_path: &Path,
    target_w: i32,
    target_h: i32,
    fit_tag: &str,
) -> Option<PathBuf> {
    let meta = fs::metadata(img_path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .unwrap_or_default();
    let name = wallpaper_cache_filename(
        img_path,
        modified.as_secs(),
        modified.subsec_nanos(),
        meta.len(),
        target_w,
        target_h,
        fit_tag,
    );
    Some(cache_dir.join(name))
}

fn load_cached_wallpaper_bytes(cache_path: &Path) -> Option<(i32, i32, Vec<u8>)> {
    let data = fs::read(cache_path).ok()?;
    if data.len() < WALLPAPER_CACHE_HEADER_LEN || &data[0..4] != WALLPAPER_CACHE_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(data[4..8].try_into().ok()?);
    if version != WALLPAPER_CACHE_VERSION {
        return None;
    }
    let w = u32::from_le_bytes(data[8..12].try_into().ok()?) as usize;
    let h = u32::from_le_bytes(data[12..16].try_into().ok()?) as usize;
    let expected = w.checked_mul(h)?.checked_mul(4)?;
    if w == 0 || h == 0 || data.len() != WALLPAPER_CACHE_HEADER_LEN + expected {
        return None;
    }
    Some((w as i32, h as i32, data[WALLPAPER_CACHE_HEADER_LEN..].to_vec()))
}

fn save_cached_wallpaper_bytes(cache_path: &Path, w: i32, h: i32, bgra: &[u8]) {
    if w <= 0 || h <= 0 || bgra.len() != (w as usize) * (h as usize) * 4 {
        return;
    }
    let Some(parent) = cache_path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let mut out = Vec::with_capacity(WALLPAPER_CACHE_HEADER_LEN + bgra.len());
    out.extend_from_slice(WALLPAPER_CACHE_MAGIC);
    out.extend_from_slice(&WALLPAPER_CACHE_VERSION.to_le_bytes());
    out.extend_from_slice(&(w as u32).to_le_bytes());
    out.extend_from_slice(&(h as u32).to_le_bytes());
    out.extend_from_slice(bgra);

    let tmp_path = cache_path.with_extension(format!("tmp-{}", std::process::id()));
    if fs::write(&tmp_path, &out).is_ok() {
        if fs::rename(&tmp_path, cache_path).is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
    }

    if let Ok(entries) = fs::read_dir(parent) {
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) != Some("bin") {
                    return None;
                }
                let mtime = entry
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .unwrap_or(std::time::UNIX_EPOCH);
                Some((mtime, p))
            })
            .collect();
        if files.len() > WALLPAPER_CACHE_MAX_ENTRIES {
            files.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, old_path) in files.into_iter().skip(WALLPAPER_CACHE_MAX_ENTRIES) {
                let _ = fs::remove_file(old_path);
            }
        }
    }
}

fn memory_texture_from_bgra(w: i32, h: i32, bgra: Vec<u8>) -> Option<gtk4::gdk::Texture> {
    if w <= 0 || h <= 0 || bgra.len() != (w as usize) * (h as usize) * 4 {
        return None;
    }
    let bytes = glib::Bytes::from_owned(bgra);
    let tex = gtk4::gdk::MemoryTexture::new(
        w,
        h,
        gtk4::gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &bytes,
        (w as usize) * 4,
    );
    Some(tex.upcast())
}

fn build_scaled_wallpaper_bytes(
    path: &Path,
    target_w: i32,
    target_h: i32,
) -> Option<(i32, i32, Vec<u8>)> {
    let target_w = target_w.max(1);
    let target_h = target_h.max(1);
    let loaded = gdk_pixbuf::Pixbuf::from_file(path).ok()?;
    let pixbuf = loaded.apply_embedded_orientation().unwrap_or(loaded);
    let src_w = pixbuf.width();
    let src_h = pixbuf.height();
    let final_pixbuf = if src_w == target_w && src_h == target_h {
        pixbuf
    } else {
        let (scaled_w, scaled_h, crop_x, crop_y) =
            compute_cover_crop_geometry(src_w, src_h, target_w, target_h);
        let scaled = if src_w == scaled_w && src_h == scaled_h {
            pixbuf
        } else {
            pixbuf.scale_simple(scaled_w, scaled_h, gdk_pixbuf::InterpType::Bilinear)?
        };
        if scaled.width() == target_w && scaled.height() == target_h {
            scaled
        } else {
            let sub = scaled.new_subpixbuf(crop_x, crop_y, target_w, target_h);
            sub.copy()?
        }
    };
    let w = final_pixbuf.width() as usize;
    let h = final_pixbuf.height() as usize;
    let stride = final_pixbuf.rowstride() as usize;
    let channels = final_pixbuf.n_channels() as usize;
    if w == 0 || h == 0 || channels < 3 {
        return None;
    }
    let src_bytes = final_pixbuf.read_pixel_bytes();
    let src = src_bytes.as_ref();
    let mut bgrx = vec![255u8; w * h * 4];
    for y in 0..h {
        let row_src = y * stride;
        let row_dst = y * w * 4;
        for x in 0..w {
            let s = row_src + x * channels;
            let d = row_dst + x * 4;
            if s + 3 > src.len() {
                return None;
            }
            // Formato nativo Cairo RGB24 / GDK B8g8r8x8 (little-endian: B, G, R, 0xFF)
            bgrx[d] = src[s + 2];
            bgrx[d + 1] = src[s + 1];
            bgrx[d + 2] = src[s];
            bgrx[d + 3] = 255;
        }
    }
    Some((w as i32, h as i32, bgrx))
}

const THUMB_SQUIRCLE_EXPONENT: f32 = 4.2;

fn thumb_squircle_sdf(px: f32, py: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let r = radius.min(half_w.min(half_h)).max(1.0);
    let dx = px.abs() - half_w + r;
    let dy = py.abs() - half_h + r;
    if dx <= 0.0 || dy <= 0.0 {
        dx.max(dy) - r
    } else {
        (dx.powf(THUMB_SQUIRCLE_EXPONENT) + dy.powf(THUMB_SQUIRCLE_EXPONENT))
            .powf(1.0 / THUMB_SQUIRCLE_EXPONENT)
            - r
    }
}

/// Mismo radio relativo que las miniaturas de Branches.
fn thumb_squircle_radius(width: i32, height: i32) -> f32 {
    let min_side = width.min(height).max(1) as f32;
    let max_r = (min_side * 0.45).max(0.5);
    let min_r = 3.0_f32.min(max_r);
    (min_side * 0.22).clamp(min_r, max_r)
}

/// Recorta a transparente las esquinas de un buffer RGBA (stride = width * 4) con squircle.
fn apply_thumb_squircle_clip_rgba(rgba: &mut [u8], width: usize, height: usize, radius: f32) {
    if width < 4 || height < 4 {
        return;
    }
    let half_w = width as f32 * 0.5;
    let half_h = height as f32 * 0.5;
    let r = radius.min(half_w.min(half_h)).max(1.0);
    let span = r.ceil() as usize + 1;
    let y_top_end = span.min(height);
    let y_bot_start = height.saturating_sub(span).max(y_top_end);
    let x_left_end = span.min(width);
    let x_right_start = width.saturating_sub(span).max(x_left_end);
    for y in (0..y_top_end).chain(y_bot_start..height) {
        let ly = (y as f32 + 0.5) - half_h;
        for x in (0..x_left_end).chain(x_right_start..width) {
            let lx = (x as f32 + 0.5) - half_w;
            let dist = thumb_squircle_sdf(lx, ly, half_w, half_h, r);
            if dist > -0.5 {
                let idx = (y * width + x) * 4 + 3;
                if dist >= 0.5 {
                    rgba[idx] = 0;
                } else {
                    let coverage = (0.5 - dist).clamp(0.0, 1.0);
                    rgba[idx] = (rgba[idx] as f32 * coverage).round() as u8;
                }
            }
        }
    }
}

#[allow(dead_code)]
/// Devuelve el pixbuf con las esquinas recortadas en squircle (como en Branches).
fn squircle_clip_pixbuf(pixbuf: &gdk_pixbuf::Pixbuf) -> Option<gdk_pixbuf::Pixbuf> {
    let width = pixbuf.width();
    let height = pixbuf.height();
    if width <= 0 || height <= 0 || pixbuf.n_channels() < 3 {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let stride = pixbuf.rowstride() as usize;
    let channels = pixbuf.n_channels() as usize;
    let has_alpha = pixbuf.has_alpha();
    let bytes = pixbuf.read_pixel_bytes();
    let src = bytes.as_ref();
    let mut rgba = vec![255u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let s = y * stride + x * channels;
            let d = (y * w + x) * 4;
            if s + channels > src.len() {
                return None;
            }
            rgba[d..d + 3].copy_from_slice(&src[s..s + 3]);
            if has_alpha {
                rgba[d + 3] = src[s + 3];
            }
        }
    }
    apply_thumb_squircle_clip_rgba(&mut rgba, w, h, thumb_squircle_radius(width, height));
    Some(gdk_pixbuf::Pixbuf::from_bytes(
        &glib::Bytes::from_owned(rgba),
        gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        width,
        height,
        width * 4,
    ))
}

const MAX_DESKTOP_THUMB_CACHE_ENTRIES: usize = 256;
const DESKTOP_THUMB_WORKERS: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct DesktopThumbCacheKey {
    path: PathBuf,
    modified_secs: u64,
    size: u64,
    decode_px: i32,
}

struct DecodedDesktopThumb {
    width: i32,
    height: i32,
    rowstride: usize,
    bytes: glib::Bytes,
}

struct DesktopThumbLru {
    entries: HashMap<DesktopThumbCacheKey, (u64, gtk4::gdk::Texture)>,
    seq: u64,
}

impl DesktopThumbLru {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            seq: 0,
        }
    }

    fn get(&mut self, key: &DesktopThumbCacheKey) -> Option<gtk4::gdk::Texture> {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        if let Some((last_used, tex)) = self.entries.get_mut(key) {
            *last_used = seq;
            return Some(tex.clone());
        }
        None
    }

    fn insert(&mut self, key: DesktopThumbCacheKey, tex: gtk4::gdk::Texture) {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        self.entries.insert(key, (seq, tex));
        if self.entries.len() > MAX_DESKTOP_THUMB_CACHE_ENTRIES {
            let mut by_age: Vec<(u64, DesktopThumbCacheKey)> = self
                .entries
                .iter()
                .map(|(k, (used, _))| (*used, k.clone()))
                .collect();
            by_age.sort_unstable_by_key(|(used, _)| *used);
            let evict_count = (self.entries.len() / 4).max(1);
            for (_, old_key) in by_age.into_iter().take(evict_count) {
                self.entries.remove(&old_key);
            }
        }
    }
}

thread_local! {
    static DESKTOP_THUMB_CACHE: RefCell<DesktopThumbLru> = RefCell::new(DesktopThumbLru::new());
    static DESKTOP_THUMB_IN_FLIGHT: RefCell<HashMap<DesktopThumbCacheKey, Vec<(glib::WeakRef<Image>, i32)>>> =
        RefCell::new(HashMap::new());
}

fn decode_desktop_thumb_rgba(path: &Path, decode_px: i32) -> Option<DecodedDesktopThumb> {
    if malus_de_common::video_thumb::is_video_path(path) {
        let video = malus_de_common::video_thumb::extract_video_thumbnail_rgba(path, decode_px)?;
        return Some(DecodedDesktopThumb {
            width: video.width,
            height: video.height,
            rowstride: video.rowstride,
            bytes: video.bytes,
        });
    }

    let pixbuf =
        gdk_pixbuf::Pixbuf::from_file_at_scale(path, decode_px, decode_px, true).ok()?;
    let width = pixbuf.width();
    let height = pixbuf.height();
    if width <= 0 || height <= 0 || pixbuf.n_channels() < 3 {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let stride = pixbuf.rowstride() as usize;
    let channels = pixbuf.n_channels() as usize;
    let has_alpha = pixbuf.has_alpha();
    let src_bytes = pixbuf.read_pixel_bytes();
    let src = src_bytes.as_ref();
    let out_stride = w * 4;
    let mut rgba = vec![255u8; out_stride * h];
    for y in 0..h {
        let row_start = y * stride;
        let out_start = y * out_stride;
        if row_start + w * channels > src.len() {
            return None;
        }
        if has_alpha && channels == 4 {
            rgba[out_start..out_start + out_stride]
                .copy_from_slice(&src[row_start..row_start + out_stride]);
        } else {
            for x in 0..w {
                let s = row_start + x * channels;
                let d = out_start + x * 4;
                rgba[d..d + 3].copy_from_slice(&src[s..s + 3]);
                if has_alpha {
                    rgba[d + 3] = src[s + 3];
                }
            }
        }
    }
    apply_thumb_squircle_clip_rgba(&mut rgba, w, h, thumb_squircle_radius(width, height));
    Some(DecodedDesktopThumb {
        width,
        height,
        rowstride: out_stride,
        bytes: glib::Bytes::from_owned(rgba),
    })
}

fn enqueue_desktop_thumbnail_decode(key: DesktopThumbCacheKey) {
    use std::collections::VecDeque;
    use std::sync::{Arc, Condvar, Mutex, OnceLock};

    static QUEUE: OnceLock<Arc<(Mutex<VecDeque<DesktopThumbCacheKey>>, Condvar)>> = OnceLock::new();
    let shared = QUEUE.get_or_init(|| {
        let pair = Arc::new((Mutex::new(VecDeque::<DesktopThumbCacheKey>::new()), Condvar::new()));
        for idx in 0..DESKTOP_THUMB_WORKERS {
            let worker_pair = Arc::clone(&pair);
            let _ = std::thread::Builder::new()
                .name(format!("malus-desktop-thumb-{idx}"))
                .spawn(move || loop {
                    let job = {
                        let (lock, cvar) = &*worker_pair;
                        let mut q = lock
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        while q.is_empty() {
                            q = cvar
                                .wait(q)
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                        }
                        q.pop_front()
                    };
                    let Some(key) = job else {
                        continue;
                    };
                    let decoded = decode_desktop_thumb_rgba(&key.path, key.decode_px);
                    glib::MainContext::default().invoke(move || {
                        let waiters = DESKTOP_THUMB_IN_FLIGHT
                            .with(|cell| cell.borrow_mut().remove(&key))
                            .unwrap_or_default();
                        let Some(data) = decoded else {
                            return;
                        };
                        let texture: gtk4::gdk::Texture = gtk4::gdk::MemoryTexture::new(
                            data.width,
                            data.height,
                            gtk4::gdk::MemoryFormat::R8g8b8a8,
                            &data.bytes,
                            data.rowstride,
                        )
                        .upcast();
                        DESKTOP_THUMB_CACHE.with(|cache| {
                            cache.borrow_mut().insert(key, texture.clone());
                        });
                        for (weak_img, pixel_size) in waiters {
                            if let Some(img) = weak_img.upgrade() {
                                img.set_paintable(Some(&texture));
                                img.set_pixel_size(pixel_size);
                            }
                        }
                    });
                });
        }
        pair
    });

    let (lock, cvar) = &**shared;
    let mut q = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    q.push_back(key);
    cvar.notify_one();
}

fn desktop_thumb_cache_key(path: &Path, icon_size: i32) -> DesktopThumbCacheKey {
    let meta = fs::metadata(path).ok();
    let modified_secs = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let decode_px = (icon_size.max(16) * 2).clamp(32, 256);
    DesktopThumbCacheKey {
        path: path.to_path_buf(),
        modified_secs,
        size,
        decode_px,
    }
}

fn request_desktop_icon_thumbnail(img: &Image, path: &Path, icon_size: i32) -> bool {
    let key = desktop_thumb_cache_key(path, icon_size);
    if key.size == 0 {
        return false;
    }
    if let Some(cached) = DESKTOP_THUMB_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        img.set_paintable(Some(&cached));
        img.set_pixel_size(icon_size);
        return true;
    }
    let should_enqueue = DESKTOP_THUMB_IN_FLIGHT.with(|cell| {
        let mut map = cell.borrow_mut();
        let entry = map.entry(key.clone());
        match entry {
            std::collections::hash_map::Entry::Occupied(mut occ) => {
                occ.get_mut().push((img.downgrade(), icon_size));
                false
            }
            std::collections::hash_map::Entry::Vacant(vac) => {
                vac.insert(vec![(img.downgrade(), icon_size)]);
                true
            }
        }
    });
    if should_enqueue {
        enqueue_desktop_thumbnail_decode(key);
    }
    false
}

fn build_aurora_gradient_texture(
    target_w: i32,
    target_h: i32,
    is_dark: bool,
) -> Option<gtk4::gdk::Texture> {
    let raw_w = target_w.max(1);
    let raw_h = target_h.max(1);
    // Los degradados suaves se escalan linealmente en GPU sin pérdida visual: acotar el lado
    // mayor a 512 px ahorra ~65 MB de RAM transitoria por monitor en pantallas 4K.
    let max_side = raw_w.max(raw_h);
    let (target_w, target_h) = if max_side > 512 {
        let ratio = 512.0 / max_side as f64;
        (
            ((raw_w as f64 * ratio).round() as i32).max(1),
            ((raw_h as f64 * ratio).round() as i32).max(1),
        )
    } else {
        (raw_w, raw_h)
    };
    let surface =
        gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, target_w, target_h).ok()?;
    {
        let cr = gtk4::cairo::Context::new(&surface).ok()?;
        let cx = target_w as f64 * 0.35;
        let cy = target_h as f64 * 0.25;
        let radius = (target_w as f64 - cx).hypot(target_h as f64 - cy);
        let grad = gtk4::cairo::RadialGradient::new(cx, cy, 0.0, cx, cy, radius);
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
    }
    let data = surface.take_data().ok()?;
    let bytes = glib::Bytes::from_owned(data.to_vec());
    let tex = gtk4::gdk::MemoryTexture::new(
        target_w,
        target_h,
        gtk4::gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &bytes,
        (target_w as usize) * 4,
    );
    Some(tex.upcast())
}

fn build_solid_color_texture(color_hex: &str) -> Option<gtk4::gdk::Texture> {
    let (r, g, b) = parse_wallpaper_hex_color(color_hex).unwrap_or((0x4D, 0xA6, 0xC2));
    // Cairo/GDK B8g8r8a8Premultiplied en little-endian: B, G, R, A
    let pixel = [b, g, r, 255u8];
    let mut buf = Vec::with_capacity(64 * 4);
    for _ in 0..64 {
        buf.extend_from_slice(&pixel);
    }
    let bytes = glib::Bytes::from_owned(buf);
    let tex = gtk4::gdk::MemoryTexture::new(
        8,
        8,
        gtk4::gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &bytes,
        8 * 4,
    );
    Some(tex.upcast())
}

fn build_centered_wallpaper_bytes(
    path: &Path,
    target_w: i32,
    target_h: i32,
) -> Option<(i32, i32, Vec<u8>)> {
    let target_w = target_w.max(1);
    let target_h = target_h.max(1);
    let loaded = gdk_pixbuf::Pixbuf::from_file(path).ok()?;
    let pixbuf = loaded.apply_embedded_orientation().unwrap_or(loaded);
    let surface =
        gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, target_w, target_h).ok()?;
    {
        let cr = gtk4::cairo::Context::new(&surface).ok()?;
        cr.set_source_rgb(0.05, 0.08, 0.14);
        let _ = cr.paint();
        let dx = (target_w - pixbuf.width()) as f64 / 2.0;
        let dy = (target_h - pixbuf.height()) as f64 / 2.0;
        gtk4::cairo::Context::set_source_pixbuf(&cr, &pixbuf, dx, dy);
        let _ = cr.paint();
    }
    let data = surface.take_data().ok()?;
    Some((target_w, target_h, data.to_vec()))
}

fn next_picture_load_generation(picture: &Picture) -> u64 {
    let next = unsafe { picture.data::<u64>("malus-wp-gen") }
        .map(|p| unsafe { *p.as_ref() }.wrapping_add(1))
        .unwrap_or(1);
    unsafe {
        picture.set_data("malus-wp-gen", next);
    }
    next
}

fn picture_load_generation(picture: &Picture) -> u64 {
    unsafe { picture.data::<u64>("malus-wp-gen") }
        .map(|p| unsafe { *p.as_ref() })
        .unwrap_or(0)
}

fn apply_cached_or_async_wallpaper(
    picture: &Picture,
    img_path: &Path,
    target_phys_w: i32,
    target_phys_h: i32,
    fit_tag: &'static str,
    fallback_fit: gtk4::ContentFit,
) {
    let target_w = target_phys_w.max(1);
    let target_h = target_phys_h.max(1);
    let load_gen = next_picture_load_generation(picture);
    let cache_dir = wallpaper_cache_dir();
    let cache_path = wallpaper_cache_path_for(&cache_dir, img_path, target_w, target_h, fit_tag);

    if let Some(ref cp) = cache_path {
        if let Some((w, h, bgra)) = load_cached_wallpaper_bytes(cp) {
            if let Some(tex) = memory_texture_from_bgra(w, h, bgra) {
                picture.set_paintable(Some(&tex));
                picture.set_content_fit(gtk4::ContentFit::Fill);
                return;
            }
        }
    }

    // Cache miss: decodificar y reescalar 4K fuera del hilo principal de GTK para no bloquear el login.
    let img_owned = img_path.to_path_buf();
    let img_fallback = img_path.to_path_buf();
    let cache_path_bg = cache_path;
    let pic_weak = picture.downgrade();
    let (tx, rx) = async_channel::bounded::<Option<(i32, i32, Vec<u8>)>>(1);

    std::thread::spawn(move || {
        let computed = if fit_tag == "center" {
            build_centered_wallpaper_bytes(&img_owned, target_w, target_h)
        } else {
            build_scaled_wallpaper_bytes(&img_owned, target_w, target_h)
        };
        if let (Some((w, h, ref bgra)), Some(ref cp)) = (&computed, &cache_path_bg) {
            save_cached_wallpaper_bytes(cp, *w, *h, bgra);
        }
        let _ = tx.send_blocking(computed);
    });

    glib::spawn_future_local(async move {
        let Ok(result) = rx.recv().await else {
            return;
        };
        let Some(pic) = pic_weak.upgrade() else {
            return;
        };
        if picture_load_generation(&pic) != load_gen {
            return;
        }
        if let Some((w, h, bgra)) = result {
            if let Some(tex) = memory_texture_from_bgra(w, h, bgra) {
                pic.set_paintable(Some(&tex));
                pic.set_content_fit(gtk4::ContentFit::Fill);
                return;
            }
        }
        pic.set_filename(Some(&img_fallback));
        pic.set_content_fit(fallback_fit);
    });
}

fn apply_image_with_fit_mode(
    picture: &Picture,
    img_path: &Path,
    target_phys_w: i32,
    target_phys_h: i32,
    fit_mode: WallpaperFitMode,
) {
    match fit_mode {
        WallpaperFitMode::Fill => {
            apply_cached_or_async_wallpaper(
                picture,
                img_path,
                target_phys_w,
                target_phys_h,
                "fill",
                gtk4::ContentFit::Cover,
            );
        }
        WallpaperFitMode::Fit => {
            let _ = next_picture_load_generation(picture);
            if let Ok(loaded) = gdk_pixbuf::Pixbuf::from_file(img_path) {
                let pb = loaded.apply_embedded_orientation().unwrap_or(loaded);
                let tex = gtk4::gdk::Texture::for_pixbuf(&pb);
                picture.set_paintable(Some(&tex));
            } else {
                picture.set_filename(Some(img_path));
            }
            picture.set_content_fit(gtk4::ContentFit::Contain);
        }
        WallpaperFitMode::Stretch => {
            let _ = next_picture_load_generation(picture);
            if let Ok(loaded) = gdk_pixbuf::Pixbuf::from_file(img_path) {
                let pb = loaded.apply_embedded_orientation().unwrap_or(loaded);
                let tex = gtk4::gdk::Texture::for_pixbuf(&pb);
                picture.set_paintable(Some(&tex));
            } else {
                picture.set_filename(Some(img_path));
            }
            picture.set_content_fit(gtk4::ContentFit::Fill);
        }
        WallpaperFitMode::Center => {
            apply_cached_or_async_wallpaper(
                picture,
                img_path,
                target_phys_w,
                target_phys_h,
                "center",
                gtk4::ContentFit::ScaleDown,
            );
        }
    }
}

fn apply_wallpaper_to_picture(
    picture: &Picture,
    window: &ApplicationWindow,
    cli_image: &Option<PathBuf>,
    target_phys_w: i32,
    target_phys_h: i32,
) {
    if let Some(ref img_path) = cli_image.as_ref().filter(|p| p.exists()) {
        apply_image_with_fit_mode(
            picture,
            img_path,
            target_phys_w,
            target_phys_h,
            WallpaperFitMode::Fill,
        );
        window.add_css_class("has-wallpaper-texture");
        return;
    }

    let wp_cfg = WallpaperConfig::load();
    let is_dark = is_dark_mode_active();
    match wp_cfg.mode {
        WallpaperMode::SolidColor => {
            if let Some(tex) = build_solid_color_texture(&wp_cfg.color_hex) {
                picture.set_paintable(Some(&tex));
                picture.set_content_fit(gtk4::ContentFit::Fill);
                window.add_css_class("has-wallpaper-texture");
                return;
            }
        }
        WallpaperMode::Gradient => {
            if let Some(tex) =
                build_aurora_gradient_texture(target_phys_w, target_phys_h, is_dark)
            {
                picture.set_paintable(Some(&tex));
                picture.set_content_fit(gtk4::ContentFit::Fill);
                window.add_css_class("has-wallpaper-texture");
                return;
            }
        }
        WallpaperMode::DynamicPair => {
            let chosen = if is_dark {
                wp_cfg.dark_image_path.as_deref()
            } else {
                wp_cfg.light_image_path.as_deref()
            };
            if let Some(p) = chosen.map(PathBuf::from).filter(|p| p.is_file()) {
                info!("Cargando fondo dinámico ({}): {:?}", if is_dark { "obscuro" } else { "claro" }, p);
                apply_image_with_fit_mode(
                    picture,
                    &p,
                    target_phys_w,
                    target_phys_h,
                    wp_cfg.fit_mode,
                );
                window.add_css_class("has-wallpaper-texture");
                return;
            }
        }
        WallpaperMode::Image => {
            if let Some(p) = wp_cfg
                .image_path
                .as_deref()
                .map(PathBuf::from)
                .filter(|p| p.is_file())
            {
                info!("Cargando imagen configurada de fondo: {:?}", p);
                apply_image_with_fit_mode(
                    picture,
                    &p,
                    target_phys_w,
                    target_phys_h,
                    wp_cfg.fit_mode,
                );
                window.add_css_class("has-wallpaper-texture");
                return;
            }
        }
    }

    let fallback_path = resolve_wallpaper_image_path(&None);
    if let Some(ref img_path) = fallback_path.as_ref().filter(|p| p.exists()) {
        info!("Cargando imagen de fondo: {:?}", img_path);
        apply_image_with_fit_mode(
            picture,
            img_path,
            target_phys_w,
            target_phys_h,
            wp_cfg.fit_mode,
        );
        window.add_css_class("has-wallpaper-texture");
    } else if let Some(tex) = build_aurora_gradient_texture(target_phys_w, target_phys_h, is_dark) {
        picture.set_paintable(Some(&tex));
        picture.set_content_fit(gtk4::ContentFit::Fill);
        window.add_css_class("has-wallpaper-texture");
    }
}

static CURRENT_IS_DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    static REGISTERED_POPOVERS: RefCell<Vec<glib::WeakRef<Popover>>> = RefCell::new(Vec::new());
    static DESKTOP_LAYOUT_ANIM_GEN: Cell<u64> = const { Cell::new(0) };
    static WALLPAPER_GLASS_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    static CACHED_ACCENT_COLOR: Cell<(f64, f64, f64)> = const { Cell::new((0.04, 0.52, 1.0)) };
    static CACHED_CLICK_WALLPAPER_SHOWS_DESKTOP: Cell<u8> = const { Cell::new(0) };
}

fn cached_accent_color() -> (f64, f64, f64) {
    CACHED_ACCENT_COLOR.with(Cell::get)
}

fn refresh_cached_accent_color() {
    let color = malus_de_common::config::load_accent_color();
    CACHED_ACCENT_COLOR.with(|cell| cell.set(color));
}

fn cached_click_wallpaper_shows_desktop() -> u8 {
    CACHED_CLICK_WALLPAPER_SHOWS_DESKTOP.with(Cell::get)
}

fn refresh_cached_desktop_dock_config() {
    let mode = malus_de_common::config::DesktopDockConfig::load().click_wallpaper_shows_desktop;
    CACHED_CLICK_WALLPAPER_SHOWS_DESKTOP.with(|cell| cell.set(mode));
}

fn apply_wallpaper_liquid_glass_opacity(opacity: f64) {
    let scale = malus_de_common::config::liquid_glass_scale_for(opacity);
    let dark_a = malus_de_common::config::scaled_liquid_glass_alpha(0.78, scale, 0.14, 0.96);
    let light_a = malus_de_common::config::scaled_liquid_glass_alpha(0.76, scale, 0.14, 0.96);
    let css = format!(
        "popover.desktop-popover-menu > contents, \
         popover.desktop-popover-menu > contents.background {{ \
             background-color: rgba(30, 30, 36, {dark_a:.3}); \
         }} \
         popover.desktop-popover-menu.light-popover > contents, \
         popover.desktop-popover-menu.light-popover > contents.background, \
         popover.light-popover.desktop-popover-menu > contents, \
         popover.light-popover > contents {{ \
             background-color: rgba(244, 246, 250, {light_a:.3}); \
         }}"
    );
    WALLPAPER_GLASS_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

pub fn is_dark_mode_active() -> bool {
    CURRENT_IS_DARK.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn set_is_dark_mode(is_dark: bool) {
    CURRENT_IS_DARK.store(is_dark, std::sync::atomic::Ordering::SeqCst);
    if let Some(gtk_settings) = gtk4::Settings::default() {
        gtk_settings.set_gtk_application_prefer_dark_theme(is_dark);
    }
    update_all_registered_popovers(is_dark);
}

pub fn register_wallpaper_popover(popover: &Popover) {
    let is_dark = is_dark_mode_active();
    if is_dark {
        popover.remove_css_class("light-popover");
    } else {
        popover.add_css_class("light-popover");
    }

    let pop_weak = popover.downgrade();
    popover.connect_show(move |_| {
        if let Some(pop) = pop_weak.upgrade() {
            let is_dark = is_dark_mode_active();
            if pop.has_css_class("light-popover") == is_dark {
                apply_theme_to_popover(&pop, is_dark);
            }
        }
    });

    REGISTERED_POPOVERS.with(|list| {
        let mut l = list.borrow_mut();
        l.retain(|w| w.upgrade().is_some());
        l.push(popover.downgrade());
    });
}

pub fn update_all_registered_popovers(is_dark: bool) {
    REGISTERED_POPOVERS.with(|list| {
        let mut l = list.borrow_mut();
        l.retain(|w| {
            if let Some(pop) = w.upgrade() {
                apply_theme_to_popover(&pop, is_dark);
                true
            } else {
                false
            }
        });
    });
}

fn close_all_registered_popovers() {
    REGISTERED_POPOVERS.with(|list| {
        let mut l = list.borrow_mut();
        l.retain(|w| {
            if let Some(pop) = w.upgrade() {
                pop.popdown();
                true
            } else {
                false
            }
        });
    });
}

fn slot_needs_role_rebuild(
    prev_is_primary: bool,
    prev_desktop_size: (i32, i32),
    next_is_primary: bool,
    next_desktop_size: (i32, i32),
) -> bool {
    // Todas las pantallas tienen rejilla de iconos: se rehace si cambia su tamaño.
    prev_is_primary != next_is_primary || prev_desktop_size != next_desktop_size
}

/// Posiciones de la rejilla de iconos de `monitor`: las compartidas en la principal y las
/// propias de cada pantalla secundaria.
fn grid_icon_positions_for(
    monitor: Option<&gtk4::gdk::Monitor>,
    is_primary: bool,
    primary_positions: &IconPositions,
) -> IconPositions {
    match monitor {
        Some(m) if !is_primary => secondary_icon_positions(&monitor_desktop_key(m)),
        _ => primary_positions.clone(),
    }
}

fn monitor_geometry_ready(monitor: &gtk4::gdk::Monitor) -> bool {
    let geo = monitor.geometry();
    geo.width() > 0 && geo.height() > 0
}

/// Desconecta el manejador interno `invalidate` de `gtk4-layer-shell` sobre este monitor.
/// De lo contrario, al quitar un monitor físico (`wl_registry.global_remove`), `gtk4-layer-shell`
/// llama a `gtk_layer_set_monitor(win, NULL)` y remapea/destruye `zwlr_layer_surface_v1`,
/// provocando que GTK4 envíe `commit()` tras destruir y Smithay 0.7.0 cierre el proceso con `InvalidSize`.
fn disconnect_layer_shell_monitor_invalidate(monitor: &gtk4::gdk::Monitor) {
    use glib::translate::{IntoGlib, ToGlibPtr};
    let mon_type = gtk4::gdk::Monitor::static_type().into_glib();
    let mon_ptr: *mut gtk4::gdk::ffi::GdkMonitor = monitor.to_glib_none().0;
    unsafe {
        let sig_id = glib::gobject_ffi::g_signal_lookup(c"invalidate".as_ptr(), mon_type);
        if sig_id != 0 {
            glib::gobject_ffi::g_signal_handlers_disconnect_matched(
                mon_ptr as *mut glib::gobject_ffi::GObject,
                glib::gobject_ffi::G_SIGNAL_MATCH_ID,
                sig_id,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
    }
}

fn ensure_monitor_sync_hooks(
    monitor: &gtk4::gdk::Monitor,
    sync_handler: &Rc<RefCell<Option<Rc<dyn Fn()>>>>,
) {
    let already_hooked = unsafe { monitor.data::<bool>("malus-wp-mon-hooked") }.is_some();
    if already_hooked {
        return;
    }
    unsafe {
        monitor.set_data("malus-wp-mon-hooked", true);
    }
    let trigger = {
        let sync_c = sync_handler.clone();
        Rc::new(move || {
            if let Some(sched) = sync_c.borrow().as_ref() {
                sched();
            }
        })
    };
    let t1 = trigger.clone();
    monitor.connect_geometry_notify(move |_| t1());
    let t2 = trigger.clone();
    monitor.connect_scale_factor_notify(move |_| t2());
    let t3 = trigger;
    monitor.connect_connector_notify(move |_| t3());
}

struct WallpaperWindowSlot {
    monitor: Option<gtk4::gdk::Monitor>,
    window: ApplicationWindow,
    icons_window: Option<ApplicationWindow>,
    root_overlay: Overlay,
    picture: Picture,
    role_host: Option<Overlay>,
    key_controller: Option<EventControllerKey>,
    phys_w: i32,
    phys_h: i32,
    desktop_w: i32,
    desktop_h: i32,
    is_primary: bool,
    /// Margen superior de su rejilla de iconos (ver [`grid_top_margin`]).
    top_margin: f64,
}

/// Margen superior de la rejilla de iconos: el hueco de la barra de menús en la pantalla
/// principal y, si se muestra en ellas («Mostrar en la pantalla secundaria»), en las secundarias.
fn grid_top_margin(is_primary: bool) -> f64 {
    if is_primary || malus_de_common::config::MenuBarConfig::load().show_on_secondary_displays {
        DESKTOP_TOP_MARGIN
    } else {
        DESKTOP_SECONDARY_TOP_MARGIN
    }
}

/// La rejilla del slot hay que rehacerla: cambió su papel, su tamaño o su margen superior.
fn slot_role_is_stale(slot: &WallpaperWindowSlot, is_primary: bool, desktop_size: (i32, i32)) -> bool {
    slot_needs_role_rebuild(
        slot.is_primary,
        (slot.desktop_w, slot.desktop_h),
        is_primary,
        desktop_size,
    ) || (slot.top_margin - grid_top_margin(is_primary)).abs() > 0.5
}

thread_local! {
    /// Vigila `menubar.toml`: la barra en las pantallas secundarias cambia el margen de sus rejillas.
    static WALLPAPER_MENUBAR_MONITOR: RefCell<Option<gio::FileMonitor>> = const { RefCell::new(None) };
}

fn park_layer_window(win: ApplicationWindow) -> ApplicationWindow {
    win.set_opacity(0.0);
    win.set_can_target(false);
    if gtk4_layer_shell::is_supported() {
        win.set_keyboard_mode(KeyboardMode::None);
    }
    win.set_default_size(1, 1);
    // Cerrar la ventana de forma diferida tras estabilizar el hotplug para evitar fugas
    // acumulativas de superficies Wayland y árboles GTK en `parked_windows`.
    let win_weak = win.downgrade();
    glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
        if let Some(w) = win_weak.upgrade() {
            w.close();
        }
    });
    win
}

fn park_wallpaper_slot(mut slot: WallpaperWindowSlot) -> Vec<ApplicationWindow> {
    let mut parked = Vec::with_capacity(2);
    if let Some(kc) = slot.key_controller.take() {
        if let Some(ref icons_win) = slot.icons_window {
            icons_win.remove_controller(&kc);
        } else {
            slot.window.remove_controller(&kc);
        }
    }
    if let Some(host) = slot.role_host.take() {
        if let Some(ref icons_win) = slot.icons_window {
            icons_win.set_child(gtk4::Widget::NONE);
        } else {
            slot.root_overlay.remove_overlay(&host);
        }
    }
    if let Some(icons_win) = slot.icons_window.take() {
        parked.push(park_layer_window(icons_win));
    }
    slot.picture.set_paintable(gtk4::gdk::Paintable::NONE);
    slot.root_overlay.set_visible(false);
    parked.push(park_layer_window(slot.window));
    parked
}

pub fn apply_theme_to_popover(popover: &Popover, is_dark: bool) {
    if is_dark {
        popover.remove_css_class("light-popover");
    } else {
        popover.add_css_class("light-popover");
    }
    update_menu_text_theme(popover.upcast_ref(), is_dark);
    popover.queue_draw();
}

fn update_menu_text_theme(widget: &gtk4::Widget, is_dark: bool) {
    if widget.is::<Label>() || widget.is::<gtk4::Image>() {
        let (target, stale) = if is_dark {
            ("menu-dark-text", "menu-light-text")
        } else {
            ("menu-light-text", "menu-dark-text")
        };
        if widget.has_css_class(stale) {
            widget.remove_css_class(stale);
        }
        if !widget.has_css_class(target) {
            widget.add_css_class(target);
        }
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        child = current.next_sibling();
        update_menu_text_theme(&current, is_dark);
    }
}

/// Curva de aceleración cúbica ease-out (estilo macOS) para transiciones fluidas.
pub fn ease_out_cubic(t: f64) -> f64 {
    let progress = t.clamp(0.0, 1.0);
    1.0 - (1.0 - progress).powi(3)
}

/// Anima suavemente la opacidad de un widget de 0.0 a 1.0 mediante el frame-clock nativo de GTK4
/// con aceleración cubic ease-out, garantizando 100% de alineación sin desfases de geometría.
#[allow(dead_code)]
pub fn animate_widget_fade_in<W: IsA<gtk4::Widget>>(widget: &W, duration_ms: i64) {
    widget.set_opacity(0.0);
    let start_time: Rc<Cell<Option<i64>>> = Rc::new(Cell::new(None));
    let start_time_clone = start_time.clone();

    widget.add_tick_callback(move |w, frame_clock| {
        // Esperar a que el widget esté efectivamente mapeado en pantalla antes de iniciar el conteo
        if !w.is_mapped() {
            if start_time_clone.get().is_some() {
                // Si ya había iniciado y se desmapeó (ej. popover cerrado por el usuario), cancelar
                return glib::ControlFlow::Break;
            }
            return glib::ControlFlow::Continue;
        }

        let now = frame_clock.frame_time() / 1000;
        let start = match start_time_clone.get() {
            Some(t) => t,
            None => {
                start_time_clone.set(Some(now));
                now
            }
        };

        let elapsed = now - start;
        if elapsed == 0 {
            return glib::ControlFlow::Continue;
        }
        if elapsed >= duration_ms {
            w.set_opacity(1.0);
            glib::ControlFlow::Break
        } else {
            let progress = elapsed as f64 / duration_ms as f64;
            let eased = ease_out_cubic(progress);
            w.set_opacity(eased);
            glib::ControlFlow::Continue
        }
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StackCategory {
    Screenshots,
    Images,
    Documents,
    Videos,
    Audio,
    Code,
    Archives,
    Folders,
    Other,
}

impl StackCategory {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Screenshots => t("wallpaper.stack_screenshots"),
            Self::Images => t("wallpaper.stack_images"),
            Self::Documents => t("wallpaper.stack_documents"),
            Self::Videos => t("wallpaper.stack_videos"),
            Self::Audio => t("wallpaper.stack_audio"),
            Self::Code => t("wallpaper.stack_code"),
            Self::Archives => t("wallpaper.stack_archives"),
            Self::Folders => t("wallpaper.stack_folders"),
            Self::Other => t("wallpaper.stack_other"),
        }
    }

    pub fn icon_name(&self) -> &'static str {
        match self {
            Self::Screenshots => "camera-photo-symbolic",
            Self::Images => "folder-pictures-symbolic",
            Self::Documents => "folder-documents-symbolic",
            Self::Videos => "folder-videos-symbolic",
            Self::Audio => "folder-music-symbolic",
            Self::Code => "text-x-script-symbolic",
            Self::Archives => "package-x-generic-symbolic",
            Self::Folders => "folder-symbolic",
            Self::Other => "text-x-generic-symbolic",
        }
    }

    pub fn categorize(path: &Path, content_type: Option<&str>) -> Self {
        if path.is_dir() {
            return Self::Folders;
        }

        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        if file_name.starts_with("captura")
            || file_name.starts_with("screenshot")
            || file_name.contains("screengrab")
        {
            return Self::Screenshots;
        }

        if let Some(ct) = content_type {
            if ct.starts_with("image/") {
                return Self::Images;
            }
            if ct.starts_with("video/") {
                return Self::Videos;
            }
            if ct.starts_with("audio/") {
                return Self::Audio;
            }
            if ct == "application/pdf" {
                return Self::Documents;
            }
        }

        match extension.as_str() {
            "jpg" | "jpeg" | "png" | "webp" | "svg" | "gif" | "avif" | "heic" | "bmp" => {
                Self::Images
            }
            "pdf" | "doc" | "docx" | "txt" | "md" | "rtf" | "odt" | "xls" | "xlsx" | "ppt"
            | "pptx" | "csv" => Self::Documents,
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "flv" => Self::Videos,
            "mp3" | "flac" | "wav" | "ogg" | "m4a" | "aac" => Self::Audio,
            "rs" | "py" | "js" | "ts" | "c" | "cpp" | "h" | "html" | "css" | "json" | "toml"
            | "sh" | "bash" | "yml" | "yaml" => Self::Code,
            "zip" | "tar" | "gz" | "bz2" | "xz" | "7z" | "rar" => Self::Archives,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconLayoutMetrics {
    pub icon_size: i32,
    pub box_width: i32,
    pub box_height: i32,
    pub spacing: i32,
}

impl IconLayoutMetrics {
    pub fn from_config(config: &DesktopIconsConfig) -> Self {
        let shared = config.icon_grid_metrics();
        Self {
            icon_size: shared.icon_size,
            box_width: shared.box_width,
            box_height: shared.box_height,
            spacing: shared.spacing,
        }
    }

    pub fn cell_width(&self) -> i32 {
        self.box_width + self.spacing
    }

    pub fn cell_height(&self) -> i32 {
        self.box_height + self.spacing
    }
}

fn icon_positions_path() -> Option<PathBuf> {
    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    if config_dir.ends_with("malus-de") {
        Some(config_dir.join("desktop-icons.json"))
    } else {
        Some(config_dir.join("malus-de/desktop-icons.json"))
    }
}

fn load_icon_positions() -> HashMap<PathBuf, (f64, f64)> {
    let Some(path) = icon_positions_path() else {
        warn!("No se pudo determinar dónde guardar las posiciones de los iconos.");
        return HashMap::new();
    };

    match fs::read(&path) {
        Ok(contents) => match serde_json::from_slice(&contents) {
            Ok(positions) => positions,
            Err(error) => {
                warn!(
                    "No se pudieron leer las posiciones de iconos {:?}: {}",
                    path, error
                );
                HashMap::new()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
        Err(error) => {
            warn!(
                "No se pudieron leer las posiciones de iconos {:?}: {}",
                path, error
            );
            HashMap::new()
        }
    }
}

type IconPositions = Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>;

/// Rejilla de iconos de una pantalla. La principal muestra todo lo que no está en la rejilla de
/// una pantalla secundaria conectada; cada secundaria, solo los iconos que se movieron a ella.
struct DesktopGrid {
    /// Identidad de la pantalla (`None` = principal).
    key: Option<String>,
    positions: std::rc::Weak<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    icons: glib::WeakRef<Fixed>,
    refresh: std::rc::Weak<dyn Fn()>,
}

thread_local! {
    static DESKTOP_GRIDS: RefCell<Vec<DesktopGrid>> = const { RefCell::new(Vec::new()) };
    /// Posiciones de los iconos de cada pantalla secundaria (se recuerdan aunque se desconecte).
    static SECONDARY_ICON_POSITIONS: RefCell<HashMap<String, IconPositions>> =
        RefCell::new(HashMap::new());
    static DESKTOP_GRIDS_REFRESH_PENDING: Cell<bool> = const { Cell::new(false) };
}

/// Identidad de una pantalla para recordar sus iconos (la misma que usa la barra de menús).
fn monitor_desktop_key(monitor: &gtk4::gdk::Monitor) -> String {
    malus_de_common::config::menubar_display_key(
        monitor.manufacturer().as_deref(),
        monitor.model().as_deref(),
        monitor.connector().as_deref(),
    )
}

/// Archivo de posiciones de la pantalla secundaria `key`.
fn secondary_icon_positions_path(key: &str) -> Option<PathBuf> {
    let base = icon_positions_path()?;
    let safe: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    Some(base.with_file_name(format!("desktop-icons-{safe}.json")))
}

fn read_icon_positions_file(path: &Path) -> HashMap<PathBuf, (f64, f64)> {
    match fs::read(path) {
        Ok(contents) => serde_json::from_slice(&contents).unwrap_or_else(|error| {
            warn!("No se pudieron leer las posiciones de iconos {:?}: {}", path, error);
            HashMap::new()
        }),
        Err(_) => HashMap::new(),
    }
}

/// Posiciones de los iconos de la pantalla secundaria `key` (compartidas entre reconstrucciones).
fn secondary_icon_positions(key: &str) -> IconPositions {
    SECONDARY_ICON_POSITIONS.with(|cell| {
        cell.borrow_mut()
            .entry(key.to_string())
            .or_insert_with(|| {
                let map = secondary_icon_positions_path(key)
                    .map(|p| read_icon_positions_file(&p))
                    .unwrap_or_default();
                Rc::new(RefCell::new(map))
            })
            .clone()
    })
}

/// Pantalla secundaria a la que pertenecen estas posiciones (`None` = principal).
fn icon_positions_owner_key(positions: &IconPositions) -> Option<String> {
    SECONDARY_ICON_POSITIONS.with(|cell| {
        cell.borrow()
            .iter()
            .find(|(_, rc)| Rc::ptr_eq(rc, positions))
            .map(|(k, _)| k.clone())
    })
}

fn icon_positions_file_for(positions: &HashMap<PathBuf, (f64, f64)>) -> Option<PathBuf> {
    let ptr = positions as *const HashMap<PathBuf, (f64, f64)>;
    let secondary = SECONDARY_ICON_POSITIONS.with(|cell| {
        cell.borrow()
            .iter()
            .find(|(_, rc)| std::ptr::eq(rc.as_ptr() as *const _, ptr))
            .map(|(k, _)| k.clone())
    });
    match secondary {
        Some(key) => secondary_icon_positions_path(&key),
        None => icon_positions_path(),
    }
}

thread_local! {
    /// Configuración de cada rejilla y la pantalla a la que pertenece (`None` = principal).
    static DESKTOP_GRID_CONFIGS: RefCell<Vec<(std::rc::Weak<RefCell<DesktopIconsConfig>>, Option<String>)>> =
        const { RefCell::new(Vec::new()) };
}

/// Configuración de la rejilla de estas posiciones (con la ordenación y el apilado de su pantalla).
fn new_grid_config(positions: &IconPositions) -> Rc<RefCell<DesktopIconsConfig>> {
    let key = icon_positions_owner_key(positions);
    let cfg = Rc::new(RefCell::new(
        DesktopIconsConfig::load().for_display(key.as_deref()),
    ));
    DESKTOP_GRID_CONFIGS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(w, _)| w.upgrade().is_some());
        list.push((Rc::downgrade(&cfg), key));
    });
    cfg
}

fn grid_config_display(config: &Rc<RefCell<DesktopIconsConfig>>) -> Option<String> {
    DESKTOP_GRID_CONFIGS.with(|cell| {
        cell.borrow()
            .iter()
            .find(|(w, _)| w.upgrade().is_some_and(|c| Rc::ptr_eq(&c, config)))
            .and_then(|(_, k)| k.clone())
    })
}

/// Vuelve a leer la configuración de la rejilla (tras cambiar `desktop.toml`).
fn reload_grid_config(config: &Rc<RefCell<DesktopIconsConfig>>) -> DesktopIconsConfig {
    DesktopIconsConfig::load().for_display(grid_config_display(config).as_deref())
}

/// Guarda la configuración de la rejilla: su ordenación y apilado, en su pantalla.
fn save_grid_config(config: &Rc<RefCell<DesktopIconsConfig>>, view: &DesktopIconsConfig) {
    let display = grid_config_display(config);
    if let Err(err) = DesktopIconsConfig::save_for_display(view, display.as_deref()) {
        warn!("No se pudo guardar la configuración del escritorio: {err}");
    }
}

fn register_desktop_grid(positions: &IconPositions, icons: &Fixed, refresh: &Rc<dyn Fn()>) {
    let key = icon_positions_owner_key(positions);
    DESKTOP_GRIDS.with(|cell| {
        let mut grids = cell.borrow_mut();
        grids.retain(|g| g.icons.upgrade().is_some());
        grids.push(DesktopGrid {
            key,
            positions: Rc::downgrade(positions),
            icons: icons.downgrade(),
            refresh: Rc::downgrade(refresh),
        });
    });
}

/// Rejilla en uso: sigue en su ventana (las de pantallas desconectadas se quitan de ella).
fn desktop_grid_is_live(grid: &DesktopGrid) -> bool {
    grid.icons.upgrade().is_some_and(|f| f.root().is_some())
}

/// El icono está en la rejilla de una pantalla secundaria conectada.
fn path_claimed_by_secondary_grid(path: &Path) -> bool {
    DESKTOP_GRIDS.with(|cell| {
        cell.borrow().iter().any(|g| {
            g.key.is_some()
                && desktop_grid_is_live(g)
                && g.positions
                    .upgrade()
                    .is_some_and(|p| p.try_borrow().is_ok_and(|m| m.contains_key(path)))
        })
    })
}

/// El icono se muestra en la rejilla de estas posiciones.
fn grid_owns_desktop_path(positions: &IconPositions, path: &Path) -> bool {
    if icon_positions_owner_key(positions).is_some() {
        positions.borrow().contains_key(path)
    } else {
        !path_claimed_by_secondary_grid(path)
    }
}

/// Lleva el icono a la rejilla de `positions`: lo quita de las demás (y guarda sus posiciones).
fn claim_desktop_path_for_grid(positions: &IconPositions, path: &Path) {
    let others: Vec<IconPositions> = DESKTOP_GRIDS.with(|cell| {
        cell.borrow()
            .iter()
            .filter_map(|g| g.positions.upgrade())
            .filter(|p| !Rc::ptr_eq(p, positions))
            .collect()
    });
    let mut seen: Vec<IconPositions> = Vec::new();
    for other in others {
        if seen.iter().any(|s| Rc::ptr_eq(s, &other)) {
            continue;
        }
        seen.push(other.clone());
        let removed = other.borrow_mut().remove(path).is_some();
        if removed {
            save_icon_positions(&other.borrow());
        }
    }
}

/// Rehace todas las rejillas en uso poco después (tras mover iconos entre pantallas o
/// conectar o desconectar una).
fn refresh_all_desktop_grids_soon() {
    if DESKTOP_GRIDS_REFRESH_PENDING.with(|p| p.replace(true)) {
        return;
    }
    glib::timeout_add_local_once(std::time::Duration::from_millis(150), || {
        DESKTOP_GRIDS_REFRESH_PENDING.with(|p| p.set(false));
        let refreshes: Vec<Rc<dyn Fn()>> = DESKTOP_GRIDS.with(|cell| {
            let mut grids = cell.borrow_mut();
            grids.retain(|g| g.icons.upgrade().is_some());
            grids
                .iter()
                .filter(|g| desktop_grid_is_live(g))
                .filter_map(|g| g.refresh.upgrade())
                .collect()
        });
        for refresh in refreshes {
            refresh();
        }
    });
}

fn save_icon_positions(positions: &HashMap<PathBuf, (f64, f64)>) {
    let Some(path) = icon_positions_file_for(positions) else {
        warn!("No se pudo determinar dónde guardar las posiciones de los iconos.");
        return;
    };
    let Some(parent) = path.parent() else {
        warn!(
            "La ruta de posiciones de iconos no tiene carpeta padre: {:?}",
            path
        );
        return;
    };

    let result = (|| -> std::io::Result<()> {
        fs::create_dir_all(parent)?;
        let contents = serde_json::to_vec(positions).map_err(std::io::Error::other)?;
        let temporary_path = path.with_extension("json.tmp");
        fs::write(&temporary_path, contents)?;
        fs::rename(&temporary_path, &path)
    })();
    if let Err(error) = result {
        warn!(
            "No se pudieron guardar las posiciones de iconos {:?}: {}",
            path, error
        );
    }
}

fn find_icon_at(
    fixed: &Fixed,
    x: f64,
    y: f64,
    rubberband: &impl IsA<gtk4::Widget>,
) -> Option<(PathBuf, gtk4::Widget, (f64, f64))> {
    let mut child = fixed.last_child();
    let rb_widget = rubberband.as_ref();
    while let Some(item) = child {
        child = item.prev_sibling();
        if item == *rb_widget {
            continue;
        }
        let (ix, iy) = fixed.child_position(&item);
        let iw = item.width().max(item.width_request()).max(64) as f64;
        let ih = item.height().max(item.height_request()).max(64) as f64;
        if x >= ix && x <= ix + iw && y >= iy && y <= iy + ih {
            if let Some(p) = widget_desktop_path(&item) {
                if p.symlink_metadata().is_ok() {
                    let pointer_offset = (x - ix, y - iy);
                    return Some((p, item, pointer_offset));
                }
            }
        }
    }
    None
}

fn is_point_over_icon(fixed: &Fixed, x: f64, y: f64, rubberband: &impl IsA<gtk4::Widget>) -> bool {
    let mut child = fixed.first_child();
    let rb_widget = rubberband.as_ref();
    while let Some(item) = child {
        child = item.next_sibling();
        if item == *rb_widget {
            continue;
        }
        let (ix, iy) = fixed.child_position(&item);
        let iw = item.width().max(item.width_request()).max(64) as f64;
        let ih = item.height().max(item.height_request()).max(64) as f64;
        if x >= ix && x <= ix + iw && y >= iy && y <= iy + ih {
            return true;
        }
    }
    false
}

fn widget_desktop_path(widget: &gtk4::Widget) -> Option<PathBuf> {
    if widget.has_css_class("desktop-rubberband") {
        return None;
    }
    if let Some(p_ptr) = unsafe { widget.data::<PathBuf>("desktop_item_path") } {
        return Some(unsafe { p_ptr.as_ref() }.clone());
    }
    if widget.has_css_class("desktop-icon") {
        if let Some(p_str) = widget.property::<Option<String>>("tooltip-text") {
            return Some(PathBuf::from(p_str));
        }
    }
    None
}

fn move_desktop_icon(fixed: &Fixed, path: &Path, position: (f64, f64)) -> bool {
    let mut child = fixed.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if widget_desktop_path(&item).as_deref() == Some(path) {
            fixed.move_(&item, position.0, position.1);
            item.remove_css_class("desktop-icon-dragging");
            return true;
        }
    }
    false
}

pub fn clamp_icon_position(
    x: f64,
    y: f64,
    pointer_offset: (f64, f64),
    metrics: &IconLayoutMetrics,
    desktop_size: (i32, i32),
    top_margin: f64,
) -> (f64, f64) {
    let min_x = 16.0;
    let max_x = (desktop_size.0 - metrics.box_width - 16).max(16) as f64;
    let min_y = top_margin;
    let max_y = (desktop_size.1 - metrics.box_height - 20).max(min_y as i32) as f64;

    (
        (x - pointer_offset.0).round().clamp(min_x, max_x),
        (y - pointer_offset.1).round().clamp(min_y, max_y),
    )
}

pub fn dragged_icon_position(
    original_position: (f64, f64),
    pointer_offset: (f64, f64),
    drag_offset: (f64, f64),
    metrics: &IconLayoutMetrics,
    desktop_size: (i32, i32),
    top_margin: f64,
) -> (f64, f64) {
    clamp_icon_position(
        original_position.0 + pointer_offset.0 + drag_offset.0,
        original_position.1 + pointer_offset.1 + drag_offset.1,
        pointer_offset,
        metrics,
        desktop_size,
        top_margin,
    )
}

pub fn snap_position_to_grid(
    pos: (f64, f64),
    metrics: &IconLayoutMetrics,
    align_left: bool,
    desktop_size: (i32, i32),
    top_margin: f64,
) -> (f64, f64) {
    let cell_w = metrics.cell_width() as f64;
    let cell_h = metrics.cell_height() as f64;
    let snapped_y = top_margin + ((pos.1 - top_margin).max(0.0) / cell_h).round() * cell_h;

    let snapped_x = if align_left {
        let base_x = 16.0;
        let col = ((pos.0 - base_x).max(0.0) / cell_w).round();
        base_x + col * cell_w
    } else {
        let base_x = (desktop_size.0 - metrics.box_width - 16).max(16) as f64;
        let col = ((base_x - pos.0).max(0.0) / cell_w).round();
        (base_x - col * cell_w).max(16.0)
    };

    (
        snapped_x.clamp(
            16.0,
            (desktop_size.0 - metrics.box_width - 16).max(16) as f64,
        ),
        snapped_y.clamp(
            top_margin,
            (desktop_size.1 - metrics.box_height - 20).max(top_margin as i32) as f64,
        ),
    )
}

pub fn calculate_grid_position(
    index: usize,
    rows: usize,
    metrics: &IconLayoutMetrics,
    align_left: bool,
    desktop_size: (i32, i32),
    top_margin: f64,
) -> (f64, f64) {
    let rows = rows.max(1);
    let column = index / rows;
    let row = index % rows;
    let y = top_margin + (row as i32 * metrics.cell_height()) as f64;
    let x = if align_left {
        16.0 + (column as i32 * metrics.cell_width()) as f64
    } else {
        (desktop_size.0 - metrics.box_width - 16 - column as i32 * metrics.cell_width()).max(16)
            as f64
    };
    (
        x.clamp(
            16.0,
            (desktop_size.0 - metrics.box_width - 16).max(16) as f64,
        ),
        y.clamp(
            top_margin,
            (desktop_size.1 - metrics.box_height - 20).max(top_margin as i32) as f64,
        ),
    )
}

pub fn find_first_free_grid_index(
    occupied: &HashMap<PathBuf, (f64, f64)>,
    rows: usize,
    metrics: &IconLayoutMetrics,
    align_left: bool,
    desktop_size: (i32, i32),
    top_margin: f64,
) -> usize {
    let tol_x = (metrics.cell_width() as f64 * 0.45).max(16.0);
    let tol_y = (metrics.cell_height() as f64 * 0.45).max(16.0);
    let max_slots = occupied.len().saturating_add(64);
    for idx in 0..max_slots {
        let (cx, cy) =
            calculate_grid_position(idx, rows, metrics, align_left, desktop_size, top_margin);
        let taken = occupied
            .values()
            .any(|&(ox, oy)| (ox - cx).abs() < tol_x && (oy - cy).abs() < tol_y);
        if !taken {
            return idx;
        }
    }
    occupied.len()
}

fn resolve_desktop_dir() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let user_dirs_file = config_home.join("user-dirs.dirs");

    let contents = match fs::read_to_string(&user_dirs_file) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            warn!("No se pudo leer {:?}: {}", user_dirs_file, error);
            String::new()
        }
    };

    Some(desktop_dir_from_config(&contents, &home))
}

fn desktop_dir_from_config(contents: &str, home: &Path) -> PathBuf {
    contents
        .lines()
        .find_map(|line| {
            let value = line.trim().strip_prefix("XDG_DESKTOP_DIR=")?;
            Some(path_from_user_dir_value(value, home))
        })
        .unwrap_or_else(|| home.join("Escritorio"))
}

fn path_from_user_dir_value(value: &str, home: &Path) -> PathBuf {
    let value = value.trim();
    let value = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .or_else(|| {
            value
                .strip_prefix('\'')
                .and_then(|value| value.strip_suffix('\''))
        })
        .unwrap_or(value);

    if value == "$HOME" || value == "${HOME}" {
        return home.to_path_buf();
    }
    if let Some(relative) = value
        .strip_prefix("$HOME/")
        .or_else(|| value.strip_prefix("${HOME}/"))
    {
        return home.join(relative);
    }

    let path = PathBuf::from(value);
    if path.is_absolute() {
        path
    } else {
        home.join(path)
    }
}

/// Lanza un `.desktop` ya comprobado por `malus_de_dialogs::open_desktop_launcher`.
fn launch_trusted_desktop_file(path: &Path) {
    if malus_de_common::apps::spawn_desktop_entry_path(path).is_ok() {
        return;
    }
    if let Some(app_info) = gio::DesktopAppInfo::from_filename(path) {
        if app_info.launch(&[], None::<&gio::AppLaunchContext>).is_ok() {
            return;
        }
    }
    warn!("No se pudo iniciar la aplicación {:?} en el escritorio", path);
}

fn launch_file(file: &gio::File) {
    if let Some(path) = file.path() {
        if path.extension().and_then(|s| s.to_str()) == Some("desktop") {
            // Un lanzador sin confianza pregunta antes de ejecutarse (ADR 0024, A1).
            let target = path.clone();
            malus_de_dialogs::open_desktop_launcher(&path, None, move || {
                launch_trusted_desktop_file(&target);
            });
            return;
        }
    }
    let target = file
        .path()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| file.uri().to_string());
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(&target);
    malus_de_common::config::apply_isolated_environment(&mut cmd);
    if let Err(error) = cmd.spawn() {
        warn!("No se pudo abrir {:?}: {}", file, error);
    }
}

/// Busca el widget del icono del escritorio que representa `path`.
fn desktop_icon_widget_for_path(icons: &Fixed, path: &Path) -> Option<gtk4::Widget> {
    let mut child = icons.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if item.has_css_class("desktop-icon")
            && item.is_visible()
            && widget_desktop_path(&item).as_deref() == Some(path)
        {
            return Some(item);
        }
    }
    None
}

/// Estado de una capa de iconos del escritorio que Quick Look necesita para navegar con las
/// flechas (como en Finder: la vista previa sigue a la selección).
struct DesktopQuickLookNav {
    icons: glib::WeakRef<Fixed>,
    selected_paths: Rc<RefCell<HashSet<PathBuf>>>,
    focused_path: Rc<RefCell<Option<PathBuf>>>,
    config: Rc<RefCell<DesktopIconsConfig>>,
}

thread_local! {
    /// Capas de iconos del escritorio (una por monitor).
    static DESKTOP_QL_NAV: RefCell<Vec<DesktopQuickLookNav>> = const { RefCell::new(Vec::new()) };
    /// Quick Look abierto desde el escritorio: PID, capa de iconos de origen y su entrada.
    static DESKTOP_QL_CHILD: RefCell<Option<(u32, glib::WeakRef<Fixed>, std::process::ChildStdin)>> =
        const { RefCell::new(None) };
}

fn register_desktop_quick_look_nav(
    icons: &Fixed,
    selected_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    focused_path: &Rc<RefCell<Option<PathBuf>>>,
    config: &Rc<RefCell<DesktopIconsConfig>>,
) {
    DESKTOP_QL_NAV.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|n| n.icons.upgrade().is_some());
        list.push(DesktopQuickLookNav {
            icons: icons.downgrade(),
            selected_paths: selected_paths.clone(),
            focused_path: focused_path.clone(),
            config: config.clone(),
        });
    });
}

/// Flecha pulsada en el Quick Look abierto desde el escritorio: mueve la selección de iconos y
/// le envía el nuevo elemento (con el rectángulo de su icono, para el zoom de cierre).
fn handle_desktop_quick_look_nav(pid: u32, direction: DesktopNavDirection) {
    let Some(icons) = DESKTOP_QL_CHILD.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|(p, _, _)| *p == pid)
            .and_then(|(_, icons, _)| icons.upgrade())
    }) else {
        return;
    };
    let ctx = DESKTOP_QL_NAV.with(|cell| {
        cell.borrow()
            .iter()
            .find(|n| n.icons.upgrade().as_ref() == Some(&icons))
            .map(|n| (n.selected_paths.clone(), n.focused_path.clone(), n.config.clone()))
    });
    let Some((sel, foc, cfg)) = ctx else {
        return;
    };
    let cfg_snap = cfg.borrow().clone();
    if !navigate_desktop_icons_by_arrow(direction, false, &icons, &sel, &foc, &cfg_snap) {
        return;
    }
    let Some(path) = resolve_active_desktop_path(&icons, &sel, &foc) else {
        return;
    };
    *foc.borrow_mut() = Some(path.clone());
    let rect = desktop_icon_widget_for_path(&icons, &path)
        .as_ref()
        .and_then(malus_de_common::quicklook_zoom::source_rect_for_widget);
    let line = match rect {
        Some((x, y, w, h)) => format!("show\t{x}\t{y}\t{w}\t{h}\t{}\n", path.display()),
        None => format!("show\t\t\t\t\t{}\n", path.display()),
    };
    DESKTOP_QL_CHILD.with(|c| {
        if let Some((p, _, stdin)) = c.borrow_mut().as_mut() {
            if *p == pid {
                use std::io::Write;
                let _ = stdin.write_all(line.as_bytes()).and_then(|_| stdin.flush());
            }
        }
    });
}

/// Abre Quick Look para `path`. Si se conoce el icono (`source`), el compositor amplía la vista
/// previa desde él y la encoge de vuelta hacia él al cerrarla, como en macOS. Las flechas en
/// Quick Look mueven la selección del escritorio (canal por stdin/stdout con el proceso).
fn launch_quick_look(path: &Path, source: Option<&gtk4::Widget>) {
    let rect = source.and_then(malus_de_common::quicklook_zoom::source_rect_for_widget);
    let mut cmd = std::process::Command::new("malus-de-branches");
    cmd.arg("-q").arg(path);
    cmd.env("MALUS_QL_NAV", "1");
    cmd.stdin(std::process::Stdio::piped());
    cmd.stdout(std::process::Stdio::piped());
    malus_de_common::config::set_cursor_environment(&mut cmd);
    match cmd.spawn() {
        Ok(mut child) => {
            let pid = child.id();
            malus_de_common::quicklook_zoom::notify_open(
                pid,
                malus_de_common::ipc::QuickLookZoomSpace::DesktopIcons,
                rect,
            );
            // Capa de iconos de origen: la del icono pulsado o, si no se conoce, la primera.
            let icons = source
                .and_then(|w| w.parent())
                .and_then(|p| p.downcast::<Fixed>().ok())
                .or_else(|| {
                    DESKTOP_QL_NAV.with(|cell| cell.borrow().iter().find_map(|n| n.icons.upgrade()))
                });
            if let (Some(stdin), Some(icons)) = (child.stdin.take(), icons) {
                DESKTOP_QL_CHILD.with(|c| *c.borrow_mut() = Some((pid, icons.downgrade(), stdin)));
            }
            let stdout = child.stdout.take();
            let (tx, rx) = async_channel::unbounded::<DesktopNavDirection>();
            std::thread::spawn(move || {
                if let Some(out) = stdout {
                    use std::io::BufRead;
                    for line in std::io::BufReader::new(out).lines() {
                        let Ok(line) = line else { break };
                        let dir = match line.trim() {
                            "nav up" => DesktopNavDirection::Up,
                            "nav down" => DesktopNavDirection::Down,
                            "nav left" => DesktopNavDirection::Left,
                            "nav right" => DesktopNavDirection::Right,
                            _ => continue,
                        };
                        if tx.send_blocking(dir).is_err() {
                            break;
                        }
                    }
                }
                let _ = child.wait();
            });
            glib::spawn_future_local(async move {
                while let Ok(dir) = rx.recv().await {
                    handle_desktop_quick_look_nav(pid, dir);
                }
                DESKTOP_QL_CHILD.with(|c| {
                    let mut slot = c.borrow_mut();
                    if slot.as_ref().is_some_and(|(p, _, _)| *p == pid) {
                        *slot = None;
                    }
                });
            });
        }
        Err(err) => {
            warn!(
                "No se pudo invocar Quick Look para {:?}: {}. Fallback a xdg-open...",
                path, err
            );
            let file = gio::File::for_path(path);
            launch_file(&file);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DesktopClipboardAction {
    Copy,
    Cut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DesktopClipboardPayload {
    action: DesktopClipboardAction,
    paths: Vec<PathBuf>,
}

thread_local! {
    static DESKTOP_FILE_CLIPBOARD: RefCell<Option<DesktopClipboardPayload>> = const { RefCell::new(None) };
    static EXTERNAL_CUT_PATHS: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

fn encode_gnome_copied_files(action: &DesktopClipboardAction, paths: &[PathBuf]) -> String {
    let op = match action {
        DesktopClipboardAction::Copy => "copy",
        DesktopClipboardAction::Cut => "cut",
    };
    let mut lines = Vec::with_capacity(paths.len() + 1);
    lines.push(op.to_string());
    for p in paths {
        lines.push(gio::File::for_path(p).uri().to_string());
    }
    lines.join("\n")
}

fn parse_gnome_copied_files(text: &str) -> Option<DesktopClipboardPayload> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let op = lines.next()?;
    let action = match op {
        "copy" => DesktopClipboardAction::Copy,
        "cut" => DesktopClipboardAction::Cut,
        _ => return None,
    };
    let paths: Vec<PathBuf> = lines
        .filter_map(|uri| {
            if uri.starts_with('#') {
                return None;
            }
            if uri.contains("://") {
                gio::File::for_uri(uri).path()
            } else {
                Some(PathBuf::from(uri))
            }
        })
        .collect();
    if paths.is_empty() {
        None
    } else {
        Some(DesktopClipboardPayload { action, paths })
    }
}

fn parse_uri_list(text: &str) -> Option<DesktopClipboardPayload> {
    let paths: Vec<PathBuf> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|line| {
            if line.contains("://") {
                gio::File::for_uri(line).path()
            } else if line.starts_with('/') {
                Some(PathBuf::from(line))
            } else {
                None
            }
        })
        .collect();
    if paths.is_empty() {
        None
    } else {
        Some(DesktopClipboardPayload {
            action: DesktopClipboardAction::Copy,
            paths,
        })
    }
}

fn set_desktop_clipboard(action: DesktopClipboardAction, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let gnome_payload = encode_gnome_copied_files(&action, &paths);
    let uri_list: String = paths
        .iter()
        .map(|p| format!("{}\r\n", gio::File::for_path(p).uri()))
        .collect();

    EXTERNAL_CUT_PATHS.with(|slot| slot.borrow_mut().clear());
    DESKTOP_FILE_CLIPBOARD.with(|slot| {
        *slot.borrow_mut() = Some(DesktopClipboardPayload { action, paths });
    });

    if let Some(display) = gtk4::gdk::Display::default() {
        let provider = gtk4::gdk::ContentProvider::new_union(&[
            gtk4::gdk::ContentProvider::for_bytes(
                "x-special/gnome-copied-files",
                &glib::Bytes::from_owned(gnome_payload),
            ),
            gtk4::gdk::ContentProvider::for_bytes(
                "text/uri-list",
                &glib::Bytes::from_owned(uri_list),
            ),
        ]);
        let _ = display.clipboard().set_content(Some(&provider));
    }
}

fn clear_desktop_clipboard() {
    EXTERNAL_CUT_PATHS.with(|slot| slot.borrow_mut().clear());
    let had_local = DESKTOP_FILE_CLIPBOARD.with(|slot| slot.borrow_mut().take().is_some());
    if had_local {
        if let Some(display) = gtk4::gdk::Display::default() {
            let formats = display.clipboard().formats();
            if formats.contain_mime_type("x-special/gnome-copied-files") {
                let _ = display
                    .clipboard()
                    .set_content(None::<&gtk4::gdk::ContentProvider>);
            }
        }
    }
}

fn has_desktop_clipboard_files() -> bool {
    if let Some(display) = gtk4::gdk::Display::default() {
        let formats = display.clipboard().formats();
        return formats.contain_mime_type("x-special/gnome-copied-files")
            || formats.contain_mime_type("text/uri-list");
    }
    DESKTOP_FILE_CLIPBOARD.with(|slot| slot.borrow().is_some())
}

fn is_desktop_path_cut(path: &Path) -> bool {
    let local_cut = DESKTOP_FILE_CLIPBOARD.with(|slot| {
        slot.borrow().as_ref().is_some_and(|p| {
            p.action == DesktopClipboardAction::Cut && p.paths.iter().any(|cut_p| cut_p == path)
        })
    });
    if local_cut {
        return true;
    }
    EXTERNAL_CUT_PATHS.with(|slot| slot.borrow().contains(path))
}

fn sync_desktop_cut_states(fixed: &Fixed) {
    let mut sibling = fixed.first_child();
    while let Some(child) = sibling {
        sibling = child.next_sibling();
        if !child.has_css_class("desktop-icon") {
            continue;
        }
        let Some(item_path) = (unsafe { child.data::<PathBuf>("desktop_item_path") }) else {
            continue;
        };
        let cut = is_desktop_path_cut(unsafe { item_path.as_ref() });
        if cut {
            child.add_css_class("desktop-cut-item");
        } else {
            child.remove_css_class("desktop-cut-item");
        }
    }
}

fn refresh_cut_paths_from_display_clipboard(fixed: &Fixed) {
    let Some(display) = gtk4::gdk::Display::default() else {
        return;
    };
    let clipboard = display.clipboard();
    let formats = clipboard.formats();
    if !formats.contain_mime_type("x-special/gnome-copied-files") {
        EXTERNAL_CUT_PATHS.with(|slot| slot.borrow_mut().clear());
        if !clipboard.is_local() {
            DESKTOP_FILE_CLIPBOARD.with(|slot| *slot.borrow_mut() = None);
        }
        sync_desktop_cut_states(fixed);
        return;
    }

    if clipboard.is_local() {
        EXTERNAL_CUT_PATHS.with(|slot| slot.borrow_mut().clear());
        sync_desktop_cut_states(fixed);
        return;
    }

    let fixed_weak = fixed.downgrade();
    glib::MainContext::default().spawn_local(async move {
        let mut new_cuts = HashSet::new();
        if let Ok((stream, _mime)) = clipboard
            .read_future(&["x-special/gnome-copied-files"], glib::Priority::DEFAULT)
            .await
        {
            let mut raw = Vec::new();
            loop {
                let buf = vec![0u8; 65536];
                match stream.read_future(buf, glib::Priority::DEFAULT).await {
                    Ok((chunk, n)) if n > 0 => {
                        raw.extend_from_slice(&chunk[..n]);
                        if raw.len() >= 4 * 1024 * 1024 {
                            break;
                        }
                    }
                    _ => break,
                }
            }
            let text = String::from_utf8_lossy(&raw);
            if let Some(payload) = parse_gnome_copied_files(&text) {
                if payload.action == DesktopClipboardAction::Cut {
                    new_cuts.extend(payload.paths);
                }
            }
        }
        EXTERNAL_CUT_PATHS.with(|slot| *slot.borrow_mut() = new_cuts);
        if let Some(fixed) = fixed_weak.upgrade() {
            sync_desktop_cut_states(&fixed);
        }
    });
}

fn watch_clipboard_for_desktop(fixed: &Fixed) {
    let Some(display) = gtk4::gdk::Display::default() else {
        return;
    };
    refresh_cut_paths_from_display_clipboard(fixed);
    let fixed_weak = fixed.downgrade();
    display.clipboard().connect_changed(move |_| {
        if let Some(fixed) = fixed_weak.upgrade() {
            refresh_cut_paths_from_display_clipboard(&fixed);
        }
    });
}

fn copy_dir_recursive_desktop(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)?.flatten() {
        let entry_path = entry.path();
        let target_path = dst.join(entry.file_name());
        if entry_path.is_dir() {
            copy_dir_recursive_desktop(&entry_path, &target_path)?;
        } else {
            fs::copy(&entry_path, &target_path)?;
        }
    }
    Ok(())
}

fn unique_destination_in_desktop_folder(src: &Path, dest_folder: &Path) -> Option<PathBuf> {
    let file_name = src.file_name()?;
    let mut dest = dest_folder.join(file_name);
    if !dest.exists() && dest.symlink_metadata().is_err() {
        return Some(dest);
    }

    let is_dir = src
        .symlink_metadata()
        .map(|m| m.is_dir())
        .unwrap_or_else(|_| src.is_dir());

    let (stem, ext) = if is_dir {
        (file_name.to_string_lossy().to_string(), String::new())
    } else {
        (
            src.file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| file_name.to_string_lossy().to_string()),
            src.extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default(),
        )
    };

    let copy_suffix = t("wallpaper.copy_suffix");
    let mut counter = 2usize;
    dest = dest_folder.join(format!("{} {}{}", stem, copy_suffix, ext));
    while dest.exists() || dest.symlink_metadata().is_ok() {
        dest = dest_folder.join(format!("{} {} {}{}", stem, copy_suffix, counter, ext));
        counter += 1;
    }
    Some(dest)
}

fn paste_desktop_payload_into(
    payload: &DesktopClipboardPayload,
    dest_folder: &Path,
) -> Vec<PathBuf> {
    if !dest_folder.is_dir() {
        return Vec::new();
    }
    let mut pasted = Vec::new();
    for src in &payload.paths {
        if !src.exists() && src.symlink_metadata().is_err() {
            continue;
        }
        if src == dest_folder || (src.is_dir() && dest_folder.starts_with(src)) {
            continue;
        }
        match payload.action {
            DesktopClipboardAction::Copy => {
                let Some(dest) = unique_destination_in_desktop_folder(src, dest_folder) else {
                    continue;
                };
                let ok = if src.is_dir() {
                    copy_dir_recursive_desktop(src, &dest).is_ok()
                } else {
                    fs::copy(src, &dest).is_ok()
                };
                if ok {
                    pasted.push(dest);
                }
            }
            DesktopClipboardAction::Cut => {
                if src.parent() == Some(dest_folder) {
                    continue;
                }
                let Some(dest) = unique_destination_in_desktop_folder(src, dest_folder) else {
                    continue;
                };
                let src_file = gio::File::for_path(src);
                let dest_file = gio::File::for_path(&dest);
                let ok = src_file
                    .move_(
                        &dest_file,
                        gio::FileCopyFlags::NONE,
                        gio::Cancellable::NONE,
                        None,
                    )
                    .is_ok()
                    || fs::rename(src, &dest).is_ok();
                if ok {
                    pasted.push(dest);
                }
            }
        }
    }
    pasted
}

fn paste_from_desktop_clipboard_async<F: Fn(Vec<PathBuf>) + 'static>(
    dest_dir: PathBuf,
    on_done: F,
) {
    let Some(display) = gtk4::gdk::Display::default() else {
        if let Some(payload) = DESKTOP_FILE_CLIPBOARD.with(|slot| slot.borrow().clone()) {
            let is_cut = payload.action == DesktopClipboardAction::Cut;
            let pasted = paste_desktop_payload_into(&payload, &dest_dir);
            if is_cut && !pasted.is_empty() {
                clear_desktop_clipboard();
            }
            on_done(pasted);
        } else {
            on_done(Vec::new());
        }
        return;
    };

    let clipboard = display.clipboard();
    let formats = clipboard.formats();
    let has_gnome = formats.contain_mime_type("x-special/gnome-copied-files");
    let has_uri = formats.contain_mime_type("text/uri-list");
    if !has_gnome && !has_uri {
        on_done(Vec::new());
        return;
    }

    if clipboard.is_local() {
        if let Some(payload) = DESKTOP_FILE_CLIPBOARD.with(|slot| slot.borrow().clone()) {
            let is_cut = payload.action == DesktopClipboardAction::Cut;
            let pasted = paste_desktop_payload_into(&payload, &dest_dir);
            if is_cut && !pasted.is_empty() {
                clear_desktop_clipboard();
            }
            on_done(pasted);
            return;
        }
    }

    glib::MainContext::default().spawn_local(async move {
        let payload = if let Ok((stream, mime)) = clipboard
            .read_future(
                &["x-special/gnome-copied-files", "text/uri-list"],
                glib::Priority::DEFAULT,
            )
            .await
        {
            let mut raw = Vec::new();
            loop {
                let buf = vec![0u8; 65536];
                match stream.read_future(buf, glib::Priority::DEFAULT).await {
                    Ok((chunk, n)) if n > 0 => {
                        raw.extend_from_slice(&chunk[..n]);
                        if raw.len() >= 4 * 1024 * 1024 {
                            break;
                        }
                    }
                    _ => break,
                }
            }
            let text = String::from_utf8_lossy(&raw);
            if mime.as_str() == "x-special/gnome-copied-files" {
                parse_gnome_copied_files(&text)
            } else {
                parse_uri_list(&text)
            }
        } else {
            None
        };

        if let Some(payload) = payload {
            let is_cut = payload.action == DesktopClipboardAction::Cut;
            let pasted = paste_desktop_payload_into(&payload, &dest_dir);
            if is_cut && !pasted.is_empty() {
                clear_desktop_clipboard();
            }
            on_done(pasted);
        } else {
            on_done(Vec::new());
        }
    });
}

fn trash_file(path: &Path) {
    let file = gio::File::for_path(path);
    if let Err(err) = file.trash(gio::Cancellable::NONE) {
        warn!("Error al enviar archivo a la papelera {:?}: {}", path, err);
    }
}

fn duplicate_file(path: &Path) {
    if let Some(parent) = path.parent() {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_else(|| t("wallpaper.default_file_stem"));
        let ext = path.extension().and_then(|e| e.to_str());
        let copy_suffix = t("wallpaper.copy_suffix");
        let new_name = match ext {
            Some(e) => format!("{} {}.{}", stem, copy_suffix, e),
            None => format!("{} {}", stem, copy_suffix),
        };
        let dest = parent.join(new_name);
        let src_file = gio::File::for_path(path);
        let dest_file = gio::File::for_path(&dest);
        let _ = src_file.copy(
            &dest_file,
            gio::FileCopyFlags::NONE,
            gio::Cancellable::NONE,
            None,
        );
    }
}

fn show_rename_dialog(parent_widget: &impl IsA<gtk4::Widget>, current_path: PathBuf) {
    let popover = Popover::new();
    popover.add_css_class("desktop-popover-menu");
    register_wallpaper_popover(&popover);
    popover.set_parent(parent_widget);
    popover.set_autohide(true);

    let container = GtkBox::new(Orientation::Vertical, 8);
    container.set_margin_top(10);
    container.set_margin_bottom(10);
    container.set_margin_start(10);
    container.set_margin_end(10);
    container.add_css_class("desktop-context-menu");

    let title_lbl = Label::builder()
        .label(t("wallpaper.rename_title"))
        .halign(Align::Start)
        .css_classes(["card-section-title"])
        .build();
    container.append(&title_lbl);

    let initial_name = current_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let entry = Entry::builder().text(&initial_name).hexpand(true).build();
    container.append(&entry);

    let btn_box = GtkBox::new(Orientation::Horizontal, 6);
    btn_box.set_halign(Align::End);

    let cancel_btn = Button::with_label(t("wallpaper.cancel"));
    cancel_btn.add_css_class("desktop-context-btn");
    let popover_close = popover.downgrade();
    cancel_btn.connect_clicked(move |_| {
        if let Some(pop) = popover_close.upgrade() {
            pop.popdown();
        }
    });
    btn_box.append(&cancel_btn);

    let save_btn = Button::with_label(t("wallpaper.ok"));
    save_btn.add_css_class("desktop-context-btn");
    save_btn.add_css_class("suggested-action");

    let popover_save = popover.downgrade();
    let entry_save = entry.downgrade();
    let path_save = current_path;
    save_btn.connect_clicked(move |_| {
        if let Some(entry_w) = entry_save.upgrade() {
            let new_name = entry_w.text().trim().to_string();
            if !new_name.is_empty() && new_name != initial_name {
                if let Some(parent) = path_save.parent() {
                    let dest = parent.join(&new_name);
                    if let Err(err) = fs::rename(&path_save, &dest) {
                        warn!("No se pudo renombrar {:?} a {:?}: {}", path_save, dest, err);
                    }
                }
            }
        }
        if let Some(pop) = popover_save.upgrade() {
            pop.popdown();
        }
    });
    btn_box.append(&save_btn);
    container.append(&btn_box);

    popover.set_child(Some(&container));
    apply_theme_to_popover(&popover, is_dark_mode_active());
    popover.connect_closed(|p| p.unparent());
    popover.popup();
}

fn get_unique_folder_name(dir: &Path, base_name: &str) -> PathBuf {
    let candidate = dir.join(base_name);
    if !candidate.exists() {
        return candidate;
    }
    let mut i = 2;
    loop {
        let name = format!("{} {}", base_name, i);
        let candidate = dir.join(&name);
        if !candidate.exists() {
            return candidate;
        }
        i += 1;
    }
}

fn get_unique_text_document_name(dir: &Path, base_stem: &str) -> PathBuf {
    let candidate = dir.join(format!("{}.txt", base_stem));
    if !candidate.exists() {
        return candidate;
    }
    let mut i = 2;
    loop {
        let candidate = dir.join(format!("{} {}.txt", base_stem, i));
        if !candidate.exists() {
            return candidate;
        }
        i += 1;
    }
}

fn desktop_rename_selection_end(file_name: &str, is_dir: bool) -> i32 {
    if is_dir {
        return -1;
    }
    match file_name.rfind('.') {
        Some(pos) if pos > 0 => file_name[..pos].chars().count() as i32,
        _ => -1,
    }
}

fn find_desktop_icon_widget(fixed: &Fixed, path: &Path) -> Option<gtk4::Widget> {
    let expected = path.to_string_lossy();
    let mut child = fixed.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if item.has_css_class("desktop-rubberband") {
            continue;
        }
        if item.property::<Option<String>>("tooltip-text").as_deref() == Some(expected.as_ref()) {
            return Some(item);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn show_desktop_inline_rename(
    fixed: &Fixed,
    item_widget: &gtk4::Widget,
    old_path: PathBuf,
    is_dir: bool,
    config: Rc<RefCell<DesktopIconsConfig>>,
    icon_positions: Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    selected_paths: Rc<RefCell<HashSet<PathBuf>>>,
    focused_path: Rc<RefCell<Option<PathBuf>>>,
    recently_dropped_paths: Rc<RefCell<HashSet<PathBuf>>>,
    insert_single_icon: Rc<dyn Fn(&Path)>,
    trigger_refresh: Rc<dyn Fn()>,
) {
    let Some(label) = get_icon_label(item_widget) else {
        return;
    };
    if !label.is_visible() {
        return;
    }
    let Some(parent_box) = label.parent().and_then(|p| p.downcast::<GtkBox>().ok()) else {
        return;
    };
    let Some(initial_name) = old_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
    else {
        return;
    };
    if initial_name.is_empty() {
        return;
    }

    let label_w = label.width().max(68);
    let label_h = label.height().max(18);
    let entry = gtk4::Text::builder()
        .text(&initial_name)
        .width_chars(1)
        .max_width_chars(1)
        .xalign(0.5)
        .halign(Align::Center)
        .valign(Align::Center)
        .css_classes(["desktop-inline-rename-entry"])
        .build();
    entry.set_size_request(label_w, label_h);

    label.set_visible(false);
    parent_box.insert_child_after(&entry, Some(&label));

    let finished = Rc::new(Cell::new(false));
    let finish_edit: Rc<dyn Fn(bool)> = {
        let finished = finished.clone();
        let fixed_ref = fixed.downgrade();
        let entry_ref = entry.downgrade();
        let label_ref = label.downgrade();
        let parent_ref = parent_box.downgrade();
        let old_p = old_path.clone();
        let initial = initial_name.clone();
        let cfg_ref = config;
        let positions_ref = icon_positions;
        let sel_ref = selected_paths;
        let foc_ref = focused_path;
        let rec_ref = recently_dropped_paths;
        let insert_ref = insert_single_icon;
        let trig_ref = trigger_refresh;
        Rc::new(move |commit: bool| {
            if finished.replace(true) {
                return;
            }
            let candidate = entry_ref
                .upgrade()
                .map(|e| e.text().to_string())
                .unwrap_or_default();
            let trimmed = candidate.trim().to_string();

            if let (Some(e), Some(p)) = (entry_ref.upgrade(), parent_ref.upgrade()) {
                if e.parent().is_some() {
                    p.remove(&e);
                }
            }
            if let Some(l) = label_ref.upgrade() {
                l.set_visible(true);
                if let Some(icon_root) = l.ancestor(GtkBox::static_type()) {
                    icon_root.grab_focus();
                }
            }

            if !commit || trimmed.is_empty() || trimmed == initial || trimmed.contains('/') {
                return;
            }

            let Some(parent_dir) = old_p.parent() else {
                return;
            };
            let dest = parent_dir.join(&trimmed);
            if dest.exists() {
                return;
            }
            if let Err(err) = fs::rename(&old_p, &dest) {
                warn!("No se pudo renombrar {:?} a {:?}: {}", old_p, dest, err);
                return;
            }

            {
                let mut pos_map = positions_ref.borrow_mut();
                if let Some(pos) = pos_map.remove(&old_p) {
                    pos_map.insert(dest.clone(), pos);
                    save_icon_positions(&pos_map);
                }
            }
            {
                let mut sel = sel_ref.borrow_mut();
                if sel.remove(&old_p) || sel.is_empty() {
                    sel.insert(dest.clone());
                }
            }
            *foc_ref.borrow_mut() = Some(dest.clone());
            rec_ref.borrow_mut().insert(dest.clone());

            if !cfg_ref.borrow().use_stacks {
                if let Some(f) = fixed_ref.upgrade() {
                    let _ = remove_desktop_icon_widget(&f, &old_p);
                }
                insert_ref(&dest);
                if let Some(f) = fixed_ref.upgrade() {
                    if let Some(new_w) = find_desktop_icon_widget(&f, &dest) {
                        new_w.grab_focus();
                    }
                }
            } else {
                trig_ref();
            }
        })
    };

    {
        let finish = finish_edit.clone();
        entry.connect_activate(move |_| {
            finish(true);
        });
    }

    {
        let key_ctrl = EventControllerKey::new();
        let finish = finish_edit.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == Key::Escape {
                finish(false);
                return glib::Propagation::Stop;
            }
            if matches!(key, Key::Return | Key::KP_Enter | Key::ISO_Enter) {
                finish(true);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        entry.add_controller(key_ctrl);
    }

    {
        let focus_ctrl = gtk4::EventControllerFocus::new();
        let finish = finish_edit;
        focus_ctrl.connect_leave(move |_| {
            let f = finish.clone();
            glib::idle_add_local_once(move || {
                f(true);
            });
        });
        entry.add_controller(focus_ctrl);
    }

    let entry_focus = entry;
    let sel_end = desktop_rename_selection_end(&initial_name, is_dir);
    glib::idle_add_local_once(move || {
        entry_focus.grab_focus();
        entry_focus.select_region(0, sel_end);
    });
}

#[allow(clippy::too_many_arguments)]
fn schedule_desktop_inline_rename(
    fixed: Fixed,
    target_path: PathBuf,
    is_dir: bool,
    config: Rc<RefCell<DesktopIconsConfig>>,
    icon_positions: Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    selected_paths: Rc<RefCell<HashSet<PathBuf>>>,
    focused_path: Rc<RefCell<Option<PathBuf>>>,
    recently_dropped_paths: Rc<RefCell<HashSet<PathBuf>>>,
    insert_single_icon: Rc<dyn Fn(&Path)>,
    trigger_refresh: Rc<dyn Fn()>,
) {
    let mut attempts = 0u8;
    glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
        attempts = attempts.saturating_add(1);
        if let Some(widget) = find_desktop_icon_widget(&fixed, &target_path) {
            let ready = widget.root().is_some()
                && get_icon_label(&widget)
                    .is_some_and(|lbl| lbl.is_visible() && lbl.width() > 0 && lbl.height() > 0);
            if ready || attempts >= 12 {
                show_desktop_inline_rename(
                    &fixed,
                    &widget,
                    target_path.clone(),
                    is_dir,
                    config.clone(),
                    icon_positions.clone(),
                    selected_paths.clone(),
                    focused_path.clone(),
                    recently_dropped_paths.clone(),
                    insert_single_icon.clone(),
                    trigger_refresh.clone(),
                );
                return glib::ControlFlow::Break;
            }
        } else if attempts >= 12 {
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
}

#[allow(clippy::too_many_arguments)]
fn create_desktop_item_and_edit(
    fixed: &Fixed,
    desktop_dir: &Path,
    desktop_size: (i32, i32),
    config: &Rc<RefCell<DesktopIconsConfig>>,
    icon_positions: &Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    selected_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    focused_path: &Rc<RefCell<Option<PathBuf>>>,
    recently_dropped_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    insert_single_icon: &Rc<dyn Fn(&Path)>,
    trigger_refresh: &Rc<dyn Fn()>,
    click_pos: (f64, f64),
    top_margin: f64,
    is_dir: bool,
) {
    let target_path = if is_dir {
        get_unique_folder_name(desktop_dir, t("wallpaper.new_folder_base"))
    } else {
        get_unique_text_document_name(desktop_dir, t("wallpaper.new_document_base"))
    };

    let create_result = if is_dir {
        fs::create_dir_all(&target_path)
    } else {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target_path)
            .map(|_| ())
    };

    if let Err(err) = create_result {
        warn!("No se pudo crear {:?}: {}", target_path, err);
        return;
    }

    let mut turned_icons_on = false;
    let cfg = {
        let mut cfg_mut = config.borrow_mut();
        if !cfg_mut.show_icons {
            cfg_mut.show_icons = true;
            save_grid_config(config, &cfg_mut);
            turned_icons_on = true;
        }
        cfg_mut.clone()
    };

    let metrics = IconLayoutMetrics::from_config(&cfg);
    let mut pos = clamp_icon_position(
        click_pos.0,
        click_pos.1,
        (
            f64::from(metrics.box_width) / 2.0,
            f64::from(metrics.box_height) / 2.0,
        ),
        &metrics,
        desktop_size,
        top_margin,
    );
    if cfg.snap_to_grid {
        pos = snap_position_to_grid(pos, &metrics, cfg.align_left, desktop_size, top_margin);
    }

    {
        let mut pos_map = icon_positions.borrow_mut();
        pos_map.insert(target_path.clone(), pos);
        save_icon_positions(&pos_map);
    }
    {
        let mut sel = selected_paths.borrow_mut();
        sel.clear();
        sel.insert(target_path.clone());
    }
    *focused_path.borrow_mut() = Some(target_path.clone());
    recently_dropped_paths
        .borrow_mut()
        .insert(target_path.clone());

    if turned_icons_on || cfg.use_stacks {
        trigger_refresh();
    } else {
        let mut sibling = fixed.first_child();
        while let Some(child) = sibling {
            sibling = child.next_sibling();
            set_desktop_icon_selected(&child, false);
        }
        insert_single_icon(&target_path);
    }

    schedule_desktop_inline_rename(
        fixed.clone(),
        target_path,
        is_dir,
        config.clone(),
        icon_positions.clone(),
        selected_paths.clone(),
        focused_path.clone(),
        recently_dropped_paths.clone(),
        insert_single_icon.clone(),
        trigger_refresh.clone(),
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopOrganizeBy {
    Name,
    Kind,
    DateModified,
}

pub fn calculate_organize_targets(
    desktop_dir: &Path,
    desktop_size: (i32, i32),
    config: &DesktopIconsConfig,
    by: DesktopOrganizeBy,
    top_margin: f64,
) -> HashMap<PathBuf, (f64, f64)> {
    calculate_organize_targets_for(desktop_dir, desktop_size, config, by, top_margin, &|_| true)
}

/// Como [`calculate_organize_targets`], solo con los elementos que `include` acepta (los de la
/// rejilla de una pantalla).
pub fn calculate_organize_targets_for(
    desktop_dir: &Path,
    desktop_size: (i32, i32),
    config: &DesktopIconsConfig,
    by: DesktopOrganizeBy,
    top_margin: f64,
    include: &dyn Fn(&Path) -> bool,
) -> HashMap<PathBuf, (f64, f64)> {
    struct SortEntry {
        path: PathBuf,
        is_dir: bool,
        name_lower: String,
        ext_lower: String,
        modified: std::time::SystemTime,
    }

    let mut entries_list = Vec::new();
    if let Ok(entries) = fs::read_dir(desktop_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            let Some(file_name) = p.file_name() else {
                continue;
            };
            let name_str = file_name.to_string_lossy();
            if name_str.starts_with('.') || !include(&p) {
                continue;
            }
            let is_dir = matches!(entry.file_type(), Ok(ft) if ft.is_dir())
                || (matches!(entry.file_type(), Ok(ft) if ft.is_symlink()) && p.is_dir());
            let modified = if by == DesktopOrganizeBy::DateModified {
                entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH)
            } else {
                std::time::UNIX_EPOCH
            };
            let ext_lower = if by == DesktopOrganizeBy::Kind {
                p.extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase()
            } else {
                String::new()
            };
            entries_list.push(SortEntry {
                name_lower: name_str.to_lowercase(),
                path: p,
                is_dir,
                ext_lower,
                modified,
            });
        }
    }

    match by {
        DesktopOrganizeBy::Name => {
            entries_list.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name_lower.cmp(&b.name_lower))
            });
        }
        DesktopOrganizeBy::Kind => {
            entries_list.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.ext_lower.cmp(&b.ext_lower))
                    .then_with(|| a.name_lower.cmp(&b.name_lower))
            });
        }
        DesktopOrganizeBy::DateModified => {
            entries_list.sort_by(|a, b| b.modified.cmp(&a.modified));
        }
    }

    let metrics = IconLayoutMetrics::from_config(config);
    let rows = ((desktop_size.1 - (top_margin as i32) - 80).max(1) / metrics.cell_height()).max(1)
        as usize;

    let mut targets = HashMap::with_capacity(entries_list.len());
    for (index, entry) in entries_list.into_iter().enumerate() {
        let pos = calculate_grid_position(
            index,
            rows,
            &metrics,
            config.align_left,
            desktop_size,
            top_margin,
        );
        targets.insert(entry.path, pos);
    }
    targets
}

pub fn organize_desktop_icons(
    desktop_dir: &Path,
    desktop_size: (i32, i32),
    config: &DesktopIconsConfig,
    icon_positions: &Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    by: DesktopOrganizeBy,
    top_margin: f64,
) {
    let targets = calculate_organize_targets_for(
        desktop_dir,
        desktop_size,
        config,
        by,
        top_margin,
        &|p| grid_owns_desktop_path(icon_positions, p),
    );
    let mut positions = icon_positions.borrow_mut();
    positions.clear();
    positions.extend(targets);
    save_icon_positions(&positions);
}

pub fn animate_desktop_layout_transition(
    fixed: &Fixed,
    targets: &HashMap<PathBuf, (f64, f64)>,
    duration_ms: i64,
) {
    animate_desktop_layout_transition_with_completion(fixed, targets, duration_ms, None);
}

fn animate_desktop_layout_transition_with_completion(
    fixed: &Fixed,
    targets: &HashMap<PathBuf, (f64, f64)>,
    duration_ms: i64,
    on_complete: Option<Box<dyn FnOnce()>>,
) {
    let mut moves: Vec<(gtk4::Widget, (f64, f64), (f64, f64))> = Vec::new();
    let mut child = fixed.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if item.has_css_class("desktop-rubberband") {
            continue;
        }
        let current = fixed
            .child_transform(&item)
            .map(|t| t.to_translate())
            .map(|(tx, ty)| (f64::from(tx), f64::from(ty)))
            .unwrap_or_else(|| fixed.child_position(&item));
        if current.0 < 0.0 || current.1 < 0.0 {
            continue;
        }
        if let Some(path_str) = item.property::<Option<String>>("tooltip-text") {
            let path = PathBuf::from(path_str);
            if let Some(&target) = targets.get(&path) {
                let dx = target.0 - current.0;
                let dy = target.1 - current.1;
                if dx.abs() > 0.5 || dy.abs() > 0.5 {
                    moves.push((item, current, target));
                }
            }
        }
    }

    if moves.is_empty() {
        if let Some(cb) = on_complete {
            cb();
        }
        return;
    }

    if fixed.root().is_none() || duration_ms <= 0 {
        for (widget, _, target) in &moves {
            fixed.move_(widget, target.0, target.1);
        }
        if let Some(cb) = on_complete {
            cb();
        }
        return;
    }

    let anim_gen = DESKTOP_LAYOUT_ANIM_GEN.with(|g| {
        let next = g.get().wrapping_add(1);
        g.set(next);
        next
    });

    let start_instant: Rc<Cell<Option<std::time::Instant>>> = Rc::new(Cell::new(None));
    let fixed_clone = fixed.clone();
    let completion = Rc::new(RefCell::new(on_complete));
    let duration_f = duration_ms as f64;

    fixed.add_tick_callback(move |_, _frame_clock| {
        if DESKTOP_LAYOUT_ANIM_GEN.with(|g| g.get()) != anim_gen {
            return glib::ControlFlow::Break;
        }

        let now = std::time::Instant::now();
        let start = match start_instant.get() {
            Some(t) => t,
            None => {
                start_instant.set(Some(now));
                // Primer fotograma: aplicar paso mínimo para mantener el frame clock activo a 60 Hz sin saltar frames
                for (widget, start_pos, target) in &moves {
                    let cx = start_pos.0 + (target.0 - start_pos.0) * 0.04;
                    let cy = start_pos.1 + (target.1 - start_pos.1) * 0.04;
                    fixed_clone.move_(widget, cx, cy);
                }
                return glib::ControlFlow::Continue;
            }
        };

        let elapsed_ms = now.saturating_duration_since(start).as_secs_f64() * 1000.0;
        if elapsed_ms >= duration_f {
            for (widget, _, target) in &moves {
                fixed_clone.move_(widget, target.0, target.1);
            }
            if let Some(cb) = completion.borrow_mut().take() {
                cb();
            }
            glib::ControlFlow::Break
        } else {
            let progress = (elapsed_ms / duration_f).clamp(0.0, 1.0);
            let eased = ease_out_cubic(progress);
            for (widget, start_pos, target) in &moves {
                let cx = start_pos.0 + (target.0 - start_pos.0) * eased;
                let cy = start_pos.1 + (target.1 - start_pos.1) * eased;
                fixed_clone.move_(widget, cx, cy);
            }
            glib::ControlFlow::Continue
        }
    });
}

pub fn animate_desktop_organization(
    fixed: &Fixed,
    desktop_dir: &Path,
    desktop_size: (i32, i32),
    config: &DesktopIconsConfig,
    icon_positions: &Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    by: DesktopOrganizeBy,
    duration_ms: i64,
    top_margin: f64,
) {
    let targets = calculate_organize_targets_for(
        desktop_dir,
        desktop_size,
        config,
        by,
        top_margin,
        &|p| grid_owns_desktop_path(icon_positions, p),
    );
    {
        let mut positions = icon_positions.borrow_mut();
        positions.clear();
        positions.extend(targets.clone());
    }
    let pos_for_save = icon_positions.clone();
    animate_desktop_layout_transition_with_completion(
        fixed,
        &targets,
        duration_ms,
        Some(Box::new(move || {
            save_icon_positions(&pos_for_save.borrow());
        })),
    );
}

pub fn animate_desktop_snap_to_grid(
    fixed: &Fixed,
    desktop_size: (i32, i32),
    config: &DesktopIconsConfig,
    icon_positions: &Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    duration_ms: i64,
    top_margin: f64,
) {
    let metrics = IconLayoutMetrics::from_config(config);
    let align_left = config.align_left;
    let mut targets = HashMap::new();
    {
        let pos = icon_positions.borrow();
        for (p, pt) in pos.iter() {
            let snapped =
                snap_position_to_grid(*pt, &metrics, align_left, desktop_size, top_margin);
            targets.insert(p.clone(), snapped);
        }
    }
    {
        let mut positions = icon_positions.borrow_mut();
        for (p, pt) in &targets {
            positions.insert(p.clone(), *pt);
        }
    }
    let pos_for_save = icon_positions.clone();
    animate_desktop_layout_transition_with_completion(
        fixed,
        &targets,
        duration_ms,
        Some(Box::new(move || {
            save_icon_positions(&pos_for_save.borrow());
        })),
    );
}

fn build_organize_submenu(
    popover: &Popover,
    fixed: &Fixed,
    desktop_dir: PathBuf,
    desktop_size: (i32, i32),
    config: Rc<RefCell<DesktopIconsConfig>>,
    icon_positions: Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    trigger_refresh: Rc<dyn Fn()>,
    top_margin: f64,
) -> GtkBox {
    let container = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .vexpand(false)
        .valign(Align::Start)
        .css_classes(["desktop-context-menu"])
        .build();

    let by_name_btn = create_menu_button(t("wallpaper.menu_sort_by_name_folders_first"), false);
    let p_c = popover.downgrade();
    let dir_c = desktop_dir.clone();
    let cfg_c = config.clone();
    let pos_c = icon_positions.clone();
    let trig_c = trigger_refresh.clone();
    let fixed_c = fixed.downgrade();
    by_name_btn.connect_clicked(move |_| {
        let cfg = cfg_c.borrow().clone();
        if cfg.use_stacks {
            organize_desktop_icons(
                &dir_c,
                desktop_size,
                &cfg,
                &pos_c,
                DesktopOrganizeBy::Name,
                top_margin,
            );
            trig_c();
        } else if let Some(fixed_w) = fixed_c.upgrade() {
            animate_desktop_organization(
                &fixed_w,
                &dir_c,
                desktop_size,
                &cfg,
                &pos_c,
                DesktopOrganizeBy::Name,
                DESKTOP_ORGANIZE_ANIM_MS,
                top_margin,
            );
        }
        if let Some(pop) = p_c.upgrade() {
            popdown_desktop_popover_lifo(&pop);
        }
    });
    container.append(&by_name_btn);

    let by_kind_btn = create_menu_button(t("wallpaper.menu_sort_by_kind"), false);
    let p_c = popover.downgrade();
    let dir_c = desktop_dir.clone();
    let cfg_c = config.clone();
    let pos_c = icon_positions.clone();
    let trig_c = trigger_refresh.clone();
    let fixed_c = fixed.downgrade();
    by_kind_btn.connect_clicked(move |_| {
        let cfg = cfg_c.borrow().clone();
        if cfg.use_stacks {
            organize_desktop_icons(
                &dir_c,
                desktop_size,
                &cfg,
                &pos_c,
                DesktopOrganizeBy::Kind,
                top_margin,
            );
            trig_c();
        } else if let Some(fixed_w) = fixed_c.upgrade() {
            animate_desktop_organization(
                &fixed_w,
                &dir_c,
                desktop_size,
                &cfg,
                &pos_c,
                DesktopOrganizeBy::Kind,
                DESKTOP_ORGANIZE_ANIM_MS,
                top_margin,
            );
        }
        if let Some(pop) = p_c.upgrade() {
            popdown_desktop_popover_lifo(&pop);
        }
    });
    container.append(&by_kind_btn);

    let by_date_btn = create_menu_button(t("wallpaper.menu_sort_by_date"), false);
    let p_c = popover.downgrade();
    let dir_c = desktop_dir;
    let cfg_c = config;
    let pos_c = icon_positions;
    let trig_c = trigger_refresh;
    let fixed_c = fixed.downgrade();
    by_date_btn.connect_clicked(move |_| {
        let cfg = cfg_c.borrow().clone();
        if cfg.use_stacks {
            organize_desktop_icons(
                &dir_c,
                desktop_size,
                &cfg,
                &pos_c,
                DesktopOrganizeBy::DateModified,
                top_margin,
            );
            trig_c();
        } else if let Some(fixed_w) = fixed_c.upgrade() {
            animate_desktop_organization(
                &fixed_w,
                &dir_c,
                desktop_size,
                &cfg,
                &pos_c,
                DesktopOrganizeBy::DateModified,
                DESKTOP_ORGANIZE_ANIM_MS,
                top_margin,
            );
        }
        if let Some(pop) = p_c.upgrade() {
            popdown_desktop_popover_lifo(&pop);
        }
    });
    container.append(&by_date_btn);

    container
}

#[allow(clippy::too_many_arguments)]
fn build_align_by_submenu(
    popover: &Popover,
    fixed: &Fixed,
    desktop_dir: PathBuf,
    desktop_size: (i32, i32),
    config: Rc<RefCell<DesktopIconsConfig>>,
    icon_positions: Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    trigger_refresh: Rc<dyn Fn()>,
    top_margin: f64,
) -> (GtkBox, Button, Button) {
    let container = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .vexpand(false)
        .valign(Align::Start)
        .css_classes(["desktop-context-menu"])
        .build();

    let snap_btn = create_menu_button(t("wallpaper.menu_snap"), false);
    {
        let p_c = popover.downgrade();
        let cfg_c = config.clone();
        let d_dir = desktop_dir.clone();
        let pos_c = icon_positions.clone();
        let trig_c = trigger_refresh.clone();
        let fixed_c = fixed.downgrade();
        snap_btn.connect_clicked(move |_| {
            let mut c = cfg_c.borrow_mut();
            let will_snap = !c.snap_to_grid;
            c.snap_to_grid = will_snap;
            save_grid_config(&cfg_c, &c);
            let cfg_clone = c.clone();
            drop(c);
            if will_snap {
                if cfg_clone.use_stacks {
                    organize_desktop_icons(
                        &d_dir,
                        desktop_size,
                        &cfg_clone,
                        &pos_c,
                        DesktopOrganizeBy::Name,
                        top_margin,
                    );
                    trig_c();
                } else if let Some(f) = fixed_c.upgrade() {
                    animate_desktop_organization(
                        &f,
                        &d_dir,
                        desktop_size,
                        &cfg_clone,
                        &pos_c,
                        DesktopOrganizeBy::Name,
                        DESKTOP_ORGANIZE_ANIM_MS,
                        top_margin,
                    );
                }
            }
            if let Some(pop) = p_c.upgrade() {
                popdown_desktop_popover_lifo(&pop);
            }
        });
    }
    container.append(&snap_btn);

    let align_left_btn = create_menu_button(t("wallpaper.menu_align_left"), false);
    {
        let p_c = popover.downgrade();
        let cfg_c = config.clone();
        let d_dir = desktop_dir.clone();
        let pos_c = icon_positions.clone();
        let trig_c = trigger_refresh.clone();
        let fixed_c = fixed.downgrade();
        align_left_btn.connect_clicked(move |_| {
            let mut c = cfg_c.borrow_mut();
            c.align_left = !c.align_left;
            save_grid_config(&cfg_c, &c);
            let cfg_clone = c.clone();
            drop(c);
            if cfg_clone.use_stacks {
                organize_desktop_icons(
                    &d_dir,
                    desktop_size,
                    &cfg_clone,
                    &pos_c,
                    DesktopOrganizeBy::Name,
                    top_margin,
                );
                trig_c();
            } else if let Some(f) = fixed_c.upgrade() {
                animate_desktop_snap_to_grid(
                    &f,
                    desktop_size,
                    &cfg_clone,
                    &pos_c,
                    DESKTOP_ORGANIZE_ANIM_MS,
                    top_margin,
                );
            }
            if let Some(pop) = p_c.upgrade() {
                popdown_desktop_popover_lifo(&pop);
            }
        });
    }
    container.append(&align_left_btn);

    let sep2 = GtkBox::new(Orientation::Horizontal, 0);
    sep2.add_css_class("desktop-context-separator");
    container.append(&sep2);

    for (label, by) in [
        (t("wallpaper.menu_name"), DesktopOrganizeBy::Name),
        (t("wallpaper.menu_kind"), DesktopOrganizeBy::Kind),
        (t("wallpaper.menu_date_modified"), DesktopOrganizeBy::DateModified),
    ] {
        let btn = create_menu_button(label, false);
        let p_c = popover.downgrade();
        let d_dir = desktop_dir.clone();
        let cfg_c = config.clone();
        let pos_c = icon_positions.clone();
        let trig_c = trigger_refresh.clone();
        let fixed_c = fixed.downgrade();
        btn.connect_clicked(move |_| {
            let cfg = cfg_c.borrow().clone();
            if cfg.use_stacks {
                organize_desktop_icons(&d_dir, desktop_size, &cfg, &pos_c, by, top_margin);
                trig_c();
            } else if let Some(f) = fixed_c.upgrade() {
                animate_desktop_organization(
                    &f,
                    &d_dir,
                    desktop_size,
                    &cfg,
                    &pos_c,
                    by,
                    DESKTOP_ORGANIZE_ANIM_MS,
                    top_margin,
                );
            }
            if let Some(pop) = p_c.upgrade() {
                popdown_desktop_popover_lifo(&pop);
            }
        });
        container.append(&btn);
    }

    (container, snap_btn, align_left_btn)
}

fn build_view_options_submenu(
    popover: &Popover,
    config: Rc<RefCell<DesktopIconsConfig>>,
    trigger_refresh: Rc<dyn Fn()>,
) -> (GtkBox, gtk4::Scale) {
    let container = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .vexpand(false)
        .valign(Align::Start)
        .css_classes(["desktop-context-menu"])
        .build();

    let size_lbl = Label::builder()
        .label(t("wallpaper.view_options_icon_size"))
        .xalign(0.0)
        .margin_start(8)
        .margin_top(2)
        .build();
    size_lbl.add_css_class(if is_dark_mode_active() {
        "menu-dark-text"
    } else {
        "menu-light-text"
    });
    container.append(&size_lbl);

    let scale = gtk4::Scale::with_range(Orientation::Horizontal, 32.0, 96.0, 4.0);
    scale.set_margin_start(8);
    scale.set_margin_end(8);
    scale.set_width_request(180);
    scale.set_value(config.borrow().icon_size as f64);
    {
        let cfg_c = config.clone();
        let trig_c = trigger_refresh.clone();
        scale.connect_value_changed(move |s| {
            let new_size = (s.value().round() as u32).clamp(32, 96);
            let mut c = cfg_c.borrow_mut();
            if c.icon_size != new_size {
                c.icon_size = new_size;
                save_grid_config(&cfg_c, &c);
                drop(c);
                trig_c();
            }
        });
    }
    container.append(&scale);

    let sep2 = GtkBox::new(Orientation::Horizontal, 0);
    sep2.add_css_class("desktop-context-separator");
    container.append(&sep2);

    let more_btn = create_menu_button(t("wallpaper.view_options_open_settings"), false);
    {
        let p_c = popover.downgrade();
        more_btn.connect_clicked(move |_| {
            let mut cmd = std::process::Command::new("malus-de-settings");
            cmd.arg("--panel").arg("dock");
            malus_de_common::config::apply_isolated_environment(&mut cmd);
            let _ = cmd.spawn();
            if let Some(pop) = p_c.upgrade() {
                popdown_desktop_popover_lifo(&pop);
            }
        });
    }
    container.append(&more_btn);

    (container, scale)
}

struct DesktopItemData {
    path: PathBuf,
    display_name: String,
    icon: Option<gio::Icon>,
    content_type: Option<String>,
    category: StackCategory,
}

fn has_desktop_icon_widget(fixed: &Fixed, path: &Path) -> bool {
    let expected = path.to_string_lossy();
    let mut child = fixed.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if item.has_css_class("desktop-rubberband") {
            continue;
        }
        if item.property::<Option<String>>("tooltip-text").as_deref() == Some(expected.as_ref()) {
            return true;
        }
    }
    false
}

fn remove_desktop_icon_widget(fixed: &Fixed, path: &Path) -> bool {
    let expected = path.to_string_lossy();
    let mut removed = false;
    let mut child = fixed.first_child();
    while let Some(item) = child {
        child = item.next_sibling();
        if item.has_css_class("desktop-rubberband") {
            continue;
        }
        if item.property::<Option<String>>("tooltip-text").as_deref() == Some(expected.as_ref()) {
            fixed.remove(&item);
            removed = true;
        }
    }
    removed
}

fn resolve_desktop_app_gicon(icon: &str) -> gio::Icon {
    let trimmed = icon.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return gio::ThemedIcon::new("application-x-executable").upcast();
    }
    let path = Path::new(trimmed);
    if path.is_absolute() && path.is_file() {
        return gio::FileIcon::new(&gio::File::for_path(path)).upcast();
    }
    if !trimmed.ends_with("-symbolic") {
        if let Some(resolved_path) = malus_de_common::apps::resolve_icon_file_path(trimmed) {
            return gio::FileIcon::new(&gio::File::for_path(&resolved_path)).upcast();
        }
    }
    gio::ThemedIcon::from_names(&[trimmed, "application-x-executable"]).upcast()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DesktopVolumeKind {
    HardDisk,
    ExternalDisk,
    OpticalOrMedia,
    ConnectedServer,
}

fn is_system_desktop_mount_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s == "/"
        || s.starts_with("/boot")
        || s.starts_with("/proc")
        || s.starts_with("/sys")
        || s.starts_with("/dev")
        || s.starts_with("/snap")
        || s.starts_with("/var")
        || s.starts_with("/tmp")
        || s.starts_with("/etc")
        || s.starts_with("/usr")
        || s.starts_with("/home")
        || (s.starts_with("/run") && !s.starts_with("/run/media/") && !s.contains("/gvfs/"))
}

fn classify_desktop_mount(mount: &gio::Mount, root: &Path) -> Option<DesktopVolumeKind> {
    let uri = mount.root().uri().to_ascii_lowercase();
    let root_str = root.to_string_lossy().to_ascii_lowercase();
    let icon_hint = gio::prelude::IconExt::to_string(&mount.icon())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let is_network = uri.starts_with("smb://")
        || uri.starts_with("sftp://")
        || uri.starts_with("ssh://")
        || uri.starts_with("ftp://")
        || uri.starts_with("ftps://")
        || uri.starts_with("dav://")
        || uri.starts_with("davs://")
        || uri.starts_with("nfs://")
        || uri.starts_with("afp://")
        || (root_str.contains("/gvfs/")
            && (root_str.contains("smb-share:")
                || root_str.contains("sftp:")
                || root_str.contains("ftp:")
                || root_str.contains("dav:")
                || root_str.contains("nfs:")
                || root_str.contains("afp-volume:")));
    if is_network {
        return Some(DesktopVolumeKind::ConnectedServer);
    }

    let is_optical_or_media = uri.starts_with("cdda://")
        || uri.starts_with("mtp://")
        || uri.starts_with("gphoto2://")
        || uri.starts_with("afc://")
        || root_str.contains("mtp:")
        || root_str.contains("gphoto2:")
        || root_str.contains("cdda:")
        || icon_hint.contains("optical")
        || icon_hint.contains("cdrom")
        || icon_hint.contains("dvd")
        || icon_hint.contains("multimedia-player")
        || icon_hint.contains("phone");
    if is_optical_or_media {
        return Some(DesktopVolumeKind::OpticalOrMedia);
    }

    if is_system_desktop_mount_path(root) {
        return None;
    }

    let removable = mount.drive().is_some_and(|d| d.is_removable())
        || root_str.starts_with("/media/")
        || root_str.starts_with("/run/media/");
    if removable {
        return Some(DesktopVolumeKind::ExternalDisk);
    }

    Some(DesktopVolumeKind::HardDisk)
}

fn collect_desktop_volume_items() -> Vec<DesktopItemData> {
    let cfg = malus_de_common::config::BranchesConfig::load();
    if !cfg.show_hard_disks_on_desktop
        && !cfg.show_external_disks_on_desktop
        && !cfg.show_optical_media_on_desktop
        && !cfg.show_connected_servers_on_desktop
    {
        return Vec::new();
    }

    let mut items = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    if cfg.show_hard_disks_on_desktop {
        let root_path = PathBuf::from("/");
        seen.insert(root_path.clone());
        items.push(DesktopItemData {
            path: root_path,
            display_name: t("branches.app.root_disk_name").to_string(),
            icon: Some(
                gio::ThemedIcon::from_names(&["drive-harddisk", "drive-harddisk-system"]).upcast(),
            ),
            content_type: Some("inode/directory".to_string()),
            category: StackCategory::Folders,
        });
    }

    let monitor = gio::VolumeMonitor::get();
    for mount in monitor.mounts() {
        if mount.is_shadowed() {
            continue;
        }
        let Some(root) = mount
            .root()
            .path()
            .or_else(|| mount.default_location().path())
        else {
            continue;
        };
        let Some(kind) = classify_desktop_mount(&mount, &root) else {
            continue;
        };
        let enabled = match kind {
            DesktopVolumeKind::HardDisk => cfg.show_hard_disks_on_desktop,
            DesktopVolumeKind::ExternalDisk => cfg.show_external_disks_on_desktop,
            DesktopVolumeKind::OpticalOrMedia => cfg.show_optical_media_on_desktop,
            DesktopVolumeKind::ConnectedServer => cfg.show_connected_servers_on_desktop,
        };
        if !enabled || !seen.insert(root.clone()) {
            continue;
        }
        let fallback_icon = match kind {
            DesktopVolumeKind::HardDisk => "drive-harddisk",
            DesktopVolumeKind::ExternalDisk => "drive-removable-media",
            DesktopVolumeKind::OpticalOrMedia => "media-optical",
            DesktopVolumeKind::ConnectedServer => "folder-remote",
        };
        let icon: gio::Icon = Some(mount.icon())
            .unwrap_or_else(|| gio::ThemedIcon::new(fallback_icon).upcast());
        items.push(DesktopItemData {
            path: root,
            display_name: mount.name().to_string(),
            icon: Some(icon),
            content_type: Some("inode/directory".to_string()),
            category: StackCategory::Folders,
        });
    }

    items
}

fn build_desktop_item_data(path: &Path) -> Option<DesktopItemData> {
    if path.extension().and_then(|s| s.to_str()) == Some("desktop") {
        if let Some(entry) = malus_de_common::apps::parse_desktop_file_any(path) {
            // Uno sin confianza se enseña con su nombre de archivo real y un icono
            // genérico, no con el nombre y el icono que declara (ADR 0024, A1).
            let trusted = malus_de_common::apps::desktop_entry_trust(path)
                != malus_de_common::apps::DesktopTrust::Untrusted;
            let (display_name, icon) = if trusted {
                (entry.name, resolve_desktop_app_gicon(&entry.icon))
            } else {
                (
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or(entry.name),
                    gio::ThemedIcon::new("application-x-executable").upcast(),
                )
            };
            return Some(DesktopItemData {
                path: path.to_path_buf(),
                display_name,
                icon: Some(icon),
                content_type: Some("application/x-desktop".to_string()),
                category: StackCategory::categorize(path, Some("application/x-desktop")),
            });
        }
    }

    let file = gio::File::for_path(path);
    let file_info = file.query_info(
        "standard::display-name,standard::icon,standard::content-type",
        gio::FileQueryInfoFlags::NONE,
        gio::Cancellable::NONE,
    );
    match file_info {
        Ok(info) => {
            let display_name = info.display_name().to_string();
            let mut icon = info.icon();
            let mut content_type = info.content_type().map(|value| value.to_string());
            if content_type.as_deref() == Some("application/x-zerosize") {
                let (guessed, _) = gio::content_type_guess(Some(path), &[]);
                if guessed.as_str() != "application/octet-stream"
                    && guessed.as_str() != "application/x-zerosize"
                {
                    icon = Some(gio::content_type_get_icon(guessed.as_str()));
                    content_type = Some(guessed.to_string());
                }
            }
            let category = StackCategory::categorize(path, content_type.as_deref());
            Some(DesktopItemData {
                path: path.to_path_buf(),
                display_name,
                icon,
                content_type,
                category,
            })
        }
        Err(error) => {
            warn!("No se pudo obtener información de {:?}: {}", path, error);
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn refresh_desktop_icons(
    fixed: &Fixed,
    desktop_dir: &Path,
    desktop_size: (i32, i32),
    config: &DesktopIconsConfig,
    icon_positions: &Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    internal_drag_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    active_icon_drag: &Rc<RefCell<Option<(PathBuf, (f64, f64), (f64, f64))>>>,
    selected_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    focused_path: &Rc<RefCell<Option<PathBuf>>>,
    expanded_stacks: &Rc<RefCell<HashSet<StackCategory>>>,
    recently_dropped_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    icon_context_menu: &Rc<DesktopIconContextMenu>,
    top_margin: f64,
) {
    malus_de_common::video_thumb::stop_active_inline_video_playback();
    let mut child = fixed.first_child();
    while let Some(current) = child {
        child = current.next_sibling();
        if current.has_css_class("desktop-rubberband") {
            continue;
        }
        fixed.remove(&current);
    }

    if !config.show_icons {
        return;
    }

    let entries = match fs::read_dir(desktop_dir) {
        Ok(entries) => entries,
        Err(error) => {
            warn!(
                "No se pudo leer la carpeta de escritorio {:?}: {}",
                desktop_dir, error
            );
            return;
        }
    };

    let mut raw_paths: Vec<PathBuf> = entries
        .filter_map(|entry| match entry {
            Ok(entry) => Some(entry.path()),
            Err(error) => {
                warn!("No se pudo leer una entrada del escritorio: {}", error);
                None
            }
        })
        .collect();
    let keep_folders_top =
        malus_de_common::config::BranchesConfig::load().keep_folders_on_top_on_desktop;
    raw_paths.sort_by(|a, b| {
        if keep_folders_top {
            let a_dir = a.is_dir();
            let b_dir = b.is_dir();
            if a_dir != b_dir {
                return b_dir.cmp(&a_dir);
            }
        }
        let na = a.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let nb = b.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        na.cmp(&nb)
    });

    let mut items = collect_desktop_volume_items();
    let volume_paths: HashSet<PathBuf> = items.iter().map(|it| it.path.clone()).collect();
    for path in raw_paths {
        if volume_paths.contains(&path) {
            continue;
        }
        if let Some(item) = build_desktop_item_data(&path) {
            items.push(item);
        }
    }

    let metrics = IconLayoutMetrics::from_config(config);
    let rows = ((desktop_size.1 - (top_margin as i32) - 80).max(1) / metrics.cell_height()).max(1)
        as usize;

    let mut positions = icon_positions.borrow_mut();
    let current_paths_set: HashSet<PathBuf> = items.iter().map(|it| it.path.clone()).collect();
    positions.retain(|path, _| current_paths_set.contains(path));

    // Cada pantalla muestra sus iconos: las secundarias, los que se movieron a ellas; la
    // principal, el resto (también los de pantallas secundarias desconectadas).
    if icon_positions_owner_key(icon_positions).is_some() {
        items.retain(|it| positions.contains_key(&it.path));
    } else {
        items.retain(|it| !path_claimed_by_secondary_grid(&it.path));
        positions.retain(|path, _| !path_claimed_by_secondary_grid(path));
    }

    if config.use_stacks {
        // Modo Pilas de macOS (macOS Desktop Stacks)
        let mut grouped: HashMap<StackCategory, Vec<DesktopItemData>> = HashMap::new();
        for item in items {
            grouped.entry(item.category).or_default().push(item);
        }

        let mut sorted_categories: Vec<StackCategory> = grouped.keys().copied().collect();
        sorted_categories.sort_by_key(|c| c.title());

        let mut slot_index = 0;
        for cat in sorted_categories {
            let cat_items = grouped.remove(&cat).unwrap_or_default();
            let is_expanded = expanded_stacks.borrow().contains(&cat);
            let count = cat_items.len();

            // Renderizar encabezado de la pila
            let stack_box = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(4)
                .halign(Align::Center)
                .width_request(metrics.box_width)
                .height_request(metrics.box_height)
                .focusable(true)
                .css_classes(["desktop-icon"])
                .tooltip_text(tf(
                    "wallpaper.stack_tooltip",
                    &[("title", cat.title()), ("count", &count.to_string())],
                ))
                .build();

            // Los elementos de la pila apilados (no un icono genérico de la categoría).
            let stack_image = build_desktop_stack_preview(&cat_items, metrics.icon_size);
            unsafe {
                stack_box.set_data("desktop_stack_cat", cat);
            }

            let stack_badge = Label::builder()
                .label(&format!("{}", count))
                .css_classes(["desktop-stack-badge"])
                .halign(Align::End)
                .valign(Align::Start)
                .build();

            let icon_overlay = Overlay::new();
            icon_overlay.set_child(Some(&stack_image));
            icon_overlay.add_overlay(&stack_badge);

            let label = Label::builder()
                .label(cat.title())
                .wrap(true)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .lines(2)
                .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                .max_width_chars(14)
                .justify(gtk4::Justification::Center)
                .halign(Align::Center)
                .xalign(0.5)
                .css_classes(["desktop-icon-label"])
                .build();

            malus_de_common::icon_selection::populate_icon_with_macos_selection(
                &stack_box,
                &icon_overlay,
                metrics.icon_size,
                &label,
                None,
                malus_de_common::icon_selection::IconSelectionTheme::DesktopWallpaper,
            );

            let (x, y) = calculate_grid_position(
                slot_index,
                rows,
                &metrics,
                config.align_left,
                desktop_size,
                top_margin,
            );
            fixed.put(&stack_box, x, y);
            slot_index += 1;

            let expanded_ref = expanded_stacks.clone();
            let click = GestureClick::new();
            click.set_button(1);
            let fixed_refresh = fixed.clone();
            let desktop_dir_refresh = desktop_dir.to_path_buf();
            let config_refresh = config.clone();
            let icon_pos_refresh = icon_positions.clone();
            let int_drag_refresh = internal_drag_paths.clone();
            let act_drag_refresh = active_icon_drag.clone();
            let sel_paths_refresh = selected_paths.clone();
            let foc_path_refresh = focused_path.clone();

            let rec_refresh = recently_dropped_paths.clone();
            let menu_refresh = icon_context_menu.clone();

            click.connect_pressed(move |_, _, _, _| {
                let mut exp = expanded_ref.borrow_mut();
                if exp.contains(&cat) {
                    exp.remove(&cat);
                } else {
                    exp.insert(cat);
                }
                drop(exp);

                // Abrir o cerrar la pila con animación: sus elementos salen de ella o vuelven a
                // ella, y el resto de iconos se desliza a su nuevo sitio.
                refresh_desktop_icons_morph(&fixed_refresh, || refresh_desktop_icons(
                    &fixed_refresh,
                    &desktop_dir_refresh,
                    desktop_size,
                    &config_refresh,
                    &icon_pos_refresh,
                    &int_drag_refresh,
                    &act_drag_refresh,
                    &sel_paths_refresh,
                    &foc_path_refresh,
                    &expanded_ref,
                    &rec_refresh,
                    &menu_refresh,
                    top_margin,
                ));
            });
            stack_box.add_controller(click);

            // Si la pila está expandida, renderizar los archivos hijos secuencialmente
            if is_expanded {
                for child_item in cat_items {
                    // Los elementos de una pila abierta van en las casillas que siguen a la pila,
                    // no en la posición libre que tienen guardada sin pilas (que se conserva).
                    let child_path = child_item.path.clone();
                    let saved_pos = positions.get(&child_path).copied();
                    let slot_pos = calculate_grid_position(
                        slot_index,
                        rows,
                        &metrics,
                        config.align_left,
                        desktop_size,
                        top_margin,
                    );
                    positions.insert(child_path.clone(), slot_pos);
                    render_single_icon(
                        fixed,
                        slot_index,
                        rows,
                        child_item,
                        &metrics,
                        config,
                        desktop_size,
                        &mut positions,
                        icon_positions,
                        internal_drag_paths,
                        active_icon_drag,
                        selected_paths,
                        focused_path,
                        recently_dropped_paths,
                        icon_context_menu,
                        top_margin,
                    );
                    match saved_pos {
                        Some(p) => {
                            positions.insert(child_path, p);
                        }
                        None => {
                            positions.remove(&child_path);
                        }
                    }
                    slot_index += 1;
                }
            }
        }
    } else {
        // Modo Normal: visualización directa en cuadrícula o coordenadas libres persistentes
        for (index, item) in items.into_iter().enumerate() {
            render_single_icon(
                fixed,
                index,
                rows,
                item,
                &metrics,
                config,
                desktop_size,
                &mut positions,
                icon_positions,
                internal_drag_paths,
                active_icon_drag,
                selected_paths,
                focused_path,
                recently_dropped_paths,
                icon_context_menu,
                top_margin,
            );
        }
    }
}

fn squircle_path(context: &gtk4::cairo::Context, width: f64, height: f64, radius: f64) {
    let radius = radius.min(width / 2.0).min(height / 2.0).max(1.0);
    let power = 2.0 / 4.2;
    let quarter_turn = std::f64::consts::FRAC_PI_2;
    const SEGMENTS: usize = 20;

    context.move_to(radius, 0.0);
    context.line_to(width - radius, 0.0);
    for step in 1..=SEGMENTS {
        let angle = quarter_turn * step as f64 / SEGMENTS as f64;
        context.line_to(
            width - radius + radius * angle.sin().powf(power),
            radius - radius * angle.cos().powf(power),
        );
    }
    context.line_to(width, height - radius);
    for step in 1..=SEGMENTS {
        let angle = quarter_turn * step as f64 / SEGMENTS as f64;
        context.line_to(
            width - radius + radius * angle.cos().powf(power),
            height - radius + radius * angle.sin().powf(power),
        );
    }
    context.line_to(radius, height);
    for step in 1..=SEGMENTS {
        let angle = quarter_turn * step as f64 / SEGMENTS as f64;
        context.line_to(
            radius - radius * angle.sin().powf(power),
            height - radius + radius * angle.cos().powf(power),
        );
    }
    context.line_to(0.0, radius);
    for step in 1..=SEGMENTS {
        let angle = quarter_turn * step as f64 / SEGMENTS as f64;
        context.line_to(
            radius - radius * angle.cos().powf(power),
            radius - radius * angle.sin().powf(power),
        );
    }
    context.close_path();
}

fn attach_squircle_menu_hover(btn: &Button) {
    let Some(inner) = btn.child() else {
        return;
    };
    btn.add_css_class("malus-squircle-menu-item");
    btn.set_child(gtk4::Widget::NONE);
    inner.set_margin_top(3);
    inner.set_margin_bottom(3);
    inner.set_margin_start(8);
    inner.set_margin_end(8);

    let bg = gtk4::DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(false);

    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let Some(b) = btn_weak.upgrade() else {
            return;
        };
        let flags = b.state_flags();
        if flags.contains(gtk4::StateFlags::INSENSITIVE) {
            return;
        }
        let hovered = flags.contains(gtk4::StateFlags::PRELIGHT);
        let active = flags.contains(gtk4::StateFlags::ACTIVE);
        if !hovered && !active {
            return;
        }
        let _ = cr.save();
        squircle_path(cr, width, height, 14.0);
        let (red, green, blue) = cached_accent_color();
        if active {
            cr.set_source_rgba(red * 0.78, green * 0.78, blue * 0.78, 0.86);
        } else {
            cr.set_source_rgba(red, green, blue, 0.74);
        }
        let _ = cr.fill();
        let _ = cr.restore();
    });

    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    let overlay = Overlay::builder()
        .hexpand(true)
        .vexpand(false)
        .valign(Align::Center)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&inner);
    overlay.set_measure_overlay(&inner, true);
    btn.set_vexpand(false);
    btn.set_valign(Align::Start);
    btn.set_child(Some(&overlay));
}

fn set_menu_button_label(btn: &Button, text: &str) {
    fn update_label_recursive(widget: &gtk4::Widget, text: &str) -> bool {
        if let Some(lbl) = widget.downcast_ref::<Label>() {
            lbl.set_label(text);
            return true;
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            if update_label_recursive(&c, text) {
                return true;
            }
        }
        false
    }
    if let Some(child) = btn.child() {
        let _ = update_label_recursive(&child, text);
    } else {
        btn.set_label(text);
    }
}

fn create_menu_button(label: &str, destructive: bool) -> Button {
    let btn = Button::with_label(label);
    btn.add_css_class("desktop-context-btn");
    if destructive {
        btn.add_css_class("destructive");
    }
    btn.set_halign(Align::Fill);
    if let Some(child) = btn.child() {
        if let Some(lbl) = child.downcast_ref::<Label>() {
            lbl.set_xalign(0.0);
            let is_dark = is_dark_mode_active();
            lbl.add_css_class(if is_dark {
                "menu-dark-text"
            } else {
                "menu-light-text"
            });
        }
    }
    attach_squircle_menu_hover(&btn);
    btn
}

fn create_menu_submenu_button(label: &str) -> Button {
    let hbox = GtkBox::new(Orientation::Horizontal, 8);
    let lbl = Label::builder()
        .label(label)
        .halign(Align::Start)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let is_dark = is_dark_mode_active();
    lbl.add_css_class(if is_dark {
        "menu-dark-text"
    } else {
        "menu-light-text"
    });
    let arrow = gtk4::Image::from_icon_name("pan-end-symbolic");
    arrow.set_pixel_size(12);
    arrow.set_opacity(0.75);
    hbox.append(&lbl);
    hbox.append(&arrow);

    let btn = Button::builder().child(&hbox).build();
    btn.add_css_class("desktop-context-btn");
    btn.set_halign(Align::Fill);
    attach_squircle_menu_hover(&btn);
    btn
}

fn show_desktop_folder_info_dialog(desktop_dir: &Path) {
    let win = gtk4::Window::builder()
        .title(t("wallpaper.info_window_title"))
        .default_width(340)
        .resizable(false)
        .build();

    let vbox = GtkBox::new(Orientation::Vertical, 10);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(16);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);

    let header = GtkBox::new(Orientation::Horizontal, 12);
    let icon = gtk4::Image::from_icon_name("user-desktop");
    icon.set_pixel_size(40);
    let title_box = GtkBox::new(Orientation::Vertical, 2);
    let title_lbl = Label::builder()
        .label(
            desktop_dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| t("wallpaper.info_desktop_default").to_string()),
        )
        .xalign(0.0)
        .css_classes(["title-3"])
        .build();
    let kind_lbl = Label::builder()
        .label(t("wallpaper.info_kind_folder"))
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    title_box.append(&title_lbl);
    title_box.append(&kind_lbl);
    header.append(&icon);
    header.append(&title_box);
    vbox.append(&header);

    let item_count = std::fs::read_dir(desktop_dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .count()
        })
        .unwrap_or(0);

    let info_grid = GtkBox::new(Orientation::Vertical, 6);
    for (k, v) in [
        (t("wallpaper.info_location"), desktop_dir.to_string_lossy().into_owned()),
        (t("wallpaper.info_items"), format!("{}", item_count)),
    ] {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        let kl = Label::builder()
            .label(k)
            .xalign(0.0)
            .width_chars(11)
            .css_classes(["dim-label"])
            .build();
        let vl = Label::builder()
            .label(&v)
            .xalign(0.0)
            .hexpand(true)
            .selectable(true)
            .wrap(true)
            .build();
        row.append(&kl);
        row.append(&vl);
        info_grid.append(&row);
    }
    vbox.append(&info_grid);

    let actions = GtkBox::new(Orientation::Horizontal, 8);
    actions.set_halign(Align::End);
    let open_btn = Button::with_label(t("wallpaper.info_open_in_branches"));
    let close_btn = Button::with_label(t("wallpaper.close"));
    actions.append(&open_btn);
    actions.append(&close_btn);
    vbox.append(&actions);

    let dir_c = desktop_dir.to_path_buf();
    let win_c = win.downgrade();
    open_btn.connect_clicked(move |_| {
        let mut cmd = std::process::Command::new("malus-de-branches");
        cmd.arg(&dir_c);
        malus_de_common::config::apply_isolated_environment(&mut cmd);
        let _ = cmd.spawn();
        if let Some(w) = win_c.upgrade() {
            w.close();
        }
    });
    let win_close = win.downgrade();
    close_btn.connect_clicked(move |_| {
        if let Some(w) = win_close.upgrade() {
            w.close();
        }
    });

    win.set_child(Some(&vbox));
    win.present();
}

#[cfg(test)]
fn resolve_desktop_icon_paintable(
    path: &Path,
    content_type: Option<&str>,
    icon: Option<&gio::Icon>,
    icon_size: i32,
) -> Option<gtk4::gdk::Paintable> {
    if let Some(ct) = content_type {
        if ct.starts_with("image/") {
            if let Ok(pixbuf) =
                gdk_pixbuf::Pixbuf::from_file_at_scale(path, icon_size, icon_size, true)
            {
                let texture = gtk4::gdk::Texture::for_pixbuf(&pixbuf);
                return Some(texture.upcast());
            }
        }
    }

    let display = gtk4::gdk::Display::default()?;
    let icon_theme = gtk4::IconTheme::for_display(&display);
    if let Some(gicon) = icon {
        let icon_paintable = icon_theme.lookup_by_gicon(
            gicon,
            icon_size,
            1,
            gtk4::TextDirection::Ltr,
            gtk4::IconLookupFlags::empty(),
        );
        Some(icon_paintable.upcast())
    } else {
        let icon_paintable = icon_theme.lookup_icon(
            "text-x-generic",
            &[],
            icon_size,
            1,
            gtk4::TextDirection::Ltr,
            gtk4::IconLookupFlags::empty(),
        );
        Some(icon_paintable.upcast())
    }
}

pub fn truncate_desktop_name(name: &str, max_chars: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    let n = chars.len();
    if n <= max_chars || max_chars < 6 {
        return name.to_string();
    }

    // Identificar si tiene extensión de archivo (ej. .png, .pdf, .tar.gz)
    let dot_pos = chars.iter().rposition(|&c| c == '.');
    let has_extension = match dot_pos {
        Some(pos) => pos > 0 && (n - pos) <= 8 && (n - pos) < max_chars / 2,
        None => false,
    };

    let avail = max_chars.saturating_sub(1); // Descontar 1 carácter para el elipsis '…'

    if let (true, Some(last_dot)) = (has_extension, dot_pos) {
        // Detectar si es una extensión compuesta como .tar.gz o .tar.xz
        let effective_dot = if last_dot >= 4 {
            let prev_slice: String = chars[last_dot.saturating_sub(4)..last_dot].iter().collect();
            if prev_slice == ".tar" {
                last_dot - 4
            } else {
                last_dot
            }
        } else {
            last_dot
        };

        let ext_len = n - effective_dot;
        let extra_tail = ((avail.saturating_sub(ext_len)) / 3).clamp(1, 4);
        let tail_len = (ext_len + extra_tail).min(avail.saturating_sub(3));
        let head_len = avail - tail_len;

        let head: String = chars[..head_len].iter().collect();
        let tail: String = chars[n - tail_len..].iter().collect();
        format!("{}…{}", head.trim_end(), tail.trim_start())
    } else {
        let head_len = (avail + 1) / 2;
        let tail_len = avail - head_len;
        let head: String = chars[..head_len].iter().collect();
        let tail: String = chars[n - tail_len..].iter().collect();
        format!("{}…{}", head.trim_end(), tail.trim_start())
    }
}

pub fn get_icon_label<W: IsA<gtk4::Widget>>(item_box: &W) -> Option<gtk4::Label> {
    fn find_recursive(widget: &gtk4::Widget) -> Option<gtk4::Label> {
        let mut child = widget.first_child();
        while let Some(c) = child {
            if let Some(label) = c.downcast_ref::<gtk4::Label>() {
                if label.has_css_class("desktop-icon-label") {
                    return Some(label.clone());
                }
            }
            if let Some(found) = find_recursive(&c) {
                return Some(found);
            }
            child = c.next_sibling();
        }
        None
    }
    find_recursive(item_box.as_ref())
}

pub fn set_desktop_icon_selected<W: IsA<gtk4::Widget>>(item_box: &W, selected: bool) {
    let widget = item_box.as_ref();
    if widget.has_css_class("desktop-rubberband") {
        return;
    }

    if selected {
        widget.add_css_class("selected");
    } else {
        widget.remove_css_class("selected");
    }

    if let Some(label) = get_icon_label(item_box) {
        let full_name = label.widget_name();
        let full_name_str = full_name.as_str();
        if full_name_str.is_empty() || full_name_str == "GtkLabel" {
            return;
        }

        // Mantener siempre un máximo estricto de 2 líneas con elipsis central única gestionada por Pango
        label.set_lines(2);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        label.set_text(full_name_str);
    }
}

fn build_multi_desktop_drag_paintable(
    items: &[(gtk4::Widget, (f64, f64))],
    cursor_x: f64,
    cursor_y: f64,
) -> Option<(gtk4::gdk::Paintable, i32, i32)> {
    if items.is_empty() {
        return None;
    }

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for (w, (ix, iy)) in items {
        let ww = w.width().max(w.width_request()).max(72) as f64;
        let wh = w.height().max(w.height_request()).max(76) as f64;
        min_x = min_x.min(*ix);
        min_y = min_y.min(*iy);
        max_x = max_x.max(*ix + ww);
        max_y = max_y.max(*iy + wh);
    }

    if !min_x.is_finite() || !min_y.is_finite() {
        return None;
    }

    let snapshot = gtk4::Snapshot::new();
    for (w, (ix, iy)) in items {
        let wp = gtk4::WidgetPaintable::new(Some(w));
        let ww = wp
            .intrinsic_width()
            .max(w.width())
            .max(w.width_request())
            .max(72) as f64;
        let wh = wp
            .intrinsic_height()
            .max(w.height())
            .max(w.height_request())
            .max(76) as f64;
        snapshot.save();
        snapshot.translate(&gtk4::graphene::Point::new(
            (*ix - min_x) as f32,
            (*iy - min_y) as f32,
        ));
        wp.snapshot(&snapshot, ww, wh);
        snapshot.restore();
    }

    let total_w = (max_x - min_x).ceil().max(1.0) as f32;
    let total_h = (max_y - min_y).ceil().max(1.0) as f32;
    let paintable = snapshot.to_paintable(Some(&gtk4::graphene::Size::new(total_w, total_h)))?;
    let hot_x = (cursor_x - min_x).round() as i32;
    let hot_y = (cursor_y - min_y).round() as i32;
    Some((paintable, hot_x, hot_y))
}

fn build_single_desktop_drag_paintable(widget: &GtkBox) -> gtk4::gdk::Paintable {
    let wp = gtk4::WidgetPaintable::new(Some(widget));
    let w = wp
        .intrinsic_width()
        .max(widget.width())
        .max(widget.width_request())
        .max(72) as f32;
    let h = wp
        .intrinsic_height()
        .max(widget.height())
        .max(widget.height_request())
        .max(76) as f32;
    let snapshot = gtk4::Snapshot::new();
    wp.snapshot(&snapshot, w as f64, h as f64);
    snapshot
        .to_paintable(Some(&gtk4::graphene::Size::new(w, h)))
        .unwrap_or_else(|| wp.upcast())
}

const DESKTOP_TAG_CATALOG: [(&str, &str, (f64, f64, f64)); 7] = [
    ("red", "wallpaper.tag_red", (1.0, 0.231, 0.188)),
    ("orange", "wallpaper.tag_orange", (1.0, 0.584, 0.0)),
    ("yellow", "wallpaper.tag_yellow", (1.0, 0.8, 0.0)),
    ("green", "wallpaper.tag_green", (0.204, 0.78, 0.349)),
    ("blue", "wallpaper.tag_blue", (0.0, 0.478, 1.0)),
    ("purple", "wallpaper.tag_purple", (0.686, 0.322, 0.871)),
    ("gray", "wallpaper.tag_gray", (0.557, 0.557, 0.576)),
];

fn create_desktop_cairo_tag_dot(rgb: (f64, f64, f64), size: i32) -> gtk4::DrawingArea {
    let (red, green, blue) = rgb;
    let area = gtk4::DrawingArea::new();
    area.set_content_width(size);
    area.set_content_height(size);
    area.set_size_request(size, size);
    area.set_valign(Align::Center);
    area.set_halign(Align::Center);
    area.set_can_target(false);
    area.set_draw_func(move |_, cr, w, h| {
        let cx = w as f64 / 2.0;
        let cy = h as f64 / 2.0;
        let r = (w.min(h) as f64 / 2.0) - 1.0;
        if r <= 0.5 {
            return;
        }
        cr.arc(cx, cy, r, 0.0, std::f64::consts::PI * 2.0);
        cr.set_source_rgba(red, green, blue, 1.0);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.18);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    });
    area
}

fn create_menu_icon_button(label: &str, left_icon: Option<&str>, right_arrow: bool) -> Button {
    let hbox = GtkBox::new(Orientation::Horizontal, 8);
    let is_dark = is_dark_mode_active();
    let text_cls = if is_dark {
        "menu-dark-text"
    } else {
        "menu-light-text"
    };
    if let Some(icon_name) = left_icon {
        let icon = gtk4::Image::from_icon_name(icon_name);
        icon.set_pixel_size(14);
        icon.add_css_class(text_cls);
        hbox.append(&icon);
    }
    let lbl = Label::builder()
        .label(label)
        .halign(Align::Start)
        .xalign(0.0)
        .hexpand(true)
        .build();
    lbl.add_css_class(text_cls);
    hbox.append(&lbl);
    if right_arrow {
        let arrow = gtk4::Image::from_icon_name("pan-end-symbolic");
        arrow.set_pixel_size(12);
        arrow.set_opacity(0.75);
        arrow.add_css_class(text_cls);
        hbox.append(&arrow);
    }

    let btn = Button::builder().child(&hbox).build();
    btn.add_css_class("desktop-context-btn");
    btn.set_halign(Align::Fill);
    attach_squircle_menu_hover(&btn);
    btn
}

fn branches_sqlite_db_path() -> PathBuf {
    let data_dir = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            home.join(".local/share")
        });
    let malus_dir = data_dir.join("malus-de");
    let _ = std::fs::create_dir_all(&malus_dir);
    malus_dir.join("branches_views.sqlite")
}

fn open_branches_db() -> Result<rusqlite::Connection, rusqlite::Error> {
    let conn = rusqlite::Connection::open(branches_sqlite_db_path())?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS file_tags (
            file_path TEXT NOT NULL,
            tag_name TEXT NOT NULL,
            tag_color TEXT NOT NULL,
            PRIMARY KEY (file_path, tag_name)
        );
        CREATE TABLE IF NOT EXISTS sidebar_bookmarks (
            folder_path TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            sort_order INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS tag_settings (
            tag_id TEXT PRIMARY KEY,
            custom_label TEXT,
            color_id TEXT,
            hidden_in_sidebar INTEGER NOT NULL DEFAULT 0
        );",
    )?;
    Ok(conn)
}

fn desktop_is_bookmark(path: &Path) -> bool {
    let Ok(conn) = open_branches_db() else {
        return false;
    };
    let p_str = path.to_string_lossy();
    conn.query_row(
        "SELECT 1 FROM sidebar_bookmarks WHERE folder_path = ?1 LIMIT 1",
        rusqlite::params![p_str],
        |_| Ok(()),
    )
    .is_ok()
}

fn toggle_desktop_bookmark(path: &Path) {
    let Ok(conn) = open_branches_db() else {
        return;
    };
    let p_str = path.to_string_lossy();
    let exists = conn
        .query_row(
            "SELECT 1 FROM sidebar_bookmarks WHERE folder_path = ?1 LIMIT 1",
            rusqlite::params![p_str],
            |_| Ok(()),
        )
        .is_ok();
    if exists {
        let _ = conn.execute(
            "DELETE FROM sidebar_bookmarks WHERE folder_path = ?1",
            rusqlite::params![p_str],
        );
    } else {
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| p_str.to_string());
        let next_order: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM sidebar_bookmarks",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let _ = conn.execute(
            "INSERT OR IGNORE INTO sidebar_bookmarks (folder_path, title, sort_order) VALUES (?1, ?2, ?3)",
            rusqlite::params![p_str, title, next_order],
        );
    }
}

fn toggle_desktop_file_tag(path: &Path, tag_id: &str) {
    if path.symlink_metadata().is_err() {
        return;
    }
    let gfile = gio::File::for_path(path);
    let mut tags: Vec<String> = gfile
        .query_info(
            "xattr::user.malus.tags",
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .ok()
        .and_then(|info| info.attribute_string("xattr::user.malus.tags"))
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();

    let p_str = path.to_string_lossy().into_owned();
    let db_has_tag = open_branches_db()
        .ok()
        .and_then(|c| {
            c.query_row(
                "SELECT 1 FROM file_tags WHERE file_path = ?1 AND tag_name = ?2 LIMIT 1",
                rusqlite::params![p_str, tag_id],
                |_| Ok(()),
            )
            .ok()
        })
        .is_some();

    let removing = db_has_tag || tags.iter().any(|t| t == tag_id);
    if removing {
        tags.retain(|t| t != tag_id);
        if let Ok(conn) = open_branches_db() {
            let _ = conn.execute(
                "DELETE FROM file_tags WHERE file_path = ?1 AND tag_name = ?2",
                rusqlite::params![p_str, tag_id],
            );
        }
    } else {
        tags.push(tag_id.to_string());
        let color_hex = match tag_id {
            "red" => "#ff3b30",
            "orange" => "#ff9500",
            "yellow" => "#ffcc00",
            "green" => "#34c759",
            "blue" => "#007aff",
            "purple" => "#af52de",
            _ => "#8e8e93",
        };
        if let Ok(conn) = open_branches_db() {
            let _ = conn.execute(
                "INSERT INTO file_tags (file_path, tag_name, tag_color)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(file_path, tag_name) DO UPDATE SET tag_color = excluded.tag_color",
                rusqlite::params![p_str, tag_id, color_hex],
            );
        }
    }
    tags.sort();
    tags.dedup();
    let val = tags.join(",");
    let _ = gfile.set_attribute_string(
        "xattr::user.malus.tags",
        &val,
        gio::FileQueryInfoFlags::NONE,
        gio::Cancellable::NONE,
    );
}

fn clear_desktop_file_tags(path: &Path) {
    if path.symlink_metadata().is_err() {
        return;
    }
    if let Ok(conn) = open_branches_db() {
        let p_str = path.to_string_lossy();
        let _ = conn.execute(
            "DELETE FROM file_tags WHERE file_path = ?1",
            rusqlite::params![p_str],
        );
    }
    let gfile = gio::File::for_path(path);
    let _ = gfile.set_attribute_string(
        "xattr::user.malus.tags",
        "",
        gio::FileQueryInfoFlags::NONE,
        gio::Cancellable::NONE,
    );
}

fn desktop_is_supported_archive(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    lower.ends_with(".zip")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar.xz")
        || lower.ends_with(".tar.bz2")
        || lower.ends_with(".tar")
}

fn is_safe_desktop_archive_entry(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return false;
    }
    let normalized = trimmed.replace('\\', "/");
    let p = Path::new(&normalized);
    if p.is_absolute() {
        return false;
    }
    !p.components().any(|c| {
        matches!(
            c,
            std::path::Component::RootDir
                | std::path::Component::ParentDir
                | std::path::Component::Prefix(_)
        )
    })
}

fn validate_desktop_archive_entries(src: &Path, is_zip: bool) -> bool {
    let out = if is_zip {
        std::process::Command::new("unzip")
            .args(["-Z1", "--"])
            .arg(src)
            .output()
    } else {
        std::process::Command::new("tar")
            .args(["--force-local", "-tf"])
            .arg(src)
            .output()
    };
    let Ok(out) = out else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .all(is_safe_desktop_archive_entry)
}

fn desktop_extracted_tree_has_escaping_symlink(root: &Path) -> bool {
    let Ok(canonical_root) = std::fs::canonicalize(root) else {
        return true;
    };
    let mut stack = vec![canonical_root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            return true;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                return true;
            };
            if meta.file_type().is_symlink() {
                let Ok(target) = std::fs::read_link(&p) else {
                    return true;
                };
                if target.is_absolute() {
                    return true;
                }
                let parent = p.parent().unwrap_or(&canonical_root);
                let resolved = std::fs::canonicalize(parent.join(&target)).unwrap_or_else(|_| {
                    let mut acc = parent.to_path_buf();
                    for comp in target.components() {
                        match comp {
                            std::path::Component::ParentDir => {
                                acc.pop();
                            }
                            std::path::Component::Normal(seg) => acc.push(seg),
                            _ => {}
                        }
                    }
                    acc
                });
                if !resolved.starts_with(&canonical_root) {
                    return true;
                }
            } else if meta.is_dir() {
                stack.push(p);
            }
        }
    }
    false
}

fn extract_desktop_archive(path: &Path) {
    let Some(parent) = path.parent() else {
        return;
    };
    let src = path.to_path_buf();
    let dest = parent.to_path_buf();
    let lower = src.to_string_lossy().to_ascii_lowercase();
    let is_zip = lower.ends_with(".zip");
    std::thread::spawn(move || {
        if !validate_desktop_archive_entries(&src, is_zip) {
            warn!(
                "🔒 [SECURITY] Archivo comprimido rechazado por contener rutas inseguras: {:?}",
                src
            );
            return;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_dir = dest.join(format!(
            ".malus_desktop_extract_{}_{}",
            std::process::id(),
            nanos
        ));
        if std::fs::create_dir_all(&tmp_dir).is_err() {
            return;
        }

        let ok = if is_zip {
            std::process::Command::new("unzip")
                .args(["-q", "-d"])
                .arg(&tmp_dir)
                .arg("--")
                .arg(&src)
                .status()
                .is_ok_and(|s| s.success())
        } else {
            std::process::Command::new("tar")
                .args(["--force-local", "-xf"])
                .arg(&src)
                .arg("-C")
                .arg(&tmp_dir)
                .status()
                .is_ok_and(|s| s.success())
        };

        if !ok || desktop_extracted_tree_has_escaping_symlink(&tmp_dir) {
            warn!(
                "🔒 [SECURITY] Extracción cancelada (fallo o enlace simbólico fuera de destino): {:?}",
                src
            );
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return;
        }

        if let Ok(entries) = std::fs::read_dir(&tmp_dir) {
            for entry in entries.flatten() {
                let entry_path = entry.path();
                let name = entry.file_name();
                let mut target = dest.join(&name);
                if target.symlink_metadata().is_ok() {
                    let stem = Path::new(&name)
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| name.to_string_lossy().into_owned());
                    let ext = Path::new(&name)
                        .extension()
                        .map(|e| format!(".{}", e.to_string_lossy()))
                        .unwrap_or_default();
                    let mut idx = 2usize;
                    while target.symlink_metadata().is_ok() {
                        target = dest.join(format!("{stem} {idx}{ext}"));
                        idx += 1;
                    }
                }
                let _ = std::fs::rename(&entry_path, &target);
            }
        }
        let _ = std::fs::remove_dir_all(&tmp_dir);
    });
}

fn open_desktop_in_terminal(path: &Path) {
    let target = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    for term in [
        "ghostty",
        "ptyxis",
        "gnome-terminal",
        "alacritty",
        "kitty",
        "xterm",
    ] {
        let mut cmd = std::process::Command::new(term);
        cmd.current_dir(target);
        malus_de_common::config::apply_isolated_environment(&mut cmd);
        if cmd.spawn().is_ok() {
            return;
        }
    }
}

fn is_desktop_dock_app_pinned(
    dock_cfg: &malus_de_common::config::DockConfig,
    app_cfg: &malus_de_common::config::DockAppConfig,
) -> bool {
    let cmd_trimmed = app_cfg.command.trim();
    dock_cfg.apps.iter().any(|existing| {
        existing.name.eq_ignore_ascii_case(&app_cfg.name)
            || (!cmd_trimmed.is_empty() && existing.command == cmd_trimmed)
    })
}

fn set_desktop_app_pinned_in_dock(
    app_cfg: malus_de_common::config::DockAppConfig,
    pin: bool,
) {
    let ipc_msg = if pin {
        malus_de_common::ipc::IpcMessage::PinAppToDock {
            name: app_cfg.name.clone(),
            command: app_cfg.command.clone(),
            icon: app_cfg.icon.clone(),
            matchers: app_cfg.matchers.clone(),
            insert_at_dock_x: None,
        }
    } else {
        malus_de_common::ipc::IpcMessage::UnpinAppFromDock {
            name: app_cfg.name.clone(),
        }
    };
    if malus_de_common::ipc::send_ipc_message(&ipc_msg).is_err() {
        let mut cfg = malus_de_common::config::DockConfig::load_or_create_default();
        let changed = if pin {
            cfg.pin_app(app_cfg)
        } else {
            cfg.unpin_app(&app_cfg.name)
        };
        if changed {
            let _ = cfg.save();
        }
    }
}

fn confirm_delete_desktop_permanent(path: PathBuf) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let win = gtk4::Window::builder()
        .title(t("wallpaper.delete_perm_title"))
        .modal(true)
        .resizable(false)
        .default_width(360)
        .build();
    let vbox = GtkBox::new(Orientation::Vertical, 12);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(16);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);
    let lbl = Label::builder()
        .label(tf("wallpaper.delete_perm_message", &[("name", &name)]))
        .wrap(true)
        .xalign(0.0)
        .build();
    vbox.append(&lbl);
    let btns = GtkBox::new(Orientation::Horizontal, 8);
    btns.set_halign(Align::End);
    let cancel_btn = Button::with_label(t("wallpaper.cancel"));
    let delete_btn = Button::builder()
        .label(t("wallpaper.delete"))
        .css_classes(["destructive-action"])
        .build();
    btns.append(&cancel_btn);
    btns.append(&delete_btn);
    vbox.append(&btns);
    win.set_child(Some(&vbox));

    let w_cancel = win.downgrade();
    cancel_btn.connect_clicked(move |_| {
        if let Some(w) = w_cancel.upgrade() {
            w.close();
        }
    });
    let w_ok = win.downgrade();
    delete_btn.connect_clicked(move |_| {
        if let Some(w) = w_ok.upgrade() {
            w.close();
        }
        if path.is_dir() {
            let _ = std::fs::remove_dir_all(&path);
        } else {
            let _ = std::fs::remove_file(&path);
        }
    });
    win.present();
}

fn make_desktop_alias(path: &Path) {
    let Some(parent) = path.parent() else {
        return;
    };
    let is_dir = path.is_dir();
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| t("wallpaper.default_item_name").to_string());
    let (stem, ext) = if is_dir {
        (file_name.clone(), String::new())
    } else if let Some((s, e)) = file_name.rsplit_once('.') {
        if s.is_empty() {
            (file_name, String::new())
        } else {
            (s.to_string(), format!(".{}", e))
        }
    } else {
        (file_name, String::new())
    };
    let alias_suffix = t("wallpaper.alias_suffix");
    let mut candidate = parent.join(format!("{} {}{}", stem, alias_suffix, ext));
    let mut idx = 2usize;
    while candidate.symlink_metadata().is_ok() {
        candidate = parent.join(format!("{} {} {}{}", stem, alias_suffix, idx, ext));
        idx += 1;
    }
    let _ = std::os::unix::fs::symlink(path, &candidate);
}

fn compress_desktop_item(path: &Path) {
    let Some(parent) = path.parent() else {
        return;
    };
    let Some(file_name) = path.file_name() else {
        return;
    };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| t("wallpaper.default_archive_stem").to_string());
    let mut archive = parent.join(format!("{}.zip", stem));
    let mut idx = 2usize;
    while archive.exists() {
        archive = parent.join(format!("{} {}.zip", stem, idx));
        idx += 1;
    }
    let parent_dir = parent.to_path_buf();
    let fname = file_name.to_os_string();
    std::thread::spawn(move || {
        let mut safe_rel = std::ffi::OsString::from("./");
        safe_rel.push(&fname);
        let _ = std::process::Command::new("zip")
            .arg("-rq")
            .arg(&archive)
            .arg("--")
            .arg(&safe_rel)
            .current_dir(&parent_dir)
            .status();
    });
}

fn is_desktop_picture_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "avif" | "tif" | "tiff"
            )
        })
}

fn apply_desktop_picture_from_menu(path: &Path) {
    let mut cfg = WallpaperConfig::load();
    cfg.mode = malus_de_common::config::WallpaperMode::Image;
    cfg.image_path = Some(path.to_string_lossy().into_owned());
    let malus_dir = malus_de_common::config::malus_wallpaper_config_dir();
    let _ = std::fs::remove_file(malus_dir.join(".wallpaper-gradient"));
    let _ = cfg.save_in(&malus_dir);
    let _ = malus_de_common::ipc::IpcClient::send_command(
        malus_de_common::ipc::IpcMessage::ReloadWallpaperConfig,
    );
}

fn popdown_desktop_popover_lifo(popover: &Popover) {
    if let Some(subs_ptr) = unsafe {
        popover.data::<Rc<RefCell<Vec<glib::WeakRef<Popover>>>>>("cascading_submenus")
    } {
        let subs = unsafe { subs_ptr.as_ref() }.clone();
        for sub_w in subs.borrow().iter().rev() {
            if let Some(sp) = sub_w.upgrade() {
                if sp.is_visible() {
                    sp.popdown();
                }
            }
        }
    }
    if popover.is_visible() {
        popover.popdown();
    }
}

fn popdown_all_registered_popovers_lifo() {
    let popovers: Vec<Popover> = REGISTERED_POPOVERS.with(|list| {
        let mut l = list.borrow_mut();
        let mut alive = Vec::new();
        l.retain(|w| {
            if let Some(p) = w.upgrade() {
                alive.push(p);
                true
            } else {
                false
            }
        });
        alive
    });
    for pop in popovers.iter().rev() {
        popdown_desktop_popover_lifo(pop);
    }
}

fn popup_desktop_menu_safely(popover: &Popover, pointing_rect: gtk4::gdk::Rectangle) {
    popdown_all_registered_popovers_lifo();
    let pop_w = popover.downgrade();
    glib::timeout_add_local_once(std::time::Duration::from_millis(25), move || {
        if let Some(pop) = pop_w.upgrade() {
            pop.set_pointing_to(Some(&pointing_rect));
            pop.popup();
        }
    });
}

fn attach_desktop_cascading_submenu(
    _parent_overlay: &Overlay,
    parent_popover: &Popover,
    trigger_btn: &Button,
    submenu_content: &GtkBox,
    all_submenus: &Rc<RefCell<Vec<glib::WeakRef<Popover>>>>,
) {
    unsafe {
        parent_popover.set_data("cascading_submenus", all_submenus.clone());
    }
    submenu_content.set_vexpand(false);
    submenu_content.set_valign(Align::Start);

    let sub_pop = Popover::builder()
        .has_arrow(false)
        .autohide(false)
        .position(gtk4::PositionType::Right)
        .css_classes(["desktop-popover-menu"])
        .build();
    sub_pop.set_vexpand(false);
    sub_pop.set_valign(Align::Start);
    sub_pop.set_child(Some(submenu_content));
    // El submenú cuelga del botón que lo abre, dentro del menú principal (como en Branches). Si
    // colgara del escritorio, GTK tomaría la pulsación sobre el submenú como un clic fuera del
    // menú principal (que tiene `autohide`): lo cerraría, y el submenú con él, antes de que el
    // botón recibiera el clic, y la opción elegida no se aplicaría nunca.
    sub_pop.set_parent(trigger_btn);
    register_wallpaper_popover(&sub_pop);

    all_submenus.borrow_mut().push(sub_pop.downgrade());

    let open_sub: Rc<dyn Fn()> = {
        let sub_w = sub_pop.downgrade();
        let btn_w = trigger_btn.downgrade();
        let subs = all_submenus.clone();
        Rc::new(move || {
            let (Some(sp), Some(b)) = (sub_w.upgrade(), btn_w.upgrade()) else {
                return;
            };
            for other_w in subs.borrow().iter() {
                if let Some(other) = other_w.upgrade() {
                    if other != sp && other.is_visible() {
                        other.popdown();
                    }
                }
            }
            if sp.is_visible() {
                return;
            }
            sp.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(
                0,
                0,
                b.width().max(1),
                b.height().max(1),
            )));
            sp.popup();
        })
    };
    {
        let open_sub = open_sub.clone();
        trigger_btn.connect_clicked(move |_| open_sub());
    }
    // Como en macOS, el submenú se abre al pasar el cursor por su fila, sin hacer clic.
    {
        let hover = gtk4::EventControllerMotion::new();
        hover.connect_enter(move |_, _, _| open_sub());
        trigger_btn.add_controller(hover);
    }
    // Y se cierra al pasar por cualquier otra fila del menú principal. Las filas se recorren al
    // mostrar el menú, cuando ya están todas (algunas se añaden después de esta llamada).
    {
        let hooked = Cell::new(false);
        let sub_w = sub_pop.downgrade();
        let btn_w = trigger_btn.downgrade();
        parent_popover.connect_map(move |_| {
            if hooked.replace(true) {
                return;
            }
            let Some(trigger) = btn_w.upgrade() else {
                return;
            };
            let Some(menu) = trigger.parent() else {
                return;
            };
            let mut child = menu.first_child();
            while let Some(row) = child {
                child = row.next_sibling();
                if row == *trigger.upcast_ref::<gtk4::Widget>() {
                    continue;
                }
                let sub_w = sub_w.clone();
                let leave_to_row = gtk4::EventControllerMotion::new();
                leave_to_row.connect_enter(move |_, _, _| {
                    if let Some(sp) = sub_w.upgrade() {
                        if sp.is_visible() {
                            sp.popdown();
                        }
                    }
                });
                row.add_controller(leave_to_row);
            }
        });
    }

    let sub_close = sub_pop.downgrade();
    parent_popover.connect_closed(move |_| {
        if let Some(sp) = sub_close.upgrade() {
            if sp.is_visible() {
                sp.popdown();
            }
        }
    });

    let sub_unroot = sub_pop.downgrade();
    trigger_btn.connect_destroy(move |_| {
        if let Some(sp) = sub_unroot.upgrade() {
            if sp.is_visible() {
                sp.popdown();
            }
            if sp.parent().is_some() {
                sp.unparent();
            }
        }
    });
}

/// Menú contextual reutilizable compartido por todos los iconos del escritorio.
/// Mantiene la misma estructura estilo Finder que el menú contextual de archivos en Branches.
struct DesktopIconContextMenu {
    popover: Popover,
    open_button: Button,
    open_new_tab_button: Button,
    open_with_button: Button,
    open_with_list_box: GtkBox,
    compress_button: Button,
    extract_button: Button,
    qa_terminal_button: Button,
    qa_reveal_button: Button,
    qa_paste_into_button: Button,
    qa_bookmark_button: Button,
    qa_dock_button: Button,
    set_wallpaper_button: Button,
    all_submenus: Rc<RefCell<Vec<glib::WeakRef<Popover>>>>,
    target: Rc<RefCell<Option<(PathBuf, glib::WeakRef<GtkBox>)>>>,
}

impl DesktopIconContextMenu {
    fn new(
        parent_overlay: &Overlay,
        fixed: &Fixed,
        selected_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    ) -> Rc<Self> {
        let popover = Popover::builder()
            .has_arrow(false)
            .autohide(true)
            .position(gtk4::PositionType::Bottom)
            .css_classes(["desktop-popover-menu"])
            .build();
        popover.set_vexpand(false);
        popover.set_valign(Align::Start);

        let all_submenus: Rc<RefCell<Vec<glib::WeakRef<Popover>>>> =
            Rc::new(RefCell::new(Vec::new()));

        let target: Rc<RefCell<Option<(PathBuf, glib::WeakRef<GtkBox>)>>> =
            Rc::new(RefCell::new(None));

        let menu = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .vexpand(false)
            .valign(Align::Start)
            .css_classes(["desktop-context-menu"])
            .build();

        // 1. Abrir
        let open_button = create_menu_button(t("wallpaper.menu_open"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            open_button.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    launch_file(&gio::File::for_path(path));
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        menu.append(&open_button);

        // 1b. Abrir en una pestaña nueva (solo carpetas)
        let open_new_tab_button = create_menu_button(t("wallpaper.menu_open_new_tab"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            open_new_tab_button.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    let mut cmd = std::process::Command::new("malus-de-branches");
                    cmd.arg(path);
                    malus_de_common::config::apply_isolated_environment(&mut cmd);
                    let _ = cmd.spawn();
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        menu.append(&open_new_tab_button);

        // 2. Abrir con > (solo archivos)
        let open_with_button = create_menu_submenu_button(t("wallpaper.menu_open_with"));
        menu.append(&open_with_button);

        let sep_trash_top = GtkBox::new(Orientation::Horizontal, 0);
        sep_trash_top.add_css_class("desktop-context-separator");
        menu.append(&sep_trash_top);

        // 3. Transferir al basurero
        let trash_button = create_menu_icon_button(
            t("wallpaper.menu_move_to_trash"),
            Some("user-trash-symbolic"),
            false,
        );
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            trash_button.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    trash_file(path);
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        menu.append(&trash_button);

        let sep_info = GtkBox::new(Orientation::Horizontal, 0);
        sep_info.add_css_class("desktop-context-separator");
        menu.append(&sep_info);

        // 4. Obtener información (abre la ventana Obtener información de Branches)
        let info_button = create_menu_button(t("wallpaper.menu_get_info"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            info_button.connect_clicked(move |_| {
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    let mut cmd = std::process::Command::new("malus-de-branches");
                    cmd.arg("--info").arg(path);
                    malus_de_common::config::apply_isolated_environment(&mut cmd);
                    if cmd.spawn().is_err() {
                        show_desktop_folder_info_dialog(path);
                    }
                }
            });
        }
        menu.append(&info_button);

        // 5. Renombrar
        let rename_button = create_menu_button(t("wallpaper.menu_rename"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            rename_button.connect_clicked(move |_| {
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
                let maybe_target = target_c.borrow().clone();
                if let Some((path, item_w)) = maybe_target {
                    if let Some(item_box) = item_w.upgrade() {
                        show_rename_dialog(&item_box, path);
                    }
                }
            });
        }
        menu.append(&rename_button);

        // 6. Comprimir “<Nombre>” + Extraer aquí
        let compress_button = create_menu_button(t("wallpaper.menu_compress"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            compress_button.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    compress_desktop_item(path);
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        menu.append(&compress_button);

        let extract_button = create_menu_button(t("wallpaper.menu_extract_here"), false);
        extract_button.set_visible(false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            extract_button.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    extract_desktop_archive(path);
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        menu.append(&extract_button);

        // 7. Duplicar
        let dup_button = create_menu_button(t("wallpaper.menu_duplicate"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            dup_button.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    duplicate_file(path);
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        menu.append(&dup_button);

        // 8. Crear alias
        let alias_button = create_menu_button(t("wallpaper.menu_make_alias"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            alias_button.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    make_desktop_alias(path);
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        menu.append(&alias_button);

        // 9. Vista rápida
        let ql_button = create_menu_button(t("wallpaper.menu_quick_look"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            ql_button.connect_clicked(move |_| {
                if let Some((path, item_w)) = target_c.borrow().as_ref() {
                    let icon = item_w.upgrade().map(|b| b.upcast::<gtk4::Widget>());
                    launch_quick_look(path, icon.as_ref());
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        menu.append(&ql_button);

        // 10. Copiar
        let copy_button = create_menu_button(t("wallpaper.menu_copy"), false);
        {
            let target_c = target.clone();
            let sel_copy = selected_paths.clone();
            let fixed_w = fixed.downgrade();
            let pop_w = popover.downgrade();
            copy_button.connect_clicked(move |_| {
                if let Some((copy_path, _)) = target_c.borrow().as_ref().cloned() {
                    let sel = sel_copy.borrow();
                    let paths = if sel.contains(&copy_path) && !sel.is_empty() {
                        sel.iter().cloned().collect()
                    } else {
                        vec![copy_path]
                    };
                    drop(sel);
                    set_desktop_clipboard(DesktopClipboardAction::Copy, paths);
                    if let Some(f) = fixed_w.upgrade() {
                        sync_desktop_cut_states(&f);
                    }
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        menu.append(&copy_button);

        let sep_share = GtkBox::new(Orientation::Horizontal, 0);
        sep_share.add_css_class("desktop-context-separator");
        menu.append(&sep_share);

        // 11. Compartir...
        let share_button = create_menu_icon_button(
            t("wallpaper.menu_share"),
            Some("emblem-shared-symbolic"),
            false,
        );
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            share_button.connect_clicked(move |_| {
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    let mut cmd = std::process::Command::new("malus-de-branches");
                    cmd.arg("--share").arg(path);
                    malus_de_common::config::apply_isolated_environment(&mut cmd);
                    if cmd.spawn().is_err() {
                        let _ = std::process::Command::new("kdeconnect-handler")
                            .arg(path)
                            .spawn();
                        if let Some(display) = gtk4::gdk::Display::default() {
                            display.clipboard().set_text(&path.to_string_lossy());
                        }
                    }
                }
            });
        }
        menu.append(&share_button);

        let sep_tags = GtkBox::new(Orientation::Horizontal, 0);
        sep_tags.add_css_class("desktop-context-separator");
        menu.append(&sep_tags);

        // 12. 7 círculos de colores de etiquetas + Etiquetas...
        let tag_dots_row = GtkBox::new(Orientation::Horizontal, 6);
        tag_dots_row.add_css_class("desktop-context-tag-row");
        tag_dots_row.set_halign(Align::Start);
        for (tag_id, tag_key, rgb) in DESKTOP_TAG_CATALOG {
            let dot_area = create_desktop_cairo_tag_dot(rgb, 16);
            let dot_btn = Button::builder()
                .child(&dot_area)
                .has_frame(false)
                .valign(Align::Center)
                .tooltip_text(t(tag_key))
                .css_classes(["flat", "desktop-context-tag-btn"])
                .build();
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            let tid = tag_id.to_string();
            dot_btn.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    toggle_desktop_file_tag(path, &tid);
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
            tag_dots_row.append(&dot_btn);
        }
        menu.append(&tag_dots_row);

        let tags_button =
            create_menu_icon_button(t("wallpaper.menu_tags"), Some("tag-symbolic"), false);
        menu.append(&tags_button);

        let sep_qa = GtkBox::new(Orientation::Horizontal, 0);
        sep_qa.add_css_class("desktop-context-separator");
        menu.append(&sep_qa);

        // 13. Menú de acciones rápidas >
        let qa_button = create_menu_icon_button(
            t("wallpaper.menu_quick_actions"),
            Some("emblem-system-symbolic"),
            true,
        );
        menu.append(&qa_button);

        // 14. Establecer como imagen del escritorio
        let set_wallpaper_button =
            create_menu_button(t("wallpaper.menu_set_wallpaper"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            set_wallpaper_button.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    apply_desktop_picture_from_menu(path);
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        menu.append(&set_wallpaper_button);

        // Submenú: Abrir con
        let open_with_list_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .vexpand(false)
            .valign(Align::Start)
            .css_classes(["desktop-context-menu"])
            .build();
        attach_desktop_cascading_submenu(
            parent_overlay,
            &popover,
            &open_with_button,
            &open_with_list_box,
            &all_submenus,
        );

        // Submenú: Etiquetas
        let tags_page = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .vexpand(false)
            .valign(Align::Start)
            .css_classes(["desktop-context-menu"])
            .build();
        for (tag_id, tag_key, rgb) in DESKTOP_TAG_CATALOG {
            let hbox = GtkBox::new(Orientation::Horizontal, 8);
            hbox.append(&create_desktop_cairo_tag_dot(rgb, 12));
            let lbl = Label::builder()
                .label(t(tag_key))
                .halign(Align::Start)
                .xalign(0.0)
                .hexpand(true)
                .build();
            lbl.add_css_class(if is_dark_mode_active() {
                "menu-dark-text"
            } else {
                "menu-light-text"
            });
            hbox.append(&lbl);
            let item_btn = Button::builder().child(&hbox).build();
            item_btn.add_css_class("desktop-context-btn");
            item_btn.set_halign(Align::Fill);
            attach_squircle_menu_hover(&item_btn);
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            let tid = tag_id.to_string();
            item_btn.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    toggle_desktop_file_tag(path, &tid);
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
            tags_page.append(&item_btn);
        }
        let tags_sep2 = GtkBox::new(Orientation::Horizontal, 0);
        tags_sep2.add_css_class("desktop-context-separator");
        tags_page.append(&tags_sep2);
        let clear_tags_btn = create_menu_button(t("wallpaper.menu_clear_tags"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            clear_tags_btn.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    clear_desktop_file_tags(path);
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        tags_page.append(&clear_tags_btn);
        attach_desktop_cascading_submenu(
            parent_overlay,
            &popover,
            &tags_button,
            &tags_page,
            &all_submenus,
        );

        // Submenú: Menú de acciones rápidas (idéntico a Branches)
        let qa_page = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .vexpand(false)
            .valign(Align::Start)
            .css_classes(["desktop-context-menu"])
            .build();

        let qa_terminal_button = create_menu_button(t("wallpaper.menu_open_in_terminal"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            qa_terminal_button.connect_clicked(move |_| {
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    open_desktop_in_terminal(path);
                }
            });
        }
        qa_page.append(&qa_terminal_button);

        let qa_reveal_button = create_menu_button(t("wallpaper.menu_reveal_parent"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            qa_reveal_button.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    let file = gio::File::for_path(path);
                    let parent = file.parent().unwrap_or(file);
                    launch_file(&parent);
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        qa_page.append(&qa_reveal_button);

        let cut_button = create_menu_button(t("wallpaper.menu_cut"), false);
        {
            let target_c = target.clone();
            let sel_cut = selected_paths.clone();
            let fixed_w = fixed.downgrade();
            let pop_w = popover.downgrade();
            cut_button.connect_clicked(move |_| {
                if let Some((cut_path, _)) = target_c.borrow().as_ref().cloned() {
                    let sel = sel_cut.borrow();
                    let paths = if sel.contains(&cut_path) && !sel.is_empty() {
                        sel.iter().cloned().collect()
                    } else {
                        vec![cut_path]
                    };
                    drop(sel);
                    set_desktop_clipboard(DesktopClipboardAction::Cut, paths);
                    if let Some(f) = fixed_w.upgrade() {
                        sync_desktop_cut_states(&f);
                    }
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        qa_page.append(&cut_button);

        let qa_paste_into_button = create_menu_button(t("wallpaper.menu_paste_into_folder"), false);
        qa_paste_into_button.set_visible(false);
        {
            let target_c = target.clone();
            let fixed_w = fixed.downgrade();
            let pop_w = popover.downgrade();
            qa_paste_into_button.connect_clicked(move |_| {
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
                if let Some((paste_dir, _)) = target_c.borrow().as_ref().cloned() {
                    if paste_dir.is_dir() {
                        let f_done = fixed_w.clone();
                        paste_from_desktop_clipboard_async(paste_dir, move |_pasted| {
                            if let Some(f) = f_done.upgrade() {
                                sync_desktop_cut_states(&f);
                            }
                        });
                    }
                }
            });
        }
        qa_page.append(&qa_paste_into_button);

        let copy_path_button = create_menu_button(t("wallpaper.menu_copy_path"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            copy_path_button.connect_clicked(move |_| {
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    if let Some(display) = gtk4::gdk::Display::default() {
                        display.clipboard().set_text(&path.to_string_lossy());
                    }
                }
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
            });
        }
        qa_page.append(&copy_path_button);

        let qa_bookmark_button = create_menu_button(t("wallpaper.menu_add_bookmark"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            qa_bookmark_button.connect_clicked(move |_| {
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    toggle_desktop_bookmark(path);
                }
            });
        }
        qa_page.append(&qa_bookmark_button);

        let qa_dock_button = create_menu_button(t("wallpaper.menu_add_to_dock"), false);
        qa_dock_button.set_visible(false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            qa_dock_button.connect_clicked(move |_| {
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
                if let Some((path, _)) = target_c.borrow().as_ref() {
                    if let Some(app_cfg) = malus_de_common::apps::desktop_file_to_dock_app(path) {
                        let dock_cfg =
                            malus_de_common::config::DockConfig::load_or_create_default();
                        let pinned = is_desktop_dock_app_pinned(&dock_cfg, &app_cfg);
                        set_desktop_app_pinned_in_dock(app_cfg, !pinned);
                    }
                }
            });
        }
        qa_page.append(&qa_dock_button);

        let qa_sep = GtkBox::new(Orientation::Horizontal, 0);
        qa_sep.add_css_class("desktop-context-separator");
        qa_page.append(&qa_sep);

        let qa_delete_perm_button = create_menu_button(t("wallpaper.menu_delete_immediately"), false);
        {
            let target_c = target.clone();
            let pop_w = popover.downgrade();
            qa_delete_perm_button.connect_clicked(move |_| {
                if let Some(pop) = pop_w.upgrade() {
                    popdown_desktop_popover_lifo(&pop);
                }
                if let Some((path, _)) = target_c.borrow().as_ref().cloned() {
                    confirm_delete_desktop_permanent(path);
                }
            });
        }
        qa_page.append(&qa_delete_perm_button);

        attach_desktop_cascading_submenu(
            parent_overlay,
            &popover,
            &qa_button,
            &qa_page,
            &all_submenus,
        );

        popover.set_child(Some(&menu));
        popover.set_parent(parent_overlay);
        register_wallpaper_popover(&popover);

        let pop_unroot = popover.downgrade();
        parent_overlay.connect_unrealize(move |_| {
            if let Some(pop) = pop_unroot.upgrade() {
                pop.popdown();
                if pop.parent().is_some() {
                    pop.unparent();
                }
            }
        });

        Rc::new(Self {
            popover,
            open_button,
            open_new_tab_button,
            open_with_button,
            open_with_list_box,
            compress_button,
            extract_button,
            qa_terminal_button,
            qa_reveal_button,
            qa_paste_into_button,
            qa_bookmark_button,
            qa_dock_button,
            set_wallpaper_button,
            all_submenus,
            target,
        })
    }

    fn populate_open_with_list(&self, path: &Path) {
        while let Some(child) = self.open_with_list_box.first_child() {
            self.open_with_list_box.remove(&child);
        }
        let gfile = gio::File::for_path(path);
        let mime_type = gfile
            .query_info(
                "standard::content-type",
                gio::FileQueryInfoFlags::NONE,
                gio::Cancellable::NONE,
            )
            .ok()
            .and_then(|info| info.content_type())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let apps = gio::AppInfo::all_for_type(&mime_type);
        if apps.is_empty() {
            let none_lbl = Label::builder()
                .label(t("wallpaper.menu_no_compatible_apps"))
                .margin_start(8)
                .margin_end(8)
                .margin_top(4)
                .margin_bottom(4)
                .build();
            none_lbl.add_css_class(if is_dark_mode_active() {
                "menu-dark-text"
            } else {
                "menu-light-text"
            });
            self.open_with_list_box.append(&none_lbl);
        } else {
            for app in apps.into_iter().take(12) {
                let app_btn = create_menu_button(&app.display_name(), false);
                let pop_w = self.popover.downgrade();
                let gf = gfile.clone();
                app_btn.connect_clicked(move |_| {
                    if let Some(pop) = pop_w.upgrade() {
                        popdown_desktop_popover_lifo(&pop);
                    }
                    let _ = app.launch(&[gf.clone()], gio::AppLaunchContext::NONE);
                });
                self.open_with_list_box.append(&app_btn);
            }
        }
    }

    fn show_for(&self, fixed: &Fixed, item_box: &GtkBox, path: &Path, local_x: f64, local_y: f64) {
        *self.target.borrow_mut() = Some((path.to_path_buf(), item_box.downgrade()));
        let is_dir = path.is_dir();
        let desktop_app = if !is_dir {
            malus_de_common::apps::desktop_file_to_dock_app(path)
        } else {
            None
        };
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| t("wallpaper.default_item_name").to_string());
        set_menu_button_label(
            &self.open_button,
            if desktop_app.is_some() {
                t("wallpaper.menu_open_app")
            } else {
                t("wallpaper.menu_open")
            },
        );
        set_menu_button_label(
            &self.compress_button,
            &tf("wallpaper.menu_compress_named", &[("name", &file_name)]),
        );
        self.extract_button
            .set_visible(!is_dir && desktop_is_supported_archive(path));
        self.open_new_tab_button.set_visible(is_dir);
        self.open_with_button.set_visible(!is_dir);
        if !is_dir {
            self.populate_open_with_list(path);
        }
        self.qa_terminal_button
            .set_visible(is_dir || path.extension().and_then(|e| e.to_str()) != Some("desktop"));
        self.qa_reveal_button.set_visible(!is_dir);
        self.qa_paste_into_button
            .set_visible(is_dir && has_desktop_clipboard_files());
        set_menu_button_label(
            &self.qa_bookmark_button,
            if desktop_is_bookmark(path) {
                t("wallpaper.menu_remove_bookmark")
            } else {
                t("wallpaper.menu_add_bookmark")
            },
        );
        if let Some(app_cfg) = desktop_app {
            let dock_cfg = malus_de_common::config::DockConfig::load_or_create_default();
            let pinned = is_desktop_dock_app_pinned(&dock_cfg, &app_cfg);
            set_menu_button_label(
                &self.qa_dock_button,
                if pinned {
                    t("wallpaper.menu_remove_from_dock")
                } else {
                    t("wallpaper.menu_add_to_dock")
                },
            );
            self.qa_dock_button.set_visible(true);
        } else {
            self.qa_dock_button.set_visible(false);
        }
        self.set_wallpaper_button
            .set_visible(!is_dir && is_desktop_picture_file(path));

        for sub_w in self.all_submenus.borrow().iter() {
            if let Some(sp) = sub_w.upgrade() {
                sp.popdown();
            }
        }

        let (ix, iy) = fixed.child_position(item_box);
        let rect = gtk4::gdk::Rectangle::new((ix + local_x) as i32, (iy + local_y) as i32, 1, 1);
        popup_desktop_menu_safely(&self.popover, rect);
    }
}

#[allow(clippy::too_many_arguments)]
/// Icono de un elemento del escritorio: miniatura (imágenes y vídeos, desde la caché o en cuanto
/// se decodifique), carpeta con el tinte del tema o el icono de su tipo.
fn build_desktop_item_image(
    path: &Path,
    icon: Option<&gio::Icon>,
    wants_thumbnail: bool,
    size: i32,
) -> Image {
    let icon_image = Image::new();
    let cached_thumb_applied =
        wants_thumbnail && request_desktop_icon_thumbnail(&icon_image, path, size);
    if !cached_thumb_applied {
        match icon {
            Some(i) => {
                if !(path.is_dir()
                    && malus_de_common::folder_icon::apply_tinted_folder_icon_for_path(
                        &icon_image,
                        path,
                        i,
                        size,
                    ))
                {
                    icon_image.set_from_gicon(i);
                }
            }
            None => icon_image.set_icon_name(Some("text-x-generic")),
        }
    }
    icon_image.set_pixel_size(size);
    icon_image
}

/// Icono de una pila del escritorio, como en macOS: hasta tres de sus elementos (miniaturas,
/// iconos o carpetas) apilados, los de atrás un poco desplazados y girados.
fn build_desktop_stack_preview(items: &[DesktopItemData], icon_size: i32) -> gtk4::Widget {
    let stack = Fixed::new();
    stack.set_size_request(icon_size, icon_size);
    stack.set_overflow(gtk4::Overflow::Visible);
    stack.set_can_target(false);
    let card = (f64::from(icon_size) * 0.80).round() as i32;
    let size = f64::from(icon_size) as f32;
    let half = card as f32 / 2.0;
    let base = (icon_size - card) as f32 / 2.0;
    // De atrás hacia delante: desplazamiento (fracción del icono) y giro en grados.
    const POSES: [(f32, f32, f32); 3] = [(-0.09, -0.05, -9.0), (0.08, -0.03, 7.0), (0.0, 0.04, 0.0)];
    let n = items.len().min(POSES.len());
    let poses = &POSES[POSES.len() - n..];
    for (item, (dx, dy, deg)) in items[..n].iter().rev().zip(poses) {
        let wants_thumb = item
            .content_type
            .as_deref()
            .is_some_and(|ct| ct.starts_with("image/"))
            || (!item.path.is_dir()
                && malus_de_common::video_thumb::is_video_file(
                    &item.path,
                    item.content_type.as_deref(),
                ));
        let img = build_desktop_item_image(&item.path, item.icon.as_ref(), wants_thumb, card);
        img.set_size_request(card, card);
        img.add_css_class("desktop-stack-card");
        let transform = gtk4::gsk::Transform::new()
            .translate(&gtk4::graphene::Point::new(
                base + dx * size + half,
                base + dy * size + half,
            ))
            .rotate(*deg)
            .translate(&gtk4::graphene::Point::new(-half, -half));
        stack.put(&img, 0.0, 0.0);
        stack.set_child_transform(&img, Some(&transform));
    }
    stack.upcast()
}

/// Duración de la animación al apilar, desapilar, abrir o cerrar pilas del escritorio.
const DESKTOP_RESTACK_ANIM_MS: f64 = 320.0;

thread_local! {
    static DESKTOP_RESTACK_GEN: Cell<u64> = const { Cell::new(0) };
}

/// Clave estable de un icono del escritorio entre dos refrescos: la pila (por categoría) o la
/// ruta del elemento.
fn desktop_morph_key(w: &gtk4::Widget) -> Option<String> {
    if let Some(cat) = desktop_stack_category(w) {
        return Some(format!("stack:{cat:?}"));
    }
    w.property::<Option<String>>("tooltip-text")
        .map(|p| format!("item:{p}"))
}

fn desktop_stack_category(w: &gtk4::Widget) -> Option<StackCategory> {
    unsafe { w.data::<StackCategory>("desktop_stack_cat").map(|p| *p.as_ref()) }
}

fn desktop_item_category(w: &gtk4::Widget) -> Option<StackCategory> {
    unsafe { w.data::<StackCategory>("desktop_item_cat").map(|p| *p.as_ref()) }
}

fn desktop_widget_pos(fixed: &Fixed, w: &gtk4::Widget) -> (f64, f64) {
    fixed
        .child_transform(w)
        .map(|t| t.to_translate())
        .map(|(x, y)| (f64::from(x), f64::from(y)))
        .unwrap_or_else(|| fixed.child_position(w))
}

/// Ejecuta `refresh` (que reconstruye los iconos de `fixed`) y anima el paso del estado anterior
/// al nuevo, como las pilas de macOS:
/// - Los iconos que siguen se deslizan desde su sitio anterior.
/// - Los que aparecen salen de su pila (al abrirla o al desactivar las pilas) o se funden.
/// - Los que desaparecen vuelan hacia su pila (al cerrarla o al activar las pilas) mientras se
///   desvanecen, con una copia estática de su aspecto (`WidgetPaintable::current_image`).
fn refresh_desktop_icons_morph(fixed: &Fixed, refresh: impl FnOnce()) {
    // Una animación anterior a medias: fuera sus copias, y los iconos se toman donde estén.
    let mut child = fixed.first_child();
    while let Some(w) = child {
        child = w.next_sibling();
        if w.has_css_class("desktop-restack-ghost") {
            fixed.remove(&w);
        }
    }
    let anim_gen = DESKTOP_RESTACK_GEN.with(|g| {
        let next = g.get().wrapping_add(1);
        g.set(next);
        next
    });

    struct OldIcon {
        key: String,
        pos: (f64, f64),
        cat: Option<StackCategory>,
        size: (i32, i32),
        image: Option<gtk4::gdk::Paintable>,
    }
    let mut old_icons = Vec::new();
    let mut old_stack_pos: HashMap<StackCategory, (f64, f64)> = HashMap::new();
    let mut child = fixed.first_child();
    while let Some(w) = child {
        child = w.next_sibling();
        if w.has_css_class("desktop-rubberband") || !w.is_visible() {
            continue;
        }
        let Some(key) = desktop_morph_key(&w) else {
            continue;
        };
        let pos = desktop_widget_pos(fixed, &w);
        if let Some(cat) = desktop_stack_category(&w) {
            old_stack_pos.insert(cat, pos);
        }
        let image = w
            .is_mapped()
            .then(|| gtk4::WidgetPaintable::new(Some(&w)).current_image());
        old_icons.push(OldIcon {
            key,
            pos,
            cat: desktop_item_category(&w),
            size: (w.width(), w.height()),
            image,
        });
    }

    refresh();

    if fixed.root().is_none() || !fixed.is_mapped() {
        return;
    }

    // (widget, desde, hasta, opacidad inicial, opacidad final, quitar al terminar)
    let mut moves: Vec<(gtk4::Widget, (f64, f64), (f64, f64), f64, f64, bool)> = Vec::new();
    let mut new_keys: HashSet<String> = HashSet::new();
    let mut new_stack_pos: HashMap<StackCategory, (f64, f64)> = HashMap::new();
    let old_pos: HashMap<&str, (f64, f64)> =
        old_icons.iter().map(|o| (o.key.as_str(), o.pos)).collect();
    let mut child = fixed.first_child();
    while let Some(w) = child {
        child = w.next_sibling();
        if w.has_css_class("desktop-rubberband") {
            continue;
        }
        let Some(key) = desktop_morph_key(&w) else {
            continue;
        };
        let to = desktop_widget_pos(fixed, &w);
        if let Some(cat) = desktop_stack_category(&w) {
            new_stack_pos.insert(cat, to);
        }
        if let Some(&from) = old_pos.get(key.as_str()) {
            if (from.0 - to.0).abs() > 0.5 || (from.1 - to.1).abs() > 0.5 {
                fixed.move_(&w, from.0, from.1);
                moves.push((w.clone(), from, to, 1.0, 1.0, false));
            }
        } else {
            let from = desktop_item_category(&w)
                .and_then(|cat| old_stack_pos.get(&cat).copied())
                .unwrap_or(to);
            fixed.move_(&w, from.0, from.1);
            w.set_opacity(0.0);
            moves.push((w.clone(), from, to, 0.0, 1.0, false));
        }
        new_keys.insert(key);
    }
    for old in old_icons {
        if new_keys.contains(&old.key) {
            continue;
        }
        let Some(image) = old.image else {
            continue;
        };
        let to = old
            .cat
            .and_then(|cat| new_stack_pos.get(&cat).copied())
            .unwrap_or(old.pos);
        let ghost = Picture::for_paintable(&image);
        ghost.set_can_target(false);
        ghost.set_size_request(old.size.0.max(1), old.size.1.max(1));
        ghost.add_css_class("desktop-restack-ghost");
        fixed.put(&ghost, old.pos.0, old.pos.1);
        moves.push((ghost.upcast(), old.pos, to, 1.0, 0.0, true));
    }
    if moves.is_empty() {
        return;
    }

    let fixed_tick = fixed.clone();
    let start: Rc<Cell<Option<std::time::Instant>>> = Rc::new(Cell::new(None));
    fixed.add_tick_callback(move |_, _| {
        let finish = |moves: &[(gtk4::Widget, (f64, f64), (f64, f64), f64, f64, bool)]| {
            for (w, _, to, _, op_to, remove) in moves {
                if w.parent().as_ref() != Some(fixed_tick.upcast_ref()) {
                    continue;
                }
                if *remove {
                    fixed_tick.remove(w);
                } else {
                    fixed_tick.move_(w, to.0, to.1);
                    w.set_opacity(*op_to);
                }
            }
        };
        if DESKTOP_RESTACK_GEN.with(|g| g.get()) != anim_gen {
            return glib::ControlFlow::Break;
        }
        let now = std::time::Instant::now();
        let t0 = *start.get().get_or_insert(now);
        start.set(Some(t0));
        let t = (now.duration_since(t0).as_secs_f64() * 1000.0 / DESKTOP_RESTACK_ANIM_MS)
            .clamp(0.0, 1.0);
        if t >= 1.0 {
            finish(&moves);
            return glib::ControlFlow::Break;
        }
        let e = ease_out_cubic(t);
        for (w, from, to, op_from, op_to, _) in &moves {
            if w.parent().as_ref() != Some(fixed_tick.upcast_ref()) {
                continue;
            }
            fixed_tick.move_(w, from.0 + (to.0 - from.0) * e, from.1 + (to.1 - from.1) * e);
            w.set_opacity(op_from + (op_to - op_from) * e);
        }
        glib::ControlFlow::Continue
    });
}

fn render_single_icon(
    fixed: &Fixed,
    index: usize,
    rows: usize,
    item: DesktopItemData,
    metrics: &IconLayoutMetrics,
    config: &DesktopIconsConfig,
    desktop_size: (i32, i32),
    positions: &mut HashMap<PathBuf, (f64, f64)>,
    icon_positions: &Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    internal_drag_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    active_icon_drag: &Rc<RefCell<Option<(PathBuf, (f64, f64), (f64, f64))>>>,
    selected_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    focused_path: &Rc<RefCell<Option<PathBuf>>>,
    recently_dropped_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    icon_context_menu: &Rc<DesktopIconContextMenu>,
    top_margin: f64,
) {
    let path = item.path;
    let file = gio::File::for_path(&path);
    let display_name = item.display_name;
    let icon = item.icon;
    let content_type = item.content_type;

    let is_image = content_type
        .as_deref()
        .is_some_and(|ct| ct.starts_with("image/"));
    let is_video = !path.is_dir()
        && malus_de_common::video_thumb::is_video_file(&path, content_type.as_deref());

    let icon_image =
        build_desktop_item_image(&path, icon.as_ref(), is_image || is_video, metrics.icon_size);
    let item_category = item.category;

    let label = Label::builder()
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .lines(2)
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .max_width_chars(14)
        .justify(gtk4::Justification::Center)
        .halign(Align::Center)
        .xalign(0.5)
        .css_classes(["desktop-icon-label"])
        .build();
    label.set_widget_name(&display_name);

    let item_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .halign(Align::Center)
        .width_request(metrics.box_width)
        .height_request(metrics.box_height)
        .focusable(true)
        .css_classes(["desktop-icon"])
        .tooltip_text(path.to_string_lossy())
        .build();

    let icon_visual: gtk4::Widget = if is_video {
        icon_image.set_size_request(metrics.icon_size, metrics.icon_size);
        icon_image.set_halign(Align::Center);
        icon_image.set_valign(Align::Center);
        malus_de_common::video_thumb::wrap_video_thumbnail_with_play_button(
            &icon_image,
            &path,
            metrics.icon_size,
            true,
        )
        .upcast()
    } else {
        icon_image.upcast()
    };
    malus_de_common::icon_selection::populate_icon_with_macos_selection(
        &item_box,
        &icon_visual,
        metrics.icon_size,
        &label,
        None,
        malus_de_common::icon_selection::IconSelectionTheme::DesktopWallpaper,
    );

    unsafe {
        item_box.set_data("desktop_item_path", path.clone());
        item_box.set_data("desktop_item_cat", item_category);
    }
    if path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
    {
        item_box.add_css_class("desktop-hidden-item");
    }
    if is_desktop_path_cut(&path) {
        item_box.add_css_class("desktop-cut-item");
    }

    let is_selected = selected_paths.borrow().contains(&path);
    set_desktop_icon_selected(&item_box, is_selected);

    let (x, mut y) = *positions.entry(path.clone()).or_insert_with(|| {
        calculate_grid_position(
            index,
            rows,
            metrics,
            config.align_left,
            desktop_size,
            top_margin,
        )
    });
    if y < top_margin {
        y = top_margin;
        positions.insert(path.clone(), (x, y));
    }
    fixed.put(&item_box, x, y);
    let _ = recently_dropped_paths.borrow_mut().remove(&path);

    // Arrastrar archivo/carpeta (Drag & Drop Wayland con icono mapeado al punto exacto de clic estilo macOS)
    let stored_click = Rc::new(Cell::new((
        f64::from(metrics.box_width) / 2.0,
        f64::from(metrics.box_height) / 2.0,
    )));
    let drag_source = gtk4::DragSource::new();
    drag_source.set_actions(gtk4::gdk::DragAction::MOVE | gtk4::gdk::DragAction::COPY);

    // Clic con botón 1 (Selección simple / doble clic para abrir)
    let click = GestureClick::new();
    click.set_button(1);
    let open_file = file.clone();
    let path_click = path.clone();
    let sel_paths_click = selected_paths.clone();
    let foc_path_click = focused_path.clone();
    let drag_fixed_press = fixed.downgrade();
    let drag_item_press = item_box.downgrade();

    click.connect_pressed(move |gesture, presses, _click_x, _click_y| {
        if presses == 2 {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            launch_file(&open_file);
            return;
        }
        let Some(item_w) = drag_item_press.upgrade() else {
            return;
        };

        let is_ctrl = gesture
            .current_event_state()
            .contains(gtk4::gdk::ModifierType::CONTROL_MASK);

        let mut sel = sel_paths_click.borrow_mut();
        if is_ctrl {
            if sel.contains(&path_click) {
                sel.remove(&path_click);
                set_desktop_icon_selected(&item_w, false);
            } else {
                sel.insert(path_click.clone());
                set_desktop_icon_selected(&item_w, true);
            }
        } else if !sel.contains(&path_click) {
            // Deseleccionar hermanos si este elemento no estaba seleccionado
            if let Some(fixed_w) = drag_fixed_press.upgrade() {
                let mut sibling = fixed_w.first_child();
                while let Some(child) = sibling {
                    sibling = child.next_sibling();
                    set_desktop_icon_selected(&child, false);
                }
            }
            sel.clear();
            sel.insert(path_click.clone());
            set_desktop_icon_selected(&item_w, true);
        }
        *foc_path_click.borrow_mut() = Some(path_click.clone());
        item_w.grab_focus();
    });
    item_box.add_controller(click);

    // Menú contextual de archivo compartido (sin asignar Popover por cada icono)
    let context_click = GestureClick::new();
    context_click.set_button(3);
    {
        let menu_c = icon_context_menu.clone();
        let fixed_w = fixed.downgrade();
        let item_w = item_box.downgrade();
        let path_ctx = path.clone();
        let sel_ctx = selected_paths.clone();
        let foc_ctx = focused_path.clone();
        context_click.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            let (Some(fixed_ref), Some(item_ref)) = (fixed_w.upgrade(), item_w.upgrade()) else {
                return;
            };
            {
                let mut sel = sel_ctx.borrow_mut();
                if !sel.contains(&path_ctx) {
                    let mut sibling = fixed_ref.first_child();
                    while let Some(child) = sibling {
                        sibling = child.next_sibling();
                        set_desktop_icon_selected(&child, false);
                    }
                    sel.clear();
                    sel.insert(path_ctx.clone());
                    set_desktop_icon_selected(&item_ref, true);
                }
            }
            *foc_ctx.borrow_mut() = Some(path_ctx.clone());
            menu_c.show_for(&fixed_ref, &item_ref, &path_ctx, x, y);
        });
    }
    item_box.add_controller(context_click);

    let path_drag = path.clone();
    let sel_drag = selected_paths.clone();
    let pos_drag = icon_positions.clone();
    let fixed_prep = fixed.downgrade();
    let item_box_prep = item_box.downgrade();
    let stored_click_prep = stored_click.clone();
    drag_source.connect_prepare(move |source, click_x, click_y| {
        let (Some(fixed_ref), Some(item_ref)) = (fixed_prep.upgrade(), item_box_prep.upgrade())
        else {
            return None;
        };
        let rounded_click = (click_x.round(), click_y.round());
        stored_click_prep.set(rounded_click);
        set_desktop_icon_selected(&item_ref, true);

        let sel = sel_drag.borrow();
        let pos_map = pos_drag.borrow();
        let (p0x, p0y) = pos_map
            .get(&path_drag)
            .copied()
            .unwrap_or_else(|| fixed_ref.child_position(&item_ref));
        let cursor_desktop_x = p0x + rounded_click.0;
        let cursor_desktop_y = p0y + rounded_click.1;

        let files: Vec<gio::File> = if sel.contains(&path_drag) && sel.len() > 1 {
            let ordered_paths: Vec<PathBuf> = std::iter::once(path_drag.clone())
                .chain(sel.iter().filter(|p| *p != &path_drag).cloned())
                .collect();
            let anchors: Vec<(PathBuf, (f64, f64))> = ordered_paths
                .iter()
                .map(|p| {
                    let (ix, iy) = pos_map.get(p).copied().unwrap_or((p0x, p0y));
                    (p.clone(), (cursor_desktop_x - ix, cursor_desktop_y - iy))
                })
                .collect();
            malus_de_common::write_drag_anchors(&anchors);

            let mut drag_widgets = Vec::new();
            let mut sibling = fixed_ref.first_child();
            while let Some(child) = sibling {
                sibling = child.next_sibling();
                if let Some(p) = widget_desktop_path(&child) {
                    if sel.contains(&p) {
                        let pos = pos_map
                            .get(&p)
                            .copied()
                            .unwrap_or_else(|| fixed_ref.child_position(&child));
                        drag_widgets.push((child, pos));
                    }
                }
            }
            if let Some((multi_paintable, hot_x, hot_y)) = build_multi_desktop_drag_paintable(
                &drag_widgets,
                cursor_desktop_x,
                cursor_desktop_y,
            ) {
                source.set_icon(Some(&multi_paintable), hot_x, hot_y);
            } else {
                let paintable = gtk4::WidgetPaintable::new(Some(&item_ref));
                source.set_icon(
                    Some(&paintable),
                    rounded_click.0 as i32,
                    rounded_click.1 as i32,
                );
            }

            ordered_paths
                .iter()
                .map(|p| gio::File::for_path(p))
                .collect()
        } else {
            let paintable = build_single_desktop_drag_paintable(&item_ref);
            source.set_icon(
                Some(&paintable),
                rounded_click.0 as i32,
                rounded_click.1 as i32,
            );
            malus_de_common::write_drag_anchor(&path_drag, rounded_click.0, rounded_click.1);
            vec![gio::File::for_path(&path_drag)]
        };
        let file_list = gtk4::gdk::FileList::from_array(&files);
        Some(gtk4::gdk::ContentProvider::for_value(&file_list.to_value()))
    });

    let item_box_drag = item_box.downgrade();
    let fixed_drag = fixed.downgrade();
    let path_drag_begin = path.clone();
    let sel_drag_begin = selected_paths.clone();
    let act_drag_begin = active_icon_drag.clone();
    let stored_click_begin = stored_click.clone();
    drag_source.connect_drag_begin(move |_source, _drag| {
        let (click_x, click_y) = stored_click_begin.get();
        let sel = sel_drag_begin.borrow();
        if sel.contains(&path_drag_begin) && sel.len() > 1 {
            if let Some(fixed_ref) = fixed_drag.upgrade() {
                let mut sibling = fixed_ref.first_child();
                while let Some(child) = sibling {
                    sibling = child.next_sibling();
                    if let Some(p) = widget_desktop_path(&child) {
                        if sel.contains(&p) {
                            child.queue_draw();
                            child.add_css_class("desktop-icon-dragging");
                            fixed_ref.move_(&child, -5000.0, -5000.0);
                        }
                    }
                }
                fixed_ref.queue_draw();
            }
        } else if let Some(item_ref) = item_box_drag.upgrade() {
            item_ref.queue_draw();
            item_ref.add_css_class("desktop-icon-dragging");
            if let Some(fixed_ref) = fixed_drag.upgrade() {
                fixed_ref.move_(&item_ref, -5000.0, -5000.0);
                fixed_ref.queue_draw();
            }
        }
        *act_drag_begin.borrow_mut() =
            Some((path_drag_begin.clone(), (0.0, 0.0), (click_x, click_y)));
    });

    let fixed_drag_end = fixed.downgrade();
    let act_drag_end = active_icon_drag.clone();
    let icon_pos_drag_end = icon_positions.clone();
    let sel_drag_end = selected_paths.clone();
    let internal_drag_end = internal_drag_paths.clone();
    let orig_pos = (x, y);
    drag_source.connect_drag_end(move |_, drag, _| {
        *act_drag_end.borrow_mut() = None;
        let Some(fixed_ref) = fixed_drag_end.upgrade() else {
            return;
        };
        let is_move = drag.selected_action().contains(gtk4::gdk::DragAction::MOVE);
        let mut removed_moved_out = false;
        let mut sibling = fixed_ref.first_child();
        while let Some(child) = sibling {
            sibling = child.next_sibling();
            let (cx, cy) = fixed_ref.child_position(&child);
            let is_dragging = child.has_css_class("desktop-icon-dragging") || cx < 0.0 || cy < 0.0;
            if is_dragging {
                if let Some(p) = widget_desktop_path(&child) {
                    if p.symlink_metadata().is_err() {
                        fixed_ref.remove(&child);
                        icon_pos_drag_end.borrow_mut().remove(&p);
                        sel_drag_end.borrow_mut().remove(&p);
                        removed_moved_out = true;
                        continue;
                    }
                    // Soltado en la rejilla de otra pantalla: ya es suyo.
                    if !grid_owns_desktop_path(&icon_pos_drag_end, &p) {
                        fixed_ref.remove(&child);
                        sel_drag_end.borrow_mut().remove(&p);
                        internal_drag_end.borrow_mut().remove(&p);
                        continue;
                    }
                    let is_internal = internal_drag_end.borrow_mut().remove(&p);
                    if !is_move || is_internal {
                        let target_pos = icon_pos_drag_end
                            .borrow()
                            .get(&p)
                            .cloned()
                            .unwrap_or(orig_pos);
                        if cx < 0.0 || cy < 0.0 {
                            fixed_ref.move_(&child, target_pos.0, target_pos.1);
                        }
                        child.remove_css_class("desktop-icon-dragging");
                    }
                }
            }
        }
        internal_drag_end.borrow_mut().clear();
        if removed_moved_out {
            save_icon_positions(&icon_pos_drag_end.borrow());
        } else if is_move {
            let fixed_check = fixed_drag_end.clone();
            let pos_check = icon_pos_drag_end.clone();
            let sel_check = sel_drag_end.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
                let Some(fixed_ref) = fixed_check.upgrade() else {
                    return;
                };
                let mut changed = false;
                let mut child_opt = fixed_ref.first_child();
                while let Some(child) = child_opt {
                    child_opt = child.next_sibling();
                    if let Some(p) = widget_desktop_path(&child) {
                        if p.symlink_metadata().is_err() {
                            fixed_ref.remove(&child);
                            pos_check.borrow_mut().remove(&p);
                            sel_check.borrow_mut().remove(&p);
                            changed = true;
                        } else {
                            let (cx, cy) = fixed_ref.child_position(&child);
                            if cx < 0.0 || cy < 0.0 {
                                let target_pos =
                                    pos_check.borrow().get(&p).cloned().unwrap_or(orig_pos);
                                fixed_ref.move_(&child, target_pos.0, target_pos.1);
                            }
                            child.remove_css_class("desktop-icon-dragging");
                        }
                    }
                }
                if changed {
                    save_icon_positions(&pos_check.borrow());
                }
            });
        }
    });

    item_box.add_controller(drag_source);

    // Si es carpeta, permitir soltar archivos encima con resaltado azul acrílico estilo Finder
    if path.is_dir() {
        let folder_drop = gtk4::DropTarget::new(
            gtk4::gdk::FileList::static_type(),
            gtk4::gdk::DragAction::MOVE | gtk4::gdk::DragAction::COPY,
        );
        let item_box_hover = item_box.downgrade();
        folder_drop.connect_enter(move |_, _, _| {
            if let Some(w) = item_box_hover.upgrade() {
                w.add_css_class("folder-drop-hover");
            }
            gtk4::gdk::DragAction::MOVE
        });

        let item_box_leave = item_box.downgrade();
        folder_drop.connect_leave(move |_| {
            if let Some(w) = item_box_leave.upgrade() {
                w.remove_css_class("folder-drop-hover");
            }
        });

        let item_box_drop = item_box.downgrade();
        let target_dir = path.clone();
        let pos_map_drop = icon_positions.clone();
        folder_drop.connect_drop(move |_, value, _, _| {
            if let Some(w) = item_box_drop.upgrade() {
                w.remove_css_class("folder-drop-hover");
            }
            if let Ok(file_list) = value.get::<gtk4::gdk::FileList>() {
                let mut moved_any = false;
                for src_file in file_list.files() {
                    if let Some(src_path) = src_file.path() {
                        if let Some(fname) = src_path.file_name() {
                            let dest_path = target_dir.join(fname);
                            if dest_path != src_path {
                                let dest_file = gio::File::for_path(&dest_path);
                                if src_file
                                    .move_(
                                        &dest_file,
                                        gio::FileCopyFlags::NONE,
                                        gio::Cancellable::NONE,
                                        None,
                                    )
                                    .is_ok()
                                {
                                    pos_map_drop.borrow_mut().remove(&src_path);
                                    moved_any = true;
                                }
                            }
                        }
                    }
                }
                if moved_any {
                    save_icon_positions(&pos_map_drop.borrow());
                    return true;
                }
            }
            false
        });
        item_box.add_controller(folder_drop);
    }
}

#[derive(Clone, Debug)]
enum DesktopDragMode {
    None,
    Rubberband {
        start: (f64, f64),
    },
    #[allow(dead_code)]
    Icon {
        clicked_path: PathBuf,
        start_positions: HashMap<PathBuf, (f64, f64)>,
        had_multiple_selected: bool,
    },
}

type DesktopShortcutHandler = Rc<RefCell<Option<Rc<dyn Fn(String, f64, f64)>>>>;

fn resolve_physical_target_size(
    connector: Option<&str>,
    description: Option<&str>,
    model: Option<&str>,
    geo_x: i32,
    geo_y: i32,
    geo_w: i32,
    geo_h: i32,
    int_scale: i32,
    displays_cfg: &DisplaysConfig,
) -> (i32, i32) {
    if let Some(out) = displays_cfg
        .outputs
        .iter()
        .find(|o| o.matches_monitor_identity(connector, description, model, geo_x, geo_y))
    {
        if out.width > 0 && out.height > 0 {
            return (out.width as i32, out.height as i32);
        }
    }
    let scale = int_scale.max(1);
    (geo_w.max(1) * scale, geo_h.max(1) * scale)
}

fn monitor_target_sizes(
    monitor: Option<&gtk4::gdk::Monitor>,
    displays_cfg: &DisplaysConfig,
) -> ((i32, i32), (i32, i32)) {
    let phys = monitor
        .map(|m| {
            let geometry = m.geometry();
            let connector = m.connector().map(|s| s.to_string());
            let description = m.description().map(|s| s.to_string());
            let model = m.model().map(|s| s.to_string());
            resolve_physical_target_size(
                connector.as_deref(),
                description.as_deref(),
                model.as_deref(),
                geometry.x(),
                geometry.y(),
                geometry.width(),
                geometry.height(),
                m.scale_factor(),
                displays_cfg,
            )
        })
        .unwrap_or((1920, 1080));
    let desktop = monitor
        .map(|m| {
            let geometry = m.geometry();
            (geometry.width().max(320), geometry.height().max(240))
        })
        .unwrap_or((1920, 1080));
    (phys, desktop)
}

fn create_desktop_icons_layer_window(
    application: &Application,
    monitor: Option<&gtk4::gdk::Monitor>,
) -> ApplicationWindow {
    let icons_win = ApplicationWindow::builder()
        .application(application)
        .title(t("wallpaper.window_title_icons"))
        .decorated(false)
        .css_classes(["malus-desktop-icons-window"])
        .build();
    icons_win.connect_close_request(|_| glib::Propagation::Stop);
    icons_win.init_layer_shell();
    if let Some(mon) = monitor {
        icons_win.set_monitor(mon);
        disconnect_layer_shell_monitor_invalidate(mon);
    }
    icons_win.set_layer(Layer::Bottom);
    icons_win.set_namespace("malus-desktop-icons");
    icons_win.set_anchor(Edge::Top, true);
    icons_win.set_anchor(Edge::Bottom, true);
    icons_win.set_anchor(Edge::Left, true);
    icons_win.set_anchor(Edge::Right, true);
    icons_win.set_exclusive_zone(-1);
    icons_win.set_keyboard_mode(KeyboardMode::OnDemand);
    icons_win
}

#[allow(clippy::too_many_arguments)]
fn create_wallpaper_window(
    application: &Application,
    monitor: Option<&gtk4::gdk::Monitor>,
    displays_cfg: &DisplaysConfig,
    cli_image: &Option<PathBuf>,
    desktop_dir: Option<&Path>,
    desktop_monitors: &Rc<RefCell<Vec<gio::FileMonitor>>>,
    icon_positions: &Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    internal_drag_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    active_icon_drag: &Rc<RefCell<Option<(PathBuf, (f64, f64), (f64, f64))>>>,
    shortcut_handler: &DesktopShortcutHandler,
    is_primary: bool,
) -> WallpaperWindowSlot {
    let layer_shell_supported = gtk4_layer_shell::is_supported();
    // Cada pantalla tiene su rejilla de iconos en su propia capa.
    let use_separate_icons_layer = layer_shell_supported && desktop_dir.is_some();
    let grid_positions = grid_icon_positions_for(monitor, is_primary, icon_positions);

    let window = ApplicationWindow::builder()
        .application(application)
        .title(t("wallpaper.window_title_wallpaper"))
        .decorated(false)
        .css_classes(["malus-wallpaper-window"])
        .build();
    window.connect_close_request(|_| glib::Propagation::Stop);

    if layer_shell_supported {
        info!("Anclando Fondo de Pantalla en capa Background a pantalla completa...");
        window.init_layer_shell();
        if let Some(mon) = monitor {
            window.set_monitor(mon);
            disconnect_layer_shell_monitor_invalidate(mon);
        }
        window.set_layer(Layer::Background);
        window.set_namespace("malus-wallpaper");
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Right, true);
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(if use_separate_icons_layer {
            KeyboardMode::None
        } else {
            KeyboardMode::OnDemand
        });
    } else {
        window.maximize();
    }

    let root_overlay = Overlay::new();
    let ((target_phys_w, target_phys_h), (desktop_w, desktop_h)) =
        monitor_target_sizes(monitor, displays_cfg);

    let picture = Picture::new();
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    picture.set_halign(Align::Fill);
    picture.set_valign(Align::Fill);
    apply_wallpaper_to_picture(&picture, &window, cli_image, target_phys_w, target_phys_h);
    root_overlay.set_child(Some(&picture));

    let icons_window = if use_separate_icons_layer {
        info!("Anclando Iconos del Escritorio en capa Bottom transparente dedicada...");
        Some(create_desktop_icons_layer_window(application, monitor))
    } else {
        None
    };

    let host_window = icons_window.as_ref().unwrap_or(&window);
    let (role_host, key_controller) = populate_wallpaper_role(
        host_window,
        desktop_dir,
        (desktop_w, desktop_h),
        desktop_monitors,
        &grid_positions,
        internal_drag_paths,
        active_icon_drag,
        shortcut_handler,
        is_primary,
    );

    if let Some(ref icons_win) = icons_window {
        icons_win.set_child(Some(&role_host));
    } else {
        root_overlay.add_overlay(&role_host);
    }

    window.set_child(Some(&root_overlay));
    window.present();
    if let Some(ref icons_win) = icons_window {
        icons_win.present();
    }
    WallpaperWindowSlot {
        monitor: monitor.cloned(),
        window,
        icons_window,
        root_overlay,
        picture,
        role_host: Some(role_host),
        key_controller,
        phys_w: target_phys_w,
        phys_h: target_phys_h,
        desktop_w,
        desktop_h,
        is_primary,
        top_margin: grid_top_margin(is_primary),
    }
}

const DESKTOP_TYPEAHEAD_TIMEOUT_MS: u64 = 850;

fn normalize_desktop_typeahead_str(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            other => other,
        })
        .collect()
}

struct DesktopTypeAhead {
    buffer: String,
    last_key_at: Option<std::time::Instant>,
}

impl DesktopTypeAhead {
    fn new() -> Self {
        Self {
            buffer: String::new(),
            last_key_at: None,
        }
    }

    fn clear(&mut self) {
        self.buffer.clear();
        self.last_key_at = None;
    }

    fn is_active(&self) -> bool {
        !self.buffer.is_empty()
            && self.last_key_at.is_some_and(|t| {
                t.elapsed() <= std::time::Duration::from_millis(DESKTOP_TYPEAHEAD_TIMEOUT_MS)
            })
    }

    fn step(
        &mut self,
        ch: char,
        candidates: &[String],
        current_name: Option<&str>,
    ) -> Option<usize> {
        if candidates.is_empty() {
            return None;
        }
        let now = std::time::Instant::now();
        if self.last_key_at.is_none_or(|t| {
            now.duration_since(t) > std::time::Duration::from_millis(DESKTOP_TYPEAHEAD_TIMEOUT_MS)
        }) {
            self.buffer.clear();
        }
        self.last_key_at = Some(now);

        let norm_ch = normalize_desktop_typeahead_str(&ch.to_string());
        if norm_ch.is_empty() {
            return None;
        }
        self.buffer.push_str(&norm_ch);

        let normalized: Vec<String> = candidates
            .iter()
            .map(|c| normalize_desktop_typeahead_str(c))
            .collect();

        if let Some(idx) = normalized.iter().position(|n| n.starts_with(&self.buffer)) {
            return Some(idx);
        }

        let single_char = norm_ch.chars().next()?;
        if self.buffer.chars().count() >= 2 && self.buffer.chars().all(|c| c == single_char) {
            self.buffer = norm_ch.clone();
            let start = current_name
                .and_then(|cur| candidates.iter().position(|c| c == cur))
                .map(|i| (i + 1) % candidates.len())
                .unwrap_or(0);
            for offset in 0..candidates.len() {
                let idx = (start + offset) % candidates.len();
                if normalized[idx].starts_with(&norm_ch) {
                    return Some(idx);
                }
            }
            return None;
        }

        if self.buffer.chars().count() > 1 {
            if let Some(idx) = normalized.iter().position(|n| n.starts_with(&norm_ch)) {
                self.buffer = norm_ch;
                return Some(idx);
            }
        }

        None
    }
}

fn select_desktop_icon_by_typeahead(
    ch: char,
    typeahead: &mut DesktopTypeAhead,
    icons: &Fixed,
    selected_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    focused_path: &Rc<RefCell<Option<PathBuf>>>,
) -> bool {
    let mut entries: Vec<(String, PathBuf, gtk4::Widget)> = Vec::new();
    let mut sibling = icons.first_child();
    while let Some(child) = sibling {
        sibling = child.next_sibling();
        if !child.has_css_class("desktop-icon") || !child.is_visible() {
            continue;
        }
        if let Some(p_ptr) = unsafe { child.data::<PathBuf>("desktop_item_path") } {
            let path = unsafe { p_ptr.as_ref() }.clone();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !name.is_empty() {
                entries.push((name, path, child));
            }
        }
    }
    if entries.is_empty() {
        return false;
    }
    entries.sort_by(|a, b| {
        normalize_desktop_typeahead_str(&a.0)
            .cmp(&normalize_desktop_typeahead_str(&b.0))
            .then_with(|| a.0.cmp(&b.0))
    });

    let names: Vec<String> = entries.iter().map(|(n, _, _)| n.clone()).collect();
    let current_name = focused_path
        .borrow()
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned());

    let Some(idx) = typeahead.step(ch, &names, current_name.as_deref()) else {
        return false;
    };
    let (_, target_path, target_widget) = &entries[idx];

    let mut sel = selected_paths.borrow_mut();
    sel.clear();
    for (_, _, w) in &entries {
        set_desktop_icon_selected(w, false);
    }
    set_desktop_icon_selected(target_widget, true);
    sel.insert(target_path.clone());
    *focused_path.borrow_mut() = Some(target_path.clone());
    target_widget.grab_focus();
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DesktopNavDirection {
    Up,
    Down,
    Left,
    Right,
}

fn find_next_desktop_icon_in_direction(
    items: &[(PathBuf, f64, f64)],
    current: Option<&Path>,
    direction: DesktopNavDirection,
    cell_w: f64,
    cell_h: f64,
    align_left: bool,
) -> Option<PathBuf> {
    if items.is_empty() {
        return None;
    }

    let step_x = cell_w.max(32.0);
    let step_y = cell_h.max(32.0);

    let current_entry = current.and_then(|cur| items.iter().find(|(p, _, _)| p.as_path() == cur));
    let Some((cur_path, cx, cy)) = current_entry else {
        // Sin selección activa: elegir el primer icono en orden visual del escritorio
        // (columna derecha arriba en modo macOS por defecto, o columna izquierda arriba si align_left).
        let mut ordered: Vec<&(PathBuf, f64, f64)> = items.iter().collect();
        ordered.sort_by(|a, b| {
            let col_a = (a.1 / step_x).round() as i64;
            let col_b = (b.1 / step_x).round() as i64;
            let col_ord = if align_left {
                col_a.cmp(&col_b)
            } else {
                col_b.cmp(&col_a)
            };
            col_ord
                .then_with(|| a.2.total_cmp(&b.2))
                .then_with(|| a.0.cmp(&b.0))
        });
        return ordered.first().map(|(p, _, _)| p.clone());
    };

    let (dir_x, dir_y) = match direction {
        DesktopNavDirection::Up => (0.0, -1.0),
        DesktopNavDirection::Down => (0.0, 1.0),
        DesktopNavDirection::Left => (-1.0, 0.0),
        DesktopNavDirection::Right => (1.0, 0.0),
    };
    let is_horizontal = dir_x != 0.0;
    let axis_step = if is_horizontal { step_x } else { step_y };
    let perp_tol = (if is_horizontal { step_y } else { step_x } * 0.6).max(24.0);
    let min_primary = (axis_step * 0.25).max(8.0);

    let mut best_same_lane: Option<(f64, f64, &PathBuf)> = None;
    let mut best_fallback: Option<(f64, f64, f64, &PathBuf)> = None;

    for (path, px, py) in items {
        if path == cur_path {
            continue;
        }
        let primary = (px - cx) * dir_x + (py - cy) * dir_y;
        if primary <= min_primary {
            continue;
        }
        let perp = ((px - cx) * dir_y.abs() + (py - cy) * dir_x.abs()).abs();

        if perp <= perp_tol {
            let replace = match best_same_lane {
                None => true,
                Some((bp, bq, _)) => (primary, perp) < (bp, bq),
            };
            if replace {
                best_same_lane = Some((primary, perp, path));
            }
        } else if is_horizontal {
            // Para Izquierda/Derecha, priorizar la columna más cercana y luego la fila más alineada
            let col_steps = (primary / step_x).round().max(1.0);
            let replace = match best_fallback {
                None => true,
                Some((bc, bq, bp, _)) => (col_steps, perp, primary) < (bc, bq, bp),
            };
            if replace {
                best_fallback = Some((col_steps, perp, primary, path));
            }
        } else if perp <= primary * 1.25 {
            // Para Arriba/Abajo con iconos desplazados manualmente, aceptar vecinos en cono frontal
            let score = primary + perp * 2.0;
            let replace = match best_fallback {
                None => true,
                Some((bs, bq, bp, _)) => (score, perp, primary) < (bs, bq, bp),
            };
            if replace {
                best_fallback = Some((score, perp, primary, path));
            }
        }
    }

    best_same_lane
        .map(|(_, _, p)| p.clone())
        .or_else(|| best_fallback.map(|(_, _, _, p)| p.clone()))
}

fn resolve_active_desktop_path(
    icons: &Fixed,
    selected_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    focused_path: &Rc<RefCell<Option<PathBuf>>>,
) -> Option<PathBuf> {
    if let Some(path) = focused_path.borrow().as_ref() {
        if has_desktop_icon_widget(icons, path) {
            return Some(path.clone());
        }
    }
    let sel = selected_paths.borrow();
    if sel.is_empty() {
        return None;
    }
    let mut sibling = icons.first_child();
    while let Some(child) = sibling {
        sibling = child.next_sibling();
        if !child.has_css_class("desktop-icon") || !child.is_visible() {
            continue;
        }
        if let Some(p) = widget_desktop_path(&child) {
            if sel.contains(&p) {
                return Some(p);
            }
        }
    }
    sel.iter().next().cloned()
}

fn navigate_desktop_icons_by_arrow(
    direction: DesktopNavDirection,
    extend_selection: bool,
    icons: &Fixed,
    selected_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    focused_path: &Rc<RefCell<Option<PathBuf>>>,
    config: &DesktopIconsConfig,
) -> bool {
    let mut entries: Vec<(PathBuf, gtk4::Widget, f64, f64)> = Vec::new();
    let mut sibling = icons.first_child();
    while let Some(child) = sibling {
        sibling = child.next_sibling();
        if !child.has_css_class("desktop-icon") || !child.is_visible() {
            continue;
        }
        if let Some(path) = widget_desktop_path(&child) {
            let (x, y) = icons.child_position(&child);
            entries.push((path, child, x, y));
        }
    }
    if entries.is_empty() {
        return false;
    }

    let current = resolve_active_desktop_path(icons, selected_paths, focused_path);
    let metrics = IconLayoutMetrics::from_config(config);
    let coords: Vec<(PathBuf, f64, f64)> = entries
        .iter()
        .map(|(p, _, x, y)| (p.clone(), *x, *y))
        .collect();

    let Some(target_path) = find_next_desktop_icon_in_direction(
        &coords,
        current.as_deref(),
        direction,
        f64::from(metrics.cell_width()),
        f64::from(metrics.cell_height()),
        config.align_left,
    ) else {
        return true;
    };

    let mut sel = selected_paths.borrow_mut();
    if !extend_selection {
        sel.clear();
        for (_, w, _, _) in &entries {
            set_desktop_icon_selected(w, false);
        }
    }
    if let Some((_, target_widget, _, _)) = entries.iter().find(|(p, _, _, _)| p == &target_path) {
        set_desktop_icon_selected(target_widget, true);
        sel.insert(target_path.clone());
        *focused_path.borrow_mut() = Some(target_path);
        target_widget.grab_focus();
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn populate_wallpaper_role(
    window: &ApplicationWindow,
    desktop_dir: Option<&Path>,
    desktop_size: (i32, i32),
    desktop_monitors: &Rc<RefCell<Vec<gio::FileMonitor>>>,
    icon_positions: &Rc<RefCell<HashMap<PathBuf, (f64, f64)>>>,
    internal_drag_paths: &Rc<RefCell<HashSet<PathBuf>>>,
    active_icon_drag: &Rc<RefCell<Option<(PathBuf, (f64, f64), (f64, f64))>>>,
    shortcut_handler: &DesktopShortcutHandler,
    is_primary: bool,
) -> (Overlay, Option<EventControllerKey>) {
    let overlay = Overlay::builder()
        .hexpand(true)
        .vexpand(true)
        .halign(Align::Fill)
        .valign(Align::Fill)
        .build();
    let hit_target = GtkBox::builder()
        .hexpand(true)
        .vexpand(true)
        .halign(Align::Fill)
        .valign(Align::Fill)
        .build();
    // Centinela de 1x1 px dentro del viewport para garantizar que `gtk_snapshot_free_to_node`
    // nunca devuelva `NULL` cuando el 100% de los iconos del escritorio se están arrastrando
    // (o cuando se elimina el último icono), forzando a `gsk_renderer_render` a limpiar y
    // enviar el frame vacío a Wayland inmediatamente.
    let render_sentinel = gtk4::DrawingArea::builder()
        .content_width(1)
        .content_height(1)
        .halign(Align::Start)
        .valign(Align::Start)
        .can_target(false)
        .build();
    render_sentinel.set_draw_func(|_, cr, _, _| {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.004);
        let _ = cr.paint();
    });
    hit_target.append(&render_sentinel);
    overlay.set_child(Some(&hit_target));
    let mut attached_key_ctrl: Option<EventControllerKey> = None;

    if let Some(desktop_dir) = desktop_dir {

        let top_margin = grid_top_margin(is_primary);

        // Las rejillas de las pantallas secundarias vigilan con sus propios monitores, que se
        // cancelan al quitar la rejilla de su ventana (pantalla desconectada o reconstrucción).
        let own_desktop_monitors: Rc<RefCell<Vec<gio::FileMonitor>>> = if is_primary {
            desktop_monitors.clone()
        } else {
            let own: Rc<RefCell<Vec<gio::FileMonitor>>> = Rc::new(RefCell::new(Vec::new()));
            let own_c = own.clone();
            overlay.connect_notify_local(Some("parent"), move |w, _| {
                if w.parent().is_none() {
                    for m in own_c.borrow_mut().drain(..) {
                        m.cancel();
                    }
                }
            });
            own
        };
        let desktop_monitors = &own_desktop_monitors;

        let icons = Fixed::builder()
            .hexpand(true)
            .vexpand(true)
            .halign(Align::Fill)
            .valign(Align::Fill)
            .build();

        let selected_paths: Rc<RefCell<HashSet<PathBuf>>> = Rc::new(RefCell::new(HashSet::new()));
        let focused_path: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
        let expanded_stacks: Rc<RefCell<HashSet<StackCategory>>> =
            Rc::new(RefCell::new(HashSet::new()));
        let recently_dropped_paths: Rc<RefCell<HashSet<PathBuf>>> =
            Rc::new(RefCell::new(HashSet::new()));

        let current_config = new_grid_config(icon_positions);
        register_desktop_quick_look_nav(&icons, &selected_paths, &focused_path, &current_config);
        let icon_context_menu = DesktopIconContextMenu::new(&overlay, &icons, &selected_paths);

        let icons_c = icons.clone();
        let dir_c = desktop_dir.to_path_buf();
        let icon_pos_c = icon_positions.clone();
        let int_drag_c = internal_drag_paths.clone();
        let act_drag_c = active_icon_drag.clone();
        let sel_paths_c = selected_paths.clone();
        let foc_path_c = focused_path.clone();
        let exp_stacks_c = expanded_stacks.clone();
        let rec_c = recently_dropped_paths.clone();
        let cfg_c = current_config.clone();
        let menu_c = icon_context_menu.clone();

        let trigger_refresh: Rc<dyn Fn()> = Rc::new(move || {
            let cfg = cfg_c.borrow().clone();
            refresh_desktop_icons(
                &icons_c,
                &dir_c,
                desktop_size,
                &cfg,
                &icon_pos_c,
                &int_drag_c,
                &act_drag_c,
                &sel_paths_c,
                &foc_path_c,
                &exp_stacks_c,
                &rec_c,
                &menu_c,
                top_margin,
            );
        });

        let insert_single_icon: Rc<dyn Fn(&Path)> = {
            let icons_ins = icons.clone();
            let cfg_ins = current_config.clone();
            let pos_ins = icon_positions.clone();
            let int_ins = internal_drag_paths.clone();
            let act_ins = active_icon_drag.clone();
            let sel_ins = selected_paths.clone();
            let foc_ins = focused_path.clone();
            let rec_ins = recently_dropped_paths.clone();
            let menu_ins = icon_context_menu.clone();
            Rc::new(move |path: &Path| {
                let cfg_snap = cfg_ins.borrow().clone();
                if !cfg_snap.show_icons || cfg_snap.use_stacks {
                    return;
                }
                if has_desktop_icon_widget(&icons_ins, path) {
                    return;
                }
                // Los elementos nuevos van a la pantalla principal (salvo que ya sean de esta).
                if !grid_owns_desktop_path(&pos_ins, path) {
                    return;
                }
                let Some(item_data) = build_desktop_item_data(path) else {
                    return;
                };
                let metrics = IconLayoutMetrics::from_config(&cfg_snap);
                let rows = ((desktop_size.1 - (top_margin as i32) - 80).max(1)
                    / metrics.cell_height())
                .max(1) as usize;
                let mut pos_map = pos_ins.borrow_mut();
                let free_idx = find_first_free_grid_index(
                    &pos_map,
                    rows,
                    &metrics,
                    cfg_snap.align_left,
                    desktop_size,
                    top_margin,
                );
                render_single_icon(
                    &icons_ins,
                    free_idx,
                    rows,
                    item_data,
                    &metrics,
                    &cfg_snap,
                    desktop_size,
                    &mut pos_map,
                    &pos_ins,
                    &int_ins,
                    &act_ins,
                    &sel_ins,
                    &foc_ins,
                    &rec_ins,
                    &menu_ins,
                    top_margin,
                );
            })
        };

        register_desktop_grid(icon_positions, &icons, &trigger_refresh);
        trigger_refresh();
        // Las demás rejillas sueltan o recuperan los iconos de esta pantalla.
        refresh_all_desktop_grids_soon();
        watch_clipboard_for_desktop(&icons);

        // Controladores de teclado en la ventana del escritorio (como en Branches / macOS Finder):
        // Flechas -> Navegar iconos, Espacio -> Quick Look, Enter/F2 -> Renombrar inline,
        // Ctrl/Cmd+O o Ctrl/Cmd+↓ -> Abrir, Delete -> Papelera, Ctrl/Cmd+C/X/V/D/A
        let key_controller = EventControllerKey::new();
        key_controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let win_key = window.clone();
        let foc_path_key = focused_path.clone();
        let sel_paths_key = selected_paths.clone();
        let icons_key = icons.clone();
        let dir_key = desktop_dir.to_path_buf();
        let cfg_key = current_config.clone();
        let pos_key = icon_positions.clone();
        let rec_key = recently_dropped_paths.clone();
        let insert_key = insert_single_icon.clone();
        let trigger_key = trigger_refresh.clone();
        let typeahead_key = Rc::new(RefCell::new(DesktopTypeAhead::new()));
        key_controller.connect_key_pressed(move |_, keyval, _, state| {
            if gtk4::prelude::GtkWindowExt::focus(&win_key)
                .is_some_and(|w| w.is::<gtk4::Editable>() || w.is::<gtk4::Text>())
            {
                return glib::Propagation::Proceed;
            }

            let is_alt = state.contains(gtk4::gdk::ModifierType::ALT_MASK);
            let is_ctrl = state.contains(gtk4::gdk::ModifierType::CONTROL_MASK);
            let is_command = state.intersects(
                gtk4::gdk::ModifierType::SUPER_MASK | gtk4::gdk::ModifierType::META_MASK,
            );
            let is_shift = state.contains(gtk4::gdk::ModifierType::SHIFT_MASK);

            if (is_ctrl || is_command) && !is_alt && !is_shift {
                match keyval {
                    Key::c | Key::C => {
                        let sel = sel_paths_key.borrow();
                        let paths: Vec<PathBuf> = if !sel.is_empty() {
                            sel.iter().cloned().collect()
                        } else if let Some(p) = foc_path_key.borrow().as_ref() {
                            vec![p.clone()]
                        } else {
                            Vec::new()
                        };
                        drop(sel);
                        if !paths.is_empty() {
                            set_desktop_clipboard(DesktopClipboardAction::Copy, paths);
                            sync_desktop_cut_states(&icons_key);
                            return glib::Propagation::Stop;
                        }
                    }
                    Key::x | Key::X => {
                        let sel = sel_paths_key.borrow();
                        let paths: Vec<PathBuf> = if !sel.is_empty() {
                            sel.iter().cloned().collect()
                        } else if let Some(p) = foc_path_key.borrow().as_ref() {
                            vec![p.clone()]
                        } else {
                            Vec::new()
                        };
                        drop(sel);
                        if !paths.is_empty() {
                            set_desktop_clipboard(DesktopClipboardAction::Cut, paths);
                            sync_desktop_cut_states(&icons_key);
                            return glib::Propagation::Stop;
                        }
                    }
                    Key::v | Key::V => {
                        let trig_done = trigger_key.clone();
                        let icons_done = icons_key.clone();
                        paste_from_desktop_clipboard_async(dir_key.clone(), move |pasted| {
                            if !pasted.is_empty() {
                                trig_done();
                            }
                            sync_desktop_cut_states(&icons_done);
                        });
                        return glib::Propagation::Stop;
                    }
                    Key::d | Key::D => {
                        let sel = sel_paths_key.borrow();
                        let paths: Vec<PathBuf> = if !sel.is_empty() {
                            sel.iter().cloned().collect()
                        } else if let Some(p) = foc_path_key.borrow().as_ref() {
                            vec![p.clone()]
                        } else {
                            Vec::new()
                        };
                        drop(sel);
                        if !paths.is_empty() {
                            for p in paths {
                                duplicate_file(&p);
                            }
                            trigger_key();
                            return glib::Propagation::Stop;
                        }
                    }
                    Key::a | Key::A => {
                        let mut sel = sel_paths_key.borrow_mut();
                        sel.clear();
                        let mut sibling = icons_key.first_child();
                        while let Some(child) = sibling {
                            sibling = child.next_sibling();
                            if !child.has_css_class("desktop-icon") {
                                continue;
                            }
                            if let Some(p) = unsafe { child.data::<PathBuf>("desktop_item_path") } {
                                let p_clone = unsafe { p.as_ref() }.clone();
                                set_desktop_icon_selected(&child, true);
                                sel.insert(p_clone);
                            }
                        }
                        return glib::Propagation::Stop;
                    }
                    Key::o | Key::O | Key::Down => {
                        if let Some(path) =
                            resolve_active_desktop_path(&icons_key, &sel_paths_key, &foc_path_key)
                        {
                            *foc_path_key.borrow_mut() = Some(path.clone());
                            let file = gio::File::for_path(&path);
                            launch_file(&file);
                            return glib::Propagation::Stop;
                        }
                    }
                    _ => {}
                }
            }

            match keyval {
                Key::Up | Key::Down | Key::Left | Key::Right if !is_ctrl && !is_alt && !is_command => {
                    typeahead_key.borrow_mut().clear();
                    let dir = match keyval {
                        Key::Up => DesktopNavDirection::Up,
                        Key::Down => DesktopNavDirection::Down,
                        Key::Left => DesktopNavDirection::Left,
                        _ => DesktopNavDirection::Right,
                    };
                    let cfg_snap = cfg_key.borrow().clone();
                    if navigate_desktop_icons_by_arrow(
                        dir,
                        is_shift,
                        &icons_key,
                        &sel_paths_key,
                        &foc_path_key,
                        &cfg_snap,
                    ) {
                        return glib::Propagation::Stop;
                    }
                }
                Key::Escape => {
                    if typeahead_key.borrow().is_active() {
                        typeahead_key.borrow_mut().clear();
                        return glib::Propagation::Stop;
                    }
                }
                Key::space | Key::KP_Space => {
                    if !is_ctrl && !is_alt && !is_command && typeahead_key.borrow().is_active() {
                        let _ = select_desktop_icon_by_typeahead(
                            ' ',
                            &mut typeahead_key.borrow_mut(),
                            &icons_key,
                            &sel_paths_key,
                            &foc_path_key,
                        );
                        return glib::Propagation::Stop;
                    }
                    if let Some(path) =
                        resolve_active_desktop_path(&icons_key, &sel_paths_key, &foc_path_key)
                    {
                        *foc_path_key.borrow_mut() = Some(path.clone());
                        let icon = desktop_icon_widget_for_path(&icons_key, &path);
                        launch_quick_look(&path, icon.as_ref());
                        return glib::Propagation::Stop;
                    }
                }
                Key::F2 | Key::Return | Key::KP_Enter | Key::ISO_Enter
                    if !is_ctrl && !is_alt && !is_command && !is_shift =>
                {
                    typeahead_key.borrow_mut().clear();
                    if let Some(path) =
                        resolve_active_desktop_path(&icons_key, &sel_paths_key, &foc_path_key)
                    {
                        *foc_path_key.borrow_mut() = Some(path.clone());
                        if let Some(widget) = find_desktop_icon_widget(&icons_key, &path) {
                            show_desktop_inline_rename(
                                &icons_key,
                                &widget,
                                path.clone(),
                                path.is_dir(),
                                cfg_key.clone(),
                                pos_key.clone(),
                                sel_paths_key.clone(),
                                foc_path_key.clone(),
                                rec_key.clone(),
                                insert_key.clone(),
                                trigger_key.clone(),
                            );
                            return glib::Propagation::Stop;
                        }
                    }
                }
                Key::Delete | Key::BackSpace => {
                    let sel = sel_paths_key.borrow().clone();
                    for path in sel {
                        trash_file(&path);
                    }
                    return glib::Propagation::Stop;
                }
                _ => {
                    if !is_ctrl && !is_alt && !is_command {
                        if let Some(ch) = keyval.to_unicode() {
                            if !ch.is_control() && ch != ' ' {
                                if select_desktop_icon_by_typeahead(
                                    ch,
                                    &mut typeahead_key.borrow_mut(),
                                    &icons_key,
                                    &sel_paths_key,
                                    &foc_path_key,
                                ) {
                                    return glib::Propagation::Stop;
                                }
                            }
                        }
                    }
                }
            }
            glib::Propagation::Proceed
        });
        window.add_controller(key_controller.clone());
        attached_key_ctrl = Some(key_controller);

        // Selección elástica rectangular (Marquee / Rubberband)
        let rubberband = GtkBox::new(Orientation::Horizontal, 0);
        rubberband.add_css_class("desktop-rubberband");
        rubberband.set_visible(false);
        icons.put(&rubberband, 0.0, 0.0);

        // Clic en fondo de pantalla vacío:
        // Botón 1: Deseleccionar todo si no se hace clic sobre un icono
        let bg_click = GestureClick::new();
        bg_click.set_button(1);
        let icons_bg_click = icons.clone();
        let sel_paths_bg = selected_paths.clone();
        let foc_path_bg = focused_path.clone();
        let rb_check_click = rubberband.clone();
        let press_origin = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
        let press_origin_p = press_origin.clone();
        bg_click.connect_pressed(move |_, _, x, y| {
            press_origin_p.set((x, y));
            if is_point_over_icon(&icons_bg_click, x, y, &rb_check_click) {
                return;
            }
            let mut sibling = icons_bg_click.first_child();
            while let Some(child) = sibling {
                sibling = child.next_sibling();
                set_desktop_icon_selected(&child, false);
            }
            sel_paths_bg.borrow_mut().clear();
            *foc_path_bg.borrow_mut() = None;
        });
        let icons_bg_rel = icons.clone();
        let rb_check_rel = rubberband.clone();
        bg_click.connect_released(move |_, n_press, x, y| {
            if n_press != 1 || rb_check_rel.is_visible() {
                return;
            }
            let (px, py) = press_origin.get();
            if (x - px).hypot(y - py) > 6.0 {
                return;
            }
            if is_point_over_icon(&icons_bg_rel, x, y, &rb_check_rel) {
                return;
            }
            if cached_click_wallpaper_shows_desktop() == 0 {
                let _ = malus_de_common::ipc::IpcClient::send_command(
                    malus_de_common::ipc::IpcMessage::ToggleShowDesktop,
                );
            }
        });
        overlay.add_controller(bg_click);

        // Botón 3 en fondo de pantalla vacío: Menú contextual reutilizable (0 asignaciones por clic, 0 fugas)
        let bg_click_pos = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
        let bg_popover = Popover::builder()
            .has_arrow(false)
            .autohide(true)
            .css_classes(["desktop-popover-menu"])
            .build();
        bg_popover.set_parent(&overlay);
        register_wallpaper_popover(&bg_popover);
        {
            let pop_unroot = bg_popover.downgrade();
            overlay.connect_unrealize(move |_| {
                if let Some(pop) = pop_unroot.upgrade() {
                    pop.popdown();
                    if pop.parent().is_some() {
                        pop.unparent();
                    }
                }
            });
        }

        bg_popover.set_vexpand(false);
        bg_popover.set_valign(Align::Start);

        let bg_submenus: Rc<RefCell<Vec<glib::WeakRef<Popover>>>> =
            Rc::new(RefCell::new(Vec::new()));

        let organize_box = build_organize_submenu(
            &bg_popover,
            &icons,
            desktop_dir.to_path_buf(),
            desktop_size,
            current_config.clone(),
            icon_positions.clone(),
            trigger_refresh.clone(),
            top_margin,
        );

        let (align_by_box, snap_btn, align_left_btn) = build_align_by_submenu(
            &bg_popover,
            &icons,
            desktop_dir.to_path_buf(),
            desktop_size,
            current_config.clone(),
            icon_positions.clone(),
            trigger_refresh.clone(),
            top_margin,
        );

        let (view_options_box, icon_size_scale) = build_view_options_submenu(
            &bg_popover,
            current_config.clone(),
            trigger_refresh.clone(),
        );

        let bg_menu = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .vexpand(false)
            .valign(Align::Start)
            .css_classes(["desktop-context-menu"])
            .build();

        // 1. Nueva carpeta
        let new_folder_btn = create_menu_button(t("wallpaper.menu_new_folder"), false);
        {
            let p_c = bg_popover.downgrade();
            let f_c = icons.downgrade();
            let d_c = desktop_dir.to_path_buf();
            let cfg_c = current_config.clone();
            let pos_c = icon_positions.clone();
            let sel_c = selected_paths.clone();
            let foc_c = focused_path.clone();
            let rec_c = recently_dropped_paths.clone();
            let ins_c = insert_single_icon.clone();
            let trig_c = trigger_refresh.clone();
            let click_c = bg_click_pos.clone();
            new_folder_btn.connect_clicked(move |_| {
                if let Some(pop) = p_c.upgrade() {
                    pop.popdown();
                }
                if let Some(fixed_w) = f_c.upgrade() {
                    create_desktop_item_and_edit(
                        &fixed_w,
                        &d_c,
                        desktop_size,
                        &cfg_c,
                        &pos_c,
                        &sel_c,
                        &foc_c,
                        &rec_c,
                        &ins_c,
                        &trig_c,
                        click_c.get(),
                        top_margin,
                        true,
                    );
                }
            });
        }
        bg_menu.append(&new_folder_btn);

        let paste_btn = create_menu_button(t("wallpaper.menu_paste"), false);
        paste_btn.set_visible(false);
        {
            let popover_c = bg_popover.downgrade();
            let paste_dir = desktop_dir.to_path_buf();
            let pos_paste = icon_positions.clone();
            let trig_paste = trigger_refresh.clone();
            let icons_paste = icons.downgrade();
            let click_paste = bg_click_pos.clone();
            paste_btn.connect_clicked(move |_| {
                if let Some(pop) = popover_c.upgrade() {
                    pop.popdown();
                }
                let (x, y) = click_paste.get();
                let pos_map_done = pos_paste.clone();
                let trig_done = trig_paste.clone();
                let icons_done = icons_paste.clone();
                paste_from_desktop_clipboard_async(paste_dir.clone(), move |pasted| {
                    if !pasted.is_empty() {
                        {
                            let mut pos_map = pos_map_done.borrow_mut();
                            let base_y = y.max(top_margin);
                            for (idx, p) in pasted.iter().enumerate() {
                                pos_map.insert(
                                    p.clone(),
                                    (x + (idx as f64) * 24.0, base_y + (idx as f64) * 24.0),
                                );
                            }
                            save_icon_positions(&pos_map);
                        }
                        trig_done();
                    }
                    if let Some(f) = icons_done.upgrade() {
                        sync_desktop_cut_states(&f);
                    }
                });
            });
        }
        bg_menu.append(&paste_btn);

        let sep1 = GtkBox::new(Orientation::Horizontal, 0);
        sep1.add_css_class("desktop-context-separator");
        bg_menu.append(&sep1);

        // 2. Obtener información
        let info_btn = create_menu_button(t("wallpaper.menu_get_info"), false);
        {
            let popover_c = bg_popover.downgrade();
            let d_info = desktop_dir.to_path_buf();
            info_btn.connect_clicked(move |_| {
                if let Some(pop) = popover_c.upgrade() {
                    pop.popdown();
                }
                show_desktop_folder_info_dialog(&d_info);
            });
        }
        bg_menu.append(&info_btn);

        // 3. Cambiar el fondo de pantalla...
        let wp_btn = create_menu_button(t("wallpaper.menu_change_wallpaper"), false);
        {
            let popover_c = bg_popover.downgrade();
            wp_btn.connect_clicked(move |_| {
                let mut cmd = std::process::Command::new("malus-de-settings");
                cmd.arg("--panel").arg("wallpaper");
                malus_de_common::config::apply_isolated_environment(&mut cmd);
                let _ = cmd.spawn();
                if let Some(pop) = popover_c.upgrade() {
                    pop.popdown();
                }
            });
        }
        bg_menu.append(&wp_btn);

        // 4. Editar widgets...
        let widgets_btn = create_menu_button(t("wallpaper.menu_edit_widgets"), false);
        {
            let popover_c = bg_popover.downgrade();
            widgets_btn.connect_clicked(move |_| {
                let mut cmd = std::process::Command::new("malus-de-settings");
                cmd.arg("--panel").arg("dock");
                malus_de_common::config::apply_isolated_environment(&mut cmd);
                let _ = cmd.spawn();
                if let Some(pop) = popover_c.upgrade() {
                    pop.popdown();
                }
            });
        }
        bg_menu.append(&widgets_btn);

        let sep2 = GtkBox::new(Orientation::Horizontal, 0);
        sep2.add_css_class("desktop-context-separator");
        bg_menu.append(&sep2);

        // 5. Apilar
        let stacks_btn = create_menu_button(t("wallpaper.menu_stacks"), false);
        {
            let popover_c = bg_popover.downgrade();
            let cfg_c2 = current_config.clone();
            let trigger_c = trigger_refresh.clone();
            let icons_stack = icons.downgrade();
            stacks_btn.connect_clicked(move |_| {
                let mut c = cfg_c2.borrow_mut();
                c.use_stacks = !c.use_stacks;
                save_grid_config(&cfg_c2, &c);
                drop(c);
                // Los iconos vuelan a su pila (o salen de ella) en lugar de reaparecer de golpe.
                match icons_stack.upgrade() {
                    Some(f) => refresh_desktop_icons_morph(&f, || trigger_c()),
                    None => trigger_c(),
                }
                if let Some(pop) = popover_c.upgrade() {
                    pop.popdown();
                }
            });
        }
        bg_menu.append(&stacks_btn);

        // 6. Ordenar por >
        let organize_by_btn = create_menu_submenu_button(t("wallpaper.menu_sort_by"));
        bg_menu.append(&organize_by_btn);
        attach_desktop_cascading_submenu(
            &overlay,
            &bg_popover,
            &organize_by_btn,
            &organize_box,
            &bg_submenus,
        );

        // 7. Alinear
        let snap_all_btn = create_menu_button(t("wallpaper.menu_clean_up"), false);
        {
            let popover_c = bg_popover.downgrade();
            let cfg_c3 = current_config.clone();
            let trigger_c = trigger_refresh.clone();
            let icon_pos_c2 = icon_positions.clone();
            let icons_w = icons.downgrade();
            snap_all_btn.connect_clicked(move |_| {
                let cfg = cfg_c3.borrow().clone();
                if cfg.use_stacks {
                    trigger_c();
                } else if let Some(f) = icons_w.upgrade() {
                    animate_desktop_snap_to_grid(
                        &f,
                        desktop_size,
                        &cfg,
                        &icon_pos_c2,
                        DESKTOP_ORGANIZE_ANIM_MS,
                        top_margin,
                    );
                }
                if let Some(pop) = popover_c.upgrade() {
                    pop.popdown();
                }
            });
        }
        bg_menu.append(&snap_all_btn);

        // 8. Alinear por >
        let align_by_btn = create_menu_submenu_button(t("wallpaper.menu_clean_up_by"));
        bg_menu.append(&align_by_btn);
        attach_desktop_cascading_submenu(
            &overlay,
            &bg_popover,
            &align_by_btn,
            &align_by_box,
            &bg_submenus,
        );

        // 9. Mostrar opciones de visualización
        let view_opts_btn = create_menu_button(t("wallpaper.menu_view_options"), false);
        bg_menu.append(&view_opts_btn);
        attach_desktop_cascading_submenu(
            &overlay,
            &bg_popover,
            &view_opts_btn,
            &view_options_box,
            &bg_submenus,
        );

        bg_popover.set_child(Some(&bg_menu));

        let bg_context = GestureClick::new();
        bg_context.set_button(3);
        let icons_context = icons.downgrade();
        let cfg_menu = current_config.clone();
        let rb_check_ctx = rubberband.downgrade();
        let pop_ctx = bg_popover.downgrade();
        let subs_ctx = bg_submenus.clone();
        let paste_btn_ctx = paste_btn.downgrade();
        let stacks_btn_ctx = stacks_btn.downgrade();
        let snap_btn_ctx = snap_btn.downgrade();
        let align_left_btn_ctx = align_left_btn.downgrade();
        let icon_scale_ctx = icon_size_scale.downgrade();
        let click_pos_ctx = bg_click_pos;

        bg_context.connect_pressed(move |gesture, _, x, y| {
            if let (Some(icons_w), Some(rb_w)) = (icons_context.upgrade(), rb_check_ctx.upgrade()) {
                if is_point_over_icon(&icons_w, x, y, &rb_w) {
                    return;
                }
            }
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            click_pos_ctx.set((x, y));

            if let Some(pb) = paste_btn_ctx.upgrade() {
                pb.set_visible(has_desktop_clipboard_files());
            }
            let (is_stacks, is_snap, is_align_left, icon_sz) = {
                let c = cfg_menu.borrow();
                (c.use_stacks, c.snap_to_grid, c.align_left, c.icon_size)
            };
            if let Some(sb) = stacks_btn_ctx.upgrade() {
                set_menu_button_label(
                    &sb,
                    if is_stacks {
                        t("wallpaper.menu_stacks_checked")
                    } else {
                        t("wallpaper.menu_stacks")
                    },
                );
            }
            if let Some(sn) = snap_btn_ctx.upgrade() {
                set_menu_button_label(
                    &sn,
                    if is_snap {
                        t("wallpaper.menu_snap_checked")
                    } else {
                        t("wallpaper.menu_snap")
                    },
                );
            }
            if let Some(al) = align_left_btn_ctx.upgrade() {
                set_menu_button_label(
                    &al,
                    if is_align_left {
                        t("wallpaper.menu_align_left_checked")
                    } else {
                        t("wallpaper.menu_align_left")
                    },
                );
            }
            if let Some(sc) = icon_scale_ctx.upgrade() {
                sc.set_value(icon_sz as f64);
            }
            for sub_w in subs_ctx.borrow().iter() {
                if let Some(sp) = sub_w.upgrade() {
                    sp.popdown();
                }
            }
            if let Some(pop) = pop_ctx.upgrade() {
                let pointing_rect = gtk4::gdk::Rectangle::new(x as i32, y as i32, 1, 1);
                popup_desktop_menu_safely(&pop, pointing_rect);
            }
        });
        overlay.add_controller(bg_context);

        let drag_mode = Rc::new(RefCell::new(DesktopDragMode::None));
        let desktop_drag = GestureDrag::new();
        desktop_drag.set_button(1);

        let drag_mode_begin = drag_mode.clone();
        let icons_begin = icons.clone();
        let rb_begin = rubberband.clone();
        let sel_begin = selected_paths.clone();
        let foc_begin = focused_path.clone();

        desktop_drag.connect_drag_begin(move |gesture, start_x, start_y| {
            let is_ctrl = gesture
                .current_event_state()
                .contains(gtk4::gdk::ModifierType::CONTROL_MASK);

            if let Some((clicked_path, item_box, _)) =
                find_icon_at(&icons_begin, start_x, start_y, &rb_begin)
            {
                let mut sel = sel_begin.borrow_mut();
                if is_ctrl {
                    if !sel.contains(&clicked_path) {
                        sel.insert(clicked_path.clone());
                        set_desktop_icon_selected(&item_box, true);
                    }
                } else if !sel.contains(&clicked_path) {
                    let mut sibling = icons_begin.first_child();
                    while let Some(child) = sibling {
                        sibling = child.next_sibling();
                        set_desktop_icon_selected(&child, false);
                    }
                    sel.clear();
                    sel.insert(clicked_path.clone());
                    set_desktop_icon_selected(&item_box, true);
                }
                *foc_begin.borrow_mut() = Some(clicked_path.clone());

                let mut start_positions = HashMap::new();
                let mut child = icons_begin.first_child();
                while let Some(c) = child {
                    child = c.next_sibling();
                    if c == rb_begin {
                        continue;
                    }
                    if let Some(p) = widget_desktop_path(&c) {
                        if sel.contains(&p) {
                            start_positions.insert(p, icons_begin.child_position(&c));
                        }
                    }
                }

                // DragSource en el icono se encarga del arrastre Wayland y del feedback visual
                *drag_mode_begin.borrow_mut() = DesktopDragMode::None;
            } else {
                if !is_ctrl {
                    let mut sibling = icons_begin.first_child();
                    while let Some(child) = sibling {
                        sibling = child.next_sibling();
                        set_desktop_icon_selected(&child, false);
                    }
                    sel_begin.borrow_mut().clear();
                    *foc_begin.borrow_mut() = None;
                }

                *drag_mode_begin.borrow_mut() = DesktopDragMode::Rubberband {
                    start: (start_x, start_y),
                };
            }
        });

        let drag_mode_update = drag_mode.clone();
        let icons_update = icons.clone();
        let rb_update = rubberband.clone();
        let sel_update = selected_paths.clone();
        let foc_update = focused_path.clone();
        let cfg_update = current_config.clone();

        desktop_drag.connect_drag_update(move |gesture, offset_x, offset_y| {
            let mode = drag_mode_update.borrow().clone();
            match mode {
                DesktopDragMode::Icon {
                    ref start_positions,
                    ..
                } => {
                    if offset_x.abs() > 2.0 || offset_y.abs() > 2.0 {
                        gesture.set_state(gtk4::EventSequenceState::Claimed);
                        let metrics = IconLayoutMetrics::from_config(&cfg_update.borrow());
                        for (p, (orig_x, orig_y)) in start_positions.iter() {
                            let new_pos = clamp_icon_position(
                                orig_x + offset_x,
                                orig_y + offset_y,
                                (0.0, 0.0),
                                &metrics,
                                desktop_size,
                                top_margin,
                            );
                            move_desktop_icon(&icons_update, p, new_pos);
                        }
                    }
                }
                DesktopDragMode::Rubberband { start: (sx, sy) } => {
                    if offset_x.abs() > 3.0 || offset_y.abs() > 3.0 {
                        gesture.set_state(gtk4::EventSequenceState::Claimed);
                        let min_x = if offset_x >= 0.0 { sx } else { sx + offset_x };
                        let min_y = if offset_y >= 0.0 { sy } else { sy + offset_y };
                        let width = offset_x.abs().max(1.0) as i32;
                        let height = offset_y.abs().max(1.0) as i32;

                        icons_update.move_(&rb_update, min_x, min_y);
                        rb_update.set_size_request(width, height);
                        if !rb_update.is_visible() {
                            rb_update.set_visible(true);
                        }

                        let mut sibling = icons_update.first_child();
                        let mut sel = sel_update.borrow_mut();
                        while let Some(child) = sibling {
                            sibling = child.next_sibling();
                            if child == rb_update {
                                continue;
                            }
                            let (ix, iy) = icons_update.child_position(&child);
                            let iw = child.width().max(child.width_request()).max(64) as f64;
                            let ih = child.height().max(child.height_request()).max(64) as f64;

                            let intersects = min_x < ix + iw
                                && min_x + (width as f64) > ix
                                && min_y < iy + ih
                                && min_y + (height as f64) > iy;

                            if intersects {
                                set_desktop_icon_selected(&child, true);
                                if let Some(p) = widget_desktop_path(&child) {
                                    if foc_update.borrow().is_none() {
                                        *foc_update.borrow_mut() = Some(p.clone());
                                    }
                                    sel.insert(p);
                                }
                            }
                        }
                    }
                }
                DesktopDragMode::None => {}
            }
        });

        let drag_mode_end = drag_mode.clone();
        let icons_end = icons.clone();
        let rb_end = rubberband.clone();
        let pos_end = icon_positions.clone();
        let cfg_end = current_config.clone();
        let sel_end = selected_paths.clone();

        desktop_drag.connect_drag_end(move |gesture, offset_x, offset_y| {
            let mode = drag_mode_end.borrow().clone();
            match mode {
                DesktopDragMode::Rubberband { .. } => {
                    rb_end.set_visible(false);
                }
                DesktopDragMode::Icon {
                    ref clicked_path,
                    ref start_positions,
                    had_multiple_selected,
                } => {
                    let is_drag = offset_x.abs() > 3.0 || offset_y.abs() > 3.0;
                    if is_drag {
                        let cfg = cfg_end.borrow();
                        let metrics = IconLayoutMetrics::from_config(&cfg);
                        let mut positions_map = pos_end.borrow_mut();

                        for (p, (orig_x, orig_y)) in start_positions.iter() {
                            let mut final_pos = clamp_icon_position(
                                orig_x + offset_x,
                                orig_y + offset_y,
                                (0.0, 0.0),
                                &metrics,
                                desktop_size,
                                top_margin,
                            );
                            if cfg.snap_to_grid {
                                final_pos = snap_position_to_grid(
                                    final_pos,
                                    &metrics,
                                    cfg.align_left,
                                    desktop_size,
                                    top_margin,
                                );
                            }
                            move_desktop_icon(&icons_end, p, final_pos);
                            positions_map.insert(p.clone(), final_pos);
                        }

                        save_icon_positions(&positions_map);
                    } else {
                        for (p, (orig_x, orig_y)) in start_positions.iter() {
                            move_desktop_icon(&icons_end, p, (*orig_x, *orig_y));
                        }

                        let is_ctrl = gesture
                            .current_event_state()
                            .contains(gtk4::gdk::ModifierType::CONTROL_MASK);

                        if !is_ctrl && had_multiple_selected {
                            let mut sibling = icons_end.first_child();
                            while let Some(child) = sibling {
                                sibling = child.next_sibling();
                                if child == rb_end {
                                    continue;
                                }
                                if let Some(p) = widget_desktop_path(&child) {
                                    if p == *clicked_path {
                                        set_desktop_icon_selected(&child, true);
                                    } else {
                                        set_desktop_icon_selected(&child, false);
                                    }
                                }
                            }
                            let mut sel = sel_end.borrow_mut();
                            sel.clear();
                            sel.insert(clicked_path.clone());
                        }
                    }
                }
                DesktopDragMode::None => {}
            }
            *drag_mode_end.borrow_mut() = DesktopDragMode::None;
        });

        overlay.add_controller(desktop_drag);

        // Destino para soltar archivos arrastrados al escritorio (DropTarget)
        let drop_target = gtk4::DropTarget::new(
            gtk4::gdk::FileList::static_type(),
            gtk4::gdk::DragAction::MOVE | gtk4::gdk::DragAction::COPY,
        );
        let drop_dir = desktop_dir.to_path_buf();
        let drop_positions = icon_positions.clone();
        let internal_paths_drop = internal_drag_paths.clone();

        // En Wayland el cursor lleva consigo la miniatura flotante (WidgetPaintable).
        // No movemos el widget del escritorio durante connect_motion para evitar cualquier
        // estela o duplicación semitransparente detrás del puntero.
        drop_target.connect_enter(move |_, _x, _y| gtk4::gdk::DragAction::MOVE);
        drop_target.connect_motion(move |_, _x, _y| gtk4::gdk::DragAction::MOVE);

        let active_drag_drop = active_icon_drag.clone();
        let drop_icons = icons.clone();
        let cfg_drop = current_config.clone();
        let rec_drop = recently_dropped_paths.clone();
        let sel_drop = selected_paths.clone();
        let foc_drop = focused_path.clone();
        let menu_drop = icon_context_menu.clone();

        drop_target.connect_drop(move |_, value, x, y| {
            let files = match value.get::<gtk4::gdk::FileList>() {
                Ok(files) => files,
                Err(error) => {
                    warn!(
                        "El contenido arrastrado al escritorio no es una lista de archivos: {}",
                        error
                    );
                    return false;
                }
            };

            let cfg_snapshot = cfg_drop.borrow().clone();
            let metrics = IconLayoutMetrics::from_config(&cfg_snapshot);
            let snap = cfg_snapshot.snap_to_grid;
            let align_left = cfg_snapshot.align_left;
            let rows = ((desktop_size.1 - (top_margin as i32) - 80).max(1) / metrics.cell_height())
                .max(1) as usize;

            let mut moved_any = false;
            let mut cleared_selection_for_external = false;
            let mut snap_anim_targets: HashMap<PathBuf, (f64, f64)> = HashMap::new();
            for (index, source) in files.files().into_iter().enumerate() {
                let Some(name) = source.basename() else {
                    warn!(
                        "No se pudo mover al escritorio un elemento sin nombre: {:?}",
                        source
                    );
                    continue;
                };
                let destination = gio::File::for_path(&drop_dir).child(&name);
                let shared_anchor = source
                    .path()
                    .and_then(|src_path| malus_de_common::read_drag_anchor(&src_path));
                let offset_idx = if shared_anchor.is_some() {
                    0.0
                } else {
                    (index % 4) as f64 * 24.0
                };
                if source.equal(&destination) {
                    if let Some(path) = source.path() {
                        let pointer_offset = shared_anchor
                            .or_else(|| {
                                active_drag_drop
                                    .borrow()
                                    .as_ref()
                                    .filter(|(active_path, _, _)| active_path == &path)
                                    .map(|(_, _, pointer_offset)| *pointer_offset)
                            })
                            .unwrap_or((
                                f64::from(metrics.box_width) / 2.0,
                                f64::from(metrics.box_height) / 2.0,
                            ));
                        let raw_pos = clamp_icon_position(
                            x + offset_idx,
                            y + offset_idx,
                            pointer_offset,
                            &metrics,
                            desktop_size,
                            top_margin,
                        );
                        let final_pos = if snap {
                            snap_position_to_grid(
                                raw_pos,
                                &metrics,
                                align_left,
                                desktop_size,
                                top_margin,
                            )
                        } else {
                            raw_pos
                        };
                        // Colocar primero exactamente en el punto de suelta (1:1 con la miniatura del cursor)
                        // y luego deslizar suavemente hacia la celda de la cuadrícula si `snap_to_grid` está activo.
                        if move_desktop_icon(&drop_icons, &path, raw_pos) {
                            drop_positions.borrow_mut().insert(path.clone(), final_pos);
                            internal_paths_drop.borrow_mut().insert(path.clone());
                            if snap
                                && ((final_pos.0 - raw_pos.0).abs() > 0.5
                                    || (final_pos.1 - raw_pos.1).abs() > 0.5)
                            {
                                snap_anim_targets.insert(path.clone(), final_pos);
                            }
                            moved_any = true;
                        } else if !has_desktop_icon_widget(&drop_icons, &path) {
                            // Icono traído desde la rejilla de otra pantalla: pasa a esta.
                            claim_desktop_path_for_grid(&drop_positions, &path);
                            drop_positions.borrow_mut().insert(path.clone(), final_pos);
                            moved_any = true;
                            refresh_all_desktop_grids_soon();
                        }
                    }
                    continue;
                }

                let pointer_offset = shared_anchor.unwrap_or((
                    f64::from(metrics.box_width) / 2.0,
                    f64::from(metrics.icon_size) / 2.0,
                ));
                let mut position = clamp_icon_position(
                    x + offset_idx,
                    y + offset_idx,
                    pointer_offset,
                    &metrics,
                    desktop_size,
                    top_margin,
                );
                if snap {
                    position = snap_position_to_grid(
                        position,
                        &metrics,
                        align_left,
                        desktop_size,
                        top_margin,
                    );
                }

                let is_app_shortcut = source
                    .path()
                    .as_deref()
                    .is_some_and(malus_de_common::apps::is_application_desktop_file);

                let transfer_result: Result<(), String> = if is_app_shortcut {
                    if let (Some(src_path), Some(dest_path)) = (source.path(), destination.path()) {
                        if dest_path.symlink_metadata().is_ok() {
                            if has_desktop_icon_widget(&drop_icons, &dest_path)
                                && move_desktop_icon(&drop_icons, &dest_path, position)
                            {
                                drop_positions
                                    .borrow_mut()
                                    .insert(dest_path.clone(), position);
                                internal_paths_drop.borrow_mut().insert(dest_path);
                                moved_any = true;
                                continue;
                            }
                            Err(
                                "Ya existe un acceso directo con ese nombre en el escritorio"
                                    .to_string(),
                            )
                        } else {
                            std::os::unix::fs::symlink(&src_path, &dest_path)
                                .map_err(|e| e.to_string())
                        }
                    } else {
                        Err("Ruta inválida para el acceso directo de aplicación".to_string())
                    }
                } else {
                    source
                        .move_(
                            &destination,
                            gio::FileCopyFlags::NONE,
                            gio::Cancellable::NONE,
                            None,
                        )
                        .map_err(|e| e.to_string())
                };

                match transfer_result {
                    Ok(()) => {
                        if let Some(path) = destination.path() {
                            drop_positions.borrow_mut().insert(path.clone(), position);
                            internal_paths_drop.borrow_mut().insert(path.clone());
                            rec_drop.borrow_mut().insert(path.clone());

                            if !cfg_snapshot.use_stacks {
                                if !cleared_selection_for_external {
                                    let mut sibling = drop_icons.first_child();
                                    while let Some(child) = sibling {
                                        sibling = child.next_sibling();
                                        set_desktop_icon_selected(&child, false);
                                    }
                                    sel_drop.borrow_mut().clear();
                                    cleared_selection_for_external = true;
                                }
                                sel_drop.borrow_mut().insert(path.clone());
                                *foc_drop.borrow_mut() = Some(path.clone());
                                if !has_desktop_icon_widget(&drop_icons, &path) {
                                    if let Some(item_data) = build_desktop_item_data(&path) {
                                        let mut pos_map = drop_positions.borrow_mut();
                                        render_single_icon(
                                            &drop_icons,
                                            0,
                                            rows,
                                            item_data,
                                            &metrics,
                                            &cfg_snapshot,
                                            desktop_size,
                                            &mut pos_map,
                                            &drop_positions,
                                            &internal_paths_drop,
                                            &active_drag_drop,
                                            &sel_drop,
                                            &foc_drop,
                                            &rec_drop,
                                            &menu_drop,
                                            top_margin,
                                        );
                                    }
                                }
                            }
                        }
                        moved_any = true;
                    }
                    Err(error) => {
                        warn!(
                            "No se pudo mover {:?} al escritorio {:?}: {}",
                            source, drop_dir, error
                        );
                    }
                }
            }
            if moved_any {
                if !snap_anim_targets.is_empty() {
                    let pos_for_save = drop_positions.clone();
                    animate_desktop_layout_transition_with_completion(
                        &drop_icons,
                        &snap_anim_targets,
                        180,
                        Some(Box::new(move || {
                            save_icon_positions(&pos_for_save.borrow());
                        })),
                    );
                } else {
                    save_icon_positions(&drop_positions.borrow());
                }
            }
            moved_any
        });

        overlay.add_controller(drop_target);
        overlay.add_overlay(&icons);

        // Handler IPC para accesos directos arrastrados desde Canopy al escritorio (van a la
        // pantalla principal)
        if is_primary {
            let sc_dir = desktop_dir.to_path_buf();
            let sc_positions = icon_positions.clone();
            let sc_internal = internal_drag_paths.clone();
            let sc_active_drag = active_icon_drag.clone();
            let sc_icons = icons.clone();
            let sc_cfg = current_config.clone();
            let sc_rec = recently_dropped_paths.clone();
            let sc_sel = selected_paths.clone();
            let sc_foc = focused_path.clone();
            let sc_menu = icon_context_menu.clone();
            *shortcut_handler.borrow_mut() = Some(Rc::new(move |desktop_file, drop_x, drop_y| {
                let src_path = PathBuf::from(&desktop_file);
                let Some(name) = src_path.file_name() else {
                    return;
                };
                let dest_path = sc_dir.join(name);
                let cfg_snapshot = sc_cfg.borrow().clone();
                let metrics = IconLayoutMetrics::from_config(&cfg_snapshot);
                let rows = ((desktop_size.1 - (top_margin as i32) - 80).max(1)
                    / metrics.cell_height())
                .max(1) as usize;
                let pointer_offset = (
                    f64::from(metrics.box_width) / 2.0,
                    f64::from(metrics.icon_size) / 2.0,
                );
                let mut position = clamp_icon_position(
                    drop_x,
                    drop_y,
                    pointer_offset,
                    &metrics,
                    desktop_size,
                    top_margin,
                );
                if cfg_snapshot.snap_to_grid {
                    position = snap_position_to_grid(
                        position,
                        &metrics,
                        cfg_snapshot.align_left,
                        desktop_size,
                        top_margin,
                    );
                }

                if dest_path.symlink_metadata().is_ok() {
                    if has_desktop_icon_widget(&sc_icons, &dest_path)
                        && move_desktop_icon(&sc_icons, &dest_path, position)
                    {
                        sc_positions
                            .borrow_mut()
                            .insert(dest_path.clone(), position);
                        sc_internal.borrow_mut().insert(dest_path);
                        save_icon_positions(&sc_positions.borrow());
                    }
                    return;
                }

                if let Err(err) = std::os::unix::fs::symlink(&src_path, &dest_path) {
                    warn!(
                        "No se pudo crear acceso directo en el escritorio {:?} -> {:?}: {}",
                        dest_path, src_path, err
                    );
                    return;
                }

                sc_positions
                    .borrow_mut()
                    .insert(dest_path.clone(), position);
                sc_internal.borrow_mut().insert(dest_path.clone());
                sc_rec.borrow_mut().insert(dest_path.clone());

                if !cfg_snapshot.use_stacks {
                    let mut sibling = sc_icons.first_child();
                    while let Some(child) = sibling {
                        sibling = child.next_sibling();
                        set_desktop_icon_selected(&child, false);
                    }
                    sc_sel.borrow_mut().clear();
                    sc_sel.borrow_mut().insert(dest_path.clone());
                    *sc_foc.borrow_mut() = Some(dest_path.clone());
                    if !has_desktop_icon_widget(&sc_icons, &dest_path) {
                        if let Some(item_data) = build_desktop_item_data(&dest_path) {
                            let mut pos_map = sc_positions.borrow_mut();
                            render_single_icon(
                                &sc_icons,
                                0,
                                rows,
                                item_data,
                                &metrics,
                                &cfg_snapshot,
                                desktop_size,
                                &mut pos_map,
                                &sc_positions,
                                &sc_internal,
                                &sc_active_drag,
                                &sc_sel,
                                &sc_foc,
                                &sc_rec,
                                &sc_menu,
                                top_margin,
                            );
                        }
                    }
                }
                save_icon_positions(&sc_positions.borrow());
            }));
        }

        // Monitor en tiempo real para reflejar cambios en la carpeta ~/Escritorio
        let desktop_file = gio::File::for_path(desktop_dir);
        match desktop_file.monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
            Ok(monitor) => {
                let trigger_c = trigger_refresh.clone();
                let pending_desktop_refresh: Rc<Cell<Option<glib::SourceId>>> =
                    Rc::new(Cell::new(None));
                let pending_icon_updates: Rc<RefCell<HashMap<PathBuf, glib::SourceId>>> =
                    Rc::new(RefCell::new(HashMap::new()));
                let insert_c = insert_single_icon.clone();
                let cfg_mon = current_config.clone();
                let icons_mon = icons.clone();
                let rec_mon = recently_dropped_paths.clone();
                let pos_mon = icon_positions.clone();
                let sel_mon = selected_paths.clone();
                let foc_mon = focused_path.clone();
                let internal_mon = internal_drag_paths.clone();
                let desktop_dir_mon = desktop_dir.to_path_buf();
                monitor.connect_changed(move |_, file, _other_file, event_type| {
                    let event_path = file.path();
                    if event_path.as_ref() == Some(&desktop_dir_mon) {
                        return;
                    }
                    match event_type {
                        gio::FileMonitorEvent::Deleted | gio::FileMonitorEvent::MovedOut => {
                            if let Some(ref p) = event_path {
                                if let Some(sid) = pending_icon_updates.borrow_mut().remove(p) {
                                    sid.remove();
                                }
                                let removed_widget = remove_desktop_icon_widget(&icons_mon, p);
                                let removed_pos = pos_mon.borrow_mut().remove(p).is_some();
                                sel_mon.borrow_mut().remove(p);
                                internal_mon.borrow_mut().remove(p);
                                if foc_mon.borrow().as_ref() == Some(p) {
                                    *foc_mon.borrow_mut() = None;
                                }
                                if removed_pos {
                                    save_icon_positions(&pos_mon.borrow());
                                }
                                if removed_widget || !has_desktop_icon_widget(&icons_mon, p) {
                                    return;
                                }
                            }
                        }
                        gio::FileMonitorEvent::Created
                        | gio::FileMonitorEvent::MovedIn
                        | gio::FileMonitorEvent::ChangesDoneHint
                        | gio::FileMonitorEvent::AttributeChanged
                        | gio::FileMonitorEvent::Changed => {
                            if let Some(ref p) = event_path {
                                if rec_mon.borrow_mut().remove(p) {
                                    return;
                                }
                                let cfg_snap = cfg_mon.borrow().clone();
                                if !cfg_snap.show_icons {
                                    return;
                                }
                                if has_desktop_icon_widget(&icons_mon, p) {
                                    // Si el archivo cambió tras crearse vacío (p. ej. grabación de pantalla o descarga),
                                    // reprogramar una actualización in-place de su ícono/miniatura al asentarse la escritura.
                                    let is_content_update = matches!(
                                        event_type,
                                        gio::FileMonitorEvent::ChangesDoneHint
                                            | gio::FileMonitorEvent::Changed
                                    );
                                    if is_content_update
                                        && !cfg_snap.use_stacks
                                        && p.parent() == Some(desktop_dir_mon.as_path())
                                        && fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0)
                                    {
                                        if let Some(old_id) =
                                            pending_icon_updates.borrow_mut().remove(p)
                                        {
                                            old_id.remove();
                                        }
                                        let p_upd = p.clone();
                                        let icons_upd = icons_mon.clone();
                                        let insert_upd = insert_c.clone();
                                        let map_upd = pending_icon_updates.clone();
                                        let delay_ms = if event_type
                                            == gio::FileMonitorEvent::ChangesDoneHint
                                        {
                                            120
                                        } else {
                                            350
                                        };
                                        let sid = glib::timeout_add_local_once(
                                            std::time::Duration::from_millis(delay_ms),
                                            move || {
                                                map_upd.borrow_mut().remove(&p_upd);
                                                if p_upd.symlink_metadata().is_ok() {
                                                    remove_desktop_icon_widget(&icons_upd, &p_upd);
                                                    insert_upd(&p_upd);
                                                }
                                            },
                                        );
                                        pending_icon_updates.borrow_mut().insert(p.clone(), sid);
                                    }
                                    return;
                                }
                                if !cfg_snap.use_stacks && p.parent() == Some(desktop_dir_mon.as_path()) {
                                    insert_c(p);
                                    return;
                                }
                            }
                        }
                        _ => {}
                    }
                    if let Some(old_id) = pending_desktop_refresh.take() {
                        old_id.remove();
                    }
                    let slot = pending_desktop_refresh.clone();
                    let trigger_debounced = trigger_c.clone();
                    let id = glib::timeout_add_local_once(
                        std::time::Duration::from_millis(60),
                        move || {
                            slot.set(None);
                            trigger_debounced();
                        },
                    );
                    pending_desktop_refresh.set(Some(id));
                });
                desktop_monitors.borrow_mut().push(monitor);
            }
            Err(error) => {
                warn!(
                    "No se pudo monitorear la carpeta de escritorio {:?}: {}",
                    desktop_dir, error
                );
            }
        }

        // Monitor reactivo para el archivo de configuración desktop.toml
        let config_file = gio::File::for_path(DesktopIconsConfig::config_path());
        if let Ok(cfg_monitor) =
            config_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            let cfg_holder = current_config.clone();
            let trigger_c = trigger_refresh.clone();
            cfg_monitor.connect_changed(move |_, _, _, _| {
                let new_cfg = reload_grid_config(&cfg_holder);
                let needs_rebuild = {
                    let prev = cfg_holder.borrow();
                    prev.show_icons != new_cfg.show_icons
                        || prev.icon_size != new_cfg.icon_size
                        || prev.align_left != new_cfg.align_left
                        || prev.use_stacks != new_cfg.use_stacks
                };
                *cfg_holder.borrow_mut() = new_cfg;
                if needs_rebuild {
                    trigger_c();
                }
            });
            desktop_monitors.borrow_mut().push(cfg_monitor);
        }

        let app_cfg_file = gio::File::for_path(malus_de_common::config::appearance_settings_path());
        if let Ok(app_monitor) =
            app_cfg_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            let last_hex =
                Rc::new(RefCell::new(malus_de_common::config::load_folder_tint_hex()));
            let trigger_c = trigger_refresh.clone();
            app_monitor.connect_changed(move |_, _, _, _| {
                refresh_cached_accent_color();
                let next_hex = malus_de_common::config::load_folder_tint_hex();
                if *last_hex.borrow() != next_hex {
                    *last_hex.borrow_mut() = next_hex;
                    trigger_c();
                }
            });
            desktop_monitors.borrow_mut().push(app_monitor);
        }

        let dd_cfg_file = gio::File::for_path(malus_de_common::config::DesktopDockConfig::config_path());
        if let Ok(dd_monitor) =
            dd_cfg_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            dd_monitor.connect_changed(move |_, _, _, _| {
                refresh_cached_desktop_dock_config();
            });
            desktop_monitors.borrow_mut().push(dd_monitor);
        }

        // Monitor reactivo de branches.toml (visibilidad de discos y servidores en el escritorio)
        let branches_cfg_file =
            gio::File::for_path(malus_de_common::config::BranchesConfig::config_path());
        if let Ok(br_monitor) =
            branches_cfg_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            let last_desktop_flags = Rc::new(RefCell::new({
                let c = malus_de_common::config::BranchesConfig::load();
                (
                    c.show_hard_disks_on_desktop,
                    c.show_external_disks_on_desktop,
                    c.show_optical_media_on_desktop,
                    c.show_connected_servers_on_desktop,
                    c.keep_folders_on_top_on_desktop,
                )
            }));
            let trigger_c = trigger_refresh.clone();
            br_monitor.connect_changed(move |_, _, _, _| {
                let c = malus_de_common::config::BranchesConfig::load();
                let next_flags = (
                    c.show_hard_disks_on_desktop,
                    c.show_external_disks_on_desktop,
                    c.show_optical_media_on_desktop,
                    c.show_connected_servers_on_desktop,
                    c.keep_folders_on_top_on_desktop,
                );
                if *last_desktop_flags.borrow() != next_flags {
                    *last_desktop_flags.borrow_mut() = next_flags;
                    trigger_c();
                }
            });
            desktop_monitors.borrow_mut().push(br_monitor);
        }

        // Monitor reactivo de volúmenes/montajes (discos externos, CD/DVD, servidores conectados)
        let vol_monitor = gio::VolumeMonitor::get();
        let tr_add = trigger_refresh.clone();
        vol_monitor.connect_mount_added(move |_, _| tr_add());
        let tr_rem = trigger_refresh.clone();
        vol_monitor.connect_mount_removed(move |_, _| tr_rem());
        let tr_chg = trigger_refresh.clone();
        vol_monitor.connect_mount_changed(move |_, _| tr_chg());
        unsafe {
            overlay.set_data("desktop_volume_monitor", vol_monitor);
        }
    } else {
        // Monitor secundario: menú contextual reutilizable en fondo de pantalla (0 fugas)
        let sec_popover = Popover::builder()
            .has_arrow(false)
            .autohide(true)
            .css_classes(["desktop-popover-menu"])
            .build();
        sec_popover.set_parent(&overlay);
        register_wallpaper_popover(&sec_popover);
        {
            let pop_unroot = sec_popover.downgrade();
            overlay.connect_unrealize(move |_| {
                if let Some(pop) = pop_unroot.upgrade() {
                    pop.popdown();
                    if pop.parent().is_some() {
                        pop.unparent();
                    }
                }
            });
        }

        let sec_menu = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(1)
            .margin_top(0)
            .margin_bottom(0)
            .margin_start(0)
            .margin_end(0)
            .css_classes(["desktop-context-menu"])
            .build();

        let wp_btn = create_menu_button(t("wallpaper.menu_change_wallpaper"), false);
        {
            let popover_c = sec_popover.downgrade();
            wp_btn.connect_clicked(move |_| {
                let mut cmd = std::process::Command::new("malus-de-settings");
                cmd.arg("--panel").arg("wallpaper");
                malus_de_common::config::apply_isolated_environment(&mut cmd);
                let _ = cmd.spawn();
                if let Some(pop) = popover_c.upgrade() {
                    pop.popdown();
                }
            });
        }
        sec_menu.append(&wp_btn);
        sec_popover.set_child(Some(&sec_menu));

        let bg_context = GestureClick::new();
        bg_context.set_button(3);
        let pop_sec = sec_popover.downgrade();

        bg_context.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            if let Some(pop) = pop_sec.upgrade() {
                let pointing_rect = gtk4::gdk::Rectangle::new(x as i32, y as i32, 1, 1);
                popup_desktop_menu_safely(&pop, pointing_rect);
            }
        });
        overlay.add_controller(bg_context);
    }

    (overlay, attached_key_ctrl)
}

fn resolve_wallpaper_image_path(image_path: &Option<PathBuf>) -> Option<PathBuf> {
    image_path.clone().or_else(|| {
        let config_dir = std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                std::env::var("HOME")
                    .map(|h| PathBuf::from(h).join(".config/malus-de"))
                    .unwrap_or_else(|_| PathBuf::from("/etc/malus-de"))
            });
        let candidates = [
            config_dir.join("wallpaper.png"),
            config_dir.join("wallpaper.jpg"),
            config_dir.join("wallpaper.jpeg"),
            config_dir.join("wallpaper.webp"),
            config_dir.join("wallpaper.svg"),
        ];
        candidates.into_iter().find(|p| p.exists()).or_else(|| {
            if config_dir.join(".wallpaper-gradient").exists() {
                None
            } else {
                malus_de_common::config::default_bundled_wallpaper_path()
            }
        })
    })
}

fn select_primary_monitor_index(
    monitor_list: &[gtk4::gdk::Monitor],
    displays_cfg: &DisplaysConfig,
) -> usize {
    displays_cfg
        .primary_output()
        .and_then(|cfg| {
            monitor_list.iter().position(|monitor| {
                let geo = monitor.geometry();
                cfg.matches_monitor_identity(
                    monitor.connector().as_deref(),
                    monitor.model().as_deref(),
                    monitor.description().as_deref(),
                    geo.x(),
                    geo.y(),
                )
            })
        })
        .unwrap_or(0)
}

fn main() -> Result<()> {
    init_logging("malus_de_wallpaper");
    let _ = malus_de_common::i18n::init();
    let args = Args::parse();
    info!("Iniciando Malus DE Wallpaper Daemon...");

    // Inicializar entorno aislado de Malus DE y limpiar variables residuales
    let _ = malus_de_common::config::setup_isolated_session_environment();

    // Esperar de forma activa a que el compositor esté listo y aceptando conexiones
    malus_de_common::wayland::wait_for_wayland(10);

    let app = Application::builder()
        .application_id("org.malus_de.Wallpaper")
        .build();

    let image_path = args.image;
    let desktop_dir = resolve_desktop_dir();
    let desktop_monitors = Rc::new(RefCell::new(Vec::new()));
    let wallpaper_surfaces: Rc<RefCell<Vec<WallpaperWindowSlot>>> =
        Rc::new(RefCell::new(Vec::new()));
    let parked_windows: Rc<RefCell<Vec<ApplicationWindow>>> = Rc::new(RefCell::new(Vec::new()));
    let wallpaper_cfg_monitors: Rc<RefCell<Vec<gio::FileMonitor>>> =
        Rc::new(RefCell::new(Vec::new()));
    let hold_guard: Rc<RefCell<Option<gio::ApplicationHoldGuard>>> = Rc::new(RefCell::new(None));
    let sync_handler: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let sync_handler_ipc = sync_handler.clone();
    let bg_refresh_handler: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let bg_refresh_ipc = bg_refresh_handler.clone();
    let icon_positions = Rc::new(RefCell::new(load_icon_positions()));
    let internal_drag_paths = Rc::new(RefCell::new(HashSet::new()));
    let active_icon_drag = Rc::new(RefCell::new(None));
    let shortcut_handler: DesktopShortcutHandler = Rc::new(RefCell::new(None));
    let shortcut_handler_ipc = shortcut_handler.clone();

    app.connect_startup(move |_| {
        let initial_dark = malus_de_common::config::is_dark_mode_active();
        set_is_dark_mode(initial_dark);
        refresh_cached_accent_color();
        refresh_cached_desktop_dock_config();

        // 1. Escuchar mensajes IPC del compositor (ThemeChanged, ReloadWallpaperConfig, ReloadDisplaysConfig y accesos de Canopy)
        let (tx, rx) = async_channel::unbounded::<malus_de_common::ipc::IpcMessage>();
        let shortcut_handler_rx = shortcut_handler_ipc.clone();
        let sync_handler_rx = sync_handler_ipc.clone();
        let bg_refresh_rx = bg_refresh_ipc.clone();
        glib::spawn_future_local(async move {
            while let Ok(msg) = rx.recv().await {
                match msg {
                    malus_de_common::ipc::IpcMessage::ThemeChanged { is_dark, .. } => {
                        info!("🎨 [Wallpaper] IPC ThemeChanged recibido: is_dark={}", is_dark);
                        refresh_cached_accent_color();
                        set_is_dark_mode(is_dark);
                        if let Some(ref refresh_bg) = *bg_refresh_rx.borrow() {
                            refresh_bg();
                        }
                    }
                    malus_de_common::ipc::IpcMessage::ReloadWallpaperConfig => {
                        info!("🖼 [Wallpaper] IPC ReloadWallpaperConfig recibido — actualizando fondo");
                        if let Some(ref refresh_bg) = *bg_refresh_rx.borrow() {
                            refresh_bg();
                        }
                    }
                    malus_de_common::ipc::IpcMessage::LiquidGlassOpacityChanged { opacity } => {
                        info!("✨ [Wallpaper] IPC LiquidGlassOpacityChanged recibido: opacity={:.2}", opacity);
                        refresh_cached_accent_color();
                        apply_wallpaper_liquid_glass_opacity(opacity);
                    }
                    malus_de_common::ipc::IpcMessage::ReloadDesktopDockConfig => {
                        refresh_cached_desktop_dock_config();
                    }
                    malus_de_common::ipc::IpcMessage::CreateDesktopAppShortcut {
                        desktop_file,
                        drop_x,
                        drop_y,
                    } => {
                        if let Some(ref handler) = *shortcut_handler_rx.borrow() {
                            handler(desktop_file, drop_x, drop_y);
                        }
                    }
                    malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig => {
                        info!("🖥 [Wallpaper] IPC ReloadDisplaysConfig recibido — sincronizando monitores");
                        if let Some(ref trigger) = *sync_handler_rx.borrow() {
                            trigger();
                        }
                    }
                    malus_de_common::ipc::IpcMessage::LanguageChanged { .. } => {
                        info!("🌐 [Wallpaper] IPC LanguageChanged recibido — recargando idioma");
                        malus_de_common::i18n::reload_from_disk();
                    }
                    _ => {}
                }
            }
        });

        std::thread::spawn(move || {
            let sock_path = malus_de_common::ipc::ipc_socket_path();
            loop {
                if let Ok(stream) = std::os::unix::net::UnixStream::connect(&sock_path) {
                    let reader = std::io::BufReader::new(stream);
                    for line in std::io::BufRead::lines(reader) {
                        if let Ok(line) = line {
                            if let Ok(msg) = serde_json::from_str::<malus_de_common::ipc::IpcMessage>(&line) {
                                let _ = tx.send_blocking(msg);
                            }
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        });

        // 2. Monitor fallback de GSettings (para sesiones GNOME estándar)
        let has_schema = gio::SettingsSchemaSource::default()
            .map(|s| s.lookup("org.gnome.desktop.interface", true).is_some())
            .unwrap_or(false);
        if has_schema {
            let gsettings = gio::Settings::new("org.gnome.desktop.interface");
            let bg_refresh_gs = bg_refresh_ipc.clone();
            gsettings.connect_changed(Some("color-scheme"), move |settings, _| {
                let scheme = settings.string("color-scheme");
                let to_dark = scheme.contains("dark");
                info!("🎨 [Wallpaper] GSettings color-scheme: {}", scheme);
                set_is_dark_mode(to_dark);
                if let Some(ref refresh_bg) = *bg_refresh_gs.borrow() {
                    refresh_bg();
                }
            });
            Box::leak(Box::new(gsettings));
        }

        // 3. Registrar hoja de estilo CSS
        let provider = CssProvider::new();
        provider.load_from_string(DEFAULT_GRADIENT_CSS);
        let glass_provider = CssProvider::new();
        if let Some(display) = gtk4::gdk::Display::default() {
            let icon_theme = gtk4::IconTheme::for_display(&display);
            for icon_dir in malus_de_common::apps::extra_icon_search_paths() {
                if icon_dir.is_dir() {
                    icon_theme.add_search_path(&icon_dir);
                }
            }
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_USER + 100,
            );
            gtk4::style_context_add_provider_for_display(
                &display,
                &glass_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_USER + 101,
            );
        }
        WALLPAPER_GLASS_PROVIDER.with(|cell| {
            *cell.borrow_mut() = Some(glass_provider);
        });
        apply_wallpaper_liquid_glass_opacity(malus_de_common::config::load_liquid_glass_opacity());
    });

    let monitors_hooked = Rc::new(Cell::new(false));
    app.connect_activate(move |application| {
        if hold_guard.borrow().is_none() {
            *hold_guard.borrow_mut() = Some(application.hold());
        }

        if let Some(desktop_dir) = &desktop_dir {
            info!(
                "Mostrando contenido de la carpeta de escritorio: {:?}",
                desktop_dir
            );
        } else {
            warn!("No se pudo determinar la carpeta de escritorio del usuario.");
        }

        let app_sync = application.clone();
        let image_path_sync = image_path.clone();
        let image_path_bg = image_path.clone();
        let desktop_dir_sync = desktop_dir.clone();
        let desktop_monitors_sync = desktop_monitors.clone();
        let wallpaper_surfaces_sync = wallpaper_surfaces.clone();
        let wallpaper_surfaces_bg = wallpaper_surfaces.clone();
        let parked_windows_sync = parked_windows.clone();
        let icon_positions_sync = icon_positions.clone();
        let internal_drag_sync = internal_drag_paths.clone();
        let active_drag_sync = active_icon_drag.clone();
        let shortcut_handler_sync = shortcut_handler.clone();

        let refresh_backgrounds: Rc<dyn Fn()> = Rc::new(move || {
            for slot in wallpaper_surfaces_bg.borrow().iter() {
                apply_wallpaper_to_picture(
                    &slot.picture,
                    &slot.window,
                    &image_path_bg,
                    slot.phys_w,
                    slot.phys_h,
                );
            }
        });
        let pending_bg_refresh: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let schedule_bg_refresh: Rc<dyn Fn()> = {
            let refresh_c = refresh_backgrounds.clone();
            let pending_c = pending_bg_refresh.clone();
            Rc::new(move || {
                if let Some(source) = pending_c.borrow_mut().take() {
                    source.remove();
                }
                let cb = refresh_c.clone();
                let done_c = pending_c.clone();
                let source = glib::timeout_add_local_once(
                    std::time::Duration::from_millis(60),
                    move || {
                        *done_c.borrow_mut() = None;
                        cb();
                    },
                );
                *pending_c.borrow_mut() = Some(source);
            })
        };
        *bg_refresh_handler.borrow_mut() = Some(schedule_bg_refresh.clone());

        if wallpaper_cfg_monitors.borrow().is_empty() {
            let wp_cfg_file = gio::File::for_path(WallpaperConfig::config_path());
            if let Ok(mon) =
                wp_cfg_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            {
                let sched = schedule_bg_refresh.clone();
                mon.connect_changed(move |_, _, _, _| {
                    sched();
                });
                wallpaper_cfg_monitors.borrow_mut().push(mon);
            }
        }

        let geometry_retry_count: Rc<Cell<u8>> = Rc::new(Cell::new(0));
        let sync_handler_mon = sync_handler.clone();

        let sync_windows: Rc<dyn Fn()> = Rc::new(move || {
            let displays_cfg = DisplaysConfig::load();
            let primary_cfg = displays_cfg.primary_output().cloned();
            let monitor_list: Vec<gtk4::gdk::Monitor> = gtk4::gdk::Display::default()
                .map(|display| {
                    let monitors = display.monitors();
                    (0..monitors.n_items())
                        .filter_map(|i| monitors.item(i))
                        .filter_map(|monitor| monitor.downcast::<gtk4::gdk::Monitor>().ok())
                        .filter(|monitor| monitor.is_valid())
                        .collect()
                })
                .unwrap_or_default();

            for monitor in &monitor_list {
                ensure_monitor_sync_hooks(monitor, &sync_handler_mon);
            }

            let pending_geometry = monitor_list.iter().any(|m| !monitor_geometry_ready(m));
            if pending_geometry && geometry_retry_count.get() < 10 {
                geometry_retry_count.set(geometry_retry_count.get() + 1);
                info!(
                    "⏳ [Wallpaper] Esperando geometría inicial de monitor tras hotplug (intento {}/10)",
                    geometry_retry_count.get()
                );
                if let Some(sched) = sync_handler_mon.borrow().as_ref() {
                    sched();
                }
                return;
            }
            geometry_retry_count.set(0);

            let primary_index = select_primary_monitor_index(&monitor_list, &displays_cfg);
            parked_windows_sync
                .borrow_mut()
                .retain(|w| w.surface().is_some());
            let mut prev_slots: Vec<WallpaperWindowSlot> =
                wallpaper_surfaces_sync.borrow_mut().drain(..).collect();

            if monitor_list.is_empty() {
                let mut kept_fallback: Option<WallpaperWindowSlot> = None;
                for slot in prev_slots {
                    if kept_fallback.is_none() && slot.monitor.is_none() {
                        kept_fallback = Some(slot);
                    } else {
                        close_all_registered_popovers();
                        parked_windows_sync
                            .borrow_mut()
                            .extend(park_wallpaper_slot(slot));
                    }
                }
                let fallback_slot = kept_fallback.unwrap_or_else(|| {
                    create_wallpaper_window(
                        &app_sync,
                        None,
                        &displays_cfg,
                        &image_path_sync,
                        desktop_dir_sync.as_deref(),
                        &desktop_monitors_sync,
                        &icon_positions_sync,
                        &internal_drag_sync,
                        &active_drag_sync,
                        &shortcut_handler_sync,
                        true,
                    )
                });
                wallpaper_surfaces_sync.borrow_mut().push(fallback_slot);
                return;
            }

            let mut matched_indices: Vec<Option<usize>> = Vec::with_capacity(monitor_list.len());
            let mut used_prev = vec![false; prev_slots.len()];
            for monitor in &monitor_list {
                let pos = prev_slots
                    .iter()
                    .enumerate()
                    .position(|(i, slot)| !used_prev[i] && slot.monitor.as_ref() == Some(monitor));
                if let Some(i) = pos {
                    used_prev[i] = true;
                }
                matched_indices.push(pos);
            }

            let primary_slot_changing = monitor_list
                .iter()
                .enumerate()
                .any(|(index, monitor)| {
                    let is_primary = index == primary_index;
                    let ((_, _), (dw, dh)) = monitor_target_sizes(Some(monitor), &displays_cfg);
                    match matched_indices[index].and_then(|pi| prev_slots.get(pi)) {
                        Some(slot) => slot_role_is_stale(slot, is_primary, (dw, dh)),
                        None => is_primary,
                    }
                });

            let has_removed_slots = used_prev.iter().any(|&used| !used);
            if has_removed_slots || primary_slot_changing {
                close_all_registered_popovers();
            }

            // Aparcar ventanas de monitores desconectados sin llamar a `.close()` (evita Error::InvalidSize en Smithay).
            let mut remaining_slots: Vec<Option<WallpaperWindowSlot>> =
                prev_slots.drain(..).map(Some).collect();
            for (i, used) in used_prev.iter().enumerate() {
                if !used {
                    if let Some(removed_slot) = remaining_slots[i].take() {
                        if removed_slot.is_primary {
                            desktop_monitors_sync.borrow_mut().clear();
                            *shortcut_handler_sync.borrow_mut() = None;
                        }
                        parked_windows_sync
                            .borrow_mut()
                            .extend(park_wallpaper_slot(removed_slot));
                    }
                }
            }

            if primary_slot_changing {
                for (index, _) in monitor_list.iter().enumerate() {
                    if let Some(pi) = matched_indices[index] {
                        if let Some(slot) = remaining_slots[pi].as_mut() {
                            let is_primary = index == primary_index;
                            let ((_, _), (dw, dh)) =
                                monitor_target_sizes(slot.monitor.as_ref(), &displays_cfg);
                            if slot_role_is_stale(slot, is_primary, (dw, dh)) {
                                // Los monitores compartidos y los accesos directos son de la
                                // rejilla principal: solo se sueltan si se rehace esa.
                                if slot.is_primary || is_primary {
                                    desktop_monitors_sync.borrow_mut().clear();
                                    *shortcut_handler_sync.borrow_mut() = None;
                                }
                                if let Some(old_kc) = slot.key_controller.take() {
                                    if let Some(ref icons_win) = slot.icons_window {
                                        icons_win.remove_controller(&old_kc);
                                    } else {
                                        slot.window.remove_controller(&old_kc);
                                    }
                                }
                                if let Some(old_host) = slot.role_host.take() {
                                    if let Some(ref icons_win) = slot.icons_window {
                                        icons_win.set_child(gtk4::Widget::NONE);
                                    } else {
                                        slot.root_overlay.remove_overlay(&old_host);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let mut next_slots = Vec::with_capacity(monitor_list.len());
            let had_primary_logged = primary_slot_changing
                || matched_indices
                    .get(primary_index)
                    .copied()
                    .flatten()
                    .is_none();
            if had_primary_logged {
                match (primary_cfg.as_ref(), monitor_list.get(primary_index)) {
                    (Some(cfg), Some(_)) => info!(
                        "Mostrando iconos del escritorio en la pantalla principal: {} ({})",
                        cfg.connector, cfg.name
                    ),
                    (_, Some(monitor)) => info!(
                        "No se encontró la pantalla principal configurada; usando {} para los iconos del escritorio.",
                        monitor
                            .connector()
                            .map(|name| name.to_string())
                            .unwrap_or_else(|| "la primera pantalla".to_string())
                    ),
                    (_, None) => {}
                }
            }

            for (index, monitor) in monitor_list.iter().enumerate() {
                let is_primary = index == primary_index;
                if let Some(pi) = matched_indices[index] {
                    if let Some(mut slot) = remaining_slots[pi].take() {
                        let ((phys_w, phys_h), (dw, dh)) =
                            monitor_target_sizes(Some(monitor), &displays_cfg);
                        if slot.phys_w != phys_w || slot.phys_h != phys_h {
                            slot.phys_w = phys_w;
                            slot.phys_h = phys_h;
                            apply_wallpaper_to_picture(
                                &slot.picture,
                                &slot.window,
                                &image_path_sync,
                                phys_w,
                                phys_h,
                            );
                        }
                        if slot.role_host.is_none() {
                            let use_separate =
                                desktop_dir_sync.is_some() && gtk4_layer_shell::is_supported();
                            if use_separate && slot.icons_window.is_none() {
                                slot.window.set_keyboard_mode(KeyboardMode::None);
                                slot.icons_window =
                                    Some(create_desktop_icons_layer_window(&app_sync, Some(monitor)));
                            }
                            let host_window = slot.icons_window.as_ref().unwrap_or(&slot.window);
                            let grid_positions = grid_icon_positions_for(
                                Some(monitor),
                                is_primary,
                                &icon_positions_sync,
                            );
                            let (new_host, new_kc) = populate_wallpaper_role(
                                host_window,
                                desktop_dir_sync.as_deref(),
                                (dw, dh),
                                &desktop_monitors_sync,
                                &grid_positions,
                                &internal_drag_sync,
                                &active_drag_sync,
                                &shortcut_handler_sync,
                                is_primary,
                            );
                            if let Some(ref icons_win) = slot.icons_window {
                                icons_win.set_child(Some(&new_host));
                                icons_win.present();
                            } else {
                                slot.root_overlay.add_overlay(&new_host);
                            }
                            slot.role_host = Some(new_host);
                            slot.key_controller = new_kc;
                            slot.desktop_w = dw;
                            slot.desktop_h = dh;
                            slot.is_primary = is_primary;
                            slot.top_margin = grid_top_margin(is_primary);
                        }
                        next_slots.push(slot);
                        continue;
                    }
                }

                let slot = create_wallpaper_window(
                    &app_sync,
                    Some(monitor),
                    &displays_cfg,
                    &image_path_sync,
                    desktop_dir_sync.as_deref(),
                    &desktop_monitors_sync,
                    &icon_positions_sync,
                    &internal_drag_sync,
                    &active_drag_sync,
                    &shortcut_handler_sync,
                    is_primary,
                );
                next_slots.push(slot);
            }

            *wallpaper_surfaces_sync.borrow_mut() = next_slots;
            // Los iconos de una pantalla desconectada vuelven a la principal (y al reconectarla,
            // a la suya).
            refresh_all_desktop_grids_soon();
        });

        let pending_sync: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let schedule_sync: Rc<dyn Fn()> = {
            let sync_windows_c = sync_windows.clone();
            let pending_c = pending_sync.clone();
            Rc::new(move || {
                if let Some(source) = pending_c.borrow_mut().take() {
                    source.remove();
                }
                let sync_cb = sync_windows_c.clone();
                let pending_done = pending_c.clone();
                let source = glib::timeout_add_local_once(
                    std::time::Duration::from_millis(120),
                    move || {
                        *pending_done.borrow_mut() = None;
                        sync_cb();
                    },
                );
                *pending_c.borrow_mut() = Some(source);
            })
        };

        *sync_handler.borrow_mut() = Some(schedule_sync.clone());
        sync_windows();

        if !monitors_hooked.get() {
            monitors_hooked.set(true);
            if let Some(display) = gtk4::gdk::Display::default() {
                let monitors = display.monitors();
                let schedule_mon = schedule_sync.clone();
                monitors.connect_items_changed(move |_, _, _, _| {
                    info!("🔌 [Wallpaper] Cambio en monitores GDK detectado; programando resincronización");
                    schedule_mon();
                });
            }
            // La barra de menús en las pantallas secundarias cambia el margen de sus rejillas.
            let menubar_file =
                gio::File::for_path(malus_de_common::config::MenuBarConfig::config_path());
            if let Ok(monitor) =
                menubar_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            {
                let schedule_mb = schedule_sync.clone();
                let last = Cell::new(
                    malus_de_common::config::MenuBarConfig::load().show_on_secondary_displays,
                );
                monitor.connect_changed(move |_, _, _, _| {
                    let now =
                        malus_de_common::config::MenuBarConfig::load().show_on_secondary_displays;
                    if last.replace(now) != now {
                        schedule_mb();
                    }
                });
                WALLPAPER_MENUBAR_MONITOR.with(|c| *c.borrow_mut() = Some(monitor));
            }
        }
    });

    app.run_with_args(&["malus-de-wallpaper"]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        calculate_grid_position, clamp_icon_position, desktop_dir_from_config,
        dragged_icon_position, snap_position_to_grid, IconLayoutMetrics, StackCategory,
        DESKTOP_SECONDARY_TOP_MARGIN, DESKTOP_TOP_MARGIN,
    };
    use gtk4::prelude::*;
    use malus_de_common::config::DesktopIconsConfig;
    use std::path::{Path, PathBuf};

    #[test]
    fn desktop_arrow_navigation_handles_gaps_columns_and_initial_selection() {
        let a = PathBuf::from("/desk/a.webp");
        let b = PathBuf::from("/desk/b.mp4");
        let c = PathBuf::from("/desk/c.txt");
        let d = PathBuf::from("/desk/d.pdf");
        // Columna derecha (x=2436): a en y=56, b en y=176, hueco en y=296, c en y=416
        // Columna izquierda adyacente (x=2320): d en y=176
        let items = vec![
            (a.clone(), 2436.0, 56.0),
            (b.clone(), 2436.0, 176.0),
            (c.clone(), 2436.0, 416.0),
            (d.clone(), 2320.0, 176.0),
        ];

        // Sin selección inicial en modo macOS (align_left=false), selecciona el superior derecho (a)
        assert_eq!(
            super::find_next_desktop_icon_in_direction(
                &items,
                None,
                super::DesktopNavDirection::Down,
                116.0,
                120.0,
                false,
            ),
            Some(a.clone())
        );
        // Sin selección inicial con align_left=true, selecciona la columna más a la izquierda (d)
        assert_eq!(
            super::find_next_desktop_icon_in_direction(
                &items,
                None,
                super::DesktopNavDirection::Down,
                116.0,
                120.0,
                true,
            ),
            Some(d.clone())
        );

        // Navegación vertical saltando huecos vacíos (a -> b -> c y vuelta c -> b -> a)
        assert_eq!(
            super::find_next_desktop_icon_in_direction(
                &items,
                Some(&a),
                super::DesktopNavDirection::Down,
                116.0,
                120.0,
                false,
            ),
            Some(b.clone())
        );
        assert_eq!(
            super::find_next_desktop_icon_in_direction(
                &items,
                Some(&b),
                super::DesktopNavDirection::Down,
                116.0,
                120.0,
                false,
            ),
            Some(c.clone())
        );
        assert_eq!(
            super::find_next_desktop_icon_in_direction(
                &items,
                Some(&c),
                super::DesktopNavDirection::Down,
                116.0,
                120.0,
                false,
            ),
            None
        );
        assert_eq!(
            super::find_next_desktop_icon_in_direction(
                &items,
                Some(&c),
                super::DesktopNavDirection::Up,
                116.0,
                120.0,
                false,
            ),
            Some(b.clone())
        );

        // Navegación horizontal entre columnas (misma fila y fila desplazada)
        assert_eq!(
            super::find_next_desktop_icon_in_direction(
                &items,
                Some(&b),
                super::DesktopNavDirection::Left,
                116.0,
                120.0,
                false,
            ),
            Some(d.clone())
        );
        assert_eq!(
            super::find_next_desktop_icon_in_direction(
                &items,
                Some(&c),
                super::DesktopNavDirection::Left,
                116.0,
                120.0,
                false,
            ),
            Some(d.clone())
        );
        assert_eq!(
            super::find_next_desktop_icon_in_direction(
                &items,
                Some(&d),
                super::DesktopNavDirection::Right,
                116.0,
                120.0,
                false,
            ),
            Some(b.clone())
        );
    }

    #[test]
    fn keeps_pointer_offset_and_clamps_icon_to_desktop() {
        let metrics = IconLayoutMetrics {
            icon_size: 64,
            box_width: 108,
            box_height: 112,
            spacing: 8,
        };
        assert_eq!(
            clamp_icon_position(
                150.0,
                100.0,
                (20.0, 30.0),
                &metrics,
                (800, 600),
                DESKTOP_TOP_MARGIN
            ),
            (130.0, 70.0)
        );
        assert_eq!(
            clamp_icon_position(
                -20.0,
                -30.0,
                (20.0, 30.0),
                &metrics,
                (800, 600),
                DESKTOP_TOP_MARGIN
            ),
            (16.0, DESKTOP_TOP_MARGIN)
        );
        assert_eq!(
            clamp_icon_position(
                150.7,
                100.4,
                (20.0, 30.0),
                &metrics,
                (800, 600),
                DESKTOP_TOP_MARGIN
            ),
            (131.0, 70.0)
        );
    }

    #[test]
    fn follows_drag_offset_without_shifting_the_pointer_anchor() {
        let metrics = IconLayoutMetrics {
            icon_size: 64,
            box_width: 108,
            box_height: 112,
            spacing: 8,
        };
        assert_eq!(
            dragged_icon_position(
                (130.0, 70.0),
                (20.0, 30.0),
                (15.0, -10.0),
                &metrics,
                (800, 600),
                DESKTOP_TOP_MARGIN
            ),
            (145.0, 60.0)
        );
    }

    #[test]
    fn resolves_spanish_desktop_directory_from_user_dirs() {
        let path = desktop_dir_from_config(
            "XDG_DESKTOP_DIR=\"$HOME/Escritorio\"\n",
            Path::new("/home/user"),
        );
        assert_eq!(path, PathBuf::from("/home/user/Escritorio"));
    }

    #[test]
    fn defaults_to_escritorio_when_user_dir_is_not_configured() {
        let path = desktop_dir_from_config("", Path::new("/home/user"));
        assert_eq!(path, PathBuf::from("/home/user/Escritorio"));
    }

    #[test]
    fn test_get_unique_folder_name() {
        let temp_dir = std::env::temp_dir().join("malus_test_new_folder");
        let _ = std::fs::remove_dir_all(&temp_dir);
        let _ = std::fs::create_dir_all(&temp_dir);

        let f1 = super::get_unique_folder_name(&temp_dir, "Nueva carpeta");
        assert_eq!(f1, temp_dir.join("Nueva carpeta"));
        std::fs::create_dir_all(&f1).unwrap();

        let f2 = super::get_unique_folder_name(&temp_dir, "Nueva carpeta");
        assert_eq!(f2, temp_dir.join("Nueva carpeta 2"));
        std::fs::create_dir_all(&f2).unwrap();

        let f3 = super::get_unique_folder_name(&temp_dir, "Nueva carpeta");
        assert_eq!(f3, temp_dir.join("Nueva carpeta 3"));

        let d1 = super::get_unique_text_document_name(&temp_dir, "Nuevo documento");
        assert_eq!(d1, temp_dir.join("Nuevo documento.txt"));
        std::fs::write(&d1, "").unwrap();

        let d2 = super::get_unique_text_document_name(&temp_dir, "Nuevo documento");
        assert_eq!(d2, temp_dir.join("Nuevo documento 2.txt"));

        assert_eq!(
            super::desktop_rename_selection_end("Nueva carpeta", true),
            -1
        );
        assert_eq!(
            super::desktop_rename_selection_end("Nuevo documento.txt", false),
            "Nuevo documento".chars().count() as i32
        );
        assert_eq!(super::desktop_rename_selection_end(".gitignore", false), -1);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_organize_desktop_icons_folders_first_and_alphabetical() {
        let temp_dir = std::env::temp_dir().join("malus_test_organize_desktop");
        let _ = std::fs::remove_dir_all(&temp_dir);
        let _ = std::fs::create_dir_all(&temp_dir);

        let folder_b = temp_dir.join("Carpeta B");
        let folder_a = temp_dir.join("Carpeta A");
        let file_z = temp_dir.join("archivo_z.txt");
        let file_a = temp_dir.join("archivo_a.txt");

        std::fs::create_dir_all(&folder_b).unwrap();
        std::fs::create_dir_all(&folder_a).unwrap();
        std::fs::write(&file_z, "test").unwrap();
        std::fs::write(&file_a, "test").unwrap();

        let config = DesktopIconsConfig::default();
        let icon_positions =
            std::rc::Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));

        super::organize_desktop_icons(
            &temp_dir,
            (1920, 1080),
            &config,
            &icon_positions,
            super::DesktopOrganizeBy::Name,
            DESKTOP_TOP_MARGIN,
        );

        let pos = icon_positions.borrow();
        assert_eq!(pos.len(), 4);

        // Carpetas primero (Carpeta A en slot 0, Carpeta B en slot 1, archivo_a en slot 2, archivo_z en slot 3)
        let metrics = IconLayoutMetrics::from_config(&config);
        let rows = ((1080 - (DESKTOP_TOP_MARGIN as i32) - 80).max(1) / metrics.cell_height()).max(1)
            as usize;

        let slot_0 =
            calculate_grid_position(0, rows, &metrics, false, (1920, 1080), DESKTOP_TOP_MARGIN);
        let slot_1 =
            calculate_grid_position(1, rows, &metrics, false, (1920, 1080), DESKTOP_TOP_MARGIN);
        let slot_2 =
            calculate_grid_position(2, rows, &metrics, false, (1920, 1080), DESKTOP_TOP_MARGIN);
        let slot_3 =
            calculate_grid_position(3, rows, &metrics, false, (1920, 1080), DESKTOP_TOP_MARGIN);

        assert_eq!(pos.get(&folder_a).copied(), Some(slot_0));
        assert_eq!(pos.get(&folder_b).copied(), Some(slot_1));
        assert_eq!(pos.get(&file_a).copied(), Some(slot_2));
        assert_eq!(pos.get(&file_z).copied(), Some(slot_3));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_snap_position_to_grid_mac_and_left() {
        let config = DesktopIconsConfig::default();
        let metrics = IconLayoutMetrics::from_config(&config);

        // Snap a la derecha estilo macOS
        let pos = (1800.0, 45.0);
        let snapped = snap_position_to_grid(pos, &metrics, false, (1920, 1080), DESKTOP_TOP_MARGIN);
        assert!(snapped.0 <= 1920.0 - metrics.box_width as f64);
        assert_eq!(snapped.1, DESKTOP_TOP_MARGIN);

        // Snap a la izquierda
        let pos_left = (25.0, 45.0);
        let snapped_left =
            snap_position_to_grid(pos_left, &metrics, true, (1920, 1080), DESKTOP_TOP_MARGIN);
        assert_eq!(snapped_left.0, 16.0);
        assert_eq!(snapped_left.1, DESKTOP_TOP_MARGIN);
    }

    #[test]
    fn test_snap_position_to_grid_secondary_display() {
        let config = DesktopIconsConfig::default();
        let metrics = IconLayoutMetrics::from_config(&config);

        // En pantalla secundaria no hay Top Bar, el margen superior es 16.0
        let pos = (1800.0, 5.0);
        let snapped = snap_position_to_grid(
            pos,
            &metrics,
            false,
            (1920, 1080),
            DESKTOP_SECONDARY_TOP_MARGIN,
        );
        assert!(snapped.0 <= 1920.0 - metrics.box_width as f64);
        assert_eq!(snapped.1, DESKTOP_SECONDARY_TOP_MARGIN);

        let pos_left = (25.0, 5.0);
        let snapped_left = snap_position_to_grid(
            pos_left,
            &metrics,
            true,
            (1920, 1080),
            DESKTOP_SECONDARY_TOP_MARGIN,
        );
        assert_eq!(snapped_left.0, 16.0);
        assert_eq!(snapped_left.1, DESKTOP_SECONDARY_TOP_MARGIN);
    }

    #[test]
    fn test_stack_category_categorization() {
        assert_eq!(
            StackCategory::categorize(Path::new("Captura de pantalla 2026.png"), None),
            StackCategory::Screenshots
        );
        assert_eq!(
            StackCategory::categorize(Path::new("foto.jpg"), Some("image/jpeg")),
            StackCategory::Images
        );
        assert_eq!(
            StackCategory::categorize(Path::new("informe.pdf"), Some("application/pdf")),
            StackCategory::Documents
        );
        assert_eq!(
            StackCategory::categorize(Path::new("video.mp4"), Some("video/mp4")),
            StackCategory::Videos
        );
        assert_eq!(
            StackCategory::categorize(Path::new("cancion.mp3"), Some("audio/mpeg")),
            StackCategory::Audio
        );
        assert_eq!(
            StackCategory::categorize(Path::new("main.rs"), Some("text/rust")),
            StackCategory::Code
        );
        assert_eq!(
            StackCategory::categorize(Path::new("archivo.zip"), None),
            StackCategory::Archives
        );
    }

    #[test]
    fn test_calculate_grid_position_order() {
        let config = DesktopIconsConfig::default();
        let metrics = IconLayoutMetrics::from_config(&config);
        let pos0 = calculate_grid_position(0, 5, &metrics, false, (1920, 1080), DESKTOP_TOP_MARGIN);
        let pos1 = calculate_grid_position(1, 5, &metrics, false, (1920, 1080), DESKTOP_TOP_MARGIN);
        assert_eq!(pos0.0, pos1.0); // Misma columna
        assert!(pos1.1 > pos0.1); // Siguiente fila hacia abajo
    }

    #[test]
    fn test_desktop_context_menu_css_has_acrylic_colors_for_both_themes() {
        let css = super::DEFAULT_GRADIENT_CSS;
        // Fondo oscuro acrílico de popover unificado con Top Bar
        assert!(css.contains("rgba(30, 30, 36, 0.78)"));
        // Fondo claro acrílico de popover unificado con Top Bar
        assert!(css.contains("rgba(244, 246, 250, 0.76)"));
        // Clase reactiva light-popover y selectores
        assert!(css.contains("popover.desktop-popover-menu.light-popover > contents"));
        assert!(css.contains("popover.light-popover > contents"));
        assert!(css.contains(".desktop-context-btn"));
        assert!(css.contains(".desktop-context-separator"));
        // Colores de texto oscuro (#f4f4f5 / #e4e4e7) y claro (#1d1d1f)
        assert!(css.contains("#f4f4f5"));
        assert!(css.contains("#1d1d1f"));
        // Hover azul semitransparente y altura compacta del Top Bar
        assert!(css.contains("rgba(0, 122, 255, 0.70)"));
        assert!(css.contains("padding: 3px 8px;"));
        assert!(css.contains("min-height: 24px;"));
        // Transiciones suaves de hover y activación en botones estilo macOS
        assert!(css.contains("cubic-bezier(0.16, 1, 0.3, 1)"));
        // GTK4 CSS no soporta !important ni queries @media condicionales
        assert!(!css.contains("!important"));
        assert!(!css.contains("@media"));
    }

    #[test]
    fn test_ease_out_cubic() {
        assert_eq!(super::ease_out_cubic(0.0), 0.0);
        assert_eq!(super::ease_out_cubic(1.0), 1.0);
        assert!((super::ease_out_cubic(0.5) - 0.875).abs() < 1e-6);
        assert_eq!(super::ease_out_cubic(-0.5), 0.0);
        assert_eq!(super::ease_out_cubic(1.5), 1.0);
    }

    #[test]
    fn test_desktop_drag_and_drop_macos_css_classes() {
        let css = include_str!("styles/default-gradient.css");
        assert!(css.contains(".desktop-icon.desktop-hidden-item"));
        assert!(css.contains(".desktop-icon.desktop-cut-item"));
        assert!(css.contains("opacity: 0.5;"));
        assert!(css.contains(".desktop-icon.desktop-icon-dragging"));
        assert!(css.contains("opacity: 0.0;"));
        assert!(css.contains("transition: none;"));
        assert!(css.contains(".desktop-icon.folder-drop-hover"));
        assert!(css.contains(".desktop-icon.landing"));
        assert!(css.contains("@keyframes macos-drop-landing"));
        assert!(css.contains("cubic-bezier(0.16, 1, 0.3, 1)"));
        assert!(!css.contains("!important"));
    }

    #[test]
    fn test_drag_preview_widget_paintable() {
        if gtk4::init().is_err() {
            return;
        }
        let fixed = gtk4::Fixed::new();
        let item_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        item_box.add_css_class("desktop-icon");
        item_box.add_css_class("selected");
        let lbl = gtk4::Label::new(Some("Archivo"));
        item_box.append(&lbl);
        fixed.put(&item_box, 100.0, 100.0);
        assert_eq!(
            fixed.child_transform(&item_box).map(|t| t.to_translate()),
            Some((100.0, 100.0))
        );

        let paintable = gtk4::WidgetPaintable::new(Some(&item_box));
        let src = gtk4::DragSource::new();
        src.set_icon(Some(&paintable), 35, 40);

        // Al comenzar el arrastre se desplaza fuera de pantalla (-5000)
        fixed.move_(&item_box, -5000.0, -5000.0);
        assert_eq!(
            fixed.child_transform(&item_box).map(|t| t.to_translate()),
            Some((-5000.0, -5000.0))
        );
    }

    #[test]
    fn test_calculate_organize_targets_by_kind() {
        let temp_dir = std::env::temp_dir().join("malus_test_organize_by_kind");
        let _ = std::fs::remove_dir_all(&temp_dir);
        let _ = std::fs::create_dir_all(&temp_dir);

        let folder = temp_dir.join("Subcarpeta");
        let txt_file = temp_dir.join("documento.txt");
        let jpg_file = temp_dir.join("imagen.jpg");

        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&txt_file, "texto").unwrap();
        std::fs::write(&jpg_file, "foto").unwrap();

        let config = DesktopIconsConfig::default();
        let targets = super::calculate_organize_targets(
            &temp_dir,
            (1920, 1080),
            &config,
            super::DesktopOrganizeBy::Kind,
            DESKTOP_TOP_MARGIN,
        );

        assert_eq!(targets.len(), 3);
        let metrics = IconLayoutMetrics::from_config(&config);
        let rows = ((1080 - (DESKTOP_TOP_MARGIN as i32) - 80).max(1) / metrics.cell_height()).max(1)
            as usize;

        let slot_0 =
            calculate_grid_position(0, rows, &metrics, false, (1920, 1080), DESKTOP_TOP_MARGIN);
        let slot_1 =
            calculate_grid_position(1, rows, &metrics, false, (1920, 1080), DESKTOP_TOP_MARGIN);
        let slot_2 =
            calculate_grid_position(2, rows, &metrics, false, (1920, 1080), DESKTOP_TOP_MARGIN);

        // Subcarpeta primero (slot 0), luego jpg (slot 1 por orden alfabético de extensión), luego txt (slot 2)
        assert_eq!(targets.get(&folder).copied(), Some(slot_0));
        assert_eq!(targets.get(&jpg_file).copied(), Some(slot_1));
        assert_eq!(targets.get(&txt_file).copied(), Some(slot_2));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_truncate_desktop_name() {
        // 1. Archivo corto: no se corta
        let short = super::truncate_desktop_name("Notas.txt", 24);
        assert_eq!(short, "Notas.txt");

        // 2. Archivo largo con extensión: corta por el centro y preserva la extensión
        let long_file =
            super::truncate_desktop_name("Documento_De_Investigacion_Final_2026.pdf", 24);
        assert!(long_file.contains('…'));
        assert!(long_file.ends_with(".pdf"));
        assert!(long_file.chars().count() <= 24);

        // 3. Extensión compuesta .tar.gz: preserva la extensión completa
        let tar_file = super::truncate_desktop_name("malus_de_backup_noviembre_2026.tar.gz", 24);
        assert!(tar_file.contains('…'));
        assert!(tar_file.ends_with(".tar.gz"));
        assert!(tar_file.chars().count() <= 24);

        // 4. Carpeta larga sin extensión: divide equitativamente por el centro
        let long_folder =
            super::truncate_desktop_name("Carpeta con fotos de las vacaciones 2026", 24);
        assert!(long_folder.contains('…'));
        assert!(long_folder.starts_with("Carpeta"));
        assert!(long_folder.ends_with("2026"));
        assert!(long_folder.chars().count() <= 24);

        // 5. Caracteres UTF-8 multibyte (español, acentos, eñe)
        let utf8_file =
            super::truncate_desktop_name("Diseño_gráfico_año_2026_españa_final.png", 24);
        assert!(utf8_file.contains('…'));
        assert!(utf8_file.ends_with(".png"));
        assert!(utf8_file.chars().count() <= 24);
    }

    #[test]
    fn test_resolve_desktop_icon_paintable() {
        if gtk4::init().is_err() {
            return;
        }
        let paintable = super::resolve_desktop_icon_paintable(
            Path::new("/dummy/nonexistent.png"),
            None,
            None,
            48,
        );
        let src = gtk4::DragSource::new();
        if let Some(ref p) = paintable {
            src.set_icon(Some(p), 24, 24);
        }
    }

    #[test]
    fn test_compute_cover_crop_geometry_and_gradient_texture() {
        assert_eq!(
            super::compute_cover_crop_geometry(3840, 2160, 1920, 1080),
            (1920, 1080, 0, 0)
        );
        assert_eq!(
            super::compute_cover_crop_geometry(2000, 1000, 1920, 1080),
            (2160, 1080, 120, 0)
        );
        assert_eq!(
            super::compute_cover_crop_geometry(1000, 2000, 1920, 1080),
            (1920, 3840, 0, 1380)
        );
        let tex = super::build_aurora_gradient_texture(64, 36, true)
            .expect("Debe poder pre-rasterizar el fondo degradado");
        assert_eq!(tex.width(), 64);
        assert_eq!(tex.height(), 36);
    }
}

#[cfg(test)]
mod squircle_thumb_tests {
    use super::*;

    #[test]
    fn clip_makes_corners_transparent_and_keeps_center_opaque() {
        let (w, h) = (64usize, 64usize);
        let mut rgba = vec![255u8; w * h * 4];
        apply_thumb_squircle_clip_rgba(&mut rgba, w, h, thumb_squircle_radius(64, 64));
        assert_eq!(rgba[3], 0);
        assert_eq!(rgba[((h / 2) * w + w / 2) * 4 + 3], 255);
        assert_eq!(rgba[(w / 2) * 4 + 3], 255);
    }

    #[test]
    fn desktop_clipboard_cut_and_copy_roundtrip() {
        let dir = std::env::temp_dir().join("malus_wallpaper_clipboard_test");
        let _ = std::fs::remove_dir_all(&dir);
        let src_dir = dir.join("src");
        let dest_dir = dir.join("dest");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dest_dir).unwrap();

        let file = src_dir.join("nota.txt");
        std::fs::write(&file, "hola escritorio").unwrap();

        let encoded = encode_gnome_copied_files(&DesktopClipboardAction::Cut, &[file.clone()]);
        let parsed = parse_gnome_copied_files(&encoded).unwrap();
        assert_eq!(parsed.action, DesktopClipboardAction::Cut);
        assert_eq!(parsed.paths, vec![file.clone()]);

        malus_de_common::i18n::set_language(malus_de_common::i18n::Language::Es);
        let copied = paste_desktop_payload_into(
            &DesktopClipboardPayload {
                action: DesktopClipboardAction::Copy,
                paths: vec![file.clone()],
            },
            &src_dir,
        );
        assert_eq!(copied, vec![src_dir.join("nota copia.txt")]);
        assert!(src_dir.join("nota copia.txt").is_file());

        let moved = paste_desktop_payload_into(&parsed, &dest_dir);
        assert_eq!(moved, vec![dest_dir.join("nota.txt")]);
        assert!(!file.exists());
        assert!(dest_dir.join("nota.txt").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slot_role_rebuild_detects_primary_flip_and_desktop_resize() {
        assert!(!super::slot_needs_role_rebuild(
            true,
            (2560, 1440),
            true,
            (2560, 1440)
        ));
        assert!(super::slot_needs_role_rebuild(
            false,
            (1920, 1080),
            false,
            (2560, 1440)
        ));
        assert!(super::slot_needs_role_rebuild(
            false,
            (1920, 1080),
            true,
            (1920, 1080)
        ));
        assert!(super::slot_needs_role_rebuild(
            true,
            (2560, 1440),
            true,
            (1920, 1080)
        ));
    }

    #[test]
    fn wallpaper_binary_cache_roundtrip_and_key_uniqueness() {
        let dir = std::env::temp_dir().join("malus_wallpaper_cache_test");
        let _ = std::fs::remove_dir_all(&dir);
        let cache_file = dir.join(super::wallpaper_cache_filename(
            Path::new("/tmp/bg.jpg"),
            1700000000,
            12345,
            9999,
            4,
            2,
            "fill",
        ));
        let other_name = super::wallpaper_cache_filename(
            Path::new("/tmp/bg.jpg"),
            1700000001,
            12345,
            9999,
            4,
            2,
            "fill",
        );
        assert_ne!(
            cache_file.file_name().unwrap().to_string_lossy(),
            other_name
        );

        let pixels: Vec<u8> = (0..(4 * 2 * 4)).map(|i| (i * 7) as u8).collect();
        super::save_cached_wallpaper_bytes(&cache_file, 4, 2, &pixels);
        let loaded = super::load_cached_wallpaper_bytes(&cache_file).unwrap();
        assert_eq!(loaded, (4, 2, pixels));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shared_icon_context_menu_updates_labels_and_has_no_popover_cycle() {
        if gtk4::init().is_err() {
            return;
        }
        let btn = super::create_menu_button("Usar Pilas", false);
        super::set_menu_button_label(&btn, "✓ Usar Pilas");
        let overlay = btn
            .child()
            .and_then(|w| w.downcast::<gtk4::Overlay>().ok())
            .expect("squircle overlay child");
        let mut found = false;
        let mut c = overlay.first_child();
        while let Some(w) = c {
            c = w.next_sibling();
            if let Some(lbl) = w.downcast_ref::<gtk4::Label>() {
                assert_eq!(lbl.label().as_str(), "✓ Usar Pilas");
                found = true;
            }
        }
        assert!(found);

        let host_overlay = gtk4::Overlay::new();
        let fixed = gtk4::Fixed::new();
        let selected = std::rc::Rc::new(std::cell::RefCell::new(std::collections::HashSet::new()));
        let menu = super::DesktopIconContextMenu::new(&host_overlay, &fixed, &selected);
        let pop_weak = menu.popover.downgrade();
        assert!(pop_weak.upgrade().is_some());
        menu.popover.unparent();
        drop(menu);
        assert!(
            pop_weak.upgrade().is_none(),
            "El Popover del menú contextual de iconos quedó retenido por un ciclo de referencias"
        );
    }

    #[test]
    fn physical_target_size_uses_configured_output_resolution_on_fractional_scale() {
        let mut cfg = malus_de_common::config::DisplaysConfig::default();
        cfg.outputs = vec![malus_de_common::config::DisplayOutputConfig {
            connector: "DP-1".to_string(),
            name: "LG Ultra HD".to_string(),
            width: 3840,
            height: 2160,
            refresh_rate: 60.0,
            x: 0,
            y: 433,
            scale: 1.5,
            primary: true,
            brightness: 100.0,
            diagonal_inches: Some(27.0),
            modes: vec![],
        }];
        // GDK reporta geometría lógica 2560x1440 con scale_factor entero 2 (5120x2880),
        // pero el buffer físico real es 3840x2160.
        assert_eq!(
            super::resolve_physical_target_size(
                Some("DP-1"),
                Some("LG Ultra HD"),
                None,
                0,
                433,
                2560,
                1440,
                2,
                &cfg,
            ),
            (3840, 2160)
        );
        // Sin coincidencia en DisplaysConfig, usa geometría * scale_factor.
        assert_eq!(
            super::resolve_physical_target_size(
                Some("HDMI-A-9"),
                None,
                None,
                0,
                0,
                1920,
                1080,
                1,
                &cfg,
            ),
            (1920, 1080)
        );
    }

    #[test]
    fn desktop_typeahead_matches_prefix_accents_and_cycles() {
        let items: Vec<String> = vec!["Árbol.png", "Captura1.png", "Captura2.png", "Notas.txt"]
            .into_iter()
            .map(String::from)
            .collect();

        let mut ta = super::DesktopTypeAhead::new();
        assert_eq!(ta.step('a', &items, None), Some(0));
        assert_eq!(ta.step('r', &items, Some("Árbol.png")), Some(0));

        ta.clear();
        assert_eq!(ta.step('c', &items, None), Some(1));
        assert_eq!(ta.step('c', &items, Some("Captura1.png")), Some(2));
        assert_eq!(ta.step('c', &items, Some("Captura2.png")), Some(1));

        assert_eq!(ta.step('n', &items, Some("Captura1.png")), Some(3));
    }

    #[test]
    fn find_first_free_grid_index_avoids_occupied_slots() {
        let cfg = malus_de_common::config::DesktopIconsConfig {
            icon_size: 64,
            align_left: false,
            ..Default::default()
        };
        let metrics = super::IconLayoutMetrics::from_config(&cfg);
        let desktop_size = (2560, 1440);
        let top_margin = super::DESKTOP_TOP_MARGIN;
        let rows = ((desktop_size.1 - (top_margin as i32) - 80).max(1) / metrics.cell_height())
            .max(1) as usize;

        let mut occupied = HashMap::new();
        let p0 = super::calculate_grid_position(0, rows, &metrics, false, desktop_size, top_margin);
        let p3 = super::calculate_grid_position(3, rows, &metrics, false, desktop_size, top_margin);
        let p4 = super::calculate_grid_position(4, rows, &metrics, false, desktop_size, top_margin);
        occupied.insert(PathBuf::from("/tmp/a.webp"), p0);
        occupied.insert(PathBuf::from("/tmp/b.txt"), p3);
        occupied.insert(PathBuf::from("/tmp/c.txt"), p4);

        // Con 3 elementos ocupando 0, 3 y 4, la primera celda libre debe ser 1 (no 3 como hacía len()).
        assert_eq!(
            super::find_first_free_grid_index(
                &occupied,
                rows,
                &metrics,
                false,
                desktop_size,
                top_margin
            ),
            1
        );
    }
}

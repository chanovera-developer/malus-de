//! Imágenes en memoria: lectura de todos los formatos, edición y escritura.
//!
//! Lectura, por orden: gdk-pixbuf (que en Fedora 45 pasa por glycin: PNG, JPEG, HEIC, AVIF,
//! JPEG XL, WebP, TIFF, EXR, SVG…), ffmpeg aislado (PSD, PICT, SGI, JPEG 2000, PCX, TGA…) y los
//! lectores propios para lo que ninguno conoce (ICNS, RAW, MacPaint, QTIF, fax).

use crate::formats::Format;
use crate::geom::Rect;
use crate::{Error, Result};
use gdk_pixbuf::prelude::*;
use gdk_pixbuf::{Colorspace, InterpType, Pixbuf, PixbufLoader};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

/// Tope de píxeles: 200 MP (un escaneo A2 a 600 ppp) son 800 MB.
const MAX_PIXELS: usize = 200_000_000;
/// Cuadros de una animación que se abren como páginas.
const MAX_FRAMES: usize = 400;

/// Imagen BGRA de 8 bits, sin premultiplicar y en sRGB.
#[derive(Clone)]
pub struct Raster {
    pub width: usize,
    pub height: usize,
    pub px: Arc<Vec<u8>>,
    /// Píxeles por pulgada declarados (72 si no dice nada).
    pub dpi: f64,
    /// Píxeles guardados por píxel lógico: 1, salvo en lo que era vectorial (SVG).
    pub density: f64,
    pub has_alpha: bool,
    /// Perfil de origen, para el inspector y para «Asignar perfil».
    pub icc: Option<Arc<Vec<u8>>>,
}

impl std::fmt::Debug for Raster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Raster({}×{})", self.width, self.height)
    }
}

/// Una imagen del archivo (cuadro de un GIF, página de un TIFF, tamaño de un icono).
#[derive(Clone, Debug)]
pub struct Frame {
    pub image: Raster,
    pub label: Option<String>,
}

impl Raster {
    pub fn new(width: usize, height: usize, px: Vec<u8>) -> Self {
        debug_assert_eq!(px.len(), width * height * 4);
        let has_alpha = px.chunks_exact(4).any(|p| p[3] != 255);
        Self { width, height, px: Arc::new(px), dpi: 72.0, density: 1.0, has_alpha, icc: None }
    }

    /// Mismos datos con otros píxeles: conserva resolución y perfil.
    fn with(&self, width: usize, height: usize, px: Vec<u8>) -> Self {
        Self { dpi: self.dpi, density: self.density, icc: self.icc.clone(), ..Self::new(width, height, px) }
    }

    pub fn filled(width: usize, height: usize, bgra: [u8; 4]) -> Self {
        Self::new(width, height, bgra.repeat(width * height))
    }

    /// Tamaño con el que se ve al 100 %.
    pub fn logical(&self) -> (f64, f64) {
        (self.width as f64 / self.density, self.height as f64 / self.density)
    }

    pub fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.width + x) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }

    // ---- gdk-pixbuf y cairo ----

    pub fn from_pixbuf(pb: &Pixbuf) -> Self {
        let (w, h, n, stride) = (pb.width() as usize, pb.height() as usize, pb.n_channels() as usize, pb.rowstride() as usize);
        let bytes = pb.read_pixel_bytes();
        let mut px = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for p in bytes[y * stride..y * stride + w * n].chunks_exact(n) {
                px.extend([p[2], p[1], p[0], if n == 4 { p[3] } else { 255 }]);
            }
        }
        Self::new(w, h, px)
    }

    pub fn to_pixbuf(&self) -> Pixbuf {
        let n = if self.has_alpha { 4 } else { 3 };
        let mut out = Vec::with_capacity(self.width * self.height * n);
        for p in self.px.chunks_exact(4) {
            out.extend([p[2], p[1], p[0]]);
            if self.has_alpha {
                out.push(p[3]);
            }
        }
        let bytes = glib::Bytes::from_owned(out);
        Pixbuf::from_bytes(&bytes, Colorspace::Rgb, self.has_alpha, 8, self.width as i32, self.height as i32, (self.width * n) as i32)
    }

    pub fn to_surface(&self) -> Result<cairo::ImageSurface> {
        let mut px = (*self.px).clone();
        if self.has_alpha {
            for p in px.chunks_exact_mut(4) {
                let a = u32::from(p[3]);
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * a + 127) / 255) as u8;
                }
            }
        }
        cairo::ImageSurface::create_for_data(px, cairo::Format::ARgb32, self.width as i32, self.height as i32, self.width as i32 * 4)
            .map_err(Error::new)
    }

    pub fn from_surface(mut s: cairo::ImageSurface) -> Result<Self> {
        s.flush();
        let (w, h, stride) = (s.width() as usize, s.height() as usize, s.stride() as usize);
        let opaque = s.format() == cairo::Format::Rgb24;
        let data = s.data().map_err(Error::new)?;
        let mut px = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for p in data[y * stride..y * stride + w * 4].chunks_exact(4) {
                let a = if opaque { 255 } else { p[3] };
                let un = |c: u8| if a == 0 || a == 255 { c } else { ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8 };
                px.extend([un(p[0]), un(p[1]), un(p[2]), a]);
            }
        }
        drop(data);
        Ok(Self::new(w, h, px))
    }

    // ---- Edición ----

    pub fn rotated(&self, turns: u8) -> Self {
        let (w, h) = (self.width, self.height);
        let (nw, nh) = if turns % 2 == 1 { (h, w) } else { (w, h) };
        if turns.is_multiple_of(4) {
            return self.clone();
        }
        let mut px = vec![0u8; self.px.len()];
        for (i, p) in self.px.chunks_exact(4).enumerate() {
            let (x, y) = (i % w, i / w);
            let (nx, ny) = match turns % 4 {
                1 => (h - 1 - y, x),
                2 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            let o = (ny * nw + nx) * 4;
            px[o..o + 4].copy_from_slice(p);
        }
        self.with(nw, nh, px)
    }

    pub fn flipped(&self, horizontal: bool) -> Self {
        let row = self.width * 4;
        let mut px = Vec::with_capacity(self.px.len());
        if horizontal {
            for r in self.px.chunks_exact(row) {
                r.chunks_exact(4).rev().for_each(|p| px.extend_from_slice(p));
            }
        } else {
            self.px.chunks_exact(row).rev().for_each(|r| px.extend_from_slice(r));
        }
        self.with(self.width, self.height, px)
    }

    /// Recorta a un rectángulo en píxeles.
    pub fn cropped(&self, r: Rect) -> Option<Self> {
        let r = r.intersect(&Rect::new(0.0, 0.0, self.width as f64, self.height as f64))?;
        let (x0, y0) = (r.x.round() as usize, r.y.round() as usize);
        let (w, h) = ((r.w.round() as usize).min(self.width - x0), (r.h.round() as usize).min(self.height - y0));
        if w == 0 || h == 0 {
            return None;
        }
        let mut px = Vec::with_capacity(w * h * 4);
        for y in y0..y0 + h {
            let o = (y * self.width + x0) * 4;
            px.extend_from_slice(&self.px[o..o + w * 4]);
        }
        Some(self.with(w, h, px))
    }

    pub fn resized(&self, w: usize, h: usize) -> Self {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == (self.width, self.height) {
            return self.clone();
        }
        let interp = if w < self.width { InterpType::Hyper } else { InterpType::Bilinear };
        match self.to_pixbuf().scale_simple(w as i32, h as i32, interp) {
            Some(pb) => {
                let mut out = Self::from_pixbuf(&pb);
                out.dpi = self.dpi;
                out.density = self.density * w as f64 / self.width as f64;
                out.icc.clone_from(&self.icc);
                out
            }
            None => self.clone(),
        }
    }

    /// Sobre blanco, sin transparencia.
    pub fn flattened(&self) -> Self {
        if !self.has_alpha {
            return self.clone();
        }
        let mut px = (*self.px).clone();
        for p in px.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * a + 255 * (255 - a) + 127) / 255) as u8;
            }
            p[3] = 255;
        }
        self.with(self.width, self.height, px)
    }

    /// Multiplica la opacidad por la máscara (0–255, un byte por píxel).
    pub fn masked(&self, mask: &[u8]) -> Self {
        let mut px = (*self.px).clone();
        for (p, &m) in px.chunks_exact_mut(4).zip(mask) {
            p[3] = ((u32::from(p[3]) * u32::from(m) + 127) / 255) as u8;
        }
        self.with(self.width, self.height, px)
    }

    pub fn adjusted(&self, a: &Adjust) -> Self {
        if *a == Adjust::default() {
            return self.clone();
        }
        let lut = a.tone_curve();
        let sat = 1.0 + a.saturation as f32;
        let (temp, tint, sepia) = (a.temperature as f32 * 0.18, a.tint as f32 * 0.12, a.sepia as f32);
        let mut px = if a.sharpness.abs() > 0.001 { self.sharpened(a.sharpness as f32) } else { (*self.px).clone() };
        parallel_rows(&mut px, self.width * 4, |row, _| {
            for p in row.chunks_exact_mut(4) {
                let mut b = lut[usize::from(p[0])];
                let mut g = lut[usize::from(p[1])];
                let mut r = lut[usize::from(p[2])];
                r *= 1.0 + temp + tint * 0.5;
                b *= 1.0 - temp + tint * 0.5;
                g *= 1.0 - tint;
                let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                r = y + (r - y) * sat;
                g = y + (g - y) * sat;
                b = y + (b - y) * sat;
                if sepia > 0.0 {
                    r += (y * 1.07 + 0.02 - r) * sepia;
                    g += (y * 0.86 - g) * sepia;
                    b += (y * 0.62 - b) * sepia;
                }
                p[0] = (b * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
                p[1] = (g * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
                p[2] = (r * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            }
        });
        self.with(self.width, self.height, px)
    }

    /// Máscara de enfoque (positiva) o suavizado (negativa) con un desenfoque de 3 × 3.
    fn sharpened(&self, amount: f32) -> Vec<u8> {
        let (w, h) = (self.width, self.height);
        let src = self.px.clone();
        let mut out = (*src).clone();
        parallel_rows(&mut out, w * 4, |row, y| {
            let (up, down) = (y.saturating_sub(1), (y + 1).min(h - 1));
            for x in 0..w {
                let (l, r) = (x.saturating_sub(1), (x + 1).min(w - 1));
                for c in 0..3 {
                    let at = |x: usize, y: usize| f32::from(src[(y * w + x) * 4 + c]);
                    let blur = (at(l, up) + at(x, up) * 2.0 + at(r, up) + at(l, y) * 2.0 + at(x, y) * 4.0 + at(r, y) * 2.0 + at(l, down) + at(x, down) * 2.0 + at(r, down)) / 16.0;
                    let v = at(x, y);
                    row[x * 4 + c] = (v + (v - blur) * amount * 2.5).clamp(0.0, 255.0) as u8;
                }
            }
        });
        out
    }

    /// Histogramas de rojo, verde y azul.
    pub fn histogram(&self) -> [[u32; 256]; 3] {
        let mut h = [[0u32; 256]; 3];
        let step = (self.width * self.height / 400_000).max(1);
        for p in self.px.chunks_exact(4).step_by(step) {
            if p[3] > 0 {
                h[0][usize::from(p[2])] += 1;
                h[1][usize::from(p[1])] += 1;
                h[2][usize::from(p[0])] += 1;
            }
        }
        h
    }

    /// Niveles automáticos: recorta el 0,5 % más oscuro y más claro.
    pub fn auto_levels(&self) -> (f64, f64) {
        let h = self.histogram();
        let lum: Vec<u32> = (0..256).map(|i| h[0][i] + h[1][i] + h[2][i]).collect();
        let cut = lum.iter().map(|&v| u64::from(v)).sum::<u64>() / 200;
        let edge = |mut it: Box<dyn Iterator<Item = usize>>| {
            let mut sum = 0;
            it.find(|&i| {
                sum += u64::from(lum[i]);
                sum > cut
            })
        };
        let lo = edge(Box::new(0..256)).unwrap_or(0) as f64 / 255.0;
        let hi = edge(Box::new((0..256).rev())).unwrap_or(255) as f64 / 255.0;
        if hi - lo < 0.05 { (0.0, 1.0) } else { (lo, hi) }
    }

    // ---- Escritura ----

    pub fn encode_png(&self) -> Result<Vec<u8>> {
        let dpi = format!("{}", self.dpi.round().max(1.0));
        self.to_pixbuf()
            .save_to_bufferv("png", &[("x-dpi", &dpi), ("y-dpi", &dpi)])
            .or_else(|_| self.to_pixbuf().save_to_bufferv("png", &[]))
            .map_err(Error::new)
    }

    pub fn encode_jpeg(&self, quality: u8) -> Result<Vec<u8>> {
        let q = quality.clamp(1, 100).to_string();
        let dpi = format!("{}", self.dpi.round().max(1.0));
        let pb = self.flattened().to_pixbuf();
        pb.save_to_bufferv("jpeg", &[("quality", &q), ("x-dpi", &dpi), ("y-dpi", &dpi)])
            .or_else(|_| pb.save_to_bufferv("jpeg", &[("quality", &q)]))
            .map_err(Error::new)
    }

    pub fn encode(&self, to: ImageFormat, quality: u8) -> Result<Vec<u8>> {
        let q = f64::from(quality.clamp(1, 100));
        let s = |v: &str| v.to_string();
        match to {
            ImageFormat::Png => self.encode_png(),
            ImageFormat::Jpeg => self.encode_jpeg(quality),
            ImageFormat::Heic => crate::heif::encode(self, quality),
            ImageFormat::Tiff => self.ffmpeg(&[s("-c:v"), s("tiff"), s("-compression_algo"), s("lzw"), s("-dpi"), format!("{}", self.dpi.round() as i64)], "image2pipe", "rgba"),
            // Con «1» es sin pérdida; el resto es la relación de compresión.
            ImageFormat::Jpeg2000 => {
                let ratio = if q >= 100.0 { 1.0 } else { 1.0 + (100.0 - q) * 0.6 };
                self.flattened().ffmpeg(&[s("-c:v"), s("libopenjpeg"), s("-compression_level"), format!("{ratio:.1}")], "image2pipe", "rgb24")
            }
            ImageFormat::OpenExr => self.ffmpeg(&[s("-c:v"), s("exr"), s("-compression"), s("zip16"), s("-gamma"), s("2.2")], "image2pipe", "gbrapf32le"),
            ImageFormat::WebP => self.ffmpeg(&[s("-c:v"), s("libwebp"), s("-quality"), format!("{q}"), s("-lossless"), s(if q >= 100.0 { "1" } else { "0" })], "webp", "bgra"),
            ImageFormat::Avif => self.flattened().ffmpeg(
                &[s("-c:v"), s("libaom-av1"), s("-still-picture"), s("1"), s("-cpu-used"), s("6"), s("-crf"), format!("{}", ((100.0 - q) * 0.55) as i64), s("-b:v"), s("0")],
                "avif",
                "yuv444p",
            ),
            ImageFormat::Jxl => self.ffmpeg(&[s("-c:v"), s("libjxl"), s("-distance"), format!("{:.2}", (100.0 - q) * 0.12)], "image2pipe", if self.has_alpha { "rgba" } else { "rgb24" }),
            ImageFormat::Gif => self.ffmpeg(&[s("-vf"), s("split[a][b];[a]palettegen[p];[b][p]paletteuse")], "gif", ""),
            ImageFormat::Bmp => self.to_pixbuf().save_to_bufferv("bmp", &[]).or_else(|_| self.ffmpeg(&[s("-c:v"), s("bmp")], "image2pipe", "bgra")).map_err(Error::new),
        }
    }

    /// Codifica con ffmpeg. Los contenedores que vuelven atrás al escribir no caben por una
    /// tubería: la salida va a un archivo de una carpeta privada.
    pub fn ffmpeg(&self, codec: &[String], muxer: &str, pix_fmt: &str) -> Result<Vec<u8>> {
        let dir = malus_de_common::sandbox::create_staging_dir(&std::env::temp_dir(), "malus_preview_enc").map_err(Error::new)?;
        let out = dir.join("salida");
        let run = || -> Result<Vec<u8>> {
            let mut cmd = Command::new("ffmpeg");
            cmd.args(["-nostdin", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "bgra", "-s"])
                .arg(format!("{}x{}", self.width, self.height))
                .args(["-i", "-"])
                .args(codec);
            if !pix_fmt.is_empty() {
                cmd.args(["-pix_fmt", pix_fmt]);
            }
            let mut child = cmd
                .args(["-frames:v", "1", "-f", muxer])
                .arg(&out)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| Error::new(format!("ffmpeg: {e}")))?;
            // Si ffmpeg se niega, cierra la entrada antes: el motivo llega por stderr.
            let _ = child.stdin.take().map(|mut i| i.write_all(&self.px));
            let done = child.wait_with_output().map_err(Error::new)?;
            if !done.status.success() {
                return Err(Error::new(String::from_utf8_lossy(&done.stderr).lines().last().unwrap_or("ffmpeg").to_string()));
            }
            std::fs::read(&out).map_err(Error::new)
        };
        let res = run();
        let _ = std::fs::remove_dir_all(&dir);
        res
    }
}

/// Reparte las filas entre los núcleos.
pub fn parallel_rows(px: &mut [u8], stride: usize, f: impl Fn(&mut [u8], usize) + Sync) {
    if stride == 0 || px.is_empty() {
        return;
    }
    let rows = px.len() / stride;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(rows.div_ceil(32)).max(1);
    let per = rows.div_ceil(threads);
    std::thread::scope(|s| {
        for (t, part) in px.chunks_mut(per * stride).enumerate() {
            let f = &f;
            s.spawn(move || part.chunks_exact_mut(stride).enumerate().for_each(|(i, row)| f(row, t * per + i)));
        }
    });
}

/// «Ajustar color…». Todo de −1 a 1 salvo los niveles y el sepia, de 0 a 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adjust {
    pub black: f64,
    pub white: f64,
    pub gamma: f64,
    pub exposure: f64,
    pub contrast: f64,
    pub highlights: f64,
    pub shadows: f64,
    pub saturation: f64,
    pub temperature: f64,
    pub tint: f64,
    pub sepia: f64,
    pub sharpness: f64,
}

impl Default for Adjust {
    fn default() -> Self {
        Self {
            black: 0.0,
            white: 1.0,
            gamma: 0.0,
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            saturation: 0.0,
            temperature: 0.0,
            tint: 0.0,
            sepia: 0.0,
            sharpness: 0.0,
        }
    }
}

impl Adjust {
    /// Niveles, exposición, luces, sombras y contraste en una sola tabla.
    fn tone_curve(&self) -> [f32; 256] {
        std::array::from_fn(|i| {
            let mut v = ((i as f64 / 255.0 - self.black) / (self.white - self.black).max(0.01)).clamp(0.0, 1.0);
            v = v.powf(2f64.powf(-self.gamma));
            v = (v * 2f64.powf(self.exposure * 1.5)).min(1.0);
            v += self.shadows * 0.45 * (1.0 - v).powi(3) * v.sqrt();
            v += self.highlights * 0.45 * v.powi(3) * (1.0 - v).max(0.0).sqrt();
            let k = 1.0 + self.contrast * if self.contrast > 0.0 { 1.2 } else { 0.8 };
            v = (v - 0.5) * k + 0.5;
            v.clamp(0.0, 1.0) as f32
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Heic,
    Jpeg,
    Jpeg2000,
    OpenExr,
    Png,
    Tiff,
    WebP,
    Avif,
    Jxl,
    Gif,
    Bmp,
}

impl ImageFormat {
    /// Los de Vista Previa y, detrás, los que además se pueden escribir aquí.
    pub const ALL: [Self; 11] =
        [Self::Heic, Self::Jpeg, Self::Jpeg2000, Self::OpenExr, Self::Png, Self::Tiff, Self::WebP, Self::Avif, Self::Jxl, Self::Gif, Self::Bmp];

    pub fn label(self) -> &'static str {
        match self {
            Self::Heic => "HEIC",
            Self::Jpeg => "JPEG",
            Self::Jpeg2000 => "JPEG-2000",
            Self::OpenExr => "OpenEXR",
            Self::Png => "PNG",
            Self::Tiff => "TIFF",
            Self::WebP => "WebP",
            Self::Avif => "AVIF",
            Self::Jxl => "JPEG XL",
            Self::Gif => "GIF",
            Self::Bmp => "BMP",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Heic => "heic",
            Self::Jpeg => "jpg",
            Self::Jpeg2000 => "jp2",
            Self::OpenExr => "exr",
            Self::Png => "png",
            Self::Tiff => "tiff",
            Self::WebP => "webp",
            Self::Avif => "avif",
            Self::Jxl => "jxl",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
        }
    }

    pub fn has_quality(self) -> bool {
        matches!(self, Self::Heic | Self::Jpeg | Self::Jpeg2000 | Self::WebP | Self::Avif | Self::Jxl)
    }

    /// Formato con el que se guarda un archivo sin cambiarle el nombre.
    pub fn from_extension(ext: &str) -> Option<Self> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "heic" | "heif" => Self::Heic,
            "jpg" | "jpeg" | "jpe" | "jfif" => Self::Jpeg,
            "jp2" | "j2k" | "jpx" => Self::Jpeg2000,
            "exr" => Self::OpenExr,
            "png" => Self::Png,
            "tif" | "tiff" => Self::Tiff,
            "webp" => Self::WebP,
            "avif" => Self::Avif,
            "jxl" => Self::Jxl,
            "gif" => Self::Gif,
            "bmp" | "dib" => Self::Bmp,
            _ => return None,
        })
    }
}

// ---- Lectura ----

/// Lee un archivo de imagen con todas sus páginas, cuadros o tamaños.
pub fn load(path: &Path, format: Format) -> Result<Vec<Frame>> {
    let data = std::fs::read(path).map_err(Error::new)?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let one = |image: Raster| vec![Frame { image, label: None }];
    let mut frames = match format {
        Format::Svg => one(load_svg(&data)?),
        Format::Icns => icns_frames(&data),
        Format::Raw => one(crate::raw::decode(&data).or_else(|_| ffmpeg_decode(path, &[]))?),
        _ if data.starts_with(&[0, 0, 1, 0]) => ico_frames(&data),
        _ if matches!(ext.as_str(), "pntg" | "mac") => one(macpaint(&data).ok_or(Error::Unsupported)?),
        _ if matches!(ext.as_str(), "qtif" | "qti" | "qif") => one(qtif(&data).ok_or(Error::Unsupported)?),
        _ if matches!(ext.as_str(), "fax" | "g3") => one(fax(&data)?),
        _ if data.starts_with(b"GIF8") || is_animated_webp(&data) => animation(&data)?,
        _ => {
            let pages = tiff_pages(&data);
            if pages > 1 {
                (1..=pages.min(MAX_FRAMES))
                    .filter_map(|p| ffmpeg_decode(path, &["-page".into(), p.to_string()]).ok())
                    .map(|image| Frame { image, label: None })
                    .collect()
            } else {
                one(decode_bytes(&data).or_else(|e| ffmpeg_decode(path, &[]).map_err(|_| e))?)
            }
        }
    };
    if frames.is_empty() {
        return Err(Error::new("No se pudo leer la imagen"));
    }
    let (icc, dpi) = (find_icc(&data), find_dpi(&data));
    for f in &mut frames {
        f.image.icc = icc.clone().map(Arc::new);
        if let Some(d) = dpi {
            f.image.dpi = d;
        }
    }
    Ok(frames)
}

fn check(w: i32, h: i32) -> Result<()> {
    if w <= 0 || h <= 0 || (w as usize).saturating_mul(h as usize) > MAX_PIXELS {
        return Err(Error::new("La imagen es demasiado grande"));
    }
    Ok(())
}

/// Decodifica con gdk-pixbuf, con la orientación ya aplicada.
pub fn decode_bytes(data: &[u8]) -> Result<Raster> {
    let loader = PixbufLoader::new();
    let size = std::rc::Rc::new(std::cell::Cell::new((0, 0)));
    let s = size.clone();
    loader.connect_size_prepared(move |l, w, h| {
        s.set((w, h));
        if check(w, h).is_err() {
            l.set_size(1, 1);
        }
    });
    let res = loader.write(data).and_then(|()| loader.close());
    if res.is_err() {
        // Hay que cerrarlo siempre; el error que importa es el primero.
        let _ = loader.close();
    }
    res.map_err(Error::new)?;
    let (w, h) = size.get();
    if w > 0 {
        check(w, h)?;
    }
    let pb = loader.pixbuf().ok_or_else(|| Error::new("Imagen vacía"))?;
    let pb = pb.apply_embedded_orientation().unwrap_or(pb);
    Ok(Raster::from_pixbuf(&pb))
}

/// Un SVG se dibuja a 2–4 veces su tamaño para que aguante el zoom.
fn load_svg(data: &[u8]) -> Result<Raster> {
    let plain;
    let data = if data.starts_with(&[0x1F, 0x8B]) {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(data).take(64 << 20).read_to_end(&mut out).map_err(Error::new)?;
        plain = out;
        &plain[..]
    } else {
        data
    };
    let natural = decode_bytes(data)?;
    let side = natural.width.max(natural.height) as f64;
    let density = (3000.0 / side).clamp(1.0, 16.0);
    let loader = PixbufLoader::new();
    loader.connect_size_prepared(move |l, w, h| l.set_size((f64::from(w) * density) as i32, (f64::from(h) * density) as i32));
    let ok = loader.write(data).and_then(|()| loader.close()).is_ok();
    let big = ok.then(|| loader.pixbuf()).flatten().map(|p| Raster::from_pixbuf(&p));
    Ok(match big {
        Some(mut b) if b.width > natural.width => {
            b.density = b.width as f64 / natural.width as f64;
            b
        }
        _ => natural,
    })
}

/// Decodifica con ffmpeg dentro del aislamiento.
pub fn ffmpeg_decode(path: &Path, input_args: &[String]) -> Result<Raster> {
    let abs = std::path::absolute(path).map_err(Error::new)?;
    let mut url = std::ffi::OsString::from("file:");
    url.push(&abs);
    let mut child = malus_de_common::sandbox::decoder_command("ffmpeg", &abs, None, malus_de_common::sandbox::DecoderLimits::ONE_SHOT)
        .args(["-nostdin", "-loglevel", "error", "-protocol_whitelist", "file,pipe"])
        .args(input_args)
        .arg("-i")
        .arg(url)
        .args(["-frames:v", "1", "-f", "image2pipe", "-c:v", "pam", "-pix_fmt", "rgba", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Error::new(format!("ffmpeg: {e}")))?;
    let mut out = Vec::new();
    if let Some(o) = child.stdout.take() {
        o.take(MAX_PIXELS as u64 * 4 + 4096).read_to_end(&mut out).map_err(Error::new)?;
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    if !ok && out.is_empty() {
        return Err(Error::new("No se pudo leer la imagen"));
    }
    parse_pam(&out).ok_or_else(|| Error::new("No se pudo leer la imagen"))
}

fn parse_pam(data: &[u8]) -> Option<Raster> {
    let end = data.windows(7).take(400).position(|w| w == b"ENDHDR\n")? + 7;
    let head = std::str::from_utf8(&data[..end]).ok()?;
    let get = |k: &str| head.lines().find_map(|l| l.strip_prefix(k)?.trim().parse::<usize>().ok());
    let (w, h) = (get("WIDTH")?, get("HEIGHT")?);
    let mut px = data.get(end..end + w * h * 4)?.to_vec();
    px.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    Some(Raster::new(w, h, px))
}

fn is_animated_webp(d: &[u8]) -> bool {
    d.len() > 30 && &d[..4] == b"RIFF" && &d[8..16] == b"WEBPVP8X" && d[20] & 2 != 0
}

fn animation(data: &[u8]) -> Result<Vec<Frame>> {
    let loader = PixbufLoader::new();
    let res = loader.write(data).and_then(|()| loader.close());
    if res.is_err() {
        let _ = loader.close();
    }
    res.map_err(Error::new)?;
    let anim = loader.animation().ok_or_else(|| Error::new("Animación vacía"))?;
    if anim.is_static_image() {
        return Ok(vec![Frame { image: decode_bytes(data)?, label: None }]);
    }
    let mut now = std::time::SystemTime::UNIX_EPOCH;
    let iter = anim.iter(Some(now));
    let mut out: Vec<Frame> = Vec::new();
    let mut bytes = 0;
    // El iterador da vueltas: se para al volver a ver el primer cuadro.
    while out.len() < MAX_FRAMES && bytes < 2 << 30 {
        let image = Raster::from_pixbuf(&iter.pixbuf());
        if out.len() > 1 && image.px == out[0].image.px && iter.delay_time().is_some() {
            break;
        }
        bytes += image.px.len();
        out.push(Frame { image, label: None });
        let Some(d) = iter.delay_time() else { break };
        now += d.max(std::time::Duration::from_millis(10));
        if !iter.advance(now) && iter.on_currently_loading_frame() {
            break;
        }
    }
    Ok(out)
}

/// Número de imágenes de un TIFF (0 si no lo es).
fn tiff_pages(d: &[u8]) -> usize {
    let le = match d.get(..4) {
        Some(b"II*\0") => true,
        Some(b"MM\0*") => false,
        _ => return 0,
    };
    let u16_ = |o: usize| d.get(o..o + 2).map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) } as usize);
    let u32_ = |o: usize| {
        d.get(o..o + 4)
            .and_then(|b| b.try_into().ok())
            .map(|b: [u8; 4]| if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) } as usize)
    };
    let (mut n, mut at) = (0, u32_(4).unwrap_or(0));
    while at > 0 && n < MAX_FRAMES {
        n += 1;
        let Some(count) = u16_(at) else { break };
        at = u32_(at + 2 + count * 12).unwrap_or(0);
    }
    n
}

fn sized(image: Raster) -> Frame {
    let label = Some(format!("{} × {}", image.width, image.height));
    Frame { image, label }
}

fn ico_frames(d: &[u8]) -> Vec<Frame> {
    let n = usize::from(d.get(4).copied().unwrap_or(0));
    let mut out: Vec<Frame> = (0..n)
        .filter_map(|i| {
            let e = d.get(6 + i * 16..22 + i * 16)?;
            let size = u32::from_le_bytes(e[8..12].try_into().ok()?) as usize;
            let off = u32::from_le_bytes(e[12..16].try_into().ok()?) as usize;
            let body = d.get(off..off.checked_add(size)?)?;
            let single = if body.starts_with(b"\x89PNG") {
                body.to_vec()
            } else {
                let mut v = vec![0, 0, 1, 0, 1, 0];
                v.extend_from_slice(&e[..12]);
                v.extend(22u32.to_le_bytes());
                v.extend_from_slice(body);
                v
            };
            decode_bytes(&single).ok().map(sized)
        })
        .collect();
    out.sort_by_key(|f| std::cmp::Reverse(f.image.width));
    out
}

/// Iconos de Apple: PNG o JPEG 2000 dentro, y los antiguos con compresión por repetición.
fn icns_frames(d: &[u8]) -> Vec<Frame> {
    let mut chunks: Vec<(&[u8], &[u8])> = Vec::new();
    let mut o = 8;
    while let (Some(kind), Some(len)) = (d.get(o..o + 4), d.get(o + 4..o + 8)) {
        let len = u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize;
        let Some(body) = d.get(o + 8..(o + len).max(o + 8)) else { break };
        chunks.push((kind, body));
        o += len.max(8);
    }
    let mut out: Vec<Frame> = chunks
        .iter()
        .filter_map(|(kind, body)| {
            if body.starts_with(b"\x89PNG") {
                return decode_bytes(body).ok().map(sized);
            }
            if body.starts_with(b"\0\0\0\x0cjP") || body.starts_with(&[0xFF, 0x4F]) {
                return decode_via_file(body, "jp2").ok().map(sized);
            }
            let (side, mask): (usize, &[u8]) = match *kind {
                b"is32" => (16, b"s8mk"),
                b"il32" => (32, b"l8mk"),
                b"ih32" => (48, b"h8mk"),
                b"it32" => (128, b"t8mk"),
                b"ic04" => (16, b""),
                b"ic05" => (32, b""),
                _ => return None,
            };
            let argb = body.starts_with(b"ARGB");
            let data = if argb || *kind == b"it32" { &body[4..] } else { body };
            let planes = icns_unpack(data, side * side * if argb { 4 } else { 3 });
            let n = side * side;
            let alpha = chunks.iter().find(|(k, _)| *k == mask).map(|(_, b)| *b);
            let mut px = Vec::with_capacity(n * 4);
            for i in 0..n {
                let plane = |p: usize| planes.get(p * n + i).copied().unwrap_or(0);
                let (a, base) = if argb { (plane(0), 1) } else { (alpha.and_then(|m| m.get(i).copied()).unwrap_or(255), 0) };
                px.extend([plane(base + 2), plane(base + 1), plane(base), a]);
            }
            Some(sized(Raster::new(side, side, px)))
        })
        .collect();
    out.sort_by_key(|f| std::cmp::Reverse(f.image.width));
    out.dedup_by(|a, b| a.image.width == b.image.width);
    out
}

fn icns_unpack(d: &[u8], want: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(want);
    let mut i = 0;
    while i < d.len() && out.len() < want {
        let c = usize::from(d[i]);
        i += 1;
        if c < 128 {
            out.extend_from_slice(&d[i.min(d.len())..(i + c + 1).min(d.len())]);
            i += c + 1;
        } else {
            let v = d.get(i).copied().unwrap_or(0);
            out.extend(std::iter::repeat_n(v, c - 125));
            i += 1;
        }
    }
    out
}

/// Para ffmpeg, que lee mejor de un archivo.
pub fn decode_via_file(data: &[u8], ext: &str) -> Result<Raster> {
    let dir = malus_de_common::sandbox::create_staging_dir(&std::env::temp_dir(), "malus_preview_dec").map_err(Error::new)?;
    let p = dir.join(format!("imagen.{ext}"));
    let r = std::fs::write(&p, data).map_err(Error::new).and_then(|()| ffmpeg_decode(&p, &[]));
    let _ = std::fs::remove_dir_all(&dir);
    r
}

/// MacPaint: 576 × 720 a un bit, con PackBits.
fn macpaint(d: &[u8]) -> Option<Raster> {
    // Con cabecera MacBinary, los datos empiezan 128 bytes después.
    let start = if d.get(65..69) == Some(b"PNTG") { 640 } else { 512 };
    let mut bits = Vec::with_capacity(72 * 720);
    let mut i = start;
    while bits.len() < 72 * 720 && i < d.len() {
        let c = d[i] as i8;
        i += 1;
        if c >= 0 {
            let n = c as usize + 1;
            bits.extend_from_slice(d.get(i..i + n)?);
            i += n;
        } else if c != -128 {
            bits.extend(std::iter::repeat_n(*d.get(i)?, (1 - i32::from(c)) as usize));
            i += 1;
        }
    }
    bits.resize(72 * 720, 0);
    let px = bits
        .iter()
        .flat_map(|b| (0..8).rev().map(move |k| if b >> k & 1 == 1 { 0u8 } else { 255 }))
        .flat_map(|v| [v, v, v, 255])
        .collect();
    Some(Raster::new(576, 720, px))
}

/// Imagen de QuickTime: el átomo `idat` lleva casi siempre un JPEG, un PNG o un TIFF.
fn qtif(d: &[u8]) -> Option<Raster> {
    let mut o = 0;
    while let Some(h) = d.get(o..o + 8) {
        let len = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as usize;
        let end = if len < 8 { d.len() } else { (o + len).min(d.len()) };
        if &h[4..8] == b"idat" {
            let body = &d[o + 8..end];
            return decode_bytes(body).or_else(|_| decode_via_file(body, "tif")).ok();
        }
        o = end;
    }
    None
}

/// Fax de grupo 3 en crudo: se envuelve en un TIFF, que ya sabe leer ffmpeg.
fn fax(d: &[u8]) -> Result<Raster> {
    // Cada línea acaba en EOL (once ceros y un uno); contarlos da el alto.
    let (mut zeros, mut lines) = (0u32, 0u32);
    for b in d {
        for k in (0..8).rev() {
            if b >> k & 1 == 0 {
                zeros += 1;
            } else {
                lines += u32::from(zeros >= 11);
                zeros = 0;
            }
        }
    }
    let tags: [(u16, u16, u32); 9] =
        [(256, 4, 1728), (257, 4, lines.max(1)), (258, 3, 1), (259, 3, 3), (262, 3, 0), (273, 4, 122), (278, 4, lines.max(1)), (279, 4, d.len() as u32), (292, 4, 0)];
    let mut t = b"II*\0\x08\0\0\0".to_vec();
    t.extend((tags.len() as u16).to_le_bytes());
    for (tag, kind, v) in tags {
        t.extend(tag.to_le_bytes());
        t.extend(kind.to_le_bytes());
        t.extend(1u32.to_le_bytes());
        t.extend(v.to_le_bytes());
    }
    t.extend(0u32.to_le_bytes());
    debug_assert_eq!(t.len(), 122);
    t.extend_from_slice(d);
    decode_bytes(&t).or_else(|_| decode_via_file(&t, "tif"))
}

/// Trozos de un PNG: (tipo, datos).
fn png_chunks(d: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut o = 8;
    std::iter::from_fn(move || {
        let len = u32::from_be_bytes(d.get(o..o + 4)?.try_into().ok()?) as usize;
        let c = (d.get(o + 4..o + 8)?, d.get(o + 8..o.checked_add(8)?.checked_add(len)?)?);
        o += len + 12;
        Some(c)
    })
    .take_while(|(k, _)| *k != b"IDAT")
}

fn jpeg_segments(d: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut o = 2;
    std::iter::from_fn(move || {
        let h = d.get(o..o + 4)?;
        if h[0] != 0xFF || h[1] == 0xDA {
            return None;
        }
        let len = usize::from(u16::from_be_bytes([h[2], h[3]]));
        let s = (h[1], d.get(o + 4..o + 2 + len.max(2))?);
        o += 2 + len;
        Some(s)
    })
}

fn find_icc(d: &[u8]) -> Option<Vec<u8>> {
    if d.starts_with(b"\x89PNG") {
        let (_, c) = png_chunks(d).find(|(k, _)| *k == b"iCCP")?;
        let z = c.iter().position(|&b| b == 0)? + 2;
        let mut out = Vec::new();
        flate2::read::ZlibDecoder::new(c.get(z..)?).take(16 << 20).read_to_end(&mut out).ok()?;
        return Some(out);
    }
    if d.starts_with(&[0xFF, 0xD8]) {
        let mut parts: Vec<(u8, &[u8])> = jpeg_segments(d)
            .filter(|(m, s)| *m == 0xE2 && s.starts_with(b"ICC_PROFILE\0") && s.len() > 14)
            .map(|(_, s)| (s[12], &s[14..]))
            .collect();
        parts.sort_by_key(|p| p.0);
        return (!parts.is_empty()).then(|| parts.iter().flat_map(|p| p.1.iter().copied()).collect());
    }
    let find = |tag: &[u8], skip: usize, from_len: bool| -> Option<Vec<u8>> {
        let at = d.windows(tag.len()).take(1 << 20).position(|w| w == tag)?;
        let len = if from_len {
            u32::from_be_bytes(d.get(at.checked_sub(4)?..at)?.try_into().ok()?) as usize - 12
        } else {
            u32::from_le_bytes(d.get(at + 4..at + 8)?.try_into().ok()?) as usize
        };
        d.get(at + skip..at + skip + len).map(<[u8]>::to_vec)
    };
    if d.get(8..12) == Some(b"WEBP") {
        return find(b"ICCP", 8, false);
    }
    if d.get(4..8) == Some(b"ftyp") {
        return find(b"colrprof", 8, true);
    }
    None
}

fn find_dpi(d: &[u8]) -> Option<f64> {
    if d.starts_with(b"\x89PNG") {
        let (_, c) = png_chunks(d).find(|(k, _)| *k == b"pHYs")?;
        let ppm = u32::from_be_bytes(c.get(..4)?.try_into().ok()?);
        return (c.get(8) == Some(&1)).then(|| (f64::from(ppm) * 0.0254).round());
    }
    if d.starts_with(&[0xFF, 0xD8]) {
        let (_, s) = jpeg_segments(d).find(|(m, s)| *m == 0xE0 && s.starts_with(b"JFIF\0"))?;
        let x = f64::from(u16::from_be_bytes([*s.get(8)?, *s.get(9)?]));
        return match s.get(7) {
            Some(1) if x > 1.0 => Some(x),
            Some(2) if x > 1.0 => Some((x * 2.54).round()),
            _ => None,
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Raster {
        let px = (0..6u8).flat_map(|i| [i * 10, i * 20, i * 30, 255]).collect();
        Raster::new(3, 2, px)
    }

    #[test]
    fn four_turns_and_two_flips_are_identity() {
        let r = sample();
        assert_eq!(r.rotated(1).rotated(3).px, r.px);
        assert_eq!((r.rotated(1).width, r.rotated(1).pixel(1, 0)), (2, r.pixel(0, 0)));
        assert_eq!(r.flipped(true).flipped(true).px, r.px);
        assert_eq!(r.flipped(false).pixel(0, 0), r.pixel(0, 1));
    }

    #[test]
    fn crop_keeps_pixels() {
        let c = sample().cropped(Rect::new(1.0, 1.0, 5.0, 5.0)).unwrap();
        assert_eq!((c.width, c.height, c.pixel(0, 0)), (2, 1, sample().pixel(1, 1)));
        assert!(sample().cropped(Rect::new(9.0, 9.0, 1.0, 1.0)).is_none());
    }

    #[test]
    fn default_adjust_is_identity_and_levels_stretch() {
        let r = sample();
        assert_eq!(r.adjusted(&Adjust::default()).px, r.px);
        let a = r.adjusted(&Adjust { white: 0.5, ..Default::default() });
        assert!(a.pixel(2, 1)[2] > r.pixel(2, 1)[2]);
    }

    #[test]
    fn png_round_trip_keeps_dpi() {
        let mut r = sample();
        r.dpi = 144.0;
        let png = r.encode_png().unwrap();
        assert_eq!(decode_bytes(&png).unwrap().px, r.px);
        assert_eq!(find_dpi(&png), Some(144.0));
    }
}

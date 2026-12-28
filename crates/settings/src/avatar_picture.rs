//! La imagen de una cuenta mientras se elige: una foto, un emoji o las iniciales sobre un color, con su ampliación.

use gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use gtk4::cairo::{Context, Format, ImageSurface, LinearGradient};
use gtk4::gdk;
use gtk4::gdk::prelude::{GdkCairoContextExt, TextureExt};
use malus_de_ui::image_decode::{decode_untrusted_image_file, ThumbnailFit};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Los fondos de los emojis y de las iniciales, de arriba abajo.
pub(crate) const COLORS: [(u32, u32); 18] = [
    (0x9ca0a8, 0x7a808a),
    (0xc0b4f3, 0xac99ed),
    (0x90bee6, 0x67a8da),
    (0xf297b2, 0xeb7098),
    (0xeec38b, 0xe8af63),
    (0xb0e99d, 0x93e27c),
    (0xd1a9a5, 0xc18c85),
    (0xe7a582, 0xdf8558),
    (0xbfb3ca, 0xaa99b9),
    (0xabc2d7, 0x8daecb),
    (0xb7dadd, 0x9eced0),
    (0xe694e0, 0xdd70d6),
    (0x88e7eb, 0x59dee2),
    (0x8feca5, 0x65e684),
    (0xc3beb5, 0xafa79d),
    (0xd7bf9e, 0xc9aa7e),
    (0xbccbb7, 0xa6b99f),
    (0x5f5f5f, 0x2d2d2d),
];

/// Los emojis que se ofrecen, con el color sobre el que salen.
pub(crate) const EMOJIS: [(&str, usize); 47] = [
    ("😀", 4), ("🏖️", 2), ("⚽", 1), ("🌶️", 0), ("🍩", 4), ("🥾", 1), ("🌭", 5), ("🚀", 2), ("🍣", 7), ("🏆", 6), ("😍", 1),
    ("🐬", 4), ("⛵", 7), ("🦄", 5), ("🏄", 4), ("🛵", 6), ("🎁", 4), ("🤩", 7), ("👘", 4), ("🤙", 6), ("🏕️", 3), ("🎩", 6),
    ("🧸", 0), ("🍀", 3), ("🧊", 0), ("🥞", 4), ("🌮", 6), ("👻", 5), ("🥑", 0), ("🌹", 1), ("🍜", 0), ("🎉", 1), ("🚗", 2),
    ("🦋", 7), ("🔥", 3), ("🍄", 2), ("🏔️", 0), ("🌵", 7), ("🥶", 5), ("🍕", 1), ("🥳", 4), ("🎸", 6), ("🐙", 2), ("🌻", 5),
    ("🎧", 3), ("📚", 1), ("🐱", 7),
];

/// Hasta cuánto se amplía.
pub(crate) const MAX_ZOOM: f64 = 3.0;
/// Lado del PNG que se guarda.
const SAVED_SIDE: i32 = 512;
/// Cuántas imágenes propias se recuerdan.
const RECENT: usize = 12;
const MAX_FILE: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Subject {
    Photo(Pixbuf),
    Emoji(String),
    Initials(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Picture {
    pub subject: Subject,
    /// Índice en [`COLORS`]; en una foto no se ve.
    pub color: usize,
    pub zoom: f64,
    /// Desplazamiento, en lados de la imagen.
    pub shift: (f64, f64),
}

impl Picture {
    pub(crate) fn new(subject: Subject, color: usize) -> Self {
        Self { subject, color, zoom: 1.0, shift: (0.0, 0.0) }
    }

    /// Lo que mide la foto ampliada, en lados de la imagen: su lado corto la cubre justo sin ampliar.
    fn extent(&self) -> (f64, f64) {
        match &self.subject {
            Subject::Photo(photo) => {
                let (w, h) = (f64::from(photo.width()), f64::from(photo.height()));
                let short = w.min(h).max(1.0);
                (w / short * self.zoom, h / short * self.zoom)
            }
            _ => (self.zoom, self.zoom),
        }
    }

    /// Mueve la imagen sin que deje de cubrir el círculo.
    pub(crate) fn set_shift(&mut self, x: f64, y: f64) {
        let (w, h) = self.extent();
        let limit = |value: f64, extent: f64| value.clamp(-(extent - 1.0).max(0.0) / 2.0, (extent - 1.0).max(0.0) / 2.0);
        self.shift = (limit(x, w), limit(y, h));
    }

    pub(crate) fn set_zoom(&mut self, zoom: f64) {
        self.zoom = zoom.clamp(1.0, MAX_ZOOM);
        self.set_shift(self.shift.0, self.shift.1);
    }

    /// Dibuja la imagen, cuadrada, en `side` × `side`. El recorte redondo lo pone quien la enseña.
    pub(crate) fn draw(&self, cr: &Context, side: f64) {
        let _ = cr.save();
        cr.rectangle(0.0, 0.0, side, side);
        cr.clip();
        let center = (side * (0.5 + self.shift.0), side * (0.5 + self.shift.1));
        match &self.subject {
            Subject::Photo(photo) => {
                let (w, h) = self.extent();
                let scale = w * side / f64::from(photo.width().max(1));
                cr.translate(center.0 - w * side / 2.0, center.1 - h * side / 2.0);
                cr.scale(scale, scale);
                cr.set_source_pixbuf(photo, 0.0, 0.0);
                let _ = cr.paint();
            }
            Subject::Emoji(text) => {
                self.paint_color(cr, side);
                draw_text(cr, text, "Noto Color Emoji", side * 0.5 * self.zoom, center);
            }
            Subject::Initials(text) => {
                self.paint_color(cr, side);
                cr.set_source_rgb(1.0, 1.0, 1.0);
                let size = if text.chars().count() > 1 { 0.4 } else { 0.48 };
                draw_text(cr, text, "Inter SemiBold", side * size * self.zoom, center);
            }
        }
        let _ = cr.restore();
    }

    fn paint_color(&self, cr: &Context, side: f64) {
        let (top, bottom) = COLORS[self.color.min(COLORS.len() - 1)];
        let fade = LinearGradient::new(0.0, 0.0, 0.0, side);
        for (at, rgb) in [(0.0, top), (1.0, bottom)] {
            let part = |shift: u32| f64::from(rgb >> shift & 0xff) / 255.0;
            fade.add_color_stop_rgb(at, part(16), part(8), part(0));
        }
        if cr.set_source(&fade).is_ok() {
            let _ = cr.paint();
        }
    }

    pub(crate) fn png(&self) -> Option<Vec<u8>> {
        let mut surface = ImageSurface::create(Format::ARgb32, SAVED_SIDE, SAVED_SIDE).ok()?;
        {
            let cr = Context::new(&surface).ok()?;
            // Una imagen con transparencia no debe guardarse con un agujero.
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.paint().ok()?;
            self.draw(&cr, f64::from(SAVED_SIDE));
        }
        let stride = surface.stride() as usize;
        let pixels = glib::Bytes::from(&*surface.data().ok()?);
        // Lo que Cairo llama ARGB32 depende del orden de bytes de la máquina.
        let format = if cfg!(target_endian = "little") { gdk::MemoryFormat::B8g8r8a8Premultiplied } else { gdk::MemoryFormat::A8r8g8b8Premultiplied };
        Some(gdk::MemoryTexture::new(SAVED_SIDE, SAVED_SIDE, format, &pixels, stride).save_to_png_bytes().to_vec())
    }
}

/// Si hay alguna fuente con emojis; hay sistemas que no traen ninguna.
pub(crate) fn has_emoji() -> bool {
    use gtk4::pango::prelude::FontMapExt;
    let context = pangocairo::FontMap::default().create_context();
    let layout = gtk4::pango::Layout::new(&context);
    layout.set_text(EMOJIS[0].0);
    layout.unknown_glyphs_count() == 0
}

/// Texto centrado en `at`: por su dibujo, no por su línea.
fn draw_text(cr: &Context, text: &str, font: &str, size: f64, at: (f64, f64)) {
    let layout = pangocairo::functions::create_layout(cr);
    let mut font = gtk4::pango::FontDescription::from_string(font);
    font.set_absolute_size(size * f64::from(gtk4::pango::SCALE));
    layout.set_font_description(Some(&font));
    layout.set_text(text);
    let (ink, _) = layout.pixel_extents();
    cr.move_to(at.0 - f64::from(ink.x()) - f64::from(ink.width()) / 2.0, at.1 - f64::from(ink.y()) - f64::from(ink.height()) / 2.0);
    pangocairo::functions::show_layout(cr, &layout);
}

/// «Ana López» → «AL»; «Ana» → «A».
pub(crate) fn initials(name: &str) -> String {
    let letter = |word: &str| word.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string());
    let words: Vec<String> = name.split_whitespace().filter_map(letter).collect();
    match words.as_slice() {
        [] => "?".into(),
        [one] => one.clone(),
        [first, .., last] => format!("{first}{last}"),
    }
}

/// Una foto que ya se puede mandar entre hilos.
pub(crate) struct Raw {
    bytes: glib::Bytes,
    alpha: bool,
    size: (i32, i32),
    stride: i32,
}

impl Raw {
    /// Lee una foto con el lado corto de `side` como mucho, ya enderezada.
    pub(crate) fn read(path: &Path, side: i32) -> Option<Self> {
        let (photo, ..) = decode_untrusted_image_file(path, side, MAX_FILE, ThumbnailFit::CoverShortSide)?;
        let photo = photo.apply_embedded_orientation().unwrap_or(photo);
        Some(Self { bytes: photo.read_pixel_bytes(), alpha: photo.has_alpha(), size: (photo.width(), photo.height()), stride: photo.rowstride() })
    }

    pub(crate) fn pixbuf(&self) -> Pixbuf {
        Pixbuf::from_bytes(&self.bytes, Colorspace::Rgb, self.alpha, 8, self.size.0, self.size.1, self.stride)
    }
}

/// El cuadrado del centro de una foto, para las miniaturas.
pub(crate) fn square(photo: &Pixbuf, side: i32) -> Option<Pixbuf> {
    let short = photo.width().min(photo.height()).max(1);
    let middle = photo.new_subpixbuf((photo.width() - short) / 2, (photo.height() - short) / 2, short, short);
    middle.scale_simple(side, side, InterpType::Bilinear)
}

// ---- De dónde salen las fotos ---------------------------------------------------------------

fn is_photo(path: &Path) -> bool {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    matches!(extension.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tif" | "tiff")
}

/// Las fotos de una carpeta y de las de dentro, hasta `depth`, de la más nueva a la más antigua.
pub(crate) fn photos(folder: &Path, depth: usize, limit: usize) -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    let mut pending = vec![(folder.to_path_buf(), depth)];
    while let Some((folder, depth)) = pending.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() && depth > 0 {
                pending.push((entry.path(), depth - 1));
            } else if kind.is_file() && is_photo(&entry.path()) {
                let time = entry.metadata().and_then(|meta| meta.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
                found.push((time, entry.path()));
            }
        }
    }
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().take(limit).map(|(_, path)| path).collect()
}

/// Las carpetas con fotos de Imágenes: los álbumes.
pub(crate) fn albums(pictures: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(pictures).into_iter().flatten().flatten();
    let folders = entries.filter(|e| e.file_type().is_ok_and(|kind| kind.is_dir()) && !e.file_name().to_string_lossy().starts_with('.'));
    let mut albums: Vec<PathBuf> = folders.map(|e| e.path()).filter(|folder| !photos(folder, 1, 1).is_empty()).collect();
    albums.sort();
    albums
}

fn recent_dir() -> PathBuf {
    glib::user_data_dir().join("malus-de/account-pictures")
}

/// Las imágenes que trae Malus: en el código al desarrollar, y si no donde estén instaladas.
pub(crate) fn bundled_dir() -> PathBuf {
    let source = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/account-pictures"));
    if source.is_dir() { source.to_path_buf() } else { malus_de_common::paths::data_dir().join("account-pictures") }
}

/// Las imágenes que ya se han usado, las de Malus y las del sistema.
pub(crate) fn suggestions() -> Vec<PathBuf> {
    let mut all = photos(&recent_dir(), 0, RECENT);
    let mut faces = photos(Path::new("/usr/share/pixmaps/faces"), 1, 60);
    faces.sort();
    // El número con el que empiezan es su orden.
    let mut bundled = photos(&bundled_dir(), 0, usize::MAX);
    bundled.sort();
    all.extend(bundled);
    all.extend(faces);
    all
}

/// Recuerda una imagen para la próxima vez.
pub(crate) fn remember(png: &[u8]) {
    let dir = recent_dir();
    let recent = photos(&dir, 0, usize::MAX);
    if recent.iter().any(|file| std::fs::read(file).is_ok_and(|old| old == png)) {
        return;
    }
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    if std::fs::create_dir_all(&dir).is_ok() && std::fs::write(dir.join(format!("{stamp}.png")), png).is_ok() {
        for old in recent.iter().skip(RECENT - 1) {
            let _ = std::fs::remove_file(old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_picture_says_whose_it_is() {
        let pictures = photos(&bundled_dir(), 0, usize::MAX);
        assert!(!pictures.is_empty());
        let credits = std::fs::read_to_string(bundled_dir().join("CREDITOS.md")).unwrap();
        for picture in pictures {
            let name = picture.file_name().unwrap().to_string_lossy().into_owned();
            let line = credits.lines().find(|line| line.contains(&format!("`{name}`"))).unwrap_or_else(|| panic!("sin créditos: {name}"));
            assert!(line.ends_with("| CC0 1.0 |") || line.ends_with("| Dominio público |"), "licencia de {name}");
        }
    }

    #[test]
    fn initials_are_the_first_and_the_last() {
        for (name, expected) in [("Ana", "A"), ("ana maría lópez", "AL"), ("  Óscar  ", "Ó"), ("«Ana» 2", "A2"), ("", "?")] {
            assert_eq!(initials(name), expected);
        }
    }

    #[test]
    fn a_photo_always_covers_the_circle() {
        let photo = Pixbuf::new(Colorspace::Rgb, false, 8, 200, 100).unwrap();
        let mut picture = Picture::new(Subject::Photo(photo), 0);
        picture.set_shift(5.0, 5.0);
        assert_eq!(picture.shift, (0.5, 0.0), "solo sobra por los lados");
        picture.set_zoom(2.0);
        picture.set_shift(-5.0, -5.0);
        assert_eq!(picture.shift, (-1.5, -0.5));
        picture.set_zoom(0.2);
        assert_eq!((picture.zoom, picture.shift), (1.0, (-0.5, 0.0)));
    }

    #[test]
    fn saves_an_opaque_square_png() {
        let png = Picture::new(Subject::Initials("A".into()), 2).png().unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let raw = Pixbuf::from_read(std::io::Cursor::new(png)).unwrap();
        assert_eq!((raw.width(), raw.height()), (SAVED_SIDE, SAVED_SIDE));
        assert_eq!(&raw.read_pixel_bytes()[..3], &[0x90, 0xbe, 0xe6]);
    }

    #[test]
    fn finds_photos_newest_first() {
        let dir = std::env::temp_dir().join(format!("malus-fotos-{}", std::process::id()));
        for sub in ["", "Playa", ".oculta"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        for (i, name) in ["vieja.JPG", "Playa/nueva.png", ".oculta/no.png", "nota.txt"].iter().enumerate() {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            file.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000 + i as u64)).unwrap();
        }
        assert_eq!(photos(&dir, 1, 10), [dir.join("Playa/nueva.png"), dir.join("vieja.JPG")]);
        assert_eq!(photos(&dir, 1, 1).len(), 1);
        assert_eq!(albums(&dir), [dir.join("Playa")]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

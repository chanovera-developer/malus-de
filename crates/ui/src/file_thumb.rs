//! Miniatura de un archivo, un enlace o un texto, para dibujarla con Cairo: la imagen, el fotograma o la
//! primera página, y si no la tiene, el icono de su tipo. La usan la bandeja de paso y su widget.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::prelude::*;
use gtk4::{cairo, gdk, gio, glib, pango};
use malus_de_common::sandbox::{decoder_command, DecoderLimits, MAX_UNTRUSTED_IMAGE_BYTES};
use malus_de_common::shelf::ShelfContent;

use crate::image_decode::{decode_untrusted_image_bytes, decode_untrusted_image_file, ThumbnailFit};
use crate::tokens::Rgba;
use crate::{shape, video_thumb};

/// Tipo de `path` según su nombre, sin leerlo.
pub fn type_by_name(path: &Path) -> glib::GString {
    use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
    // `gio::content_type_guess` con los datos vacíos dice que el archivo está vacío. Sin datos solo se puede
    // pedir por FFI.
    // SAFETY: con la longitud a 0, los datos y el resultado de la duda pueden ser nulos.
    unsafe { from_glib_full(gio::ffi::g_content_type_guess(path.to_glib_none().0, std::ptr::null(), 0, std::ptr::null_mut())) }
}

/// Lo mismo, leyendo cómo empieza si el nombre no lo dice. Bloquea.
fn type_of(path: &Path) -> glib::GString {
    if path.is_dir() {
        return "inode/directory".into();
    }
    let named = type_by_name(path);
    if named != "application/octet-stream" {
        return named;
    }
    let mut start = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(4096).read_to_end(&mut start));
    if read.is_ok_and(|n| n > 0) { gio::content_type_guess(None::<&Path>, &start).0 } else { named }
}

/// Lo que hace falta para dibujar un archivo, leído fuera del hilo principal.
pub struct Opened {
    kind: glib::GString,
    thumb: Option<FileThumb>,
}

impl Opened {
    /// `side` son los píxeles del lado mayor de la miniatura. Bloquea.
    pub fn read(path: &Path, side: i32) -> Self {
        let kind = type_of(path);
        let thumb = FileThumb::open(path, &kind, side);
        Self { kind, thumb }
    }
}

/// Los píxeles de una miniatura, que pueden pasar de un hilo a otro.
struct FileThumb {
    data: glib::Bytes,
    alpha: bool,
    width: i32,
    height: i32,
    stride: i32,
    video: bool,
}

impl FileThumb {
    fn from_pixbuf(p: &Pixbuf) -> Self {
        Self {
            data: p.read_pixel_bytes(),
            alpha: p.has_alpha(),
            width: p.width(),
            height: p.height(),
            stride: p.rowstride(),
            video: false,
        }
    }

    /// `None` = se usa el icono.
    fn open(path: &Path, kind: &str, side: i32) -> Option<Self> {
        if !path.is_file() {
            return None;
        }
        if kind.starts_with("image/") {
            let (p, ..) = decode_untrusted_image_file(path, side, MAX_UNTRUSTED_IMAGE_BYTES, ThumbnailFit::FitInside)?;
            return Some(Self::from_pixbuf(&p.apply_embedded_orientation().unwrap_or(p)));
        }
        if kind == "application/pdf" {
            return first_page(path, side);
        }
        if video_thumb::is_video_file(path, Some(kind)) {
            let v = video_thumb::extract_video_thumbnail_rgba(path, side)?;
            let stride = v.rowstride as i32;
            return Some(Self { data: v.bytes, alpha: true, width: v.width, height: v.height, stride, video: true });
        }
        None
    }

    fn pixbuf(&self) -> Pixbuf {
        let rgb = gtk4::gdk_pixbuf::Colorspace::Rgb;
        Pixbuf::from_bytes(&self.data, rgb, self.alpha, 8, self.width, self.height, self.stride)
    }
}

/// La primera página de un PDF, dibujada por `pdftoppm` en su recinto aislado.
fn first_page(path: &Path, side: i32) -> Option<FileThumb> {
    let out = decoder_command("pdftoppm", path, None, DecoderLimits::ONE_SHOT)
        .args(["-png", "-f", "1", "-l", "1", "-singlefile", "-scale-to", &side.to_string()])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let (p, ..) = decode_untrusted_image_bytes(&out.stdout, side, ThumbnailFit::FitInside)?;
    Some(FileThumb::from_pixbuf(&p))
}

type IconKey = (String, i32);

thread_local! {
    static ICONS: RefCell<HashMap<IconKey, Option<cairo::ImageSurface>>> = RefCell::default();
}

/// Icono de `path`, que es de tipo `kind`, de `px` píxeles. Las carpetas, con su color.
fn icon(host: &gtk4::Widget, path: &Path, kind: &str, px: i32) -> Option<cairo::ImageSurface> {
    let folder = kind == "inode/directory";
    let key = (if folder { path.to_string_lossy().into_owned() } else { kind.to_string() }, px);
    if let Some(found) = ICONS.with(|i| i.borrow().get(&key).cloned()) {
        return found;
    }
    let gicon = gio::content_type_get_icon(kind);
    let tinted = || crate::folder_icon::tinted_folder_texture_for_path(path, &gicon, px).and_then(|t| from_texture(&t));
    let themed = || {
        let theme = gtk4::IconTheme::for_display(&host.display());
        let found = theme.lookup_by_gicon(&gicon, px, 1, gtk4::TextDirection::Ltr, gtk4::IconLookupFlags::empty());
        let p = Pixbuf::from_file_at_scale(found.file()?.path()?, px, px, true).ok()?;
        from_pixbuf(&p)
    };
    let made = folder.then(tinted).flatten().or_else(themed);
    ICONS.with(|i| {
        let mut i = i.borrow_mut();
        if i.len() > 200 {
            i.clear();
        }
        i.insert(key, made.clone());
    });
    made
}

/// Olvida los iconos cargados (al cambiar de tema o de color de las carpetas).
pub fn forget_icons() {
    ICONS.with(|i| i.borrow_mut().clear());
}

fn from_texture(t: &gdk::Texture) -> Option<cairo::ImageSurface> {
    let stride = t.width() as usize * 4;
    let mut data = vec![0u8; stride * t.height() as usize];
    // El formato por defecto de GDK es el ARGB32 premultiplicado de Cairo.
    t.download(&mut data, stride);
    cairo::ImageSurface::create_for_data(data, cairo::Format::ARgb32, t.width(), t.height(), stride as i32).ok()
}

fn from_pixbuf(p: &Pixbuf) -> Option<cairo::ImageSurface> {
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, p.width(), p.height()).ok()?;
    let cr = cairo::Context::new(&surface).ok()?;
    cr.set_source_pixbuf(p, 0.0, 0.0);
    cr.paint().ok()?;
    drop(cr);
    Some(surface)
}

/// Un archivo listo para dibujarse muchas veces.
pub struct Drawn {
    kind: glib::GString,
    /// Sin ella se dibuja el icono.
    image: Option<cairo::ImageSurface>,
    video: bool,
}

impl Drawn {
    fn new(opened: Opened) -> Self {
        let image = opened.thumb.as_ref().and_then(|t| from_pixbuf(&t.pixbuf()));
        Self { image, video: opened.thumb.is_some_and(|t| t.video), kind: opened.kind }
    }
}

/// Dibuja `content` dentro de (`x`, `y`, `w`, `h`), entero y centrado. `radius` es la esquina de las
/// fotos y las tarjetas. `host` da el tema de iconos, la letra y la densidad. Un archivo que aún no se ha
/// leído no se dibuja.
#[allow(clippy::too_many_arguments)]
pub fn paint_content(
    cr: &cairo::Context,
    host: &impl IsA<gtk4::Widget>,
    content: &ShelfContent,
    drawn: Option<&Drawn>,
    (x, y, w, h): (f64, f64, f64, f64),
    radius: f64,
    dark: bool,
) {
    let host = host.upcast_ref::<gtk4::Widget>();
    match content {
        ShelfContent::File(path) => match drawn.map(|d| (d, d.image.as_ref())) {
            Some((drawn, Some(image))) => {
                let (iw, ih) = (f64::from(image.width()), f64::from(image.height()));
                let k = (w / iw).min(h / ih);
                let (pw, ph) = (iw * k, ih * k);
                let (px, py) = (x + (w - pw) / 2.0, y + (h - ph) / 2.0);
                let _ = cr.save();
                shape::squircle(cr, px, py, pw, ph, radius);
                cr.clip();
                blit(cr, image, px, py, k);
                let _ = cr.restore();
                shape::hairline(cr, px, py, pw, ph, radius, line(dark));
                if drawn.video {
                    play_sign(cr, px + pw / 2.0, py + ph / 2.0, pw.min(ph) * 0.17);
                }
            }
            Some((drawn, None)) => {
                let side = w.min(h);
                let Some(image) = icon(host, path, &drawn.kind, (side * f64::from(host.scale_factor())).round() as i32) else { return };
                let k = side / f64::from(image.width().max(image.height()).max(1));
                let (pw, ph) = (f64::from(image.width()) * k, f64::from(image.height()) * k);
                blit(cr, &image, x + (w - pw) / 2.0, y + (h - ph) / 2.0, k);
            }
            None => {}
        },
        ShelfContent::Link(_) | ShelfContent::Text(_) => {
            let link = matches!(content, ShelfContent::Link(_));
            let side = w.min(h) * 0.92;
            let (px, py) = (x + (w - side) / 2.0, y + (h - side) / 2.0);
            let paper = if dark { Rgba::hex(0x3a3a3d) } else { Rgba::hex(0xffffff) };
            shape::squircle(cr, px, py, side, side, radius);
            shape::fill(cr, paper);
            shape::hairline(cr, px, py, side, side, radius, line(dark));
            if link {
                chain(cr, px + side / 2.0, py + side / 2.0, side * 0.2, Rgba::hex(if dark { 0x4da3ff } else { 0x0a6fdc }));
            } else if let ShelfContent::Text(text) = content {
                lines(cr, host, text, (px, py, side), if dark { Rgba::hex(0xe6e6e9) } else { Rgba::hex(0x333336) });
            }
        }
    }
}

fn line(dark: bool) -> Rgba {
    if dark { Rgba::new(1.0, 1.0, 1.0, 0.16) } else { Rgba::new(0.0, 0.0, 0.0, 0.13) }
}

fn blit(cr: &cairo::Context, image: &cairo::ImageSurface, x: f64, y: f64, k: f64) {
    let _ = cr.save();
    cr.translate(x, y);
    cr.scale(k, k);
    if cr.set_source_surface(image, 0.0, 0.0).is_ok() {
        cr.source().set_filter(cairo::Filter::Good);
        let _ = cr.paint();
    }
    let _ = cr.restore();
}

/// El principio del texto, como en una hoja.
fn lines(cr: &cairo::Context, host: &gtk4::Widget, text: &str, (x, y, side): (f64, f64, f64), color: Rgba) {
    let pad = side * 0.13;
    let layout = host.create_pango_layout(Some(&text.trim_start().chars().take(300).collect::<String>()));
    let mut font = host.pango_context().font_description().unwrap_or_default();
    font.set_weight(pango::Weight::Normal);
    font.set_absolute_size((side * 0.125).clamp(6.0, 13.0) * f64::from(pango::SCALE));
    layout.set_font_description(Some(&font));
    layout.set_width(((side - 2.0 * pad) * f64::from(pango::SCALE)) as i32);
    layout.set_height(((side - 2.0 * pad) * f64::from(pango::SCALE)) as i32);
    layout.set_wrap(pango::WrapMode::WordChar);
    layout.set_ellipsize(pango::EllipsizeMode::End);
    let _ = cr.save();
    cr.rectangle(x + pad, y + pad, side - 2.0 * pad, side - 2.0 * pad);
    cr.clip();
    cr.set_source_rgba(color.r, color.g, color.b, color.a);
    cr.move_to(x + pad, y + pad);
    pangocairo::functions::show_layout(cr, &layout);
    let _ = cr.restore();
}

/// Dos eslabones en diagonal.
fn chain(cr: &cairo::Context, cx: f64, cy: f64, r: f64, color: Rgba) {
    let _ = cr.save();
    cr.translate(cx, cy);
    cr.rotate(-std::f64::consts::FRAC_PI_4);
    cr.set_source_rgba(color.r, color.g, color.b, color.a);
    cr.set_line_width(r * 0.36);
    cr.set_line_cap(cairo::LineCap::Round);
    let half = r * 0.52;
    for side in [-1.0, 1.0] {
        // Abiertos por dentro, para que se vea que uno pasa por el otro.
        let (near, far) = (side * r * 0.42, side * r * 1.0);
        cr.new_path();
        cr.move_to(near, -half);
        cr.line_to(far, -half);
        let (from, to) = (-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2);
        if side > 0.0 {
            cr.arc(far, 0.0, half, from, to);
        } else {
            cr.arc_negative(far, 0.0, half, from, to);
        }
        cr.line_to(near, half);
        let _ = cr.stroke();
    }
    cr.move_to(-r * 0.55, 0.0);
    cr.line_to(r * 0.55, 0.0);
    let _ = cr.stroke();
    let _ = cr.restore();
}

fn play_sign(cr: &cairo::Context, cx: f64, cy: f64, r: f64) {
    cr.new_path();
    cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
    shape::fill(cr, Rgba::new(0.0, 0.0, 0.0, 0.45));
    cr.move_to(cx - r * 0.32, cy - r * 0.48);
    cr.line_to(cx + r * 0.54, cy);
    cr.line_to(cx - r * 0.32, cy + r * 0.48);
    cr.close_path();
    shape::fill(cr, Rgba::new(1.0, 1.0, 1.0, 0.95));
}

/// Cuánto se inclina y se aparta cada hoja de un montón (grados y fracción de su lado), de la de arriba a
/// la de abajo.
const PILE: [(f64, f64, f64); 4] = [(0.0, 0.0, 0.0), (-6.0, -0.07, 0.015), (6.5, 0.075, 0.03), (-2.5, 0.0, -0.06)];

/// Dibuja un montón con los últimos de `items`, el más nuevo arriba, en un cuadro de lado `side`.
pub fn paint_pile<'a>(
    cr: &cairo::Context,
    host: &impl IsA<gtk4::Widget>,
    items: impl DoubleEndedIterator<Item = (&'a ShelfContent, Option<&'a Drawn>)>,
    (x, y, side): (f64, f64, f64),
    dark: bool,
) {
    let top: Vec<_> = items.rev().take(PILE.len()).collect();
    let k = if top.len() > 1 { 0.76 } else { 0.9 };
    let inner = side * k;
    for (i, (content, drawn)) in top.iter().enumerate().rev() {
        let (turn, dx, dy) = PILE[i];
        let _ = cr.save();
        cr.translate(x + side / 2.0 + dx * side, y + side / 2.0 + dy * side);
        cr.rotate(turn.to_radians());
        if i + 1 < top.len() {
            // Una sombra suave separa cada hoja de la de debajo.
            cr.push_group();
            paint_content(cr, host, content, *drawn, (-inner / 2.0, -inner / 2.0, inner, inner), side * 0.06, dark);
            if let Ok(sheet) = cr.pop_group() {
                for (grow, alpha) in [(2.5, 0.05), (1.5, 0.06), (0.7, 0.08)] {
                    let _ = cr.save();
                    let s = 1.0 + 2.0 * grow / inner;
                    cr.translate(0.0, grow * 0.6);
                    cr.scale(s, s);
                    cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
                    let _ = cr.mask(&sheet);
                    let _ = cr.restore();
                }
                let _ = cr.set_source(&sheet);
                let _ = cr.paint();
            }
        } else {
            paint_content(cr, host, content, *drawn, (-inner / 2.0, -inner / 2.0, inner, inner), side * 0.06, dark);
        }
        let _ = cr.restore();
    }
}

/// Lado (px) al que conviene abrir las miniaturas: el montón del estante a densidad 2.
pub const SIDE: i32 = 256;

/// Las miniaturas ya abiertas, por ruta y fecha del archivo.
#[derive(Default)]
pub struct Cache {
    drawn: HashMap<PathBuf, (i64, Drawn)>,
}

impl Cache {
    pub fn get(&self, content: &ShelfContent) -> Option<&Drawn> {
        let ShelfContent::File(path) = content else { return None };
        self.drawn.get(path).map(|(_, d)| d)
    }

    /// Los de `paths` que hay que abrir: los nuevos y los que han cambiado. Olvida los demás.
    pub fn missing(&mut self, paths: &[(PathBuf, i64)]) -> Vec<(PathBuf, i64)> {
        self.drawn.retain(|p, _| paths.iter().any(|(q, _)| q == p));
        paths.iter().filter(|(p, at)| self.drawn.get(p).is_none_or(|(old, _)| old != at)).cloned().collect()
    }

    pub fn put(&mut self, path: PathBuf, at: i64, opened: Opened) {
        self.drawn.insert(path, (at, Drawn::new(opened)));
    }

    /// Un archivo de muestra, que no existe: con el icono de `kind`.
    pub fn put_sample(&mut self, path: PathBuf, kind: &str) {
        self.drawn.insert(path, (0, Drawn { kind: kind.into(), image: None, video: false }));
    }
}

/// Fecha de cambio de `path`, para saber si su miniatura sirve.
pub fn changed_at(path: &Path) -> i64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).map_or(0, |m| m.mtime())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(dir: &Path) -> PathBuf {
        let path = dir.join("foto.png");
        let p = Pixbuf::new(gtk4::gdk_pixbuf::Colorspace::Rgb, false, 8, 600, 300).unwrap();
        p.fill(0x3366_99ff);
        p.savev(&path, "png", &[]).unwrap();
        path
    }

    #[test]
    fn pictures_and_documents_have_a_thumbnail_and_the_rest_an_icon() {
        let dir = std::env::temp_dir().join(format!("malus-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let photo = picture(&dir);
        let size = |path: &Path| Opened::read(path, 100).thumb.map(|t| (t.width, t.height));
        assert_eq!(size(&photo), Some((100, 50)));
        assert!(Drawn::new(Opened::read(&photo, 100)).image.is_some());
        // Sin extensión, se mira por dentro.
        std::fs::copy(&photo, dir.join("captura")).unwrap();
        assert_eq!(size(&dir.join("captura")), Some((100, 50)));
        std::fs::write(dir.join("a.txt"), "hola").unwrap();
        assert!(size(&dir.join("a.txt")).is_none() && size(&dir).is_none());
        assert_eq!((&*type_of(&dir.join("a.txt")), &*type_of(&dir)), ("text/plain", "inode/directory"));
        let pdf = dir.join("a.pdf");
        crate::image_convert::images_to_pdf(&[photo.clone(), photo], &pdf).unwrap();
        if glib::find_program_in_path("pdftoppm").is_some() {
            assert_eq!(size(&pdf), Some((100, 50)));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_new_or_changed_files_are_opened_again() {
        let mut cache = Cache::default();
        let (a, b) = (PathBuf::from("/a"), PathBuf::from("/b"));
        assert_eq!(cache.missing(&[(a.clone(), 1), (b.clone(), 1)]).len(), 2);
        cache.put(a.clone(), 1, Opened { kind: "text/plain".into(), thumb: None });
        cache.put(b.clone(), 1, Opened { kind: "text/plain".into(), thumb: None });
        assert_eq!(cache.missing(&[(a.clone(), 1), (b.clone(), 2)]), [(b, 2)]);
        cache.missing(&[(a, 1)]);
        assert_eq!(cache.drawn.len(), 1);
    }
}

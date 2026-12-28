//! Una foto de una carpeta, distinta cada hora.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Lado al que se reduce: el del widget grande en una pantalla al doble.
const SIDE: i32 = 704;
/// Cuántos archivos se miran como mucho, y cuántas carpetas hacia dentro.
const MAX_FILES: usize = 4000;
const DEPTH: usize = 3;

/// Imagen ya descomprimida, para llevarla de un hilo a otro.
#[derive(Clone, PartialEq)]
pub struct Pixels {
    data: glib::Bytes,
    alpha: bool,
    width: i32,
    height: i32,
    stride: i32,
}

impl Pixels {
    /// La abre reducida a `side` por su lado menor, y del derecho.
    pub fn open(path: &Path, side: i32) -> Option<Self> {
        let (_, w, h) = gdk_pixbuf::Pixbuf::file_info(path)?;
        let k = (f64::from(side) / f64::from(w.min(h).max(1))).min(1.0);
        let fit = |v: i32| ((f64::from(v) * k).round() as i32).max(1);
        let p = gdk_pixbuf::Pixbuf::from_file_at_scale(path, fit(w), fit(h), true).ok()?;
        let p = p.apply_embedded_orientation().unwrap_or(p);
        Some(Self {
            data: p.read_pixel_bytes(),
            alpha: p.has_alpha(),
            width: p.width(),
            height: p.height(),
            stride: p.rowstride(),
        })
    }

    pub fn pixbuf(&self) -> gdk_pixbuf::Pixbuf {
        let rgb = gdk_pixbuf::Colorspace::Rgb;
        gdk_pixbuf::Pixbuf::from_bytes(&self.data, rgb, self.alpha, 8, self.width, self.height, self.stride)
    }
}

/// La foto de ahora; sin `pixels` = la carpeta no tiene ninguna.
#[derive(Clone, Default, PartialEq)]
pub struct Photo {
    pub path: Option<PathBuf>,
    pub pixels: Option<Pixels>,
}

/// Las últimas abiertas: solo se vuelve a leer el disco al cambiar de foto.
static OPEN: Mutex<Vec<(PathBuf, Pixels)>> = Mutex::new(Vec::new());

pub fn read(folder: Option<&Path>) -> Photo {
    let folder = match folder {
        Some(f) => f.to_path_buf(),
        None => glib::user_special_dir(glib::UserDirectory::Pictures)
            .unwrap_or_else(|| glib::home_dir().join("Pictures")),
    };
    let mut files = Vec::new();
    collect(&folder, DEPTH, &mut files);
    files.sort();
    let hour = glib::DateTime::now_utc().map_or(0, |d| d.to_unix() / 3600);
    // Si una no se puede abrir, la siguiente.
    for i in 0..files.len().min(8) {
        let path = &files[pick(hour, files.len(), i)];
        if let Some(pixels) = open_cached(path) {
            return Photo { path: Some(path.clone()), pixels: Some(pixels) };
        }
    }
    Photo::default()
}

fn open_cached(path: &Path) -> Option<Pixels> {
    if let Some((_, p)) = OPEN.lock().ok()?.iter().find(|(at, _)| at == path) {
        return Some(p.clone());
    }
    let pixels = Pixels::open(path, SIDE)?;
    let mut open = OPEN.lock().ok()?;
    open.push((path.to_path_buf(), pixels.clone()));
    if open.len() > 4 {
        open.remove(0);
    }
    Some(pixels)
}

/// Salta por la lista sin repetir hasta haberlas enseñado casi todas.
fn pick(hour: i64, len: usize, attempt: usize) -> usize {
    (hour.unsigned_abs().wrapping_mul(2_654_435_761) as usize + attempt) % len
}

fn collect(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let (path, name) = (entry.path(), entry.file_name());
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() && depth > 0 {
            collect(&path, depth - 1, out);
        } else if kind.is_file() && is_photo(&path) {
            out.push(path);
        }
    }
}

fn is_photo(path: &Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    matches!(ext.as_deref(), Some("jpg" | "jpeg" | "png" | "webp" | "heic" | "avif" | "tif" | "tiff"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photos_are_found_in_subfolders_but_not_in_hidden_ones() {
        let root = std::env::temp_dir().join(format!("malus-album-{}", std::process::id()));
        for f in ["a.JPG", "viaje/b.png", ".oculta/c.png", "notas.txt"] {
            let path = root.join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
        let mut found = Vec::new();
        collect(&root, DEPTH, &mut found);
        found.sort();
        assert_eq!(found, [root.join("a.JPG"), root.join("viaje/b.png")]);
        // Ninguna se puede abrir: no hay foto, y no es un error.
        assert!(read(Some(&root)).pixels.is_none());
        assert!(read(Some(&root.join("no existe"))).path.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_photo_changes_with_the_hour() {
        let seen: std::collections::HashSet<usize> = (0..50).map(|h| pick(h, 50, 0)).collect();
        assert!(seen.len() > 40, "{}", seen.len());
        assert!((0..100).all(|h| pick(h, 3, 2) < 3));
    }
}

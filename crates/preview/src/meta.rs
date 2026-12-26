//! Metadatos de imagen (Exif, IPTC, XMP y ubicación) con gexiv2, cargado en marcha.

use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::path::Path;
use std::sync::OnceLock;

type Ptr = *mut c_void;

struct Api {
    new: unsafe extern "C" fn() -> Ptr,
    open: unsafe extern "C" fn(Ptr, *const c_char, *mut *mut glib::ffi::GError) -> c_int,
    exif: unsafe extern "C" fn(Ptr) -> *mut *mut c_char,
    iptc: unsafe extern "C" fn(Ptr) -> *mut *mut c_char,
    xmp: unsafe extern "C" fn(Ptr) -> *mut *mut c_char,
    value: unsafe extern "C" fn(Ptr, *const c_char, *mut *mut glib::ffi::GError) -> *mut c_char,
    gps: unsafe extern "C" fn(Ptr, *mut c_double, *mut c_double, *mut c_double, *mut *mut glib::ffi::GError) -> c_int,
    save: unsafe extern "C" fn(Ptr, *const c_char, *mut *mut glib::ffi::GError) -> c_int,
    set_orientation: unsafe extern "C" fn(Ptr, c_int, *mut *mut glib::ffi::GError),
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        // SAFETY: firmas de `gexiv2-metadata.h` (0.14 y 0.16).
        let lib = libloading::Library::new("libgexiv2-0.16.so.4").or_else(|_| libloading::Library::new("libgexiv2.so.2")).ok()?;
        let api = Api {
            new: *lib.get(b"gexiv2_metadata_new\0").ok()?,
            open: *lib.get(b"gexiv2_metadata_open_path\0").ok()?,
            exif: *lib.get(b"gexiv2_metadata_get_exif_tags\0").ok()?,
            iptc: *lib.get(b"gexiv2_metadata_get_iptc_tags\0").ok()?,
            xmp: *lib.get(b"gexiv2_metadata_get_xmp_tags\0").ok()?,
            value: *lib.get(b"gexiv2_metadata_try_get_tag_interpreted_string\0").ok()?,
            gps: *lib.get(b"gexiv2_metadata_try_get_gps_info\0").ok()?,
            save: *lib.get(b"gexiv2_metadata_save_file\0").ok()?,
            set_orientation: *lib.get(b"gexiv2_metadata_try_set_orientation\0").ok()?,
        };
        if let Ok(init) = lib.get::<unsafe extern "C" fn() -> c_int>(b"gexiv2_initialize\0") {
            init();
        }
        std::mem::forget(lib);
        Some(api)
    })
    .as_ref()
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    /// (grupo, [(campo, valor)]): «Exif», «GPS», «IPTC», «XMP»…
    pub groups: Vec<(String, Vec<(String, String)>)>,
    /// Latitud, longitud y altitud.
    pub gps: Option<(f64, f64, f64)>,
}

struct Handle(Ptr, &'static Api);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: GObject propio.
        unsafe { glib::gobject_ffi::g_object_unref(self.0.cast()) }
    }
}

fn open(path: &Path) -> Option<Handle> {
    use std::os::unix::ffi::OsStrExt;
    let a = api()?;
    let c = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: objeto nuevo y ruta terminada en nulo.
    unsafe {
        let h = Handle((a.new)(), a);
        let mut err = std::ptr::null_mut();
        let ok = (a.open)(h.0, c.as_ptr(), &mut err) != 0;
        glib::ffi::g_clear_error(&mut err);
        ok.then_some(h)
    }
}

pub fn read(path: &Path) -> Metadata {
    let mut out = Metadata::default();
    let Some(h) = open(path) else { return out };
    // SAFETY: las listas y los textos son nuestros (transfer full).
    unsafe {
        for list in [h.1.exif, h.1.iptc, h.1.xmp] {
            let tags = list(h.0);
            if tags.is_null() {
                continue;
            }
            let mut i = 0;
            while !(*tags.add(i)).is_null() {
                let tag = CStr::from_ptr(*tags.add(i));
                let mut err = std::ptr::null_mut();
                let v = (h.1.value)(h.0, tag.as_ptr(), &mut err);
                glib::ffi::g_clear_error(&mut err);
                if !v.is_null() {
                    let value: String = CStr::from_ptr(v).to_string_lossy().chars().take(200).collect();
                    glib::ffi::g_free(v.cast());
                    push(&mut out, &tag.to_string_lossy(), value);
                }
                i += 1;
            }
            glib::ffi::g_strfreev(tags);
        }
        let (mut lon, mut lat, mut alt, mut err) = (0.0, 0.0, 0.0, std::ptr::null_mut());
        if (h.1.gps)(h.0, &mut lon, &mut lat, &mut alt, &mut err) != 0 && (lat != 0.0 || lon != 0.0) {
            out.gps = Some((lat, lon, alt));
        }
        glib::ffi::g_clear_error(&mut err);
    }
    out
}

fn push(out: &mut Metadata, tag: &str, value: String) {
    let parts: Vec<&str> = tag.splitn(3, '.').collect();
    let [family, group, name] = parts[..] else { return };
    let group = match (family, group) {
        ("Exif", "Image") => "TIFF",
        ("Exif", "Photo") => "Exif",
        ("Exif", "GPSInfo") => "GPS",
        ("Exif", "Thumbnail" | "Iop") => return,
        ("Exif", maker) => maker,
        ("Iptc", _) => "IPTC",
        _ => "XMP",
    };
    let value = value.trim();
    // Bloques binarios y campos sin nombre: no dicen nada a quien mira.
    if value.is_empty() || name.starts_with("0x") || name == "MakerNote" || (value.len() > 60 && !value.contains(char::is_alphabetic)) {
        return;
    }
    let entry = (spaced(name), value.to_string());
    match out.groups.iter_mut().find(|(g, _)| g == group) {
        Some((_, v)) => v.push(entry),
        None => out.groups.push((group.to_string(), vec![entry])),
    }
}

/// «DateTimeOriginal» → «Date Time Original».
fn spaced(name: &str) -> String {
    let c: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &ch) in c.iter().enumerate() {
        if i > 0 && ch.is_uppercase() && (c[i - 1].is_lowercase() || c.get(i + 1).is_some_and(|n| n.is_lowercase())) {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

/// Pasa los metadatos de `from` a `to` tras guardar una imagen editada. La orientación ya va
/// aplicada en los píxeles, así que queda en normal.
pub fn copy(from: &Path, to: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let (Some(h), Ok(c)) = (open(from), CString::new(to.as_os_str().as_bytes())) else { return false };
    // SAFETY: como en `open`.
    unsafe {
        let mut err = std::ptr::null_mut();
        (h.1.set_orientation)(h.0, 1, &mut err);
        glib::ffi::g_clear_error(&mut err);
        let ok = (h.1.save)(h.0, c.as_ptr(), &mut err) != 0;
        glib::ffi::g_clear_error(&mut err);
        ok
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tag_names_are_spaced() {
        assert_eq!(super::spaced("DateTimeOriginal"), "Date Time Original");
        assert_eq!(super::spaced("FNumber"), "F Number");
        assert_eq!(super::spaced("ISOSpeedRatings"), "ISO Speed Ratings");
    }
}

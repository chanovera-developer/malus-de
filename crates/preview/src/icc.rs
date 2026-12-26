//! Perfiles de color con Little CMS (`liblcms2`), cargado en marcha: nombre del perfil de una
//! imagen, paso a sRGB, cambio de perfil y prueba en pantalla.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::path::PathBuf;
use std::sync::OnceLock;

type H = *mut c_void;

struct Api {
    open: unsafe extern "C" fn(*const c_void, u32) -> H,
    srgb: unsafe extern "C" fn() -> H,
    close: unsafe extern "C" fn(H) -> c_int,
    transform: unsafe extern "C" fn(H, u32, H, u32, u32, u32) -> H,
    proof: unsafe extern "C" fn(H, u32, H, u32, H, u32, u32, u32) -> H,
    run: unsafe extern "C" fn(H, *const c_void, *mut c_void, u32),
    delete: unsafe extern "C" fn(H),
    info: unsafe extern "C" fn(H, c_int, *const c_char, *const c_char, *mut c_char, u32) -> u32,
    space: unsafe extern "C" fn(H) -> u32,
}

// SAFETY: solo punteros a funciones de una biblioteca que no se descarga.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        // SAFETY: firmas de `lcms2.h`.
        let lib = libloading::Library::new("liblcms2.so.2").ok()?;
        let api = Api {
            open: *lib.get(b"cmsOpenProfileFromMem\0").ok()?,
            srgb: *lib.get(b"cmsCreate_sRGBProfile\0").ok()?,
            close: *lib.get(b"cmsCloseProfile\0").ok()?,
            transform: *lib.get(b"cmsCreateTransform\0").ok()?,
            proof: *lib.get(b"cmsCreateProofingTransform\0").ok()?,
            run: *lib.get(b"cmsDoTransform\0").ok()?,
            delete: *lib.get(b"cmsDeleteTransform\0").ok()?,
            info: *lib.get(b"cmsGetProfileInfoASCII\0").ok()?,
            space: *lib.get(b"cmsGetColorSpace\0").ok()?,
        };
        std::mem::forget(lib);
        Some(api)
    })
    .as_ref()
}

/// `TYPE_BGRA_8`: 3 canales, 1 extra, 1 byte, orden invertido con el extra primero.
const BGRA8: u32 = (4 << 16) | (1 << 7) | (3 << 3) | 1 | (1 << 10) | (1 << 14);
const COPY_ALPHA: u32 = 0x0400_0000;
const SOFT_PROOF: u32 = 0x4000;
const RGB_SPACE: u32 = 0x5247_4220;

struct Profile(H);

impl Profile {
    fn open(data: Option<&[u8]>) -> Option<Self> {
        let a = api()?;
        // SAFETY: Little CMS copia lo que necesita del búfer.
        let h = unsafe { data.map_or_else(|| (a.srgb)(), |d| (a.open)(d.as_ptr().cast(), d.len() as u32)) };
        (!h.is_null()).then_some(Self(h))
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        if let Some(a) = api() {
            // SAFETY: perfil propio.
            unsafe { (a.close)(self.0) };
        }
    }
}

/// Nombre del perfil («Display P3»).
pub fn name(data: &[u8]) -> Option<String> {
    let a = api()?;
    let p = Profile::open(Some(data))?;
    let mut buf = [0 as c_char; 256];
    // SAFETY: búfer local de 256 bytes; idioma y país con sus tres bytes.
    unsafe {
        (a.info)(p.0, 0, c"en".as_ptr(), c"US".as_ptr(), buf.as_mut_ptr(), 255);
        Some(CStr::from_ptr(buf.as_ptr()).to_string_lossy().trim().to_string()).filter(|s| !s.is_empty())
    }
}

/// Convierte píxeles BGRA (sin premultiplicar) entre perfiles; `None` es sRGB. Los perfiles que no
/// son RGB no valen como origen ni destino.
pub fn convert(px: &mut [u8], from: Option<&[u8]>, to: Option<&[u8]>) -> bool {
    let Some(a) = api() else { return false };
    let (Some(f), Some(t)) = (Profile::open(from), Profile::open(to)) else { return false };
    // SAFETY: transformación en el sitio con el mismo formato de entrada y salida.
    unsafe {
        if (a.space)(f.0) != RGB_SPACE || (a.space)(t.0) != RGB_SPACE {
            return false;
        }
        run(a, (a.transform)(f.0, BGRA8, t.0, BGRA8, 0, COPY_ALPHA), px)
    }
}

/// Cómo se vería el sRGB `px` impreso o mostrado con `profile` (que puede ser CMYK o gris).
pub fn soft_proof(px: &mut [u8], profile: &[u8]) -> bool {
    let Some(a) = api() else { return false };
    let (Some(s), Some(p)) = (Profile::open(None), Profile::open(Some(profile))) else { return false };
    // SAFETY: como en `convert`.
    unsafe { run(a, (a.proof)(s.0, BGRA8, s.0, BGRA8, p.0, 0, 1, SOFT_PROOF | COPY_ALPHA), px) }
}

unsafe fn run(a: &Api, t: H, px: &mut [u8]) -> bool {
    if t.is_null() {
        return false;
    }
    let p = px.as_mut_ptr().cast::<c_void>();
    (a.run)(t, p, p, (px.len() / 4) as u32);
    (a.delete)(t);
    true
}

/// Perfiles instalados: (nombre, ruta), por nombre.
pub fn installed() -> Vec<(String, PathBuf)> {
    fn walk(dir: &std::path::Path, depth: usize, out: &mut Vec<(String, PathBuf)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && depth < 4 {
                walk(&p, depth + 1, out);
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("icc") || x.eq_ignore_ascii_case("icm")) {
                if let Some(n) = std::fs::read(&p).ok().and_then(|d| name(&d)) {
                    out.push((n, p));
                }
            }
        }
    }
    let mut dirs = vec![PathBuf::from("/usr/share/color/icc"), PathBuf::from("/usr/local/share/color/icc")];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/icc"));
    }
    let mut out = Vec::new();
    for d in dirs {
        walk(&d, 0, &mut out);
    }
    out.sort_by_key(|(n, _)| n.to_lowercase());
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn srgb_to_srgb_keeps_colors() {
        let mut px = vec![10, 120, 240, 255, 200, 30, 5, 128];
        let before = px.clone();
        if super::convert(&mut px, None, None) {
            assert!(px.iter().zip(&before).all(|(a, b)| a.abs_diff(*b) <= 1), "{px:?}");
        }
    }
}

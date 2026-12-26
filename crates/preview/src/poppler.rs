//! Poppler (`libpoppler-glib`) cargado en marcha: Fedora instala la biblioteca con el sistema,
//! pero no sus cabeceras, y así la app compila y arranca aunque falte.
//!
//! Un documento de Poppler no se puede usar desde dos hilos a la vez: cada hilo abre el suyo.
//! Coordenadas: las de [`crate::geom`]; las que Poppler da desde abajo se convierten aquí.

use crate::geom::Rect;
use crate::text::PageText;
use crate::{Error, Result};
use glib::ffi::{GBytes, GError, GList};
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr, CString};
use std::sync::OnceLock;

type Ptr = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct PRect {
    x1: c_double,
    y1: c_double,
    x2: c_double,
    y2: c_double,
}

#[repr(C)]
struct PDest {
    kind: c_int,
    page_num: c_int,
    left: c_double,
    bottom: c_double,
    right: c_double,
    top: c_double,
    zoom: c_double,
    named_dest: *const c_char,
}

/// Parte común de `PopplerAction`; el tercer campo es el destino o la dirección.
#[repr(C)]
struct PAction {
    kind: c_int,
    title: *const c_char,
    data: Ptr,
}

#[repr(C)]
struct PMapping {
    area: PRect,
    data: Ptr,
}

macro_rules! api {
    ($($name:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Api { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }
        impl Api {
            fn load() -> std::result::Result<Self, libloading::Error> {
                // SAFETY: biblioteca del sistema; las firmas son las de `poppler.h`.
                unsafe {
                    let lib = libloading::Library::new("libpoppler-glib.so.8")
                        .or_else(|_| libloading::Library::new("libpoppler-glib.so"))?;
                    let api = Self {
                        $($name: *lib.get(concat!("poppler_", stringify!($name), "\0").as_bytes())?,)*
                    };
                    std::mem::forget(lib);
                    Ok(api)
                }
            }
        }
    };
}

api! {
    document_new_from_bytes: fn(*mut GBytes, *const c_char, *mut *mut GError) -> Ptr;
    document_get_n_pages: fn(Ptr) -> c_int;
    document_get_page: fn(Ptr, c_int) -> Ptr;
    document_get_title: fn(Ptr) -> *mut c_char;
    document_get_author: fn(Ptr) -> *mut c_char;
    document_get_subject: fn(Ptr) -> *mut c_char;
    document_get_keywords: fn(Ptr) -> *mut c_char;
    document_get_creator: fn(Ptr) -> *mut c_char;
    document_get_producer: fn(Ptr) -> *mut c_char;
    document_get_pdf_version_string: fn(Ptr) -> *mut c_char;
    document_get_creation_date: fn(Ptr) -> libc::time_t;
    document_get_modification_date: fn(Ptr) -> libc::time_t;
    document_get_permissions: fn(Ptr) -> c_uint;
    document_find_dest: fn(Ptr, *const c_char) -> *mut PDest;
    dest_free: fn(*mut PDest);
    document_get_form_field: fn(Ptr, c_int) -> Ptr;
    document_save_to_fd: fn(Ptr, c_int, c_int, *mut *mut GError) -> c_int;
    page_get_size: fn(Ptr, *mut c_double, *mut c_double);
    page_get_label: fn(Ptr) -> *mut c_char;
    page_render: fn(Ptr, *mut cairo::ffi::cairo_t);
    page_render_for_printing: fn(Ptr, *mut cairo::ffi::cairo_t);
    page_get_text: fn(Ptr) -> *mut c_char;
    page_get_text_layout: fn(Ptr, *mut *mut PRect, *mut c_uint) -> c_int;
    page_get_link_mapping: fn(Ptr) -> *mut GList;
    page_free_link_mapping: fn(*mut GList);
    page_get_form_field_mapping: fn(Ptr) -> *mut GList;
    page_free_form_field_mapping: fn(*mut GList);
    index_iter_new: fn(Ptr) -> Ptr;
    index_iter_next: fn(Ptr) -> c_int;
    index_iter_get_child: fn(Ptr) -> Ptr;
    index_iter_get_action: fn(Ptr) -> *mut PAction;
    index_iter_free: fn(Ptr);
    action_free: fn(*mut PAction);
    form_field_get_field_type: fn(Ptr) -> c_int;
    form_field_get_id: fn(Ptr) -> c_int;
    form_field_get_font_size: fn(Ptr) -> c_double;
    form_field_is_read_only: fn(Ptr) -> c_int;
    form_field_get_alternate_ui_name: fn(Ptr) -> *mut c_char;
    form_field_get_name: fn(Ptr) -> *mut c_char;
    form_field_button_get_button_type: fn(Ptr) -> c_int;
    form_field_button_get_state: fn(Ptr) -> c_int;
    form_field_button_set_state: fn(Ptr, c_int);
    form_field_text_get_text: fn(Ptr) -> *mut c_char;
    form_field_text_set_text: fn(Ptr, *const c_char);
    form_field_text_get_text_type: fn(Ptr) -> c_int;
    form_field_text_get_max_len: fn(Ptr) -> c_int;
    form_field_text_is_password: fn(Ptr) -> c_int;
    form_field_choice_get_n_items: fn(Ptr) -> c_int;
    form_field_choice_get_item: fn(Ptr, c_int) -> *mut c_char;
    form_field_choice_is_item_selected: fn(Ptr, c_int) -> c_int;
    form_field_choice_unselect_all: fn(Ptr);
    form_field_choice_select_item: fn(Ptr, c_int);
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| Api::load().inspect_err(|e| tracing::warn!("Poppler no disponible: {e}")).ok()).as_ref()
}

pub fn available() -> bool {
    api().is_some()
}

/// Texto que Poppler entrega en propiedad.
unsafe fn take_string(p: *mut c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let s = CStr::from_ptr(p).to_string_lossy().into_owned();
    glib::ffi::g_free(p.cast());
    Some(s)
}

unsafe fn list<T>(mut l: *mut GList) -> Vec<*mut T> {
    let mut out = Vec::new();
    while !l.is_null() {
        out.push((*l).data.cast::<T>());
        l = (*l).next;
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    /// Página (desde 0) y, si se sabe, la altura desde arriba.
    Page(usize, Option<f64>),
    Uri(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub area: Rect,
    pub target: LinkTarget,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutlineItem {
    pub title: String,
    pub target: Option<LinkTarget>,
    pub children: Vec<OutlineItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FieldKind {
    Text { multiline: bool, password: bool, max_len: usize },
    Check,
    Radio,
    Choice(Vec<String>),
    /// Botones de acción y firmas: se ven, no se rellenan.
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue {
    Text(String),
    State(bool),
    Selected(Option<usize>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub id: i32,
    pub name: String,
    pub area: Rect,
    pub kind: FieldKind,
    pub value: FieldValue,
    pub font_size: f64,
    pub read_only: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Info {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
    pub creator: String,
    pub producer: String,
    pub version: String,
    pub created: Option<i64>,
    pub modified: Option<i64>,
    /// Lo que deja hacer el documento sin la contraseña del propietario (`PopplerPermissions`).
    pub permissions: u32,
}

pub const PERM_PRINT: u32 = 1 << 0;
pub const PERM_MODIFY: u32 = 1 << 1;
pub const PERM_COPY: u32 = 1 << 2;
pub const PERM_ANNOTATE: u32 = 1 << 3;
pub const PERM_FORMS: u32 = 1 << 4;
pub const PERM_ASSEMBLE: u32 = 1 << 6;

pub struct Doc {
    ptr: Ptr,
    api: &'static Api,
    /// Poppler lee los bytes en marcha: viven lo que el documento.
    _bytes: glib::Bytes,
}

impl Drop for Doc {
    fn drop(&mut self) {
        // SAFETY: `ptr` es un GObject propio.
        unsafe { glib::gobject_ffi::g_object_unref(self.ptr.cast()) }
    }
}

impl Doc {
    pub fn open(bytes: glib::Bytes, password: Option<&str>) -> Result<Self> {
        use glib::translate::{from_glib_full, ToGlibPtr};
        let api = api().ok_or_else(|| Error::new("Falta la biblioteca Poppler (poppler-glib)"))?;
        let pass = password.and_then(|p| CString::new(p).ok());
        let mut err: *mut GError = std::ptr::null_mut();
        // SAFETY: argumentos válidos y vivos durante la llamada.
        let ptr = unsafe {
            (api.document_new_from_bytes)(
                bytes.to_glib_none().0,
                pass.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
                &mut err,
            )
        };
        if ptr.is_null() {
            if err.is_null() {
                return Err(Error::new("PDF dañado"));
            }
            // SAFETY: GError propio.
            let e: glib::Error = unsafe { from_glib_full(err) };
            // POPPLER_ERROR_ENCRYPTED = 1
            let code = e.message().to_ascii_lowercase();
            return Err(if code.contains("encrypt") || code.contains("password") { Error::Password } else { Error::new(e.message()) });
        }
        Ok(Self { ptr, api, _bytes: bytes })
    }

    pub fn n_pages(&self) -> usize {
        // SAFETY: documento vivo.
        unsafe { (self.api.document_get_n_pages)(self.ptr) }.max(0) as usize
    }

    pub fn page(&self, index: usize) -> Option<PageRef<'_>> {
        // SAFETY: Poppler devuelve nulo si no existe.
        let ptr = unsafe { (self.api.document_get_page)(self.ptr, index as c_int) };
        (!ptr.is_null()).then_some(PageRef { ptr, doc: self })
    }

    pub fn info(&self) -> Info {
        let a = self.api;
        // SAFETY: getters del documento vivo; los textos son nuestros.
        unsafe {
            let s = |f: unsafe extern "C" fn(Ptr) -> *mut c_char| take_string(f(self.ptr)).unwrap_or_default();
            let d = |f: unsafe extern "C" fn(Ptr) -> libc::time_t| Some(f(self.ptr)).filter(|&t| t > 0);
            Info {
                title: s(a.document_get_title),
                author: s(a.document_get_author),
                subject: s(a.document_get_subject),
                keywords: s(a.document_get_keywords),
                creator: s(a.document_get_creator),
                producer: s(a.document_get_producer),
                version: s(a.document_get_pdf_version_string),
                created: d(a.document_get_creation_date),
                modified: d(a.document_get_modification_date),
                permissions: (a.document_get_permissions)(self.ptr),
            }
        }
    }

    unsafe fn action_target(&self, action: *const PAction) -> Option<LinkTarget> {
        const GOTO_DEST: c_int = 2;
        const URI: c_int = 5;
        const NAMED: c_int = 8;
        let action = action.as_ref()?;
        match action.kind {
            GOTO_DEST => {
                let dest = action.data.cast::<PDest>().as_ref()?;
                if dest.kind == NAMED {
                    let found = (self.api.document_find_dest)(self.ptr, dest.named_dest);
                    let out = found.as_ref().and_then(|d| self.dest_target(d));
                    if !found.is_null() {
                        (self.api.dest_free)(found);
                    }
                    out
                } else {
                    self.dest_target(dest)
                }
            }
            URI => (!action.data.is_null())
                .then(|| LinkTarget::Uri(CStr::from_ptr(action.data.cast()).to_string_lossy().into_owned())),
            _ => None,
        }
    }

    fn dest_target(&self, d: &PDest) -> Option<LinkTarget> {
        let index = usize::try_from(d.page_num - 1).ok()?;
        let h = self.page(index)?.size().1;
        let top = (d.top > 0.0).then(|| (h - d.top).clamp(0.0, h));
        Some(LinkTarget::Page(index, top))
    }

    pub fn outline(&self) -> Vec<OutlineItem> {
        // SAFETY: el iterador es nuestro y se libera en `outline_level`.
        unsafe { self.outline_level((self.api.index_iter_new)(self.ptr), 0) }
    }

    unsafe fn outline_level(&self, iter: Ptr, depth: usize) -> Vec<OutlineItem> {
        let mut out = Vec::new();
        if iter.is_null() {
            return out;
        }
        // Un índice con ciclos no debe colgar la app.
        if depth < 24 {
            loop {
                let action = (self.api.index_iter_get_action)(iter);
                if let Some(a) = action.as_ref() {
                    let title = if a.title.is_null() { String::new() } else { CStr::from_ptr(a.title).to_string_lossy().into_owned() };
                    let target = self.action_target(action);
                    (self.api.action_free)(action);
                    let children = self.outline_level((self.api.index_iter_get_child)(iter), depth + 1);
                    out.push(OutlineItem { title, target, children });
                }
                if out.len() > 20_000 || (self.api.index_iter_next)(iter) == 0 {
                    break;
                }
            }
        }
        (self.api.index_iter_free)(iter);
        out
    }

    /// Cambia el valor de un campo de formulario; al volver a dibujar la página, se ve.
    pub fn set_field(&self, id: i32, value: &FieldValue) {
        let a = self.api;
        // SAFETY: el campo es un GObject con referencia nuestra.
        unsafe {
            let f = (a.document_get_form_field)(self.ptr, id);
            if f.is_null() {
                return;
            }
            // 1 botón, 2 texto, 3 lista.
            match ((a.form_field_get_field_type)(f), value) {
                (1, FieldValue::State(on)) => (a.form_field_button_set_state)(f, c_int::from(*on)),
                (2, FieldValue::Text(s)) => {
                    if let Ok(s) = CString::new(s.as_str()) {
                        (a.form_field_text_set_text)(f, s.as_ptr());
                    }
                }
                (3, FieldValue::Selected(i)) => {
                    (a.form_field_choice_unselect_all)(f);
                    if let Some(i) = i {
                        (a.form_field_choice_select_item)(f, *i as c_int);
                    }
                }
                _ => {}
            }
            glib::gobject_ffi::g_object_unref(f.cast());
        }
    }

    /// El PDF con los formularios como estén ahora.
    pub fn save(&self) -> Result<Vec<u8>> {
        use std::io::{Read, Seek};
        use std::os::fd::{AsRawFd, IntoRawFd};
        let mut file = tempfile()?;
        // Poppler cierra el descriptor que recibe.
        let fd = file.try_clone().map_err(Error::new)?.into_raw_fd();
        let mut err: *mut GError = std::ptr::null_mut();
        // SAFETY: descriptor válido que pasa a ser de Poppler.
        let ok = unsafe { (self.api.document_save_to_fd)(self.ptr, fd, 1, &mut err) };
        if ok == 0 {
            // SAFETY: GError propio si no es nulo.
            unsafe { glib::ffi::g_clear_error(&mut err) };
            return Err(Error::new("No se pudo guardar el formulario"));
        }
        debug_assert!(file.as_raw_fd() >= 0);
        file.rewind().map_err(Error::new)?;
        let mut out = Vec::new();
        file.read_to_end(&mut out).map_err(Error::new)?;
        Ok(out)
    }
}

/// Archivo anónimo en memoria.
fn tempfile() -> Result<std::fs::File> {
    use std::os::fd::FromRawFd;
    // SAFETY: nombre terminado en nulo; el descriptor pasa a `File`.
    unsafe {
        let fd = libc::memfd_create(c"malus-preview".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return Err(Error::new(std::io::Error::last_os_error()));
        }
        Ok(std::fs::File::from_raw_fd(fd))
    }
}

pub struct PageRef<'a> {
    ptr: Ptr,
    doc: &'a Doc,
}

impl Drop for PageRef<'_> {
    fn drop(&mut self) {
        // SAFETY: GObject propio.
        unsafe { glib::gobject_ffi::g_object_unref(self.ptr.cast()) }
    }
}

impl PageRef<'_> {
    pub fn size(&self) -> (f64, f64) {
        let (mut w, mut h) = (0.0, 0.0);
        // SAFETY: punteros a variables locales.
        unsafe { (self.doc.api.page_get_size)(self.ptr, &mut w, &mut h) };
        (w.max(1.0), h.max(1.0))
    }

    pub fn label(&self) -> Option<String> {
        // SAFETY: página viva.
        unsafe { take_string((self.doc.api.page_get_label)(self.ptr)) }
    }

    pub fn render(&self, cr: &cairo::Context) {
        // SAFETY: contexto vivo.
        unsafe { (self.doc.api.page_render)(self.ptr, cr.to_raw_none()) }
    }

    /// Para imprimir o exportar a otro PDF: vectorial y sin adornos de pantalla.
    pub fn render_for_printing(&self, cr: &cairo::Context) {
        // SAFETY: contexto vivo.
        unsafe { (self.doc.api.page_render_for_printing)(self.ptr, cr.to_raw_none()) }
    }

    pub fn text(&self) -> PageText {
        let a = self.doc.api;
        // SAFETY: Poppler reserva la lista y nosotros la liberamos.
        unsafe {
            let chars: Vec<char> = take_string((a.page_get_text)(self.ptr)).unwrap_or_default().chars().collect();
            let (mut rects, mut n) = (std::ptr::null_mut::<PRect>(), 0u32);
            if (a.page_get_text_layout)(self.ptr, &mut rects, &mut n) == 0 || rects.is_null() {
                return PageText::default();
            }
            let mut out: Vec<Rect> = std::slice::from_raw_parts(rects, n as usize)
                .iter()
                .map(|r| Rect::between((r.x1, r.y1), (r.x2, r.y2)))
                .collect();
            glib::ffi::g_free(rects.cast());
            out.resize(chars.len(), Rect::default());
            for (c, r) in chars.iter().zip(&mut out) {
                if *c == '\n' {
                    *r = Rect::default();
                }
            }
            PageText { chars, rects: out }
        }
    }

    fn area(&self, r: &PRect) -> Rect {
        let h = self.size().1;
        Rect::between((r.x1, h - r.y1), (r.x2, h - r.y2))
    }

    pub fn links(&self) -> Vec<Link> {
        // SAFETY: la lista se libera con su función.
        unsafe {
            let l = (self.doc.api.page_get_link_mapping)(self.ptr);
            let out = list::<PMapping>(l)
                .into_iter()
                .filter_map(|m| {
                    let m = &*m;
                    let target = self.doc.action_target(m.data.cast())?;
                    Some(Link { area: self.area(&m.area), target })
                })
                .collect();
            (self.doc.api.page_free_link_mapping)(l);
            out
        }
    }

    pub fn fields(&self) -> Vec<Field> {
        let a = self.doc.api;
        // SAFETY: igual que en `links`; los campos viven lo que la lista.
        unsafe {
            let l = (a.page_get_form_field_mapping)(self.ptr);
            let out = list::<PMapping>(l)
                .into_iter()
                // Poppler los da al revés de como van en la página.
                .rev()
                .map(|m| {
                    let m = &*m;
                    let f = m.data;
                    let (kind, value) = match (a.form_field_get_field_type)(f) {
                        1 => {
                            let state = FieldValue::State((a.form_field_button_get_state)(f) != 0);
                            // 0 pulsador, 1 casilla, 2 opción.
                            match (a.form_field_button_get_button_type)(f) {
                                1 => (FieldKind::Check, state),
                                2 => (FieldKind::Radio, state),
                                _ => (FieldKind::Other, state),
                            }
                        }
                        2 => {
                            let text = take_string((a.form_field_text_get_text)(f)).unwrap_or_default();
                            let kind = FieldKind::Text {
                                multiline: (a.form_field_text_get_text_type)(f) == 1,
                                password: (a.form_field_text_is_password)(f) != 0,
                                max_len: (a.form_field_text_get_max_len)(f).max(0) as usize,
                            };
                            (kind, FieldValue::Text(text))
                        }
                        3 => {
                            let n = (a.form_field_choice_get_n_items)(f).max(0);
                            let items =
                                (0..n).map(|i| take_string((a.form_field_choice_get_item)(f, i)).unwrap_or_default()).collect();
                            let sel = (0..n).find(|&i| (a.form_field_choice_is_item_selected)(f, i) != 0);
                            (FieldKind::Choice(items), FieldValue::Selected(sel.map(|i| i as usize)))
                        }
                        _ => (FieldKind::Other, FieldValue::State(false)),
                    };
                    let name = take_string((a.form_field_get_alternate_ui_name)(f))
                        .filter(|s| !s.is_empty())
                        .or_else(|| take_string((a.form_field_get_name)(f)))
                        .unwrap_or_default();
                    Field {
                        id: (a.form_field_get_id)(f),
                        name,
                        area: self.area(&m.area),
                        kind,
                        value,
                        font_size: (a.form_field_get_font_size)(f),
                        read_only: (a.form_field_is_read_only)(f) != 0,
                    }
                })
                .collect();
            (a.page_free_form_field_mapping)(l);
            out
        }
    }
}

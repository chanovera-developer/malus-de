//! Iniciar sesión en Google y Microsoft con el navegador.
//!
//! Lo hace `libgoa-backend`, la biblioteca de GOA: usa sus permisos con cada servicio y se queda con las
//! claves. Trae su propia ventana, que aquí va dentro de una que nunca se enseña; el botón que abre el
//! navegador se pulsa solo. Si una versión nueva cambia ese botón, se enseña la suya, que también sirve.
//!
//! Se carga al usarla: GOA es opcional.

use crate::goa::Problem;
use glib::ffi::{gboolean, gpointer, GError};
use glib::gobject_ffi::GObject;
use glib::translate::*;
use gtk4::prelude::*;
use libadwaita::prelude::*;
use std::ffi::{c_char, CStr, CString};
use std::ptr;

type Ready = unsafe extern "C" fn(*mut GObject, *mut gio::ffi::GAsyncResult, gpointer);
type Cancel = *mut gio::ffi::GCancellable;

struct Api {
    client_new: unsafe extern "C" fn(Cancel, Ready, gpointer),
    client_new_finish: unsafe extern "C" fn(*mut gio::ffi::GAsyncResult, *mut *mut GError) -> *mut GObject,
    lookup_by_id: unsafe extern "C" fn(*mut GObject, *const c_char) -> *mut GObject,
    provider: unsafe extern "C" fn(*const c_char) -> *mut GObject,
    add: unsafe extern "C" fn(*mut GObject, *mut GObject, *mut gtk4::ffi::GtkWidget, Cancel, Ready, gpointer),
    add_finish: unsafe extern "C" fn(*mut GObject, *mut gio::ffi::GAsyncResult, *mut *mut GError) -> *mut GObject,
    refresh: unsafe extern "C" fn(*mut GObject, *mut GObject, *mut GObject, *mut gtk4::ffi::GtkWidget, Cancel, Ready, gpointer),
    refresh_finish: unsafe extern "C" fn(*mut GObject, *mut gio::ffi::GAsyncResult, *mut *mut GError) -> gboolean,
}

impl Api {
    fn load() -> Result<Self, libloading::Error> {
        // SAFETY: las firmas son las de goaclient.h y goaprovider.h, de la API estable 1.0 de GOA. Las
        // bibliotecas registran tipos de GObject, que no se pueden quitar: no se descargan nunca.
        unsafe {
            let open = |name: &str| libloading::Library::new(name).map(|library| &*Box::leak(Box::new(library)));
            let goa = open("libgoa-1.0.so.0")?;
            let backend = open("libgoa-backend-1.0.so.2")?;
            Ok(Self {
                client_new: *goa.get(b"goa_client_new\0")?,
                client_new_finish: *goa.get(b"goa_client_new_finish\0")?,
                lookup_by_id: *goa.get(b"goa_client_lookup_by_id\0")?,
                provider: *backend.get(b"goa_provider_get_for_provider_type\0")?,
                add: *backend.get(b"goa_provider_add_account\0")?,
                add_finish: *backend.get(b"goa_provider_add_account_finish\0")?,
                refresh: *backend.get(b"goa_provider_refresh_account\0")?,
                refresh_finish: *backend.get(b"goa_provider_refresh_account_finish\0")?,
            })
        }
    }

    fn get() -> Result<&'static Self, Problem> {
        thread_local!(static API: std::cell::OnceCell<&'static Api> = const { std::cell::OnceCell::new() });
        if let Some(api) = API.with(|cell| cell.get().copied()) {
            return Ok(api);
        }
        let api: &'static Self = Box::leak(Box::new(Self::load().map_err(|err| Problem::Other(err.to_string()))?));
        API.with(|cell| {
            let _ = cell.set(api);
        });
        Ok(api)
    }
}

type Then = Box<dyn FnOnce(*mut GObject, *mut gio::ffi::GAsyncResult)>;

/// La función de C a la que llama GOA al terminar: `data` es un [`Then`].
unsafe extern "C" fn finished(source: *mut GObject, result: *mut gio::ffi::GAsyncResult, data: gpointer) {
    // SAFETY: `data` viene de `pass` y GOA llama una sola vez.
    let then = unsafe { Box::from_raw(data.cast::<Then>()) };
    then(source, result);
}

fn pass(then: impl FnOnce(*mut GObject, *mut gio::ffi::GAsyncResult) + 'static) -> gpointer {
    Box::into_raw(Box::new(Box::new(then) as Then)).cast()
}

/// El resultado de una función `_finish`: lo que devuelve, si no hubo error.
fn outcome<T>(finish: impl FnOnce(*mut *mut GError) -> T) -> Result<T, Problem> {
    let mut error = ptr::null_mut();
    let value = finish(&mut error);
    if error.is_null() {
        Ok(value)
    } else {
        // SAFETY: es un GError que ahora es nuestro.
        Err(match Problem::from(unsafe { from_glib_full::<_, glib::Error>(error) }) {
            // «…el estado 0 ((null))»: no hubo respuesta.
            Problem::Other(text) if text.contains("(null)") => Problem::Unreachable,
            problem => problem,
        })
    }
}

/// Abre el navegador para agregar una cuenta de `provider` («google», «ms_graph») o, con `id`, para volver a
/// entrar en una que ya está. Llama a `done` al terminar, también si se cancela.
pub(crate) fn sign_in(provider: &str, id: Option<&str>, cancel: &gio::Cancellable, done: impl FnOnce(Result<(), Problem>) + 'static) {
    let api = match Api::get() {
        Ok(api) => api,
        Err(problem) => return done(Err(problem)),
    };
    let provider = CString::new(provider).expect("sin ceros");
    let id = id.and_then(|id| CString::new(id).ok());
    let host = libadwaita::Window::builder().default_width(460).default_height(480).build();
    let parent = gtk4::Box::builder().build();
    host.set_content(Some(&parent));
    let stop = cancel.clone();
    let connected = pass(move |_, result| {
        // SAFETY: `result` es el de `goa_client_new`.
        let client = outcome(|error| unsafe { (api.client_new_finish)(result, error) });
        // SAFETY: devuelve una referencia nuestra.
        let client: glib::Object = match client.map(|client| unsafe { from_glib_full(client) }) {
            Ok(client) => client,
            Err(problem) => return done(Err(problem)),
        };
        start(api, &client, &provider, id.as_deref(), &host, &parent, &stop, done);
    });
    // SAFETY: `finished` recibe el `Then` de `connected`.
    unsafe { (api.client_new)(cancel.to_glib_none().0, finished, connected) };
}

#[allow(clippy::too_many_arguments)]
fn start(
    api: &'static Api,
    client: &glib::Object,
    provider: &CStr,
    id: Option<&CStr>,
    host: &libadwaita::Window,
    parent: &gtk4::Box,
    cancel: &gio::Cancellable,
    done: impl FnOnce(Result<(), Problem>) + 'static,
) {
    // SAFETY: devuelve una referencia nuestra, o nulo si esta versión de GOA no tiene el proveedor.
    let provider: Option<glib::Object> = unsafe { from_glib_full((api.provider)(provider.as_ptr())) };
    let Some(provider) = provider else { return done(Err(Problem::NotSupported)) };
    let (client_ptr, parent_ptr) = (client.as_ptr(), parent.upcast_ref::<gtk4::Widget>().to_glib_none().0);
    let window = host.clone();
    match id {
        None => {
            let ready = pass(move |source, result| {
                // SAFETY: la cuenta que devuelve es una referencia nuestra, que se suelta.
                let account = outcome(|error| unsafe { (api.add_finish)(source, result, error) });
                let account = account.map(|account| drop(unsafe { from_glib_full::<_, Option<glib::Object>>(account) }));
                window.destroy();
                done(account);
            });
            // SAFETY: todo vive durante la llamada, y GOA guarda sus referencias.
            unsafe { (api.add)(provider.as_ptr(), client_ptr, parent_ptr, cancel.to_glib_none().0, finished, ready) };
        }
        Some(id) => {
            // SAFETY: referencia nuestra, o nulo.
            let account: Option<glib::Object> = unsafe { from_glib_full((api.lookup_by_id)(client_ptr, id.as_ptr())) };
            let Some(account) = account else { return done(Err(Problem::NotSupported)) };
            let ready = pass(move |source, result| {
                // SAFETY: `result` es el de esta llamada.
                let refreshed = outcome(|error| unsafe { (api.refresh_finish)(source, result, error) });
                window.destroy();
                done(refreshed.map(drop));
            });
            // SAFETY: como arriba.
            unsafe { (api.refresh)(provider.as_ptr(), client_ptr, account.as_ptr(), parent_ptr, cancel.to_glib_none().0, finished, ready) };
        }
    }
    if cancel.is_cancelled() {
        return;
    }
    match host.visible_dialog().and_then(|dialog| browser_button(dialog.upcast_ref())) {
        Some(button) => button.emit_by_name::<()>("link-activated", &[]),
        None => {
            tracing::warn!("GOA ha cambiado su ventana: se enseña tal cual");
            host.present();
        }
    }
}

/// El botón «Iniciar sesión…» de la ventana de GOA.
fn browser_button(widget: &gtk4::Widget) -> Option<gtk4::Widget> {
    if widget.type_().name() == "GoaAuthflowButton" {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        if let Some(found) = browser_button(&next) {
            return Some(found);
        }
        child = next.next_sibling();
    }
    None
}

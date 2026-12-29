//! Un `app_id` propio para una ventana suelta.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::Window;

/// Asigna a `win` un `app_id` distinto del de su aplicación, para que el compositor la reconozca. GTK pone
/// el mismo a todas; GDK (≥ 4.10) permite cambiarlo con `gdk_wayland_toplevel_set_application_id`, que se
/// llama directamente desde `libgtk-4`. Hay que hacerlo antes de enseñarla.
pub fn set_app_id(win: &impl IsA<Window>, app_id: impl Into<String>) {
    use glib::translate::ToGlibPtr;
    extern "C" {
        fn gdk_wayland_toplevel_set_application_id(
            toplevel: *mut gtk4::gdk::ffi::GdkToplevel,
            application_id: *const std::ffi::c_char,
        ) -> glib::ffi::gboolean;
    }
    let Ok(id) = std::ffi::CString::new(app_id.into()) else { return };
    let id = std::rc::Rc::new(id);
    let apply = move |w: &Window| {
        // Solo en Wayland: en otros sistemas gráficos la función no aplica a este tipo de superficie.
        let Some(surface) = w.surface().filter(|s| s.type_().name() == "GdkWaylandToplevel") else { return };
        let toplevel: *mut gtk4::gdk::ffi::GdkSurface = surface.to_glib_none().0;
        // SAFETY: la superficie es un `GdkWaylandToplevel` vivo y `id` acaba en nulo; GDK copia el texto.
        unsafe {
            gdk_wayland_toplevel_set_application_id(toplevel.cast(), id.as_ptr());
        }
    };
    // `GtkApplication` vuelve a escribir el id de la aplicación al registrar la ventana, después de
    // `realize`. Se repite al mapear (GDK lo envía entonces como `xdg_toplevel.set_app_id`) y en el
    // siguiente ciclo, para quedar siempre por encima del valor de la aplicación.
    let win = win.as_ref();
    let first = apply.clone();
    win.connect_realize(move |w| first(w));
    win.connect_map(move |w| {
        apply(w);
        let (apply, weak) = (apply.clone(), w.downgrade());
        glib::idle_add_local_once(move || {
            if let Some(w) = weak.upgrade() {
                apply(&w);
            }
        });
    });
}

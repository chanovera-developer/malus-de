//! Pantallas: cuál es la principal, cómo se recuerda cada una y cómo desconectarla sin tropiezos.

use gtk4::gdk;
use gtk4::prelude::*;
use malus_de_common::config::DisplaysConfig;

/// Las conectadas.
pub fn all() -> Vec<gdk::Monitor> {
    let Some(display) = gdk::Display::default() else { return Vec::new() };
    let monitors = display.monitors();
    (0..monitors.n_items())
        .filter_map(|i| monitors.item(i).and_downcast::<gdk::Monitor>())
        .filter(|m| m.is_valid())
        .collect()
}

/// Identidad con la que se recuerda lo que hay en una pantalla (la misma que usa la barra de menús).
pub fn key(monitor: &gdk::Monitor) -> String {
    malus_de_common::config::menubar_display_key(
        monitor.manufacturer().as_deref(),
        monitor.model().as_deref(),
        monitor.connector().as_deref(),
    )
}

/// Puesto de la principal en la lista: la elegida en Ajustes o, si no está, la primera.
pub fn primary_index(monitors: &[gdk::Monitor], displays: &DisplaysConfig) -> usize {
    displays
        .primary_output()
        .and_then(|cfg| {
            monitors.iter().position(|monitor| {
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

/// Desconecta el manejador interno `invalidate` de `gtk4-layer-shell` sobre este monitor.
/// De lo contrario, al quitar un monitor físico (`wl_registry.global_remove`), `gtk4-layer-shell`
/// llama a `gtk_layer_set_monitor(win, NULL)` y remapea/destruye `zwlr_layer_surface_v1`,
/// provocando que GTK4 envíe `commit()` tras destruir y Smithay 0.7.0 cierre el proceso con `InvalidSize`.
pub fn disconnect_layer_shell_invalidate(monitor: &gdk::Monitor) {
    use gtk4::glib::translate::{IntoGlib, ToGlibPtr};
    let mon_type = gdk::Monitor::static_type().into_glib();
    let mon_ptr: *mut gdk::ffi::GdkMonitor = monitor.to_glib_none().0;
    unsafe {
        let sig_id = gtk4::glib::gobject_ffi::g_signal_lookup(c"invalidate".as_ptr(), mon_type);
        if sig_id != 0 {
            gtk4::glib::gobject_ffi::g_signal_handlers_disconnect_matched(
                mon_ptr as *mut gtk4::glib::gobject_ffi::GObject,
                gtk4::glib::gobject_ffi::G_SIGNAL_MATCH_ID,
                sig_id,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
    }
}

//! `gtk_shell1`: el protocolo con el que GTK sabe que el escritorio tiene barra de menús global.
//!
//! Al anunciar `global_menu_bar`, las aplicaciones GTK que publican su menú por D-Bus
//! (`gtk_application_set_menubar`, como GIMP) dejan de dibujarlo en la ventana y dicen dónde está.
//! El compositor guarda esa dirección en la superficie y la manda a la barra superior con la
//! ventana activa; quien lee el menú es la barra.

use crate::state::MalusState;
use malus_de_common::ipc::GtkMenuAddress;
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, Weak,
};
use smithay::wayland::compositor::with_states;
use std::sync::Mutex;

#[allow(non_upper_case_globals, non_camel_case_types, dead_code, unused_imports, clippy::all)]
mod protocol {
    use wayland_server;
    use wayland_server::protocol::*;

    pub mod __interfaces {
        use wayland_server::backend as wayland_backend;
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/gtk-shell.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("protocols/gtk-shell.xml");
}

use protocol::gtk_shell1::{self, GtkShell1};
use protocol::gtk_surface1::{self, GtkSurface1};

/// Ver el comentario del XML: con las versiones siguientes GTK cambia más que el menú.
const VERSION: u32 = 1;
/// Bit de `capabilities`: el escritorio muestra la barra de menús.
const GLOBAL_MENU_BAR: u32 = 2;

pub fn create_global(display: &DisplayHandle) -> GlobalId {
    display.create_global::<MalusState, GtkShell1, _>(VERSION, ())
}

/// Dirección del menú que la aplicación dio para esta ventana.
#[derive(Default)]
struct SurfaceMenu(Mutex<Option<GtkMenuAddress>>);

pub fn menu_of(surface: &WlSurface) -> Option<GtkMenuAddress> {
    with_states(surface, |states| {
        states.data_map.get::<SurfaceMenu>()?.0.lock().unwrap().clone()
    })
}

/// Sin conexión o sin menú no hay nada que mostrar.
fn address(
    bus: Option<String>,
    menubar: Option<String>,
    application: Option<String>,
    window: Option<String>,
) -> Option<GtkMenuAddress> {
    Some(GtkMenuAddress {
        bus: bus.filter(|b| !b.is_empty())?,
        menubar: menubar.filter(|m| m.starts_with('/'))?,
        application: application.filter(|p| p.starts_with('/')),
        window: window.filter(|p| p.starts_with('/')),
    })
}

impl GlobalDispatch<GtkShell1, ()> for MalusState {
    fn bind(
        _state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<GtkShell1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let shell = data_init.init(resource, ());
        shell.capabilities(GLOBAL_MENU_BAR);
    }
}

impl Dispatch<GtkShell1, ()> for MalusState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _shell: &GtkShell1,
        request: gtk_shell1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let gtk_shell1::Request::GetGtkSurface { gtk_surface, surface } = request {
            data_init.init(gtk_surface, surface.downgrade());
        }
    }
}

impl Dispatch<GtkSurface1, Weak<WlSurface>> for MalusState {
    fn request(
        state: &mut Self,
        _client: &Client,
        _gtk_surface: &GtkSurface1,
        request: gtk_surface1::Request,
        surface: &Weak<WlSurface>,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        let gtk_surface1::Request::SetDbusProperties {
            menubar_path,
            window_object_path,
            application_object_path,
            unique_bus_name,
            ..
        } = request
        else {
            return;
        };
        let Ok(surface) = surface.upgrade() else {
            return;
        };
        let menu = address(unique_bus_name, menubar_path, application_object_path, window_object_path);
        with_states(&surface, |states| {
            states.data_map.insert_if_missing_threadsafe(SurfaceMenu::default);
            *states.data_map.get::<SurfaceMenu>().unwrap().0.lock().unwrap() = menu;
        });
        let focus = state.seat.get_keyboard().and_then(|kb| kb.current_focus());
        if focus.as_ref() == Some(&surface) {
            state.notify_active_app(focus.as_ref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_without_menubar_or_bus_has_no_menu() {
        let s = |t: &str| Some(t.to_string());
        assert_eq!(address(s(":1.5"), None, s("/org/x"), None), None);
        assert_eq!(address(s(""), s("/org/x/menus/menubar"), None, None), None);
        assert_eq!(address(None, s("/org/x/menus/menubar"), None, None), None);
        assert_eq!(
            address(s(":1.5"), s("/org/x/menus/menubar"), s("/org/x"), s("")),
            Some(GtkMenuAddress {
                bus: ":1.5".into(),
                menubar: "/org/x/menus/menubar".into(),
                application: s("/org/x"),
                window: None,
            })
        );
    }
}

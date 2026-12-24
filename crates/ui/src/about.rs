//! La ventana «Acerca de …» de una app (la de macOS):
//!
//! ```text
//! ┌──────────────────────────────┐
//! │ ● ○ ○                        │  cerrar; minimizar y zoom, apagados
//! │            [icono]           │  52 px
//! │            Tienda            │
//! │        Versión 0.1.0         │
//! │  Copyright © 2026 Equipo …   │
//! │ Todos los derechos reservados│
//! └──────────────────────────────┘
//! ```
//!
//! Una sola a la vez: si ya está abierta, se trae al frente.

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, Align, Box as GtkBox, Justification, Label, Orientation, WindowHandle};
use std::cell::RefCell;

const ICON_SIZE: i32 = 52;

/// Por encima de la hoja común de la barra lateral (prioridad de usuario).
const CSS: &str = "
window.mui-about, window.mui-about.background { background-color: @view_bg_color; color: @view_fg_color; }
box.mui-about-bar { min-height: 32px; padding: 0; background: none; box-shadow: none; }
box.mui-about-content { padding: 14px 24px 22px; }
image.mui-about-icon { -gtk-icon-shadow: 0 3px 8px rgba(0, 0, 0, 0.22); }
label.mui-about-title { margin-top: 12px; font-size: 15px; font-weight: 700; }
label.mui-about-version { margin-top: 8px; font-size: 12px; color: alpha(@view_fg_color, 0.85); }
label.mui-about-copyright { margin-top: 10px; font-size: 12px; color: alpha(@view_fg_color, 0.85); }
";

thread_local! {
    static CSS_READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static OPEN: RefCell<Option<glib::WeakRef<gtk4::Window>>> = const { RefCell::new(None) };
}

/// Icono de la app desde el SVG del repositorio, rasterizado al doble para pantallas HiDPI.
fn icon(about: &About) -> gtk4::Image {
    let image = gtk4::Image::builder()
        .pixel_size(ICON_SIZE)
        .halign(Align::Center)
        .css_classes(["mui-about-icon"])
        .build();
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(about.logo.as_bytes()));
    let px = ICON_SIZE * 4;
    match gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(&stream, px, px, true, gio::Cancellable::NONE) {
        Ok(pixbuf) => image.set_paintable(Some(&gdk::Texture::for_pixbuf(&pixbuf))),
        Err(_) => image.set_icon_name(Some(about.app_id)),
    }
    image
}

/// Lo que dice la ventana.
pub struct About<'a> {
    pub app_id: &'a str,
    /// Título de la ventana («Acerca de Tienda»), que no se ve pero lo usa el sistema.
    pub title: &'a str,
    pub name: &'a str,
    pub version: &'a str,
    pub copyright: &'a str,
    /// SVG del icono.
    pub logo: &'static str,
}

fn install_css() {
    if CSS_READY.with(|c| c.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(&display, &provider, gtk4::STYLE_PROVIDER_PRIORITY_USER + 4);
}

pub fn show(parent: &gtk4::Window, about: &About) {
    install_css();
    if let Some(win) = OPEN.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade())) {
        win.present();
        return;
    }
    let win = gtk4::Window::builder()
        .title(about.title)
        .transient_for(parent)
        .default_width(284)
        .resizable(false)
        .css_classes(["mui-about"])
        .build();

    // Semáforos: solo cerrar, seguido de minimizar y zoom apagados.
    // Minimizar y zoom no aplican a esta ventana: puntos apagados.
    let bar = GtkBox::builder().css_classes(["mui-about-bar"]).build();
    bar.append(&crate::lights::traffic_lights(crate::lights::Lights::CloseWithDimmed));
    win.set_titlebar(Some(&WindowHandle::builder().child(&bar).build()));

    let content = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["mui-about-content"]).build();
    let label = |text: &str, class: &str| {
        Label::builder().label(text).halign(Align::Center).justify(Justification::Center).css_classes([class]).build()
    };
    content.append(&icon(about));
    content.append(&label(about.name, "mui-about-title"));
    content.append(&label(about.version, "mui-about-version"));
    content.append(&label(about.copyright, "mui-about-copyright"));
    win.set_child(Some(&WindowHandle::builder().child(&content).build()));

    // Esc, Ctrl+W o Super+W cierran.
    crate::modal::keys(&win, None);
    win.connect_close_request(|_| {
        OPEN.with(|c| *c.borrow_mut() = None);
        glib::Propagation::Proceed
    });
    OPEN.with(|c| *c.borrow_mut() = Some(win.downgrade()));
    win.present();
}

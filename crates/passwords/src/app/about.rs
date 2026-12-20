//! Ventana «Acerca de Contraseñas» (la de macOS):
//!
//! ```text
//! ┌──────────────────────────────┐
//! │ ● ○ ○                        │  cerrar; minimizar y zoom, apagados
//! │            [icono]           │  52 px
//! │         Contraseñas          │
//! │        Versión 0.1.0         │
//! │  Copyright © 2026 Equipo …   │
//! │ Todos los derechos reservados│
//! └──────────────────────────────┘
//! ```
//!
//! Una sola a la vez: si ya está abierta, se trae al frente.

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, Align, Box as GtkBox, Justification, Label, Orientation, PackType, WindowControls, WindowHandle};
use malus_de_common::i18n::{t, tf};
use std::cell::RefCell;

const LOGO_SVG: &str = include_str!("../../../../data/icons/passwords-logo.svg");
const ICON_SIZE: i32 = 52;

/// Va por encima de la hoja de semáforos común (prioridad de usuario), que fija sus márgenes.
const CSS: &str = "
window.pw-about, window.pw-about.background { background-color: @view_bg_color; color: @view_fg_color; }
box.pw-about-bar { min-height: 32px; padding: 0; background: none; box-shadow: none; }
window.pw-about windowcontrols.start { margin-right: 6px; }
box.pw-about-dot {
    min-width: 11.5px; min-height: 11.5px;
    margin: 10px 6px 10px 0;
    border-radius: 9999px;
    border: 0.75px solid alpha(@view_fg_color, 0.10);
    background-color: alpha(@view_fg_color, 0.10);
}
box.pw-about-content { padding: 14px 24px 22px; }
image.pw-about-icon { -gtk-icon-shadow: 0 3px 8px rgba(0, 0, 0, 0.22); }
label.pw-about-title { margin-top: 12px; font-size: 15px; font-weight: 700; }
label.pw-about-version { margin-top: 8px; font-size: 12px; color: alpha(@view_fg_color, 0.85); }
label.pw-about-copyright { margin-top: 10px; font-size: 12px; color: alpha(@view_fg_color, 0.85); }
";

thread_local! {
    static CSS_READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static OPEN: RefCell<Option<glib::WeakRef<gtk4::Window>>> = const { RefCell::new(None) };
}

/// Icono de la app desde el SVG del repositorio, rasterizado al doble para pantallas HiDPI.
fn icon() -> gtk4::Image {
    let image = gtk4::Image::builder()
        .pixel_size(ICON_SIZE)
        .halign(Align::Center)
        .css_classes(["pw-about-icon"])
        .build();
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(LOGO_SVG.as_bytes()));
    let px = ICON_SIZE * 4;
    match gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(&stream, px, px, true, gio::Cancellable::NONE) {
        Ok(pixbuf) => image.set_paintable(Some(&gdk::Texture::for_pixbuf(&pixbuf))),
        Err(_) => image.set_icon_name(Some(super::APP_ID)),
    }
    image
}

/// Círculo apagado (minimizar y zoom no aplican a esta ventana).
fn dim_dot() -> GtkBox {
    GtkBox::builder().css_classes(["pw-about-dot"]).valign(Align::Center).sensitive(false).build()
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

pub fn show(parent: &gtk4::Window) {
    install_css();
    if let Some(win) = OPEN.with(|c| c.borrow().as_ref().and_then(|w| w.upgrade())) {
        win.present();
        return;
    }
    let win = gtk4::Window::builder()
        .title(tf("passwords.menu_about_app", &[("app", t("passwords.app_name"))]))
        .transient_for(parent)
        .default_width(284)
        .resizable(false)
        .css_classes(["pw-about"])
        .build();

    // Semáforos: solo cerrar, seguido de minimizar y zoom apagados.
    let controls = WindowControls::builder().side(PackType::Start).decoration_layout("close:").valign(Align::Center).build();
    let bar = GtkBox::builder().css_classes(["pw-about-bar"]).build();
    bar.append(&controls);
    bar.append(&dim_dot());
    bar.append(&dim_dot());
    win.set_titlebar(Some(&WindowHandle::builder().child(&bar).build()));

    let content = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["pw-about-content"]).build();
    let label = |text: &str, class: &str| {
        Label::builder().label(text).halign(Align::Center).justify(Justification::Center).css_classes([class]).build()
    };
    content.append(&icon());
    content.append(&label(t("passwords.app_name"), "pw-about-title"));
    content.append(&label(&tf("passwords.about_version", &[("version", env!("CARGO_PKG_VERSION"))]), "pw-about-version"));
    content.append(&label(t("passwords.about_copyright"), "pw-about-copyright"));
    win.set_child(Some(&WindowHandle::builder().child(&content).build()));

    // Esc, Ctrl+W o Super+W cierran.
    let keys = gtk4::EventControllerKey::new();
    {
        let w = win.downgrade();
        keys.connect_key_pressed(move |_, key, _, mods| {
            let close_combo = mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK)
                && matches!(key, gdk::Key::w | gdk::Key::W);
            if key == gdk::Key::Escape || close_combo {
                if let Some(w) = w.upgrade() {
                    w.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    win.add_controller(keys);
    win.connect_close_request(|_| {
        OPEN.with(|c| *c.borrow_mut() = None);
        glib::Propagation::Proceed
    });
    OPEN.with(|c| *c.borrow_mut() = Some(win.downgrade()));
    win.present();
}

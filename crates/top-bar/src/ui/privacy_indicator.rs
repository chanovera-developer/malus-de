//! Aviso en la barra de que una aplicación usa la cámara (verde) o el micrófono (naranja), como en
//! macOS. Al pulsarlo dice cuáles. No se puede quitar desde Ajustes: es un aviso de privacidad.

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Image, Label, MenuButton, Orientation, Popover, Separator};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::badge::badge;
use std::cell::RefCell;
use std::rc::Rc;

use super::bar_registry::{self, Hook};
use crate::services::privacy::{self, AppInUse};

type Gradient = ((f64, f64, f64), (f64, f64, f64));
const CAMERA: Gradient = ((0.22, 0.80, 0.36), (0.14, 0.65, 0.26));
const MICROPHONE: Gradient = ((1.00, 0.62, 0.08), (0.90, 0.45, 0.02));

thread_local! {
    static IN_USE: RefCell<Vec<AppInUse>> = const { RefCell::new(Vec::new()) };
}

/// Empieza a vigilar; una vez para todas las barras.
pub fn start() {
    let (tx, rx) = async_channel::unbounded();
    privacy::watch(tx);
    glib::MainContext::default().spawn_local(async move {
        while let Ok(apps) = rx.recv().await {
            IN_USE.set(apps);
            bar_registry::call(Hook::Privacy);
        }
    });
}

fn what(app: &AppInUse) -> &'static str {
    match (app.camera, app.microphone) {
        (true, true) => t("privacy.camera_and_microphone"),
        (true, false) => t("privacy.camera"),
        _ => t("privacy.microphone"),
    }
}

fn bar_badge(icon: &str, (top, bottom): Gradient) -> gtk4::Overlay {
    let badge = badge(18, icon, 12, 5.5, top, bottom);
    badge.set_valign(Align::Center);
    badge
}

pub fn create_privacy_indicator_widget() -> MenuButton {
    let camera = bar_badge("camera-web-symbolic", CAMERA);
    let microphone = bar_badge("audio-input-microphone-symbolic", MICROPHONE);
    let badges = GtkBox::builder().orientation(Orientation::Horizontal).spacing(4).valign(Align::Center).build();
    badges.append(&camera);
    badges.append(&microphone);

    let button = MenuButton::builder()
        .css_classes(["privacy-pill", "topbar-btn"])
        .has_frame(false)
        .always_show_arrow(false)
        .child(&badges)
        .visible(false)
        .build();

    let popover = Popover::builder()
        .css_classes(["control-center-popover", "sound-menu-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(Align::End)
        .build();
    crate::ui::theme::register_popover(&popover);
    let content = GtkBox::builder().orientation(Orientation::Vertical).width_request(240).spacing(4).build();
    super::status_tray::set_tray_panel(&popover, &content, super::status_tray::SOUND_PANEL_PADDING);
    button.set_popover(Some(&popover));

    let refresh: Rc<dyn Fn()> = {
        let button = button.clone();
        Rc::new(move || {
            let apps = IN_USE.with_borrow(Clone::clone);
            camera.set_visible(apps.iter().any(|a| a.camera));
            microphone.set_visible(apps.iter().any(|a| a.microphone));
            let lines: Vec<String> = apps
                .iter()
                .map(|a| tf("privacy.tooltip_line", &[("app", &a.name), ("what", what(a))]))
                .collect();
            button.set_tooltip_text(Some(&lines.join("\n")));
            if apps.is_empty() {
                popover.popdown();
            } else {
                fill(&content, &popover, &apps);
            }
            button.set_visible(!apps.is_empty());
        })
    };
    refresh();
    bar_registry::register(Hook::Privacy, refresh);
    button
}

fn fill(content: &GtkBox, popover: &Popover, apps: &[AppInUse]) {
    while let Some(child) = content.first_child() {
        content.remove(&child);
    }
    content.append(
        &Label::builder()
            .label(t("privacy.title"))
            .css_classes(["sound-menu-title"])
            .xalign(0.0)
            .margin_start(6)
            .margin_end(6)
            .build(),
    );
    for app in apps {
        content.append(&app_row(app));
    }
    content.append(
        &Separator::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["sound-menu-sep"])
            .margin_start(6)
            .margin_end(6)
            .margin_top(3)
            .build(),
    );
    let settings = Button::builder()
        .css_classes(["sound-menu-footer-btn"])
        .has_frame(false)
        .hexpand(true)
        .child(&Label::builder().label(t("privacy.settings")).xalign(0.0).hexpand(true).build())
        .build();
    super::system_menu::attach_tray_squircle_button(&settings, false, false, 4, 6);
    let popover = popover.downgrade();
    settings.connect_clicked(move |_| {
        if let Some(p) = popover.upgrade() {
            p.popdown();
        }
        super::cc_panel::open_settings("privacy");
    });
    content.append(&settings);
}

fn app_row(app: &AppInUse) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(9)
        .margin_start(6)
        .margin_end(6)
        .margin_top(2)
        .margin_bottom(2)
        .build();
    let icon = Image::builder().pixel_size(26).valign(Align::Center).build();
    match app.icon.as_str() {
        "" => icon.set_icon_name(Some("application-x-executable")),
        path if path.starts_with('/') => icon.set_from_file(Some(path)),
        name => icon.set_icon_name(Some(name)),
    }
    row.append(&icon);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).valign(Align::Center).hexpand(true).build();
    texts.append(
        &Label::builder()
            .label(&app.name)
            .css_classes(["sound-menu-device-name"])
            .xalign(0.0)
            .max_width_chars(26)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build(),
    );
    texts.append(&Label::builder().label(what(app)).css_classes(["cc-item-subtitle"]).xalign(0.0).build());
    row.append(&texts);
    row
}

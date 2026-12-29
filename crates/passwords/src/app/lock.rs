//! Pantalla «Contraseñas está bloqueada». Se desbloquea con la contraseña del usuario (PAM)
//! o con la huella.

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Image, Label, Orientation, Overlay, PackType, PasswordEntry, Spinner, WindowControls, WindowHandle};
use malus_de_common::i18n::t;
use std::rc::Rc;

pub struct LockView {
    root: WindowHandle,
    entry: PasswordEntry,
    /// Fondo squircle del campo: es lo que se sacude (fondo y texto juntos).
    field: Overlay,
    body: Label,
    error: Label,
    spinner: Spinner,
}

impl LockView {
    pub fn new(on_submit: impl Fn(String) + 'static) -> Self {
        let overlay = Overlay::new();
        let col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(true)
            .vexpand(true)
            .build();
        // Icono de la app (el del lanzador), como en la pantalla de bloqueo de macOS.
        let icon = Image::from_icon_name(super::APP_ID);
        icon.set_pixel_size(72);
        icon.set_halign(Align::Center);
        icon.set_margin_bottom(6);
        icon.add_css_class("pw-lock-icon");
        col.append(&icon);
        col.append(&Label::builder().label(t("passwords.locked_title")).css_classes(["pw-lock-title"]).build());
        let body = Label::builder().label(t("passwords.locked_body")).css_classes(["pw-lock-body"]).build();
        col.append(&body);

        let entry = PasswordEntry::builder()
            .placeholder_text(t("passwords.locked_placeholder"))
            .show_peek_icon(false)
            .width_request(240)
            .halign(Align::Center)
            .css_classes(["pw-lock-entry"])
            .build();
        let field = malus_de_ui::field::wrap(&entry, None);
        let row = GtkBox::builder().spacing(8).halign(Align::Center).margin_top(9).build();
        let spinner = Spinner::builder().visible(false).build();
        row.append(&field);
        row.append(&spinner);
        col.append(&row);
        let error = Label::builder().css_classes(["pw-lock-error"]).visible(false).build();
        col.append(&error);
        overlay.set_child(Some(&col));

        // Semáforos en el mismo sitio que con la app desbloqueada: una cabecera igual a la de la
        // barra lateral (`pw-side-header`, 53 px, con los controles centrados) y el mismo margen.
        let controls = WindowControls::builder().side(PackType::Start).valign(Align::Center).build();
        let header = GtkBox::builder()
            .valign(Align::Start)
            .halign(Align::Start)
            .margin_start(super::shell::SIDEBAR_INSET)
            .css_classes(["pw-side-header"])
            .build();
        header.append(&controls);
        overlay.add_overlay(&header);

        let root = WindowHandle::builder().child(&overlay).css_classes(["pw-lock"]).build();
        let on_submit = Rc::new(on_submit);
        {
            let error = error.clone();
            entry.connect_activate(move |e| {
                let text = e.text().to_string();
                if text.is_empty() {
                    return;
                }
                error.set_visible(false);
                on_submit(text);
            });
        }
        Self { root, entry, field, body, error, spinner }
    }

    pub fn widget(&self) -> &WindowHandle {
        &self.root
    }

    pub fn focus(&self) {
        self.entry.grab_focus();
    }

    pub fn reset(&self) {
        self.entry.set_text("");
        self.error.set_visible(false);
        self.set_busy(false);
    }

    /// Dice si ahora se puede usar la huella.
    pub fn offer_finger(&self, listening: bool) {
        self.body.set_label(t(if listening { "passwords.locked_body_finger" } else { "passwords.locked_body" }));
    }

    pub fn set_busy(&self, busy: bool) {
        self.entry.set_sensitive(!busy);
        self.spinner.set_visible(busy);
        self.spinner.set_spinning(busy);
    }

    pub fn show_error(&self, text: &str) {
        self.entry.set_text("");
        self.error.set_label(text);
        self.error.set_visible(true);
        self.field.add_css_class("pw-shake");
        let field = self.field.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
            field.remove_css_class("pw-shake");
        });
        self.entry.grab_focus();
    }
}

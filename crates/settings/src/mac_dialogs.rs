//! Diálogos de respuesta como los de macOS Tahoe, anclados sobre Ajustes (encima de otro modal
//! si lo hay): el aviso con título, texto y «OK» a todo lo ancho, la confirmación con dos
//! botones y la petición de un nombre («Crear configuración nueva con el siguiente nombre:»).

use malus_de_ui::{button, list, surface};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{ApplicationWindow, Box as GtkBox, Entry, Label, Orientation};
use malus_de_common::i18n::t;

use crate::vpn_pane::attach_scrim;
use crate::wifi_pane::{WIFI_CARD_SQUIRCLE_RADIUS};

fn alert_window(parent: &ApplicationWindow, title: &str, width: i32) -> gtk4::Window {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(title)
        .default_width(width)
        .build();
    attach_scrim(&dialog, parent);
    dialog
}

fn alert_texts(title: &str, body: &str) -> GtkBox {
    let texts = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .margin_start(8)
        .margin_end(8)
        .build();
    texts.append(
        &Label::builder()
            .label(title)
            .css_classes(["mac-alert-title"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );
    if !body.is_empty() {
        texts.append(
            &Label::builder()
                .label(body)
                .css_classes(["mac-alert-body"])
                .xalign(0.0)
                .wrap(true)
                .max_width_chars(36)
                .build(),
        );
    }
    texts
}

fn alert_body_box() -> GtkBox {
    GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(18)
        .margin_top(22)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .css_classes(["mac-alert"])
        .build()
}

/// Aviso informativo con un único «OK» a la derecha.
pub(crate) fn show_mac_alert(parent: &ApplicationWindow, title: &str, body: &str) {
    let dialog = alert_window(parent, title, 320);
    let vbox = alert_body_box();
    vbox.append(&alert_texts(title, body));
    let (ok_wrap, ok_btn) = button::pill(t("settings_wifi.ok_short"), surface::Pill::Accent);
    ok_wrap.set_halign(gtk4::Align::End);
    ok_wrap.set_width_request(88);
    vbox.append(&ok_wrap);
    let d = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d));
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
    // Sin esto el teclado seguiría en el control de detrás del aviso.
    ok_btn.grab_focus();
}

/// Confirmación con «Cancelar» y el botón de la acción (`confirm_label`), a la derecha.
pub(crate) fn show_mac_confirm(
    parent: &ApplicationWindow,
    title: &str,
    body: &str,
    confirm_label: &str,
    look: surface::Pill,
    on_confirm: impl Fn() + 'static,
) {
    let dialog = alert_window(parent, title, 320);
    let vbox = alert_body_box();
    vbox.append(&alert_texts(title, body));
    let buttons = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .homogeneous(true)
        .halign(gtk4::Align::End)
        .build();
    let (cancel_wrap, cancel_btn) = button::pill(t("common.cancel"), surface::Pill::Soft);
    let (ok_wrap, ok_btn) = button::pill(confirm_label, look);
    cancel_wrap.set_width_request(88);
    ok_wrap.set_width_request(88);
    buttons.append(&cancel_wrap);
    buttons.append(&ok_wrap);
    vbox.append(&buttons);
    let d = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d));
    let d = dialog.clone();
    ok_btn.connect_clicked(move |_| {
        crate::close_attached_modal(&d);
        on_confirm();
    });
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
    // Intro acepta, salvo en lo que borra algo, donde cancela.
    if matches!(look, surface::Pill::Destructive) {
        cancel_btn.grab_focus();
    } else {
        ok_btn.grab_focus();
    }
}

/// Pide un nombre: tarjeta con `prompt` y la fila «Nombre», y «Cancelar» / «OK». «OK» se
/// activa cuando `accept` acepta el texto (sin espacios a los lados).
pub(crate) fn show_name_prompt(
    parent: &ApplicationWindow,
    prompt: &str,
    initial: &str,
    accept: impl Fn(&str) -> bool + 'static,
    on_ok: impl Fn(String) + 'static,
) {
    let dialog = alert_window(parent, prompt, 550);
    let vbox = GtkBox::builder().orientation(Orientation::Vertical).spacing(0).build();
    let page = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .margin_top(20)
        .margin_bottom(20)
        .margin_start(20)
        .margin_end(20)
        .build();
    let prompt_row = GtkBox::builder()
        .css_classes(["mui-row"])
        .build();
    prompt_row.append(
        &Label::builder()
            .label(prompt)
            .css_classes(["mui-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .build(),
    );
    let (name_row, entry) =
        crate::vpn_l2tp::field_row(t("settings_vpn.field_name"), "", initial, false);
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[prompt_row, name_row]));
    vbox.append(&page);
    vbox.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .css_classes(["wifi-details-footer"])
        .build();
    footer.append(&GtkBox::builder().hexpand(true).build());
    let (cancel_wrap, cancel_btn) = button::pill(t("common.cancel"), surface::Pill::Soft);
    let (ok_wrap, ok_btn) = button::pill(t("settings_wifi.ok_short"), surface::Pill::Accent);
    cancel_wrap.set_width_request(78);
    ok_wrap.set_width_request(78);
    footer.append(&cancel_wrap);
    footer.append(&ok_wrap);
    vbox.append(&footer);

    let accept = Rc::new(accept);
    let refresh = {
        let (e, b, w, a) = (entry.clone(), ok_btn.clone(), ok_wrap.clone(), accept.clone());
        move || {
            let ready = a(e.text().trim());
            b.set_sensitive(ready);
            w.set_sensitive(ready);
        }
    };
    refresh();
    entry.connect_changed(move |_| refresh());

    let d = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d));
    let on_ok = Rc::new(on_ok);
    let submit: Rc<dyn Fn()> = {
        let (d, e, a) = (dialog.clone(), entry.clone(), accept);
        Rc::new(move || {
            let name = e.text().trim().to_string();
            if a(&name) {
                crate::close_attached_modal(&d);
                on_ok(name);
            }
        })
    };
    let s = submit.clone();
    ok_btn.connect_clicked(move |_| s());
    entry.connect_activate(move |_: &Entry| submit());

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
    entry.grab_focus();
}

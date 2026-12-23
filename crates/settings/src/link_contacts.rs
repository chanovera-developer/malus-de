//! «Contactos de Malus Link conocidos»: el modal de Ajustes > General > Malus Link y continuidad
//! con los equipos de «Sólo contactos» y un botón para quitar cada uno. La lista la lleva
//! `malus-de-link`; aquí solo se pide por D-Bus.

use crate::general_pane::link_dbus_call;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Image, Label, Orientation, PolicyType, ScrolledWindow};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::{button, surface};
use serde::Deserialize;

const LIST_MAX_HEIGHT: i32 = 320;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Contact {
    fingerprint: String,
    alias: String,
    device_model: String,
    device_type: String,
    /// Segundos Unix; `0` si no se sabe.
    added: i64,
}

impl Contact {
    fn name(&self) -> &str {
        if self.alias.is_empty() {
            t("settings_general.airdrop_known_unnamed")
        } else {
            &self.alias
        }
    }

    /// Modelo y fecha; sin ninguno de los dos, el principio de la huella para distinguirlo.
    fn detail(&self) -> String {
        let mut parts = Vec::new();
        if !self.device_model.is_empty() {
            parts.push(self.device_model.clone());
        }
        if self.added > 0 {
            let date = glib::DateTime::from_unix_local(self.added).and_then(|d| d.format("%d/%m/%y"));
            if let Ok(date) = date {
                parts.push(tf("settings_general.airdrop_known_added_fmt", &[("date", &date)]));
            }
        }
        if parts.is_empty() {
            parts.push(self.fingerprint.chars().take(12).collect());
        }
        parts.join(" · ")
    }

    fn icon(&self) -> &'static str {
        if self.device_type.eq_ignore_ascii_case("mobile") {
            "phone-symbolic"
        } else {
            "computer-symbolic"
        }
    }
}

/// Los contactos, o `None` si Malus Link no responde.
fn fetch_contacts() -> Option<Vec<Contact>> {
    let (json,) = link_dbus_call("GetContactsJson", None, "(s)")?.get::<(String,)>()?;
    serde_json::from_str(&json).ok()
}

/// Quita el contacto y devuelve la lista que queda.
fn remove_contact(fingerprint: &str) -> Option<Vec<Contact>> {
    link_dbus_call("RemoveContact", Some(&(fingerprint,).to_variant()), "(b)")?;
    fetch_contacts()
}

/// Hace `work` en otro hilo y pinta en `list` los contactos que devuelva.
fn refresh(list: &GtkBox, work: impl FnOnce() -> Option<Vec<Contact>> + Send + 'static) {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(work());
    });
    let list = list.clone();
    glib::spawn_future_local(async move {
        fill(&list, rx.recv().await.ok().flatten().as_deref());
    });
}

fn note(text: &str) -> Label {
    Label::builder()
        .label(text)
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .margin_top(12)
        .margin_bottom(12)
        .build()
}

fn fill(list: &GtkBox, contacts: Option<&[Contact]>) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    match contacts {
        None => list.append(&note(t("settings_general.airdrop_link_unavailable"))),
        Some([]) => list.append(&note(t("settings_general.airdrop_known_empty"))),
        Some(contacts) => {
            for (i, contact) in contacts.iter().enumerate() {
                if i > 0 {
                    list.append(&GtkBox::builder().css_classes(["link-privacy-sep"]).build());
                }
                list.append(&contact_row(list, contact));
            }
        }
    }
}

fn contact_row(list: &GtkBox, contact: &Contact) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["link-privacy-row"])
        .build();
    row.append(&Image::builder().icon_name(contact.icon()).pixel_size(22).build());

    let texts = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    // El nombre lo elige el otro equipo: puede ser larguísimo.
    for (text, class) in [(contact.name(), "wifi-row-title"), (&contact.detail(), "card-section-sub")] {
        texts.append(
            &Label::builder()
                .label(text)
                .css_classes([class])
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build(),
        );
    }
    row.append(&texts);

    let (wrap, btn) = button::pill(t("common.remove"), surface::Pill::Soft);
    wrap.set_valign(Align::Center);
    let label = tf("settings_general.airdrop_known_remove_a11y_fmt", &[("name", contact.name())]);
    btn.update_property(&[gtk4::accessible::Property::Label(&label)]);
    {
        let (list, fingerprint) = (list.clone(), contact.fingerprint.clone());
        btn.connect_clicked(move |btn| {
            btn.set_sensitive(false);
            let fingerprint = fingerprint.clone();
            refresh(&list, move || remove_contact(&fingerprint));
        });
    }
    row.append(&wrap);
    row
}

pub(crate) fn show_link_contacts(parent: &ApplicationWindow) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(t("settings_general.airdrop_known_title"))
        .default_width(460)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .margin_top(22)
        .margin_bottom(16)
        .margin_start(20)
        .margin_end(20)
        .build();
    content.append(
        &Label::builder()
            .label(t("settings_general.airdrop_known_title"))
            .css_classes(["link-privacy-title"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );
    content.append(
        &Label::builder()
            .label(t("settings_general.airdrop_known_desc"))
            .css_classes(["link-privacy-text"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );

    let list = GtkBox::builder().orientation(Orientation::Vertical).build();
    content.append(
        &ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .min_content_height(64)
            .max_content_height(LIST_MAX_HEIGHT)
            .propagate_natural_height(true)
            .child(&list)
            .build(),
    );
    refresh(&list, fetch_contacts);

    let (ok_wrap, ok_btn) = button::pill(t("settings_wifi.ok_short"), surface::Pill::Accent);
    ok_wrap.set_width_request(88);
    ok_wrap.set_halign(Align::End);
    ok_wrap.set_margin_top(8);
    {
        let d = dialog.clone();
        ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d));
    }
    content.append(&ok_wrap);

    dialog.set_child(Some(&content));
    crate::present_attached_modal(&dialog, parent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contact_always_shows_something_to_recognise_it() {
        let json = r#"[
            {"fingerprint":"AB12CD34EF56AB12","alias":"MacBook","device_model":"macOS","device_type":"desktop","added":1797980000},
            {"fingerprint":"AB12CD34EF56AB12","alias":"","device_model":"","device_type":"","added":0}
        ]"#;
        let list: Vec<Contact> = serde_json::from_str(json).unwrap();
        assert_eq!(list[0].name(), "MacBook");
        assert!(list[0].detail().starts_with("macOS · "));
        assert!(!list[1].name().is_empty());
        assert_eq!(list[1].detail(), "AB12CD34EF56");
    }
}

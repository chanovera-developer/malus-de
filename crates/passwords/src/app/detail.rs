//! Panel de detalle de un elemento.

use super::widgets::{format_date, monogram};
use super::{editor, worker::Command, CopyField, UiRc};
use gtk4::prelude::*;
use gtk4::{glib, Align, Box as GtkBox, Button, Image, Label, Orientation};
use malus_de_common::i18n::{t, tf};
use passwords_core::model::Item;
use passwords_core::totp::Totp;
use passwords_core::vault::{Warning, TRASH_RETENTION_SECS};
use passwords_core::now_unix;
use std::rc::Rc;
use std::time::Duration;

const MASK: &str = "••••••••••••";
/// Radio squircle de las tarjetas del detalle.
pub(super) const CARD_RADIUS: f64 = 14.0;

/// Vista del elemento y, si tiene código, el temporizador que lo actualiza cada segundo.
pub fn build(ui: &UiRc, item: &Item) -> (GtkBox, Option<glib::SourceId>) {
    if item.is_wifi() {
        return (super::wifi_detail::build(ui, item), None);
    }
    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(16)
        .margin_start(28)
        .margin_end(28)
        .margin_top(22)
        .margin_bottom(28)
        .css_classes(["pw-detail"])
        .build();

    // ---- Cabecera ----
    let header = GtkBox::builder().spacing(14).build();
    header.append(&monogram(item, 56));
    let titles = GtkBox::builder().orientation(Orientation::Vertical).valign(Align::Center).hexpand(true).build();
    titles.append(
        &Label::builder()
            .label(item.display_title())
            .xalign(0.0)
            .wrap(true)
            .css_classes(["pw-detail-title"])
            .build(),
    );
    titles.append(
        &Label::builder()
            .label(tf("passwords.modified_on", &[("date", &format_date(item.modified))]))
            .xalign(0.0)
            .css_classes(["pw-detail-subtitle"])
            .build(),
    );
    header.append(&titles);
    if !item.is_deleted() {
        let edit = Button::builder().label(t("passwords.edit")).valign(Align::Center).css_classes(["pw-pill-button"]).build();
        let weak = Rc::downgrade(ui);
        let it = item.clone();
        edit.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                editor::open(&ui, Some(it.clone()));
            }
        });
        header.append(&edit);
    }
    root.append(&header);

    // ---- Campos ----
    let card = new_card();
    let mut timer = None;
    if !item.username.is_empty() {
        let value = value_label(&item.username);
        append_row(&card, t("passwords.field_username"), &value, Some(copy_button(ui, CopyField::Username)));
    }
    if !item.password.is_empty() {
        let value = value_label(MASK);
        value.add_css_class("pw-secret");
        let box_ = GtkBox::builder().spacing(4).build();
        let eye = icon_button("view-reveal-symbolic", t("passwords.show_password"));
        {
            let value = value.clone();
            let password = item.password.clone();
            eye.connect_clicked(move |b| {
                let showing = value.label() != MASK;
                value.set_label(if showing { MASK } else { &password });
                b.set_tooltip_text(Some(if showing { t("passwords.show_password") } else { t("passwords.hide_password") }));
                if let Some(img) = b.child().and_downcast::<Image>() {
                    img.set_icon_name(Some(if showing { "view-reveal-symbolic" } else { "view-conceal-symbolic" }));
                }
            });
        }
        box_.append(&eye);
        box_.append(&copy_button(ui, CopyField::Password));
        append_row(&card, t("passwords.field_password"), &value, Some(box_.upcast()));
    }
    if let Some(totp) = item.totp.as_deref().and_then(|u| Totp::parse_uri(u).ok()) {
        let value = value_label("");
        value.add_css_class("pw-code");
        let remaining = Label::builder().css_classes(["pw-code-remaining"]).build();
        let extras = GtkBox::builder().spacing(6).build();
        extras.append(&remaining);
        extras.append(&copy_button(ui, CopyField::Code));
        let update = {
            let value = value.downgrade();
            let remaining = remaining.downgrade();
            move || -> bool {
                let (Some(value), Some(remaining)) = (value.upgrade(), remaining.upgrade()) else { return false };
                let now = now_unix() as u64;
                let code = totp.code_at(now);
                let (a, b) = code.split_at(code.len() / 2);
                value.set_label(&format!("{a} {b}"));
                remaining.set_label(&tf("passwords.code_seconds", &[("n", &totp.remaining(now).to_string())]));
                true
            }
        };
        update();
        timer = Some(glib::timeout_add_local(Duration::from_secs(1), move || {
            if update() {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        }));
        append_row(&card, t("passwords.field_code"), &value, Some(extras.upcast()));
    }
    if !item.urls.is_empty() {
        let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).build();
        for url in &item.urls {
            let link = gtk4::LinkButton::builder()
                .uri(with_scheme(url))
                .label(passwords_core::model::domain_of(url))
                .halign(Align::Start)
                .css_classes(["pw-link"])
                .build();
            col.append(&link);
        }
        append_row(&card, t("passwords.field_websites"), &col, Some(copy_button(ui, CopyField::Website)));
    }
    if !item.notes.trim().is_empty() {
        let notes = value_label(item.notes.trim());
        notes.set_wrap(true);
        notes.set_selectable(true);
        append_row(&card, t("passwords.field_notes"), &notes, None);
    }
    if card.first_child().is_some() {
        root.append(&super::widgets::squircle_card(&card, CARD_RADIUS, 0.045, 0.06));
    }

    // ---- Seguridad ----
    let warnings = ui.library.borrow().warnings(item);
    if !warnings.is_empty() && !item.is_deleted() {
        let wcard = new_card();
        wcard.add_css_class("pw-warning-card");
        if !item.hidden_warnings {
            for w in &warnings {
                let (title, body) = match w {
                    Warning::Breached => (t("passwords.warning_breached"), t("passwords.warning_breached_body")),
                    Warning::Weak => (t("passwords.warning_weak"), t("passwords.warning_weak_body")),
                    Warning::Reused => (t("passwords.warning_reused"), t("passwords.warning_reused_body")),
                };
                let row = GtkBox::builder().spacing(10).css_classes(["pw-field"]).build();
                let icon = Image::from_icon_name("dialog-warning-symbolic");
                icon.add_css_class("pw-warning-icon");
                icon.set_valign(Align::Start);
                row.append(&icon);
                let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).build();
                col.append(&Label::builder().label(title).xalign(0.0).css_classes(["pw-warning-title"]).build());
                col.append(&Label::builder().label(body).xalign(0.0).wrap(true).css_classes(["pw-field-label"]).build());
                row.append(&col);
                wcard.append(&row);
            }
            if let Some(url) = item.urls.first() {
                let change = gtk4::LinkButton::builder()
                    .uri(with_scheme(url))
                    .label(t("passwords.change_on_site"))
                    .halign(Align::Start)
                    .css_classes(["pw-link", "pw-field"])
                    .build();
                wcard.append(&change);
            }
        }
        let toggle = Button::builder()
            .label(if item.hidden_warnings { t("passwords.show_warning") } else { t("passwords.hide_warning") })
            .halign(Align::Start)
            .has_frame(false)
            .css_classes(["pw-link-button", "pw-field"])
            .build();
        let weak = Rc::downgrade(ui);
        let (id, hidden) = (item.id.clone(), item.hidden_warnings);
        toggle.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.send(Command::SetHiddenWarnings(id.clone(), !hidden));
            }
        });
        wcard.append(&toggle);
        root.append(&super::widgets::squircle_card(&wcard, CARD_RADIUS, 0.045, 0.06));
    }

    // ---- Historial ----
    if !item.history.is_empty() && !item.is_deleted() {
        let expander = gtk4::Expander::builder()
            .label(t("passwords.password_history"))
            .css_classes(["pw-history"])
            .build();
        let hcard = new_card();
        for change in &item.history {
            let value = value_label(MASK);
            value.add_css_class("pw-secret");
            let reveal = icon_button("view-reveal-symbolic", t("passwords.show_password"));
            {
                let value = value.clone();
                let password = change.password.clone();
                reveal.connect_clicked(move |_| {
                    let showing = value.label() != MASK;
                    value.set_label(if showing { MASK } else { &password });
                });
            }
            append_row(
                &hcard,
                &tf("passwords.history_entry", &[("date", &format_date(change.changed_at))]),
                &value,
                Some(reveal.upcast()),
            );
        }
        expander.set_child(Some(&super::widgets::squircle_card(&hcard, CARD_RADIUS, 0.045, 0.06)));
        root.append(&expander);
    }

    // ---- Eliminar / recuperar ----
    let actions = GtkBox::builder().spacing(8).halign(Align::Start).build();
    if let Some(deleted_at) = item.deleted_at {
        let days = ((deleted_at + TRASH_RETENTION_SECS - now_unix()) as f64 / 86_400.0).ceil().max(0.0) as i64;
        root.append(
            &Label::builder()
                .label(tf("passwords.days_left", &[("n", &days.to_string())]))
                .xalign(0.0)
                .css_classes(["pw-detail-subtitle"])
                .build(),
        );
        let recover = Button::builder().label(t("passwords.recover")).css_classes(["pw-pill-button"]).build();
        let weak = Rc::downgrade(ui);
        let id = item.id.clone();
        recover.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.send(Command::Restore(id.clone()));
            }
        });
        actions.append(&recover);
        let delete = Button::builder().label(t("passwords.delete_now")).css_classes(["pw-pill-button", "destructive"]).build();
        let weak = Rc::downgrade(ui);
        delete.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.trash_selected();
            }
        });
        actions.append(&delete);
    } else {
        let delete = Button::builder().label(t("passwords.delete")).css_classes(["pw-pill-button", "destructive"]).build();
        let weak = Rc::downgrade(ui);
        delete.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.trash_selected();
            }
        });
        actions.append(&delete);
    }
    root.append(&actions);
    (root, timer)
}

pub(super) fn new_card() -> GtkBox {
    GtkBox::builder().orientation(Orientation::Vertical).css_classes(["pw-card"]).build()
}

pub(super) fn value_label(text: &str) -> Label {
    Label::builder()
        .label(text)
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .selectable(false)
        .css_classes(["pw-field-value"])
        .build()
}

pub(super) fn append_row(card: &GtkBox, label: &str, value: &impl IsA<gtk4::Widget>, extra: Option<gtk4::Widget>) {
    if card.first_child().is_some() {
        card.append(&gtk4::Separator::builder().css_classes(["pw-card-sep"]).build());
    }
    let row = GtkBox::builder().spacing(12).css_classes(["pw-field"]).build();
    let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).build();
    col.append(&Label::builder().label(label).xalign(0.0).css_classes(["pw-field-label"]).build());
    col.append(value);
    row.append(&col);
    if let Some(extra) = extra {
        extra.set_valign(Align::Center);
        row.append(&extra);
    }
    card.append(&row);
}

pub(super) fn icon_button(icon: &str, tooltip: &str) -> Button {
    let img = Image::from_icon_name(icon);
    img.set_pixel_size(15);
    let b = Button::builder()
        .child(&img)
        .tooltip_text(tooltip)
        .has_frame(false)
        .css_classes(["pw-icon-button"])
        .build();
    super::widgets::squircle_button(&b, super::widgets::ButtonLook::Icon, 0, 0);
    b
}

fn copy_button(ui: &UiRc, field: CopyField) -> gtk4::Widget {
    let tooltip = match field {
        CopyField::Username => t("passwords.copy_username"),
        CopyField::Password => t("passwords.copy_password"),
        CopyField::Code => t("passwords.copy_code"),
        CopyField::Website => t("passwords.copy_website"),
    };
    let b = icon_button("edit-copy-symbolic", tooltip);
    let weak = Rc::downgrade(ui);
    b.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.copy_field(field);
        }
    });
    b.upcast()
}

fn with_scheme(url: &str) -> String {
    if url.contains("://") {
        url.to_string()
    } else {
        format!("https://{url}")
    }
}

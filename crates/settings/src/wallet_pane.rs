//! Wallet: las tarjetas guardadas (`wallet_cards`) y los datos que se proponen al rellenar formularios.

use crate::sharing_pane::in_background;
use crate::sharing_sheets::{help, note, rows, select_row, title, Sheet};
use crate::{wallet_cards, wallet_store};
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Entry, Image, Label, Orientation, PolicyType, ScrolledWindow};
use malus_de_common::config::{WalletConfig, WalletDetail};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::select::{Select, SelectAction};
use malus_de_ui::{button, field, list, surface, tokens};
use std::rc::Rc;

pub const WALLET_PANEL_ID: &str = "wallet";

/// Los textos de un dato: nombre, opción de agregar, ejemplo y si lo escrito vale.
struct Texts {
    name: &'static str,
    add: &'static str,
    example: &'static str,
    accept: fn(&str) -> bool,
}

fn texts(detail: WalletDetail) -> Texts {
    match detail {
        WalletDetail::Shipping => Texts {
            name: t("settings_wallet.shipping"),
            add: t("settings_wallet.add_shipping"),
            example: t("settings_wallet.shipping_example"),
            accept: |text| !text.is_empty(),
        },
        WalletDetail::Email => Texts {
            name: t("settings_wallet.email"),
            add: t("settings_wallet.add_email"),
            example: t("settings_wallet.email_example"),
            accept: |text| text.split_once('@').is_some_and(|(user, host)| !user.is_empty() && host.contains('.')) && !text.contains(' '),
        },
        WalletDetail::Phone => Texts {
            name: t("settings_wallet.phone"),
            add: t("settings_wallet.add_phone"),
            example: t("settings_wallet.phone_example"),
            accept: |text| wallet_store::digits(text).len() >= 7,
        },
    }
}

fn change(edit: impl FnOnce(&mut WalletConfig)) {
    let mut config = WalletConfig::load();
    edit(&mut config);
    if let Err(err) = config.save() {
        tracing::warn!("no se pudo guardar wallet.toml: {err}");
    }
}

/// Pone en `select` lo guardado de `detail` y, en su menú, las opciones de agregar y eliminar.
fn refill(select: &Rc<Select>, window: &ApplicationWindow, detail: WalletDetail) {
    let config = WalletConfig::load();
    let (values, at) = config.details(detail);
    let items = if values.is_empty() { vec![t("settings_wallet.none").to_string()] } else { values.to_vec() };
    select.set_items(items, at as u32);
    let again: Rc<dyn Fn()> = {
        let (select, window) = (Rc::downgrade(select), window.clone());
        Rc::new(move || {
            if let Some(select) = select.upgrade() {
                refill(&select, &window, detail);
            }
        })
    };
    let action = |label: String, run: Rc<dyn Fn()>| SelectAction { label, enabled: true, on_activate: run };
    let (parent, added) = (window.clone(), again.clone());
    let mut actions = vec![action(texts(detail).add.to_string(), Rc::new(move || ask(&parent, detail, added.clone())))];
    if let Some(value) = config.default_detail(detail) {
        actions.push(action(
            tf("settings_wallet.remove_detail", &[("value", value)]),
            Rc::new(move || {
                change(|config| config.remove_default_detail(detail));
                again();
            }),
        ));
    }
    select.set_actions(actions);
}

fn detail_row(window: &ApplicationWindow, detail: WalletDetail) -> (GtkBox, Rc<dyn Fn()>) {
    let select = Select::new(&[""], 0);
    refill(&select, window, detail);
    let (weak, parent) = (Rc::downgrade(&select), window.clone());
    select.connect_changed(move |index| {
        change(|config| config.choose_detail(detail, index as usize));
        // «Eliminar» nombra al elegido.
        if let Some(select) = weak.upgrade() {
            refill(&select, &parent, detail);
        }
    });
    let row = select_row(texts(detail).name, &select);
    let (weak, parent) = (Rc::downgrade(&select), window.clone());
    let refresh = move || {
        if let Some(select) = weak.upgrade() {
            refill(&select, &parent, detail);
        }
    };
    (row, Rc::new(refresh))
}

/// Pide un dato nuevo y lo deja como predeterminado.
fn ask(window: &ApplicationWindow, detail: WalletDetail, saved: Rc<dyn Fn()>) {
    let texts = texts(detail);
    let sheet = Sheet::plain(window, texts.add, 380);
    sheet.body.append(&title(texts.add));
    let entry = Entry::builder().css_classes(["sharing-entry"]).hexpand(true).placeholder_text(texts.example).build();
    sheet.body.append(&field::wrap(&entry, Some(tokens::radius::BUTTON)));
    sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
    let ok = sheet.button(t("settings_wifi.ok_short"), surface::Pill::Accent);
    ok.set_sensitive(false);
    let button = ok.clone();
    entry.connect_changed(move |entry| button.set_sensitive((texts.accept)(entry.text().trim())));
    let button = ok.clone();
    entry.connect_activate(move |_| button.emit_clicked());
    let (dialog, text) = (sheet.dialog.clone(), entry.clone());
    ok.connect_clicked(move |ok| {
        if ok.is_sensitive() {
            change(|config| config.add_detail(detail, text.text().trim()));
            saved();
            crate::close_attached_modal(&dialog);
        }
    });
    sheet.present();
    entry.grab_focus();
}

fn heading(text: &str) -> Label {
    Label::builder().label(text).css_classes(["wifi-section-heading"]).xalign(0.0).margin_start(10).build()
}

pub fn create_wallet_pane(window: &ApplicationWindow) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let pane = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).css_classes(["wifi-content-pane"]).valign(Align::Start).build();

    pane.append(&heading(t("settings_wallet.payment_cards")));
    let line = GtkBox::builder().spacing(8).build();
    line.append(&Label::builder().label(t("settings_wallet.cards_row")).css_classes(["wifi-row-title"]).hexpand(true).xalign(0.0).build());
    let count = Label::builder().css_classes(["mui-row-value"]).build();
    line.append(&count);
    line.append(&Image::builder().icon_name("go-next-symbolic").pixel_size(13).css_classes(["wifi-chevron"]).build());
    let open = Button::builder().child(&line).css_classes(["wifi-nav-row"]).has_frame(false).hexpand(true).build();
    open.connect_clicked(|_| crate::navigate_to_panel(wallet_cards::PANEL_ID));
    pane.append(&crate::sharing_sheets::card(&open));
    let about = note(t("settings_wallet.cards_note"));
    about.set_margin_start(10);
    about.set_margin_end(10);
    pane.append(&about);

    let details = heading(t("settings_wallet.payment_details"));
    details.set_margin_top(8);
    pane.append(&details);
    let about = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).build();
    about.append(&title(t("settings_wallet.defaults")));
    about.append(&note(t("settings_wallet.defaults_note")));
    let first = list::empty_row();
    first.append(&about);
    let (mut lines, mut refreshers) = (vec![first], Vec::new());
    for detail in [WalletDetail::Shipping, WalletDetail::Email, WalletDetail::Phone] {
        let (row, refresh) = detail_row(window, detail);
        lines.push(row);
        refreshers.push(refresh);
    }
    pane.append(&rows(&lines));

    let footer = GtkBox::builder().spacing(8).halign(Align::End).margin_top(2).build();
    let (privacy_wrap, privacy) = button::pill(t("settings_wallet.privacy_button"), surface::Pill::Soft);
    let parent = window.clone();
    privacy.connect_clicked(move |_| wallet_cards::show_privacy(&parent));
    footer.append(&privacy_wrap);
    footer.append(&help(t("settings_wallet.help")));
    pane.append(&footer);

    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        let count = count.clone();
        in_background(wallet_store::count, move |n| count.set_label(&n.to_string()));
        for refresh in &refreshers {
            refresh();
        }
    });
    refresh();
    let scrolled = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).hexpand(true).vexpand(true).child(&pane).build();
    (scrolled, refresh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plausible_details_are_accepted() {
        let accepts = |detail, text| (texts(detail).accept)(text);
        assert!(accepts(WalletDetail::Email, "nombre@dominio.com"));
        for bad in ["nombre", "@dominio.com", "nombre@dominio", "a b@dominio.com"] {
            assert!(!accepts(WalletDetail::Email, bad), "{bad}");
        }
        assert!(accepts(WalletDetail::Phone, "+52 55 1234 5678"));
        assert!(!accepts(WalletDetail::Phone, "123"));
        assert!(!accepts(WalletDetail::Shipping, ""));
    }
}

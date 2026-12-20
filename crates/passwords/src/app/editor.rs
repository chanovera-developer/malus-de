//! Hoja «Nueva contraseña» / «Editar»: título, sitios, usuario, contraseña (con generador y
//! fortaleza), código de verificación y notas.

use super::{worker::Command, UiRc};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Entry, Grid, Label, Orientation, PasswordEntry, Popover, TextView, Window};
use malus_de_common::i18n::{t, tf};
use passwords_core::generator::{generate, Style};
use passwords_core::model::{Item, ItemKind};
use passwords_core::strength::{strength, Strength};
use passwords_core::totp::Totp;
use std::cell::RefCell;
use std::rc::Rc;

/// Radio squircle de los campos del editor.
const FIELD_RADIUS: f64 = 8.0;

pub fn open(ui: &UiRc, existing: Option<Item>) {
    if ui.locked.get() {
        return;
    }
    let is_new = existing.is_none();
    let item = existing.unwrap_or_else(|| Item::new(ItemKind::Password));

    let dialog = Window::builder()
        .transient_for(&ui.shell.window)
        .modal(true)
        .decorated(false)
        .resizable(false)
        .default_width(460)
        .css_classes(["pw-editor"])
        .build();
    dialog.set_application(Some(&ui.app));

    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(14)
        .margin_start(22)
        .margin_end(22)
        .margin_top(20)
        .margin_bottom(18)
        .build();
    let heading = if is_new {
        t("passwords.editor_new").to_string()
    } else {
        tf("passwords.editor_edit", &[("title", &item.display_title())])
    };
    root.append(&Label::builder().label(heading).xalign(0.0).css_classes(["pw-editor-title"]).build());

    let grid = Grid::builder().column_spacing(12).row_spacing(10).build();
    let mut row = 0;
    let mut add = |label: &str, widget: &gtk4::Widget| {
        grid.attach(
            &Label::builder().label(label).xalign(1.0).valign(Align::Center).css_classes(["pw-editor-label"]).build(),
            0,
            row,
            1,
            1,
        );
        widget.set_hexpand(true);
        grid.attach(widget, 1, row, 1, 1);
        row += 1;
    };

    let title = Entry::builder().text(item.title.as_str()).placeholder_text(t("passwords.editor_title_hint")).build();
    add(t("passwords.field_title"), malus_de_ui::field::wrap(&title, Some(FIELD_RADIUS)).upcast_ref());
    let websites = Entry::builder()
        .text(item.urls.join(", "))
        .placeholder_text(t("passwords.editor_website_hint"))
        .build();
    add(t("passwords.field_websites"), malus_de_ui::field::wrap(&websites, Some(FIELD_RADIUS)).upcast_ref());
    let username = Entry::builder()
        .text(item.username.as_str())
        .placeholder_text(t("passwords.editor_username_hint"))
        .build();
    add(t("passwords.field_username"), malus_de_ui::field::wrap(&username, Some(FIELD_RADIUS)).upcast_ref());

    // Contraseña con menú del generador y fortaleza.
    let password = PasswordEntry::builder().show_peek_icon(true).hexpand(true).build();
    password.set_text(&item.password);
    let gen_btn = gtk4::MenuButton::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text(t("passwords.generate"))
        .css_classes(["flat"])
        .build();
    let gen_pop = Popover::builder().has_arrow(false).build();
    let gen_col = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).build();
    // Última contraseña propuesta por el generador: se apunta en «Contraseñas generadas» al
    // cerrar la hoja, se guarde o no (si se cancela, es la única copia).
    let generated: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    for (style, label) in [
        (Style::Strong, t("passwords.generate_strong")),
        (Style::NoSpecialCharacters, t("passwords.generate_plain")),
        (Style::Random, t("passwords.generate_random")),
    ] {
        let b = Button::builder().label(label).has_frame(false).css_classes(["pw-menu-row"]).build();
        malus_de_ui::button::style(&b, malus_de_ui::button::Look::MenuRow, 10, 4);
        if let Some(c) = b.child().and_downcast::<gtk4::Overlay>().and_then(|o| o.last_child()) {
            c.set_halign(Align::Start);
        }
        let password = password.clone();
        let pop = gen_pop.clone();
        let generated = generated.clone();
        b.connect_clicked(move |_| {
            pop.popdown();
            let value = generate(style);
            password.set_text(&value);
            *generated.borrow_mut() = Some(value);
        });
        gen_col.append(&b);
    }
    gen_pop.set_child(Some(&gen_col));
    malus_de_ui::popover::style(&gen_pop);
    gen_btn.set_popover(Some(&gen_pop));
    malus_de_ui::button::style_menu_button(&gen_btn, malus_de_ui::button::Look::Icon, 6, 5);
    let pw_row = GtkBox::builder().spacing(6).build();
    pw_row.append(&malus_de_ui::field::wrap(&password, Some(FIELD_RADIUS)));
    pw_row.append(&gen_btn);
    let pw_col = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).build();
    pw_col.append(&pw_row);
    let meter = Label::builder().xalign(0.0).css_classes(["pw-strength"]).build();
    pw_col.append(&meter);
    let update_meter = {
        let meter = meter.clone();
        move |text: &str| {
            if text.is_empty() {
                meter.set_visible(false);
                return;
            }
            meter.set_visible(true);
            let (label, class) = match strength(text) {
                Strength::Weak => (t("passwords.strength_weak"), "weak"),
                Strength::Fair => (t("passwords.strength_fair"), "fair"),
                Strength::Strong => (t("passwords.strength_strong"), "strong"),
            };
            meter.set_label(label);
            meter.set_css_classes(&["pw-strength", class]);
        }
    };
    update_meter(&item.password);
    password.connect_changed(move |e| update_meter(&e.text()));
    add(t("passwords.field_password"), pw_col.upcast_ref());

    // Código de verificación (enlace otpauth:// o clave Base32).
    let code = Entry::builder()
        .text(item.totp.clone().unwrap_or_default())
        .placeholder_text(t("passwords.editor_code_hint"))
        .build();
    // Con botón para leer el QR de configuración de una imagen o de la pantalla.
    let code_status = Label::builder().xalign(0.0).wrap(true).visible(false).css_classes(["pw-qr-status"]).build();
    let scan_btn = {
        let code = code.clone();
        let status = code_status.clone();
        super::qr_scan::button(
            &dialog,
            Rc::new(move |result: Result<String, String>| {
                status.set_visible(true);
                match result {
                    Ok(uri) => {
                        code.set_text(&uri);
                        status.set_label(t("passwords.qr_read"));
                        status.set_css_classes(&["pw-qr-status"]);
                    }
                    Err(message) => {
                        status.set_label(&message);
                        status.set_css_classes(&["pw-qr-status", "pw-editor-error"]);
                    }
                }
            }),
        )
    };
    let code_row = GtkBox::builder().spacing(6).build();
    let code_field = malus_de_ui::field::wrap(&code, Some(FIELD_RADIUS));
    code_field.set_hexpand(true);
    code_row.append(&code_field);
    code_row.append(&scan_btn);
    let code_col = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).build();
    code_col.append(&code_row);
    code_col.append(&code_status);
    add(t("passwords.field_code"), code_col.upcast_ref());

    let notes = TextView::builder()
        .wrap_mode(gtk4::WrapMode::WordChar)
        .accepts_tab(false)
        .top_margin(6)
        .bottom_margin(6)
        .left_margin(8)
        .right_margin(8)
        .css_classes(["pw-notes"])
        .build();
    notes.buffer().set_text(&item.notes);
    let notes_scroll = gtk4::ScrolledWindow::builder()
        .child(&notes)
        .min_content_height(70)
        .max_content_height(140)
        .propagate_natural_height(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .css_classes(["pw-notes-frame"])
        .build();
    add(t("passwords.field_notes"), malus_de_ui::field::wrap(&notes_scroll, Some(FIELD_RADIUS)).upcast_ref());
    root.append(&grid);

    let error = Label::builder().xalign(0.0).wrap(true).css_classes(["pw-editor-error"]).visible(false).build();
    root.append(&error);

    let buttons = GtkBox::builder().spacing(8).halign(Align::End).build();
    let cancel = Button::builder().label(t("passwords.cancel")).css_classes(["pw-pill-button"]).build();
    let save = Button::builder().label(t("passwords.save")).css_classes(["pw-pill-button", "suggested-action"]).build();
    buttons.append(&cancel);
    buttons.append(&save);
    root.append(&buttons);

    let handle = gtk4::WindowHandle::builder().child(&root).build();
    // Las esquinas las pone el compositor, con el mismo radio squircle que la ventana padre
    // (`window_corner_radius`): la ventana es opaca y sin radio propio.
    dialog.set_child(Some(&handle));
    dialog.set_default_widget(Some(&save));

    {
        let dialog = dialog.clone();
        cancel.connect_clicked(move |_| dialog.close());
    }
    let key = gtk4::EventControllerKey::new();
    {
        let dialog = dialog.clone();
        key.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gtk4::gdk::Key::Escape {
                dialog.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    dialog.add_controller(key);

    let weak = Rc::downgrade(ui);
    let d = dialog.clone();
    let first_field = title.clone();
    let websites_for_close = websites.clone();
    save.connect_clicked(move |_| {
        let Some(ui) = weak.upgrade() else { return };
        let mut out = item.clone();
        out.title = title.text().trim().to_string();
        out.urls = parse_urls(&websites.text());
        out.username = username.text().trim().to_string();
        out.password = password.text().to_string();
        let buffer = notes.buffer();
        out.notes = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string();
        let code_text = code.text().trim().to_string();
        out.totp = if code_text.is_empty() {
            None
        } else {
            match Totp::parse_any(&code_text) {
                Ok(mut totp) => {
                    if totp.issuer.is_none() && !out.title.is_empty() {
                        totp.issuer = Some(out.title.clone());
                    }
                    if totp.account.is_none() && !out.username.is_empty() {
                        totp.account = Some(out.username.clone());
                    }
                    Some(if code_text.starts_with("otpauth://") { code_text.clone() } else { totp.to_uri() })
                }
                Err(e) => {
                    error.set_label(&tf("passwords.code_invalid", &[("error", &e.to_string())]));
                    error.set_visible(true);
                    return;
                }
            }
        };
        out.kind = if out.password.is_empty() && out.totp.is_some() { ItemKind::Code } else { ItemKind::Password };
        if out.title.is_empty() && out.urls.is_empty() {
            error.set_label(t("passwords.editor_need_title"));
            error.set_visible(true);
            return;
        }
        ui.send(if is_new { Command::Add(out) } else { Command::Update(out) });
        d.close();
    });

    {
        let weak = Rc::downgrade(ui);
        let websites = websites_for_close;
        dialog.connect_close_request(move |_| {
            if let (Some(ui), Some(value)) = (weak.upgrade(), generated.borrow_mut().take()) {
                ui.send(Command::RecordGenerated(value, parse_urls(&websites.text())));
            }
            glib::Propagation::Proceed
        });
    }

    ui.present_modal(dialog.upcast_ref());
    first_field.grab_focus();
}

/// Sitios del campo «Sitios web»: separados por comas, espacios o saltos de línea.
fn parse_urls(text: &str) -> Vec<String> {
    text.split([',', ' ', '\n']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

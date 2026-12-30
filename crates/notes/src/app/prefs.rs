//! Ventana de Configuración de Notas (`⌘,`) y hoja de Bienvenida de la primera vez (Fase 6, ADR 0029).

use super::settings::{self, MathMode};
use super::{lock, widgets, Ui};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, DropDown, Orientation, Scale, StringList, Switch};
use malus_de_common::i18n::t;
use malus_de_ui::surface::Pill;
use notes_core::crypto;
use notes_core::doc::Style;
use notes_core::library::{By, Order};
use std::rc::Rc;

const NEW_STYLES: [(Style, &str); 4] = [
    (Style::Title, "notes.style_title"),
    (Style::Heading, "notes.style_heading"),
    (Style::Subheading, "notes.style_subheading"),
    (Style::Body, "notes.style_body"),
];

const SORT_BYS: [(By, &str); 3] = [
    (By::Edited, "notes.sort_edited"),
    (By::Created, "notes.sort_created"),
    (By::Title, "notes.sort_title"),
];

const MATH_MODES: [(MathMode, &str); 3] = [
    (MathMode::Insert, "notes.menu_math_insert"),
    (MathMode::Suggest, "notes.menu_math_suggest"),
    (MathMode::Off, "notes.menu_math_off"),
];

fn row(label: &str, control: &impl IsA<gtk4::Widget>) -> GtkBox {
    let r = GtkBox::builder().spacing(12).valign(Align::Center).build();
    let l = widgets::label(label, "nt-dialog-text");
    l.set_hexpand(true);
    l.set_xalign(0.0);
    r.append(&l);
    r.append(control);
    r
}

pub fn show_settings(ui: &Rc<Ui>) {
    let parent = ui.shell.parent();
    let dialog = gtk4::Window::builder()
        .transient_for(&parent.window)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .default_width(470)
        .css_classes(["nt-dialog", "malus-modal"])
        .build();

    let s = settings::get();
    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(22)
        .margin_end(22)
        .build();
    root.append(&widgets::label(t("notes.settings_title"), "nt-dialog-title"));

    // Ordenar por
    let sort_names: Vec<&str> = SORT_BYS.iter().map(|(_, k)| t(k)).collect();
    let sort_dd = DropDown::new(Some(StringList::new(&sort_names)), gtk4::Expression::NONE);
    sort_dd.set_selected(SORT_BYS.iter().position(|(b, _)| *b == s.order.by).unwrap_or(0) as u32);
    let me = Rc::downgrade(ui);
    sort_dd.connect_selected_notify(move |dd| {
        if let Some((by, _)) = SORT_BYS.get(dd.selected() as usize) {
            settings::change(|s| s.order = Order { by: *by, ..s.order });
            if let Some(ui) = me.upgrade() { ui.rearranged(); }
        }
    });
    root.append(&row(t("notes.sort_by"), &sort_dd));

    // Las notas nuevas comienzan con
    let style_names: Vec<&str> = NEW_STYLES.iter().map(|(_, k)| t(k)).collect();
    let style_dd = DropDown::new(Some(StringList::new(&style_names)), gtk4::Expression::NONE);
    style_dd.set_selected(NEW_STYLES.iter().position(|(st, _)| *st == s.new_style).unwrap_or(0) as u32);
    style_dd.connect_selected_notify(|dd| {
        if let Some((st, _)) = NEW_STYLES.get(dd.selected() as usize) {
            settings::change(|s| s.new_style = *st);
        }
    });
    root.append(&row(t("notes.settings_new_style"), &style_dd));

    // Agrupar por fecha
    let group_sw = Switch::builder().active(s.by_date).valign(Align::Center).build();
    let me = Rc::downgrade(ui);
    group_sw.connect_state_set(move |_, on| {
        settings::change(|s| s.by_date = on);
        if let Some(ui) = me.upgrade() { ui.rearranged(); }
        gtk4::glib::Propagation::Proceed
    });
    root.append(&row(t("notes.group_by_date"), &group_sw));

    // Reanudar siempre la última nota rápida
    let quick_sw = Switch::builder().active(s.resume_quick).valign(Align::Center).build();
    quick_sw.connect_state_set(|_, on| {
        settings::change(|s| s.resume_quick = on);
        gtk4::glib::Propagation::Proceed
    });
    root.append(&row(t("notes.settings_resume_quick"), &quick_sw));

    // Ordenar automáticamente elementos marcados
    let checked_sw = Switch::builder().active(s.sort_checked).valign(Align::Center).build();
    checked_sw.connect_state_set(|_, on| {
        settings::change(|s| s.sort_checked = on);
        gtk4::glib::Propagation::Proceed
    });
    root.append(&row(t("notes.settings_sort_checked"), &checked_sw));

    // Resultados de cálculos
    let math_names: Vec<&str> = MATH_MODES.iter().map(|(_, k)| t(k)).collect();
    let math_dd = DropDown::new(Some(StringList::new(&math_names)), gtk4::Expression::NONE);
    math_dd.set_selected(MATH_MODES.iter().position(|(m, _)| *m == s.math_mode).unwrap_or(1) as u32);
    let me = Rc::downgrade(ui);
    math_dd.connect_selected_notify(move |dd| {
        if let Some((mode, _)) = MATH_MODES.get(dd.selected() as usize) {
            settings::change(|s| s.math_mode = *mode);
            if let Some(ui) = me.upgrade() { ui.refresh_state(); }
        }
    });
    root.append(&row(t("notes.menu_math"), &math_dd));

    // Tamaño de texto
    let size_scale = Scale::with_range(Orientation::Horizontal, 0.8, 2.0, 0.1);
    size_scale.set_value(s.text_size);
    size_scale.set_width_request(180);
    let me = Rc::downgrade(ui);
    size_scale.connect_value_changed(move |sc| {
        if let Some(ui) = me.upgrade() {
            ui.set_text_size(sc.value());
        }
    });
    root.append(&row(t("notes.settings_text_size"), &size_scale));

    root.append(&gtk4::Separator::new(Orientation::Horizontal));

    // Notas bloqueadas: contraseña + huella
    let dir = ui.store.borrow().dir().to_path_buf();
    let has_pwd = crypto::has_password(&dir);
    let (pwd_pill, pwd_btn) = malus_de_ui::button::pill(t(if has_pwd { "notes.lock_change" } else { "notes.lock_set" }), Pill::Soft);
    let (u, d) = (Rc::downgrade(ui), dialog.clone());
    pwd_btn.connect_clicked(move |_| {
        d.close();
        if let Some(ui) = u.upgrade() {
            let u2 = Rc::downgrade(&ui);
            lock::ask_password_setup(&ui, move |key| {
                if let Some(ui) = u2.upgrade() {
                    ui.set_unlocked_key(Some(key));
                    ui.shell.toast.show(t("notes.lock_saved"));
                }
            });
        }
    });
    root.append(&row(t("notes.settings_locked"), &pwd_pill));

    let bio_sw = Switch::builder().active(s.lock_biometrics).valign(Align::Center).build();
    bio_sw.connect_state_set(|_, on| {
        settings::change(|s| s.lock_biometrics = on);
        gtk4::glib::Propagation::Proceed
    });
    root.append(&row(t("notes.lock_biometrics"), &bio_sw));
    root.append(&widgets::para(t("notes.lock_biometrics_note"), "nt-dim", 54));

    let (ok_pill, ok_btn) = malus_de_ui::button::pill(t("notes.find_done"), Pill::Accent);
    let d = dialog.clone();
    ok_btn.connect_clicked(move |_| d.close());
    let foot = GtkBox::builder().halign(Align::End).margin_top(6).build();
    foot.append(&ok_pill);
    root.append(&foot);

    dialog.set_child(Some(&root));
    malus_de_ui::modal::keys(&dialog, Some(&ok_btn));
    parent.scrim.present(&dialog);
}

/// Hoja de bienvenida la primera vez que se abre Notas.
pub fn show_welcome(ui: &Rc<Ui>) {
    let parent = ui.shell.parent();
    let dialog = gtk4::Window::builder()
        .transient_for(&parent.window)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .default_width(420)
        .css_classes(["nt-dialog", "malus-modal"])
        .build();

    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(14)
        .margin_top(24)
        .margin_bottom(22)
        .margin_start(26)
        .margin_end(26)
        .build();
    let title = widgets::label(t("notes.welcome_title"), "nt-dialog-title");
    title.set_halign(Align::Center);
    root.append(&title);

    for (icon, head, body) in [
        ("draw", "notes.welcome_p1_title", "notes.welcome_p1_body"),
        ("write", "notes.welcome_p2_title", "notes.welcome_p2_body"),
        ("locked", "notes.welcome_p3_title", "notes.welcome_p3_body"),
    ] {
        let item = GtkBox::builder().spacing(12).valign(Align::Start).build();
        let ic = widgets::image(icon, 24);
        ic.add_css_class("nt-folder-icon");
        ic.set_margin_top(2);
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).build();
        texts.append(&widgets::line(t(head), "nt-note-title"));
        texts.append(&widgets::para(t(body), "nt-dim", 44));
        item.append(&ic);
        item.append(&texts);
        root.append(&item);
    }

    let (go_pill, go_btn) = malus_de_ui::button::pill(t("notes.welcome_continue"), Pill::Accent);
    go_pill.set_halign(Align::Center);
    go_pill.set_margin_top(8);
    let d = dialog.clone();
    go_btn.connect_clicked(move |_| {
        settings::change(|s| s.welcomed = true);
        d.close();
    });
    root.append(&go_pill);

    dialog.set_child(Some(&root));
    malus_de_ui::modal::keys(&dialog, Some(&go_btn));
    parent.scrim.present(&dialog);
}

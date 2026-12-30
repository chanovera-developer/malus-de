//! Ventana de Configuración de Notas (`⌘,`) y hoja de Bienvenida de la primera vez (Fase 6, ADR 0029).
//! Sigue la distribución exacta de Notas de macOS 26 Tahoe (`notas.mov` 00:00 y 07:37).

use super::settings::{self, MathMode};
use super::{lock, widgets, Ui};
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Label, Orientation, SizeGroup, SizeGroupMode, ToggleButton, WindowHandle,
};
use malus_de_common::i18n::t;
use malus_de_ui::checkbox;
use malus_de_ui::lights::{self, Lights};
use malus_de_ui::range;
use malus_de_ui::select::Select;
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

fn form_row(group: &SizeGroup, label: &str, control: &impl IsA<gtk4::Widget>) -> GtkBox {
    let r = GtkBox::builder().spacing(12).valign(Align::Start).build();
    let l = Label::builder().label(label).xalign(1.0).valign(Align::Center).css_classes(["nt-pref-label"]).build();
    group.add_widget(&l);
    r.append(&l);
    r.append(control);
    r
}

fn check_row(group: &SizeGroup, title: &str, desc: &str, active: bool) -> (GtkBox, ToggleButton) {
    let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(3).hexpand(true).build();
    let check = checkbox::new(title, active);
    let sub = widgets::para(desc, "nt-pref-desc", 44);
    sub.set_margin_start(checkbox::LABEL_OFFSET);
    col.append(&check);
    col.append(&sub);
    (form_row(group, "", &col), check)
}

/// Ventana independiente de Configuración de Notas (`⌘,`), estilo macOS Tahoe (`07:37`).
pub fn show_settings(ui: &Rc<Ui>) {
    let dialog = gtk4::Window::builder()
        .transient_for(&ui.shell.window)
        .resizable(false)
        .decorated(false)
        .default_width(540)
        .title(t("notes.settings_title"))
        .css_classes(["nt-dialog", "nt-prefs-window"])
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .css_classes(["nt-prefs-header"])
        .build();
    let controls = lights::traffic_lights(Lights::CloseWithDimmed);
    let head_title = Label::builder()
        .label(t("notes.settings_title"))
        .xalign(0.0)
        .valign(Align::Center)
        .css_classes(["nt-prefs-title"])
        .build();
    header.append(&controls);
    header.append(&head_title);
    let handle = WindowHandle::builder().child(&header).build();

    let s = settings::get();
    let group = SizeGroup::new(SizeGroupMode::Horizontal);
    let body = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(22)
        .margin_start(24)
        .margin_end(28)
        .build();

    // Ordenar notas por:
    let sort_names: Vec<&str> = SORT_BYS.iter().map(|(_, k)| t(k)).collect();
    let sort_idx = SORT_BYS.iter().position(|(b, _)| *b == s.order.by).unwrap_or(0) as u32;
    let sort_select = Select::wide_hover(&sort_names, sort_idx);
    let me = Rc::downgrade(ui);
    sort_select.connect_changed(move |idx| {
        if let Some((by, _)) = SORT_BYS.get(idx as usize) {
            settings::change(|s| s.order = Order { by: *by, ..s.order });
            if let Some(ui) = me.upgrade() {
                ui.rearranged();
            }
        }
    });
    body.append(&form_row(&group, t("notes.settings_sort_label"), sort_select.widget()));

    // Las notas nuevas comienzan con:
    let style_names: Vec<&str> = NEW_STYLES.iter().map(|(_, k)| t(k)).collect();
    let style_idx = NEW_STYLES.iter().position(|(st, _)| *st == s.new_style).unwrap_or(0) as u32;
    let style_select = Select::wide_hover(&style_names, style_idx);
    style_select.connect_changed(|idx| {
        if let Some((st, _)) = NEW_STYLES.get(idx as usize) {
            settings::change(|s| s.new_style = *st);
        }
    });
    body.append(&form_row(&group, t("notes.settings_new_style"), style_select.widget()));

    // Resultados de los cálculos:
    let math_names: Vec<&str> = MATH_MODES.iter().map(|(_, k)| t(k)).collect();
    let math_idx = MATH_MODES.iter().position(|(m, _)| *m == s.math_mode).unwrap_or(1) as u32;
    let math_select = Select::wide_hover(&math_names, math_idx);
    let me = Rc::downgrade(ui);
    math_select.connect_changed(move |idx| {
        if let Some((mode, _)) = MATH_MODES.get(idx as usize) {
            settings::change(|s| s.math_mode = *mode);
            if let Some(ui) = me.upgrade() {
                ui.refresh_state();
            }
        }
    });
    body.append(&form_row(&group, t("notes.settings_math_label"), math_select.widget()));

    // Casillas con descripción gris debajo (como en macOS 07:37)
    let (group_r, group_cb) = check_row(&group, t("notes.group_by_date"), t("notes.settings_group_desc"), s.by_date);
    let me = Rc::downgrade(ui);
    group_cb.connect_toggled(move |cb| {
        settings::change(|s| s.by_date = cb.is_active());
        if let Some(ui) = me.upgrade() {
            ui.rearranged();
        }
    });
    body.append(&group_r);

    let (quick_r, quick_cb) =
        check_row(&group, t("notes.settings_resume_quick"), t("notes.settings_quick_desc"), s.resume_quick);
    quick_cb.connect_toggled(|cb| {
        settings::change(|s| s.resume_quick = cb.is_active());
    });
    body.append(&quick_r);

    let (checked_r, checked_cb) = check_row(
        &group,
        t("notes.settings_sort_checked"),
        t("notes.settings_sort_checked_desc"),
        s.sort_checked,
    );
    checked_cb.connect_toggled(|cb| {
        settings::change(|s| s.sort_checked = cb.is_active());
    });
    body.append(&checked_r);

    // Tamaño de texto predeterminado: A ───●─── A (rango estándar de malus-de-ui con lente de cristal)
    let size_box = GtkBox::builder().spacing(8).valign(Align::Center).hexpand(true).build();
    let a_small = Label::builder().label("A").valign(Align::Center).css_classes(["nt-size-small"]).build();
    let size_scale = range::new(0.8, 2.0, 0.1);
    size_scale.add_css_class("mui-range-dots");
    size_scale.set_value(s.text_size);
    size_scale.set_hexpand(true);
    range::add_marks(&size_scale, &[(1.0, None)]);
    let me = Rc::downgrade(ui);
    size_scale.connect_value_changed(move |sc| {
        if let Some(ui) = me.upgrade() {
            ui.set_text_size(sc.value());
        }
    });
    let a_big = Label::builder().label("A").valign(Align::Center).css_classes(["nt-size-big"]).build();
    range::bounce_ends(&size_scale, &a_small, &a_big);
    size_box.append(&a_small);
    size_box.append(&size_scale);
    size_box.append(&a_big);
    body.append(&form_row(&group, t("notes.settings_text_size"), &size_box));

    body.append(&gtk4::Separator::builder().orientation(Orientation::Horizontal).margin_top(4).margin_bottom(4).build());

    // Notas bloqueadas: botón contraseña + casilla huella
    let dir = ui.store.borrow().dir().to_path_buf();
    let has_pwd = crypto::has_password(&dir);
    let lock_col = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).hexpand(true).build();
    let (pwd_pill, pwd_btn) =
        malus_de_ui::button::pill(t(if has_pwd { "notes.lock_change" } else { "notes.lock_set" }), Pill::Soft);
    pwd_pill.set_halign(Align::Start);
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
    lock_col.append(&pwd_pill);

    let bio_cb = checkbox::new(t("notes.lock_biometrics"), s.lock_biometrics);
    bio_cb.connect_toggled(|cb| {
        settings::change(|s| s.lock_biometrics = cb.is_active());
    });
    let bio_desc = widgets::para(t("notes.lock_biometrics_note"), "nt-pref-desc", 44);
    bio_desc.set_margin_start(checkbox::LABEL_OFFSET);
    lock_col.append(&bio_cb);
    lock_col.append(&bio_desc);
    body.append(&form_row(&group, &format!("{}:", t("notes.settings_locked")), &lock_col));

    let shell = GtkBox::new(Orientation::Vertical, 0);
    shell.append(&handle);
    shell.append(&gtk4::Separator::new(Orientation::Horizontal));
    shell.append(&body);

    dialog.set_child(Some(&shell));
    malus_de_ui::modal::keys(&dialog, None);
    dialog.present();
}

/// Hoja de bienvenida la primera vez que se abre Notas, estilo macOS Tahoe (`00:00`).
pub fn show_welcome(ui: &Rc<Ui>) {
    let parent = ui.shell.parent();
    let dialog = gtk4::Window::builder()
        .transient_for(&parent.window)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .default_width(390)
        .css_classes(["nt-dialog", "malus-modal", "nt-welcome"])
        .build();

    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(16)
        .margin_top(28)
        .margin_bottom(22)
        .margin_start(28)
        .margin_end(28)
        .build();

    let header = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).margin_bottom(6).build();
    header.append(&widgets::para(t("notes.welcome_title"), "nt-welcome-title", 32));
    header.append(&widgets::para(t("notes.welcome_subtitle"), "nt-welcome-sub", 42));
    root.append(&header);

    for (icon, head, body) in [
        ("draw", "notes.welcome_p1_title", "notes.welcome_p1_body"),
        ("write", "notes.welcome_p2_title", "notes.welcome_p2_body"),
        ("locked", "notes.welcome_p3_title", "notes.welcome_p3_body"),
    ] {
        let item = GtkBox::builder().spacing(14).valign(Align::Start).build();
        let badge = GtkBox::builder()
            .width_request(40)
            .height_request(40)
            .halign(Align::Center)
            .valign(Align::Center)
            .css_classes(["nt-welcome-badge"])
            .build();
        let ic = widgets::image(icon, 20);
        ic.set_hexpand(true);
        ic.set_vexpand(true);
        ic.set_halign(Align::Center);
        ic.set_valign(Align::Center);
        badge.append(&ic);
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).build();
        texts.append(&widgets::line(t(head), "nt-note-title"));
        texts.append(&widgets::para(t(body), "nt-dim", 38));
        item.append(&badge);
        item.append(&texts);
        root.append(&item);
    }

    let (go_pill, go_btn) = malus_de_ui::button::pill(t("notes.welcome_continue"), Pill::Accent);
    go_pill.set_halign(Align::End);
    go_pill.set_margin_top(16);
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

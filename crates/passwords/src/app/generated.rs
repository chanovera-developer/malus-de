//! Ventana «Contraseñas generadas» (Visualización ▸ Contraseñas generadas).
//!
//! El editor apunta aquí cada contraseña que propone el generador, se guarde la cuenta o no:
//! si el formulario de registro de la web falló o se cerró la hoja sin guardar, la contraseña
//! no se pierde. Están fuera de las categorías y de Seguridad (ver `vault`).
//!
//! ```text
//! ┌────────────────────────────────────────────┐
//! │ ● ○ ○        Contraseñas generadas         │
//! │ ┌────────────────────────────────────────┐ │
//! │ │ example.com              👁  ⧉  🗑     │ │
//! │ │ ••••••••••••  ·  20 dic 2026, 14:05    │ │
//! │ ├────────────────────────────────────────┤ │
//! │ │ Sin sitio web …                        │ │
//! │ └────────────────────────────────────────┘ │
//! └────────────────────────────────────────────┘
//! ```
//!
//! Una sola a la vez; se rehace cuando cambia la biblioteca y se cierra al bloquear (como
//! todas las ventanas secundarias, `Ui::lock_now`).

use super::detail::icon_button;
use super::widgets::format_date;
use super::{Command, UiRc};
use gtk4::prelude::*;
use gtk4::{gdk, glib, Align, Box as GtkBox, Image, Label, Orientation, PackType, PolicyType, ScrolledWindow};
use gtk4::{WindowControls, WindowHandle};
use malus_de_common::i18n::{t, tf};
use std::cell::RefCell;
use std::rc::Rc;

const MASK: &str = "••••••••••••";

thread_local! {
    /// Ventana abierta y la caja de filas que se rehace en cada `refresh`.
    static OPEN: RefCell<Option<(glib::WeakRef<gtk4::Window>, glib::WeakRef<GtkBox>)>> = const { RefCell::new(None) };
}

pub fn show(ui: &UiRc) {
    if let Some(win) = OPEN.with(|c| c.borrow().as_ref().and_then(|(w, _)| w.upgrade())) {
        win.present();
        return;
    }
    let win = gtk4::Window::builder()
        .title(t("passwords.menu_generated"))
        .transient_for(&ui.shell.window)
        .default_width(480)
        .default_height(420)
        .css_classes(["pw-generated"])
        .build();
    win.set_application(Some(&ui.app));

    let bar = GtkBox::builder().css_classes(["pw-generated-bar"]).build();
    let controls = WindowControls::builder().side(PackType::Start).decoration_layout("close:").valign(Align::Center).build();
    bar.append(&controls);
    let title = Label::builder().label(t("passwords.menu_generated")).hexpand(true).css_classes(["pw-generated-title"]).build();
    bar.append(&title);
    // Contrapeso del semáforo para que el título quede centrado.
    let spacer = GtkBox::builder().width_request(28).build();
    bar.append(&spacer);
    win.set_titlebar(Some(&WindowHandle::builder().child(&bar).build()));

    let rows = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["pw-generated-list"]).build();
    let scroller = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vexpand(true)
        .child(&rows)
        .build();
    let content = GtkBox::builder().orientation(Orientation::Vertical).build();
    let note = Label::builder()
        .label(t("passwords.generated_note"))
        .wrap(true)
        .xalign(0.0)
        .css_classes(["pw-generated-note"])
        .build();
    content.append(&note);
    content.append(&scroller);
    win.set_child(Some(&content));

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
    OPEN.with(|c| *c.borrow_mut() = Some((win.downgrade(), rows.downgrade())));
    refresh(ui);
    win.present();
}

/// Rehace la lista si la ventana está abierta.
pub fn refresh(ui: &UiRc) {
    let Some(rows) = OPEN.with(|c| c.borrow().as_ref().and_then(|(_, r)| r.upgrade())) else { return };
    while let Some(child) = rows.first_child() {
        rows.remove(&child);
    }
    let lib = ui.library.borrow();
    let items = lib.generated();
    if items.is_empty() {
        rows.append(
            &Label::builder()
                .label(t("passwords.generated_empty"))
                .vexpand(true)
                .valign(Align::Center)
                .css_classes(["pw-generated-empty"])
                .build(),
        );
        return;
    }
    for item in items {
        rows.append(&row(ui, &item.id, &item.display_title(), &item.password, item.created));
    }
}

fn row(ui: &UiRc, id: &str, site: &str, password: &str, created: i64) -> GtkBox {
    let row = GtkBox::builder().spacing(8).css_classes(["pw-generated-row"]).build();
    let text = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).build();
    let site_label = Label::builder()
        .label(if site.is_empty() { t("passwords.generated_no_site") } else { site })
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["pw-generated-site"])
        .build();
    if site.is_empty() {
        site_label.add_css_class("dim-label");
    }
    let value = Label::builder().label(MASK).xalign(0.0).selectable(false).css_classes(["pw-secret"]).build();
    let date = Label::builder()
        .label(tf("passwords.generated_on", &[("date", &format_date(created))]))
        .xalign(0.0)
        .css_classes(["pw-generated-date"])
        .build();
    text.append(&site_label);
    text.append(&value);
    text.append(&date);
    row.append(&text);

    let eye = icon_button("view-reveal-symbolic", t("passwords.show_password"));
    {
        let value = value.clone();
        let password = password.to_string();
        eye.connect_clicked(move |b| {
            let showing = value.label() != MASK;
            value.set_label(if showing { MASK } else { &password });
            value.set_selectable(!showing);
            b.set_tooltip_text(Some(if showing { t("passwords.show_password") } else { t("passwords.hide_password") }));
            if let Some(img) = malus_de_ui::button::content(b).and_downcast::<Image>() {
                img.set_icon_name(Some(if showing { "view-reveal-symbolic" } else { "view-conceal-symbolic" }));
            }
        });
    }
    let copy = icon_button("edit-copy-symbolic", t("passwords.copy_password"));
    {
        let weak = Rc::downgrade(ui);
        let password = password.to_string();
        copy.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.copy(&password, true);
            }
        });
    }
    let delete = icon_button("user-trash-symbolic", t("passwords.generated_delete"));
    {
        let weak = Rc::downgrade(ui);
        let id = id.to_string();
        delete.connect_clicked(move |b| {
            let Some(ui) = weak.upgrade() else { return };
            let parent = b.root().and_downcast::<gtk4::Window>();
            let weak = Rc::downgrade(&ui);
            let id = id.clone();
            malus_de_dialogs::show_confirmation(
                &ui.app,
                parent.as_ref(),
                t("passwords.generated_delete_title"),
                t("passwords.generated_delete_body"),
                t("passwords.delete_now"),
                move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.send(Command::DeleteNow(id));
                    }
                },
                || {},
            );
        });
    }
    for b in [&eye, &copy, &delete] {
        b.set_valign(Align::Center);
        row.append(b);
    }
    row
}

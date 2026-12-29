//! El aviso de macOS: icono, pregunta, explicación y una o dos cápsulas del mismo ancho.

use gtk4::prelude::*;
use gtk4::{Align, Application, ApplicationWindow, Box as GtkBox, Image, Label, Orientation};
use malus_de_common::i18n::t;
use malus_de_ui::surface::Pill;
use std::cell::RefCell;
use std::rc::Rc;

/// Ancho del aviso.
const WIDTH: i32 = 304;
/// De los bordes a los botones; los textos y el icono van `TEXT_INDENT` más adentro.
const PADDING: i32 = 16;
const TEXT_INDENT: i32 = 4;
const ICON_SIZE: i32 = 64;

pub struct Alert<'a> {
    pub title: &'a str,
    pub icon: &'a str,
    pub heading: &'a str,
    pub body: &'a str,
    pub confirm: &'a str,
    /// Sin él, el aviso solo informa.
    pub cancel: Option<&'a str>,
}

/// Lo construye sin enseñarlo. `answer` recibe la respuesta una sola vez; cerrarlo es decir que no.
pub fn build(app: &Application, alert: Alert, answer: impl FnOnce(bool) + 'static) -> ApplicationWindow {
    crate::ensure_dialog_css_loaded();
    let dialog = ApplicationWindow::builder()
        .application(app)
        .title(alert.title)
        .css_classes(["malus-confirmation-window"])
        .modal(true)
        .decorated(false)
        .resizable(false)
        .build();

    let icon = Image::from_icon_name(alert.icon);
    icon.set_pixel_size(ICON_SIZE);
    icon.set_halign(Align::Start);
    icon.set_margin_start(TEXT_INDENT);
    icon.set_margin_bottom(16);

    let label = |text: &str, class: &str, below: i32| {
        Label::builder()
            .label(text)
            .xalign(0.0)
            .wrap(true)
            // El ancho lo pone la tarjeta; sin esto, el texto la ensancharía.
            .max_width_chars(1)
            .hexpand(true)
            .margin_start(TEXT_INDENT)
            .margin_end(TEXT_INDENT)
            .margin_bottom(below)
            .css_classes([class])
            .build()
    };

    let buttons = GtkBox::builder().orientation(Orientation::Horizontal).spacing(8).homogeneous(true).build();
    let add = |text: &str, look| {
        let (pill, button) = crate::dialog_button(text, look);
        pill.set_halign(Align::Fill);
        button.set_halign(Align::Fill);
        buttons.append(&pill);
        button
    };
    let cancel = alert.cancel.map(|text| add(text, Pill::Soft));
    let confirm = add(alert.confirm, Pill::Accent);

    let card = GtkBox::builder().orientation(Orientation::Vertical).width_request(WIDTH).css_classes(["malus-empty-trash-card"]).build();
    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .margin_top(PADDING + TEXT_INDENT)
        .margin_bottom(PADDING)
        .margin_start(PADDING)
        .margin_end(PADDING)
        .build();
    content.append(&icon);
    content.append(&label(alert.heading, "malus-empty-trash-heading", 10));
    content.append(&label(alert.body, "malus-empty-trash-body", 16));
    content.append(&buttons);
    card.append(&content);
    dialog.set_child(Some(&card));

    let answer = Rc::new(RefCell::new(Some(answer)));
    if let Some(cancel) = cancel {
        let d = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
    }
    let (d, said) = (dialog.downgrade(), answer.clone());
    confirm.connect_clicked(move |_| {
        let answer = said.borrow_mut().take();
        if let Some(d) = d.upgrade() {
            d.close();
        }
        if let Some(answer) = answer {
            answer(true);
        }
    });
    dialog.connect_close_request(move |_| {
        let answer = answer.borrow_mut().take();
        if let Some(answer) = answer {
            answer(false);
        }
        gtk4::glib::Propagation::Proceed
    });
    // Esc cancela; Intro acepta, salvo con el foco en «Cancelar».
    malus_de_ui::modal::keys(&dialog, Some(&confirm));
    gtk4::prelude::GtkWindowExt::set_focus(&dialog, Some(&confirm));
    dialog
}

/// Aviso con un solo botón.
pub(crate) fn tell(app: &Application, parent: Option<&gtk4::Window>, alert: Alert) {
    let dialog = build(app, Alert { confirm: t("common.ok"), cancel: None, ..alert }, |_| {});
    dialog.set_transient_for(parent);
    dialog.present();
}

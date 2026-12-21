//! Portapapeles en la barra de menús y en el Centro de Control.
//!
//! Lee el historial que guarda `malus-de-clipboard` y le manda los comandos por su socket
//! (`malus_de_common::clipboard`): copiar otra vez un elemento o abrir su ventana.

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Image, Label, MenuButton, Orientation, Popover, Separator};
use malus_de_common::clipboard::{self, ClipboardCommand, HistoryEntry};
use malus_de_common::i18n::t;
use std::process::Command;
use tracing::warn;

/// Elementos que se leen del historial para el menú.
const MENU_ITEMS: usize = 60;
const MENU_PINNED: usize = 5;
const MENU_RECENT: usize = 8;

/// Abre la ventana del portapapeles (y arranca el gestor si no está en marcha).
pub fn open_clipboard_window() {
    if clipboard::send(&ClipboardCommand::Show).is_ok() {
        return;
    }
    let mut cmd = Command::new("malus-de-clipboard");
    cmd.arg("--show");
    malus_de_common::config::set_cursor_environment(&mut cmd);
    if let Err(err) = cmd.spawn() {
        warn!("No se pudo abrir el portapapeles: {err}");
    }
}

/// Vista previa del último elemento copiado (subtítulo del Centro de Control).
pub fn latest_preview() -> Option<String> {
    clipboard::read_history(1).into_iter().next().map(|e| e.preview)
}

/// Icono de la barra de menús con los últimos elementos copiados.
pub fn create_clipboard_tray_button() -> MenuButton {
    let menu_btn = MenuButton::builder()
        .css_classes(["clipboard-pill", "topbar-btn"])
        .tooltip_text(t("clipboard.tray_tooltip"))
        .has_frame(false)
        .always_show_arrow(false)
        .build();
    let icon = Image::builder().icon_name("edit-paste-symbolic").pixel_size(15).build();
    menu_btn.set_child(Some(&icon));

    let popover = Popover::builder()
        .css_classes(["control-center-popover", "sound-menu-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(Align::End)
        .build();
    popover.set_offset(0, 4);
    crate::ui::theme::register_popover(&popover);

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .width_request(300)
        .spacing(4)
        .build();
    crate::ui::status_tray::set_tray_panel(&popover, &content, crate::ui::status_tray::SOUND_PANEL_PADDING);
    menu_btn.set_popover(Some(&popover));

    {
        let content = content.clone();
        popover.connect_show(move |p| fill_menu(&content, p));
    }
    menu_btn
}

fn fill_menu(content: &GtkBox, popover: &Popover) {
    while let Some(child) = content.first_child() {
        content.remove(&child);
    }
    content.append(
        &Label::builder()
            .label(t("clipboard.tray_tooltip"))
            .css_classes(["sound-menu-title"])
            .xalign(0.0)
            .margin_start(6)
            .margin_end(6)
            .build(),
    );

    let popover_c = popover.clone();
    append_history_sections(content, std::rc::Rc::new(move || popover_c.popdown()));

    content.append(
        &Separator::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["sound-menu-sep"])
            .margin_start(6)
            .margin_end(6)
            .margin_top(3)
            .build(),
    );
    let open_btn = Button::builder()
        .css_classes(["sound-menu-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .build();
    open_btn.set_child(Some(
        &Label::builder()
            .label(t("clipboard.tray_open"))
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .build(),
    ));
    crate::ui::system_menu::attach_tray_squircle_button(&open_btn, false, false, 4, 6);
    {
        let popover = popover.clone();
        open_btn.connect_clicked(move |_| {
            popover.popdown();
            open_clipboard_window();
        });
    }
    content.append(&open_btn);
}

/// Fijados y copiados recientemente (menú de la barra y subvista del Centro de Control).
/// Clic: se pega en la ventana activa; arrastrar: se suelta donde se quiera. `on_restored`
/// cierra el menú (al pegar, para devolver el foco a la ventana, y al empezar a arrastrar).
pub fn append_history_sections(content: &GtkBox, on_restored: std::rc::Rc<dyn Fn()>) {
    let entries = clipboard::read_history(MENU_ITEMS);
    let pinned: Vec<&HistoryEntry> = entries.iter().filter(|e| e.pinned).take(MENU_PINNED).collect();
    let recent: Vec<&HistoryEntry> = entries.iter().filter(|e| !e.pinned).take(MENU_RECENT).collect();

    let status = Label::builder()
        .css_classes(["cc-item-subtitle"])
        .xalign(0.0)
        .wrap(true)
        .margin_start(6)
        .margin_end(6)
        .visible(false)
        .build();

    if entries.is_empty() {
        content.append(
            &Label::builder()
                .label(t("clipboard.tray_empty"))
                .css_classes(["cc-item-subtitle"])
                .xalign(0.0)
                .margin_start(6)
                .margin_end(6)
                .margin_top(2)
                .margin_bottom(4)
                .build(),
        );
    }
    for (title, list) in [(t("clipboard.tray_pinned"), &pinned), (t("clipboard.tray_recent"), &recent)] {
        if list.is_empty() {
            continue;
        }
        content.append(
            &Label::builder()
                .label(title)
                .css_classes(["sound-menu-section"])
                .xalign(0.0)
                .margin_start(6)
                .margin_end(6)
                .margin_top(4)
                .build(),
        );
        for entry in list.iter() {
            content.append(&entry_row(entry, on_restored.clone(), &status));
        }
    }
    content.append(&status);
}

fn entry_row(entry: &HistoryEntry, on_restored: std::rc::Rc<dyn Fn()>, status: &Label) -> Button {
    let row_btn = Button::builder()
        .css_classes(["sound-menu-device-row"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .tooltip_text(entry.preview.chars().take(400).collect::<String>())
        .build();
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .valign(Align::Center)
        .hexpand(true)
        .build();
    let circle = GtkBox::builder()
        .width_request(24)
        .height_request(24)
        .valign(Align::Center)
        .css_classes(["sound-menu-device-circle"])
        .build();
    circle.append(
        &Image::builder()
            .icon_name(entry.kind.icon_name())
            .pixel_size(12)
            .width_request(24)
            .height_request(24)
            .halign(Align::Center)
            .valign(Align::Center)
            .build(),
    );
    row.append(&circle);
    row.append(
        &Label::builder()
            .label(&entry.preview)
            .css_classes(["sound-menu-device-name"])
            .xalign(0.0)
            .hexpand(true)
            .single_line_mode(true)
            .max_width_chars(34)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build(),
    );
    row_btn.set_child(Some(&row));
    crate::ui::system_menu::attach_tray_squircle_button(&row_btn, false, false, 2, 6);

    let id = entry.id;
    malus_de_common::clipboard::drag::attach(&row_btn, id, Some(on_restored.clone()));
    let status = status.clone();
    row_btn.connect_clicked(move |_| match clipboard::send(&ClipboardCommand::Paste { id }) {
        Ok(()) => on_restored(),
        Err(err) => {
            warn!("No se pudo pedir el elemento {id} al portapapeles: {err}");
            status.set_label(t("clipboard.tray_not_running"));
            status.set_visible(true);
        }
    });
    row_btn
}

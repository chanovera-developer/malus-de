//! El menú Teclado de la barra: la fuente de entrada activa y las demás elegidas en Ajustes.

use crate::ui::branches_menu::{create_divider, spawn_settings_panel};
use crate::ui::system_menu::create_menu_item_widget;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Image, Label, MenuButton, Orientation, Popover};
use malus_de_common::config::{InputConfig, KeyboardPrefsConfig};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{IpcClient, IpcMessage};
use std::rc::Rc;

pub fn create_button() -> (MenuButton, Rc<dyn Fn()>) {
    let badge = Label::builder().css_classes(["input-source-badge"]).build();
    let button = MenuButton::builder()
        .css_classes(["network-pill", "topbar-btn"])
        .has_frame(false)
        .always_show_arrow(false)
        .child(&badge)
        .build();
    let popover = Popover::builder()
        .css_classes(["malus-popover-menu"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(Align::End)
        .build();
    crate::ui::theme::register_popover(&popover);
    let content = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).build();
    malus_de_ui::popover::set_content(&popover, &content);
    popover.set_offset(0, 4);
    button.set_popover(Some(&popover));
    // Se rehace al abrirlo: las fuentes cambian en Ajustes.
    popover.connect_show(move |popover| fill(popover, &content));

    let shown = button.clone();
    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        let source = InputConfig::load().input_source();
        badge.set_label(&source.badge());
        shown.set_tooltip_text(Some(&source.display_name()));
    });
    refresh();
    (button, refresh)
}

fn fill(popover: &Popover, content: &GtkBox) {
    while let Some(old) = content.first_child() {
        content.remove(&old);
    }
    let input = InputConfig::load();
    let active = input.input_source();
    for source in KeyboardPrefsConfig::load().input_sources(&input) {
        let (row, label) = create_menu_item_widget(None, &source.display_name(), None, false);
        if let Some(line) = label.parent().and_downcast::<GtkBox>() {
            line.prepend(&Label::builder().label(source.badge()).css_classes(["input-source-badge"]).build());
            line.prepend(
                &Image::builder()
                    .icon_name("object-select-symbolic")
                    .pixel_size(12)
                    .width_request(14)
                    .valign(Align::Center)
                    .opacity(if source == active { 1.0 } else { 0.0 })
                    .css_classes(["menu-item-icon"])
                    .build(),
            );
        }
        on_click(&row, popover, move || {
            let message = IpcMessage::SetKeyboardLayout {
                layout: source.layout.clone(),
                variant: source.variant.clone(),
            };
            if let Err(err) = IpcClient::send_command(message) {
                tracing::warn!("no se pudo cambiar la fuente de entrada: {err}");
            }
        });
        content.append(&row);
    }
    content.append(&create_divider());
    let (emoji, _) = create_menu_item_widget(None, t("tray.input_emoji"), None, false);
    on_click(&emoji, popover, || {
        let _ = IpcClient::send_command(IpcMessage::ToggleEmojiPicker);
    });
    content.append(&emoji);
    content.append(&create_divider());
    let (settings, _) = create_menu_item_widget(None, t("tray.input_settings"), None, false);
    on_click(&settings, popover, || spawn_settings_panel("keyboard"));
    content.append(&settings);
    crate::ui::theme::apply_theme_to_popover(popover, crate::ui::theme::is_dark_mode_enabled());
}

fn on_click(row: &Button, popover: &Popover, run: impl Fn() + 'static) {
    let popover = popover.clone();
    row.connect_clicked(move |_| {
        popover.popdown();
        run();
    });
}

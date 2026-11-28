use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Label, Orientation};
use malus_de_common::i18n::{t, tf};

pub struct StatusBar {
    container: GtkBox,
    items_label: Label,
    free_space_label: Label,
}

impl StatusBar {
    pub fn new() -> Self {
        let container = GtkBox::new(Orientation::Horizontal, 12);
        container.add_css_class("branches-statusbar");

        let items_label = Label::builder()
            .label(&tf("branches.status.items_count", &[("count", "0")]))
            .halign(Align::Start)
            .hexpand(true)
            .build();

        let free_space_label = Label::builder().label("").halign(Align::End).build();

        container.append(&items_label);
        container.append(&free_space_label);

        Self {
            container,
            items_label,
            free_space_label,
        }
    }

    pub fn widget(&self) -> &GtkBox {
        &self.container
    }

    pub fn update(&self, total_items: usize, selected_items: usize, free_space_str: &str) {
        if selected_items > 0 {
            self.items_label.set_label(&tf(
                "branches.status.items_selected",
                &[
                    ("selected", &selected_items.to_string()),
                    ("total", &total_items.to_string()),
                ],
            ));
        } else if total_items == 1 {
            self.items_label.set_label(t("branches.status.item_one"));
        } else {
            self.items_label.set_label(&tf(
                "branches.status.items_count",
                &[("count", &total_items.to_string())],
            ));
        }

        self.free_space_label.set_label(free_space_str);
    }
}

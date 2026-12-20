use gtk4::prelude::*;
use gtk4::{Align, CenterBox, Label, Orientation, Scale};
use malus_de_common::config::BranchesConfig;
use malus_de_common::i18n::{t, tf};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub struct StatusBar {
    container: CenterBox,
    status_label: Label,
    zoom_scale: Scale,
    syncing_zoom: Rc<Cell<bool>>,
    on_icon_size_changed: Rc<RefCell<Option<Rc<dyn Fn(u32)>>>>,
}

pub(crate) fn format_status_text(
    total_items: usize,
    selected_items: usize,
    free_space_str: &str,
) -> String {
    let count_part = if selected_items == 1 {
        tf(
            "branches.status.item_selected",
            &[
                ("selected", "1"),
                ("total", &total_items.to_string()),
            ],
        )
    } else if selected_items > 1 {
        tf(
            "branches.status.items_selected",
            &[
                ("selected", &selected_items.to_string()),
                ("total", &total_items.to_string()),
            ],
        )
    } else if total_items == 1 {
        t("branches.status.item_one").to_string()
    } else {
        tf(
            "branches.status.items_count",
            &[("count", &total_items.to_string())],
        )
    };

    let free = free_space_str.trim();
    if free.is_empty() {
        count_part
    } else {
        format!("{count_part}, {free}")
    }
}

impl StatusBar {
    pub fn new(initial_icon_size: u32) -> Self {
        let container = CenterBox::new();
        container.add_css_class("branches-statusbar");
        container.set_hexpand(true);
        container.set_vexpand(false);

        let status_label = Label::builder()
            .label(format_status_text(0, 0, ""))
            .halign(Align::Center)
            .valign(Align::Center)
            .css_classes(["branches-status-label"])
            .build();
        container.set_center_widget(Some(&status_label));

        let zoom_scale = Scale::with_range(
            Orientation::Horizontal,
            BranchesConfig::MIN_ICON_SIZE as f64,
            BranchesConfig::MAX_ICON_SIZE as f64,
            4.0,
        );
        malus_de_ui::range::style(&zoom_scale);
        zoom_scale.add_css_class("branches-status-zoom-scale");
        zoom_scale.set_draw_value(false);
        zoom_scale.set_halign(Align::End);
        zoom_scale.set_valign(Align::Center);
        zoom_scale.set_width_request(76);
        zoom_scale.set_value(
            initial_icon_size.clamp(
                BranchesConfig::MIN_ICON_SIZE,
                BranchesConfig::MAX_ICON_SIZE,
            ) as f64,
        );
        container.set_end_widget(Some(&zoom_scale));

        let syncing_zoom = Rc::new(Cell::new(false));
        let on_icon_size_changed: Rc<RefCell<Option<Rc<dyn Fn(u32)>>>> =
            Rc::new(RefCell::new(None));

        {
            let syncing_ref = syncing_zoom.clone();
            let cb_slot = on_icon_size_changed.clone();
            let last_emitted = Cell::new(initial_icon_size);
            zoom_scale.connect_value_changed(move |scale| {
                if syncing_ref.get() {
                    return;
                }
                let size = (scale.value().round() as u32).clamp(
                    BranchesConfig::MIN_ICON_SIZE,
                    BranchesConfig::MAX_ICON_SIZE,
                );
                if last_emitted.replace(size) == size {
                    return;
                }
                if let Some(cb) = cb_slot.borrow().as_ref().cloned() {
                    cb(size);
                }
            });
        }

        Self {
            container,
            status_label,
            zoom_scale,
            syncing_zoom,
            on_icon_size_changed,
        }
    }

    pub fn widget(&self) -> &CenterBox {
        &self.container
    }

    pub fn connect_icon_size_changed<F: Fn(u32) + 'static>(&self, cb: F) {
        *self.on_icon_size_changed.borrow_mut() = Some(Rc::new(cb));
    }

    pub fn set_icon_size_value(&self, size: u32) {
        let clamped = size.clamp(
            BranchesConfig::MIN_ICON_SIZE,
            BranchesConfig::MAX_ICON_SIZE,
        ) as f64;
        if (self.zoom_scale.value() - clamped).abs() < 0.5 {
            return;
        }
        self.syncing_zoom.set(true);
        self.zoom_scale.set_value(clamped);
        self.syncing_zoom.set(false);
    }

    pub fn set_zoom_visible(&self, visible: bool) {
        self.zoom_scale.set_visible(visible);
    }

    pub fn update(&self, total_items: usize, selected_items: usize, free_space_str: &str) {
        self.status_label
            .set_label(&format_status_text(total_items, selected_items, free_space_str));
    }

    pub fn set_custom_text(&self, text: &str) {
        self.status_label.set_label(text);
    }
}

#[cfg(test)]
mod tests {
    use super::format_status_text;

    #[test]
    fn formats_macos_style_status_bar_text() {
        let none_sel = format_status_text(11, 0, "189.91 GB disponible(s)");
        assert!(none_sel.contains("11") && none_sel.ends_with(", 189.91 GB disponible(s)"));

        let one_sel = format_status_text(11, 1, "189.95 GB disponible(s)");
        assert!(one_sel.contains("1") && one_sel.contains("11") && one_sel.ends_with(", 189.95 GB disponible(s)"));

        let no_free = format_status_text(1, 0, "");
        assert!(!no_free.contains(','));
    }
}

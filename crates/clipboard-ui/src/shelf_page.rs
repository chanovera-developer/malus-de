//! La página de la bandeja de paso, y sus ajustes.

use std::cell::Cell;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{glib, Align, Box as GtkBox, Image, Label, Orientation, Overlay, Stack};
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{send_ipc_message, IpcMessage};
use malus_de_common::shelf::{ShelfConfig, ShelfReveal};
use malus_de_shelf::{bar::action_bar, drag::drop_target, grid::Grid, hub::hub};
use malus_de_ui::list;
use malus_de_ui::select::Select;
use malus_de_ui::sidebar_window::SidebarWindow;
use malus_de_ui::surface;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::tokens::{accent, radius, Rgba};
use tracing::error;

const INSET: i32 = 8;

pub struct ShelfPage {
    root: Overlay,
    grid: Rc<Grid>,
    foot: GtkBox,
    /// Pone al día lo que se ve cuando no hay nada, y la cuenta.
    update: Rc<dyn Fn()>,
}

impl ShelfPage {
    pub fn new() -> Self {
        let grid = Grid::new();
        let page = GtkBox::builder().orientation(Orientation::Vertical).margin_start(INSET).margin_end(INSET).margin_bottom(16).build();
        page.append(grid.widget());

        let empty = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(8)
            .valign(Align::Center)
            .halign(Align::Center)
            .vexpand(true)
            .css_classes(["clip-empty"])
            .build();
        empty.append(&Image::builder().icon_name(malus_de_shelf::ICON).pixel_size(48).css_classes(["clip-empty-icon"]).build());
        let title = Label::builder().css_classes(["clip-empty-title"]).build();
        empty.append(&title);
        let detail = Label::builder().css_classes(["clip-empty-detail"]).wrap(true).justify(gtk4::Justification::Center).max_width_chars(46).build();
        empty.append(&detail);

        let stack = Stack::builder().vexpand(true).build();
        stack.add_named(&SidebarWindow::scrolled_page(&page), Some("items"));
        stack.add_named(&empty, Some("empty"));

        // Lo que se puede hacer con lo elegido, y cuántos hay.
        let count = Label::builder().css_classes(["clip-footer-label"]).hexpand(true).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build();
        let show = malus_de_ui::button::soft(t("shelf.open_shelf"));
        show.set_valign(Align::Center);
        show.connect_clicked(|_| {
            if let Err(err) = send_ipc_message(&IpcMessage::ToggleShelf) {
                error!("No se pudo sacar el estante: {err}");
            }
        });
        let target = grid.clone();
        let foot = GtkBox::builder().spacing(10).build();
        foot.append(&count);
        foot.append(&action_bar(Rc::new(move || target.selected_or_all())));
        foot.append(&show);

        let hover = Rc::new(Cell::new(false));
        let lit = hover.clone();
        let (root, back) = surface::backdrop(&stack, radius::CARD, move |_| {
            if lit.get() { accent().with_alpha(0.10) } else { Rgba::new(0.0, 0.0, 0.0, 0.0) }
        });
        root.add_css_class("shelf-drop");
        root.add_controller(drop_target(
            move |on| {
                hover.set(on);
                back.queue_draw();
            },
            |_| {},
        ));

        let update = {
            let (grid, stack, count) = (Rc::downgrade(&grid), stack.downgrade(), count.downgrade());
            move || {
                let Some(((grid, stack), count)) = grid.upgrade().zip(stack.upgrade()).zip(count.upgrade()) else { return };
                let hub = hub();
                let all = hub.items().len();
                stack.set_visible_child_name(if grid.is_empty() { "empty" } else { "items" });
                let nothing_found = all > 0;
                title.set_label(t(if nothing_found { "clipboard.no_results_title" } else { "shelf.title" }));
                detail.set_label(t(if nothing_found { "clipboard.no_results_detail" } else { "shelf.page_hint" }));
                count.set_label(&hub.notice().unwrap_or_else(|| match all {
                    0 => String::new(),
                    1 => t("shelf.count_one").to_string(),
                    n => tf("shelf.count", &[("count", &n.to_string())]),
                }));
            }
        };
        let update: Rc<dyn Fn()> = Rc::new(update);
        update();
        // Después de la cuadrícula, que se ha apuntado antes.
        let changed = update.clone();
        hub().connect_changed(&root, move || changed());
        Self { root, grid, foot, update }
    }

    pub fn widget(&self) -> &Overlay {
        &self.root
    }

    /// El pie de la ventana mientras se ve esta página.
    pub fn foot(&self) -> &GtkBox {
        &self.foot
    }

    pub fn set_query(&self, query: &str) {
        self.grid.set_query(query);
        (self.update)();
    }

    pub fn remove_selected(&self) {
        let ids: Vec<u64> = self.grid.selected().iter().map(|i| i.id).collect();
        if !ids.is_empty() {
            hub().remove(ids);
        }
    }
}

fn save(change: impl FnOnce(&mut ShelfConfig)) {
    if let Err(err) = ShelfConfig::edit(change) {
        error!("No se pudo guardar la preferencia de la bandeja de paso: {err}");
    }
}

fn switch(on: bool, set: fn(&mut ShelfConfig, bool)) -> MacSwitch {
    let switch = MacSwitch::new(on);
    switch.connect_state_set(move |_, active| {
        save(|cfg| set(cfg, active));
        glib::Propagation::Proceed
    });
    switch
}

/// Sus preferencias, para la página de ajustes.
pub fn settings_card() -> GtkBox {
    let cfg = ShelfConfig::load();
    let options = [ShelfReveal::Shake, ShelfReveal::Drag, ShelfReveal::Never];
    let names = [t("shelf.reveal_shake"), t("shelf.reveal_drag"), t("shelf.reveal_never")];
    let at = options.iter().position(|o| *o == cfg.reveal).unwrap_or(0);
    let reveal = Select::new(&names, at as u32);
    reveal.connect_changed(move |i| {
        if let Some(option) = options.get(i as usize).copied() {
            save(|cfg| cfg.reveal = option);
        }
    });
    let keep = switch(cfg.keep_dragged, |cfg, on| cfg.keep_dragged = on);
    let daily = switch(cfg.empty_daily, |cfg, on| cfg.empty_daily = on);
    let card = list::section(
        radius::CARD,
        &[
            list::row(t("shelf.reveal"), Some(t("shelf.reveal_detail")), reveal.widget()),
            list::row(t("shelf.keep_dragged"), Some(t("shelf.keep_dragged_detail")), keep.widget()),
            list::row(t("shelf.empty_daily"), Some(t("shelf.empty_daily_detail")), daily.widget()),
        ],
    );
    let group = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).margin_top(10).build();
    group.append(&Label::builder().label(t("shelf.settings_title")).xalign(0.0).css_classes(["clip-settings-heading"]).build());
    group.append(&card);
    group
}

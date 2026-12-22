//! El menú de un `DropDown` de GTK con el aspecto de los demás menús de Malus: cristal del
//! compositor, y filas con `✓` y resaltado de acento (squircle, sin animación).
//!
//! GTK arma ese menú por dentro, así que no puede usar [`crate::popover`]: aquí se viste el suyo.

use crate::tokens::concentric_radius;
use crate::{bubble, paint, shape, surface};
use gtk4::prelude::*;
use gtk4::{glib, Box as GtkBox, DrawingArea, DropDown, Label, ListItem, Orientation, Popover};
use gtk4::{SignalListItemFactory, StateFlags, StringObject};
use std::cell::RefCell;
use std::rc::Rc;

/// Da el aspecto de los menús de Malus al menú de `dropdown`, cuyo modelo tiene que ser una
/// `StringList` (o cualquier otro de `StringObject`). El botón no cambia.
pub fn style(dropdown: &DropDown) {
    crate::style::ensure();
    dropdown.set_list_factory(Some(&row_factory(dropdown)));
    let Some(popover) = popover(dropdown) else { return };
    popover.add_css_class("mui-dropdown");
    popover.connect_show(|pop| {
        set_css_class(pop, "mui-dark", malus_de_common::config::is_dark_mode_active());
        let glass = bubble::request_compositor_glass(pop, bubble::body_radius());
        // Sin el cristal, el menú conserva el relleno de la hoja del sistema.
        set_css_class(pop, "mui-glass", glass);
    });
}

/// El popover interno de un `DropDown`.
fn popover(dropdown: &DropDown) -> Option<Popover> {
    let mut child = dropdown.first_child();
    while let Some(c) = child {
        match c.downcast::<Popover>() {
            Ok(pop) => return Some(pop),
            Err(c) => child = c.next_sibling(),
        }
    }
    None
}

fn set_css_class(widget: &impl IsA<gtk4::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

/// Filas como las de [`crate::select::Menu`].
fn row_factory(dropdown: &DropDown) -> SignalListItemFactory {
    /// La `✓` de cada fila y la fila a la que pertenece.
    type Checks = Rc<RefCell<Vec<(glib::WeakRef<ListItem>, glib::WeakRef<Label>)>>>;

    let checks: Checks = Rc::default();
    let factory = SignalListItemFactory::new();
    let setup_checks = checks.clone();
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<ListItem>() else { return };
        let (row, check) = build_row();
        item.set_child(Some(&row));
        let mut checks = setup_checks.borrow_mut();
        checks.retain(|(item, _)| item.upgrade().is_some());
        checks.push((item.downgrade(), check.downgrade()));
    });
    let weak = dropdown.downgrade();
    let bind_checks = checks.clone();
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<ListItem>() else { return };
        if let (Some(label), Some(text)) = (
            item.child().and_then(|row| row.last_child()).and_then(|content| content.last_child()).and_downcast::<Label>(),
            item.item().and_downcast::<StringObject>(),
        ) {
            label.set_label(&text.string());
        }
        if let Some(dropdown) = weak.upgrade() {
            update_checks(&bind_checks.borrow(), dropdown.selected());
        }
    });
    dropdown.connect_selected_notify(move |dropdown| update_checks(&checks.borrow(), dropdown.selected()));
    factory
}

fn update_checks(checks: &[(glib::WeakRef<ListItem>, glib::WeakRef<Label>)], selected: u32) {
    for (item, check) in checks {
        if let (Some(item), Some(check)) = (item.upgrade(), check.upgrade()) {
            check.set_label(if item.position() == selected { "✓" } else { "" });
        }
    }
}

/// Una fila vacía y su `✓`. El texto es el último hijo del contenido.
fn build_row() -> (gtk4::Overlay, Label) {
    use crate::select::{CHECK_WIDTH, ROW_PAD_X, ROW_PAD_Y, ROW_SPACING};
    let check = Label::builder().width_request(CHECK_WIDTH).xalign(0.5).build();
    let content = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(ROW_SPACING)
        .margin_start(ROW_PAD_X)
        .margin_end(ROW_PAD_X)
        .margin_top(ROW_PAD_Y)
        .margin_bottom(ROW_PAD_Y)
        .build();
    content.append(&check);
    content.append(&Label::builder().xalign(0.0).hexpand(true).build());

    let bg = DrawingArea::builder().can_target(false).build();
    bg.set_draw_func(|area, cr, w, h| {
        let highlighted = list_row(area).is_some_and(|row| {
            row.state_flags().intersects(StateFlags::PRELIGHT | StateFlags::ACTIVE | StateFlags::FOCUS_VISIBLE)
        });
        if highlighted {
            let (w, h) = (w as f64, h as f64);
            shape::squircle(cr, 0.0, 0.0, w, h, concentric_radius(bubble::body_radius(), bubble::BODY_PADDING, h));
            shape::fill(cr, paint::theme_accent(area));
        }
    });
    let layer = surface::layer(&bg, content.upcast_ref());
    // La fila de la lista, que es la que sabe si tiene el cursor, aparece al colocar el contenido.
    let watched = RefCell::new(None::<glib::WeakRef<gtk4::Widget>>);
    bg.connect_map(move |bg| {
        let row = list_row(bg);
        let known = watched.borrow().as_ref().and_then(|w| w.upgrade());
        if row == known {
            return;
        }
        if let Some(row) = row {
            let bg = bg.downgrade();
            row.connect_state_flags_changed(move |_, _| {
                if let Some(bg) = bg.upgrade() {
                    bg.queue_draw();
                }
            });
            watched.replace(Some(row.downgrade()));
        }
    });
    (layer, check)
}

/// La fila (`row`) de la lista en la que está `widget`.
fn list_row(widget: &impl IsA<gtk4::Widget>) -> Option<gtk4::Widget> {
    let mut parent = widget.as_ref().parent();
    while let Some(p) = parent {
        if p.css_name() == "row" {
            return Some(p);
        }
        parent = p.parent();
    }
    None
}

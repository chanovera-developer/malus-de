//! Selector emergente estilo macOS (`Select`): el botón muestra la opción elegida y un círculo
//! con `⌃⌄` (que se funde en un fondo squircle suave al pasar el cursor); el menú de cristal se
//! abre alineado encima con la opción elegida sobre el botón y una `✓`.

use crate::button::{self, Look};
use crate::glass;
use crate::popover;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    gdk, Align, Box as GtkBox, Button, DrawingArea, Label, Orientation, Popover, Separator,
    StateFlags,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Entrada de acción al final de un [`Select`], separada de las opciones elegibles.
#[derive(Clone)]
pub struct SelectAction {
    pub label: String,
    pub enabled: bool,
    pub on_activate: Rc<dyn Fn()>,
}

/// Selector emergente estilo macOS (pop-up button) compartido entre Ajustes y las apps de Malus DE.
pub struct Select {
    widget: Button,
    value: Label,
    popover: Popover,
    menu_slot: GtkBox,
    items: RefCell<Vec<String>>,
    actions: RefCell<Vec<SelectAction>>,
    hidden: RefCell<Vec<bool>>,
    separators_before: RefCell<Vec<usize>>,
    selected: Cell<u32>,
    on_changed: RefCell<Vec<Rc<dyn Fn(u32)>>>,
}

impl Select {
    pub fn new(items: &[&str], selected: u32) -> Rc<Self> {
        crate::style::ensure();

        let value = Label::builder()
            .label(items.get(selected as usize).copied().unwrap_or(""))
            .xalign(1.0)
            .margin_start(8)
            .build();

        let chevrons = DrawingArea::new();
        chevrons.set_content_width(20);
        chevrons.set_content_height(20);
        chevrons.set_valign(Align::Center);
        chevrons.set_draw_func(|area, cr, w, h| {
            let (w, h) = (w as f64, h as f64);
            let dark = glass::widget_is_dark(area);
            let fg = area.color();
            // Con el cursor encima el fondo squircle lo pinta el botón y el círculo desaparece.
            let hovered = area
                .ancestor(Button::static_type())
                .is_some_and(|b| b.is_sensitive() && b.state_flags().contains(StateFlags::PRELIGHT));
            if !hovered {
                cr.arc(w / 2.0, h / 2.0, w.min(h) / 2.0, 0.0, std::f64::consts::TAU);
                if dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
                } else {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.06);
                }
                let _ = cr.fill();
            }
            cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.85);
            cr.set_line_width(1.5);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            cr.set_line_join(gtk4::cairo::LineJoin::Round);
            let (cx, cy) = (w / 2.0, h / 2.0);
            cr.move_to(cx - 3.0, cy - 2.0);
            cr.line_to(cx, cy - 5.0);
            cr.line_to(cx + 3.0, cy - 2.0);
            cr.move_to(cx - 3.0, cy + 2.0);
            cr.line_to(cx, cy + 5.0);
            cr.line_to(cx + 3.0, cy + 2.0);
            let _ = cr.stroke();
        });

        let content = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .build();
        content.append(&value);
        content.append(&chevrons);

        let widget = Button::builder()
            .child(&content)
            .has_frame(false)
            .valign(Align::Center)
            .build();
        button::style(&widget, Look::Icon, 4, 2);

        let chev_c = chevrons.clone();
        widget.connect_state_flags_changed(move |_, _| chev_c.queue_draw());

        let menu_slot = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .build();
        let pop = Popover::builder()
            .has_arrow(false)
            .autohide(true)
            .position(gtk4::PositionType::Right)
            .child(&menu_slot)
            .build();
        popover::style(&pop);
        pop.set_parent(&widget);

        let pop_c = pop.clone();
        widget.connect_destroy(move |_| pop_c.unparent());

        let select = Rc::new(Self {
            widget,
            value,
            popover: pop,
            menu_slot,
            items: RefCell::new(items.iter().map(|s| (*s).to_string()).collect()),
            actions: RefCell::new(Vec::new()),
            hidden: RefCell::new(vec![false; items.len()]),
            separators_before: RefCell::new(Vec::new()),
            selected: Cell::new(selected),
            on_changed: RefCell::new(Vec::new()),
        });

        // El botón mantiene vivo su selector; el ciclo se rompe al destruirse el botón.
        let holder: Rc<RefCell<Option<Rc<Select>>>> = Rc::new(RefCell::new(Some(select.clone())));
        let holder_click = holder.clone();
        select.widget.connect_clicked(move |_| {
            let s = holder_click.borrow().clone();
            if let Some(s) = s {
                s.open_menu();
            }
        });
        select.widget.connect_destroy(move |_| {
            holder.borrow_mut().take();
        });

        select
    }

    pub fn widget(&self) -> &Button {
        &self.widget
    }

    /// Oculta del menú la opción `index` (sigue pudiendo mostrarse como valor actual).
    pub fn with_hidden(self: Rc<Self>, index: usize) -> Rc<Self> {
        if let Some(h) = self.hidden.borrow_mut().get_mut(index) {
            *h = true;
        }
        self
    }

    /// Dibuja un separador en el menú antes de la opción `index`.
    pub fn with_separator_before(self: Rc<Self>, index: usize) -> Rc<Self> {
        self.separators_before.borrow_mut().push(index);
        self
    }

    pub fn selected(&self) -> u32 {
        self.selected.get()
    }

    /// Sustituye las opciones y elige `selected` sin avisar a `connect_changed`.
    pub fn set_items(&self, items: Vec<String>, selected: u32) {
        let selected = selected.min(items.len().saturating_sub(1) as u32);
        self.value
            .set_label(items.get(selected as usize).map(String::as_str).unwrap_or(""));
        *self.hidden.borrow_mut() = vec![false; items.len()];
        *self.items.borrow_mut() = items;
        self.selected.set(selected);
    }

    /// Entradas de acción al final del menú (no cambian la opción elegida).
    pub fn set_actions(&self, actions: Vec<SelectAction>) {
        *self.actions.borrow_mut() = actions;
    }

    /// Cambia la opción elegida sin avisar a `connect_changed`.
    pub fn set_selected_silent(&self, index: u32) {
        let Some(label) = self.items.borrow().get(index as usize).cloned() else {
            return;
        };
        self.value.set_label(&label);
        self.selected.set(index);
    }

    pub fn set_selected(&self, index: u32) {
        let Some(label) = self.items.borrow().get(index as usize).cloned() else {
            return;
        };
        self.value.set_label(&label);
        let changed = self.selected.replace(index) != index;
        if changed {
            let cbs: Vec<_> = self.on_changed.borrow().clone();
            for cb in cbs {
                cb(index);
            }
        }
    }

    pub fn connect_changed(&self, f: impl Fn(u32) + 'static) {
        self.on_changed.borrow_mut().push(Rc::new(f));
    }

    pub fn set_sensitive(&self, sensitive: bool) {
        self.widget.set_sensitive(sensitive);
    }

    fn open_menu(self: &Rc<Self>) {
        while let Some(child) = self.menu_slot.first_child() {
            self.menu_slot.remove(&child);
        }

        let current = self.selected.get() as usize;
        let mut selected_row: Option<gtk4::Widget> = None;
        let items = self.items.borrow().clone();

        for (i, item) in items.iter().enumerate() {
            if self.hidden.borrow().get(i).copied().unwrap_or(false) {
                continue;
            }
            if self.separators_before.borrow().contains(&i) {
                self.menu_slot.append(&menu_separator());
            }
            let btn = make_menu_row(item, (i == current).then_some("✓"));
            let weak = Rc::downgrade(self);
            btn.connect_clicked(move |_| {
                if let Some(s) = weak.upgrade() {
                    s.popover.popdown();
                    s.set_selected(i as u32);
                }
            });
            if i == current {
                selected_row = Some(btn.clone().upcast());
            }
            self.menu_slot.append(&btn);
        }

        let actions: Vec<_> = self.actions.borrow().clone();
        if !actions.is_empty() {
            self.menu_slot.append(&menu_separator());
        }
        for action in actions {
            let btn = make_menu_row(&action.label, None);
            btn.set_sensitive(action.enabled);
            let weak = Rc::downgrade(self);
            let cb = action.on_activate.clone();
            btn.connect_clicked(move |_| {
                if let Some(s) = weak.upgrade() {
                    s.popover.popdown();
                }
                let cb = cb.clone();
                glib::idle_add_local_once(move || cb());
            });
            self.menu_slot.append(&btn);
        }

        // Como en macOS: el texto del menú queda alineado con el del botón y la opción elegida
        // cae justo encima del botón.
        let bh = self.widget.height().max(1);
        let (_, menu_h, _, _) = self.menu_slot.measure(Orientation::Vertical, -1);
        let mut y_sel = None;
        let mut y = 0;
        let mut child = self.menu_slot.first_child();
        while let Some(c) = child {
            let (_, h, _, _) = c.measure(Orientation::Vertical, -1);
            if selected_row.as_ref() == Some(&c) {
                y_sel = Some(y + h / 2);
            }
            y += h;
            child = c.next_sibling();
        }
        let text_x = self
            .value
            .compute_point(&self.widget, &gtk4::graphene::Point::new(0.0, 0.0))
            .map(|p| p.x() as i32)
            .unwrap_or(0);
        // Relleno de `.mui-bubble-body` (5) + relleno de fila (8) + columna de ✓ (14) + separación (6).
        let text_inset = 5 + 8 + 14 + 6;
        self.popover.set_pointing_to(Some(&gdk::Rectangle::new(
            text_x - text_inset - 1,
            bh / 2,
            1,
            1,
        )));
        let dy = y_sel.map(|ys| menu_h / 2 - ys).unwrap_or(0);
        self.popover.set_offset(0, dy);
        self.popover.popup();
    }
}

fn menu_separator() -> Separator {
    Separator::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["mui-separator"])
        .margin_top(5)
        .margin_bottom(5)
        .margin_start(8)
        .margin_end(8)
        .build()
}

fn make_menu_row(label: &str, check: Option<&str>) -> Button {
    let chk = Label::builder()
        .label(check.unwrap_or(""))
        .width_request(14)
        .xalign(0.5)
        .build();
    let txt = Label::builder()
        .label(label)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .hexpand(true)
        .build();
    row.append(&chk);
    row.append(&txt);

    let btn = Button::builder()
        .child(&row)
        .has_frame(false)
        .hexpand(true)
        .build();
    button::style(&btn, Look::MenuRow, 8, 3);
    row.set_halign(Align::Fill);
    btn
}

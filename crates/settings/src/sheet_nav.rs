//! Barra lateral de una hoja de Ajustes: filas de las que una está elegida, en el color de acento o en gris.

use crate::wifi_pane::details_sidebar_item;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Label, Orientation};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type OnSelect = Rc<dyn Fn(usize)>;

pub(crate) struct Nav {
    /// Lo que se coloca; admite otras piezas entre las filas.
    pub column: GtkBox,
    quiet: bool,
    selected: Rc<Cell<usize>>,
    items: RefCell<Vec<(Button, DrawingArea)>>,
    on_select: RefCell<Option<OnSelect>>,
}

impl Nav {
    pub fn new() -> Rc<Self> {
        Self::with(false)
    }

    /// Con la fila elegida en gris y sus iconos siempre en el color de acento.
    pub fn quiet() -> Rc<Self> {
        Self::with(true)
    }

    fn with(quiet: bool) -> Rc<Self> {
        let column = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["wifi-details-sidebar"]).build();
        Rc::new(Self { column, quiet, selected: Rc::default(), items: RefCell::default(), on_select: RefCell::default() })
    }

    /// Llama a `f` con la fila elegida.
    pub fn connect_select(&self, f: impl Fn(usize) + 'static) {
        self.on_select.replace(Some(Rc::new(f)));
    }

    /// Fila con lo que lleve delante (`leading`) y su nombre.
    pub fn add(self: &Rc<Self>, leading: Option<&gtk4::Widget>, name: &str) {
        let row = GtkBox::builder().spacing(7).build();
        if let Some(leading) = leading {
            leading.set_valign(Align::Center);
            row.append(leading);
        }
        row.append(&Label::builder().label(name).css_classes(["wifi-details-nav-label"]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build());
        let index = self.items.borrow().len();
        let (root, button, background) = details_sidebar_item(&row, 15.0, index, &self.selected, self.quiet);
        let nav = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(nav) = nav.upgrade() {
                nav.select(index);
            }
        });
        self.column.append(&root);
        self.items.borrow_mut().push((button, background));
    }

    pub fn clear(&self) {
        while let Some(child) = self.column.first_child() {
            self.column.remove(&child);
        }
        self.items.borrow_mut().clear();
    }

    pub fn selected(&self) -> usize {
        self.selected.get()
    }

    pub fn select(&self, index: usize) {
        self.selected.set(index);
        for (i, (button, background)) in self.items.borrow().iter().enumerate() {
            if i == index && !self.quiet {
                button.add_css_class("selected");
            } else {
                button.remove_css_class("selected");
            }
            background.queue_draw();
        }
        let on_select = self.on_select.borrow().clone();
        if let Some(on_select) = on_select {
            on_select(index);
        }
    }
}

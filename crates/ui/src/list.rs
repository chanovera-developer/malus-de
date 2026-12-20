//! Listas: con selección ([`style`], [`append`]) y agrupadas en tarjeta ([`Grouped`]), y el
//! «copiar al hacer clic» de sus valores ([`copy_on_click`]).

use crate::paint;
use crate::surface;
use crate::tokens::{alpha, radius, Rgba};
use gtk4::prelude::*;
use gtk4::{glib, Box as GtkBox, Label, ListBox, ListBoxRow, Orientation, Overlay, Separator, StateFlags};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// Prepara `list` para filas con selección squircle: filas de GTK transparentes, texto de la
/// seleccionada en el color sobre acento cuando la lista tiene el foco, y repintado de las
/// filas al ganar o perder el foco. Las filas se añaden con [`append`].
pub fn style(list: &ListBox) {
    crate::style::ensure();
    list.add_css_class("mui-list");
    list.connect_state_flags_changed(|list, _| {
        let mut child = list.first_child();
        while let Some(row) = child {
            if let Some(bg) = row.first_child().and_downcast::<Overlay>().and_then(|o| o.child()) {
                bg.queue_draw();
            }
            child = row.next_sibling();
        }
    });
}

/// Añade `content` a una lista de [`style`] con el fondo de la fila: gris tenue con el ratón
/// encima; seleccionada, gris (o el acento si la lista tiene el foco).
pub fn append(list: &ListBox, content: &impl IsA<gtk4::Widget>) -> ListBoxRow {
    let (root, bg) = surface::backdrop(content, radius::ROW, |area| {
        let none = Rgba::new(0.0, 0.0, 0.0, 0.0);
        let Some(row) = area.ancestor(ListBoxRow::static_type()) else { return none };
        let flags = row.state_flags();
        if flags.contains(StateFlags::SELECTED) {
            let focused = row.parent().is_some_and(|l| l.state_flags().contains(StateFlags::FOCUS_WITHIN));
            return if focused { crate::tokens::accent() } else { paint::foreground(area).with_alpha(alpha::ROW_SELECTED) };
        }
        if flags.contains(StateFlags::PRELIGHT) {
            return paint::foreground(area).with_alpha(alpha::ROW_HOVER);
        }
        none
    });
    let row = ListBoxRow::builder().child(&root).build();
    // Selección y «ratón encima» cambian en la fila de GTK, no en el contenido.
    row.connect_state_flags_changed(move |_, _| bg.queue_draw());
    list.append(&row);
    row
}

/// Lista agrupada en una tarjeta squircle, con un separador entre filas (al estilo de los
/// ajustes de macOS). `root` es lo que se coloca; las filas se añaden con [`Grouped::append`].
pub struct Grouped {
    pub root: Overlay,
    body: GtkBox,
    inset: i32,
}

impl Grouped {
    /// Tarjeta de radio `radius` (normalmente [`radius::CARD`]); `border` pone el filo de
    /// 1 px. Los separadores quedan a `inset` píxeles de los lados.
    pub fn new(radius: f64, border: bool, inset: i32) -> Self {
        crate::style::ensure();
        let body = GtkBox::new(Orientation::Vertical, 0);
        let root = surface::card(&body, radius, alpha::CARD, if border { alpha::CARD_BORDER } else { 0.0 });
        Self { root, body, inset }
    }

    /// Añade una fila (con su separador si no es la primera).
    pub fn append(&self, row: &impl IsA<gtk4::Widget>) {
        if self.body.first_child().is_some() {
            let sep = Separator::builder().css_classes(["mui-separator"]).build();
            sep.set_margin_start(self.inset);
            sep.set_margin_end(self.inset);
            self.body.append(&sep);
        }
        self.body.append(row);
    }

    /// La caja vertical de las filas, para quien necesite más que [`Grouped::append`].
    pub fn body(&self) -> &GtkBox {
        &self.body
    }
}

/// Cuánto se ve la cápsula «Copiado».
pub const COPIED_FOR: Duration = Duration::from_millis(1400);

/// Hace que `value` copie al hacer clic: llama a `on_copy` y, durante [`COPIED_FOR`], cambia
/// el valor por una cápsula gris con `copied_text`. Devuelve la caja que hay que colocar.
pub fn copy_on_click(value: &impl IsA<gtk4::Widget>, copied_text: &str, on_copy: impl Fn() + 'static) -> GtkBox {
    crate::style::ensure();
    let holder = GtkBox::builder().halign(gtk4::Align::End).valign(gtk4::Align::Center).build();
    let pill = Label::builder().label(copied_text).visible(false).css_classes(["mui-copied-pill"]).build();
    holder.append(&pill);
    holder.append(value);
    holder.set_cursor_from_name(Some("pointer"));
    let click = gtk4::GestureClick::new();
    let (value, pill) = (value.as_ref().downgrade(), pill.downgrade());
    let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    click.connect_released(move |_, _, _, _| {
        on_copy();
        let (Some(value), Some(pill)) = (value.upgrade(), pill.upgrade()) else { return };
        value.set_visible(false);
        pill.set_visible(true);
        if let Some(id) = timer.borrow_mut().take() {
            id.remove();
        }
        let (value, pill, slot) = (value.downgrade(), pill.downgrade(), timer.clone());
        let id = glib::timeout_add_local_once(COPIED_FOR, move || {
            slot.borrow_mut().take();
            if let (Some(value), Some(pill)) = (value.upgrade(), pill.upgrade()) {
                pill.set_visible(false);
                value.set_visible(true);
            }
        });
        *timer.borrow_mut() = Some(id);
    });
    holder.add_controller(click);
    holder
}

//! Listas: con selección ([`style`], [`append`], [`selectable_row`]) y agrupadas en tarjeta ([`Grouped`],
//! [`section`]) con sus filas ([`row`], [`value_row`]), y el «copiar al hacer clic» de sus
//! valores ([`copy_on_click`]).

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

/// Añade `content` a una lista de [`style`] con el fondo de la fila ([`selectable_row`]).
pub fn append(list: &ListBox, content: &impl IsA<gtk4::Widget>) -> ListBoxRow {
    let row = selectable_row(content);
    list.append(&row);
    row
}

/// Fila de una lista de [`style`] con `content` y el fondo de la fila: gris tenue con el ratón
/// encima; seleccionada, gris (o el acento si la lista tiene el foco). Para añadirla luego uno
/// mismo; si no, [`append`].
pub fn selectable_row(content: &impl IsA<gtk4::Widget>) -> ListBoxRow {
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
    row
}

/// Lista agrupada en una tarjeta squircle, con un separador entre filas (al estilo de los
/// ajustes de macOS). `root` es lo que se coloca; las filas se añaden con [`Grouped::append`].
pub struct Grouped {
    pub root: Overlay,
    body: GtkBox,
    inset: i32,
}

/// Sangría de una fila de [`indent`], y del separador entre dos filas sangradas.
pub const INDENT: i32 = 40;
/// Margen derecho del separador entre dos filas sangradas (el relleno de la fila).
const INDENTED_SEPARATOR_END: i32 = 10;

impl Grouped {
    /// Tarjeta de radio `radius` (normalmente [`radius::CARD`]); `border` pone el filo de
    /// 1 px. Los separadores quedan a `inset` píxeles de los lados.
    pub fn new(radius: f64, border: bool, inset: i32) -> Self {
        crate::style::ensure();
        let body = GtkBox::new(Orientation::Vertical, 0);
        let root = surface::card(&body, radius, alpha::CARD, if border { alpha::CARD_BORDER } else { 0.0 });
        Self { root, body, inset }
    }

    /// Lista agrupada sobre la tarjeta de sección de Ajustes ([`surface::section_card`], que
    /// se tiñe de acento con «Teñir el panel de contenido»), con separadores a 12 px.
    pub fn section(radius: f64) -> Self {
        crate::style::ensure();
        let body = GtkBox::new(Orientation::Vertical, 0);
        let root = surface::section_card(&body, radius);
        Self { root, body, inset: 12 }
    }

    /// Añade una fila, con un separador delante si no es la primera. El separador se oculta
    /// con la fila (filas que dependen de una opción) y, entre dos filas sangradas
    /// ([`indent`]), empieza en la sangría.
    pub fn append(&self, row: &impl IsA<gtk4::Widget>) {
        let row = row.as_ref();
        if let Some(prev) = self.body.last_child() {
            let sep = Separator::builder().css_classes(["mui-separator"]).build();
            let indented = row.has_css_class(INDENTED) && prev.has_css_class(INDENTED);
            sep.set_margin_start(if indented { INDENT } else { self.inset });
            sep.set_margin_end(if indented { INDENTED_SEPARATOR_END } else { self.inset });
            row.bind_property("visible", &sep, "visible").sync_create().build();
            self.body.append(&sep);
        }
        self.body.append(row);
    }

    /// La caja vertical de las filas, para quien necesite más que [`Grouped::append`].
    pub fn body(&self) -> &GtkBox {
        &self.body
    }
}

/// Tarjeta de sección de Ajustes con `rows` separadas ([`Grouped::section`]), de una vez.
pub fn section(radius: f64, rows: &[impl IsA<gtk4::Widget>]) -> Overlay {
    let group = Grouped::section(radius);
    for row in rows {
        group.append(row);
    }
    group.root
}

/// Clase de una fila sangrada.
const INDENTED: &str = "mui-row-indented";

/// Fila vacía de lista agrupada (`box.mui-row`: 36 px de alto con texto de 13 px), para
/// llenarla a mano.
pub fn empty_row() -> GtkBox {
    crate::style::ensure();
    GtkBox::builder().orientation(Orientation::Horizontal).spacing(16).css_classes(["mui-row"]).build()
}

/// Fila «título … control»: título, subtítulo opcional debajo (gris, 11 px) y `control` a la
/// derecha, arriba si hay subtítulo y centrado si no.
pub fn row(title: &str, subtitle: Option<&str>, control: &impl IsA<gtk4::Widget>) -> GtkBox {
    let row = empty_row();
    let text = GtkBox::builder().orientation(Orientation::Vertical).spacing(3).hexpand(true).valign(gtk4::Align::Center).build();
    text.append(&Label::builder().label(title).css_classes(["mui-row-title"]).xalign(0.0).wrap(true).build());
    if let Some(sub) = subtitle {
        text.append(&Label::builder().label(sub).css_classes(["mui-row-subtitle"]).xalign(0.0).wrap(true).max_width_chars(60).build());
    }
    let control = control.as_ref();
    control.set_valign(if subtitle.is_some() { gtk4::Align::Start } else { gtk4::Align::Center });
    row.append(&text);
    row.append(control);
    row
}

/// Fila «clave … valor» con el valor gris, a la derecha y seleccionable. Devuelve también la
/// etiqueta del valor, para cambiarlo.
pub fn value_row(title: &str, value: &str) -> (GtkBox, Label) {
    let row = empty_row();
    row.append(&Label::builder().label(title).css_classes(["mui-row-title"]).xalign(0.0).hexpand(true).build());
    let val = Label::builder()
        .label(value)
        .css_classes(["mui-row-value"])
        .xalign(1.0)
        .selectable(true)
        .wrap(true)
        .justify(gtk4::Justification::Right)
        .build();
    row.append(&val);
    (row, val)
}

/// Sangra `row` como subopción de la de encima.
pub fn indent(row: &impl IsA<gtk4::Widget>) {
    row.as_ref().add_css_class(INDENTED);
}

/// Cuánto se ve la cápsula «Copiado».
pub const COPIED_FOR: Duration = Duration::from_millis(1400);

/// Hace que `value` copie al hacer clic: llama a `on_copy` y, durante [`COPIED_FOR`], cambia
/// el valor por una cápsula gris con `copied_text`. Devuelve la caja que hay que colocar, que
/// no cambia de tamaño al copiar: el ratón sigue encima.
pub fn copy_on_click(value: &impl IsA<gtk4::Widget>, copied_text: &str, on_copy: impl Fn() + 'static) -> GtkBox {
    crate::style::ensure();
    let holder = GtkBox::builder().halign(gtk4::Align::End).valign(gtk4::Align::Center).build();
    let pill = Label::builder().label(copied_text).halign(gtk4::Align::End).css_classes(["mui-copied-pill"]).build();
    let stack = gtk4::Stack::builder().hhomogeneous(true).vhomogeneous(true).build();
    value.set_halign(gtk4::Align::End);
    stack.add_child(value);
    stack.add_child(&pill);
    holder.append(&stack);
    holder.set_cursor_from_name(Some("pointer"));
    let click = gtk4::GestureClick::new();
    let (value, stack) = (value.as_ref().downgrade(), stack.downgrade());
    let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    click.connect_released(move |_, _, _, _| {
        on_copy();
        let Some(shown) = stack.upgrade() else { return };
        shown.set_visible_child(&pill);
        if let Some(id) = timer.borrow_mut().take() {
            id.remove();
        }
        let (value, stack, slot) = (value.clone(), stack.clone(), timer.clone());
        let id = glib::timeout_add_local_once(COPIED_FOR, move || {
            slot.borrow_mut().take();
            if let (Some(value), Some(stack)) = (value.upgrade(), stack.upgrade()) {
                stack.set_visible_child(&value);
            }
        });
        *timer.borrow_mut() = Some(id);
    });
    holder.add_controller(click);
    holder
}

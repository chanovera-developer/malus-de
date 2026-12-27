//! Control segmentado de macOS («Por app | Por categoría»): una pista gris con todas las opciones a
//! la vista y la elegida en color de acento.

use crate::tokens::radius;
use crate::{paint, surface};
use gtk4::prelude::*;
use gtk4::{Button, Label, Overlay};
use std::cell::Cell;
use std::rc::Rc;

const HEIGHT: i32 = 24;

/// Una opción por texto de `items`, todas igual de anchas. `on_change` recibe el índice de la nueva.
pub fn new(items: &[&str], selected: usize, on_change: impl Fn(usize) + 'static) -> Overlay {
    with_setter(items, selected, on_change).0
}

/// Como [`new`], con una función que cambia la elegida sin avisar a `on_change`: para cuando el valor
/// cambia fuera del control. Un índice sin opción (`usize::MAX`) las deja todas sin elegir.
pub fn with_setter(
    items: &[&str],
    selected: usize,
    on_change: impl Fn(usize) + 'static,
) -> (Overlay, Rc<dyn Fn(usize)>) {
    let row = gtk4::Box::builder().homogeneous(true).height_request(HEIGHT).build();
    let (track, _) = surface::backdrop(&row, radius::BUTTON, |area| paint::foreground(area).with_alpha(0.08));
    let selected = Rc::new(Cell::new(selected));
    let select: Rc<dyn Fn(usize)> = {
        let (selected, row) = (selected.clone(), row.downgrade());
        Rc::new(move |index| {
            selected.set(index);
            if let Some(row) = row.upgrade() {
                mark(&row, index);
            }
        })
    };
    let on_change = Rc::new(on_change);
    for (index, text) in items.iter().enumerate() {
        let button = Button::builder().child(&Label::new(Some(text))).css_classes(["mui-button", "mui-segment"]).build();
        let state = selected.clone();
        let (segment, area) = surface::backdrop(&button, radius::BUTTON, move |area| {
            if state.get() == index { paint::theme_accent(area) } else { paint::foreground(area).with_alpha(0.0) }
        });
        paint::repaint_on_accent_change(&area);
        let (selected, select, on_change) = (selected.clone(), select.clone(), on_change.clone());
        button.connect_clicked(move |_| {
            if selected.get() != index {
                select(index);
                on_change(index);
            }
        });
        row.append(&segment);
    }
    mark(&row, selected.get());
    (track, select)
}

/// Marca como elegido el segmento `index` de la fila y repinta todos.
fn mark(row: &gtk4::Box, index: usize) {
    let mut child = row.first_child();
    let mut at = 0;
    while let Some(segment) = child {
        if at == index {
            segment.add_css_class("mui-segment-selected");
        } else {
            segment.remove_css_class("mui-segment-selected");
        }
        if let Some(area) = segment.first_child() {
            area.queue_draw();
        }
        child = segment.next_sibling();
        at += 1;
    }
}

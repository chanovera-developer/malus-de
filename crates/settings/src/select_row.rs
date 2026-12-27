//! Selectores de las filas de Ajustes: el [`Select`] de malus-de-ui para una lista de opciones por
//! índice, con una función para cambiarlo desde fuera.

use gtk4::prelude::*;
use gtk4::{Button, Image, Label, Popover};
use malus_de_ui::select::{self, Select};
use std::rc::Rc;

/// Selector de `options` con la `initial` elegida. `on_select` recibe la opción que elija el usuario;
/// la función devuelta la cambia sin avisar.
pub fn compact(options: &[&str], initial: usize, on_select: impl Fn(usize) + 'static) -> (Button, Rc<dyn Fn(usize)>) {
    let (select, set) = build(options, initial);
    select.connect_changed(move |i| on_select(i as usize));
    (select.widget().clone(), set)
}

/// [`compact`] con una línea en el menú antes de cada opción de `separators`.
pub fn separated(
    options: &[&str],
    separators: &[usize],
    initial: usize,
    on_select: impl Fn(usize) + 'static,
) -> (Button, Rc<dyn Fn(usize)>) {
    let last = options.len().saturating_sub(1);
    finish(Select::new(options, initial.min(last) as u32), separators, last, on_select)
}

/// [`separated`] a todo el ancho y con fondo.
pub fn wide(options: &[&str], separators: &[usize], initial: usize, on_select: impl Fn(usize) + 'static) -> Button {
    let last = options.len().saturating_sub(1);
    finish(Select::wide(options, initial.min(last) as u32), separators, last, on_select).0
}

fn finish(
    mut select: Rc<Select>,
    separators: &[usize],
    last: usize,
    on_select: impl Fn(usize) + 'static,
) -> (Button, Rc<dyn Fn(usize)>) {
    for index in separators {
        select = select.with_separator_before(*index);
    }
    select.connect_changed(move |i| on_select(i as usize));
    (select.widget().clone(), setter(&select, last))
}

/// [`compact`] con el icono de la opción elegida (`icons`, en el mismo orden) delante de su nombre.
pub fn with_icons(
    options: &[&str],
    icons: &[String],
    initial: usize,
    on_select: impl Fn(usize) + 'static,
) -> (Button, Rc<dyn Fn(usize)>) {
    let (select, set) = build(options, initial);
    let image = Image::builder().pixel_size(14).build();
    select.prepend(&image);
    let show: Rc<dyn Fn(usize)> = {
        let icons = icons.to_vec();
        Rc::new(move |i| image.set_icon_name(icons.get(i).map(String::as_str)))
    };
    show(select.selected() as usize);
    let shown = show.clone();
    select.connect_changed(move |i| {
        shown(i as usize);
        on_select(i as usize);
    });
    let last = options.len().saturating_sub(1);
    let set_both: Rc<dyn Fn(usize)> = Rc::new(move |i| {
        set(i);
        show(i.min(last));
    });
    (select.widget().clone(), set_both)
}

/// Botón de selector que muestra `value` y abre `popover`: para los menús cuyas filas cambian solas
/// (dispositivos de sonido) o son demasiadas (horas). El globo se va con el botón.
pub fn dropdown(value: &Label, popover: &Popover) -> Button {
    let trigger = select::trigger(None, value, select::Size::Regular);
    popover.set_parent(&trigger);
    select::mark_while_open(&trigger, popover);
    let (open, gone) = (popover.clone(), popover.clone());
    trigger.connect_clicked(move |_| open.popup());
    trigger.connect_destroy(move |_| {
        if gone.parent().is_some() {
            gone.unparent();
        }
    });
    trigger
}

fn build(options: &[&str], initial: usize) -> (Rc<Select>, Rc<dyn Fn(usize)>) {
    let last = options.len().saturating_sub(1);
    let select = Select::new(options, initial.min(last) as u32);
    let set = setter(&select, last);
    (select, set)
}

fn setter(select: &Rc<Select>, last: usize) -> Rc<dyn Fn(usize)> {
    let weak = Rc::downgrade(select);
    Rc::new(move |i| {
        if let Some(select) = weak.upgrade() {
            select.set_selected_silent(i.min(last) as u32);
        }
    })
}

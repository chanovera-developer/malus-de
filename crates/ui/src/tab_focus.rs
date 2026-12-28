//! «Navegación con teclado» de Ajustes, para todas las apps de Malus. Desactivada, el tabulador solo pasa
//! por los campos de texto y las listas, como en macOS.

use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, DirectionType, EventControllerKey, FlowBox, ListBase, ListBox, Popover, SelectionMode, Text, TextView, Widget, Window};

/// Clase de los controles propios que hacen de campo: el tabulador pasa por ellos siempre.
pub const TAB_STOP_CLASS: &str = "tab-stop";

/// Vigila las ventanas de la app, las que hay y las que se abran.
pub(crate) fn install() {
    let windows = Window::toplevels();
    watch_range(&windows, 0, windows.n_items());
    windows.connect_items_changed(|windows, position, _, added| watch_range(windows, position, added));
}

fn watch_range(windows: &gio::ListModel, position: u32, count: u32) {
    for window in (position..position + count).filter_map(|index| windows.item(index).and_downcast::<Window>()) {
        watch(&window);
    }
}

fn watch(window: &Window) {
    // En la burbuja: antes la han podido usar el control con el foco y la propia app.
    let key = EventControllerKey::new();
    let weak = window.downgrade();
    key.connect_key_pressed(move |_, key, _, mods| {
        let direction = match key {
            gdk::Key::ISO_Left_Tab => DirectionType::TabBackward,
            gdk::Key::Tab if mods.contains(gdk::ModifierType::SHIFT_MASK) => DirectionType::TabBackward,
            gdk::Key::Tab => DirectionType::TabForward,
            _ => return glib::Propagation::Proceed,
        };
        let others = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK;
        if mods.intersects(others) || malus_de_common::config::KeyboardPrefsConfig::load().keyboard_navigation {
            return glib::Propagation::Proceed;
        }
        if let Some(window) = weak.upgrade() {
            step(&window, direction);
        }
        glib::Propagation::Stop
    });
    window.add_controller(key);
}

/// Las listas en las que se elige algo: el tabulador entra en ellas y dentro se va con las flechas.
fn is_list(widget: &Widget) -> bool {
    widget.downcast_ref::<ListBox>().is_some_and(|list| list.selection_mode() != SelectionMode::None)
        || widget.downcast_ref::<FlowBox>().is_some_and(|flow| flow.selection_mode() != SelectionMode::None)
        || widget.is::<ListBase>()
}

fn is_field(widget: &Widget) -> bool {
    widget.is_focusable() && (widget.is::<Text>() || widget.is::<TextView>() || widget.has_css_class(TAB_STOP_CLASS))
}

/// Añade a `stops`, en orden, los campos y listas de `parent` que ahora pueden recibir el foco.
fn collect(parent: &Widget, usable: &dyn Fn(&Widget) -> bool, stops: &mut Vec<Widget>) {
    let mut next = parent.first_child();
    while let Some(child) = next {
        next = child.next_sibling();
        if child.is::<Popover>() || !usable(&child) {
            continue;
        }
        if is_field(&child) || is_list(&child) {
            stops.push(child);
        } else {
            collect(&child, usable, stops);
        }
    }
}

/// Lleva el foco al siguiente campo o lista, dando la vuelta al final. No se prueba con los controles de en
/// medio, que recibirlo los haría desplazarse hasta quedar a la vista. Si no hay otro, no se mueve.
fn step(window: &Window, direction: DirectionType) {
    let now = GtkWindowExt::focus(window);
    let root = now.as_ref().and_then(|now| now.ancestor(Popover::static_type())).unwrap_or_else(|| window.clone().upcast());
    let mut stops = Vec::new();
    collect(&root, &|widget| widget.is_mapped() && widget.is_sensitive() && widget.can_focus(), &mut stops);
    if direction == DirectionType::TabBackward {
        stops.reverse();
    }
    let inside = |stop: &Widget| now.as_ref().is_some_and(|now| now == stop || now.is_ancestor(stop));
    // Desde un control que no es parada se empieza por el principio.
    let after = stops.iter().position(inside).map_or(0, |at| at + 1);
    stops.rotate_left(after);
    for stop in stops.iter().filter(|stop| !inside(stop)) {
        if if is_list(stop) { stop.child_focus(direction) } else { stop.grab_focus() } {
            window.set_focus_visible(true);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk4::{Button, Entry, Label};

    // Todo en una prueba: GTK solo admite un hilo, y cada prueba corre en el suyo.
    #[test]
    fn every_window_is_watched_and_only_fields_and_lists_are_stops() {
        if gtk4::init().is_err() {
            return;
        }
        let window = Window::new();
        let before = window.observe_controllers().n_items();
        install();
        assert_eq!(window.observe_controllers().n_items(), before + 1);
        assert_eq!(Window::new().observe_controllers().n_items(), before + 1, "también las que se abran");

        let page = gtk4::Box::default();
        let (entry, hidden, list, card) = (Entry::new(), Entry::new(), ListBox::new(), ListBox::new());
        hidden.set_can_focus(false);
        list.append(&Label::new(None));
        card.set_selection_mode(SelectionMode::None);
        let inner = Entry::new();
        card.append(&inner);
        for child in [Button::new().upcast_ref::<Widget>(), entry.upcast_ref(), hidden.upcast_ref(), list.upcast_ref(), card.upcast_ref()] {
            page.append(child);
        }
        let mut stops = Vec::new();
        collect(page.upcast_ref(), &|widget| widget.can_focus(), &mut stops);
        assert_eq!(stops, [entry.first_child().unwrap(), list.upcast(), inner.first_child().unwrap()]);
    }
}

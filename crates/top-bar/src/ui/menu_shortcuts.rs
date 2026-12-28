//! Atajos de app de Ajustes: activan un elemento de los menús de la app activa por su nombre.

use crate::services::dbusmenu::DbusMenuItem;
use crate::ui::dbus_rows::Target;
use crate::ui::global_menu::GlobalMenuHandles;
use gtk4::prelude::*;
use gtk4::{Button, Label, Widget};
use std::rc::Rc;

/// Los puntos suspensivos se escriben de dos formas y las mayúsculas no distinguen elementos.
fn normalized(title: &str) -> String {
    title.trim().replace('…', "...").to_lowercase()
}

pub fn activate(handles: &GlobalMenuHandles, title: &str) {
    let wanted = normalized(title);
    if wanted.is_empty() {
        return;
    }
    // Los menús de GTK se dibujan al abrirlos: se busca en lo que publica la app.
    let gtk_menu = handles.gtk_menu.borrow().visible_menu();
    if let Some(menu) = gtk_menu {
        let id = menu.titles().into_iter().find_map(|(_, entries)| find_item(&menu.items(entries), &wanted));
        if let Some(id) = id {
            Rc::new(Target::Gtk(menu)).activate(id);
            return;
        }
    }
    let menus = [handles.menus_container.upcast_ref::<Widget>(), handles.app_menu_popover.upcast_ref::<Widget>()];
    match menus.into_iter().find_map(|root| find_row(root, &wanted)) {
        Some(row) => row.emit_clicked(),
        None => tracing::info!("⌨️ La app activa no tiene «{title}» en sus menús"),
    }
}

fn find_item(items: &[DbusMenuItem], wanted: &str) -> Option<i32> {
    items.iter().find_map(|item| {
        if item.children.is_empty() {
            (item.enabled && !item.is_separator && !item.is_header && normalized(&item.label) == wanted)
                .then_some(item.id)
        } else {
            find_item(&item.children, wanted)
        }
    })
}

/// La fila de un menú con ese texto, también dentro de sus submenús.
fn find_row(widget: &Widget, wanted: &str) -> Option<Button> {
    if let Some(button) = widget.downcast_ref::<Button>().filter(|b| b.is_sensitive()) {
        if first_label(button.upcast_ref()).is_some_and(|text| normalized(&text) == wanted) {
            return Some(button.clone());
        }
    }
    // El menú de un botón no siempre cuelga de él hasta que se abre.
    if let Some(popover) = widget.downcast_ref::<gtk4::MenuButton>().and_then(|b| b.popover()) {
        if let Some(found) = popover.child().and_then(|child| find_row(&child, wanted)) {
            return Some(found);
        }
    }
    children(widget).find_map(|child| find_row(&child, wanted))
}

fn first_label(widget: &Widget) -> Option<String> {
    match widget.downcast_ref::<Label>() {
        Some(label) => Some(label.label().to_string()),
        None => children(widget).find_map(|child| first_label(&child)),
    }
}

fn children(widget: &Widget) -> impl Iterator<Item = Widget> {
    std::iter::successors(widget.first_child(), |child| child.next_sibling())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: i32, label: &str, enabled: bool, children: Vec<DbusMenuItem>) -> DbusMenuItem {
        DbusMenuItem {
            id,
            label: label.into(),
            shortcut: None,
            icon: None,
            is_header: false,
            is_separator: false,
            enabled,
            visible: true,
            toggle_type: None,
            toggle_state: 0,
            children,
        }
    }

    #[test]
    fn items_are_found_by_their_exact_name() {
        let menu = vec![
            item(1, "Abrir…", true, vec![]),
            item(2, "Exportar", true, vec![item(3, "Como PDF", true, vec![])]),
            item(4, "Guardar", false, vec![]),
        ];
        let find = |title: &str| find_item(&menu, &normalized(title));
        assert_eq!(find("abrir..."), Some(1));
        assert_eq!(find("Como PDF"), Some(3));
        assert_eq!(find("Exportar"), None, "un submenú no hace nada por sí mismo");
        assert_eq!(find("Guardar"), None, "apagado");
        assert_eq!(find("Abrir"), None);
    }
}

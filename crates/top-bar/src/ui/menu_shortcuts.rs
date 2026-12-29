//! Los menús de la app activa, usados desde fuera de la barra: los atajos de app de Ajustes activan un elemento por
//! su nombre y Canopy busca entre todos.

use crate::services::dbusmenu::DbusMenuItem;
use crate::services::gtk_menu::GtkMenu;
use crate::ui::dbus_rows::Target;
use crate::ui::global_menu::GlobalMenuHandles;
use gtk4::prelude::*;
use gtk4::{Button, Label, Widget};
use malus_de_common::ipc::{IpcMessage, MenuItemInfo, MAX_IPC_LINE_BYTES};
use std::cell::RefCell;
use std::rc::Rc;

/// Clase de las filas que están en el menú pero no hacen nada.
pub const INERT: &str = "menu-item-inert";
/// Lo que cabe en un mensaje, con margen para el resto.
const MAX_LIST_BYTES: usize = MAX_IPC_LINE_BYTES - 4096;

/// Cómo se activa un elemento de la lista que se dio a Canopy.
enum Listed {
    Gtk(Rc<GtkMenu>, i32),
    Row(glib::WeakRef<Button>),
}

thread_local! {
    static LISTED: RefCell<(u64, Vec<Listed>)> = const { RefCell::new((0, Vec::new())) };
}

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

/// Todo lo que se puede elegir ahora en los menús de la app activa.
pub fn list(handles: &GlobalMenuHandles) -> IpcMessage {
    let mut found: Vec<(MenuItemInfo, Listed)> = Vec::new();
    let gtk_menu = handles.gtk_menu.borrow().visible_menu();
    if let Some(menu) = &gtk_menu {
        for (title, entries) in menu.titles() {
            collect_items(&menu.items(entries), &title, &mut |info, id| found.push((info, Listed::Gtk(menu.clone(), id))));
        }
    }
    let mut row = |info, button: &Button| found.push((info, Listed::Row(button.downgrade())));
    for title in children(handles.menus_container.upcast_ref()).filter(|_| gtk_menu.is_none()) {
        let menu = first_label(&title).unwrap_or_default();
        collect_rows(&title, &menu, &mut row);
    }
    collect_rows(handles.app_menu_popover.upcast_ref(), &handles.app_title_label.label(), &mut row);

    let mut bytes = 0;
    let fits = found.iter().take_while(|(info, _)| {
        // Las comillas y las barras se escapan: se cuenta el doble.
        bytes += 64 + 2 * (info.title.len() + info.menu.len() + info.shortcut.as_ref().map_or(0, String::len));
        bytes < MAX_LIST_BYTES
    });
    let fits = fits.count();
    found.truncate(fits);
    let (items, listed) = found.into_iter().unzip();
    let list = LISTED.with_borrow_mut(|last| {
        *last = (last.0 + 1, listed);
        last.0
    });
    IpcMessage::MenuItemsListed { list, items }
}

/// Activa un elemento de la lista `list`, si es la última que se dio.
pub fn run(list: u64, index: usize) {
    // Fuera del préstamo: la fila puede hacer que se pida otra lista.
    let row = LISTED.with_borrow(|(last, listed)| match listed.get(index).filter(|_| *last == list)? {
        Listed::Gtk(menu, id) => {
            Rc::new(Target::Gtk(menu.clone())).activate(*id);
            None
        }
        Listed::Row(row) => row.upgrade(),
    });
    if let Some(row) = row {
        row.emit_clicked();
    }
}

fn collect_items(items: &[DbusMenuItem], menu: &str, add: &mut impl FnMut(MenuItemInfo, i32)) {
    for item in items.iter().filter(|item| item.enabled && !item.is_separator && !item.is_header) {
        if item.children.is_empty() {
            let title = item.label.trim().to_string();
            if !title.is_empty() {
                add(MenuItemInfo { title, menu: menu.to_string(), shortcut: item.shortcut.clone() }, item.id);
            }
        } else {
            collect_items(&item.children, &format!("{menu} › {}", item.label.trim()), add);
        }
    }
}

/// Las filas de un menú, también las de sus submenús. La que solo abre uno no cuenta.
fn collect_rows(widget: &Widget, menu: &str, add: &mut impl FnMut(MenuItemInfo, &Button)) {
    if let Some(button) = widget.downcast_ref::<Button>() {
        let usable = button.is_sensitive() && !button.has_css_class(INERT) && !has_class(widget, "menu-submenu-chevron");
        let title = first_label(widget).map(|title| title.trim().to_string()).filter(|title| !title.is_empty());
        if let Some(title) = title.filter(|_| usable) {
            let shortcut = labels(widget).into_iter().nth(1).filter(|text| !text.is_empty());
            add(MenuItemInfo { title, menu: menu.to_string(), shortcut }, button);
        }
        return;
    }
    if let Some(popover) = widget.downcast_ref::<gtk4::MenuButton>().and_then(|b| b.popover()) {
        if let Some(child) = popover.child() {
            collect_rows(&child, menu, add);
        }
        return;
    }
    for child in children(widget).filter(|child| child.get_visible() || child.is::<gtk4::Popover>()) {
        collect_rows(&child, menu, add);
    }
}

fn has_class(widget: &Widget, class: &str) -> bool {
    widget.has_css_class(class) || children(widget).any(|child| has_class(&child, class))
}

fn labels(widget: &Widget) -> Vec<String> {
    match widget.downcast_ref::<Label>() {
        Some(label) => vec![label.label().to_string()],
        None => children(widget).flat_map(|child| labels(&child)).collect(),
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

    #[test]
    fn canopy_gets_every_usable_item_and_where_it_is() {
        let menu = vec![
            item(1, "Abrir…", true, vec![]),
            item(2, "Exportar", true, vec![item(3, "Como PDF", true, vec![]), item(5, "Como PNG", false, vec![])]),
            item(4, "Guardar", false, vec![]),
        ];
        let mut found = Vec::new();
        collect_items(&menu, "Archivo", &mut |info, id| found.push((id, format!("{}: {}", info.menu, info.title))));
        assert_eq!(found, [(1, "Archivo: Abrir…".to_string()), (3, "Archivo › Exportar: Como PDF".to_string())]);
    }
}

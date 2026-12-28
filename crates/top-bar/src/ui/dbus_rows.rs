//! Filas de los menús que exportan las apps por D-Bus (`com.canonical.dbusmenu` u `org.gtk.Menus`): iconos, casillas,
//! encabezados de grupo, submenús que se abren al pasar por encima y el buscador de Ayuda.
//!
//! Además de las propiedades del protocolo se entienden tres nuestras, que las apps de Malus
//! ponen en sus menús: `x-malus-app-menu` (el menú con el nombre de la app), `x-malus-help-menu`
//! (lleva el buscador de entradas) y `x-malus-header` (encabezado de grupo).

use crate::services::dbusmenu::{DbusMenuCategory, DbusMenuItem, DbusMenuService};
use crate::services::gtk_menu::GtkMenu;
use crate::ui::branches_menu::{attach_cascading_submenu, close_submenus_on_hover, create_divider};
use crate::ui::system_menu::create_menu_item_widget;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Image, Label, Orientation, Popover, SearchEntry};
use malus_de_common::i18n::t;
use std::cell::RefCell;
use std::rc::Rc;
use tracing::warn;

/// Ancho del menú Ayuda, el del buscador.
const HELP_WIDTH: i32 = 286;
const MAX_RESULTS: usize = 12;

/// De qué app son las entradas y cómo se le habla.
pub(crate) enum Target {
    Dbusmenu { service: String, path: String },
    Gtk(Rc<GtkMenu>),
}

impl Target {
    pub(crate) fn dbusmenu(service: &str, path: &str) -> Rc<Self> {
        Rc::new(Self::Dbusmenu { service: service.into(), path: path.into() })
    }

    pub(crate) fn about_to_show(&self, id: i32) {
        // Los de GTK se mantienen al día solos.
        let Self::Dbusmenu { service, path } = self else { return };
        let (service, path) = (service.clone(), path.clone());
        glib::spawn_future_local(async move {
            if let Err(err) = DbusMenuService::about_to_show(&service, &path, id).await {
                warn!("No se pudo actualizar el submenú D-Bus {id}: {err}");
            }
        });
    }

    /// Activa la entrada y cierra los menús que contienen a `from`, del más interior al primero.
    fn trigger(&self, from: &impl IsA<gtk4::Widget>, id: i32) {
        let mut open = from.ancestor(Popover::static_type());
        while let Some(popover) = open {
            open = popover.parent().and_then(|p| p.ancestor(Popover::static_type()));
            if let Some(popover) = popover.downcast_ref::<Popover>() {
                popover.popdown();
            }
        }
        self.activate(id);
    }

    pub(crate) fn activate(&self, id: i32) {
        match self {
            Self::Dbusmenu { service, path } => {
                let (service, path) = (service.clone(), path.clone());
                glib::spawn_future_local(async move {
                    if let Err(err) = DbusMenuService::trigger_event(&service, &path, id).await {
                        warn!("No se pudo activar el elemento de menú D-Bus {id}: {err}");
                    }
                });
            }
            Self::Gtk(menu) => {
                let menu = menu.clone();
                glib::spawn_future_local(async move {
                    if let Err(err) = menu.activate(id).await {
                        warn!("No se pudo activar el elemento de menú GTK {id}: {err}");
                    }
                });
            }
        }
    }
}

/// Pone en `menu_box` las entradas de un menú. `root` es el menú que las contiene.
pub(crate) fn append_items(menu_box: &GtkBox, items: &[DbusMenuItem], target: &Rc<Target>, root: &Popover) {
    append_level(menu_box, items, target, root);
}

fn append_level(menu_box: &GtkBox, items: &[DbusMenuItem], target: &Rc<Target>, level: &Popover) {
    // Con alguna casilla, todas las filas dejan su hueco y los textos quedan alineados.
    let checks = items.iter().any(is_toggle);
    let submenus: Rc<RefCell<Vec<Popover>>> = Rc::default();
    for item in items {
        if item.is_separator {
            menu_box.append(&create_divider());
        } else if item.is_header {
            let label = Label::builder().label(&item.label).xalign(0.0).css_classes(["menu-group-title"]).build();
            menu_box.append(&label);
        } else if item.children.is_empty() {
            let row = row(item, checks);
            close_submenus_on_hover(&row, &submenus);
            let (target, id) = (target.clone(), item.id);
            row.connect_clicked(move |row| target.trigger(row, id));
            menu_box.append(&row);
        } else {
            let row = row(item, checks);
            menu_box.append(&row);
            let content = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).build();
            let submenu = attach_cascading_submenu(level, menu_box, &row, &content, &submenus);
            append_level(&content, &item.children, target, &submenu);
            let (target, id) = (target.clone(), item.id);
            submenu.connect_show(move |_| target.about_to_show(id));
        }
    }
}

fn is_toggle(item: &DbusMenuItem) -> bool {
    item.toggle_type.as_deref().is_some_and(|t| t == "checkmark" || t == "radio")
}

fn row(item: &DbusMenuItem, checks: bool) -> Button {
    let (button, label) =
        create_menu_item_widget(item.icon.as_deref(), &item.label, item.shortcut.as_deref(), !item.children.is_empty());
    button.set_sensitive(item.enabled);
    if checks {
        if let Some(row) = label.parent().and_downcast::<GtkBox>() {
            let mark = Image::builder()
                .icon_name("object-select-symbolic")
                .pixel_size(12)
                .width_request(14)
                .valign(Align::Center)
                .opacity(if is_toggle(item) && item.toggle_state == 1 { 1.0 } else { 0.0 })
                .css_classes(["menu-item-icon"])
                .build();
            row.prepend(&mark);
        }
    }
    button
}

/// El menú Ayuda: un buscador de entradas de todos los menús de la app y, debajo, las suyas.
pub(crate) fn append_help(
    menu_box: &GtkBox,
    items: &[DbusMenuItem],
    all: Rc<Vec<DbusMenuCategory>>,
    target: &Rc<Target>,
    root: &Popover,
) {
    menu_box.set_width_request(HELP_WIDTH);
    let entry = SearchEntry::builder()
        .placeholder_text(t("branches_menu.help_search_placeholder"))
        .css_classes(["help-menu-search"])
        .hexpand(true)
        .search_delay(0)
        .margin_top(2)
        .margin_bottom(4)
        .margin_start(4)
        .margin_end(4)
        .build();
    menu_box.append(&entry);
    let own = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).build();
    append_items(&own, items, target, root);
    menu_box.append(&own);
    let results = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).visible(false).build();
    menu_box.append(&results);

    let target = target.clone();
    {
        let (target, all) = (target.clone(), all.clone());
        entry.connect_search_changed(move |entry| {
            let query = entry.text();
            let searching = !query.trim().is_empty();
            own.set_visible(!searching);
            results.set_visible(searching);
            while let Some(old) = results.first_child() {
                results.remove(&old);
            }
            if !searching {
                return;
            }
            let found = search(&all, &query);
            let title = t(if found.is_empty() { "top_bar.menu_search_empty" } else { "top_bar.menu_search_results" });
            results.append(&Label::builder().label(title).xalign(0.0).css_classes(["menu-group-title"]).build());
            for (menu, item) in found {
                // A la derecha, en qué menú está.
                let (button, _) = create_menu_item_widget(item.icon.as_deref(), &item.label, Some(menu), false);
                let (target, id) = (target.clone(), item.id);
                button.connect_clicked(move |button| target.trigger(button, id));
                results.append(&button);
            }
            // Las filas nuevas toman el color del menú.
            if let Some(root) = results.ancestor(Popover::static_type()).and_downcast::<Popover>() {
                crate::ui::theme::apply_theme_to_popover(&root, crate::ui::theme::is_dark_mode_enabled());
            }
        });
    }
    // Intro elige lo primero que se encontró.
    entry.connect_activate(move |entry| {
        if let Some((_, item)) = search(&all, &entry.text()).first() {
            target.trigger(entry, item.id);
        }
    });
    // Al volver a abrirlo empieza vacío.
    root.connect_closed(move |_| entry.set_text(""));
}

/// Las entradas que se pueden usar cuyo nombre contiene `query`, con el menú en el que están.
/// Delante, las que empiezan por él.
fn search<'a>(menus: &'a [DbusMenuCategory], query: &str) -> Vec<(&'a str, &'a DbusMenuItem)> {
    fn walk<'a>(items: &'a [DbusMenuItem], menu: &'a str, query: &str, out: &mut Vec<(bool, &'a str, &'a DbusMenuItem)>) {
        for item in items.iter().filter(|i| i.enabled && !i.is_separator && !i.is_header) {
            if !item.children.is_empty() {
                walk(&item.children, menu, query, out);
                continue;
            }
            let name = fold(&item.label);
            if name.contains(query) {
                out.push((!name.starts_with(query), menu, item));
            }
        }
    }
    let query = fold(query.trim());
    if query.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for menu in menus {
        walk(&menu.items, &menu.title, &query, &mut out);
    }
    out.sort_by_key(|(later, ..)| *later);
    out.into_iter().take(MAX_RESULTS).map(|(_, menu, item)| (menu, item)).collect()
}

/// Minúsculas y sin tildes.
fn fold(text: &str) -> String {
    glib::normalize(text, glib::NormalizeMode::Default)
        .chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: i32, label: &str, children: Vec<DbusMenuItem>) -> DbusMenuItem {
        DbusMenuItem {
            id,
            label: label.into(),
            shortcut: None,
            icon: None,
            is_header: false,
            is_separator: false,
            enabled: true,
            visible: true,
            toggle_type: None,
            toggle_state: 0,
            children,
        }
    }

    #[test]
    fn help_searches_every_menu_without_accents() {
        let mut off = item(4, "Cerrar todo", vec![]);
        off.enabled = false;
        let menus = vec![
            DbusMenuCategory { id: 1, title: "Tienda".into(), items: vec![item(2, "Volver atrás", vec![]), off], is_app_menu: true, is_help_menu: false },
            DbusMenuCategory {
                id: 5,
                title: "Ventana".into(),
                items: vec![item(6, "Mover", vec![item(7, "Atrás", vec![])]), item(8, "Cerrar", vec![])],
                is_app_menu: false,
                is_help_menu: false,
            },
        ];
        let ids = |q: &str| search(&menus, q).iter().map(|(m, i)| (m.to_string(), i.id)).collect::<Vec<_>>();
        // Primero la que empieza por lo escrito, aunque esté en un submenú.
        assert_eq!(ids("ATRAS"), [("Ventana".to_string(), 7), ("Tienda".to_string(), 2)]);
        // Lo desactivado no sale, ni nada si no se escribió.
        assert_eq!(ids("cerrar"), [("Ventana".to_string(), 8)]);
        assert!(ids("  ").is_empty());
    }
}

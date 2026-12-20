//! Menú global: exporta los menús Contraseñas, Archivo, Edición, Visualización, Ventana y Ayuda
//! por `com.canonical.dbusmenu` y los registra en la barra (`com.canonical.AppMenu.Registrar`),
//! que encuentra el menú por el PID de la ventana activa. El primero lleva
//! `x-malus-app-menu`: la barra lo pone en el menú con el nombre de la app.
//!
//! Lo que Malus aún no ofrece (importar, exportar, grupos compartidos, mover la ventana a
//! mitades…) aparece desactivado, como hace macOS con lo que no se puede usar.

use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use zbus::zvariant::{OwnedValue, StructureBuilder, Value};

const MENU_PATH: &str = "/org/malus_de/Passwords/MenuBar";

/// Estado que cambia los menús.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MenuState {
    /// Acciones desactivadas.
    pub disabled: HashSet<String>,
    pub sidebar_visible: bool,
    /// Título de la ventana en el menú Ventana («Todo (5 elementos)»).
    pub window_title: String,
    /// Orden de la lista (`title`, `username`, `website`, `created`, `modified`).
    pub sort: &'static str,
    /// «Detectar contraseñas vulneradas» (hasta la ventana de Configuración, fase 6).
    pub detect_breaches: bool,
}

/// Nodo del menú.
enum Node {
    /// Texto, acción (`app.<acción>`; `None` = siempre desactivado), atajo y casilla.
    Item { label: String, action: Option<&'static str>, keys: &'static [&'static str], check: Option<bool> },
    Separator,
    Sub { label: String, children: Vec<Node>, enabled: bool },
}

fn item(label: &str, action: &'static str, keys: &'static [&'static str]) -> Node {
    Node::Item { label: label.to_string(), action: Some(action), keys, check: None }
}

fn off(label: &str, keys: &'static [&'static str]) -> Node {
    Node::Item { label: label.to_string(), action: None, keys, check: None }
}

fn menus(state: &MenuState) -> Vec<(String, bool, Vec<Node>)> {
    use Node::Separator as Sep;
    let app = t("passwords.app_name");
    let disabled_sub = |label: &str, children: Vec<Node>| Node::Sub { label: label.to_string(), children, enabled: false };
    vec![
        (
            app.to_string(),
            true,
            vec![
                item(&tf("passwords.menu_about_app", &[("app", app)]), "about", &[]),
                Sep,
                item(t("passwords.menu_lock"), "lock", &["Super", "l"]),
                off(t("passwords.menu_get_extension"), &[]),
                Sep,
                off(t("passwords.menu_settings"), &["Super", "comma"]),
                Node::Item {
                    label: t("passwords.menu_detect_breaches").to_string(),
                    action: Some("detect-breaches"),
                    keys: &[],
                    check: Some(state.detect_breaches),
                },
                Sep,
                Node::Sub {
                    label: t("passwords.menu_services").to_string(),
                    children: vec![off(t("passwords.menu_no_services"), &[])],
                    enabled: true,
                },
                Sep,
                item(&tf("passwords.menu_hide_app", &[("app", app)]), "hide", &["Super", "h"]),
                item(t("passwords.menu_hide_others"), "hide-others", &["Alt", "Super", "h"]),
                off(t("passwords.menu_show_all"), &[]),
                Sep,
                item(&tf("passwords.menu_quit_app", &[("app", app)]), "quit", &["Super", "q"]),
            ],
        ),
        (
            t("passwords.menu_file").to_string(),
            false,
            vec![
                item(t("passwords.menu_new"), "new", &["Super", "n"]),
                off(t("passwords.menu_new_window"), &["Shift", "Super", "n"]),
                off(t("passwords.menu_new_group"), &[]),
                Sep,
                off(t("passwords.menu_import"), &[]),
                Sep,
                off(t("passwords.menu_export_app"), &[]),
                off(t("passwords.menu_export_file"), &[]),
                Sep,
                item(t("passwords.menu_close"), "close", &["Super", "w"]),
            ],
        ),
        (
            t("passwords.menu_edit").to_string(),
            false,
            vec![
                item(t("passwords.menu_undo"), "edit-undo", &["Super", "z"]),
                item(t("passwords.menu_redo"), "edit-redo", &["Shift", "Super", "z"]),
                Sep,
                item(t("passwords.menu_cut"), "edit-cut", &["Super", "x"]),
                item(t("passwords.menu_copy"), "edit-copy", &["Super", "c"]),
                item(t("passwords.menu_paste"), "edit-paste", &["Super", "v"]),
                item(t("passwords.menu_delete_edit"), "edit-delete", &[]),
                item(t("passwords.menu_select_all"), "edit-select-all", &["Super", "a"]),
                Sep,
                item(t("passwords.copy_username"), "copy-username", &["Shift", "Super", "c"]),
                item(t("passwords.copy_password"), "copy-password", &["Alt", "Super", "c"]),
                item(t("passwords.copy_code"), "copy-code", &["Control", "Super", "c"]),
                item(t("passwords.copy_website"), "copy-website", &["Alt", "Shift", "Super", "c"]),
                Sep,
                item(t("passwords.menu_edit_item"), "edit-item", &["Shift", "Super", "e"]),
                Sep,
                item(t("passwords.hide_warning"), "hide-warning", &["Shift", "Super", "h"]),
                Sep,
                item(t("passwords.menu_find"), "find", &["Super", "f"]),
                Sep,
                disabled_sub(
                    t("passwords.menu_autofill"),
                    vec![
                        off(t("passwords.menu_autofill_contacts"), &[]),
                        off(t("passwords.menu_autofill_passwords"), &[]),
                        off(t("passwords.menu_autofill_cards"), &[]),
                    ],
                ),
                item(t("passwords.menu_emoji"), "edit-emoji", &[]),
            ],
        ),
        (
            t("passwords.menu_view").to_string(),
            false,
            vec![
                item(t("passwords.cat_all"), "view-all", &["Super", "1"]),
                item(t("passwords.cat_passkeys"), "view-passkeys", &["Super", "2"]),
                item(t("passwords.cat_codes"), "view-codes", &["Super", "3"]),
                item(t("passwords.cat_wifi"), "view-wifi", &["Super", "4"]),
                item(t("passwords.cat_security"), "view-security", &["Super", "5"]),
                item(t("passwords.cat_deleted"), "view-deleted", &["Super", "6"]),
                Sep,
                Node::Sub {
                    label: t("passwords.sort_by").to_string(),
                    children: [
                        ("title", "sort-title", t("passwords.sort_title")),
                        ("username", "sort-username", t("passwords.sort_username")),
                        ("website", "sort-website", t("passwords.sort_website")),
                        ("created", "sort-created", t("passwords.sort_created")),
                        ("modified", "sort-modified", t("passwords.sort_modified")),
                    ]
                    .into_iter()
                    .map(|(id, action, label)| Node::Item {
                        label: label.to_string(),
                        action: Some(action),
                        keys: &[],
                        check: Some(state.sort == id),
                    })
                    .collect(),
                    enabled: true,
                },
                Sep,
                item(t("passwords.menu_generated"), "generated", &[]),
                Sep,
                item(
                    if state.sidebar_visible { t("passwords.menu_hide_sidebar") } else { t("passwords.menu_show_sidebar") },
                    "toggle-sidebar",
                    &["Control", "Super", "s"],
                ),
                item(t("passwords.menu_fullscreen"), "fullscreen", &[]),
            ],
        ),
        (
            t("passwords.menu_window").to_string(),
            false,
            vec![
                item(t("passwords.menu_minimize"), "minimize", &["Super", "m"]),
                item(t("passwords.menu_maximize"), "maximize", &[]),
                off(t("passwords.menu_fill"), &[]),
                off(t("passwords.menu_center"), &[]),
                Sep,
                disabled_sub(
                    t("passwords.menu_move_resize"),
                    vec![
                        off(t("passwords.menu_left"), &[]),
                        off(t("passwords.menu_right"), &[]),
                        off(t("passwords.menu_top"), &[]),
                        off(t("passwords.menu_bottom"), &[]),
                    ],
                ),
                disabled_sub(
                    t("passwords.menu_full_screen_tile"),
                    vec![off(t("passwords.menu_tile_left"), &[]), off(t("passwords.menu_tile_right"), &[])],
                ),
                Sep,
                item(t("passwords.menu_bring_all"), "bring-front", &[]),
                Sep,
                Node::Item {
                    label: state.window_title.clone(),
                    action: Some("bring-front"),
                    keys: &[],
                    check: Some(true),
                },
            ],
        ),
        (
            t("passwords.menu_help").to_string(),
            false,
            vec![off(&tf("passwords.menu_help_app", &[("app", app)]), &[])],
        ),
    ]
}

fn ov<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
    OwnedValue::try_from(v.into()).expect("valor D-Bus sin descriptores")
}

fn node_value(id: i32, props: HashMap<String, OwnedValue>, children: Vec<OwnedValue>) -> OwnedValue {
    let s = StructureBuilder::new().add_field(id).add_field(props).add_field(children).build();
    ov(s)
}

/// Convierte el árbol en valores dbusmenu; los ids se asignan en orden (el árbol no cambia
/// de forma, solo de textos y estados) y `actions` dice qué acción lanza cada id.
fn encode(node: &Node, next: &mut i32, state: &MenuState, actions: &mut HashMap<i32, &'static str>) -> OwnedValue {
    *next += 1;
    let id = *next;
    let mut p = HashMap::new();
    match node {
        Node::Separator => {
            p.insert("type".to_string(), ov("separator"));
            node_value(id, p, Vec::new())
        }
        Node::Item { label, action, keys, check } => {
            p.insert("label".to_string(), ov(label.as_str()));
            let enabled = action.is_some_and(|a| !state.disabled.contains(a));
            p.insert("enabled".to_string(), ov(enabled));
            if let Some(a) = action {
                actions.insert(id, a);
            }
            if !keys.is_empty() {
                let combo: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
                p.insert("shortcut".to_string(), ov(vec![combo]));
            }
            if let Some(checked) = check {
                p.insert("toggle-type".to_string(), ov("checkmark"));
                p.insert("toggle-state".to_string(), ov(i32::from(*checked)));
            }
            node_value(id, p, Vec::new())
        }
        Node::Sub { label, children, enabled } => {
            p.insert("label".to_string(), ov(label.as_str()));
            p.insert("enabled".to_string(), ov(*enabled));
            p.insert("children-display".to_string(), ov("submenu"));
            let kids = children.iter().map(|c| encode(c, next, state, actions)).collect();
            node_value(id, p, kids)
        }
    }
}

fn layout(state: &MenuState) -> (Vec<OwnedValue>, HashMap<i32, &'static str>) {
    let mut actions = HashMap::new();
    let mut next = 0;
    let menus = menus(state)
        .into_iter()
        .map(|(title, is_app_menu, children)| {
            next += 1;
            let id = next;
            let kids = children.iter().map(|c| encode(c, &mut next, state, &mut actions)).collect();
            let mut p = HashMap::new();
            p.insert("label".to_string(), ov(title.as_str()));
            p.insert("children-display".to_string(), ov("submenu"));
            if is_app_menu {
                p.insert("x-malus-app-menu".to_string(), ov(true));
            }
            node_value(id, p, kids)
        })
        .collect();
    (menus, actions)
}

struct MenuServer {
    state: Arc<Mutex<MenuState>>,
    events: async_channel::Sender<String>,
}

impl MenuServer {
    fn snapshot(&self) -> MenuState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// Nodo de `GetLayout`: id, propiedades e hijos (firma `(ia{sv}av)` de dbusmenu).
type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl MenuServer {
    fn get_layout(
        &self,
        _parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, Layout) {
        let (menus, _) = layout(&self.snapshot());
        let mut root_props = HashMap::new();
        root_props.insert("children-display".to_string(), ov("submenu"));
        (1, (0, root_props, menus))
    }

    fn get_group_properties(&self, _ids: Vec<i32>, _names: Vec<String>) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        Vec::new()
    }

    fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        let (_, actions) = layout(&self.snapshot());
        if let Some(action) = actions.get(&id) {
            let _ = self.events.try_send(action.to_string());
        }
    }

    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, event_id, data, ts) in events {
            self.event(id, event_id, data, ts);
        }
        Vec::new()
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn text_direction(&self) -> String {
        "ltr".into()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "normal".into()
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }
}

/// El menú exportado. Vive lo que la app.
pub struct MenuExport {
    state: Arc<Mutex<MenuState>>,
    conn: std::cell::RefCell<Option<zbus::blocking::Connection>>,
}

impl MenuExport {
    pub fn new() -> Self {
        Self { state: Arc::new(Mutex::new(MenuState::default())), conn: std::cell::RefCell::new(None) }
    }

    /// Cambia el estado. Si cambió, vuelve a registrar el menú: la barra lo lee de nuevo.
    pub fn set_state(&self, new: MenuState) {
        let changed = match self.state.lock() {
            Ok(mut s) if *s != new => {
                *s = new;
                true
            }
            _ => false,
        };
        if changed {
            self.register();
        }
    }

    fn register(&self) {
        let Some(conn) = self.conn.borrow().clone() else { return };
        // En otro hilo: la barra contesta a su ritmo y la interfaz no espera.
        std::thread::spawn(move || {
            let path = zbus::zvariant::ObjectPath::try_from(MENU_PATH).expect("ruta válida");
            if let Err(e) = conn.call_method(
                Some("com.canonical.AppMenu.Registrar"),
                "/com/canonical/AppMenu/Registrar",
                Some("com.canonical.AppMenu.Registrar"),
                "RegisterWindow",
                &(0u32, path),
            ) {
                tracing::info!("La barra no registró el menú global: {e}");
            }
        });
    }

    pub fn start(&self, app: &gtk4::Application) {
        let (tx, rx) = async_channel::unbounded::<String>();
        let server = MenuServer { state: self.state.clone(), events: tx };
        let conn = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.serve_at(MENU_PATH, server))
            .and_then(|b| b.build());
        match conn {
            Ok(c) => *self.conn.borrow_mut() = Some(c),
            Err(e) => {
                tracing::warn!("No se pudo exportar el menú global: {e}");
                return;
            }
        }
        self.register();

        let app = app.downgrade();
        glib::spawn_future_local(async move {
            while let Ok(action) = rx.recv().await {
                let Some(app) = app.upgrade() else { break };
                if let Some(a) = app.lookup_action(&action) {
                    if a.is_enabled() {
                        a.activate(None);
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_ids_are_stable_and_actions_mapped() {
        let state = MenuState { sidebar_visible: true, window_title: "Todo".into(), ..Default::default() };
        let (a, actions_a) = layout(&state);
        let other = MenuState { sidebar_visible: false, window_title: "Seguridad".into(), ..Default::default() };
        let (_, actions_b) = layout(&other);
        assert_eq!(a.len(), 6);
        assert_eq!(actions_a, actions_b, "los ids no dependen de los textos");
        assert!(actions_a.values().any(|a| *a == "lock"));
        assert!(actions_a.values().any(|a| *a == "toggle-sidebar"));
    }
}

//! Menú global: Notas, Archivo, Edición, Formato, Visualización, Ventana y Ayuda, por
//! `com.canonical.dbusmenu`. La barra lo encuentra por el PID de la ventana activa; el primero lleva
//! `x-malus-app-menu` y va en el menú con el nombre de la app.

use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use zbus::zvariant::{OwnedValue, StructureBuilder, Value};

const MENU_PATH: &str = "/org/malus_de/Notes/MenuBar";

/// Estado que cambia los menús.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MenuState {
    /// Órdenes apagadas.
    pub disabled: HashSet<String>,
    /// Órdenes con su marca puesta.
    pub on: HashSet<String>,
    pub sidebar: bool,
    pub counts: bool,
    pub pinned: bool,
    pub locked: bool,
    pub window_title: String,
}

enum Node {
    /// Texto, acción (`app.<acción>`; `None` = apagada siempre), atajo y si lleva marca.
    Item { label: String, action: Option<&'static str>, keys: &'static [&'static str], check: bool },
    Separator,
    Sub { label: String, children: Vec<Node> },
}

fn item(key: &str, action: &'static str, keys: &'static [&'static str]) -> Node {
    Node::Item { label: t(&format!("notes.{key}")).to_string(), action: Some(action), keys, check: false }
}

fn check(key: &str, action: &'static str, keys: &'static [&'static str]) -> Node {
    Node::Item { label: t(&format!("notes.{key}")).to_string(), action: Some(action), keys, check: true }
}

fn off(key: &str) -> Node {
    Node::Item { label: t(&format!("notes.{key}")).to_string(), action: None, keys: &[], check: false }
}

fn sub(key: &str, children: Vec<Node>) -> Node {
    Node::Sub { label: t(&format!("notes.{key}")).to_string(), children }
}

fn menus(state: &MenuState) -> Vec<(String, bool, Vec<Node>)> {
    use Node::Separator as Sep;
    let app = t("notes.app_name");
    let named = |key: &str, action: &'static str, keys: &'static [&'static str]| Node::Item {
        label: tf(&format!("notes.{key}"), &[("app", app)]),
        action: Some(action),
        keys,
        check: false,
    };
    vec![
        (
            app.to_string(),
            true,
            vec![
                named("menu_about", "about", &[]),
                Sep,
                item("menu_settings", "settings", &["Super", "comma"]),
                Sep,
                item("menu_close_locked", "close-locked", &[]),
                Sep,
                sub("menu_services", vec![off("menu_no_services")]),
                Sep,
                named("menu_hide", "hide", &["Super", "h"]),
                item("menu_hide_others", "hide-others", &["Alt", "Super", "h"]),
                off("menu_show_all"),
                Sep,
                named("menu_quit", "quit", &["Super", "q"]),
            ],
        ),
        (
            t("notes.menu_file").to_string(),
            false,
            vec![
                item("menu_new", "new", &["Super", "n"]),
                item("menu_new_folder", "new-folder", &["Shift", "Super", "n"]),
                item("menu_new_smart", "new-smart", &[]),
                Sep,
                item("menu_close", "close", &["Super", "w"]),
                item("menu_share", "share", &[]),
                Sep,
                item("menu_import", "import", &[]),
                item("menu_import_markdown", "import-markdown", &[]),
                Sep,
                sub(
                    "menu_export",
                    vec![
                        item("menu_export_pdf", "export-pdf", &[]),
                        item("menu_export_markdown", "export-markdown", &[]),
                        item("menu_export_text", "export-text", &[]),
                    ],
                ),
                Sep,
                item(if state.pinned { "unpin" } else { "pin" }, "pin", &[]),
                item(if state.locked { "unlock_note" } else { "lock_note" }, "lock", &[]),
                item("duplicate", "duplicate", &["Super", "d"]),
                Sep,
                item("menu_print", "print", &["Super", "p"]),
            ],
        ),
        (
            t("notes.menu_edit").to_string(),
            false,
            vec![
                item("menu_undo", "edit-undo", &["Super", "z"]),
                item("menu_redo", "edit-redo", &["Shift", "Super", "z"]),
                Sep,
                item("menu_cut", "edit-cut", &["Super", "x"]),
                item("menu_copy", "edit-copy", &["Super", "c"]),
                item("menu_copy_markdown", "copy-markdown", &[]),
                item("menu_paste", "edit-paste", &["Super", "v"]),
                item("menu_paste_plain", "paste-plain", &["Alt", "Shift", "Super", "v"]),
                item("menu_paste_markdown", "paste-markdown", &[]),
                item("menu_select_all", "edit-select-all", &["Super", "a"]),
                Sep,
                item("menu_delete_folder", "delete-folder", &[]),
                item("menu_rename_folder", "rename-folder", &[]),
                item("menu_delete_note", "delete", &["Super", "BackSpace"]),
                Sep,
                item("menu_attach", "attach", &["Shift", "Super", "a"]),
                item("menu_link", "link", &["Super", "k"]),
                item("menu_divider", "divider", &["Super", "l"]),
                item("menu_record", "record", &[]),
                Sep,
                sub(
                    "menu_find",
                    vec![
                        item("menu_find_list", "find-list", &["Alt", "Super", "f"]),
                        item("menu_find_note", "find", &["Super", "f"]),
                        item("menu_find_replace", "find-replace", &["Shift", "Super", "f"]),
                        item("menu_find_next", "find-next", &["Super", "g"]),
                        item("menu_find_previous", "find-previous", &["Shift", "Super", "g"]),
                    ],
                ),
                item("menu_write", "write", &[]),
                sub(
                    "menu_transform",
                    vec![item("menu_upper", "upper", &[]), item("menu_lower", "lower", &[]), item("menu_capital", "capital", &[])],
                ),
                Sep,
                item("menu_emoji", "edit-emoji", &["Control", "Super", "space"]),
            ],
        ),
        (
            t("notes.menu_format").to_string(),
            false,
            vec![
                check("style_title", "style-title", &["Shift", "Super", "t"]),
                check("style_heading", "style-heading", &["Shift", "Super", "h"]),
                check("style_subheading", "style-subheading", &["Shift", "Super", "j"]),
                check("style_body", "style-body", &["Shift", "Super", "b"]),
                check("style_mono", "style-mono", &["Shift", "Super", "m"]),
                check("style_bullet", "style-bullet", &["Shift", "Super", "7"]),
                check("style_dash", "style-dash", &["Shift", "Super", "8"]),
                check("style_number", "style-number", &["Shift", "Super", "9"]),
                check("style_quote", "quote", &["Super", "apostrophe"]),
                Sep,
                check("style_check", "style-check", &["Shift", "Super", "l"]),
                item("menu_checked", "checked", &["Shift", "Super", "u"]),
                sub(
                    "menu_more",
                    vec![
                        item("menu_check_all", "check-all", &[]),
                        item("menu_uncheck_all", "uncheck-all", &[]),
                        item("menu_sink_checked", "sink-checked", &[]),
                        item("menu_delete_checked", "delete-checked", &[]),
                    ],
                ),
                sub(
                    "menu_move_item",
                    vec![
                        item("menu_move_up", "item-up", &["Control", "Super", "Up"]),
                        item("menu_move_down", "item-down", &["Control", "Super", "Down"]),
                    ],
                ),
                Sep,
                item("tool_table", "table", &["Alt", "Super", "t"]),
                item("menu_table_text", "table-text", &[]),
                Sep,
                sub(
                    "menu_font",
                    vec![
                        check("mark_bold", "bold", &["Super", "b"]),
                        check("mark_italic", "italic", &["Super", "i"]),
                        check("mark_underline", "underline", &["Super", "u"]),
                        check("mark_strike", "strike", &[]),
                        check("mark_highlight", "highlight", &["Shift", "Super", "e"]),
                        Sep,
                        item("menu_bigger", "bigger", &["Super", "plus"]),
                        item("menu_smaller", "smaller", &["Super", "minus"]),
                        Sep,
                        sub(
                            "menu_baseline",
                            vec![
                                check("menu_baseline_normal", "baseline-normal", &[]),
                                check("menu_super", "baseline-super", &[]),
                                check("menu_sub", "baseline-sub", &[]),
                            ],
                        ),
                        Sep,
                        item("menu_copy_style", "copy-style", &["Alt", "Super", "c"]),
                        item("menu_paste_style", "paste-style", &["Alt", "Super", "v"]),
                        item("menu_clear_style", "clear-style", &[]),
                    ],
                ),
                sub(
                    "menu_align",
                    vec![
                        check("menu_align_start", "align-start", &[]),
                        check("menu_align_center", "align-center", &[]),
                        check("menu_align_end", "align-end", &[]),
                        check("menu_align_fill", "align-fill", &[]),
                    ],
                ),
                sub(
                    "menu_indent",
                    vec![
                        item("menu_indent_more", "indent", &["Super", "bracketright"]),
                        item("menu_indent_less", "outdent", &["Super", "bracketleft"]),
                    ],
                ),
                Sep,
                sub(
                    "menu_math",
                    vec![
                        check("menu_math_insert", "math-insert", &[]),
                        check("menu_math_suggest", "math-suggest", &[]),
                        check("menu_math_off", "math-off", &[]),
                    ],
                ),
            ],
        ),
        (
            t("notes.menu_view").to_string(),
            false,
            vec![
                check("view_list", "view-list", &["Super", "1"]),
                check("view_gallery", "view-gallery", &["Super", "2"]),
                Sep,
                sub("sort_by", sort_nodes()),
                sub("group_by_date", vec![check("on", "group-on", &[]), check("off", "group-off", &[])]),
                Sep,
                item(if state.sidebar { "menu_hide_sidebar" } else { "menu_show_sidebar" }, "toggle-sidebar", &["Control", "Super", "s"]),
                item(if state.counts { "menu_hide_counts" } else { "menu_show_counts" }, "toggle-counts", &[]),
                Sep,
                item("menu_browser", "browser", &["Super", "3"]),
                Sep,
                item("menu_zoom_in", "zoom-in", &["Shift", "Super", "period"]),
                item("menu_zoom_out", "zoom-out", &["Shift", "Super", "comma"]),
                item("menu_zoom_reset", "zoom-reset", &["Shift", "Super", "0"]),
                Sep,
                item("menu_fold", "fold", &[]),
                item("menu_unfold", "unfold", &[]),
                item("menu_fold_all", "fold-all", &[]),
                item("menu_unfold_all", "unfold-all", &[]),
                Sep,
                item("menu_fullscreen", "fullscreen", &["Control", "Super", "f"]),
            ],
        ),
        (
            t("notes.menu_window").to_string(),
            false,
            vec![
                item("menu_minimize", "minimize", &["Super", "m"]),
                item("menu_maximize", "maximize", &[]),
                Sep,
                item("menu_bring_all", "bring-front", &[]),
                Sep,
                Node::Item { label: state.window_title.clone(), action: Some("bring-front"), keys: &[], check: false },
            ],
        ),
        (t("notes.menu_help").to_string(), false, vec![named("menu_help_app", "help", &[])]),
    ]
}

fn sort_nodes() -> Vec<Node> {
    vec![
        check("sort_edited", "sort-edited", &[]),
        check("sort_created", "sort-created", &[]),
        check("sort_title", "sort-title", &[]),
        Node::Separator,
        check("sort_forward", "sort-forward", &[]),
        check("sort_backward", "sort-backward", &[]),
    ]
}

/// Todas las órdenes que salen en los menús.
pub fn names() -> HashSet<&'static str> {
    layout(&MenuState::default()).1.into_values().collect()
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
            if *check {
                let on = action.is_some_and(|a| state.on.contains(a));
                p.insert("toggle-type".to_string(), ov("checkmark"));
                p.insert("toggle-state".to_string(), ov(i32::from(on)));
            }
            node_value(id, p, Vec::new())
        }
        Node::Sub { label, children } => {
            p.insert("label".to_string(), ov(label.as_str()));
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
    fn ids_do_not_depend_on_the_state() {
        let (menus, actions) = layout(&MenuState::default());
        let other = MenuState { sidebar: true, pinned: true, window_title: "Otra".into(), ..Default::default() };
        assert_eq!(menus.len(), 7);
        assert_eq!(actions, layout(&other).1);
        assert!(names().contains("style-title"));
    }

    #[test]
    fn every_text_exists() {
        fn walk(nodes: &[Node]) {
            for node in nodes {
                match node {
                    Node::Item { label, .. } => assert!(!label.starts_with("notes."), "falta {label}"),
                    Node::Sub { label, children } => {
                        assert!(!label.starts_with("notes."), "falta {label}");
                        walk(children);
                    }
                    Node::Separator => {}
                }
            }
        }
        menus(&MenuState::default()).iter().for_each(|(_, _, nodes)| walk(nodes));
    }
}

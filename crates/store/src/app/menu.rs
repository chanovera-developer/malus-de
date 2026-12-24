//! Menú global: exporta los menús del App Store —el de la app, Edición, Tienda, Ventana y Ayuda—
//! por `com.canonical.dbusmenu` y los registra en la barra (`com.canonical.AppMenu.Registrar`),
//! que encuentra el menú por el PID de la ventana activa.
//!
//! Lo que Malus aún no ofrece (servicios, autorrelleno, dictado, pantalla dividida…) sale
//! desactivado, como hace macOS con lo que no se puede usar.

use super::SECTIONS;
use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::WindowPlace;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use zbus::zvariant::{OwnedValue, StructureBuilder, Value};

const MENU_PATH: &str = "/org/malus_de/Store/MenuBar";

/// Acciones que el compositor hace con la ventana.
pub const PLACES: [(&str, WindowPlace); 16] = [
    ("place-fill", WindowPlace::Fill),
    ("place-center", WindowPlace::Center),
    ("place-left", WindowPlace::Left),
    ("place-right", WindowPlace::Right),
    ("place-top", WindowPlace::Top),
    ("place-bottom", WindowPlace::Bottom),
    ("place-top-left", WindowPlace::TopLeft),
    ("place-top-right", WindowPlace::TopRight),
    ("place-bottom-left", WindowPlace::BottomLeft),
    ("place-bottom-right", WindowPlace::BottomRight),
    ("place-left-and-right", WindowPlace::LeftAndRight),
    ("place-right-and-left", WindowPlace::RightAndLeft),
    ("place-top-and-bottom", WindowPlace::TopAndBottom),
    ("place-bottom-and-top", WindowPlace::BottomAndTop),
    ("place-quarters", WindowPlace::Quarters),
    ("place-restore", WindowPlace::Restore),
];

/// Acciones de Edición y la del campo de texto a la que equivalen. En los campos de la Tienda no
/// hay formato, así que las dos formas de pegar hacen lo mismo.
pub const EDIT: [(&str, &str); 9] = [
    ("edit-undo", "text.undo"),
    ("edit-redo", "text.redo"),
    ("edit-cut", "clipboard.cut"),
    ("edit-copy", "clipboard.copy"),
    ("edit-paste", "clipboard.paste"),
    ("edit-paste-plain", "clipboard.paste"),
    ("edit-delete", "selection.delete"),
    ("edit-select-all", "selection.select-all"),
    ("edit-emoji", "misc.insert-emoji"),
];

/// Estado que cambia los menús.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MenuState {
    /// Acciones desactivadas.
    pub disabled: HashSet<String>,
    pub fullscreen: bool,
}

type Keys = &'static [&'static str];

/// Nodo del menú.
enum Node {
    /// Una entrada; sin acción (`app.<acción>`) sale siempre desactivada.
    Item { label: String, icon: &'static str, action: Option<String>, keys: Vec<String>, check: bool },
    Header(String),
    Separator,
    Sub { label: String, icon: &'static str, children: Vec<Node>, enabled: bool },
}

impl Node {
    fn icon(mut self, name: &'static str) -> Self {
        if let Node::Item { icon, .. } | Node::Sub { icon, .. } = &mut self {
            *icon = name;
        }
        self
    }

    /// Con ✓ delante.
    fn checked(mut self) -> Self {
        if let Node::Item { check, .. } = &mut self {
            *check = true;
        }
        self
    }
}

fn node(label: &str, action: Option<&str>, keys: Keys) -> Node {
    Node::Item {
        label: label.into(),
        icon: "",
        action: action.map(Into::into),
        keys: keys.iter().map(|k| k.to_string()).collect(),
        check: false,
    }
}

/// Texto por su clave en `store.menu_…`, acción y atajo.
fn item(key: &str, action: &str, keys: Keys) -> Node {
    node(t(&format!("store.menu_{key}")), Some(action), keys)
}

fn off(key: &str) -> Node {
    node(t(&format!("store.menu_{key}")), None, &[])
}

fn sub(key: &str, enabled: bool, children: Vec<Node>) -> Node {
    Node::Sub { label: t(&format!("store.menu_{key}")).into(), icon: "", children, enabled }
}

/// Un menú de la barra.
struct Menu {
    title: &'static str,
    /// Propiedad con la que la barra sabe que es uno especial.
    role: Option<&'static str>,
    items: Vec<Node>,
}

fn menus(state: &MenuState) -> Vec<Menu> {
    use Node::Separator as Sep;
    let app = t("store.app_name");
    let named = |key: &str, action: &str, keys: Keys| node(&tf(&format!("store.menu_{key}"), &[("app", app)]), Some(action), keys);
    let header = |key: &str| Node::Header(t(&format!("store.menu_{key}")).into());

    let mut sections: Vec<Node> = SECTIONS
        .iter()
        .enumerate()
        .map(|(i, (id, icon))| Node::Item {
            label: t(&format!("store.nav_{id}")).into(),
            icon,
            action: Some(format!("go-{id}")),
            keys: vec!["Super".into(), (i + 1).to_string()],
            check: false,
        })
        .collect();
    let mut store = vec![
        item("back", "back", &["Super", "bracketleft"]),
        item("refresh", "refresh", &["Super", "r"]),
        Sep,
        item("find", "find", &["Super", "f"]).icon("edit-find-symbolic"),
        Sep,
        item("see_all", "see-all", &["Shift", "Super", "s"]),
        Sep,
    ];
    store.append(&mut sections);
    store.extend([
        Sep,
        item("update_all", "update-all", &[]),
        Sep,
        item("account", "account", &["Super", "0"]),
    ]);

    vec![
        Menu {
            title: app,
            role: Some("x-malus-app-menu"),
            items: vec![
                named("about", "about", &[]),
                Sep,
                item("settings", "settings", &["Super", "comma"]).icon("emblem-system-symbolic"),
                item("sources", "sources", &[]),
                item("add_source", "add-source", &[]),
                Sep,
                sub("services", true, vec![off("no_services"), Sep, off("services_settings")]),
                Sep,
                named("hide", "hide", &["Super", "h"]),
                item("hide_others", "hide-others", &["Alt", "Super", "h"]),
                off("show_all"),
                Sep,
                named("quit", "quit", &["Super", "q"]),
            ],
        },
        Menu {
            title: t("store.menu_edit"),
            role: None,
            items: vec![
                item("undo", "edit-undo", &["Super", "z"]),
                item("redo", "edit-redo", &["Shift", "Super", "z"]),
                Sep,
                item("cut", "edit-cut", &["Super", "x"]),
                item("copy", "edit-copy", &["Super", "c"]),
                item("paste", "edit-paste", &["Super", "v"]),
                item("paste_plain", "edit-paste-plain", &["Alt", "Shift", "Super", "v"]),
                item("delete", "edit-delete", &[]),
                item("select_all", "edit-select-all", &["Super", "a"]),
                Sep,
                sub("writing", false, vec![off("writing_show"), off("writing_proofread"), off("writing_rewrite"), off("writing_make")]),
                Sep,
                sub("autofill", false, vec![off("autofill_contact"), off("autofill_passwords"), off("autofill_cards")]).icon("menu-autofill-symbolic"),
                off("dictation").icon("audio-input-microphone-symbolic"),
                item("emoji", "edit-emoji", &[]).icon("face-smile-symbolic"),
            ],
        },
        Menu { title: t("store.menu_store"), role: None, items: store },
        Menu {
            title: t("store.menu_window"),
            role: None,
            items: vec![
                item("close", "close", &["Super", "w"]),
                item("minimize", "minimize", &["Super", "m"]),
                item("maximize", "maximize", &["Shift", "Super", "Return"]),
                item("fill", "place-fill", &["Super", "Up"]),
                item("center", "place-center", &[]),
                Sep,
                sub(
                    "move",
                    !state.fullscreen,
                    vec![
                        header("halves"),
                        item("left", "place-left", &["Super", "Left"]).icon("menu-window-left-symbolic"),
                        item("right", "place-right", &["Super", "Right"]).icon("menu-window-right-symbolic"),
                        item("top", "place-top", &[]).icon("menu-window-top-symbolic"),
                        item("bottom", "place-bottom", &[]).icon("menu-window-bottom-symbolic"),
                        Sep,
                        header("quarters"),
                        item("top_left", "place-top-left", &[]).icon("menu-window-top-left-symbolic"),
                        item("top_right", "place-top-right", &[]).icon("menu-window-top-right-symbolic"),
                        item("bottom_left", "place-bottom-left", &[]).icon("menu-window-bottom-left-symbolic"),
                        item("bottom_right", "place-bottom-right", &[]).icon("menu-window-bottom-right-symbolic"),
                        Sep,
                        header("arrange"),
                        item("left_and_right", "place-left-and-right", &[]).icon("menu-window-columns-symbolic"),
                        item("right_and_left", "place-right-and-left", &[]).icon("menu-window-columns-symbolic"),
                        item("top_and_bottom", "place-top-and-bottom", &[]).icon("menu-window-rows-symbolic"),
                        item("bottom_and_top", "place-bottom-and-top", &[]).icon("menu-window-rows-symbolic"),
                        item("in_quarters", "place-quarters", &[]).icon("menu-window-quarters-symbolic"),
                        Sep,
                        item("restore", "place-restore", &["Super", "Down"]),
                    ],
                )
                .icon("menu-window-move-symbolic"),
                sub("tile", false, vec![off("tile_left"), off("tile_right")]).icon("menu-window-columns-symbolic"),
                Sep,
                item(if state.fullscreen { "exit_fullscreen" } else { "fullscreen" }, "fullscreen", &["Control", "Super", "f"]),
                Sep,
                item("bring_all", "bring-front", &[]),
                off("remove_from_set"),
                Sep,
                node(app, Some("bring-front"), &[]).icon("menu-window-symbolic").checked(),
            ],
        },
        Menu {
            title: t("store.menu_help"),
            role: Some("x-malus-help-menu"),
            items: vec![
                named("help_app", "help", &["Super", "question"]).icon("menu-tips-symbolic"),
                named("privacy", "privacy", &[]).icon("menu-privacy-symbolic"),
            ],
        },
    ]
}

fn ov<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
    OwnedValue::try_from(v.into()).expect("valor D-Bus sin descriptores")
}

fn node_value(id: i32, props: HashMap<String, OwnedValue>, children: Vec<OwnedValue>) -> OwnedValue {
    let s = StructureBuilder::new().add_field(id).add_field(props).add_field(children).build();
    ov(s)
}

type Props = HashMap<String, OwnedValue>;
/// Qué acción lanza cada id.
type Actions = HashMap<i32, String>;

/// Convierte el árbol en valores dbusmenu; los ids se asignan en orden (el árbol no cambia
/// de forma, solo de textos y estados).
fn encode(node: &Node, next: &mut i32, state: &MenuState, actions: &mut Actions) -> OwnedValue {
    *next += 1;
    let id = *next;
    let mut p = Props::new();
    let mut set = |key: &str, value: OwnedValue| drop(p.insert(key.into(), value));
    let mut kids = Vec::new();
    match node {
        Node::Separator => set("type", ov("separator")),
        Node::Header(label) => {
            set("label", ov(label.as_str()));
            set("enabled", ov(false));
            set("x-malus-header", ov(true));
        }
        Node::Item { label, icon, action, keys, check } => {
            set("label", ov(label.as_str()));
            set("enabled", ov(action.as_ref().is_some_and(|a| !state.disabled.contains(a))));
            if !icon.is_empty() {
                set("icon-name", ov(*icon));
            }
            if !keys.is_empty() {
                set("shortcut", ov(vec![keys.clone()]));
            }
            if *check {
                set("toggle-type", ov("checkmark"));
                set("toggle-state", ov(1i32));
            }
            if let Some(action) = action {
                actions.insert(id, action.clone());
            }
        }
        Node::Sub { label, icon, children, enabled } => {
            set("label", ov(label.as_str()));
            set("enabled", ov(*enabled));
            set("children-display", ov("submenu"));
            if !icon.is_empty() {
                set("icon-name", ov(*icon));
            }
            kids = children.iter().map(|c| encode(c, next, state, actions)).collect();
        }
    }
    node_value(id, p, kids)
}

fn layout(state: &MenuState) -> (Vec<OwnedValue>, Actions) {
    let mut actions = Actions::new();
    let mut next = 0;
    let menus = menus(state)
        .into_iter()
        .map(|menu| {
            next += 1;
            let id = next;
            let kids = menu.items.iter().map(|c| encode(c, &mut next, state, &mut actions)).collect();
            let mut p = Props::new();
            p.insert("label".into(), ov(menu.title));
            p.insert("children-display".into(), ov("submenu"));
            if let Some(role) = menu.role {
                p.insert(role.into(), ov(true));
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

    fn walk(nodes: &[Node], f: &mut impl FnMut(&Node)) {
        for n in nodes {
            f(n);
            if let Node::Sub { children, .. } = n {
                walk(children, f);
            }
        }
    }

    #[test]
    fn menus_follow_the_app_store() {
        let state = MenuState { disabled: HashSet::from(["back".to_string()]), fullscreen: true };
        let menus = menus(&state);
        let roles: Vec<_> = menus.iter().map(|m| m.role).collect();
        assert_eq!(roles, [Some("x-malus-app-menu"), None, None, None, Some("x-malus-help-menu")]);
        let (mut texts, mut icons, mut actions) = (Vec::new(), Vec::new(), HashSet::new());
        for m in &menus {
            walk(&m.items, &mut |n| match n {
                Node::Item { label, icon, action, .. } => {
                    texts.push(label.clone());
                    icons.push(*icon);
                    actions.extend(action.clone());
                }
                Node::Sub { label, icon, .. } => {
                    texts.push(label.clone());
                    icons.push(*icon);
                }
                Node::Header(label) => texts.push(label.clone()),
                Node::Separator => {}
            });
        }
        // Un texto sin traducir sale con su clave.
        assert!(texts.iter().all(|l| !l.starts_with("store.") && !l.contains('{')), "{texts:?}");
        // Todas las que se definen aquí están en algún menú.
        for (name, _) in PLACES {
            assert!(actions.contains(name), "{name}");
        }
        for (name, _) in EDIT {
            assert!(actions.contains(name), "{name}");
        }
        let theme = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons/Malus");
        for icon in icons.iter().filter(|i| !i.is_empty()) {
            let found = std::fs::read_dir(&theme).unwrap().flatten().any(|d| d.path().join(format!("symbolic/{icon}.svg")).exists());
            assert!(found, "{icon}");
        }
        assert_eq!(layout(&state).1.values().collect::<HashSet<_>>().len(), actions.len());
    }
}

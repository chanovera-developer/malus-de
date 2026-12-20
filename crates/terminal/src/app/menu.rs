//! Menú global de Terminal vía `com.canonical.dbusmenu` (`x-malus-app-menu`).

use gtk4::glib;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use terminal_core::profile::builtin_palettes;
use zbus::zvariant::{OwnedValue, StructureBuilder, Value};

const MENU_PATH: &str = "/org/malus_de/Terminal/MenuBar";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerminalMenuState {
    pub active_profile_id: String,
    pub autosuggestions: bool,
    pub syntax_highlighting: bool,
    pub marquee: bool,
}

enum Node {
    Item {
        label: String,
        action: Option<String>,
        keys: &'static [&'static str],
        check: Option<bool>,
    },
    Separator,
}

fn item(label: &str, action: &str, keys: &'static [&'static str]) -> Node {
    Node::Item {
        label: label.to_string(),
        action: Some(action.to_string()),
        keys,
        check: None,
    }
}

fn check_item(label: &str, action: &str, keys: &'static [&'static str], checked: bool) -> Node {
    Node::Item {
        label: label.to_string(),
        action: Some(action.to_string()),
        keys,
        check: Some(checked),
    }
}

fn menus(state: &TerminalMenuState) -> Vec<(String, bool, Vec<Node>)> {
    use Node::Separator as Sep;
    let mut profile_nodes = vec![check_item(
        "Automático (Malus Glass)",
        "profile:auto",
        &[],
        state.active_profile_id == "auto",
    )];
    profile_nodes.push(Sep);
    for p in builtin_palettes() {
        profile_nodes.push(check_item(
            p.label,
            &format!("profile:{}", p.id),
            &[],
            state.active_profile_id == p.id,
        ));
    }

    vec![
        (
            "Terminal".to_string(),
            true,
            vec![
                item("Configuración…", "prefs", &["Super", "comma"]),
                Sep,
                item("Salir de Terminal", "quit", &["Super", "q"]),
            ],
        ),
        (
            "Shell".to_string(),
            false,
            vec![
                item("Nueva ventana", "new-window", &["Super", "n"]),
                item("Nueva pestaña", "new-tab", &["Super", "t"]),
                Sep,
                item("Dividir verticalmente", "split-h", &["Super", "d"]),
                item("Dividir horizontalmente", "split-v", &["Shift", "Super", "d"]),
                Sep,
                item("Cerrar panel / pestaña", "close-pane", &["Super", "w"]),
            ],
        ),
        (
            "Edición".to_string(),
            false,
            vec![
                item("Copiar", "copy", &["Super", "c"]),
                item("Pegar", "paste", &["Super", "v"]),
                Sep,
                item("Buscar…", "find", &["Super", "f"]),
                item("Limpiar pantalla", "clear", &["Super", "k"]),
            ],
        ),
        (
            "Visualización".to_string(),
            false,
            vec![
                item("Aumentar tamaño", "zoom-in", &["Super", "plus"]),
                item("Reducir tamaño", "zoom-out", &["Super", "minus"]),
                item("Tamaño real", "zoom-reset", &["Super", "0"]),
                Sep,
                check_item("Autosugerencias del historial", "toggle-suggest", &[], state.autosuggestions),
                check_item("Resaltado de sintaxis", "toggle-syntax", &[], state.syntax_highlighting),
                check_item("Marquesina en pestañas", "toggle-marquee", &[], state.marquee),
            ],
        ),
        ("Perfiles".to_string(), false, profile_nodes),
    ]
}

type ItemMap = HashMap<i32, String>;

/// Nodo de `GetLayout`: id, propiedades e hijos (firma `(ia{sv}av)` de dbusmenu).
type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn ov<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
    OwnedValue::try_from(v.into()).expect("valor D-Bus sin descriptores")
}

fn node_value(id: i32, props: HashMap<String, OwnedValue>, children: Vec<OwnedValue>) -> OwnedValue {
    let s = StructureBuilder::new()
        .add_field(id)
        .add_field(props)
        .add_field(children)
        .build();
    ov(s)
}

fn encode_node(
    node: &Node,
    next_id: &mut i32,
    actions: &mut ItemMap,
) -> OwnedValue {
    *next_id += 1;
    let id = *next_id;
    let mut props: HashMap<String, OwnedValue> = HashMap::new();

    match node {
        Node::Separator => {
            props.insert("type".to_string(), ov("separator"));
            node_value(id, props, Vec::new())
        }
        Node::Item {
            label,
            action,
            keys,
            check,
        } => {
            props.insert("label".to_string(), ov(label.as_str()));
            props.insert("enabled".to_string(), ov(action.is_some()));
            if let Some(act) = action {
                actions.insert(id, act.clone());
            }
            if !keys.is_empty() {
                let combo: Vec<String> = keys.iter().map(|s| (*s).to_string()).collect();
                props.insert("shortcut".to_string(), ov(vec![combo]));
            }
            if let Some(checked) = check {
                props.insert("toggle-type".to_string(), ov("checkmark"));
                props.insert("toggle-state".to_string(), ov(i32::from(*checked)));
            }
            node_value(id, props, Vec::new())
        }
    }
}

fn build_layout(state: &TerminalMenuState) -> (Vec<OwnedValue>, ItemMap) {
    let mut next_id = 0i32;
    let mut actions = HashMap::new();
    let top_menus = menus(state)
        .into_iter()
        .map(|(title, is_app_menu, children)| {
            next_id += 1;
            let id = next_id;
            let kids = children
                .iter()
                .map(|c| encode_node(c, &mut next_id, &mut actions))
                .collect();
            let mut props = HashMap::new();
            props.insert("label".to_string(), ov(title.as_str()));
            props.insert("enabled".to_string(), ov(true));
            props.insert("children-display".to_string(), ov("submenu"));
            if is_app_menu {
                props.insert("x-malus-app-menu".to_string(), ov(true));
            }
            node_value(id, props, kids)
        })
        .collect();
    (top_menus, actions)
}

struct MenuServer {
    state: Arc<Mutex<TerminalMenuState>>,
    events: async_channel::Sender<String>,
}

impl MenuServer {
    fn snapshot(&self) -> TerminalMenuState {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl MenuServer {
    fn get_layout(
        &self,
        _parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, Layout) {
        let (top_menus, _) = build_layout(&self.snapshot());
        let mut root_props = HashMap::new();
        root_props.insert("children-display".to_string(), ov("submenu"));
        (1, (0, root_props, top_menus))
    }

    fn get_group_properties(
        &self,
        _ids: Vec<i32>,
        _names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        Vec::new()
    }

    fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        let (_, map) = build_layout(&self.snapshot());
        if let Some(action) = map.get(&id) {
            let _ = self.events.try_send(action.clone());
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
    fn status(&self) -> String {
        "normal".into()
    }

    #[zbus(property)]
    fn text_direction(&self) -> String {
        "ltr".into()
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }
}

pub struct TerminalMenuExport {
    state: Arc<Mutex<TerminalMenuState>>,
    conn: std::cell::RefCell<Option<zbus::blocking::Connection>>,
}

impl TerminalMenuExport {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(TerminalMenuState::default())),
            conn: std::cell::RefCell::new(None),
        }
    }

    pub fn set_state(&self, next: TerminalMenuState) {
        let changed = match self.state.lock() {
            Ok(mut cur) if *cur != next => {
                *cur = next;
                true
            }
            _ => false,
        };
        if changed {
            self.register();
        }
    }

    fn register(&self) {
        let Some(conn) = self.conn.borrow().clone() else {
            return;
        };
        std::thread::spawn(move || {
            let path = zbus::zvariant::ObjectPath::try_from(MENU_PATH).expect("menu path");
            let _ = conn.call_method(
                Some("com.canonical.AppMenu.Registrar"),
                "/com/canonical/AppMenu/Registrar",
                Some("com.canonical.AppMenu.Registrar"),
                "RegisterWindow",
                &(0u32, path),
            );
        });
    }

    pub fn start(&self, on_action: Rc<dyn Fn(String)>) {
        let (tx, rx) = async_channel::unbounded::<String>();
        let server = MenuServer {
            state: self.state.clone(),
            events: tx,
        };
        if let Ok(conn) = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.serve_at(MENU_PATH, server))
            .and_then(|b| b.build())
        {
            *self.conn.borrow_mut() = Some(conn);
            self.register();
        }
        glib::spawn_future_local(async move {
            while let Ok(act) = rx.recv().await {
                on_action(act);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Type;

    #[test]
    fn dbusmenu_get_layout_signature_matches_top_bar() {
        assert_eq!(<(u32, Layout) as Type>::signature().as_str(), "(u(ia{sv}av))");
    }

    #[test]
    fn menu_tree_contains_expected_menus_and_actions() {
        let (top_menus, actions) = build_layout(&TerminalMenuState {
            active_profile_id: "auto".to_string(),
            autosuggestions: true,
            syntax_highlighting: true,
            marquee: true,
        });
        assert_eq!(top_menus.len(), 5);
        assert!(actions.values().any(|a| a == "prefs"));
        assert!(actions.values().any(|a| a == "split-h"));
        assert!(actions.values().any(|a| a == "close-pane"));
        assert!(actions.values().any(|a| a == "profile:auto"));
    }
}

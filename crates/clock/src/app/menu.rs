//! Menú global de Reloj (Reloj, Archivo, Edición, Visualización, Ventana y Ayuda) vía
//! `com.canonical.dbusmenu`, idéntico al menú de macOS Reloj.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use clock_core::model::{format_duration_long, RecentTimer, StopwatchStyle, Tab};
use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use malus_de_common::is_spanish_locale;
use zbus::zvariant::{OwnedValue, StructureBuilder, Value};

const MENU_PATH: &str = "/org/malus_de/Clock/MenuBar";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuState {
    pub active_tab: Tab,
    pub stopwatch_style: StopwatchStyle,
    pub recents: Vec<RecentTimer>,
}

enum Node {
    Item {
        label: String,
        action: Option<String>,
        keys: &'static [&'static str],
        check: bool,
        checked: bool,
    },
    Separator,
    Sub {
        label: String,
        enabled: bool,
        children: Vec<Node>,
    },
}

fn item(key: &str, action: &str, keys: &'static [&'static str]) -> Node {
    Node::Item {
        label: t(&format!("clock.{key}")).to_string(),
        action: Some(action.to_string()),
        keys,
        check: false,
        checked: false,
    }
}

fn check_item(key: &str, action: &str, keys: &'static [&'static str], checked: bool) -> Node {
    Node::Item {
        label: t(&format!("clock.{key}")).to_string(),
        action: Some(action.to_string()),
        keys,
        check: true,
        checked,
    }
}

fn off(key: &str) -> Node {
    Node::Item {
        label: t(&format!("clock.{key}")).to_string(),
        action: None,
        keys: &[],
        check: false,
        checked: false,
    }
}

fn menus(state: &MenuState) -> Vec<(String, bool, Vec<Node>)> {
    use Node::Separator as Sep;
    let app = t("clock.app_name");
    let spanish = is_spanish_locale();
    let named = |key: &str, action: &str, keys: &'static [&'static str]| Node::Item {
        label: tf(&format!("clock.{key}"), &[("app", app)]),
        action: Some(action.to_string()),
        keys,
        check: false,
        checked: false,
    };

    let recent_children: Vec<Node> = state
        .recents
        .iter()
        .enumerate()
        .map(|(idx, r)| {
            let dur = format_duration_long(r.duration_secs, spanish);
            let label = if r.label.trim().is_empty() {
                dur
            } else {
                format!("{} — {dur}", r.label)
            };
            Node::Item {
                label,
                action: Some(format!("start-recent-{idx}")),
                keys: &[],
                check: false,
                checked: false,
            }
        })
        .collect();

    vec![
        (
            app.to_string(),
            true,
            vec![
                named("menu_about", "about", &[]),
                Sep,
                Node::Sub {
                    label: t("clock.menu_services").to_string(),
                    enabled: true,
                    children: vec![off("menu_no_services")],
                },
                Sep,
                named("menu_hide", "hide", &["Super", "h"]),
                item("menu_hide_others", "hide-others", &["Alt", "Super", "h"]),
                off("menu_show_all"),
                Sep,
                named("menu_quit", "quit", &["Super", "q"]),
            ],
        ),
        (
            t("clock.menu_file").to_string(),
            false,
            vec![
                Node::Sub {
                    label: t("clock.menu_start_recent").to_string(),
                    enabled: !recent_children.is_empty(),
                    children: if recent_children.is_empty() {
                        vec![off("menu_no_recents")]
                    } else {
                        recent_children
                    },
                },
                item("menu_start_pomodoro", "start-pomodoro", &["Super", "p"]),
                Sep,
                item("menu_close", "close", &["Super", "w"]),
            ],
        ),
        (
            t("clock.menu_edit").to_string(),
            false,
            vec![
                off("menu_undo"),
                off("menu_redo"),
                Sep,
                item("menu_cut", "edit-cut", &["Super", "x"]),
                item("menu_copy", "edit-copy", &["Super", "c"]),
                item("menu_paste", "edit-paste", &["Super", "v"]),
                off("menu_delete"),
                item("menu_select_all", "edit-select-all", &["Super", "a"]),
            ],
        ),
        (
            t("clock.menu_view").to_string(),
            false,
            vec![
                check_item("tab_world", "tab-world", &["Super", "1"], state.active_tab == Tab::WorldClock),
                check_item("tab_alarms", "tab-alarms", &["Super", "2"], state.active_tab == Tab::Alarms),
                check_item("tab_stopwatch", "tab-stopwatch", &["Super", "3"], state.active_tab == Tab::Stopwatch),
                check_item("tab_timers", "tab-timers", &["Super", "4"], state.active_tab == Tab::Timers),
                Sep,
                check_item(
                    "menu_sw_digital",
                    "sw-digital",
                    &[],
                    state.stopwatch_style == StopwatchStyle::Digital,
                ),
                check_item(
                    "menu_sw_analog",
                    "sw-analog",
                    &[],
                    state.stopwatch_style == StopwatchStyle::Analog,
                ),
            ],
        ),
        (
            t("clock.menu_window").to_string(),
            false,
            vec![
                item("menu_minimize", "minimize", &["Super", "m"]),
                item("menu_maximize", "maximize", &[]),
                Sep,
                item("menu_bring_all", "present", &[]),
                Sep,
                Node::Item {
                    label: app.to_string(),
                    action: Some("present".to_string()),
                    keys: &[],
                    check: true,
                    checked: true,
                },
            ],
        ),
        (
            t("clock.menu_help").to_string(),
            false,
            vec![named("menu_app_help", "about", &[])],
        ),
    ]
}

fn ov<T: Into<Value<'static>>>(v: T) -> OwnedValue {
    OwnedValue::try_from(v.into()).expect("valor zvariant válido")
}

fn node_value(id: i32, props: HashMap<String, OwnedValue>, children: Vec<OwnedValue>) -> OwnedValue {
    let s = StructureBuilder::new()
        .add_field(id)
        .add_field(props)
        .add_field(children)
        .build();
    OwnedValue::try_from(Value::from(s)).expect("OwnedValue")
}

fn shortcut_value(keys: &[&str]) -> OwnedValue {
    let inner: Vec<String> = keys.iter().map(|k| (*k).to_string()).collect();
    let outer: Vec<Vec<String>> = vec![inner];
    ov(outer)
}

fn layout(state: &MenuState) -> (Vec<OwnedValue>, HashMap<i32, String>) {
    let mut next_id = 1i32;
    let mut actions = HashMap::new();

    fn build_nodes(
        nodes: Vec<Node>,
        next_id: &mut i32,
        actions: &mut HashMap<i32, String>,
    ) -> Vec<OwnedValue> {
        let mut out = Vec::with_capacity(nodes.len());
        for node in nodes {
            let id = *next_id;
            *next_id += 1;
            let mut p = HashMap::new();
            match node {
                Node::Separator => {
                    p.insert("type".to_string(), ov("separator"));
                    out.push(node_value(id, p, Vec::new()));
                }
                Node::Item {
                    label,
                    action,
                    keys,
                    check,
                    checked,
                } => {
                    p.insert("label".to_string(), ov(label));
                    p.insert("enabled".to_string(), ov(action.is_some()));
                    if !keys.is_empty() {
                        p.insert("shortcut".to_string(), shortcut_value(keys));
                    }
                    if check {
                        p.insert("toggle-type".to_string(), ov("checkmark"));
                        p.insert("toggle-state".to_string(), ov(if checked { 1i32 } else { 0i32 }));
                    }
                    if let Some(a) = action {
                        actions.insert(id, a);
                    }
                    out.push(node_value(id, p, Vec::new()));
                }
                Node::Sub {
                    label,
                    enabled,
                    children,
                } => {
                    p.insert("label".to_string(), ov(label));
                    p.insert("enabled".to_string(), ov(enabled));
                    p.insert("children-display".to_string(), ov("submenu"));
                    let kids = build_nodes(children, next_id, actions);
                    out.push(node_value(id, p, kids));
                }
            }
        }
        out
    }

    let built = menus(state)
        .into_iter()
        .map(|(title, is_app, nodes)| {
            let id = next_id;
            next_id += 1;
            let kids = build_nodes(nodes, &mut next_id, &mut actions);
            let mut p = HashMap::new();
            p.insert("label".to_string(), ov(title));
            p.insert("children-display".to_string(), ov("submenu"));
            if is_app {
                p.insert("x-malus-app-menu".to_string(), ov(true));
            }
            node_value(id, p, kids)
        })
        .collect();
    (built, actions)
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

pub struct MenuExport {
    state: Arc<Mutex<MenuState>>,
    conn: std::cell::RefCell<Option<zbus::blocking::Connection>>,
}

impl MenuExport {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(MenuState::default())),
            conn: std::cell::RefCell::new(None),
        }
    }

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
        let Some(conn) = self.conn.borrow().clone() else {
            return;
        };
        std::thread::spawn(move || {
            let path = zbus::zvariant::ObjectPath::try_from(MENU_PATH).expect("ruta válida");
            if let Err(e) = conn.call_method(
                Some("com.canonical.AppMenu.Registrar"),
                "/com/canonical/AppMenu/Registrar",
                Some("com.canonical.AppMenu.Registrar"),
                "RegisterWindow",
                &(0u32, path),
            ) {
                tracing::info!("La barra no registró el menú global de Reloj: {e}");
            }
        });
    }

    pub fn start(&self, app: &gtk4::Application, on_recent: Rc<dyn Fn(usize)>) {
        let (tx, rx) = async_channel::unbounded::<String>();
        let server = MenuServer {
            state: self.state.clone(),
            events: tx,
        };
        let conn = zbus::blocking::connection::Builder::session()
            .and_then(|b| b.serve_at(MENU_PATH, server))
            .and_then(|b| b.build());
        match conn {
            Ok(c) => *self.conn.borrow_mut() = Some(c),
            Err(e) => {
                tracing::warn!("No se pudo exportar el menú global de Reloj: {e}");
                return;
            }
        }
        self.register();

        let app = app.downgrade();
        glib::spawn_future_local(async move {
            while let Ok(action) = rx.recv().await {
                if let Some(rest) = action.strip_prefix("start-recent-") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        on_recent(idx);
                    }
                    continue;
                }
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

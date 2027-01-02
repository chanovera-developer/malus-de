//! Menú global de Cámara (`com.canonical.dbusmenu`) para la barra superior de Malus DE.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use zbus::zvariant::{OwnedValue, StructureBuilder, Value};

const MENU_PATH: &str = "/org/malus_de/Camera/MenuBar";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuState {
    pub video_mode: bool,
    pub recording: bool,
    pub mirror: bool,
    pub show_grid: bool,
    pub show_filters: bool,
    pub show_gallery: bool,
    pub mic_enabled: bool,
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
}

fn item(key: &str, action: &str, keys: &'static [&'static str]) -> Node {
    Node::Item {
        label: t(&format!("camera.{key}")).to_string(),
        action: Some(action.to_string()),
        keys,
        check: false,
        checked: false,
    }
}

fn check_item(key: &str, action: &str, keys: &'static [&'static str], checked: bool) -> Node {
    Node::Item {
        label: t(&format!("camera.{key}")).to_string(),
        action: Some(action.to_string()),
        keys,
        check: true,
        checked,
    }
}

fn menus(state: &MenuState) -> Vec<(String, bool, Vec<Node>)> {
    use Node::Separator as Sep;
    let app = t("camera.app_name");
    let named = |key: &str, action: &str, keys: &'static [&'static str]| Node::Item {
        label: tf(&format!("camera.{key}"), &[("app", app)]),
        action: Some(action.to_string()),
        keys,
        check: false,
        checked: false,
    };

    let capture_key = if state.video_mode {
        if state.recording {
            "stop_recording"
        } else {
            "start_recording"
        }
    } else {
        "take_photo"
    };

    vec![
        (
            app.to_string(),
            true,
            vec![
                named("menu_about", "about", &[]),
                Sep,
                named("menu_quit", "quit", &["Control", "q"]),
            ],
        ),
        (
            t("camera.menu_file").to_string(),
            false,
            vec![
                item(capture_key, "shutter", &["space"]),
                Sep,
                check_item("mode_photo", "mode-photo", &["1"], !state.video_mode),
                check_item("mode_video", "mode-video", &["2"], state.video_mode),
                Sep,
                item("open_folder", "open-folder", &["Control", "o"]),
                Sep,
                item("menu_close", "close", &["Control", "w"]),
            ],
        ),
        (
            t("camera.menu_view").to_string(),
            false,
            vec![
                check_item("mirror", "toggle-mirror", &["m"], state.mirror),
                check_item("grid", "toggle-grid", &["g"], state.show_grid),
                check_item("filters", "toggle-filters", &["f"], state.show_filters),
                check_item("gallery", "toggle-gallery", &[], state.show_gallery),
                check_item("mic_on", "toggle-mic", &[], state.mic_enabled),
                Sep,
                item("refresh_cameras", "refresh-cameras", &["Control", "r"]),
            ],
        ),
        (
            t("camera.menu_window").to_string(),
            false,
            vec![
                item("menu_minimize", "minimize", &[]),
                item("menu_zoom", "zoom", &[]),
            ],
        ),
    ]
}

fn ov<T: Into<Value<'static>>>(v: T) -> OwnedValue {
    OwnedValue::try_from(v.into()).expect("valor zvariant válido")
}

fn node_value(
    id: i32,
    props: HashMap<String, OwnedValue>,
    children: Vec<OwnedValue>,
) -> OwnedValue {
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

    let built = menus(state)
        .into_iter()
        .map(|(title, is_app, nodes)| {
            let menu_id = next_id;
            next_id += 1;
            let mut kids = Vec::with_capacity(nodes.len());
            for node in nodes {
                let id = next_id;
                next_id += 1;
                let mut p = HashMap::new();
                match node {
                    Node::Separator => {
                        p.insert("type".to_string(), ov("separator"));
                        kids.push(node_value(id, p, Vec::new()));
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
                            p.insert(
                                "toggle-state".to_string(),
                                ov(if checked { 1i32 } else { 0i32 }),
                            );
                        }
                        if let Some(a) = action {
                            actions.insert(id, a);
                        }
                        kids.push(node_value(id, p, Vec::new()));
                    }
                }
            }
            let mut p = HashMap::new();
            p.insert("label".to_string(), ov(title));
            p.insert("children-display".to_string(), ov("submenu"));
            if is_app {
                p.insert("x-malus-app-menu".to_string(), ov(true));
            }
            node_value(menu_id, p, kids)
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
        for (id, ev, data, ts) in events {
            self.event(id, ev, data, ts);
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
                tracing::debug!("La barra no registró el menú global de Cámara: {e}");
            }
        });
    }

    pub fn start(&self, app: &gtk4::Application) {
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
                tracing::debug!("No se pudo exportar el menú global de Cámara: {e}");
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

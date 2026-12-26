//! Menú global: los de Vista Previa en macOS, en su orden —la app, Archivo, Edición,
//! Visualización, Ir, Herramientas, Ventana y Ayuda—, exportados por `com.canonical.dbusmenu`.
//!
//! La misma tabla da los atajos de teclado ([`shortcuts`]). Lo que Malus no ofrece sale
//! desactivado, como hace macOS con lo que no se puede usar.

use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::WindowPlace;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use zbus::zvariant::{OwnedValue, StructureBuilder, Value};

const MENU_PATH: &str = "/org/malus_de/Preview/MenuBar";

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

/// Lo que cambia los menús.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MenuState {
    /// Acciones que se pueden usar ahora.
    pub enabled: HashSet<String>,
    /// Acciones con ✓.
    pub checked: HashSet<String>,
    pub undo: Option<String>,
    pub redo: Option<String>,
    pub sidebar: bool,
    pub markup: bool,
    pub toolbar: bool,
    pub inspector: bool,
    pub loupe: bool,
    pub fullscreen: bool,
    pub recents: Vec<String>,
    pub profiles: Vec<String>,
    pub windows: Vec<String>,
    pub signatures: Vec<String>,
}

type Keys = &'static [&'static str];

enum Node {
    Item { label: String, icon: &'static str, action: Option<String>, keys: Vec<String> },
    Header(String),
    Separator,
    Sub { label: String, icon: &'static str, children: Vec<Node> },
}

impl Node {
    fn icon(mut self, name: &'static str) -> Self {
        if let Node::Item { icon, .. } | Node::Sub { icon, .. } = &mut self {
            *icon = name;
        }
        self
    }
}

fn node(label: impl Into<String>, action: Option<&str>, keys: Keys) -> Node {
    Node::Item { label: label.into(), icon: "", action: action.map(Into::into), keys: keys.iter().map(|k| k.to_string()).collect() }
}

/// Texto por su clave en `preview.menu_…`, acción y atajo.
fn item(key: &str, action: &str, keys: Keys) -> Node {
    node(t(&format!("preview.menu_{key}")), Some(action), keys)
}

fn off(key: &str) -> Node {
    node(t(&format!("preview.menu_{key}")), None, &[])
}

fn sub(key: &str, children: Vec<Node>) -> Node {
    Node::Sub { label: t(&format!("preview.menu_{key}")).into(), icon: "", children }
}

/// `verbo` según esté visible o no: «Mostrar…» u «Ocultar…».
fn toggle(key: &str, shown: bool, action: &str, keys: Keys) -> Node {
    item(&format!("{}_{key}", if shown { "hide" } else { "show" }), action, keys)
}

struct Menu {
    title: &'static str,
    role: Option<&'static str>,
    items: Vec<Node>,
}

const CMD: &str = "Super";

fn menus(s: &MenuState) -> Vec<Menu> {
    use Node::Separator as Sep;
    let app = t("preview.app_name");
    let named = |key: &str, action: &str, keys: Keys| node(tf(&format!("preview.menu_{key}"), &[("app", app)]), Some(action), keys);
    let header = |key: &str| Node::Header(t(&format!("preview.menu_{key}")).into());

    let mut recents: Vec<Node> = s.recents.iter().enumerate().map(|(i, n)| node(n.clone(), Some(&format!("recent-{i}")), &[])).collect();
    if !recents.is_empty() {
        recents.push(Sep);
    }
    recents.push(item("clear_recents", "clear-recents", &[]));
    let mut proofs = vec![item("proof_none", "proof-none", &[]), Sep];
    proofs.extend(s.profiles.iter().enumerate().map(|(i, n)| node(n.clone(), Some(&format!("proof-{i}")), &[])));
    let undo = s.undo.as_ref().map_or_else(|| t("preview.menu_undo").to_string(), |n| format!("{} {n}", t("preview.menu_undo")));
    let redo = s.redo.as_ref().map_or_else(|| t("preview.menu_redo").to_string(), |n| format!("{} {n}", t("preview.menu_redo")));
    let mut signatures: Vec<Node> = s.signatures.iter().enumerate().map(|(i, n)| node(n.clone(), Some(&format!("signature-{i}")), &[])).collect();
    if !signatures.is_empty() {
        signatures.push(Sep);
    }
    signatures.push(item("manage_signatures", "signatures", &[]));
    let mut windows: Vec<Node> = vec![
        item("minimize", "minimize", &[CMD, "m"]),
        item("maximize", "maximize", &[]),
        item("fill", "place-fill", &[]),
        item("center", "place-center", &[]),
        Sep,
        sub(
            "move",
            vec![
                header("halves"),
                item("left", "place-left", &[]).icon("menu-window-left-symbolic"),
                item("right", "place-right", &[]).icon("menu-window-right-symbolic"),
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
                item("restore", "place-restore", &[]),
            ],
        )
        .icon("menu-window-move-symbolic"),
        Sep,
        item("bring_all", "bring-front", &[]),
        Sep,
        item("merge_windows", "merge-windows", &[]),
        Sep,
    ];
    windows.extend(s.windows.iter().enumerate().map(|(i, n)| node(n.clone(), Some(&format!("window-{i}")), &[]).icon("menu-window-symbolic")));

    vec![
        Menu {
            title: app,
            role: Some("x-malus-app-menu"),
            items: vec![
                named("about", "about", &[]),
                Sep,
                item("settings", "settings", &[CMD, "comma"]).icon("emblem-system-symbolic"),
                Sep,
                sub("services", vec![off("no_services")]),
                Sep,
                named("hide", "hide", &[CMD, "h"]),
                item("hide_others", "hide-others", &["Alt", CMD, "h"]),
                off("show_all"),
                Sep,
                named("quit", "quit", &[CMD, "q"]),
            ],
        },
        Menu {
            title: t("preview.menu_file"),
            role: None,
            items: vec![
                item("new_clipboard", "new-clipboard", &[CMD, "n"]),
                item("open", "open", &[CMD, "o"]),
                sub("open_recent", recents),
                Sep,
                item("close", "close", &[CMD, "w"]),
                item("close_document", "close-document", &["Shift", CMD, "w"]),
                item("save", "save", &[CMD, "s"]),
                item("duplicate", "duplicate", &["Shift", CMD, "s"]),
                item("rename", "rename", &[]),
                item("move_to", "move-to", &[]),
                item("revert", "revert", &[]),
                Sep,
                item("password", "password", &[]),
                item("permissions", "permissions", &[]),
                Sep,
                item("import_phone", "import-phone", &[]),
                item("import_camera", "import-camera", &[]),
                item("import_scanner", "import-scanner", &[]),
                sub("screenshot", vec![item("shot_selection", "shot-selection", &[]), item("shot_window", "shot-window", &[]), item("shot_screen", "shot-screen", &[])]),
                Sep,
                item("export", "export", &[]),
                item("export_pdf", "export-pdf", &[]),
                Sep,
                item("share", "share", &[]).icon("preview-share-symbolic"),
                Sep,
                item("print", "print", &[CMD, "p"]).icon("preview-print-symbolic"),
            ],
        },
        Menu {
            title: t("preview.menu_edit"),
            role: None,
            items: vec![
                node(undo, Some("undo"), &[CMD, "z"]),
                node(redo, Some("redo"), &["Shift", CMD, "z"]),
                Sep,
                item("cut", "cut", &[CMD, "x"]),
                item("copy", "copy", &[CMD, "c"]),
                item("paste", "paste", &[CMD, "v"]),
                item("delete", "delete", &[]),
                item("deselect", "deselect", &[]),
                item("select_all", "select-all", &[CMD, "a"]),
                item("invert_selection", "invert-selection", &["Shift", CMD, "i"]),
                Sep,
                sub("insert", vec![item("insert_file", "insert-file", &[]), item("insert_blank", "insert-blank", &[])]),
                item("trash", "trash", &[CMD, "BackSpace"]),
                Sep,
                sub(
                    "find",
                    vec![
                        item("find_open", "find", &[CMD, "f"]),
                        item("find_next", "find-next", &[CMD, "g"]),
                        item("find_previous", "find-previous", &["Shift", CMD, "g"]),
                        item("find_selection", "find-selection", &[CMD, "e"]),
                        item("find_reveal", "find-reveal", &[CMD, "j"]),
                    ],
                ),
                Sep,
                sub("speech", vec![item("speak", "speak", &[]), item("stop_speaking", "stop-speaking", &[])]),
                Sep,
                item("autofill", "autofill", &[]).icon("menu-autofill-symbolic"),
                off("dictation").icon("audio-input-microphone-symbolic"),
                item("emoji", "emoji", &[]).icon("face-smile-symbolic"),
            ],
        },
        Menu {
            title: t("preview.menu_view"),
            role: None,
            items: vec![
                toggle("sidebar", s.sidebar, "sidebar", &["Alt", CMD, "1"]),
                item("thumbnails", "side-thumbnails", &["Alt", CMD, "2"]),
                item("outline", "side-outline", &["Alt", CMD, "3"]),
                item("notes", "side-notes", &["Alt", CMD, "4"]),
                item("bookmarks", "side-bookmarks", &["Alt", CMD, "5"]),
                item("contact_sheet", "contact-sheet", &["Alt", CMD, "6"]),
                Sep,
                item("continuous", "layout-continuous", &[CMD, "1"]),
                item("single_page", "layout-single", &[CMD, "2"]),
                item("two_pages", "layout-two", &[CMD, "3"]),
                Sep,
                sub("soft_proof", proofs),
                item("image_background", "image-background", &["Alt", CMD, "b"]),
                sub(
                    "render_3d",
                    vec![
                        header("engine"),
                        item("engine_standard", "engine-standard", &[]),
                        item("engine_fast", "engine-fast", &[]),
                        item("engine_rays", "engine-rays", &[]),
                        Sep,
                        header("environment"),
                        item("env_studio", "env-0", &[]),
                        item("env_cloudy", "env-1", &[]),
                        item("env_sunny", "env-2", &[]),
                        item("env_dusk", "env-3", &[]),
                        item("env_night", "env-4", &[]),
                        item("env_city", "env-5", &[]),
                        item("env_office", "env-6", &[]),
                    ],
                ),
                Sep,
                item("actual_size", "zoom-actual", &[CMD, "0"]),
                item("zoom_fit", "zoom-fit", &[CMD, "9"]),
                item("zoom_in", "zoom-in", &[CMD, "plus"]),
                item("zoom_out", "zoom-out", &[CMD, "minus"]),
                item("zoom_selection", "zoom-selection", &["Shift", CMD, "8"]),
                Sep,
                toggle("markup", s.markup, "markup", &["Shift", CMD, "a"]),
                Sep,
                toggle("toolbar", s.toolbar, "toolbar", &["Alt", CMD, "t"]),
                item("customize_toolbar", "customize-toolbar", &[]),
                Sep,
                item("slideshow", "slideshow", &["Shift", CMD, "f"]),
                item(if s.fullscreen { "exit_fullscreen" } else { "fullscreen" }, "fullscreen", &["Control", CMD, "f"]),
            ],
        },
        Menu {
            title: t("preview.menu_go"),
            role: None,
            items: vec![
                item("up", "go-up", &[]),
                item("down", "go-down", &[]),
                item("previous_item", "go-previous", &["Alt", "Up"]),
                item("next_item", "go-next", &["Alt", "Down"]),
                item("go_to_page", "go-to-page", &["Alt", CMD, "g"]),
                Sep,
                item("back", "go-back", &[CMD, "bracketleft"]),
                item("forward", "go-forward", &[CMD, "bracketright"]),
            ],
        },
        Menu {
            title: t("preview.menu_tools"),
            role: None,
            items: vec![
                toggle("inspector", s.inspector, "inspector", &[CMD, "i"]),
                toggle("loupe", s.loupe, "loupe", &["less"]),
                Sep,
                item("adjust_color", "adjust-color", &["Alt", CMD, "c"]),
                item("adjust_size", "adjust-size", &[]),
                Sep,
                item("auto_selection", "tool-auto", &[]),
                item("rect_selection", "tool-rect", &[]),
                item("text_selection", "tool-text", &[]),
                item("redact", "tool-redact", &[]),
                sub(
                    "manipulator",
                    vec![
                        item("move_3d", "tool-move3d", &["Alt", "w"]),
                        item("rotate_3d", "tool-rotate3d", &["Alt", "e"]),
                        item("scale_3d", "tool-scale3d", &["Alt", "r"]),
                        sub(
                            "pivot",
                            vec![
                                item("pivot_top", "pivot-top", &[]),
                                item("pivot_center", "pivot-center", &[]),
                                item("pivot_bottom", "pivot-bottom", &[]),
                                item("pivot_left", "pivot-left", &[]),
                                item("pivot_right", "pivot-right", &[]),
                                item("pivot_front", "pivot-front", &[]),
                                item("pivot_back", "pivot-back", &[]),
                                Sep,
                                item("pivot_reset", "pivot-reset", &[]),
                            ],
                        ),
                    ],
                ),
                Sep,
                sub(
                    "annotate",
                    vec![
                        item("highlight", "mark-highlight", &["Control", CMD, "h"]),
                        item("underline", "mark-underline", &["Control", CMD, "u"]),
                        item("strike", "mark-strike", &["Control", CMD, "s"]),
                        Sep,
                        item("rectangle", "add-rectangle", &["Control", CMD, "r"]),
                        item("oval", "add-oval", &["Control", CMD, "o"]),
                        item("line", "add-line", &["Control", CMD, "i"]),
                        item("arrow", "add-arrow", &["Control", CMD, "a"]),
                        item("polygon", "add-polygon", &[]),
                        item("star", "add-star", &[]),
                        Sep,
                        item("text", "add-text", &["Control", CMD, "t"]),
                        item("bubble", "add-bubble", &[]),
                        Sep,
                        item("mask", "add-mask", &[]),
                        item("magnify", "add-loupe", &["Control", CMD, "l"]),
                        Sep,
                        item("note", "add-note", &["Control", CMD, "n"]),
                        sub("signature", signatures),
                    ],
                ),
                sub(
                    "add_scene",
                    vec![
                        header("shapes_3d"),
                        item("capsule", "scene-capsule", &[]),
                        item("cone", "scene-cone", &[]),
                        item("cube", "scene-cube", &[]),
                        item("cylinder", "scene-cylinder", &[]),
                        item("plane", "scene-plane", &[]),
                        item("sphere", "scene-sphere", &[]),
                        Sep,
                        header("lights"),
                        item("light_cylinder", "light-cylinder", &[]),
                        item("light_distant", "light-distant", &[]),
                        item("light_rect", "light-rect", &[]),
                        item("light_sphere", "light-sphere", &[]),
                    ],
                ),
                Sep,
                item("add_bookmark", "bookmark", &[CMD, "d"]),
                Sep,
                item("rotate_left", "rotate-left", &[CMD, "l"]),
                item("rotate_right", "rotate-right", &[CMD, "r"]),
                item("flip_horizontal", "flip-horizontal", &[]),
                item("flip_vertical", "flip-vertical", &[]),
                item("crop", "crop", &[CMD, "k"]),
                item("remove_background", "remove-background", &["Shift", CMD, "k"]),
                Sep,
                item("assign_profile", "assign-profile", &[]),
                item("location", "location", &[]),
                item("object_properties", "object-properties", &[]),
            ],
        },
        Menu { title: t("preview.menu_window"), role: None, items: windows },
        Menu {
            title: t("preview.menu_help"),
            role: Some("x-malus-help-menu"),
            items: vec![named("help_app", "help", &[CMD, "question"]).icon("menu-tips-symbolic")],
        },
    ]
}

/// Todas las acciones con nombre fijo y sus atajos en formato de GTK, con ⌘ y con Ctrl.
pub fn shortcuts() -> Vec<(String, Vec<String>)> {
    fn walk(n: &Node, out: &mut Vec<(String, Vec<String>)>) {
        match n {
            Node::Item { action: Some(a), keys, .. } => {
                let accel = |cmd: &str| -> Option<String> {
                    let (key, mods) = keys.split_last()?;
                    let m: String = mods.iter().map(|m| if m == CMD { format!("<{cmd}>") } else { format!("<{m}>") }).collect();
                    Some(format!("{m}{key}"))
                };
                let mut v: Vec<String> = accel("Super").into_iter().collect();
                // ⌃⌘ no tiene versión con Ctrl: sería la misma tecla dos veces.
                if keys.iter().any(|k| k == CMD) && !keys.iter().any(|k| k == "Control") {
                    v.extend(accel("Control"));
                }
                out.push((a.clone(), v));
            }
            Node::Sub { children, .. } => children.iter().for_each(|c| walk(c, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    menus(&MenuState::default()).iter().flat_map(|m| &m.items).for_each(|n| walk(n, &mut out));
    out
}

fn ov<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
    OwnedValue::try_from(v.into()).expect("valor D-Bus sin descriptores")
}

fn node_value(id: i32, props: HashMap<String, OwnedValue>, children: Vec<OwnedValue>) -> OwnedValue {
    ov(StructureBuilder::new().add_field(id).add_field(props).add_field(children).build())
}

type Props = HashMap<String, OwnedValue>;
type Actions = HashMap<i32, String>;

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
        Node::Item { label, icon, action, keys } => {
            set("label", ov(label.as_str()));
            set("enabled", ov(action.as_ref().is_some_and(|a| state.enabled.contains(a))));
            if !icon.is_empty() {
                set("icon-name", ov(*icon));
            }
            if !keys.is_empty() {
                set("shortcut", ov(vec![keys.clone()]));
            }
            if let Some(action) = action {
                if state.checked.contains(action) {
                    set("toggle-type", ov("checkmark"));
                    set("toggle-state", ov(1i32));
                }
                actions.insert(id, action.clone());
            }
        }
        Node::Sub { label, icon, children } => {
            set("label", ov(label.as_str()));
            set("enabled", ov(true));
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
    fn get_layout(&self, _parent_id: i32, _recursion_depth: i32, _property_names: Vec<String>) -> (u32, Layout) {
        let (menus, _) = layout(&self.snapshot());
        let mut root = Props::new();
        root.insert("children-display".into(), ov("submenu"));
        (1, (0, root, menus))
    }

    fn get_group_properties(&self, _ids: Vec<i32>, _names: Vec<String>) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        Vec::new()
    }

    fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id == "clicked" {
            if let Some(action) = layout(&self.snapshot()).1.remove(&id) {
                let _ = self.events.try_send(action);
            }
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
#[derive(Default)]
pub struct MenuExport {
    state: Arc<Mutex<MenuState>>,
    conn: std::cell::RefCell<Option<zbus::blocking::Connection>>,
}

impl MenuExport {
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

    pub fn start(&self, on_action: impl Fn(&str) + 'static) {
        let (tx, rx) = async_channel::unbounded::<String>();
        let server = MenuServer { state: self.state.clone(), events: tx };
        let conn = zbus::blocking::connection::Builder::session().and_then(|b| b.serve_at(MENU_PATH, server)).and_then(|b| b.build());
        match conn {
            Ok(c) => *self.conn.borrow_mut() = Some(c),
            Err(e) => {
                tracing::warn!("No se pudo exportar el menú global: {e}");
                return;
            }
        }
        self.register();
        glib::spawn_future_local(async move {
            while let Ok(action) = rx.recv().await {
                on_action(&action);
            }
        });
    }
}

/// Lanza una acción de la app, si está activa.
pub fn activate(app: &gtk4::Application, action: &str) {
    if let Some(a) = app.lookup_action(action).filter(|a| a.is_enabled()) {
        a.activate(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_menus_and_no_shortcut_is_used_twice() {
        assert_eq!(layout(&MenuState::default()).0.len(), 8);
        let mut seen = HashMap::new();
        for (a, keys) in shortcuts() {
            for k in keys {
                let mut parts: Vec<&str> = k.split_inclusive('>').collect();
                parts.sort_unstable();
                if let Some(old) = seen.insert(parts.concat(), a.clone()) {
                    panic!("{k}: {old} y {a}");
                }
            }
        }
    }

    #[test]
    fn every_menu_has_its_text() {
        fn walk(n: &Node, out: &mut Vec<String>) {
            match n {
                Node::Item { label, .. } | Node::Header(label) => out.push(label.clone()),
                Node::Sub { label, children, .. } => {
                    out.push(label.clone());
                    children.iter().for_each(|c| walk(c, out));
                }
                Node::Separator => {}
            }
        }
        let mut all = Vec::new();
        for on in [false, true] {
            let s = MenuState { sidebar: on, markup: on, toolbar: on, inspector: on, loupe: on, fullscreen: on, ..Default::default() };
            menus(&s).iter().flat_map(|m| &m.items).for_each(|n| walk(n, &mut all));
        }
        all.retain(|l| l.contains("preview."));
        assert!(all.is_empty(), "{all:?}");
    }

    #[test]
    fn recents_and_windows_have_their_own_actions() {
        let s = MenuState { recents: vec!["a.pdf".into(), "b.png".into()], windows: vec!["x".into()], ..Default::default() };
        let acts: HashSet<String> = layout(&s).1.into_values().collect();
        assert!(["recent-0", "recent-1", "window-0", "clear-recents"].iter().all(|a| acts.contains(*a)));
    }
}

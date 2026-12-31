//! Menú global de Contactos por `com.canonical.dbusmenu` (Contactos, Archivo, Edición,
//! Visualización, Tarjeta, Ventana y Ayuda), fiel al menú de macOS Contactos.

use contacts_core::model::FieldKind;
use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use zbus::zvariant::{OwnedValue, StructureBuilder, Value};

const MENU_PATH: &str = "/org/malus_de/Contacts/MenuBar";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MenuState {
    pub disabled: HashSet<String>,
    pub sidebar_visible: bool,
    pub show_last_import: bool,
    pub is_editing: bool,
    pub is_company: bool,
    pub last_before_first: bool,
    pub undo_label: Option<String>,
    pub redo_label: Option<String>,
}

enum Node {
    Item {
        label: String,
        action: Option<String>,
        keys: &'static [&'static str],
        checked: bool,
    },
    Separator,
    Sub {
        label: String,
        children: Vec<Node>,
    },
}

fn item(key: &str, action: &str, keys: &'static [&'static str]) -> Node {
    Node::Item {
        label: t(&format!("contacts.{key}")).to_string(),
        action: Some(action.to_string()),
        keys,
        checked: false,
    }
}

fn raw_item(label: String, action: Option<String>, keys: &'static [&'static str], checked: bool) -> Node {
    Node::Item {
        label,
        action,
        keys,
        checked,
    }
}

fn off(key: &str) -> Node {
    Node::Item {
        label: t(&format!("contacts.{key}")).to_string(),
        action: None,
        keys: &[],
        checked: false,
    }
}

fn sub(key: &str, children: Vec<Node>) -> Node {
    Node::Sub {
        label: t(&format!("contacts.{key}")).to_string(),
        children,
    }
}

fn menus(state: &MenuState) -> Vec<(String, bool, Vec<Node>)> {
    use Node::Separator as Sep;
    let app = t("contacts.app_name");
    let named = |key: &str, action: &str, keys: &'static [&'static str]| Node::Item {
        label: tf(&format!("contacts.{key}"), &[("app", app)]),
        action: Some(action.to_string()),
        keys,
        checked: false,
    };

    let undo_lbl = match &state.undo_label {
        Some(l) => format!("{} {l}", t("contacts.menu_undo")),
        None => t("contacts.menu_undo").to_string(),
    };
    let redo_lbl = match &state.redo_label {
        Some(l) => format!("{} {l}", t("contacts.menu_redo")),
        None => t("contacts.menu_redo").to_string(),
    };

    let mut add_field_nodes: Vec<Node> = FieldKind::ALL_MENU
        .iter()
        .enumerate()
        .map(|(i, k)| raw_item(t(k.i18n_key()).to_string(), Some(format!("add-field-{i}")), &[], false))
        .collect();
    add_field_nodes.push(Sep);
    add_field_nodes.push(item("menu_edit_template", "prefs-template", &[]));

    vec![
        (
            app.to_string(),
            true,
            vec![
                named("menu_about", "about", &[]),
                Sep,
                item("menu_settings", "settings", &["Super", "comma"]),
                item("menu_accounts", "prefs-accounts", &[]),
                item("menu_add_account", "add-account", &[]),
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
            t("contacts.menu_file").to_string(),
            false,
            vec![
                item("menu_new_card", "new-card", &["Super", "n"]),
                item("menu_new_list", "new-list", &["Shift", "Super", "n"]),
                item("menu_new_list_from_sel", "new-list-from-selection", &[]),
                item("menu_new_smart_list", "new-smart-list", &["Alt", "Super", "n"]),
                Sep,
                item("menu_close", "close", &["Super", "w"]),
                Sep,
                item("menu_import", "import", &["Super", "o"]),
                item("menu_sync_accounts", "sync-accounts", &["Shift", "Super", "r"]),
                item("menu_export_pdf", "export-pdf", &[]),
                sub(
                    "menu_export",
                    vec![
                        item("menu_export_vcard", "export-vcard", &[]),
                        item("menu_export_archive", "export-archive", &[]),
                    ],
                ),
                Sep,
                item("menu_print", "export-pdf", &["Super", "p"]),
            ],
        ),
        (
            t("contacts.menu_edit").to_string(),
            false,
            vec![
                raw_item(undo_lbl, Some("undo".into()), &["Super", "z"], false),
                raw_item(redo_lbl, Some("redo".into()), &["Shift", "Super", "z"], false),
                Sep,
                item("menu_cut", "edit-cut", &["Super", "x"]),
                item("menu_copy", "edit-copy", &["Super", "c"]),
                item("menu_paste", "edit-paste", &["Super", "v"]),
                item("menu_delete_card", "delete-card", &["Super", "BackSpace"]),
                item("menu_remove_from_list", "remove-from-list", &[]),
                item("menu_select_all", "select-all", &["Super", "a"]),
                Sep,
                item("menu_rename_list", "rename-list", &[]),
                item(
                    if state.is_editing {
                        "menu_finish_edit"
                    } else {
                        "menu_edit_card"
                    },
                    "toggle-edit",
                    &["Super", "l"],
                ),
                item("menu_edit_smart_list", "edit-smart-list", &[]),
                Sep,
                item("menu_find", "focus-search", &["Super", "f"]),
            ],
        ),
        (
            t("contacts.menu_view").to_string(),
            false,
            vec![
                item(
                    if state.sidebar_visible {
                        "menu_hide_lists"
                    } else {
                        "menu_show_lists"
                    },
                    "toggle-sidebar",
                    &["Control", "Super", "s"],
                ),
                raw_item(
                    t("contacts.menu_show_last_import").to_string(),
                    Some("toggle-last-import".into()),
                    &["Alt", "Super", "l"],
                    state.show_last_import,
                ),
                Sep,
                item("menu_fullscreen", "fullscreen", &["Control", "Super", "f"]),
            ],
        ),
        (
            t("contacts.menu_card").to_string(),
            false,
            vec![
                item("menu_next_card", "next-card", &["Super", "bracketright"]),
                item("menu_prev_card", "prev-card", &["Super", "bracketleft"]),
                Sep,
                item("menu_find_duplicates", "find-duplicates", &[]),
                sub("menu_add_field", add_field_nodes),
                Sep,
                raw_item(
                    t("contacts.menu_mark_company").to_string(),
                    Some("toggle-company".into()),
                    &["Super", "backslash"],
                    state.is_company,
                ),
                raw_item(
                    t("contacts.menu_last_before_first").to_string(),
                    Some("toggle-last-before-first".into()),
                    &[],
                    state.last_before_first,
                ),
                Sep,
                item("menu_make_my_card", "make-my-card", &[]),
                item("menu_go_my_card", "go-my-card", &["Shift", "Super", "m"]),
                sub(
                    "menu_share_my_card",
                    vec![
                        item("menu_send_my_card_mail", "share-my-card-mail", &[]),
                        item("menu_copy_my_card", "copy-my-card", &[]),
                    ],
                ),
                Sep,
                item("menu_clear_image", "clear-image", &[]),
                item("menu_choose_image", "choose-image", &["Alt", "Super", "i"]),
                Sep,
                item("menu_open_separate_window", "open-separate-window", &[]),
            ],
        ),
        (
            t("contacts.menu_window").to_string(),
            false,
            vec![
                item("menu_minimize", "minimize", &["Super", "m"]),
                item("menu_zoom", "zoom", &[]),
                Sep,
                raw_item(app.to_string(), None, &[], true),
            ],
        ),
        (
            t("contacts.menu_help").to_string(),
            false,
            vec![item("menu_app_help", "about", &[])],
        ),
    ]
}

struct Tree {
    revision: u32,
    nodes: HashMap<i32, Entry>,
    actions: HashMap<i32, String>,
}

struct Entry {
    props: HashMap<String, OwnedValue>,
    children: Vec<i32>,
}

impl Tree {
    fn build(state: &MenuState, revision: u32) -> Self {
        let mut tree = Self {
            revision,
            nodes: HashMap::new(),
            actions: HashMap::new(),
        };
        let mut next_id = 1;
        let mut top_ids = Vec::new();

        for (title, is_app, items) in menus(state) {
            let id = next_id;
            next_id += 1;
            let mut props: HashMap<String, OwnedValue> = HashMap::new();
            props.insert("label".into(), str_val(&title));
            props.insert("children-display".into(), str_val("submenu"));
            if is_app {
                props.insert("x-malus-app-menu".into(), OwnedValue::from(true));
            }
            let children = tree.insert_nodes(items, state, &mut next_id);
            tree.nodes.insert(id, Entry { props, children });
            top_ids.push(id);
        }

        let mut root_props = HashMap::new();
        root_props.insert("children-display".into(), str_val("submenu"));
        tree.nodes.insert(
            0,
            Entry {
                props: root_props,
                children: top_ids,
            },
        );
        tree
    }

    fn insert_nodes(
        &mut self,
        nodes: Vec<Node>,
        state: &MenuState,
        next_id: &mut i32,
    ) -> Vec<i32> {
        let mut ids = Vec::with_capacity(nodes.len());
        for node in nodes {
            let id = *next_id;
            *next_id += 1;
            let entry = match node {
                Node::Separator => {
                    let mut props = HashMap::new();
                    props.insert("type".into(), str_val("separator"));
                    Entry {
                        props,
                        children: Vec::new(),
                    }
                }
                Node::Item {
                    label,
                    action,
                    keys,
                    checked,
                } => {
                    let enabled = action
                        .as_deref()
                        .is_some_and(|a| !state.disabled.contains(a));
                    let mut props = HashMap::new();
                    props.insert("label".into(), str_val(&label));
                    props.insert("enabled".into(), OwnedValue::from(enabled));
                    if !keys.is_empty() {
                        let shortcut: Vec<Vec<String>> = vec![keys
                            .iter()
                            .map(|k| (*k).to_string())
                            .collect()];
                        if let Ok(v) = OwnedValue::try_from(Value::from(shortcut)) {
                            props.insert("shortcut".into(), v);
                        }
                    }
                    if checked {
                        props.insert("toggle-type".into(), str_val("checkmark"));
                        props.insert("toggle-state".into(), OwnedValue::from(1_i32));
                    }
                    if let Some(act) = action {
                        self.actions.insert(id, act);
                    }
                    Entry {
                        props,
                        children: Vec::new(),
                    }
                }
                Node::Sub { label, children } => {
                    let child_ids = self.insert_nodes(children, state, next_id);
                    let mut props = HashMap::new();
                    props.insert("label".into(), str_val(&label));
                    props.insert("children-display".into(), str_val("submenu"));
                    Entry {
                        props,
                        children: child_ids,
                    }
                }
            };
            self.nodes.insert(id, entry);
            ids.push(id);
        }
        ids
    }

    fn layout_tuple(&self, id: i32, depth: i32) -> Layout {
        let Some(entry) = self.nodes.get(&id) else {
            return (id, HashMap::new(), Vec::new());
        };
        let children: Vec<OwnedValue> = if depth == 0 {
            Vec::new()
        } else {
            let next = if depth < 0 { -1 } else { depth - 1 };
            entry
                .children
                .iter()
                .map(|cid| self.layout(*cid, next))
                .collect()
        };
        let props: HashMap<String, OwnedValue> = entry
            .props
            .iter()
            .filter_map(|(k, v)| v.try_clone().ok().map(|c| (k.clone(), c)))
            .collect();
        (id, props, children)
    }

    fn layout(&self, id: i32, depth: i32) -> OwnedValue {
        let (nid, props, children) = self.layout_tuple(id, depth);
        let st = StructureBuilder::new()
            .add_field(nid)
            .add_field(props)
            .add_field(children)
            .build();
        OwnedValue::try_from(Value::from(st)).unwrap_or_else(|_| empty_layout(id))
    }
}

type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn str_val(s: &str) -> OwnedValue {
    OwnedValue::try_from(Value::from(s)).expect("string to OwnedValue")
}

fn empty_layout(id: i32) -> OwnedValue {
    let props: HashMap<&str, Value<'_>> = HashMap::new();
    let children: Vec<Value<'_>> = Vec::new();
    let st = StructureBuilder::new()
        .add_field(id)
        .add_field(props)
        .add_field(children)
        .build();
    OwnedValue::try_from(Value::from(st)).expect("empty layout")
}

struct ContactsMenuIface {
    tree: Arc<Mutex<Tree>>,
    tx: async_channel::Sender<String>,
}

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl ContactsMenuIface {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }

    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, Layout) {
        let g = self.tree.lock().unwrap_or_else(|e| e.into_inner());
        (g.revision, g.layout_tuple(parent_id, recursion_depth))
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _property_names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, OwnedValue>)> {
        let g = self.tree.lock().unwrap_or_else(|e| e.into_inner());
        ids.into_iter()
            .filter_map(|id| {
                g.nodes.get(&id).map(|e| {
                    let cloned = e
                        .props
                        .iter()
                        .filter_map(|(k, v)| v.try_clone().ok().map(|c| (k.clone(), c)))
                        .collect();
                    (id, cloned)
                })
            })
            .collect()
    }

    fn event(&self, id: i32, event_id: &str, _data: Value<'_>, _timestamp: u32) {
        if event_id == "clicked" {
            let act = self
                .tree
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .actions
                .get(&id)
                .cloned();
            if let Some(a) = act {
                let _ = self.tx.try_send(a);
            }
        }
    }

    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, event_id, _data, _ts) in events {
            if event_id == "clicked" {
                let act = self
                    .tree
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .actions
                    .get(&id)
                    .cloned();
                if let Some(a) = act {
                    let _ = self.tx.try_send(a);
                }
            }
        }
        Vec::new()
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }

    #[zbus(signal)]
    async fn layout_updated(
        ctx: &zbus::SignalContext<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

/// Exportador del menú global en un hilo propio con notificación reactiva.
pub struct MenuExport {
    tree: Arc<Mutex<Tree>>,
    notify_tx: async_channel::Sender<u32>,
}

impl MenuExport {
    pub fn start(app: &gtk4::Application, initial: MenuState) -> Self {
        let tree = Arc::new(Mutex::new(Tree::build(&initial, 1)));
        let (act_tx, act_rx) = async_channel::unbounded::<String>();
        let (notify_tx, notify_rx) = async_channel::unbounded::<u32>();

        let app_weak = app.downgrade();
        gtk4::glib::spawn_future_local(async move {
            while let Ok(action_name) = act_rx.recv().await {
                if let Some(app) = app_weak.upgrade() {
                    app.activate_action(&action_name, None);
                }
            }
        });

        let tree_srv = tree.clone();
        let _ = std::thread::Builder::new()
            .name("contacts-dbusmenu".into())
            .spawn(move || {
                let _ = zbus::block_on(async move {
                    let conn = match zbus::Connection::session().await {
                        Ok(c) => c,
                        Err(e) => {
                            tracing::warn!("Contactos dbusmenu sin sesión D-Bus: {e}");
                            return;
                        }
                    };
                    let iface = ContactsMenuIface {
                        tree: tree_srv,
                        tx: act_tx,
                    };
                    if let Err(e) = conn.object_server().at(MENU_PATH, iface).await {
                        tracing::warn!("Error al registrar dbusmenu de Contactos: {e}");
                        return;
                    }
                    let bus_name = conn.unique_name().map(|u| u.to_string()).unwrap_or_default();
                    let _ = conn
                        .call_method(
                            Some("com.canonical.AppMenu.Registrar"),
                            "/com/canonical/AppMenu/Registrar",
                            Some("com.canonical.AppMenu.Registrar"),
                            "RegisterWindow",
                            &(std::process::id(), zbus::zvariant::ObjectPath::try_from(MENU_PATH).unwrap()),
                        )
                        .await;
                    tracing::info!("Menú global de Contactos publicado en {bus_name}{MENU_PATH}");
                    while let Ok(rev) = notify_rx.recv().await {
                        if let Ok(iface_ref) = conn
                            .object_server()
                            .interface::<_, ContactsMenuIface>(MENU_PATH)
                            .await
                        {
                            let _ = ContactsMenuIface::layout_updated(
                                iface_ref.signal_context(),
                                rev,
                                0,
                            )
                            .await;
                        }
                    }
                });
            });

        Self { tree, notify_tx }
    }

    pub fn update(&self, state: &MenuState) {
        let rev = {
            let mut g = self.tree.lock().unwrap_or_else(|e| e.into_inner());
            let next_rev = g.revision.wrapping_add(1).max(1);
            *g = Tree::build(state, next_rev);
            next_rev
        };
        let _ = self.notify_tx.try_send(rev);
    }
}

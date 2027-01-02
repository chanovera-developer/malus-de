//! Menús que las aplicaciones GTK publican por D-Bus con `gtk_application_set_menubar` (GIMP).
//!
//! El menú (`org.gtk.Menus`) y las acciones (`org.gtk.Actions`) van por separado: el primero trae
//! los textos y el nombre de la acción de cada entrada; las segundas, si se puede usar y si está
//! marcada. Se lee todo una vez y después se aplican los avisos de cambio, así que al abrir un
//! menú su contenido ya está al día. La dirección la da el compositor (`gtk_shell1`).

use super::dbusmenu::{clean_menu_label, shortcut_symbols, DbusMenuItem};
use anyhow::Result;
use malus_de_common::ipc::GtkMenuAddress;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::{Rc, Weak};
use tracing::warn;
use zbus::export::futures_util::StreamExt;
use zbus::zvariant::{OwnedValue, Value};

const MENUS: &str = "org.gtk.Menus";
const ACTIONS: &str = "org.gtk.Actions";
/// Un menú que se contiene a sí mismo no debe colgar la barra.
const MAX_DEPTH: usize = 8;

/// Grupo y número de un menú dentro de `org.gtk.Menus`.
pub type MenuRef = (u32, u32);
type RawItem = HashMap<String, OwnedValue>;
type RawMenus = Vec<(u32, u32, Vec<RawItem>)>;
type RawAction = (bool, zbus::zvariant::OwnedSignature, Vec<OwnedValue>);

#[derive(Debug, Clone, Default)]
struct Entry {
    label: String,
    action: Option<String>,
    target: Option<Rc<OwnedValue>>,
    accel: Option<String>,
    hidden_when: Option<String>,
    section: Option<MenuRef>,
    submenu: Option<MenuRef>,
}

#[derive(Debug)]
struct Action {
    enabled: bool,
    state: Option<OwnedValue>,
}

#[derive(Default)]
struct State {
    menus: HashMap<MenuRef, Vec<Entry>>,
    /// Grupos ya pedidos: la app los sigue publicando mientras estemos conectados.
    groups: HashSet<u32>,
    /// Con su prefijo: `app.file-new`.
    actions: HashMap<String, Action>,
    /// Atajos de la aplicación, que no viajan con el menú.
    accels: HashMap<String, String>,
    /// El identificador de una entrada es su sitio en esta lista.
    targets: Vec<(String, Option<Rc<OwnedValue>>)>,
}

pub struct GtkMenu {
    address: GtkMenuAddress,
    conn: zbus::Connection,
    state: RefCell<State>,
    /// Sube con cada cambio: un menú solo se rehace si cambió algo desde la última vez.
    generation: Cell<u64>,
    watcher: RefCell<Option<glib::JoinHandle<()>>>,
}

impl Drop for GtkMenu {
    fn drop(&mut self) {
        if let Some(watcher) = self.watcher.take() {
            watcher.abort();
        }
    }
}

impl GtkMenu {
    /// Lee el menú entero y se queda atento a los cambios. `on_titles` avisa cuando cambian los
    /// títulos de la barra.
    pub async fn open(address: GtkMenuAddress, on_titles: impl Fn(&Rc<GtkMenu>) + 'static) -> Result<Rc<Self>> {
        let conn = malus_de_common::dbus::session().await?;
        // Antes de leer: lo que cambie mientras tanto llega después de la respuesta.
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(address.bus.clone())?
            .member("Changed")?
            .build();
        let mut signals = zbus::MessageStream::for_match_rule(rule, &conn, Some(1024)).await?;

        let menu = Rc::new(Self {
            address,
            conn,
            state: RefCell::default(),
            generation: Cell::new(0),
            watcher: RefCell::default(),
        });
        menu.state.borrow_mut().accels = known_accels(&menu.address);
        menu.load_groups(vec![0]).await?;
        for prefix in ["app", "win"] {
            // Hay apps que solo tienen acciones de un tipo.
            if let Err(err) = menu.load_actions(prefix).await {
                warn!("Sin acciones «{prefix}» en el menú GTK: {err}");
            }
        }

        let weak: Weak<Self> = Rc::downgrade(&menu);
        let watcher = glib::spawn_future_local(async move {
            while let Some(Ok(message)) = signals.next().await {
                let Some(menu) = weak.upgrade() else { return };
                let before = menu.titles();
                if let Err(err) = menu.apply_signal(&message).await {
                    warn!("Aviso de cambio de menú GTK sin aplicar: {err}");
                    continue;
                }
                menu.generation.set(menu.generation.get() + 1);
                if menu.titles() != before {
                    on_titles(&menu);
                }
            }
        });
        *menu.watcher.borrow_mut() = Some(watcher);
        Ok(menu)
    }

    pub fn address(&self) -> &GtkMenuAddress {
        &self.address
    }

    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    /// Títulos de la barra, con el menú que abre cada uno.
    pub fn titles(&self) -> Vec<(String, MenuRef)> {
        fn walk(state: &State, menu: MenuRef, depth: usize, out: &mut Vec<(String, MenuRef)>) {
            for entry in state.menus.get(&menu).into_iter().flatten() {
                if let Some(section) = entry.section.filter(|_| depth < MAX_DEPTH) {
                    walk(state, section, depth + 1, out);
                } else if let Some(submenu) = entry.submenu.filter(|_| !entry.label.is_empty()) {
                    out.push((entry.label.clone(), submenu));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.state.borrow(), (0, 0), 0, &mut out);
        out
    }

    pub fn items(&self, menu: MenuRef) -> Vec<DbusMenuItem> {
        self.state.borrow_mut().items(menu, 0)
    }

    pub async fn activate(&self, id: i32) -> Result<()> {
        let target = usize::try_from(id).ok().and_then(|id| self.state.borrow().targets.get(id).cloned());
        let Some((action, target)) = target else {
            return Ok(());
        };
        let Some((path, name)) = self.action_path(&action) else {
            return Ok(());
        };
        let parameter: Vec<&Value> = target.iter().map(|t| &***t).collect();
        self.conn
            .call_method(
                Some(self.address.bus.as_str()),
                path,
                Some(ACTIONS),
                "Activate",
                &(name, parameter, HashMap::<String, Value>::new()),
            )
            .await?;
        Ok(())
    }

    fn action_path<'a>(&'a self, action: &'a str) -> Option<(&'a str, &'a str)> {
        let (prefix, name) = action.split_once('.')?;
        Some((self.path_of(prefix)?, name))
    }

    fn path_of(&self, prefix: &str) -> Option<&str> {
        match prefix {
            "app" => self.address.application.as_deref(),
            "win" => self.address.window.as_deref(),
            _ => None,
        }
    }

    /// Pide los grupos y los que cuelgan de ellos, por niveles.
    async fn load_groups(&self, mut wanted: Vec<u32>) -> Result<()> {
        while !wanted.is_empty() {
            self.state.borrow_mut().groups.extend(&wanted);
            let reply = self
                .conn
                .call_method(
                    Some(self.address.bus.as_str()),
                    self.address.menubar.as_str(),
                    Some(MENUS),
                    "Start",
                    &(wanted,),
                )
                .await?;
            let menus: RawMenus = reply.body().deserialize()?;
            let mut state = self.state.borrow_mut();
            for (group, number, items) in menus {
                state.menus.insert((group, number), items.into_iter().map(Entry::from).collect());
            }
            wanted = state.missing_groups();
        }
        Ok(())
    }

    async fn load_actions(&self, prefix: &str) -> Result<()> {
        let Some(path) = self.path_of(prefix) else {
            return Ok(());
        };
        let reply = self
            .conn
            .call_method(Some(self.address.bus.as_str()), path, Some(ACTIONS), "DescribeAll", &())
            .await?;
        let actions: HashMap<String, RawAction> = reply.body().deserialize()?;
        self.state.borrow_mut().add_actions(prefix, actions);
        Ok(())
    }

    async fn apply_signal(&self, message: &zbus::Message) -> Result<()> {
        let header = message.header();
        let path = header.path().map(|p| p.as_str()).unwrap_or_default();
        match header.interface().map(|i| i.as_str()) {
            Some(MENUS) if path == self.address.menubar => {
                let changes: Vec<(u32, u32, u32, u32, Vec<RawItem>)> = message.body().deserialize()?;
                let wanted = {
                    let mut state = self.state.borrow_mut();
                    for (group, number, position, removed, added) in changes {
                        let added = added.into_iter().map(Entry::from).collect();
                        state.splice((group, number), position as usize, removed as usize, added);
                    }
                    state.missing_groups()
                };
                self.load_groups(wanted).await?;
            }
            Some(ACTIONS) => {
                let Some(prefix) = ["app", "win"].into_iter().find(|p| self.path_of(p) == Some(path)) else {
                    return Ok(());
                };
                type Changes = (
                    Vec<String>,
                    HashMap<String, bool>,
                    HashMap<String, OwnedValue>,
                    HashMap<String, RawAction>,
                );
                let (removed, enabled, states, added): Changes = message.body().deserialize()?;
                let mut state = self.state.borrow_mut();
                for name in removed {
                    state.actions.remove(&format!("{prefix}.{name}"));
                }
                for (name, enabled) in enabled {
                    if let Some(action) = state.actions.get_mut(&format!("{prefix}.{name}")) {
                        action.enabled = enabled;
                    }
                }
                for (name, value) in states {
                    if let Some(action) = state.actions.get_mut(&format!("{prefix}.{name}")) {
                        action.state = Some(value);
                    }
                }
                state.add_actions(prefix, added);
            }
            _ => {}
        }
        Ok(())
    }
}

impl State {
    fn add_actions(&mut self, prefix: &str, actions: HashMap<String, RawAction>) {
        for (name, (enabled, _, state)) in actions {
            let action = Action { enabled, state: state.into_iter().next() };
            self.actions.insert(format!("{prefix}.{name}"), action);
        }
    }

    fn missing_groups(&self) -> Vec<u32> {
        let linked = self.menus.values().flatten().flat_map(|e| [e.section, e.submenu]).flatten();
        let missing: HashSet<u32> = linked.map(|(group, _)| group).filter(|g| !self.groups.contains(g)).collect();
        missing.into_iter().collect()
    }

    fn splice(&mut self, menu: MenuRef, position: usize, removed: usize, added: Vec<Entry>) {
        let entries = self.menus.entry(menu).or_default();
        let start = position.min(entries.len());
        let end = start.saturating_add(removed).min(entries.len());
        entries.splice(start..end, added);
    }

    fn items(&mut self, menu: MenuRef, depth: usize) -> Vec<DbusMenuItem> {
        let mut out: Vec<DbusMenuItem> = Vec::new();
        if depth > MAX_DEPTH {
            return out;
        }
        // Tras una sección, lo que siga va separado.
        let mut after_section = false;
        for entry in self.menus.get(&menu).cloned().unwrap_or_default() {
            if let Some(section) = entry.section {
                let inner = self.items(section, depth + 1);
                if inner.is_empty() {
                    continue;
                }
                if !out.is_empty() {
                    out.push(separator());
                }
                if !entry.label.is_empty() {
                    out.push(DbusMenuItem { label: entry.label, is_header: true, is_separator: false, ..separator() });
                }
                out.extend(inner);
                after_section = true;
                continue;
            }
            let item = if let Some(submenu) = entry.submenu {
                let children = self.items(submenu, depth + 1);
                // Un submenú vacío no se puede abrir: saldrá cuando tenga algo.
                (!children.is_empty()).then(|| DbusMenuItem {
                    label: entry.label,
                    is_separator: false,
                    children,
                    ..separator()
                })
            } else {
                self.leaf(entry)
            };
            if let Some(item) = item {
                if std::mem::take(&mut after_section) {
                    out.push(separator());
                }
                out.push(item);
            }
        }
        out
    }

    fn leaf(&mut self, entry: Entry) -> Option<DbusMenuItem> {
        let name = entry.action.clone().unwrap_or_default();
        let action = self.actions.get(&name);
        let enabled = action.is_some_and(|a| a.enabled);
        match entry.hidden_when.as_deref() {
            // En macOS se esconde lo que ya está en el menú de la app; aquí no hay tal menú.
            Some("action-missing") if action.is_none() => return None,
            Some("action-disabled") if !enabled => return None,
            _ => {}
        }
        let (toggle_type, checked) = match (action.and_then(|a| a.state.as_ref()), &entry.target) {
            (Some(state), Some(target)) => (Some("radio"), *state == **target),
            (Some(state), None) => match unwrap(state) {
                Value::Bool(on) => (Some("checkmark"), *on),
                _ => (None, false),
            },
            _ => (None, false),
        };
        let shortcut = entry
            .accel
            .as_deref()
            .and_then(accel_symbols)
            .or_else(|| self.accels.get(&name).cloned());
        let id = self.id_of(name, entry.target);
        Some(DbusMenuItem {
            id,
            label: entry.label,
            shortcut,
            is_separator: false,
            enabled,
            toggle_type: toggle_type.map(str::to_owned),
            toggle_state: i32::from(checked),
            ..separator()
        })
    }

    /// Estable entre lecturas: una fila ya pintada sigue activando lo suyo.
    fn id_of(&mut self, action: String, target: Option<Rc<OwnedValue>>) -> i32 {
        let wanted = (action, target);
        let index = self.targets.iter().position(|t| *t == wanted).unwrap_or_else(|| {
            self.targets.push(wanted);
            self.targets.len() - 1
        });
        index as i32
    }
}

fn separator() -> DbusMenuItem {
    DbusMenuItem {
        id: -1,
        label: String::new(),
        shortcut: None,
        icon: None,
        is_header: false,
        is_separator: true,
        enabled: true,
        visible: true,
        toggle_type: None,
        toggle_state: 0,
        children: Vec::new(),
    }
}

fn unwrap<'a>(value: &'a Value<'a>) -> &'a Value<'a> {
    match value {
        Value::Value(inner) => unwrap(inner),
        other => other,
    }
}

impl From<RawItem> for Entry {
    fn from(raw: RawItem) -> Self {
        let text = |key: &str| match raw.get(key).map(|v| unwrap(v)) {
            Some(Value::Str(s)) => Some(s.to_string()),
            _ => None,
        };
        let link = |key: &str| match raw.get(key).map(|v| unwrap(v)) {
            Some(Value::Structure(s)) => match s.fields() {
                [Value::U32(group), Value::U32(number)] => Some((*group, *number)),
                _ => None,
            },
            _ => None,
        };
        Self {
            label: clean_menu_label(&text("label").unwrap_or_default()),
            action: text("action"),
            target: raw.get("target").and_then(|v| v.try_clone().ok()).map(Rc::new),
            accel: text("accel"),
            hidden_when: text("hidden-when"),
            section: link(":section"),
            submenu: link(":submenu"),
        }
    }
}

/// `<Primary><Shift>e` con los símbolos de macOS.
fn accel_symbols(accel: &str) -> Option<String> {
    let mut keys = Vec::new();
    let mut rest = accel;
    while let Some((modifier, tail)) = rest.strip_prefix('<').and_then(|r| r.split_once('>')) {
        keys.push(match modifier.to_ascii_lowercase().as_str() {
            "primary" | "control" | "ctrl" | "ctl" => "control",
            "shift" | "shft" => "shift",
            "alt" | "mod1" => "alt",
            "super" | "meta" | "mod4" => "super",
            _ => return None,
        });
        rest = tail;
    }
    if rest.is_empty() {
        return None;
    }
    keys.push(match rest {
        "less" => "<",
        "greater" => ">",
        "braceleft" => "{",
        "braceright" => "}",
        "backslash" => "\\",
        "exclam" => "!",
        "KP_Divide" => "/",
        "semicolon" => ";",
        "colon" => ":",
        "slash" => "/",
        "equal" => "=",
        "numbersign" => "#",
        "grave" => "`",
        "Page_Up" => "⇞",
        "Page_Down" => "⇟",
        "Home" => "↖",
        "End" => "↘",
        key => key.strip_prefix("KP_").unwrap_or(key),
    });
    shortcut_symbols(&keys)
}

/// GTK resuelve los atajos dentro de la aplicación y no los publica. GIMP deja los suyos, también
/// los de fábrica, en `shortcutsrc`.
fn known_accels(address: &GtkMenuAddress) -> HashMap<String, String> {
    if address.application.as_deref() != Some("/org/gimp/GIMP") {
        return HashMap::new();
    }
    let newest = std::fs::read_dir(glib::user_config_dir().join("GIMP"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|dir| dir.path().join("shortcutsrc"))
        .filter_map(|file| Some((file.metadata().ok()?.modified().ok()?, file)))
        .max();
    newest.map(|(_, file)| read_gimp_shortcuts(&file)).unwrap_or_default()
}

fn read_gimp_shortcuts(file: &Path) -> HashMap<String, String> {
    std::fs::read_to_string(file).map(|text| parse_gimp_shortcuts(&text)).unwrap_or_default()
}

/// Líneas `(action "file-new" "<Primary>n")`; con `# ` delante, las que siguen de fábrica.
fn parse_gimp_shortcuts(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start_matches(['#', ' ']).strip_prefix("(action ")?;
            let mut quoted = line.split('"').skip(1).step_by(2);
            let (action, accel) = (quoted.next()?, quoted.next()?);
            Some((format!("app.{action}"), accel_symbols(accel)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(v: impl Into<Value<'static>>) -> OwnedValue {
        OwnedValue::try_from(v.into()).unwrap()
    }

    fn entry(label: &str, action: &str) -> Entry {
        Entry { label: label.into(), action: Some(action.into()), ..Default::default() }
    }

    fn state() -> State {
        let mut state = State::default();
        let action = |enabled, state| Action { enabled, state };
        state.actions.insert("app.new".into(), action(true, None));
        state.actions.insert("app.save".into(), action(false, None));
        state.actions.insert("app.grid".into(), action(true, Some(value(true))));
        state.actions.insert("app.mode".into(), action(true, Some(value(2i32))));
        state
    }

    fn sections(numbers: &[u32]) -> Vec<Entry> {
        numbers.iter().map(|n| Entry { section: Some((1, *n)), ..Default::default() }).collect()
    }

    #[test]
    fn sections_are_separated_and_empty_ones_leave_no_trace() {
        let mut state = state();
        state.menus.insert((1, 0), sections(&[1, 2, 3]));
        state.menus.insert((1, 1), vec![entry("Nuevo", "app.new")]);
        state.menus.insert((1, 2), vec![]);
        state.menus.insert((1, 3), vec![entry("Guardar", "app.save"), entry("Falta", "app.nope")]);
        let items = state.items((1, 0), 0);
        let seen: Vec<_> = items.iter().map(|i| (i.label.as_str(), i.is_separator, i.enabled)).collect();
        assert_eq!(seen, [("Nuevo", false, true), ("", true, true), ("Guardar", false, false), ("Falta", false, false)]);
    }

    #[test]
    fn toggles_and_radios_follow_the_action_state() {
        let mut state = state();
        let radio = |label: &str, n: i32| Entry { target: Some(Rc::new(value(n))), ..entry(label, "app.mode") };
        state.menus.insert((1, 0), vec![entry("Rejilla", "app.grid"), radio("Uno", 1), radio("Dos", 2)]);
        let items = state.items((1, 0), 0);
        let seen: Vec<_> = items.iter().map(|i| (i.toggle_type.as_deref(), i.toggle_state)).collect();
        assert_eq!(seen, [(Some("checkmark"), 1), (Some("radio"), 0), (Some("radio"), 1)]);
        // Las filas ya pintadas siguen apuntando a lo mismo tras volver a leer.
        let again = state.items((1, 0), 0);
        assert_eq!(items.iter().map(|i| i.id).collect::<Vec<_>>(), again.iter().map(|i| i.id).collect::<Vec<_>>());
        assert_eq!(state.targets[items[2].id as usize], ("app.mode".to_string(), Some(Rc::new(value(2i32)))));
    }

    #[test]
    fn a_menu_inside_itself_ends() {
        let mut state = state();
        let again = Entry { label: "Otra vez".into(), submenu: Some((1, 0)), ..Default::default() };
        state.menus.insert((1, 0), vec![again.clone(), entry("Nuevo", "app.new")]);
        assert_eq!(state.items((1, 0), 0).len(), 2);
        // Y uno que no lleva a nada no se enseña.
        state.menus.insert((1, 0), vec![again]);
        assert!(state.items((1, 0), 0).is_empty());
    }

    #[test]
    fn changes_out_of_range_do_not_panic() {
        let mut state = state();
        state.menus.insert((1, 0), vec![entry("a", "app.new"), entry("b", "app.new")]);
        state.splice((1, 0), 1, 1, vec![entry("c", "app.new"), entry("d", "app.new")]);
        state.splice((1, 0), 9, 9, vec![entry("e", "app.new")]);
        state.splice((7, 7), 3, 1, vec![]);
        let labels: Vec<_> = state.menus[&(1, 0)].iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["a", "c", "d", "e"]);
    }

    #[test]
    fn links_and_labels_are_read_from_the_wire_format() {
        let link = Value::from((4u32, 1u32));
        let raw: RawItem = HashMap::from([("label".into(), value("_Archivo")), (":submenu".into(), value(link))]);
        let entry = Entry::from(raw);
        assert_eq!((entry.label.as_str(), entry.submenu), ("Archivo", Some((4, 1))));
    }

    #[test]
    fn gimp_shortcuts_include_the_factory_ones() {
        let accels = parse_gimp_shortcuts(
            "# GIMP shortcutsrc\n(file-version 1)\n# (action \"plug-in-blinds\")\n# (action \"file-new\" \"<Primary>n\")\n\
             (action \"file-export-as\" \"<Primary><Shift>e\" \"F9\")\n# (action \"help-help\" \"F1\")\n",
        );
        assert_eq!(accels.len(), 3);
        assert_eq!(accels["app.file-new"], "⌘N");
        assert_eq!(accels["app.file-export-as"], "⌘⇧E");
        assert_eq!(accels["app.help-help"], "F1");
    }
}

use anyhow::Result;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{info, warn};
use zbus::interface;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

#[derive(Debug, Clone)]
pub struct RegisteredMenu {
    pub window_id: u32,
    pub service: String,
    pub path: String,
    /// Proceso dueño de la conexión D-Bus que registró el menú.
    pub pid: Option<u32>,
    /// Orden de registro: entre varios menús del mismo proceso gana el último.
    pub serial: u64,
}

/// Lo que el compositor dice de la ventana activa para encontrar su menú.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ActiveWindowKeys {
    /// Identificador de ventana del compositor.
    pub window_id: Option<u64>,
    pub pid: Option<u32>,
    /// Identificador X11 si la ventana es de XWayland.
    pub x11_window: Option<u32>,
}

impl RegisteredMenu {
    /// Un menú de otro proceso no es de esta ventana aunque coincida el número.
    fn belongs_to_pid(&self, pid: Option<u32>) -> bool {
        match (self.pid, pid) {
            (Some(ours), Some(theirs)) => ours == theirs,
            _ => true,
        }
    }
}

static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);

/// PID del dueño de un nombre de bus (único o conocido).
async fn bus_name_pid(conn: &zbus::Connection, name: &str) -> Option<u32> {
    let name = zbus::names::BusName::try_from(name).ok()?;
    let proxy = zbus::fdo::DBusProxy::new(conn).await.ok()?;
    proxy.get_connection_unix_process_id(name).await.ok()
}

#[derive(Debug, Clone)]
pub struct DbusMenuItem {
    pub id: i32,
    pub label: String,
    pub shortcut: Option<String>,
    /// Icono simbólico (`icon-name`); los de color que mandan otras apps no se ponen.
    pub icon: Option<String>,
    /// Encabezado de un grupo de entradas (`x-malus-header`).
    pub is_header: bool,
    pub is_separator: bool,
    pub enabled: bool,
    pub visible: bool,
    pub toggle_type: Option<String>,
    pub toggle_state: i32,
    pub children: Vec<DbusMenuItem>,
}

#[derive(Debug, Clone)]
pub struct DbusMenuCategory {
    pub id: i32,
    pub title: String,
    pub items: Vec<DbusMenuItem>,
    /// La app pide que estas entradas vayan en el menú con su nombre (`x-malus-app-menu`).
    pub is_app_menu: bool,
    /// Es el menú Ayuda y lleva un buscador (`x-malus-help-menu`).
    pub is_help_menu: bool,
}

pub struct AppMenuRegistrar {
    pub registrations_by_window: Arc<Mutex<HashMap<u32, RegisteredMenu>>>,
    pub registrations_by_service: Arc<Mutex<HashMap<String, RegisteredMenu>>>,
    pub update_tx: async_channel::Sender<RegisteredMenu>,
}

#[interface(name = "com.canonical.AppMenu.Registrar")]
impl AppMenuRegistrar {
    async fn register_window(
        &self,
        window_id: u32,
        menu_object_path: OwnedObjectPath,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<()> {
        let sender = header
            .sender()
            .map(|s| s.as_str().to_string())
            .unwrap_or_default();
        let path = menu_object_path.as_str().to_string();
        let pid = bus_name_pid(conn, &sender).await;

        info!(
            "📥 [AppMenu.Registrar] Window {} registrado por servicio '{}' (path '{}', pid {:?})",
            window_id, sender, path, pid
        );

        let reg = RegisteredMenu {
            window_id,
            service: sender.clone(),
            path,
            pid,
            serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
        };

        self.registrations_by_window
            .lock()
            .unwrap()
            .insert(window_id, reg.clone());
        self.registrations_by_service
            .lock()
            .unwrap()
            .insert(sender, reg.clone());

        let _ = self.update_tx.try_send(reg);
        Ok(())
    }

    async fn unregister_window(&self, window_id: u32) -> zbus::fdo::Result<()> {
        info!("📤 [AppMenu.Registrar] Window {} desregistrado", window_id);
        let mut by_win = self.registrations_by_window.lock().unwrap();
        if let Some(reg) = by_win.remove(&window_id) {
            let mut by_service = self.registrations_by_service.lock().unwrap();
            if by_service
                .get(&reg.service)
                .is_some_and(|current| current.window_id == window_id)
            {
                if let Some(replacement) = by_win
                    .values()
                    .find(|registered| registered.service == reg.service)
                    .cloned()
                {
                    by_service.insert(reg.service, replacement);
                } else {
                    by_service.remove(&reg.service);
                }
            }
        }
        Ok(())
    }

    async fn get_menu_for_window(
        &self,
        window_id: u32,
    ) -> zbus::fdo::Result<(String, OwnedObjectPath)> {
        let by_win = self.registrations_by_window.lock().unwrap();
        if let Some(reg) = by_win.get(&window_id) {
            let path = OwnedObjectPath::try_from(reg.path.clone())
                .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
            Ok((reg.service.clone(), path))
        } else {
            Err(zbus::fdo::Error::Failed(format!(
                "No hay menú registrado para ventana {}",
                window_id
            )))
        }
    }

    async fn register_window_nick(
        &self,
        window_id: u32,
        service: String,
        menu_object_path: OwnedObjectPath,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<()> {
        let path = menu_object_path.as_str().to_string();
        let pid = bus_name_pid(conn, &service).await;
        info!(
            "📥 [AppMenu.Registrar] WindowNick {} registrado con service '{}', path '{}', pid {:?}",
            window_id, service, path, pid
        );

        let reg = RegisteredMenu {
            window_id,
            service: service.clone(),
            path,
            pid,
            serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
        };

        self.registrations_by_window
            .lock()
            .unwrap()
            .insert(window_id, reg.clone());
        self.registrations_by_service
            .lock()
            .unwrap()
            .insert(service, reg.clone());

        let _ = self.update_tx.try_send(reg);
        Ok(())
    }
}

pub struct DbusMenuService {
    pub registrations_by_window: Arc<Mutex<HashMap<u32, RegisteredMenu>>>,
    pub registrations_by_service: Arc<Mutex<HashMap<String, RegisteredMenu>>>,
    pub update_rx: async_channel::Receiver<RegisteredMenu>,
}

impl DbusMenuService {
    pub fn new() -> (Self, AppMenuRegistrar) {
        let registrations_by_window = Arc::new(Mutex::new(HashMap::new()));
        let registrations_by_service = Arc::new(Mutex::new(HashMap::new()));
        let (update_tx, update_rx) = async_channel::unbounded();

        let registrar = AppMenuRegistrar {
            registrations_by_window: registrations_by_window.clone(),
            registrations_by_service: registrations_by_service.clone(),
            update_tx,
        };

        let service = Self {
            registrations_by_window,
            registrations_by_service,
            update_rx,
        };

        (service, registrar)
    }

    /// Inicia el servidor D-Bus com.canonical.AppMenu.Registrar en un hilo en segundo plano
    pub fn start_registrar_server(registrar: AppMenuRegistrar) {
        std::thread::spawn(move || {
            let rt = zbus::block_on(async move {
                let connection = match malus_de_common::dbus::session().await {
                    Ok(c) => c,
                    Err(e) => {
                        warn!(
                            "No se pudo conectar al bus de sesión para com.canonical.AppMenu.Registrar: {:?}",
                            e
                        );
                        return Ok::<(), zbus::Error>(());
                    }
                };
                if let Err(e) = connection
                    .object_server()
                    .at("/com/canonical/AppMenu/Registrar", registrar)
                    .await
                {
                    warn!(
                        "No se pudo registrar objeto com.canonical.AppMenu.Registrar: {:?}",
                        e
                    );
                    return Ok::<(), zbus::Error>(());
                }
                if let Err(e) = connection.request_name("com.canonical.AppMenu.Registrar").await {
                    warn!(
                        "No se pudo iniciar com.canonical.AppMenu.Registrar: {:?}",
                        e
                    );
                    return Ok::<(), zbus::Error>(());
                }

                info!("🌐 Servicio D-Bus com.canonical.AppMenu.Registrar activo y escuchando.");
                Ok::<(), zbus::Error>(())
            });

            if let Err(e) = rt {
                warn!(
                    "Aviso al registrar com.canonical.AppMenu.Registrar: {:?}",
                    e
                );
            }
        });
    }

    /// Busca un menú D-Bus registrado asociado a la ventana o al app_id
    pub fn find_menu(
        &self,
        keys: ActiveWindowKeys,
        app_id: Option<&str>,
    ) -> Option<(String, String)> {
        let found = |reg: &RegisteredMenu| Some((reg.service.clone(), reg.path.clone()));
        {
            let by_win = self.registrations_by_window.lock().unwrap();

            // 1. Ventanas XWayland: registran su identificador X11 (apps Qt como VLC).
            if let Some(reg) = keys
                .x11_window
                .and_then(|xid| by_win.get(&xid))
                .filter(|reg| reg.belongs_to_pid(keys.pid))
            {
                return found(reg);
            }

            // 2. El identificador de ventana del compositor, si la app lo registró.
            if let Some(reg) = keys
                .window_id
                .and_then(|wid| by_win.get(&(wid as u32)))
                .filter(|reg| reg.belongs_to_pid(keys.pid))
            {
                return found(reg);
            }

            // 3. El proceso: Qt en Wayland registra un número propio desde una
            //    conexión anónima, y solo el PID lo une a su ventana.
            if let Some(pid) = keys.pid {
                if let Some(reg) = by_win
                    .values()
                    .filter(|reg| reg.pid == Some(pid))
                    .max_by_key(|reg| reg.serial)
                {
                    return found(reg);
                }
            }
        }

        // 4. Buscar por app_id cuando el publicador usa un nombre de servicio reconocible.
        if let Some(id) = app_id {
            let id_normalized = normalize_app_id(id);
            let by_srv = self.registrations_by_service.lock().unwrap();

            for (srv, reg) in by_srv.iter() {
                if normalize_app_id(srv) == id_normalized && reg.belongs_to_pid(keys.pid) {
                    return found(reg);
                }
            }
        }

        None
    }

    /// Obtiene el árbol completo de menús de com.canonical.dbusmenu
    pub async fn fetch_layout(service: &str, path: &str) -> Result<Vec<DbusMenuCategory>> {
        let connection = malus_de_common::dbus::session().await?;
        let reply = connection
            .call_method(
                Some(service),
                path,
                Some("com.canonical.dbusmenu"),
                "GetLayout",
                &(0i32, -1i32, Vec::<String>::new()),
            )
            .await?;

        // Firma devuelta por GetLayout: (u32 revision, (i32 id, a{sv} props, av children))
        let (_revision, (root_id, _root_props, raw_categories)): (
            u32,
            (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>),
        ) = reply.body().deserialize()?;

        info!(
            "📋 [DbusMenu] Menú obtenido de {}:{} (root_id={}, categorías={})",
            service,
            path,
            root_id,
            raw_categories.len()
        );

        let mut categories = Vec::new();

        for cat_val in raw_categories {
            if let Some(node) = parse_raw_category(&cat_val) {
                if !node.items.is_empty() {
                    categories.push(node);
                }
            }
        }

        Ok(categories)
    }

    /// Elementos del primer nivel de un menú (menús contextuales de la bandeja: a
    /// diferencia del menú global, sus hijos directos son ya las opciones).
    pub async fn fetch_items(service: &str, path: &str) -> Result<Vec<DbusMenuItem>> {
        let connection = malus_de_common::dbus::session().await?;
        let reply = connection
            .call_method(
                Some(service),
                path,
                Some("com.canonical.dbusmenu"),
                "GetLayout",
                &(0i32, -1i32, Vec::<String>::new()),
            )
            .await?;
        let (_revision, (_root_id, _root_props, raw_items)): (
            u32,
            (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>),
        ) = reply.body().deserialize()?;
        Ok(raw_items
            .iter()
            .filter_map(|v| parse_raw_item_from_value(v))
            .collect())
    }

    /// Dispara el evento 'clicked' sobre un item de menú
    pub async fn trigger_event(service: &str, path: &str, item_id: i32) -> Result<()> {
        let connection = malus_de_common::dbus::session().await?;
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u32;

        info!(
            "⚡ [DbusMenu] Disparando evento clicked: service={}, path={}, item_id={}",
            service, path, item_id
        );

        let _ = connection
            .call_method(
                Some(service),
                path,
                Some("com.canonical.dbusmenu"),
                "Event",
                &(item_id, "clicked", Value::from(0u32), timestamp),
            )
            .await?;

        Ok(())
    }

    /// Notifica 'AboutToShow' antes de desplegar un submenú
    pub async fn about_to_show(service: &str, path: &str, item_id: i32) -> Result<()> {
        let connection = malus_de_common::dbus::session().await?;
        connection
            .call_method(
                Some(service),
                path,
                Some("com.canonical.dbusmenu"),
                "AboutToShow",
                &(item_id,),
            )
            .await?;
        Ok(())
    }
}

fn normalize_app_id(id: &str) -> String {
    id.rsplit('/')
        .next()
        .unwrap_or(id)
        .trim_end_matches(".desktop")
        .to_lowercase()
}

fn unwrap_val<'a>(mut v: &'a Value<'a>) -> &'a Value<'a> {
    while let Value::Value(inner) = v {
        v = inner;
    }
    v
}

fn parse_raw_category(val: &OwnedValue) -> Option<DbusMenuCategory> {
    parse_raw_category_from_value(&**val)
}

fn parse_raw_category_from_value(val: &Value) -> Option<DbusMenuCategory> {
    let val = unwrap_val(val);
    if let Value::Structure(s) = val {
        let fields = s.fields();
        if fields.len() < 3 {
            return None;
        }
        let id = match unwrap_val(&fields[0]) {
            Value::I32(i) => *i,
            Value::U32(u) => *u as i32,
            _ => return None,
        };

        let label_raw = extract_string_from_dict(&fields[1], "label")?;
        let title = clean_menu_label(&label_raw);

        let mut items = Vec::new();
        if let Value::Array(arr) = unwrap_val(&fields[2]) {
            for child_val in arr.iter() {
                if let Some(item) = parse_raw_item_from_value(child_val) {
                    items.push(item);
                }
            }
        }

        let is_app_menu = extract_bool_from_dict(&fields[1], "x-malus-app-menu").unwrap_or(false);
        let is_help_menu = extract_bool_from_dict(&fields[1], "x-malus-help-menu").unwrap_or(false);
        return Some(DbusMenuCategory { id, title, items, is_app_menu, is_help_menu });
    }
    None
}

fn parse_raw_item_from_value(val: &Value) -> Option<DbusMenuItem> {
    let val = unwrap_val(val);
    if let Value::Structure(s) = val {
        let fields = s.fields();
        if fields.len() < 3 {
            return None;
        }
        let id = match unwrap_val(&fields[0]) {
            Value::I32(i) => *i,
            Value::U32(u) => *u as i32,
            _ => return None,
        };

        let item_type =
            extract_string_from_dict(&fields[1], "type").unwrap_or_else(|| "standard".to_string());
        let is_separator = item_type == "separator";

        let label_raw = extract_string_from_dict(&fields[1], "label").unwrap_or_default();
        let label = clean_menu_label(&label_raw);

        let enabled = extract_bool_from_dict(&fields[1], "enabled").unwrap_or(true);
        let visible = extract_bool_from_dict(&fields[1], "visible").unwrap_or(true);

        if !visible && !is_separator {
            return None;
        }

        let shortcut =
            extract_value_from_dict(&fields[1], "shortcut").and_then(parse_shortcut_value);
        let icon = extract_string_from_dict(&fields[1], "icon-name").filter(|i| i.ends_with("-symbolic"));
        let is_header = extract_bool_from_dict(&fields[1], "x-malus-header").unwrap_or(false);
        let toggle_type = extract_string_from_dict(&fields[1], "toggle-type");
        let toggle_state = extract_i32_from_dict(&fields[1], "toggle-state").unwrap_or(0);

        let mut children = Vec::new();
        if let Value::Array(arr) = unwrap_val(&fields[2]) {
            for child_val in arr.iter() {
                if let Some(child_item) = parse_raw_item_from_value(child_val) {
                    children.push(child_item);
                }
            }
        }

        return Some(DbusMenuItem {
            id,
            label,
            shortcut,
            icon,
            is_header,
            is_separator,
            enabled,
            visible,
            toggle_type,
            toggle_state,
            children,
        });
    }
    None
}

fn extract_value_from_dict<'a>(dict_val: &'a Value<'a>, key: &str) -> Option<&'a Value<'a>> {
    let dict_val = unwrap_val(dict_val);
    if let Value::Dict(dict) = dict_val {
        for (k, v) in dict.iter() {
            let k = unwrap_val(k);
            if let Value::Str(s) = k {
                if s.as_str() == key {
                    return Some(unwrap_val(v));
                }
            }
        }
    }
    None
}

fn extract_string_from_dict(dict_val: &Value<'_>, key: &str) -> Option<String> {
    extract_value_from_dict(dict_val, key).and_then(|v| match v {
        Value::Str(s) => Some(s.as_str().to_string()),
        _ => None,
    })
}

fn extract_bool_from_dict(dict_val: &Value<'_>, key: &str) -> Option<bool> {
    extract_value_from_dict(dict_val, key).and_then(|v| match v {
        Value::Bool(b) => Some(*b),
        _ => None,
    })
}

fn extract_i32_from_dict(dict_val: &Value<'_>, key: &str) -> Option<i32> {
    extract_value_from_dict(dict_val, key).and_then(|v| match v {
        Value::I32(i) => Some(*i),
        Value::U32(u) => Some(*u as i32),
        _ => None,
    })
}

/// Convierte mnemonicos de tipo `_Archivo` a `Archivo` y `__` a `_`
pub(super) fn clean_menu_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '_' {
            if chars.peek() == Some(&'_') {
                out.push('_');
                chars.next();
            }
            // Omitir guión bajo de nemónico
        } else {
            out.push(c);
        }
    }
    out
}

/// Parsea la propiedad `shortcut` de dbusmenu (Array of Arrays of Strings) en atajos macOS
fn parse_shortcut_value(val: &Value<'_>) -> Option<String> {
    let Value::Array(outer) = unwrap_val(val) else {
        return None;
    };
    let first = outer.first()?;
    let Value::Array(keys) = unwrap_val(first) else {
        return None;
    };
    let keys: Vec<&str> = keys
        .iter()
        .filter_map(|k| match unwrap_val(k) {
            Value::Str(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    shortcut_symbols(&keys)
}

/// Una combinación (modificadores y tecla, por su nombre) con los símbolos de macOS.
pub(super) fn shortcut_symbols(keys: &[&str]) -> Option<String> {
    let mut modifiers = Vec::new();
    let mut key_str = String::new();

    // Con Super en la combinación, Control es ⌃ (como Ctrl+⌘ en macOS); si no, ⌘.
    let has_super = keys.iter().any(|k| k.eq_ignore_ascii_case("super"));
    for name in keys {
        match name.to_lowercase().as_str() {
            "control" | "ctrl" if has_super => modifiers.push("⌃"),
            "control" | "ctrl" => modifiers.push("⌘"),
            "shift" => modifiers.push("⇧"),
            "alt" => modifiers.push("⌥"),
            "super" => modifiers.push("⌘"),
            other => {
                key_str = match other {
                    "return" | "enter" => "↩".to_string(),
                    "backspace" => "⌫".to_string(),
                    "tab" => "⇥".to_string(),
                    "space" => malus_de_common::i18n::t("top_bar.key_space").to_string(),
                    "escape" | "esc" => "⎋".to_string(),
                    "delete" => "⌦".to_string(),
                    "up" => "↑".to_string(),
                    "down" => "↓".to_string(),
                    "left" => "←".to_string(),
                    "right" => "→".to_string(),
                    "comma" => ",".to_string(),
                    "period" => ".".to_string(),
                    "minus" => "-".to_string(),
                    "plus" => "+".to_string(),
                    "bracketleft" => "[".to_string(),
                    "bracketright" => "]".to_string(),
                    "question" => "?".to_string(),
                    c => c.to_uppercase(),
                };
            }
        }
    }

    (!key_str.is_empty() || !modifiers.is_empty()).then(|| format!("{}{}", modifiers.join(""), key_str))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_menu_label() {
        assert_eq!(clean_menu_label("_Archivo"), "Archivo");
        assert_eq!(clean_menu_label("Guardar _como..."), "Guardar como...");
        assert_eq!(
            clean_menu_label("P_referencias del Sistema"),
            "Preferencias del Sistema"
        );
        assert_eq!(clean_menu_label("Escape__Under"), "Escape_Under");
    }

    #[test]
    fn test_parse_shortcut_value() {
        let keys_val = Value::Array(vec![Value::from("Control"), Value::from("s")].into());
        let outer_val = Value::Array(vec![keys_val].into());
        assert_eq!(parse_shortcut_value(&outer_val), Some("⌘S".to_string()));

        let keys_val2 = Value::Array(
            vec![
                Value::from("Control"),
                Value::from("Shift"),
                Value::from("p"),
            ]
            .into(),
        );
        let outer_val2 = Value::Array(vec![keys_val2].into());
        assert_eq!(parse_shortcut_value(&outer_val2), Some("⌘⇧P".to_string()));

        let combo = |keys: &[&'static str]| {
            let inner = Value::Array(keys.iter().map(|k| Value::from(*k)).collect::<Vec<_>>().into());
            Value::Array(vec![inner].into())
        };
        assert_eq!(parse_shortcut_value(&combo(&["Control", "Super", "c"])), Some("⌃⌘C".to_string()));
        assert_eq!(parse_shortcut_value(&combo(&["Super", "comma"])), Some("⌘,".to_string()));
    }

    #[test]
    fn test_registrar_mapping() {
        let (service, _registrar) = DbusMenuService::new();
        let path = OwnedObjectPath::try_from("/MenuBar/1").unwrap();

        let reg = RegisteredMenu {
            window_id: 1234,
            service: ":1.99".to_string(),
            path: path.as_str().to_string(),
            pid: None,
            serial: 0,
        };

        service
            .registrations_by_window
            .lock()
            .unwrap()
            .insert(1234, reg.clone());
        service
            .registrations_by_service
            .lock()
            .unwrap()
            .insert(":1.99".to_string(), reg);

        let found = service.find_menu(
            ActiveWindowKeys {
                window_id: Some(1234),
                ..Default::default()
            },
            Some("my-app"),
        );
        assert_eq!(found, Some((":1.99".to_string(), "/MenuBar/1".to_string())));
    }

    #[test]
    fn does_not_return_an_unrelated_menu_for_a_different_app() {
        let (service, _registrar) = DbusMenuService::new();
        let reg = RegisteredMenu {
            window_id: 1234,
            service: ":1.99".to_string(),
            path: "/MenuBar/1".to_string(),
            pid: None,
            serial: 0,
        };
        service
            .registrations_by_service
            .lock()
            .unwrap()
            .insert(reg.service.clone(), reg);

        assert_eq!(service.find_menu(ActiveWindowKeys::default(), Some("code")), None);
    }

    #[test]
    fn matches_explicit_desktop_service_names() {
        let (service, _registrar) = DbusMenuService::new();
        let reg = RegisteredMenu {
            window_id: 1234,
            service: "org.example.Editor".to_string(),
            path: "/MenuBar/1".to_string(),
            pid: None,
            serial: 0,
        };
        service
            .registrations_by_service
            .lock()
            .unwrap()
            .insert(reg.service.clone(), reg);

        assert_eq!(
            service.find_menu(ActiveWindowKeys::default(), Some("org.example.Editor.desktop")),
            Some(("org.example.Editor".to_string(), "/MenuBar/1".to_string()))
        );
    }

    fn register(service: &DbusMenuService, window_id: u32, srv: &str, pid: u32, serial: u64) {
        let reg = RegisteredMenu {
            window_id,
            service: srv.to_string(),
            path: format!("/MenuBar/{serial}"),
            pid: Some(pid),
            serial,
        };
        service
            .registrations_by_window
            .lock()
            .unwrap()
            .insert(window_id, reg.clone());
        service
            .registrations_by_service
            .lock()
            .unwrap()
            .insert(srv.to_string(), reg);
    }

    #[test]
    fn finds_menus_of_anonymous_connections_by_pid() {
        let (service, _registrar) = DbusMenuService::new();
        // Qt en Wayland: número de ventana propio y conexión anónima.
        register(&service, 77, ":1.202", 4242, 1);
        register(&service, 78, ":1.202", 4242, 2);

        let keys = ActiveWindowKeys {
            window_id: Some(5),
            pid: Some(4242),
            x11_window: None,
        };
        assert_eq!(
            service.find_menu(keys, Some("vlc")),
            Some((":1.202".to_string(), "/MenuBar/2".to_string()))
        );
    }

    #[test]
    fn prefers_the_x11_window_of_xwayland_apps() {
        let (service, _registrar) = DbusMenuService::new();
        register(&service, 6291464, ":1.202", 4242, 1);
        register(&service, 6291500, ":1.202", 4242, 2);

        let keys = ActiveWindowKeys {
            window_id: Some(5),
            pid: Some(4242),
            x11_window: Some(6291464),
        };
        assert_eq!(
            service.find_menu(keys, Some("vlc")),
            Some((":1.202".to_string(), "/MenuBar/1".to_string()))
        );
    }

    #[test]
    fn ignores_a_window_id_registered_by_another_process() {
        let (service, _registrar) = DbusMenuService::new();
        register(&service, 5, ":1.300", 999, 1);

        let keys = ActiveWindowKeys {
            window_id: Some(5),
            pid: Some(4242),
            x11_window: None,
        };
        assert_eq!(service.find_menu(keys, Some("vlc")), None);
    }
}

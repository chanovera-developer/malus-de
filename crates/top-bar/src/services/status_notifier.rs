//! Bandeja de apps externas: `org.kde.StatusNotifierWatcher` + host.
//!
//! Zoom, Telegram, Discord, Steam… publican su icono como `org.kde.StatusNotifierItem`
//! (directamente o vía libappindicator/Ayatana) y lo registran en el *watcher*. Este módulo
//! hace de watcher y de host a la vez: lee las propiedades de cada icono, sigue sus señales
//! (`NewIcon`, `NewStatus`…) y detecta cuándo la app se va (`NameOwnerChanged`). La interfaz
//! (`ui::sni_tray`) recibe los cambios por un canal y llama a los métodos del icono con
//! [`connection`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tracing::{info, warn};
use zbus::export::futures_util::{stream, StreamExt};
use zbus::interface;
use zbus::zvariant::{OwnedValue, Value};

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const DEFAULT_ITEM_PATH: &str = "/StatusNotifierItem";

/// Tamaño mínimo preferido de los mapas de bits (16 px lógicos a escala 2).
const PREFERRED_PIXMAP: i32 = 32;

/// Estado de un icono según la especificación.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SniStatus {
    /// La app no necesita atención: el icono se oculta.
    Passive,
    Active,
    NeedsAttention,
}

/// Mapa de bits ARGB32 (orden de red: A, R, G, B por píxel).
#[derive(Debug, Clone)]
pub struct SniPixmap {
    pub width: i32,
    pub height: i32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct SniItem {
    /// `bus/ruta`, como lo anuncia el watcher.
    pub key: String,
    /// De qué app es (ver `malus_de_common::menubar_apps`); vacío si no se sabe.
    pub app: String,
    /// Nombre de bus al que se llaman los métodos.
    pub service: String,
    pub path: String,
    pub id: String,
    pub title: String,
    pub status: SniStatus,
    pub icon_name: String,
    pub icon_theme_path: String,
    pub icon_pixmap: Option<SniPixmap>,
    pub attention_icon_name: String,
    pub attention_pixmap: Option<SniPixmap>,
    pub tooltip: String,
    /// Ruta del menú `com.canonical.dbusmenu`, si la app tiene.
    pub menu: Option<String>,
    /// La app solo tiene menú: el clic izquierdo también lo abre.
    pub item_is_menu: bool,
}

impl SniItem {
    /// Texto de ayuda del icono.
    pub fn tooltip_text(&self) -> &str {
        [&self.tooltip, &self.title, &self.id]
            .into_iter()
            .find(|s| !s.trim().is_empty())
            .map(|s| s.as_str())
            .unwrap_or("")
    }
}

#[derive(Debug, Clone)]
pub enum SniEvent {
    Upsert(SniItem),
    Remove(String),
}

/// Conexión del servicio (también la usa la interfaz para llamar a los iconos).
static CONNECTION: OnceLock<zbus::Connection> = OnceLock::new();

pub fn connection() -> Option<zbus::Connection> {
    CONNECTION.get().cloned()
}

/// Peticiones de registro que llegan al watcher.
struct Registration {
    service: String,
    sender: String,
}

struct Watcher {
    items: Arc<Mutex<Vec<String>>>,
    reg_tx: async_channel::Sender<Registration>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) {
        let sender = header
            .sender()
            .map(|s| s.as_str().to_string())
            .unwrap_or_default();
        let _ = self
            .reg_tx
            .send(Registration {
                service: service.to_string(),
                sender,
            })
            .await;
    }

    async fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().unwrap().clone()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        ctxt: &zbus::SignalContext<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        ctxt: &zbus::SignalContext<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(ctxt: &zbus::SignalContext<'_>) -> zbus::Result<()>;
}

/// Icono registrado: a quién se llama y qué dueño único emite sus señales.
#[derive(Clone)]
struct Tracked {
    key: String,
    service: String,
    path: String,
    owner: String,
    app: Option<String>,
}

/// Arranca el watcher y el host en un hilo propio. Devuelve el canal de cambios.
pub fn start() -> async_channel::Receiver<SniEvent> {
    let (ui_tx, ui_rx) = async_channel::unbounded();
    std::thread::Builder::new()
        .name("sni-watcher".into())
        .spawn(move || {
            if let Err(err) = zbus::block_on(run(ui_tx)) {
                warn!("Bandeja de apps (StatusNotifier) detenida: {err}");
            }
        })
        .ok();
    ui_rx
}

enum Input {
    Register(Registration),
    Signal(zbus::Message),
    OwnerChanged(String, String),
}

async fn run(ui_tx: async_channel::Sender<SniEvent>) -> zbus::Result<()> {
    let items = Arc::new(Mutex::new(Vec::new()));
    let (reg_tx, reg_rx) = async_channel::unbounded();
    let watcher = Watcher {
        items: items.clone(),
        reg_tx,
    };
    let conn = zbus::connection::Builder::session()?
        .serve_at(WATCHER_PATH, watcher)?
        .build()
        .await?;
    if let Err(err) = conn.request_name(WATCHER_NAME).await {
        warn!("Otro programa ya ofrece {WATCHER_NAME}; la bandeja de apps no estará disponible: {err}");
        return Ok(());
    }
    let _ = CONNECTION.set(conn.clone());
    info!("🧩 [Bandeja] {WATCHER_NAME} activo: los iconos de apps externas aparecerán en la barra");
    if let Ok(iface) = conn
        .object_server()
        .interface::<_, Watcher>(WATCHER_PATH)
        .await
    {
        let _ = Watcher::status_notifier_host_registered(iface.signal_context()).await;
    }

    let signal_rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(ITEM_IFACE)?
        .build();
    let signals = zbus::MessageStream::for_match_rule(signal_rule, &conn, Some(256)).await?;
    let dbus = zbus::fdo::DBusProxy::new(&conn).await?;
    let owners = dbus.receive_name_owner_changed().await?;

    let registrations = reg_rx.map(Input::Register).boxed();
    let signals = signals
        .filter_map(|m| async move { m.ok().map(Input::Signal) })
        .boxed();
    let owners = owners
        .filter_map(|sig| async move {
            let args = sig.args().ok()?;
            let gone = args.new_owner().is_none();
            gone.then(|| {
                (
                    args.name().to_string(),
                    args.old_owner()
                        .as_ref()
                        .map(|o| o.to_string())
                        .unwrap_or_default(),
                )
            })
        })
        .map(|(name, old)| Input::OwnerChanged(name, old))
        .boxed();
    let mut inputs = stream::select(stream::select(registrations, signals), owners);

    let mut tracked: Vec<Tracked> = Vec::new();
    while let Some(input) = inputs.next().await {
        match input {
            Input::Register(reg) => {
                let (service, path) = if reg.service.starts_with('/') {
                    (reg.sender.clone(), reg.service.clone())
                } else if reg.service.is_empty() {
                    (reg.sender.clone(), DEFAULT_ITEM_PATH.to_string())
                } else {
                    (reg.service.clone(), DEFAULT_ITEM_PATH.to_string())
                };
                let owner = match zbus::names::BusName::try_from(service.as_str()) {
                    Ok(zbus::names::BusName::Unique(u)) => u.to_string(),
                    Ok(zbus::names::BusName::WellKnown(w)) => dbus
                        .get_name_owner(w.into())
                        .await
                        .map(|o| o.to_string())
                        .unwrap_or_else(|_| reg.sender.clone()),
                    Err(_) => continue,
                };
                let key = format!("{service}{path}");
                let app = match zbus::names::BusName::try_from(owner.as_str()) {
                    Ok(name) => dbus
                        .get_connection_unix_process_id(name)
                        .await
                        .ok()
                        .and_then(malus_de_common::menubar_apps::app_id_of_process),
                    Err(_) => None,
                };
                let entry = Tracked {
                    key: key.clone(),
                    service,
                    path,
                    owner,
                    app,
                };
                let is_new = !tracked.iter().any(|t| t.key == key);
                if is_new {
                    info!("📥 [Bandeja] Icono registrado: {key}");
                    tracked.push(entry.clone());
                    items.lock().unwrap().push(key.clone());
                    if let Ok(iface) = conn
                        .object_server()
                        .interface::<_, Watcher>(WATCHER_PATH)
                        .await
                    {
                        let ctxt = iface.signal_context();
                        let _ = Watcher::status_notifier_item_registered(ctxt, &key).await;
                        let _ = iface
                            .get()
                            .await
                            .registered_status_notifier_items_changed(ctxt)
                            .await;
                    }
                }
                refresh(&conn, &entry, &ui_tx).await;
            }
            Input::Signal(msg) => {
                let header = msg.header();
                let Some(sender) = header.sender().map(|s| s.to_string()) else {
                    continue;
                };
                let path = header.path().map(|p| p.to_string()).unwrap_or_default();
                let matches: Vec<Tracked> = tracked
                    .iter()
                    .filter(|t| t.owner == sender && (path.is_empty() || t.path == path))
                    .cloned()
                    .collect();
                for entry in matches {
                    refresh(&conn, &entry, &ui_tx).await;
                }
            }
            Input::OwnerChanged(name, old_owner) => {
                let gone: Vec<Tracked> = tracked
                    .iter()
                    .filter(|t| t.service == name || (!old_owner.is_empty() && t.owner == old_owner))
                    .cloned()
                    .collect();
                if gone.is_empty() {
                    continue;
                }
                tracked.retain(|t| !gone.iter().any(|g| g.key == t.key));
                {
                    let mut list = items.lock().unwrap();
                    list.retain(|k| !gone.iter().any(|g| &g.key == k));
                }
                let iface = conn
                    .object_server()
                    .interface::<_, Watcher>(WATCHER_PATH)
                    .await
                    .ok();
                for entry in gone {
                    info!("📤 [Bandeja] Icono retirado: {}", entry.key);
                    let _ = ui_tx.send(SniEvent::Remove(entry.key.clone())).await;
                    if let Some(iface) = &iface {
                        let _ = Watcher::status_notifier_item_unregistered(
                            iface.signal_context(),
                            &entry.key,
                        )
                        .await;
                    }
                }
                if let Some(iface) = &iface {
                    let _ = iface
                        .get()
                        .await
                        .registered_status_notifier_items_changed(iface.signal_context())
                        .await;
                }
            }
        }
    }
    Ok(())
}

/// Lee las propiedades del icono y las manda a la interfaz.
async fn refresh(conn: &zbus::Connection, entry: &Tracked, ui_tx: &async_channel::Sender<SniEvent>) {
    match fetch_properties(conn, &entry.service, &entry.path).await {
        Ok(props) => {
            let item = item_from_properties(entry, &props);
            let _ = ui_tx.send(SniEvent::Upsert(item)).await;
        }
        Err(err) => warn!("No se pudieron leer las propiedades del icono {}: {err}", entry.key),
    }
}

async fn fetch_properties(
    conn: &zbus::Connection,
    service: &str,
    path: &str,
) -> zbus::Result<HashMap<String, OwnedValue>> {
    let proxy = zbus::fdo::PropertiesProxy::builder(conn)
        .destination(service.to_string())?
        .path(path.to_string())?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let iface = zbus::names::InterfaceName::try_from(ITEM_IFACE)?;
    match proxy.get_all(Some(iface.clone()).into()).await {
        Ok(all) => Ok(all),
        // Algunas apps fallan en GetAll si una propiedad da error: se piden de una en una.
        Err(_) => {
            let mut props = HashMap::new();
            for name in [
                "Id",
                "Title",
                "Status",
                "IconName",
                "IconThemePath",
                "IconPixmap",
                "AttentionIconName",
                "AttentionIconPixmap",
                "ToolTip",
                "Menu",
                "ItemIsMenu",
            ] {
                if let Ok(v) = proxy.get(iface.clone(), name).await {
                    props.insert(name.to_string(), v);
                }
            }
            if props.is_empty() {
                return Err(zbus::Error::Failure("sin propiedades".into()));
            }
            Ok(props)
        }
    }
}

fn item_from_properties(entry: &Tracked, props: &HashMap<String, OwnedValue>) -> SniItem {
    let string = |name: &str| -> String {
        props
            .get(name)
            .and_then(|v| match unwrap(v) {
                Value::Str(s) => Some(s.as_str().to_string()),
                Value::ObjectPath(p) => Some(p.as_str().to_string()),
                _ => None,
            })
            .unwrap_or_default()
    };
    let status = match string("Status").as_str() {
        "Passive" => SniStatus::Passive,
        "NeedsAttention" => SniStatus::NeedsAttention,
        _ => SniStatus::Active,
    };
    let tooltip = props
        .get("ToolTip")
        .and_then(|v| match unwrap(v) {
            Value::Structure(s) => s.fields().get(2).and_then(|f| match unwrap(f) {
                Value::Str(s) => Some(s.as_str().to_string()),
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or_default();
    let menu = Some(string("Menu")).filter(|m| !m.is_empty() && m != "/");
    let item_is_menu = props
        .get("ItemIsMenu")
        .is_some_and(|v| matches!(unwrap(v), Value::Bool(true)));
    SniItem {
        key: entry.key.clone(),
        app: entry.app.clone().unwrap_or_else(|| string("Id")),
        service: entry.service.clone(),
        path: entry.path.clone(),
        id: string("Id"),
        title: string("Title"),
        status,
        icon_name: string("IconName"),
        icon_theme_path: string("IconThemePath"),
        icon_pixmap: props.get("IconPixmap").and_then(|v| best_pixmap(v)),
        attention_icon_name: string("AttentionIconName"),
        attention_pixmap: props.get("AttentionIconPixmap").and_then(|v| best_pixmap(v)),
        tooltip,
        menu,
        item_is_menu,
    }
}

fn unwrap<'a>(mut v: &'a Value<'a>) -> &'a Value<'a> {
    while let Value::Value(inner) = v {
        v = inner;
    }
    v
}

/// Dimensión máxima aceptada para un `IconPixmap` de StatusNotifierItem (ADR 0024, M12).
pub(crate) const MAX_SNI_PIXMAP_DIM: i32 = 512;
const MAX_SNI_PIXMAP_CANDIDATES: usize = 32;

/// Calcula el tamaño en bytes de un pixmap ARGB32 acotado a `1..=512` sin desbordamiento.
pub(crate) fn validated_pixmap_byte_len(width: i32, height: i32) -> Option<usize> {
    if !(1..=MAX_SNI_PIXMAP_DIM).contains(&width) || !(1..=MAX_SNI_PIXMAP_DIM).contains(&height) {
        return None;
    }
    usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(4)
}

/// Elige el mapa de bits más pequeño que llegue a [`PREFERRED_PIXMAP`] (o el mayor si no),
/// validando dimensiones y longitud con aritmética segura (ADR 0024, M12).
fn best_pixmap(value: &OwnedValue) -> Option<SniPixmap> {
    let Value::Array(arr) = unwrap(value) else {
        return None;
    };
    let mut candidates: Vec<(i32, i32, &Value)> = Vec::new();
    for entry in arr.iter().take(MAX_SNI_PIXMAP_CANDIDATES) {
        let Value::Structure(s) = unwrap(entry) else {
            continue;
        };
        let f = s.fields();
        if f.len() < 3 {
            continue;
        }
        let (Value::I32(w), Value::I32(h)) = (unwrap(&f[0]), unwrap(&f[1])) else {
            continue;
        };
        if validated_pixmap_byte_len(*w, *h).is_some() {
            candidates.push((*w, *h, &f[2]));
        }
    }
    let chosen = candidates
        .iter()
        .filter(|(w, _, _)| *w >= PREFERRED_PIXMAP)
        .min_by_key(|(w, _, _)| *w)
        .or_else(|| candidates.iter().max_by_key(|(w, _, _)| *w))?;
    let (w, h, data) = *chosen;
    let required_len = validated_pixmap_byte_len(w, h)?;
    let mut bytes: Vec<u8> = match unwrap(data) {
        Value::Array(bytes) => {
            if bytes.len() < required_len {
                return None;
            }
            bytes
                .iter()
                .take(required_len)
                .filter_map(|b| match unwrap(b) {
                    Value::U8(b) => Some(*b),
                    _ => None,
                })
                .collect()
        }
        _ => return None,
    };
    if bytes.len() < required_len {
        return None;
    }
    bytes.truncate(required_len);
    Some(SniPixmap {
        width: w,
        height: h,
        data: bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::validated_pixmap_byte_len;

    #[test]
    fn pixmap_dimensions_reject_overflow_and_oversized_values() {
        assert_eq!(validated_pixmap_byte_len(0, 16), None);
        assert_eq!(validated_pixmap_byte_len(-4, 16), None);
        assert_eq!(validated_pixmap_byte_len(65536, 65536), None);
        assert_eq!(validated_pixmap_byte_len(i32::MAX, 2), None);
        assert_eq!(validated_pixmap_byte_len(513, 32), None);
        assert_eq!(validated_pixmap_byte_len(32, 32), Some(32 * 32 * 4));
        assert_eq!(validated_pixmap_byte_len(512, 512), Some(512 * 512 * 4));
    }
}

/// Llama a un método del icono (`Activate`, `SecondaryActivate`, `ContextMenu`, `Scroll`).
pub async fn call_item<B>(item: &SniItem, method: &str, body: &B) -> zbus::Result<()>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let Some(conn) = connection() else {
        return Err(zbus::Error::Failure("bandeja sin conexión".into()));
    };
    conn.call_method(
        Some(item.service.as_str()),
        item.path.as_str(),
        Some(ITEM_IFACE),
        method,
        body,
    )
    .await?;
    Ok(())
}

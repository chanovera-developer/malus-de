//! Cliente BlueZ (`org.bluez`) compartido para Malus DE (`top-bar` y `settings`).
//!
//! Incluye:
//! - Registro de agente nativo `org.bluez.Agent1` para que el emparejamiento SSP cree
//!   enlaces persistentes (`Bonded = true`) y los auriculares puedan reconectarse solos.
//! - Emparejamiento y conexión confiables: habilita `Pairable`, pausa temporalmente el
//!   escaneo durante `Pair`/`Connect`, marca `Trusted = true`, fuerza el perfil A2DP
//!   cuando BlueZ conecta solo control/ACL sin audio, activa la tarjeta `bluez_card.*`
//!   en PipeWire si quedó en `off`, y redirige los flujos de audio activos al dispositivo.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::Connection;

/// UUID estándar de Bluetooth A2DP Audio Sink (auriculares y altavoces estéreo).
pub const A2DP_SINK_UUID: &str = "0000110b-0000-1000-8000-00805f9b34fb";
/// UUID estándar de Bluetooth Hands-Free Profile (HFP).
pub const HFP_HF_UUID: &str = "0000111e-0000-1000-8000-00805f9b34fb";
/// UUID estándar de Bluetooth Headset Profile (HSP).
pub const HSP_HS_UUID: &str = "00001108-0000-1000-8000-00805f9b34fb";
/// UUID estándar de Generic Audio.
pub const GENERIC_AUDIO_UUID: &str = "00001203-0000-1000-8000-00805f9b34fb";

const AGENT_OBJECT_PATH: &str = "/org/malus_de/BluetoothAgent";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtAdapterInfo {
    pub path: String,
    pub name: String,
    pub alias: String,
    pub address: String,
    pub powered: bool,
    pub discoverable: bool,
    pub discovering: bool,
    pub pairable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtDeviceInfo {
    pub path: String,
    pub address: String,
    pub name: String,
    pub icon_name: String,
    pub raw_icon: String,
    pub paired: bool,
    pub bonded: bool,
    pub trusted: bool,
    pub connected: bool,
    pub is_audio: bool,
    pub audio_sink_name: Option<String>,
    /// `true` cuando el dispositivo de audio está conectado en BlueZ pero PipeWire no tiene
    /// ningún sink `bluez_output.*` activo (el clásico «conectado en apariencia pero sin audio»).
    pub has_audio_profile_issue: bool,
    pub battery: Option<u8>,
    pub rssi: Option<i16>,
}

#[derive(Debug, Clone, Default)]
pub struct BluetoothSnapshot {
    pub bluez_available: bool,
    pub adapter: Option<BtAdapterInfo>,
    pub my_devices: Vec<BtDeviceInfo>,
    pub nearby_devices: Vec<BtDeviceInfo>,
}

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

/// Agente D-Bus nativo de Malus DE (`org.bluez.Agent1`) que permite a `bluetoothd` completar
/// el emparejamiento SSP/bonding y autorizar reconexiones automáticas de dispositivos.
struct MalusBluetoothAgent;

#[zbus::interface(name = "org.bluez.Agent1")]
impl MalusBluetoothAgent {
    async fn release(&self) {
        tracing::info!("🔵 [BT Agent] Agente liberado por BlueZ");
    }

    async fn request_pin_code(&self, device: ObjectPath<'_>) -> zbus::fdo::Result<String> {
        tracing::info!("🔵 [BT Agent] RequestPinCode para {}", device);
        Ok("0000".to_string())
    }

    async fn display_pin_code(&self, device: ObjectPath<'_>, pincode: &str) {
        tracing::info!("🔵 [BT Agent] DisplayPinCode {} -> {}", device, pincode);
    }

    async fn request_passkey(&self, device: ObjectPath<'_>) -> zbus::fdo::Result<u32> {
        tracing::info!("🔵 [BT Agent] RequestPasskey para {}", device);
        Ok(0)
    }

    async fn display_passkey(&self, device: ObjectPath<'_>, passkey: u32, entered: u16) {
        tracing::info!(
            "🔵 [BT Agent] DisplayPasskey {} -> {:06} (entered={})",
            device,
            passkey,
            entered
        );
    }

    async fn request_confirmation(
        &self,
        device: ObjectPath<'_>,
        passkey: u32,
    ) -> zbus::fdo::Result<()> {
        tracing::info!(
            "🔵 [BT Agent] RequestConfirmation auto-confirmado para {} (passkey={:06})",
            device,
            passkey
        );
        Ok(())
    }

    async fn request_authorization(&self, device: ObjectPath<'_>) -> zbus::fdo::Result<()> {
        tracing::info!(
            "🔵 [BT Agent] RequestAuthorization aprobado para {}",
            device
        );
        Ok(())
    }

    async fn authorize_service(&self, device: ObjectPath<'_>, uuid: &str) -> zbus::fdo::Result<()> {
        tracing::info!(
            "🔵 [BT Agent] AuthorizeService aprobado para {} (uuid={})",
            device,
            uuid
        );
        Ok(())
    }

    async fn cancel(&self) {
        tracing::info!("🔵 [BT Agent] Operación de emparejamiento cancelada por BlueZ");
    }
}

static SHARED_SYS_CONN: OnceLock<Mutex<Option<Connection>>> = OnceLock::new();
static AGENT_CONN_SLOT: OnceLock<Mutex<Option<Connection>>> = OnceLock::new();

async fn shared_system_connection() -> Result<Connection, String> {
    let lock = SHARED_SYS_CONN.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = lock.lock() {
        if let Some(conn) = guard.as_ref() {
            return Ok(conn.clone());
        }
    }
    let conn = Connection::system().await.map_err(|e| e.to_string())?;
    if let Ok(mut guard) = lock.lock() {
        *guard = Some(conn.clone());
    }
    Ok(conn)
}

fn invalidate_shared_connection() {
    if let Some(lock) = SHARED_SYS_CONN.get() {
        if let Ok(mut guard) = lock.lock() {
            *guard = None;
        }
    }
}

/// Registra el agente Bluetooth de Malus DE en `org.bluez.AgentManager1` una sola vez por proceso.
/// Debe llamarse al iniciar `malus-de-top-bar` (sesión persistente) y antes de emparejar desde
/// `malus-de-settings` como respaldo si se ejecuta de forma independiente.
pub async fn ensure_default_agent_registered() -> Result<(), String> {
    let slot = AGENT_CONN_SLOT.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = slot.lock() {
        if guard.is_some() {
            return Ok(());
        }
    }

    let conn = zbus::connection::Builder::system()
        .map_err(|e| e.to_string())?
        .serve_at(AGENT_OBJECT_PATH, MalusBluetoothAgent)
        .map_err(|e| e.to_string())?
        .build()
        .await
        .map_err(|e| e.to_string())?;

    let agent_path = OwnedObjectPath::try_from(AGENT_OBJECT_PATH).map_err(|e| e.to_string())?;
    match conn
        .call_method(
            Some("org.bluez"),
            "/org/bluez",
            Some("org.bluez.AgentManager1"),
            "RegisterAgent",
            &(&agent_path, "DisplayYesNo"),
        )
        .await
    {
        Ok(_) => {
            tracing::info!("🔵 [BT Agent] Agente BlueZ registrado en {}", AGENT_OBJECT_PATH);
        }
        Err(err) => {
            let msg = err.to_string();
            if !msg.contains("AlreadyExists") {
                tracing::warn!("🔵 [BT Agent] No se pudo registrar agente BlueZ: {}", msg);
                return Err(msg);
            }
        }
    }

    if let Err(err) = conn
        .call_method(
            Some("org.bluez"),
            "/org/bluez",
            Some("org.bluez.AgentManager1"),
            "RequestDefaultAgent",
            &(&agent_path,),
        )
        .await
    {
        tracing::warn!(
            "🔵 [BT Agent] Aviso al solicitar agente predeterminado: {}",
            err
        );
    } else {
        tracing::info!("🔵 [BT Agent] Agente establecido como predeterminado en BlueZ");
    }

    if let Ok(mut guard) = slot.lock() {
        *guard = Some(conn);
    }
    Ok(())
}

/// Comprueba si un UUID Bluetooth corresponde a un perfil de audio (A2DP, HFP, HSP, Generic Audio).
pub fn is_audio_uuid(uuid: &str) -> bool {
    let low = uuid.trim().to_ascii_lowercase();
    low.starts_with("0000110b-")
        || low.starts_with("0000111e-")
        || low.starts_with("00001108-")
        || low.starts_with("00001203-")
        || low.starts_with("0000110d-")
}

/// Determina si un dispositivo Bluetooth es de audio usando UUIDs, clase de dispositivo, icono o nombre.
pub fn infer_is_audio_device(uuids: &[String], raw_icon: &str, class: Option<u32>, name: &str) -> bool {
    if uuids.iter().any(|u| is_audio_uuid(u)) {
        return true;
    }
    // Clase Bluetooth CoD: bits 12..8 = Major Device Class; 0x04 = Audio/Video.
    if let Some(cod) = class {
        if ((cod >> 8) & 0x1F) == 0x04 {
            return true;
        }
    }
    let icon_l = raw_icon.to_ascii_lowercase();
    if icon_l.contains("audio") || icon_l.contains("headset") || icon_l.contains("headphone") || icon_l.contains("speaker") {
        return true;
    }
    let name_l = name.to_ascii_lowercase();
    name_l.contains("airpods")
        || name_l.contains("buds")
        || name_l.contains("headset")
        || name_l.contains("headphone")
        || name_l.contains("auricular")
        || name_l.contains("speaker")
        || name_l.contains("bocina")
        || name_l.contains("soundcore")
        || name_l.contains("space one")
        || name_l.contains("wh-")
        || name_l.contains("wf-")
        || name_l.contains("beats")
        || name_l.contains("jbl")
        || name_l.contains("bose")
}

/// Resuelve el nombre de icono simbólico GTK4 para un dispositivo Bluetooth.
pub fn resolve_bt_icon(raw_icon: &str, name: &str, is_audio: bool) -> String {
    let icon_l = raw_icon.to_ascii_lowercase();
    let name_l = name.to_ascii_lowercase();
    if icon_l.contains("audio-headset")
        || icon_l.contains("audio-headphones")
        || name_l.contains("airpods")
        || name_l.contains("buds")
        || name_l.contains("headset")
        || name_l.contains("headphones")
        || name_l.contains("soundcore")
        || name_l.contains("space one")
        || name_l.contains("wh-")
        || name_l.contains("wf-")
        || name_l.contains("beats")
    {
        "audio-headset-symbolic".to_string()
    } else if icon_l.contains("audio-card")
        || icon_l.contains("speaker")
        || name_l.contains("speaker")
        || name_l.contains("bocina")
        || name_l.contains("jbl")
    {
        "audio-speakers-symbolic".to_string()
    } else if icon_l.contains("input-keyboard")
        || name_l.contains("keyboard")
        || name_l.contains("teclado")
    {
        "input-keyboard-symbolic".to_string()
    } else if icon_l.contains("input-mouse")
        || name_l.contains("mouse")
        || name_l.contains("ratón")
        || name_l.contains("raton")
    {
        "input-mouse-symbolic".to_string()
    } else if icon_l.contains("input-gaming")
        || name_l.contains("controller")
        || name_l.contains("gamepad")
        || name_l.contains("dualsense")
        || name_l.contains("xbox")
    {
        "input-gaming-symbolic".to_string()
    } else if icon_l.contains("phone")
        || name_l.contains("iphone")
        || name_l.contains("pixel")
        || name_l.contains("galaxy")
    {
        "phone-symbolic".to_string()
    } else if icon_l.contains("computer") || name_l.contains("macbook") || name_l.contains("laptop") {
        "computer-symbolic".to_string()
    } else if is_audio {
        "audio-headset-symbolic".to_string()
    } else {
        "bluetooth-active-symbolic".to_string()
    }
}

async fn get_managed_objects(conn: &Connection) -> Result<ManagedObjects, String> {
    let reply = conn
        .call_method(
            Some("org.bluez"),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
        .map_err(|e| e.to_string())?;
    reply
        .body()
        .deserialize::<ManagedObjects>()
        .map_err(|e| e.to_string())
}

/// Clasifica la lista cruda de dispositivos BlueZ en «Mis dispositivos» y «Dispositivos cercanos».
pub fn classify_bt_devices(raw_devices: Vec<BtDeviceInfo>) -> (Vec<BtDeviceInfo>, Vec<BtDeviceInfo>) {
    let mut my_devices = Vec::new();
    let mut nearby_devices = Vec::new();

    for dev in raw_devices {
        if dev.paired || dev.bonded || dev.connected {
            my_devices.push(dev);
        } else if dev.rssi.is_some() {
            // Solo incluir en «Dispositivos cercanos» los que están encendidos y
            // transmitiendo señal activa en el escaneo actual (descarta caché apagada).
            nearby_devices.push(dev);
        }
    }

    my_devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    nearby_devices.sort_by(|a, b| {
        // Priorizar dispositivos conocidos/con nombre real y de audio o con mejor señal RSSI
        let a_named = !a.name.is_empty() && a.name != a.address;
        let b_named = !b.name.is_empty() && b.name != b.address;
        b.trusted
            .cmp(&a.trusted)
            .then_with(|| b_named.cmp(&a_named))
            .then_with(|| b.is_audio.cmp(&a.is_audio))
            .then_with(|| b.rssi.unwrap_or(i16::MIN).cmp(&a.rssi.unwrap_or(i16::MIN)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    (my_devices, nearby_devices)
}

/// Obtiene una instantánea completa del adaptador BlueZ, dispositivos vinculados y cercanos,
/// cruzando con PipeWire para saber si cada dispositivo de audio tiene realmente un sink activo.
pub async fn collect_bluetooth_snapshot() -> BluetoothSnapshot {
    let conn = match shared_system_connection().await {
        Ok(c) => c,
        Err(err) => {
            tracing::warn!("🔵 [BT] No se pudo conectar al bus D-Bus del sistema: {}", err);
            return BluetoothSnapshot::default();
        }
    };

    let objects = match get_managed_objects(&conn).await {
        Ok(o) => o,
        Err(err) => {
            tracing::warn!("🔵 [BT] Error consultando org.bluez GetManagedObjects: {}", err);
            invalidate_shared_connection();
            if let Ok(fresh) = shared_system_connection().await {
                match get_managed_objects(&fresh).await {
                    Ok(o) => o,
                    Err(e2) => {
                        tracing::warn!("🔵 [BT] Reintento GetManagedObjects falló: {}", e2);
                        return BluetoothSnapshot::default();
                    }
                }
            } else {
                return BluetoothSnapshot::default();
            }
        }
    };

    let mut adapter: Option<BtAdapterInfo> = None;
    for (path, ifaces) in &objects {
        if let Some(ap) = ifaces.get("org.bluez.Adapter1") {
            let addr = ap
                .get("Address")
                .and_then(extract_string)
                .unwrap_or_default();
            let name = ap
                .get("Name")
                .and_then(extract_string)
                .unwrap_or_else(|| "Bluetooth".to_string());
            let alias = ap
                .get("Alias")
                .and_then(extract_string)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| name.clone());
            let powered = ap.get("Powered").and_then(extract_bool).unwrap_or(false);
            let discoverable = ap
                .get("Discoverable")
                .and_then(extract_bool)
                .unwrap_or(false);
            let discovering = ap
                .get("Discovering")
                .and_then(extract_bool)
                .unwrap_or(false);
            let pairable = ap.get("Pairable").and_then(extract_bool).unwrap_or(false);
            if adapter.is_none() || powered {
                adapter = Some(BtAdapterInfo {
                    path: path.as_str().to_string(),
                    name,
                    alias,
                    address: addr,
                    powered,
                    discoverable,
                    discovering,
                    pairable,
                });
            }
        }
    }

    let active_bluez_sinks = crate::audio::list_active_bluez_sinks();

    let adapter_prefix = adapter
        .as_ref()
        .map(|a| format!("{}/", a.path))
        .unwrap_or_else(|| "/org/bluez/".to_string());

    let mut raw_devices = Vec::new();
    for (path, ifaces) in objects {
        let p_str = path.as_str();
        if !p_str.starts_with(&adapter_prefix) {
            continue;
        }
        if let Some(dp) = ifaces.get("org.bluez.Device1") {
            let address = dp
                .get("Address")
                .and_then(extract_string)
                .unwrap_or_default();
            let name = dp
                .get("Name")
                .or_else(|| dp.get("Alias"))
                .and_then(extract_string)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| address.clone());
            let paired = dp.get("Paired").and_then(extract_bool).unwrap_or(false);
            let bonded = dp.get("Bonded").and_then(extract_bool).unwrap_or(false);
            let trusted = dp.get("Trusted").and_then(extract_bool).unwrap_or(false);
            let connected = dp.get("Connected").and_then(extract_bool).unwrap_or(false);
            let raw_icon = dp.get("Icon").and_then(extract_string).unwrap_or_default();
            let class = dp.get("Class").and_then(extract_u32);
            let uuids = dp
                .get("UUIDs")
                .map(extract_string_array)
                .unwrap_or_default();
            let is_audio = infer_is_audio_device(&uuids, &raw_icon, class, &name);
            let icon_name = resolve_bt_icon(&raw_icon, &name, is_audio);
            let battery = ifaces
                .get("org.bluez.Battery1")
                .and_then(|b| b.get("Percentage").and_then(extract_u8));
            let rssi = dp.get("RSSI").and_then(extract_i16);

            let audio_sink_name = active_bluez_sinks
                .get(&address.to_ascii_uppercase())
                .cloned();
            let has_audio_profile_issue = connected && is_audio && audio_sink_name.is_none();

            raw_devices.push(BtDeviceInfo {
                path: p_str.to_string(),
                address,
                name,
                icon_name,
                raw_icon,
                paired,
                bonded,
                trusted,
                connected,
                is_audio,
                audio_sink_name,
                has_audio_profile_issue,
                battery,
                rssi,
            });
        }
    }

    let (my_devices, nearby_devices) = classify_bt_devices(raw_devices);
    BluetoothSnapshot {
        bluez_available: true,
        adapter,
        my_devices,
        nearby_devices,
    }
}

async fn find_adapter_state(conn: &Connection) -> Option<(String, bool, bool)> {
    let objects = get_managed_objects(conn).await.ok()?;
    let mut fallback: Option<(String, bool, bool)> = None;
    for (path, ifaces) in objects {
        if let Some(ap) = ifaces.get("org.bluez.Adapter1") {
            let powered = ap.get("Powered").and_then(extract_bool).unwrap_or(false);
            let discovering = ap
                .get("Discovering")
                .and_then(extract_bool)
                .unwrap_or(false);
            let tuple = (path.as_str().to_string(), powered, discovering);
            if powered {
                return Some(tuple);
            }
            if fallback.is_none() {
                fallback = Some(tuple);
            }
        }
    }
    fallback
}

/// Enciende o apaga el adaptador Bluetooth (y si se enciende, habilita `Pairable`).
pub async fn set_adapter_powered(adapter_path: Option<&str>, powered: bool) -> Result<(), String> {
    let conn = shared_system_connection().await?;
    let path = match adapter_path {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => find_adapter_state(&conn)
            .await
            .map(|(p, _, _)| p)
            .unwrap_or_else(|| "/org/bluez/hci0".to_string()),
    };
    conn.call_method(
        Some("org.bluez"),
        path.as_str(),
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &("org.bluez.Adapter1", "Powered", Value::from(powered)),
    )
    .await
    .map_err(|e| e.to_string())?;

    if powered {
        let _ = conn
            .call_method(
                Some("org.bluez"),
                path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &("org.bluez.Adapter1", "Pairable", Value::from(true)),
            )
            .await;
    }
    Ok(())
}

/// Inicia o detiene la búsqueda de dispositivos cercanos en el adaptador Bluetooth.
/// Si `also_discoverable` es `true`, hace el equipo visible mientras la búsqueda esté activa.
pub async fn set_adapter_discovering(enable: bool, also_discoverable: bool) -> Result<(), String> {
    let conn = shared_system_connection().await?;
    let Some((adapter_path, powered, discovering)) = find_adapter_state(&conn).await else {
        return Err("BlueZ no encontró ningún adaptador".to_string());
    };
    if !powered {
        return Err("El adaptador Bluetooth está desactivado".to_string());
    }

    if enable {
        let _ = conn
            .call_method(
                Some("org.bluez"),
                adapter_path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &("org.bluez.Adapter1", "Pairable", Value::from(true)),
            )
            .await;
    }
    if also_discoverable || !enable {
        let _ = conn
            .call_method(
                Some("org.bluez"),
                adapter_path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &("org.bluez.Adapter1", "Discoverable", Value::from(enable)),
            )
            .await;
    }

    if enable && !discovering {
        if let Err(err) = conn
            .call_method(
                Some("org.bluez"),
                adapter_path.as_str(),
                Some("org.bluez.Adapter1"),
                "StartDiscovery",
                &(),
            )
            .await
        {
            let msg = err.to_string();
            if !msg.contains("InProgress") {
                return Err(msg);
            }
        }
    } else if !enable && discovering {
        if let Err(err) = conn
            .call_method(
                Some("org.bluez"),
                adapter_path.as_str(),
                Some("org.bluez.Adapter1"),
                "StopDiscovery",
                &(),
            )
            .await
        {
            let msg = err.to_string();
            if !msg.contains("No discovery started") && !msg.contains("Failed") {
                return Err(msg);
            }
        }
    }
    Ok(())
}

/// Marca o desmarca un dispositivo como de confianza (`Trusted`) para reconexión automática.
pub async fn set_device_trusted(path: &str, trusted: bool) -> Result<(), String> {
    let conn = shared_system_connection().await?;
    conn.call_method(
        Some("org.bluez"),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &("org.bluez.Device1", "Trusted", Value::from(trusted)),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Datos extra de un dispositivo para su modal de información: alias editable y versión.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BtDeviceExtraInfo {
    pub alias: Option<String>,
    /// Versión del dispositivo según su `Modalias` (`bluetooth:v004Cp200Fd0E41` → `0E41`).
    pub version: Option<String>,
}

/// Extrae la versión (`d…`) de un `Modalias` de BlueZ (`bluetooth:` o `usb:`).
pub fn parse_modalias_version(modalias: &str) -> Option<String> {
    let (_, ids) = modalias.split_once(':')?;
    let d = ids.rfind('d')?;
    let ver = &ids[d + 1..];
    (ver.len() == 4 && ver.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| ver.to_ascii_uppercase())
}

pub async fn read_device_extra_info(path: &str) -> Result<BtDeviceExtraInfo, String> {
    let conn = shared_system_connection().await?;
    let reply = conn
        .call_method(
            Some("org.bluez"),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &("org.bluez.Device1",),
        )
        .await
        .map_err(|e| e.to_string())?;
    let props = reply
        .body()
        .deserialize::<HashMap<String, OwnedValue>>()
        .map_err(|e| e.to_string())?;
    Ok(BtDeviceExtraInfo {
        alias: props
            .get("Alias")
            .and_then(extract_string)
            .filter(|s| !s.trim().is_empty()),
        version: props
            .get("Modalias")
            .and_then(extract_string)
            .and_then(|m| parse_modalias_version(&m)),
    })
}

/// Cambia el nombre (`Alias`) con el que se muestra el dispositivo.
pub async fn set_device_alias(path: &str, alias: &str) -> Result<(), String> {
    let conn = shared_system_connection().await?;
    conn.call_method(
        Some("org.bluez"),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &("org.bluez.Device1", "Alias", Value::from(alias)),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

async fn pause_discovery_temporarily(conn: &Connection) -> Option<String> {
    let (adapter_path, powered, discovering) = find_adapter_state(conn).await?;
    if powered && discovering {
        let _ = conn
            .call_method(
                Some("org.bluez"),
                adapter_path.as_str(),
                Some("org.bluez.Adapter1"),
                "StopDiscovery",
                &(),
            )
            .await;
        return Some(adapter_path);
    }
    None
}

/// Asegura que un dispositivo Bluetooth de audio ya conectado tenga perfil A2DP activo en BlueZ
/// y en PipeWire, y establece el sink resultante como salida predeterminada moviendo flujos activos.
pub async fn ensure_bt_audio_ready(path: &str, address: &str) -> Option<String> {
    let conn = shared_system_connection().await.ok()?;
    let mut tried_connect_profile = false;

    // Esperar brevemente a que WirePlumber cree `bluez_card.*` / `bluez_output.*` (~3.2s máx).
    for attempt in 0..13 {
        if let Some(sink) = crate::audio::find_bluez_sink_for_mac(address) {
            crate::audio::set_default_sink_and_move_streams(&sink);
            tracing::info!(
                "🎧 [BT] Audio Bluetooth activo y enrutado a '{}' ({})",
                sink,
                address
            );
            return Some(sink);
        }

        // Si existe `bluez_card.<MAC>` en perfil `off`, activarla a A2DP inmediatamente.
        let _ = crate::audio::activate_bluez_card_audio_profile(address);

        // Si tras ~750ms sigue sin existir el sink, solicitar explícitamente el perfil A2DP a BlueZ.
        if attempt == 3 && !tried_connect_profile {
            tried_connect_profile = true;
            tracing::info!(
                "🎧 [BT] Solicitando explícitamente perfil A2DP Sink ({}) para {}",
                A2DP_SINK_UUID,
                path
            );
            let _ = conn
                .call_method(
                    Some("org.bluez"),
                    path,
                    Some("org.bluez.Device1"),
                    "ConnectProfile",
                    &(A2DP_SINK_UUID,),
                )
                .await;
        }

        async_sleep_ms(250).await;
    }

    // Última comprobación tras el último intento
    let _ = crate::audio::activate_bluez_card_audio_profile(address);
    if let Some(sink) = crate::audio::find_bluez_sink_for_mac(address) {
        crate::audio::set_default_sink_and_move_streams(&sink);
        return Some(sink);
    }
    None
}

async fn async_sleep_ms(ms: u64) {
    let (tx, rx) = async_channel::bounded::<()>(1);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(ms));
        let _ = tx.send_blocking(());
    });
    let _ = rx.recv().await;
}

/// Conecta un dispositivo ya emparejado, garantiza `Trusted = true` para futuras reconexiones
/// automáticas, y si es de audio asegura perfil A2DP + enrutamiento de audio en PipeWire.
pub async fn connect_device_and_ensure_audio(
    path: &str,
    address: &str,
    is_audio: bool,
) -> Result<(), String> {
    let _ = ensure_default_agent_registered().await;
    let conn = shared_system_connection().await?;

    // Pausar el escaneo evita colisiones de radio (`br-connection-page-timeout`) y perfiles A2DP rotos.
    let _paused_adapter = pause_discovery_temporarily(&conn).await;

    // Marcar como confiable para habilitar reconexión automática futura.
    let _ = set_device_trusted(path, true).await;

    let mut connect_res = conn
        .call_method(
            Some("org.bluez"),
            path,
            Some("org.bluez.Device1"),
            "Connect",
            &(),
        )
        .await;

    if let Err(ref err) = connect_res {
        let msg = err.to_string();
        if msg.contains("InProgress") || msg.contains("br-connection-busy") || msg.contains("page-timeout") {
            async_sleep_ms(500).await;
            connect_res = conn
                .call_method(
                    Some("org.bluez"),
                    path,
                    Some("org.bluez.Device1"),
                    "Connect",
                    &(),
                )
                .await;
        }
    }

    if let Err(err) = connect_res {
        let msg = err.to_string();
        if !msg.contains("AlreadyConnected") {
            return Err(msg);
        }
    }

    if is_audio && !address.is_empty() {
        let _ = ensure_bt_audio_ready(path, address).await;
    }

    Ok(())
}

/// Empareja un dispositivo nuevo asegurando agente BlueZ + `Pairable = true` + pausa temporal
/// de escaneo, marca `Trusted = true` y lo conecta activando audio A2DP si aplica.
pub async fn pair_and_connect_device(
    path: &str,
    address: &str,
    is_audio: bool,
) -> Result<(), String> {
    let _ = ensure_default_agent_registered().await;
    let conn = shared_system_connection().await?;

    if let Some((adapter_path, powered, _)) = find_adapter_state(&conn).await {
        if !powered {
            let _ = set_adapter_powered(Some(&adapter_path), true).await;
        }
        let _ = conn
            .call_method(
                Some("org.bluez"),
                adapter_path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &("org.bluez.Adapter1", "Pairable", Value::from(true)),
            )
            .await;
    }

    let _paused_adapter = pause_discovery_temporarily(&conn).await;

    match conn
        .call_method(
            Some("org.bluez"),
            path,
            Some("org.bluez.Device1"),
            "Pair",
            &(),
        )
        .await
    {
        Ok(_) => {}
        Err(err) => {
            let msg = err.to_string();
            if !msg.contains("AlreadyExists") {
                return Err(msg);
            }
        }
    }

    let _ = set_device_trusted(path, true).await;
    connect_device_and_ensure_audio(path, address, is_audio).await
}

/// Recupera el audio de un dispositivo conectado «en apariencia pero sin audio» sin tener que
/// olvidarlo ni volver a emparejarlo: primero intenta activar A2DP/PipeWire en caliente y,
/// si no responde, realiza un ciclo limpio Disconnect -> Connect -> A2DP.
pub async fn reconnect_audio_device(path: &str, address: &str) -> Result<(), String> {
    let _ = set_device_trusted(path, true).await;
    if ensure_bt_audio_ready(path, address).await.is_some() {
        return Ok(());
    }

    tracing::info!(
        "🎧 [BT] Reiniciando enlace Bluetooth para recuperar audio de {} ({})",
        path,
        address
    );
    let _ = disconnect_device(path).await;
    async_sleep_ms(600).await;
    connect_device_and_ensure_audio(path, address, true).await
}

/// Desconecta un dispositivo Bluetooth vía D-Bus.
pub async fn disconnect_device(path: &str) -> Result<(), String> {
    let conn = shared_system_connection().await?;
    conn.call_method(
        Some("org.bluez"),
        path,
        Some("org.bluez.Device1"),
        "Disconnect",
        &(),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Elimina (olvida) un dispositivo Bluetooth del adaptador.
pub async fn remove_device(path: &str) -> Result<(), String> {
    let conn = shared_system_connection().await?;
    let adapter_path = path
        .rsplit_once('/')
        .map(|(a, _)| a)
        .unwrap_or("/org/bluez/hci0");
    let obj_path = OwnedObjectPath::try_from(path).map_err(|e| e.to_string())?;
    conn.call_method(
        Some("org.bluez"),
        adapter_path,
        Some("org.bluez.Adapter1"),
        "RemoveDevice",
        &(obj_path,),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn extract_string(val: &OwnedValue) -> Option<String> {
    match &**val {
        Value::Str(s) => Some(s.as_str().to_string()),
        _ => None,
    }
}

fn extract_bool(val: &OwnedValue) -> Option<bool> {
    match &**val {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

fn extract_u8(val: &OwnedValue) -> Option<u8> {
    match &**val {
        Value::U8(n) => Some(*n),
        _ => None,
    }
}

fn extract_u32(val: &OwnedValue) -> Option<u32> {
    match &**val {
        Value::U32(n) => Some(*n),
        _ => None,
    }
}

fn extract_i16(val: &OwnedValue) -> Option<i16> {
    match &**val {
        Value::I16(n) => Some(*n),
        _ => None,
    }
}

fn extract_string_array(val: &OwnedValue) -> Vec<String> {
    match &**val {
        Value::Array(arr) => arr
            .iter()
            .filter_map(|v| match v {
                Value::Str(s) => Some(s.as_str().to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_version_from_modalias() {
        assert_eq!(parse_modalias_version("bluetooth:v004Cp200Fd0e41").as_deref(), Some("0E41"));
        assert_eq!(parse_modalias_version("usb:v046DpB33Ed1201").as_deref(), Some("1201"));
        assert_eq!(parse_modalias_version("bluetooth:v004Cp200F"), None);
        assert_eq!(parse_modalias_version(""), None);
    }

    #[test]
    fn detects_audio_devices_from_uuids_class_and_name() {
        assert!(infer_is_audio_device(
            &[A2DP_SINK_UUID.to_string()],
            "",
            None,
            "Device X"
        ));
        assert!(infer_is_audio_device(&[], "", Some(0x240404), "Unknown"));
        assert!(infer_is_audio_device(&[], "", None, "realme Buds T200"));
        assert!(!infer_is_audio_device(
            &["00001124-0000-1000-8000-00805f9b34fb".to_string()],
            "input-keyboard",
            Some(0x002540),
            "Keychron K3"
        ));
    }

    #[test]
    fn classifies_paired_bonded_and_trusted_devices() {
        let raw = vec![
            BtDeviceInfo {
                path: "/org/bluez/hci0/dev_1".into(),
                address: "7C:E9:13:75:73:E1".into(),
                name: "soundcore Space One".into(),
                icon_name: "audio-headset-symbolic".into(),
                raw_icon: "audio-headset".into(),
                paired: true,
                bonded: false,
                trusted: true,
                connected: true,
                is_audio: true,
                audio_sink_name: None,
                has_audio_profile_issue: true,
                battery: Some(80),
                rssi: Some(-70),
            },
            BtDeviceInfo {
                path: "/org/bluez/hci0/dev_2".into(),
                address: "88:0E:85:F3:77:BF".into(),
                name: "realme Buds T200".into(),
                icon_name: "audio-headset-symbolic".into(),
                raw_icon: "audio-headset".into(),
                paired: false,
                bonded: false,
                trusted: true,
                connected: false,
                is_audio: true,
                audio_sink_name: None,
                has_audio_profile_issue: false,
                battery: None,
                rssi: None,
            },
            BtDeviceInfo {
                path: "/org/bluez/hci0/dev_3".into(),
                address: "11:22:33:44:55:66".into(),
                name: "AirPods Pro".into(),
                icon_name: "audio-headset-symbolic".into(),
                raw_icon: "audio-headset".into(),
                paired: false,
                bonded: false,
                trusted: false,
                connected: false,
                is_audio: true,
                audio_sink_name: None,
                has_audio_profile_issue: false,
                battery: None,
                rssi: Some(-58),
            },
        ];

        let (my, nearby) = classify_bt_devices(raw);
        assert_eq!(my.len(), 1);
        assert_eq!(my[0].name, "soundcore Space One");
        assert!(my[0].has_audio_profile_issue);
        // El dispositivo apagado en caché (`rssi: None`) no debe aparecer en cercanos;
        // solo el que anuncia señal activa (`rssi: Some(-58)`).
        assert_eq!(nearby.len(), 1);
        assert_eq!(nearby[0].name, "AirPods Pro");
    }
}

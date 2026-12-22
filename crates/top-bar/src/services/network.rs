use std::collections::HashSet;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::Connection;

#[derive(Clone, Debug)]
pub struct WifiApInfo {
    pub in_use: bool,
    pub ssid: String,
    pub signal: u8,
    pub is_encrypted: bool,
    /// Hay un perfil guardado para esta red.
    pub known: bool,
}

/// Estado del Wi-Fi tal como lo enseña el icono de la barra.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WifiStatus {
    Off,
    Disconnected,
    Connecting,
    Connected {
        /// Ruta D-Bus del punto de acceso en uso.
        ap_path: String,
        /// `None` si la red no anuncia su nombre.
        ssid: Option<String>,
        signal: u8,
        internet: bool,
    },
}

/// `NMDeviceState`: de «preparando» (40) a «conexiones secundarias» (90) se está conectando.
const NM_DEVICE_STATE_PREPARE: u32 = 40;
const NM_DEVICE_STATE_ACTIVATED: u32 = 100;

/// `true` si `state` (`NMDeviceState`) es un paso intermedio de la conexión.
fn is_connecting(state: u32) -> bool {
    (NM_DEVICE_STATE_PREPARE..NM_DEVICE_STATE_ACTIVATED).contains(&state)
}

/// `NMConnectivityState` de IPv4 e IPv6: basta con que una llegue a internet. Sin internet son
/// 1 (ninguna), 2 (portal cautivo) y 3 (limitada); 0 (desconocida) no se da por fallo.
fn has_internet(ip4: u32, ip6: u32) -> bool {
    !(1..=3).contains(&ip4.max(ip6))
}

pub struct NetworkService;

impl NetworkService {
    /// Obtiene si el Wi-Fi está activado en NetworkManager vía D-Bus
    pub async fn is_wifi_enabled() -> bool {
        if let Ok(conn) = Connection::system().await {
            if let Ok(reply) = conn
                .call_method(
                    Some("org.freedesktop.NetworkManager"),
                    "/org/freedesktop/NetworkManager",
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &("org.freedesktop.NetworkManager", "WirelessEnabled"),
                )
                .await
            {
                if let Ok(val) = reply.body().deserialize::<OwnedValue>() {
                    if let Some(enabled) = extract_bool(&val) {
                        return enabled;
                    }
                }
            }
        }
        false
    }

    /// Activa o desactiva el Wi-Fi en NetworkManager vía D-Bus (con fallback `nmcli radio wifi`).
    pub async fn set_wifi_enabled(enabled: bool) -> bool {
        if let Ok(conn) = Connection::system().await {
            let res = conn
                .call_method(
                    Some("org.freedesktop.NetworkManager"),
                    "/org/freedesktop/NetworkManager",
                    Some("org.freedesktop.DBus.Properties"),
                    "Set",
                    &(
                        "org.freedesktop.NetworkManager",
                        "WirelessEnabled",
                        Value::from(enabled),
                    ),
                )
                .await;
            if res.is_ok() {
                return true;
            }
        }
        let (tx, rx) = async_channel::bounded::<bool>(1);
        std::thread::spawn(move || {
            let ok = std::process::Command::new("nmcli")
                .args(["radio", "wifi", if enabled { "on" } else { "off" }])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            let _ = tx.send_blocking(ok);
        });
        rx.recv().await.unwrap_or(false)
    }

    /// Estado del Wi-Fi: encendido, conexión, intensidad de la señal y salida a internet.
    ///
    /// La conectividad es la del propio dispositivo, no la global de NetworkManager: con un cable
    /// conectado a la vez, la global sería la del cable. NetworkManager solo detecta que falta
    /// internet si tiene configurada su comprobación (`ConnectivityCheckAvailable`).
    pub async fn wifi_status() -> WifiStatus {
        if !Self::is_wifi_enabled().await {
            return WifiStatus::Off;
        }
        Self::connection_status().await.unwrap_or(WifiStatus::Disconnected)
    }

    async fn connection_status() -> Option<WifiStatus> {
        let conn = Connection::system().await.ok()?;
        let dev_path = Self::find_wifi_device(&conn).await?;
        let dev =
            Self::get_all(&conn, &dev_path, "org.freedesktop.NetworkManager.Device").await?;
        let prop = |key: &str| dev.get(key).and_then(extract_u32).unwrap_or(0);

        let state = prop("State");
        if is_connecting(state) {
            return Some(WifiStatus::Connecting);
        }
        if state != NM_DEVICE_STATE_ACTIVATED {
            return Some(WifiStatus::Disconnected);
        }
        // Al cambiar de punto de acceso hay un instante sin ninguno.
        let Some(ap_path) = Self::get_active_ap_path(&conn, &dev_path).await else {
            return Some(WifiStatus::Connecting);
        };
        let ap =
            Self::get_all(&conn, &ap_path, "org.freedesktop.NetworkManager.AccessPoint").await?;
        Some(WifiStatus::Connected {
            ssid: Self::get_ap_ssid(&conn, &ap_path).await,
            signal: ap.get("Strength").and_then(extract_u8).unwrap_or(0),
            internet: has_internet(prop("Ip4Connectivity"), prop("Ip6Connectivity")),
            ap_path,
        })
    }

    /// Todas las propiedades de una interfaz de un objeto de NetworkManager.
    async fn get_all(
        conn: &Connection,
        path: &str,
        iface: &str,
    ) -> Option<std::collections::HashMap<String, OwnedValue>> {
        conn.call_method(
            Some("org.freedesktop.NetworkManager"),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(iface,),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()
    }

    /// Obtiene el SSID de la red Wi-Fi activa actualmente
    pub async fn get_active_wifi_ssid() -> Option<String> {
        let conn = Connection::system().await.ok()?;
        let wifi_dev_path = Self::find_wifi_device(&conn).await?;

        let reply = conn
            .call_method(
                Some("org.freedesktop.NetworkManager"),
                wifi_dev_path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(
                    "org.freedesktop.NetworkManager.Device.Wireless",
                    "ActiveAccessPoint",
                ),
            )
            .await
            .ok()?;

        let body: OwnedValue = reply.body().deserialize().ok()?;
        let ap_path: OwnedObjectPath = match &*body {
            Value::ObjectPath(p) => OwnedObjectPath::from(p.clone()),
            _ => return None,
        };

        if ap_path.as_str() == "/" || ap_path.as_str().is_empty() {
            return None;
        }

        Self::get_ap_ssid(&conn, ap_path.as_str()).await
    }

    /// Escanea y lista las redes Wi-Fi disponibles usando D-Bus
    pub async fn scan_networks() -> (bool, Vec<WifiApInfo>) {
        let is_enabled = Self::is_wifi_enabled().await;
        if !is_enabled {
            return (false, Vec::new());
        }

        let conn = match Connection::system().await {
            Ok(c) => c,
            Err(_) => return (is_enabled, Vec::new()),
        };

        let wifi_dev = match Self::find_wifi_device(&conn).await {
            Some(d) => d,
            None => return (is_enabled, Vec::new()),
        };

        // Solicitar escaneo (asíncrono)
        let _ = conn
            .call_method(
                Some("org.freedesktop.NetworkManager"),
                wifi_dev.as_str(),
                Some("org.freedesktop.NetworkManager.Device.Wireless"),
                "RequestScan",
                &(std::collections::HashMap::<String, Value>::new(),),
            )
            .await;

        let active_ap = Self::get_active_ap_path(&conn, wifi_dev.as_str()).await;

        let mut ap_list: Vec<OwnedObjectPath> = Vec::new();
        if let Ok(reply) = conn
            .call_method(
                Some("org.freedesktop.NetworkManager"),
                wifi_dev.as_str(),
                Some("org.freedesktop.NetworkManager.Device.Wireless"),
                "GetAllAccessPoints",
                &(),
            )
            .await
        {
            if let Ok(paths) = reply.body().deserialize::<Vec<OwnedObjectPath>>() {
                ap_list = paths;
            }
        }

        let mut seen_ssids: HashSet<String> = HashSet::new();
        let mut networks = Vec::new();

        for ap in ap_list {
            let ap_str = ap.as_str();
            let is_active = active_ap.as_deref() == Some(ap_str);

            if let Some(ap_info) = Self::get_ap_details(&conn, ap_str, is_active).await {
                if !ap_info.ssid.is_empty() && seen_ssids.insert(ap_info.ssid.clone()) {
                    networks.push(ap_info);
                }
            }
        }

        let saved = Self::saved_wifi_profiles(&conn).await;
        for net in &mut networks {
            net.known = net.in_use || saved.iter().any(|(_, s)| s == net.ssid.as_bytes());
        }
        networks.sort_by(|a, b| {
            b.in_use
                .cmp(&a.in_use)
                .then_with(|| b.signal.cmp(&a.signal))
        });
        (true, networks)
    }

    /// Conecta a una red Wi-Fi vía D-Bus de NetworkManager (sin invocar `nmcli`, inmune a
    /// inyección de opciones `-` en SSIDs; ADR 0024, B7).
    pub async fn connect_to_ssid(ssid: &str) -> bool {
        use std::collections::HashMap;
        use zbus::zvariant::ObjectPath;

        if ssid.is_empty() {
            return false;
        }
        let Ok(conn) = Connection::system().await else {
            return false;
        };
        let Some(dev_str) = Self::find_wifi_device(&conn).await else {
            return false;
        };
        let Ok(dev_path) = ObjectPath::try_from(dev_str.as_str()) else {
            return false;
        };
        let Ok(root_obj) = ObjectPath::try_from("/") else {
            return false;
        };

        // 1. Si ya existe un perfil guardado para este SSID, activarlo directamente.
        let saved = Self::saved_wifi_profiles(&conn).await;
        if let Some((profile, _)) = saved.iter().find(|(_, s)| s == ssid.as_bytes()) {
            return conn
                .call_method(
                    Some("org.freedesktop.NetworkManager"),
                    "/org/freedesktop/NetworkManager",
                    Some("org.freedesktop.NetworkManager"),
                    "ActivateConnection",
                    &(profile.as_ref(), dev_path.as_ref(), root_obj.as_ref()),
                )
                .await
                .is_ok();
        }

        // 2. Red abierta nueva: crear y activar conexión directamente vía D-Bus.
        let mut connection_section: HashMap<&str, Value<'_>> = HashMap::new();
        connection_section.insert("id", Value::from(ssid));
        connection_section.insert("type", Value::from("802-11-wireless"));
        connection_section.insert("autoconnect", Value::from(true));

        let mut wireless_section: HashMap<&str, Value<'_>> = HashMap::new();
        wireless_section.insert("ssid", Value::from(ssid.as_bytes().to_vec()));
        wireless_section.insert("mode", Value::from("infrastructure"));

        let mut settings: HashMap<&str, HashMap<&str, Value<'_>>> = HashMap::new();
        settings.insert("connection", connection_section);
        settings.insert("802-11-wireless", wireless_section);

        conn.call_method(
            Some("org.freedesktop.NetworkManager"),
            "/org/freedesktop/NetworkManager",
            Some("org.freedesktop.NetworkManager"),
            "AddAndActivateConnection",
            &(settings, dev_path.as_ref(), root_obj.as_ref()),
        )
        .await
        .is_ok()
    }

    // Auxiliares privados

    /// Perfiles Wi-Fi guardados en NetworkManager: ruta D-Bus y SSID.
    async fn saved_wifi_profiles(conn: &Connection) -> Vec<(OwnedObjectPath, Vec<u8>)> {
        use std::collections::HashMap;
        let Ok(reply) = conn
            .call_method(
                Some("org.freedesktop.NetworkManager"),
                "/org/freedesktop/NetworkManager/Settings",
                Some("org.freedesktop.NetworkManager.Settings"),
                "ListConnections",
                &(),
            )
            .await
        else {
            return Vec::new();
        };
        let paths = reply.body().deserialize::<Vec<OwnedObjectPath>>().unwrap_or_default();
        let mut out = Vec::new();
        for path in paths {
            let Ok(settings) = conn
                .call_method(
                    Some("org.freedesktop.NetworkManager"),
                    path.as_str(),
                    Some("org.freedesktop.NetworkManager.Settings.Connection"),
                    "GetSettings",
                    &(),
                )
                .await
            else {
                continue;
            };
            let Ok(map) = settings
                .body()
                .deserialize::<HashMap<String, HashMap<String, OwnedValue>>>()
            else {
                continue;
            };
            let ssid = map.get("802-11-wireless").and_then(|w| w.get("ssid")).and_then(|v| {
                match &**v {
                    Value::Array(arr) => arr
                        .iter()
                        .map(|item| match item {
                            Value::U8(b) => Some(*b),
                            _ => None,
                        })
                        .collect::<Option<Vec<u8>>>(),
                    _ => None,
                }
            });
            if let Some(ssid) = ssid {
                out.push((path, ssid));
            }
        }
        out
    }

    async fn find_wifi_device(conn: &Connection) -> Option<String> {
        let reply = conn
            .call_method(
                Some("org.freedesktop.NetworkManager"),
                "/org/freedesktop/NetworkManager",
                Some("org.freedesktop.NetworkManager"),
                "GetDevices",
                &(),
            )
            .await
            .ok()?;

        let devices: Vec<OwnedObjectPath> = reply.body().deserialize().ok()?;
        for dev in devices {
            if let Ok(dev_type_reply) = conn
                .call_method(
                    Some("org.freedesktop.NetworkManager"),
                    dev.as_str(),
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &("org.freedesktop.NetworkManager.Device", "DeviceType"),
                )
                .await
            {
                if let Ok(val) = dev_type_reply.body().deserialize::<OwnedValue>() {
                    if let Some(t) = extract_u32(&val) {
                        if t == 2 {
                            // NM_DEVICE_TYPE_WIFI = 2
                            return Some(dev.as_str().to_string());
                        }
                    }
                }
            }
        }
        None
    }

    async fn get_active_ap_path(conn: &Connection, dev_path: &str) -> Option<String> {
        let reply = conn
            .call_method(
                Some("org.freedesktop.NetworkManager"),
                dev_path,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(
                    "org.freedesktop.NetworkManager.Device.Wireless",
                    "ActiveAccessPoint",
                ),
            )
            .await
            .ok()?;

        let val: OwnedValue = reply.body().deserialize().ok()?;
        let path: Option<OwnedObjectPath> = match &*val {
            Value::ObjectPath(p) => Some(OwnedObjectPath::from(p.clone())),
            _ => None,
        };

        if let Some(p) = path {
            if p.as_str() != "/" && !p.as_str().is_empty() {
                return Some(p.as_str().to_string());
            }
        }
        None
    }

    async fn get_ap_ssid(conn: &Connection, ap_path: &str) -> Option<String> {
        let reply = conn
            .call_method(
                Some("org.freedesktop.NetworkManager"),
                ap_path,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.NetworkManager.AccessPoint", "Ssid"),
            )
            .await
            .ok()?;

        let val: OwnedValue = reply.body().deserialize().ok()?;
        match &*val {
            Value::Array(arr) => {
                let bytes: Vec<u8> = arr
                    .iter()
                    .filter_map(|v| match v {
                        Value::U8(b) => Some(*b),
                        _ => None,
                    })
                    .collect();
                let ssid = String::from_utf8_lossy(&bytes).trim().to_string();
                if !ssid.is_empty() {
                    Some(ssid)
                } else {
                    None
                }
            }
            Value::Str(s) => {
                let ssid = s.as_str().trim().to_string();
                if !ssid.is_empty() {
                    Some(ssid)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    async fn get_ap_details(
        conn: &Connection,
        ap_path: &str,
        is_active: bool,
    ) -> Option<WifiApInfo> {
        let ssid = Self::get_ap_ssid(conn, ap_path).await?;

        let mut signal = 0u8;
        let mut is_encrypted = false;

        if let Ok(reply) = conn
            .call_method(
                Some("org.freedesktop.NetworkManager"),
                ap_path,
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &("org.freedesktop.NetworkManager.AccessPoint",),
            )
            .await
        {
            if let Ok(props) = reply
                .body()
                .deserialize::<std::collections::HashMap<String, OwnedValue>>()
            {
                if let Some(s_val) = props.get("Strength") {
                    if let Some(s) = extract_u8(s_val) {
                        signal = s;
                    }
                }
                let wpa = props.get("WpaFlags").and_then(extract_u32).unwrap_or(0);
                let rsn = props.get("RsnFlags").and_then(extract_u32).unwrap_or(0);
                is_encrypted = wpa > 0 || rsn > 0;
            }
        }

        Some(WifiApInfo {
            in_use: is_active,
            ssid,
            signal,
            is_encrypted,
            known: is_active,
        })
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
        Value::U8(u) => Some(*u),
        _ => None,
    }
}

fn extract_u32(val: &OwnedValue) -> Option<u32> {
    match &**val {
        Value::U32(u) => Some(*u),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internet_needs_full_connectivity_on_either_ip_version() {
        assert!(has_internet(4, 4));
        assert!(has_internet(4, 1));
        assert!(has_internet(1, 4));
        assert!(!has_internet(3, 1));
        assert!(!has_internet(2, 1));
        assert!(!has_internet(1, 1));
        // Desconocida: no se avisa de un fallo sin saberlo.
        assert!(has_internet(0, 0));
    }

    #[test]
    fn connecting_covers_only_intermediate_states() {
        assert!(!is_connecting(30));
        assert!(is_connecting(40));
        assert!(is_connecting(70));
        assert!(is_connecting(90));
        assert!(!is_connecting(100));
        assert!(!is_connecting(110));
    }
}

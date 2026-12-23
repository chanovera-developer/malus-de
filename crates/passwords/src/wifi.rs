//! Redes Wi-Fi guardadas en NetworkManager (fase 3 de ADR 0020).
//!
//! Se leen por D-Bus en el bus del sistema:
//! - `Settings.ListConnections` da las conexiones; de cada una, `GetSettings` dice si es Wi-Fi,
//!   su nombre (SSID), seguridad y si está oculta.
//! - `GetSecrets("802-11-wireless-security")` da la contraseña. NetworkManager la entrega si
//!   polkit lo permite; si no, la red sale igual, sin contraseña.
//!
//!   Las que no usan contraseña de red (abiertas) o no la dan aquí (de empresa) no se listan
//!   ([`has_network_password`]); siguen en Ajustes > Wi-Fi, y el equipo se conecta igual.
//!
//! - `ActiveConnections` dice cuál está conectada ahora.
//! - [`forget`] la borra (`Connection.Delete`), como «Olvidar esta red» en Ajustes.
//!
//! No se editan aquí (eso es Ajustes > Wi-Fi) y nunca pasan al llavero: la interfaz las
//! recibe como [`Item`]s de tipo [`ItemKind::WiFi`] junto a los demás y las olvida al bloquear.
//!
//! También aquí, el texto del **QR para compartir la red** (formato `WIFI:` que entienden las
//! cámaras de Android e iOS).

use crate::model::{Item, ItemKind, WifiInfo, WifiSecurity};
use gio::glib::{Variant, VariantDict, VariantTy};

const NM: &str = "org.freedesktop.NetworkManager";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const SECURITY: &str = "802-11-wireless-security";
const TIMEOUT_MS: i32 = 5_000;

/// Prefijo del `id` de los elementos Wi-Fi (`wifi:<uuid>`), para no chocar con los del llavero.
pub const ID_PREFIX: &str = "wifi:";

fn system_bus() -> Result<gio::DBusConnection, String> {
    gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).map_err(|e| e.to_string())
}

fn nm_call(
    conn: &gio::DBusConnection,
    object: &str,
    iface: &str,
    method: &str,
    params: Option<&Variant>,
    reply: &str,
) -> Result<Variant, gio::glib::Error> {
    conn.call_sync(
        Some(NM),
        object,
        iface,
        method,
        params,
        Some(VariantTy::new(reply).expect("tipo D-Bus válido")),
        gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
        TIMEOUT_MS,
        gio::Cancellable::NONE,
    )
}

/// Propiedad D-Bus (`Properties.Get`), ya desenvuelta del `v`.
fn property(conn: &gio::DBusConnection, object: &str, iface: &str, name: &str) -> Option<Variant> {
    nm_call(conn, object, "org.freedesktop.DBus.Properties", "Get", Some(&(iface, name).into()), "(v)")
        .ok()
        .and_then(|v| v.child_value(0).as_variant())
}

/// UUID de las conexiones activas.
fn active_uuids(conn: &gio::DBusConnection) -> Vec<String> {
    let Some(paths) = property(conn, "/org/freedesktop/NetworkManager", NM, "ActiveConnections") else {
        return Vec::new();
    };
    paths
        .iter()
        .filter_map(|p| p.str().map(str::to_string))
        .filter_map(|p| property(conn, &p, "org.freedesktop.NetworkManager.Connection.Active", "Uuid"))
        .filter_map(|v| v.str().map(str::to_string))
        .collect()
}

/// Olvida la red: borra la conexión de NetworkManager (con su contraseña). Si la conexión es
/// del sistema, polkit puede pedir la contraseña de administrador.
pub fn forget(uuid: &str) -> Result<(), String> {
    let conn = system_bus()?;
    let path = nm_call(&conn, SETTINGS_PATH, SETTINGS, "GetConnectionByUuid", Some(&(uuid,).into()), "(o)")
        .map_err(|e| e.message().to_string())?;
    let path = path.child_value(0).str().unwrap_or_default().to_string();
    nm_call(&conn, &path, CONNECTION, "Delete", None, "()").map(|_| ()).map_err(|e| e.message().to_string())
}

/// Las redes Wi-Fi guardadas, con su contraseña cuando NetworkManager la da.
pub fn load() -> Result<Vec<Item>, String> {
    let conn = system_bus()?;
    let call = |object: &str, iface: &str, method: &str, params: Option<&Variant>, reply: &str| {
        nm_call(&conn, object, iface, method, params, reply)
    };
    let active = active_uuids(&conn);
    let visible = visible_key_mgmt(&conn);
    let list = call(SETTINGS_PATH, SETTINGS, "ListConnections", None, "(ao)").map_err(|e| e.to_string())?;
    let paths: Vec<String> = list.child_value(0).iter().filter_map(|p| p.str().map(str::to_string)).collect();
    let mut out = Vec::new();
    for path in paths {
        let Ok(settings) = call(&path, CONNECTION, "GetSettings", None, "(a{sa{sv}})") else { continue };
        let settings = settings.child_value(0);
        let Some(mut item) = item_from_settings(&settings).filter(has_network_password) else { continue };
        if let Some(info) = item.wifi.as_mut() {
            info.connected = active.contains(&info.uuid);
        }
        if let Some(info) = item.wifi.as_mut() {
            let ssid = item.title.as_bytes();
            info.security = refine_security(info.security, visible.get(ssid).copied());
        }
        match call(&path, CONNECTION, "GetSecrets", Some(&(SECURITY,).into()), "(a{sa{sv}})") {
            Ok(secrets) => item.password = password_from_secrets(&secrets.child_value(0)).unwrap_or_default(),
            Err(e) => tracing::info!("Sin contraseña para la red «{}»: {e}", item.title),
        }
        out.push(item);
    }
    Ok(out)
}

/// ¿La red se une con una contraseña que se pueda enseñar aquí? Las abiertas no tienen, y las de
/// empresa usan una cuenta. Una red con contraseña que el sistema no dejó leer sí cuenta.
pub fn has_network_password(item: &Item) -> bool {
    item.wifi.as_ref().is_some_and(|w| w.security.needs_password())
}

/// Sección `name` de un `a{sa{sv}}` de NetworkManager.
fn section(settings: &Variant, name: &str) -> Option<VariantDict> {
    settings
        .iter()
        .find(|entry| entry.child_value(0).str() == Some(name))
        .map(|entry| VariantDict::new(Some(&entry.child_value(1))))
}

fn string(dict: &VariantDict, key: &str) -> Option<String> {
    dict.lookup_value(key, Some(VariantTy::STRING)).and_then(|v| v.str().map(str::to_string))
}

/// Elemento de una conexión, si es Wi-Fi en modo cliente (los puntos de acceso que crea el
/// propio equipo también valen: se comparten igual).
pub fn item_from_settings(settings: &Variant) -> Option<Item> {
    let connection = section(settings, "connection")?;
    if string(&connection, "type").as_deref() != Some("802-11-wireless") {
        return None;
    }
    let wireless = section(settings, "802-11-wireless")?;
    let ssid_bytes: Vec<u8> = wireless.lookup_value("ssid", Some(VariantTy::BYTE_STRING))?.get()?;
    // NetworkManager manda los bytes tal cual; un `ay` escrito como cadena trae un NUL final.
    let ssid = String::from_utf8_lossy(&ssid_bytes).trim_end_matches('\0').to_string();
    let uuid = string(&connection, "uuid")?;
    let hidden = wireless.lookup_value("hidden", Some(VariantTy::BOOLEAN)).and_then(|v| v.get()).unwrap_or(false);
    let key_mgmt = section(settings, SECURITY).and_then(|s| string(&s, "key-mgmt"));
    let timestamp = connection
        .lookup_value("timestamp", Some(VariantTy::UINT64))
        .and_then(|v| v.get::<u64>())
        .unwrap_or(0) as i64;
    Some(Item {
        id: format!("{ID_PREFIX}{uuid}"),
        kind: ItemKind::WiFi,
        title: if ssid.is_empty() { string(&connection, "id").unwrap_or_default() } else { ssid },
        created: timestamp,
        modified: timestamp,
        wifi: Some(WifiInfo { uuid, security: security_of(key_mgmt.as_deref()), hidden, connected: false }),
        ..Default::default()
    })
}

/// Banderas `RsnFlags` de NetworkManager (`NM80211ApSecurityFlags`).
const AP_KEY_MGMT_PSK: u32 = 0x100;
const AP_KEY_MGMT_SAE: u32 = 0x400;

/// Lo que anuncian las redes visibles ahora: SSID → `RsnFlags` de todos sus puntos de acceso.
fn visible_key_mgmt(conn: &gio::DBusConnection) -> std::collections::HashMap<Vec<u8>, u32> {
    let mut out = std::collections::HashMap::new();
    let Ok(devices) = nm_call(conn, "/org/freedesktop/NetworkManager", NM, "GetDevices", None, "(ao)") else {
        return out;
    };
    for device in devices.child_value(0).iter().filter_map(|d| d.str().map(str::to_string)) {
        // 2 = NM_DEVICE_TYPE_WIFI.
        let wifi = property(conn, &device, "org.freedesktop.NetworkManager.Device", "DeviceType")
            .and_then(|v| v.get::<u32>())
            == Some(2);
        if !wifi {
            continue;
        }
        let Ok(aps) = nm_call(conn, &device, "org.freedesktop.NetworkManager.Device.Wireless", "GetAllAccessPoints", None, "(ao)")
        else {
            continue;
        };
        for ap in aps.child_value(0).iter().filter_map(|a| a.str().map(str::to_string)) {
            let iface = "org.freedesktop.NetworkManager.AccessPoint";
            let Some(ssid) = property(conn, &ap, iface, "Ssid").and_then(|v| v.get::<Vec<u8>>()) else { continue };
            let flags = property(conn, &ap, iface, "RsnFlags").and_then(|v| v.get::<u32>()).unwrap_or(0);
            *out.entry(ssid).or_insert(0) |= flags;
        }
    }
    out
}

/// Corrige la seguridad del perfil con lo que anuncia el router, si está a la vista: un perfil
/// `wpa-psk` puede ser de un router WPA3 o mixto (y al revés).
pub fn refine_security(profile: WifiSecurity, rsn_flags: Option<u32>) -> WifiSecurity {
    let personal = matches!(profile, WifiSecurity::WpaPersonal | WifiSecurity::Wpa3Personal | WifiSecurity::Wpa2Wpa3Personal);
    match rsn_flags {
        Some(flags) if personal => match (flags & AP_KEY_MGMT_PSK != 0, flags & AP_KEY_MGMT_SAE != 0) {
            (true, true) => WifiSecurity::Wpa2Wpa3Personal,
            (false, true) => WifiSecurity::Wpa3Personal,
            (true, false) => WifiSecurity::WpaPersonal,
            (false, false) => profile,
        },
        _ => profile,
    }
}

/// Seguridad según `802-11-wireless-security.key-mgmt` (sin sección: red abierta).
pub fn security_of(key_mgmt: Option<&str>) -> WifiSecurity {
    match key_mgmt {
        None => WifiSecurity::Open,
        Some("none") => WifiSecurity::Wep,
        Some("wpa-psk") => WifiSecurity::WpaPersonal,
        Some("sae") => WifiSecurity::Wpa3Personal,
        Some("owe") => WifiSecurity::Owe,
        Some(_) => WifiSecurity::Enterprise,
    }
}

/// Contraseña de la respuesta de `GetSecrets`: `psk` o la clave WEP en uso.
pub fn password_from_secrets(secrets: &Variant) -> Option<String> {
    let sec = section(secrets, SECURITY)?;
    if let Some(psk) = string(&sec, "psk").filter(|s| !s.is_empty()) {
        return Some(psk);
    }
    let index = sec.lookup_value("wep-tx-keyidx", Some(VariantTy::UINT32)).and_then(|v| v.get::<u32>()).unwrap_or(0);
    string(&sec, &format!("wep-key{index}")).filter(|s| !s.is_empty())
}

/// Texto del QR para unirse a la red (`WIFI:T:WPA;S:…;P:…;;`). `None` en las de empresa, que
/// no se pueden compartir así, o si falta la contraseña de una red que la necesita.
pub fn share_payload(ssid: &str, security: WifiSecurity, password: &str, hidden: bool) -> Option<String> {
    let kind = match security {
        WifiSecurity::Open | WifiSecurity::Owe => "nopass",
        WifiSecurity::Wep => "WEP",
        // WPA3 también va como «WPA»: es lo que reconocen las cámaras de los teléfonos.
        WifiSecurity::WpaPersonal | WifiSecurity::Wpa3Personal | WifiSecurity::Wpa2Wpa3Personal => "WPA",
        WifiSecurity::Enterprise => return None,
    };
    let mut out = format!("WIFI:T:{kind};S:{};", escape(ssid));
    if kind != "nopass" {
        if password.is_empty() {
            return None;
        }
        out.push_str(&format!("P:{};", escape(password)));
    }
    if hidden {
        out.push_str("H:true;");
    }
    out.push(';');
    Some(out)
}

/// Escapa los caracteres especiales del formato `WIFI:`.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | ';' | ',' | ':' | '"') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Redes de ejemplo para `MALUS_PASSWORDS_MEMORY=1`.
pub fn sample() -> Vec<Item> {
    let now = crate::now_unix();
    let make = |ssid: &str, password: &str, security: WifiSecurity, hidden: bool, days: i64| Item {
        // La primera, la conectada.
        id: format!("{ID_PREFIX}{ssid}"),
        kind: ItemKind::WiFi,
        title: ssid.into(),
        password: password.into(),
        created: now - days * 86_400,
        modified: now - days * 86_400,
        wifi: Some(WifiInfo { uuid: ssid.into(), security, hidden, connected: days == 1 }),
        ..Default::default()
    };
    vec![
        make("Casa", "naranja-limon-42", WifiSecurity::Wpa3Personal, false, 1),
        make("Oficina 5G", "Oficina;2024", WifiSecurity::WpaPersonal, false, 6),
        // Con contraseña, pero el sistema no dejó leerla.
        make("Taller", "", WifiSecurity::WpaPersonal, true, 40),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Variant {
        Variant::parse(Some(VariantTy::new("a{sa{sv}}").unwrap()), text).unwrap()
    }

    #[test]
    fn wifi_connections_become_items() {
        let settings = parse(
            "{'connection': {'type': <'802-11-wireless'>, 'id': <'Mi red'>, 'uuid': <'abc'>, 'timestamp': <uint64 1700000000>},
              '802-11-wireless': {'ssid': <b'Casa'>, 'hidden': <true>},
              '802-11-wireless-security': {'key-mgmt': <'sae'>}}",
        );
        let item = item_from_settings(&settings).unwrap();
        assert_eq!(item.id, "wifi:abc");
        assert_eq!(item.title, "Casa");
        assert!(item.is_wifi());
        assert_eq!(item.modified, 1_700_000_000);
        let info = item.wifi.unwrap();
        assert_eq!(info.security, WifiSecurity::Wpa3Personal);
        assert!(info.hidden);

        let wired = parse("{'connection': {'type': <'802-3-ethernet'>, 'uuid': <'x'>}}");
        assert!(item_from_settings(&wired).is_none());
        let open = parse(
            "{'connection': {'type': <'802-11-wireless'>, 'uuid': <'o'>}, '802-11-wireless': {'ssid': <b'Cafe'>}}",
        );
        assert_eq!(item_from_settings(&open).unwrap().wifi.unwrap().security, WifiSecurity::Open);
    }

    #[test]
    fn only_networks_with_a_password_are_listed() {
        let listed = |key_mgmt: Option<&str>| {
            let security = key_mgmt
                .map(|k| format!(", '802-11-wireless-security': {{'key-mgmt': <'{k}'>}}"))
                .unwrap_or_default();
            let settings = parse(&format!(
                "{{'connection': {{'type': <'802-11-wireless'>, 'uuid': <'u'>}}, '802-11-wireless': {{'ssid': <b'Red'>}}{security}}}"
            ));
            has_network_password(&item_from_settings(&settings).unwrap())
        };
        for with in ["wpa-psk", "sae", "none"] {
            assert!(listed(Some(with)), "{with}");
        }
        for without in [None, Some("owe"), Some("wpa-eap")] {
            assert!(!listed(without), "{without:?}");
        }
        assert!(sample().iter().all(has_network_password));
    }

    #[test]
    fn secrets_give_psk_or_wep_key() {
        assert_eq!(
            password_from_secrets(&parse("{'802-11-wireless-security': {'psk': <'secreto'>}}")).as_deref(),
            Some("secreto")
        );
        assert_eq!(
            password_from_secrets(&parse(
                "{'802-11-wireless-security': {'wep-tx-keyidx': <uint32 1>, 'wep-key1': <'clave1'>}}"
            ))
            .as_deref(),
            Some("clave1")
        );
        assert_eq!(password_from_secrets(&parse("{}")), None);
    }

    #[test]
    fn share_payload_escapes_and_skips_enterprise() {
        assert_eq!(
            share_payload("Mi;Red", WifiSecurity::WpaPersonal, "a:b\\c", false).as_deref(),
            Some("WIFI:T:WPA;S:Mi\\;Red;P:a\\:b\\\\c;;")
        );
        assert_eq!(share_payload("Cafe", WifiSecurity::Open, "", true).as_deref(), Some("WIFI:T:nopass;S:Cafe;H:true;;"));
        assert_eq!(share_payload("Corp", WifiSecurity::Enterprise, "x", false), None);
        assert_eq!(share_payload("Casa", WifiSecurity::WpaPersonal, "", false), None);
    }

    /// Contra el NetworkManager del equipo: `cargo test -p malus-de-passwords -- --ignored`.
    #[test]
    #[ignore]
    fn loads_from_system() {
        let items = load().expect("NetworkManager");
        for i in &items {
            let info = i.wifi.as_ref().unwrap();
            println!("{} {:?} oculta={} conectada={} contraseña={}", i.title, info.security, info.hidden, info.connected, !i.password.is_empty());
        }
    }

    #[test]
    fn router_flags_refine_the_profile() {
        assert_eq!(refine_security(WifiSecurity::WpaPersonal, Some(0x100 | 0x400)), WifiSecurity::Wpa2Wpa3Personal);
        assert_eq!(refine_security(WifiSecurity::WpaPersonal, Some(0x400)), WifiSecurity::Wpa3Personal);
        assert_eq!(refine_security(WifiSecurity::Wpa3Personal, Some(0x100)), WifiSecurity::WpaPersonal);
        assert_eq!(refine_security(WifiSecurity::WpaPersonal, None), WifiSecurity::WpaPersonal);
        assert_eq!(refine_security(WifiSecurity::Enterprise, Some(0x400)), WifiSecurity::Enterprise);
    }

    #[test]
    fn key_mgmt_maps_to_security() {
        assert_eq!(security_of(Some("wpa-psk")), WifiSecurity::WpaPersonal);
        assert_eq!(security_of(Some("none")), WifiSecurity::Wep);
        assert_eq!(security_of(Some("owe")), WifiSecurity::Owe);
        assert_eq!(security_of(Some("wpa-eap")), WifiSecurity::Enterprise);
    }
}

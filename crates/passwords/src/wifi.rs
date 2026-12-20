//! Redes Wi-Fi guardadas en NetworkManager (fase 3 de ADR 0020).
//!
//! Se leen por D-Bus en el bus del sistema:
//! - `Settings.ListConnections` da las conexiones; de cada una, `GetSettings` dice si es Wi-Fi,
//!   su nombre (SSID), seguridad y si está oculta.
//! - `GetSecrets("802-11-wireless-security")` da la contraseña. NetworkManager la entrega si
//!   polkit lo permite; si no, la red sale igual, sin contraseña.
//!
//! Son de solo lectura (se editan en Ajustes > Wi-Fi) y nunca pasan al llavero: la interfaz las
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

/// Las redes Wi-Fi guardadas, con su contraseña cuando NetworkManager la da.
pub fn load() -> Result<Vec<Item>, String> {
    let conn = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).map_err(|e| e.to_string())?;
    let call = |object: &str, iface: &str, method: &str, params: Option<&Variant>, reply: &str| {
        conn.call_sync(
            Some(NM),
            object,
            iface,
            method,
            params,
            Some(VariantTy::new(reply).expect("tipo D-Bus válido")),
            gio::DBusCallFlags::NONE,
            TIMEOUT_MS,
            gio::Cancellable::NONE,
        )
    };
    let list = call(SETTINGS_PATH, SETTINGS, "ListConnections", None, "(ao)").map_err(|e| e.to_string())?;
    let paths: Vec<String> = list.child_value(0).iter().filter_map(|p| p.str().map(str::to_string)).collect();
    let mut out = Vec::new();
    for path in paths {
        let Ok(settings) = call(&path, CONNECTION, "GetSettings", None, "(a{sa{sv}})") else { continue };
        let settings = settings.child_value(0);
        let Some(mut item) = item_from_settings(&settings) else { continue };
        let needs_secret = item
            .wifi
            .as_ref()
            .is_some_and(|w| matches!(w.security, WifiSecurity::Wep | WifiSecurity::WpaPersonal | WifiSecurity::Wpa3Personal));
        if needs_secret {
            match call(&path, CONNECTION, "GetSecrets", Some(&(SECURITY,).into()), "(a{sa{sv}})") {
                Ok(secrets) => item.password = password_from_secrets(&secrets.child_value(0)).unwrap_or_default(),
                Err(e) => tracing::info!("Sin contraseña para la red «{}»: {e}", item.title),
            }
        }
        out.push(item);
    }
    Ok(out)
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
        wifi: Some(WifiInfo { uuid, security: security_of(key_mgmt.as_deref()), hidden }),
        ..Default::default()
    })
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
        WifiSecurity::WpaPersonal | WifiSecurity::Wpa3Personal => "WPA",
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
        id: format!("{ID_PREFIX}{ssid}"),
        kind: ItemKind::WiFi,
        title: ssid.into(),
        password: password.into(),
        created: now - days * 86_400,
        modified: now - days * 86_400,
        wifi: Some(WifiInfo { uuid: ssid.into(), security, hidden }),
        ..Default::default()
    };
    vec![
        make("Casa", "naranja-limon-42", WifiSecurity::Wpa3Personal, false, 1),
        make("Oficina 5G", "Oficina;2024", WifiSecurity::WpaPersonal, false, 6),
        make("Biblioteca", "", WifiSecurity::Open, false, 40),
        make("Universidad", "", WifiSecurity::Enterprise, true, 90),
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
            println!("{} {:?} oculta={} contraseña={}", i.title, info.security, info.hidden, !i.password.is_empty());
        }
    }

    #[test]
    fn key_mgmt_maps_to_security() {
        assert_eq!(security_of(Some("wpa-psk")), WifiSecurity::WpaPersonal);
        assert_eq!(security_of(Some("none")), WifiSecurity::Wep);
        assert_eq!(security_of(Some("owe")), WifiSecurity::Owe);
        assert_eq!(security_of(Some("wpa-eap")), WifiSecurity::Enterprise);
    }
}

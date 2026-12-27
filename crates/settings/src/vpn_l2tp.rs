//! Modal de una VPN «L2TP sobre IPSec» como en macOS Tahoe: la configuración (servidor,
//! cuenta, autenticación del usuario y del equipo, grupo), Opciones, TCP/IP, DNS y Proxies.
//!
//! - La conexión se guarda en NetworkManager (plugin `NetworkManager-l2tp`) por D-Bus, con los
//!   secretos (contraseña y secreto compartido) en `vpn.secrets`, nunca en la línea de órdenes.
//! - Lo que NetworkManager no guarda (desconectarse al cerrar la sesión o al cambiar de cuenta y
//!   los proxies) va a `malus_de_common::vpn_prefs`; la barra superior aplica los proxies
//!   mientras la VPN está conectada y `malus-de-ctl vpn session-end` la desconecta al salir.

use malus_de_ui::{badge, button, list, surface};
use malus_de_ui::select::{Select, SelectAction};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Entry, Label, Orientation};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::switch::MacSwitch as Switch;
use malus_de_common::system_proxy::GnomeProxy;
use malus_de_common::vpn_prefs::{
    clear_vpn_config_secrets, read_vpn_config_secret, read_vpn_proxy_secret, write_vpn_config_secret,
    write_vpn_proxy_secret, VpnConfiguration, VpnPreferences, VpnProfilePrefs,
};
use zbus::zvariant::{OwnedValue, Value};

use crate::vpn_pane::{attach_scrim, run_nmcli, validate_vpn_field, VpnProtocolKind};
use crate::wifi_pane::{details_modal_layout, details_page_box, details_section_header, ipv4_mask_to_prefix, ipv4_prefix_to_mask, is_ip_address, is_search_domain, DetailsEditableList, WifiProxyPage, WIFI_BADGE_SQUIRCLE_RADIUS, WIFI_DETAILS_WIDTH, WIFI_CARD_SQUIRCLE_RADIUS};

const NM_DEST: &str = "org.freedesktop.NetworkManager";

/// Claves de `vpn.data` que gestiona el modal (el resto del perfil se conserva).
const MANAGED_DATA_KEYS: &[&str] = &[
    "gateway",
    "user",
    "ipsec-enabled",
    "user-auth-type",
    "user-cert",
    "password-flags",
    "machine-auth-type",
    "machine-cert",
    "ipsec-psk-flags",
    "ipsec-group-name",
    "debug",
];

/// Configuración de una VPN L2TP tal como la muestra el modal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct L2tpConfig {
    /// `None` para una VPN nueva.
    pub uuid: Option<String>,
    pub name: String,
    pub gateway: String,
    pub user: String,
    pub user_auth: UserAuth,
    pub password: String,
    pub user_cert: String,
    /// Autenticación del equipo con certificado (si no, con secreto compartido).
    pub machine_tls: bool,
    pub psk: String,
    pub machine_cert: String,
    pub group_name: String,
    pub debug: bool,
    pub send_all_traffic: bool,
    pub ipv4_manual: bool,
    pub ipv4_address: String,
    pub ipv4_prefix: Option<u8>,
    pub ipv4_router: String,
    /// `auto`, `link-local` o `disabled`.
    pub ipv6_method: String,
    pub dns_servers: Vec<String>,
    pub dns_search: Vec<String>,
    /// Otras claves de `vpn.data` del perfil (IKE, ESP, MTU…), que se conservan.
    pub data_extra: BTreeMap<String, String>,
}

impl Default for L2tpConfig {
    fn default() -> Self {
        Self {
            uuid: None,
            name: t("settings_vpn.default_shown_name").to_string(),
            gateway: String::new(),
            user: String::new(),
            user_auth: UserAuth::Password,
            password: String::new(),
            user_cert: String::new(),
            machine_tls: false,
            psk: String::new(),
            machine_cert: String::new(),
            group_name: String::new(),
            debug: false,
            send_all_traffic: false,
            ipv4_manual: false,
            ipv4_address: String::new(),
            ipv4_prefix: None,
            ipv4_router: String::new(),
            ipv6_method: "auto".to_string(),
            dns_servers: Vec::new(),
            dns_search: Vec::new(),
            data_extra: BTreeMap::new(),
        }
    }
}

/// «Autenticación del usuario» de macOS. En NetworkManager-l2tp sólo hay contraseña y
/// certificado: RSA SecurID, Kerberos y CryptoCard se guardan como contraseña que se pide en
/// cada conexión (`password-flags = 2`, el código de un solo uso o la clave del momento).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum UserAuth {
    #[default]
    Password,
    SecurId,
    Certificate,
    Kerberos,
    CryptoCard,
}

impl UserAuth {
    pub const ALL: [UserAuth; 5] =
        [Self::Password, Self::SecurId, Self::Certificate, Self::Kerberos, Self::CryptoCard];

    pub fn id(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::SecurId => "securid",
            Self::Certificate => "certificate",
            Self::Kerberos => "kerberos",
            Self::CryptoCard => "cryptocard",
        }
    }

    pub fn from_id(id: &str) -> Self {
        Self::ALL.into_iter().find(|a| a.id() == id).unwrap_or_default()
    }

    fn label(self) -> &'static str {
        match self {
            Self::Password => t("settings_vpn.auth_password"),
            Self::SecurId => t("settings_vpn.auth_securid"),
            Self::Certificate => t("settings_vpn.auth_certificate"),
            Self::Kerberos => t("settings_vpn.auth_kerberos"),
            Self::CryptoCard => t("settings_vpn.auth_cryptocard"),
        }
    }

    fn index(self) -> u32 {
        Self::ALL.iter().position(|a| *a == self).unwrap_or(0) as u32
    }

    /// Se pide la credencial al conectar (no se guarda).
    pub fn asks_each_time(self) -> bool {
        matches!(self, Self::SecurId | Self::Kerberos | Self::CryptoCard)
    }
}

/// Direcciones de la VPN mientras está conectada (sólo para mostrar).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct VpnActiveIp {
    pub ipv4_address: String,
    pub ipv4_prefix: Option<u8>,
    pub ipv4_router: String,
    pub ipv6_address: String,
    pub ipv6_prefix: Option<u8>,
    pub ipv6_router: String,
}

// ---------- Lectura de NetworkManager ----------

/// Quita los escapes de `nmcli -g`/`-t` (`\:` y `\\`).
pub(crate) fn nmcli_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `vpn.data`/`vpn.secrets` de `nmcli -g`: `clave = valor, clave2 = valor2` (con `\,` escapado).
pub(crate) fn parse_nm_vpn_kv(raw: &str) -> BTreeMap<String, String> {
    let mut items: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut chars = raw.trim().chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            ',' => items.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    items.push(cur);
    items
        .into_iter()
        .filter_map(|item| {
            let (k, v) = item.split_once('=')?;
            let k = k.trim();
            (!k.is_empty()).then(|| (k.to_string(), v.trim().to_string()))
        })
        .collect()
}

fn split_cidr(s: &str) -> (String, Option<u8>) {
    match s.trim().split_once('/') {
        Some((a, p)) => (a.trim().to_string(), p.trim().parse().ok()),
        None => (s.trim().to_string(), None),
    }
}

pub(crate) fn split_list(s: &str) -> Vec<String> {
    s.split(',').map(str::trim).filter(|v| !v.is_empty()).map(String::from).collect()
}

/// Construye la configuración a partir de `nmcli -g` (campos en el orden de `READ_FIELDS`) y de
/// `nmcli -s -g vpn.secrets`.
const READ_FIELDS: &str = "connection.id,vpn.data,ipv4.method,ipv4.addresses,ipv4.gateway,\
ipv4.never-default,ipv4.dns,ipv4.dns-search,ipv6.method,ipv6.dns";

pub(crate) fn parse_l2tp_config(uuid: &str, fields_raw: &str, secrets_raw: &str) -> L2tpConfig {
    let lines: Vec<String> = fields_raw.lines().map(str::to_string).collect();
    let field = |i: usize| lines.get(i).map(String::as_str).unwrap_or("");
    let mut data = parse_nm_vpn_kv(field(1));
    let secrets = parse_nm_vpn_kv(secrets_raw);
    let mut take = |k: &str| data.remove(k).unwrap_or_default();

    let gateway = take("gateway");
    let user = take("user");
    let user_auth = if take("user-auth-type") == "tls" {
        UserAuth::Certificate
    } else if take("password-flags") == "2" {
        UserAuth::SecurId
    } else {
        UserAuth::Password
    };
    let user_cert = take("user-cert");
    let machine_tls = take("machine-auth-type") == "tls";
    let machine_cert = take("machine-cert");
    let group_name = take("ipsec-group-name");
    let debug = take("debug") == "yes";
    for k in MANAGED_DATA_KEYS {
        data.remove(*k);
    }

    let (ipv4_address, ipv4_prefix) =
        split_cidr(split_list(&nmcli_unescape(field(3))).first().map(String::as_str).unwrap_or(""));
    let mut dns_servers = split_list(&nmcli_unescape(field(6)));
    dns_servers.extend(split_list(&nmcli_unescape(field(9))));
    let ipv6_method = match field(8).trim() {
        m @ ("link-local" | "disabled") => m.to_string(),
        "ignore" => "disabled".to_string(),
        _ => "auto".to_string(),
    };
    L2tpConfig {
        uuid: Some(uuid.to_string()),
        name: nmcli_unescape(field(0)),
        gateway,
        user,
        user_auth,
        password: secrets.get("password").cloned().unwrap_or_default(),
        user_cert,
        machine_tls,
        psk: secrets.get("ipsec-psk").cloned().unwrap_or_default(),
        machine_cert,
        group_name,
        debug,
        send_all_traffic: field(5).trim() != "yes",
        ipv4_manual: field(2).trim() == "manual",
        ipv4_address,
        ipv4_prefix,
        ipv4_router: nmcli_unescape(field(4)).trim().to_string(),
        ipv6_method,
        dns_servers,
        dns_search: split_list(&nmcli_unescape(field(7))),
        data_extra: data,
    }
}

fn read_l2tp_config(uuid: &str) -> Result<L2tpConfig, String> {
    let fields = run_nmcli(&["-g", READ_FIELDS, "connection", "show", "uuid", uuid])?;
    let secrets =
        run_nmcli(&["-s", "-g", "vpn.secrets", "connection", "show", "uuid", uuid]).unwrap_or_default();
    Ok(parse_l2tp_config(uuid, &fields, &secrets))
}

/// `nmcli -t -f IP4.ADDRESS,IP4.GATEWAY,IP6.ADDRESS,IP6.GATEWAY connection show uuid …`.
pub(crate) fn parse_vpn_active_ip(raw: &str) -> VpnActiveIp {
    let mut ip = VpnActiveIp::default();
    for line in raw.lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = nmcli_unescape(value).trim().to_string();
        if value.is_empty() {
            continue;
        }
        let key = key.split('[').next().unwrap_or(key);
        match key {
            "IP4.ADDRESS" if ip.ipv4_address.is_empty() => {
                (ip.ipv4_address, ip.ipv4_prefix) = split_cidr(&value);
            }
            "IP4.GATEWAY" => ip.ipv4_router = value,
            "IP6.ADDRESS" if ip.ipv6_address.is_empty() => {
                (ip.ipv6_address, ip.ipv6_prefix) = split_cidr(&value);
            }
            "IP6.GATEWAY" => ip.ipv6_router = value,
            _ => {}
        }
    }
    ip
}

fn read_vpn_active_ip(uuid: &str) -> VpnActiveIp {
    run_nmcli(&[
        "-t",
        "-f",
        "IP4.ADDRESS,IP4.GATEWAY,IP6.ADDRESS,IP6.GATEWAY",
        "connection",
        "show",
        "uuid",
        uuid,
    ])
    .map(|raw| parse_vpn_active_ip(&raw))
    .unwrap_or_default()
}

// ---------- Escritura en NetworkManager ----------

pub(crate) fn ov<'a>(v: impl Into<Value<'a>>) -> Result<OwnedValue, String> {
    OwnedValue::try_from(v.into()).map_err(|e| e.to_string())
}

pub(crate) type NmSettings = HashMap<String, HashMap<String, OwnedValue>>;

/// `vpn.data` y `vpn.secrets` del perfil.
pub(crate) fn l2tp_vpn_maps(cfg: &L2tpConfig) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut data: HashMap<String, String> =
        cfg.data_extra.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut secrets = HashMap::new();
    let mut put = |k: &str, v: &str| {
        data.insert(k.to_string(), v.to_string());
    };
    put("gateway", cfg.gateway.trim());
    put("ipsec-enabled", "yes");
    if !cfg.user.trim().is_empty() {
        put("user", cfg.user.trim());
    }
    match cfg.user_auth {
        UserAuth::Certificate => {
            put("user-auth-type", "tls");
            put("user-cert", &cfg.user_cert);
        }
        auth if auth.asks_each_time() => {
            put("user-auth-type", "password");
            put("password-flags", "2");
        }
        _ => {
            put("user-auth-type", "password");
            put("password-flags", "0");
            if !cfg.password.is_empty() {
                secrets.insert("password".to_string(), cfg.password.clone());
            }
        }
    }
    if cfg.machine_tls {
        put("machine-auth-type", "tls");
        put("machine-cert", &cfg.machine_cert);
    } else {
        put("machine-auth-type", "psk");
        put("ipsec-psk-flags", "0");
        if !cfg.psk.is_empty() {
            secrets.insert("ipsec-psk".to_string(), cfg.psk.clone());
        }
    }
    if !cfg.group_name.trim().is_empty() {
        put("ipsec-group-name", cfg.group_name.trim());
    }
    if cfg.debug {
        put("debug", "yes");
    }
    (data, secrets)
}

fn validate_l2tp(cfg: &L2tpConfig) -> Result<(), String> {
    validate_vpn_field(t("settings_vpn.validate_name"), &cfg.name, true)?;
    validate_vpn_field(t("settings_vpn.validate_server"), &cfg.gateway, false)?;
    validate_vpn_field(t("settings_vpn.validate_user"), &cfg.user, false)?;
    validate_vpn_field(t("settings_vpn.validate_password"), &cfg.password, true)?;
    validate_vpn_field(t("settings_vpn.validate_psk"), &cfg.psk, true)?;
    validate_vpn_field(t("settings_vpn.field_group_name"), &cfg.group_name, false)?;
    validate_vpn_field(t("settings_vpn.field_certificate"), &cfg.user_cert, false)?;
    validate_vpn_field(t("settings_vpn.field_certificate"), &cfg.machine_cert, false)?;
    if cfg.name.trim().is_empty() || cfg.gateway.trim().is_empty() {
        return Err(t("settings_vpn.err_name_server_required").to_string());
    }
    if cfg.ipv4_manual
        && (cfg.ipv4_address.parse::<std::net::Ipv4Addr>().is_err() || cfg.ipv4_prefix.is_none())
    {
        return Err(t("settings_vpn.err_invalid_ipv4").to_string());
    }
    Ok(())
}

/// Escribe en `settings` las secciones que gestiona el modal (y conserva el resto).
fn apply_l2tp_settings(settings: &mut NmSettings, cfg: &L2tpConfig, uuid: &str, is_new: bool) -> Result<(), String> {
    let conn = settings.entry("connection".to_string()).or_default();
    conn.insert("id".into(), ov(cfg.name.trim())?);
    if is_new {
        conn.insert("type".into(), ov("vpn")?);
        conn.insert("uuid".into(), ov(uuid)?);
        conn.insert("autoconnect".into(), ov(false)?);
    }

    let (data, secrets) = l2tp_vpn_maps(cfg);
    let vpn = settings.entry("vpn".to_string()).or_default();
    vpn.insert("service-type".into(), ov(VpnProtocolKind::L2tpIpsec.nm_vpn_service_type())?);
    vpn.insert("data".into(), ov(data)?);
    // Siempre se envían: `Update` sustituye el perfil entero, secretos incluidos.
    vpn.insert("secrets".into(), ov(secrets)?);

    let (dns4, dns6) = split_dns(&cfg.dns_servers);

    let ipv4 = settings.entry("ipv4".to_string()).or_default();
    for k in [
        "method", "addresses", "address-data", "gateway", "dns", "dns-data", "dns-search",
        "never-default",
    ] {
        ipv4.remove(k);
    }
    ipv4.insert("never-default".into(), ov(!cfg.send_all_traffic)?);
    if cfg.ipv4_manual {
        ipv4.insert("method".into(), ov("manual")?);
        let mut addr: HashMap<String, Value> = HashMap::new();
        addr.insert("address".into(), Value::from(cfg.ipv4_address.trim().to_string()));
        addr.insert("prefix".into(), Value::from(u32::from(cfg.ipv4_prefix.unwrap_or(32))));
        ipv4.insert("address-data".into(), ov(vec![addr])?);
        if !cfg.ipv4_router.trim().is_empty() {
            ipv4.insert("gateway".into(), ov(cfg.ipv4_router.trim())?);
        }
    } else {
        ipv4.insert("method".into(), ov("auto")?);
    }
    ipv4.insert("dns".into(), ov(dns4)?);
    ipv4.insert("dns-search".into(), ov(cfg.dns_search.clone())?);

    let ipv6 = settings.entry("ipv6".to_string()).or_default();
    for k in ["method", "addresses", "address-data", "gateway", "dns", "dns-data", "never-default"] {
        ipv6.remove(k);
    }
    ipv6.insert("method".into(), ov(cfg.ipv6_method.as_str())?);
    ipv6.insert("never-default".into(), ov(!cfg.send_all_traffic)?);
    ipv6.insert("dns".into(), ov(dns6)?);
    Ok(())
}

pub(crate) fn new_uuid() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            format!(
                "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
                (n >> 96) as u32,
                (n >> 80) as u16,
                (n >> 68) as u16 & 0xfff,
                (n >> 56) as u16 & 0xfff,
                n as u64 & 0xffff_ffff_ffff
            )
        })
}

/// Servidores DNS como los quiere NetworkManager: `ipv4.dns` (`au`) e `ipv6.dns` (`aay`).
pub(crate) fn split_dns(servers: &[String]) -> (Vec<u32>, Vec<Vec<u8>>) {
    let (mut v4, mut v6) = (Vec::new(), Vec::new());
    for ip in servers.iter().filter_map(|s| s.trim().parse::<std::net::IpAddr>().ok()) {
        match ip {
            std::net::IpAddr::V4(a) => v4.push(u32::from_ne_bytes(a.octets())),
            std::net::IpAddr::V6(a) => v6.push(a.octets().to_vec()),
        }
    }
    (v4, v6)
}

fn save_l2tp_config(cfg: &L2tpConfig) -> Result<String, String> {
    validate_l2tp(cfg)?;
    save_nm_connection(cfg.uuid.as_deref(), |settings, uuid, is_new| {
        apply_l2tp_settings(settings, cfg, uuid, is_new)
    })
}

/// Crea (`uuid == None`) o actualiza un perfil de NetworkManager por D-Bus: `apply` escribe en
/// los ajustes las secciones que gestiona el modal (en uno existente conserva el resto).
/// Devuelve el UUID.
pub(crate) fn save_nm_connection(
    uuid: Option<&str>,
    apply: impl Fn(&mut NmSettings, &str, bool) -> Result<(), String>,
) -> Result<String, String> {
    let conn = zbus::blocking::Connection::system()
        .map_err(|e| tf("settings_vpn.err_dbus_connect", &[("err", &e.to_string())]))?;
    let nm_err = |e: zbus::Error| tf("settings_vpn.err_nm_rejected", &[("err", &e.to_string())]);
    match uuid {
        None => {
            let uuid = new_uuid();
            let mut settings = NmSettings::new();
            apply(&mut settings, &uuid, true)?;
            conn.call_method(
                Some(NM_DEST),
                "/org/freedesktop/NetworkManager/Settings",
                Some("org.freedesktop.NetworkManager.Settings"),
                "AddConnection",
                &(settings,),
            )
            .map_err(nm_err)?;
            Ok(uuid)
        }
        Some(uuid) => {
            let path: zbus::zvariant::OwnedObjectPath = conn
                .call_method(
                    Some(NM_DEST),
                    "/org/freedesktop/NetworkManager/Settings",
                    Some("org.freedesktop.NetworkManager.Settings"),
                    "GetConnectionByUuid",
                    &(uuid,),
                )
                .and_then(|r| r.body().deserialize())
                .map_err(nm_err)?;
            let mut settings: NmSettings = conn
                .call_method(
                    Some(NM_DEST),
                    path.as_str(),
                    Some("org.freedesktop.NetworkManager.Settings.Connection"),
                    "GetSettings",
                    &(),
                )
                .and_then(|r| r.body().deserialize())
                .map_err(nm_err)?;
            apply(&mut settings, uuid, false)?;
            conn.call_method(
                Some(NM_DEST),
                path.as_str(),
                Some("org.freedesktop.NetworkManager.Settings.Connection"),
                "Update",
                &(settings,),
            )
            .map_err(nm_err)?;
            Ok(uuid.to_string())
        }
    }
}

// ---------- Interfaz ----------

/// Fila «título — campo» alineado a la derecha, como en el modal de macOS.
pub(crate) fn field_row(title: &str, placeholder: &str, text: &str, secret: bool) -> (GtkBox, Entry) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(16)
        .css_classes(["mui-row"])
        .build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["mui-row-title"])
            .xalign(0.0)
            .build(),
    );
    let entry = Entry::builder()
        .text(text)
        .placeholder_text(placeholder)
        .xalign(1.0)
        .hexpand(true)
        .visibility(!secret)
        .css_classes(["malus-field-quiet", "wifi-details-entry", "wifi-details-entry-strong"])
        .build();
    if secret {
        entry.set_input_purpose(gtk4::InputPurpose::Password);
    }
    entry.connect_changed(|e| e.remove_css_class("error"));
    row.append(&entry);
    (row, entry)
}

/// Carpeta de certificados de Malus DE (el «llavero» de certificados del modal).
pub(crate) fn certificate_store_dir() -> std::path::PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share")
        });
    data.join("malus-de/certificates")
}

const CERT_EXTENSIONS: &[&str] = &["p12", "pfx", "pem", "crt", "cer", "der"];

/// Certificados disponibles: los de la carpeta de Malus DE y los de `~/.cert` y `~/.certs`.
pub(crate) fn find_certificates() -> Vec<String> {
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let mut found = Vec::new();
    for dir in [certificate_store_dir(), home.join(".cert"), home.join(".certs")] {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<String> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| CERT_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
            })
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        files.sort();
        found.extend(files);
    }
    found
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

/// Fila «Certificado — N seleccionados — Seleccionar…». Sin certificados disponibles avisa
/// como macOS («No se encontró ningún certificado»). Devuelve la fila y cómo refrescarla
/// cuando `path` cambia desde fuera.
pub(crate) fn certificate_row(
    parent: &ApplicationWindow,
    path: &Rc<RefCell<String>>,
    on_change: Rc<dyn Fn()>,
) -> (GtkBox, Rc<dyn Fn()>) {
    let count = Label::builder()
        .css_classes(["mui-row-subtitle", "vpn-cert-count"])
        .xalign(1.0)
        .hexpand(true)
        .build();
    let (btn_wrap, btn) = button::pill(t("settings_vpn.choose_certificate"), surface::Pill::Soft);
    btn_wrap.set_valign(Align::Center);
    let controls = GtkBox::builder().orientation(Orientation::Horizontal).spacing(10).build();
    controls.append(&count);
    controls.append(&btn_wrap);

    let refresh: Rc<dyn Fn()> = {
        let (count, path) = (count.clone(), path.clone());
        Rc::new(move || {
            let p = path.borrow();
            if p.is_empty() {
                count.set_label(t("settings_vpn.certs_selected_none"));
                count.set_tooltip_text(None);
            } else {
                count.set_label(t("settings_vpn.certs_selected_one"));
                count.set_tooltip_text(Some(&file_name(&p)));
            }
        })
    };
    refresh();

    let (parent, path_c, refresh_c) = (parent.clone(), path.clone(), refresh.clone());
    btn.connect_clicked(move |_| {
        let mut certs = find_certificates();
        let current = path_c.borrow().clone();
        if !current.is_empty() && !certs.contains(&current) && std::path::Path::new(&current).exists() {
            certs.insert(0, current.clone());
        }
        if certs.is_empty() {
            crate::mac_dialogs::show_mac_alert(
                &parent,
                t("settings_vpn.no_certificate_title"),
                &tf(
                    "settings_vpn.no_certificate_body",
                    &[("dir", &certificate_store_dir().to_string_lossy())],
                ),
            );
            return;
        }
        let (path_c, refresh_c, on_change) = (path_c.clone(), refresh_c.clone(), on_change.clone());
        show_certificate_picker(&parent, certs, &current, move |picked| {
            *path_c.borrow_mut() = picked;
            refresh_c();
            on_change();
        });
    });
    (list::row(t("settings_vpn.field_certificate"), None, controls.upcast_ref::<gtk4::Widget>()), refresh)
}

/// Lista de certificados para elegir uno, con «Cancelar» / «OK».
fn show_certificate_picker(
    parent: &ApplicationWindow,
    certs: Vec<String>,
    current: &str,
    on_pick: impl Fn(String) + 'static,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(t("settings_vpn.choose_certificate"))
        .default_width(480)
        .build();
    attach_scrim(&dialog, parent);
    let selected: Rc<RefCell<String>> = Rc::new(RefCell::new(current.to_string()));

    let page = details_page_box();
    page.append(&details_section_header(t("settings_vpn.certificate_picker_prompt"), None));
    let checks: Rc<RefCell<Vec<(String, Label)>>> = Rc::new(RefCell::new(Vec::new()));
    let (ok_wrap, ok_btn) = button::pill(t("settings_wifi.ok_short"), surface::Pill::Accent);
    let mut rows = Vec::new();
    for cert in &certs {
        let row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .css_classes(["mui-row"])
            .build();
        let check = Label::builder()
            .label(if cert == current { "✓" } else { "" })
            .width_request(14)
            .build();
        let texts = GtkBox::builder().orientation(Orientation::Vertical).hexpand(true).build();
        texts.append(
            &Label::builder()
                .label(file_name(cert))
                .css_classes(["mui-row-title"])
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                .build(),
        );
        texts.append(
            &Label::builder()
                .label(
                    std::path::Path::new(cert)
                        .parent()
                        .map(|d| d.to_string_lossy().to_string())
                        .unwrap_or_default(),
                )
                .css_classes(["mui-row-subtitle"])
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                .build(),
        );
        row.append(&check);
        row.append(&texts);
        checks.borrow_mut().push((cert.clone(), check));
        let click = gtk4::GestureClick::new();
        let (cert_c, sel, checks_c, ok_b, ok_w) =
            (cert.clone(), selected.clone(), checks.clone(), ok_btn.clone(), ok_wrap.clone());
        click.connect_released(move |_, _, _, _| {
            *sel.borrow_mut() = cert_c.clone();
            for (c, l) in checks_c.borrow().iter() {
                l.set_label(if *c == cert_c { "✓" } else { "" });
            }
            ok_b.set_sensitive(true);
            ok_w.set_sensitive(true);
        });
        row.add_controller(click);
        rows.push(row);
    }
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &rows));

    let vbox = GtkBox::builder().orientation(Orientation::Vertical).build();
    vbox.append(&page);
    vbox.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .css_classes(["wifi-details-footer"])
        .build();
    footer.append(&GtkBox::builder().hexpand(true).build());
    let (cancel_wrap, cancel_btn) = button::pill(t("common.cancel"), surface::Pill::Soft);
    cancel_wrap.set_width_request(78);
    ok_wrap.set_width_request(78);
    footer.append(&cancel_wrap);
    footer.append(&ok_wrap);
    vbox.append(&footer);
    let ready = !current.is_empty();
    ok_btn.set_sensitive(ready);
    ok_wrap.set_sensitive(ready);

    let d = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d));
    let d = dialog.clone();
    ok_btn.connect_clicked(move |_| {
        crate::close_attached_modal(&d);
        on_pick(selected.borrow().clone());
    });
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn switch(on: bool) -> Switch {
    Switch::builder().active(on).css_classes(["macos-switch"]).build()
}

/// Abre el modal de una VPN L2TP existente (lee el perfil antes de mostrarlo).
pub(crate) fn open_l2tp_dialog(
    parent: &ApplicationWindow,
    uuid: &str,
    installed_plugins: &BTreeSet<String>,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    type Loaded = (L2tpConfig, VpnActiveIp, Vec<ConfigSet>, usize);
    let (tx, rx) = async_channel::bounded::<Result<Loaded, String>>(1);
    let uuid_r = uuid.to_string();
    std::thread::spawn(move || {
        let res = read_l2tp_config(&uuid_r).map(|cfg| {
            let (sets, active) = load_config_sets(&uuid_r);
            (cfg, read_vpn_active_ip(&uuid_r), sets, active)
        });
        let _ = tx.send_blocking(res);
    });
    let (parent, plugins, banner, reload) =
        (parent.clone(), installed_plugins.clone(), banner.clone(), trigger_reload.clone());
    glib::spawn_future_local(async move {
        match rx.recv().await {
            Ok(Ok((cfg, ip, sets, active))) => {
                show_l2tp_dialog(&parent, cfg, ip, sets, active, &plugins, &banner, &reload)
            }
            Ok(Err(err)) => {
                banner.set_label(&tf("settings_vpn.load_failed", &[("err", &err)]));
                banner.set_visible(true);
            }
            Err(_) => {}
        }
    });
}

/// Una configuración del selector «Configuración» con sus secretos.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ConfigSet {
    pub conf: VpnConfiguration,
    pub password: String,
    pub psk: String,
}

/// Configuraciones guardadas de la VPN `uuid` (con los secretos de las inactivas, del
/// llavero) y la activa. Vacío si sólo tiene la predeterminada.
fn load_config_sets(uuid: &str) -> (Vec<ConfigSet>, usize) {
    let prefs = VpnPreferences::load().profiles.get(uuid).cloned().unwrap_or_default();
    let active = prefs.active_configuration.min(prefs.configurations.len().saturating_sub(1));
    let sets = prefs
        .configurations
        .into_iter()
        .enumerate()
        .map(|(i, conf)| {
            let secret = |kind| {
                (i != active)
                    .then(|| read_vpn_config_secret(uuid, i, kind))
                    .flatten()
                    .unwrap_or_default()
            };
            ConfigSet { password: secret("password"), psk: secret("psk"), conf }
        })
        .collect();
    (sets, active)
}

/// La configuración activa tal como está en NetworkManager (`stored` conserva el nombre y el
/// tipo de autenticación que NetworkManager no distingue: SecurID, Kerberos o CryptoCard).
fn config_set_from_nm(cfg: &L2tpConfig, stored: Option<&ConfigSet>) -> ConfigSet {
    let stored_auth = stored.map(|s| UserAuth::from_id(&s.conf.user_auth));
    let user_auth = match stored_auth {
        Some(a) if a.asks_each_time() && cfg.user_auth.asks_each_time() => a,
        _ => cfg.user_auth,
    };
    ConfigSet {
        conf: VpnConfiguration {
            name: stored.map(|s| s.conf.name.clone()).unwrap_or_default(),
            gateway: cfg.gateway.clone(),
            user: cfg.user.clone(),
            user_auth: user_auth.id().to_string(),
            user_cert: cfg.user_cert.clone(),
            machine_auth: if cfg.machine_tls { "certificate" } else { "psk" }.to_string(),
            machine_cert: cfg.machine_cert.clone(),
            group_name: cfg.group_name.clone(),
        },
        password: cfg.password.clone(),
        psk: cfg.psk.clone(),
    }
}

fn config_display_name(index: usize, set: &ConfigSet) -> String {
    if index == 0 || set.conf.name.is_empty() {
        t("settings_vpn.config_default").to_string()
    } else {
        set.conf.name.clone()
    }
}

/// Modal de una VPN L2TP: nueva (`cfg.uuid == None`, botón «Crear») o existente («OK»).
/// `sets`/`active`: configuraciones guardadas (vacío: sólo la predeterminada).
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_l2tp_dialog(
    parent: &ApplicationWindow,
    cfg: L2tpConfig,
    active_ip: VpnActiveIp,
    sets: Vec<ConfigSet>,
    active: usize,
    installed_plugins: &BTreeSet<String>,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let is_new = cfg.uuid.is_none();
    let prefs_all = VpnPreferences::load();
    let prefs = cfg
        .uuid
        .as_ref()
        .and_then(|u| prefs_all.profiles.get(u).cloned())
        .unwrap_or_default();

    let kind = VpnProtocolKind::L2tpIpsec;
    let dialog = vpn_modal_window(parent, kind);
    let stack = vpn_modal_stack();
    let nav_items = vpn_nav_items(
        kind,
        &[
            ("settings_vpn.l2tp_tab_options", "options"),
            ("settings_wifi.details_tab_tcp_ip", "tcpip"),
            ("settings_wifi.details_tab_dns", "dns"),
            ("settings_wifi.details_tab_proxies", "proxies"),
        ],
    );
    let (ok_wrap, ok_btn, update_ok, refresh_ok) = vpn_ok_button(is_new);

    // ---------- Página principal ----------
    let page = details_page_box();
    let plugin_installed = append_plugin_warning(&page, kind, installed_plugins);
    let required = t("settings_vpn.placeholder_required");
    let (name_row, name_entry) = field_row(t("settings_vpn.field_shown_name"), "", &cfg.name, false);
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[name_row]));

    // Configuraciones: la activa sale de NetworkManager; las demás, de las preferencias.
    let mut sets = sets;
    let active = if sets.is_empty() { 0 } else { active.min(sets.len() - 1) };
    let current_set = config_set_from_nm(&cfg, sets.get(active));
    if sets.is_empty() {
        sets.push(current_set.clone());
    } else {
        sets[active] = current_set.clone();
    }
    let sets = Rc::new(RefCell::new(sets));
    let cur = Rc::new(std::cell::Cell::new(active));

    let config_names: Vec<String> =
        sets.borrow().iter().enumerate().map(|(i, s)| config_display_name(i, s)).collect();
    let config_names_ref: Vec<&str> = config_names.iter().map(String::as_str).collect();
    let config_sel = Select::new(&config_names_ref, active as u32);
    let (server_row, server_entry) =
        field_row(t("settings_vpn.field_server_address"), required, &current_set.conf.gateway, false);
    let (account_row, account_entry) =
        field_row(t("settings_vpn.field_account_name"), required, &current_set.conf.user, false);
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[
        list::row(t("settings_vpn.field_configuration"), None, config_sel.widget().upcast_ref::<gtk4::Widget>()),
        server_row,
        account_row,
    ]));

    let auth_labels: Vec<&str> = UserAuth::ALL.iter().map(|a| a.label()).collect();
    let user_auth =
        Select::new(&auth_labels, UserAuth::from_id(&current_set.conf.user_auth).index());
    let (password_row, password_entry) =
        field_row(t("settings_vpn.auth_password"), "", &current_set.password, true);
    let user_cert = Rc::new(RefCell::new(current_set.conf.user_cert.clone()));
    let (user_cert_row, refresh_user_cert) = certificate_row(parent, &user_cert, refresh_ok.clone());
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[
        list::row(
            t("settings_vpn.field_user_authentication"),
            None,
            user_auth.widget().upcast_ref::<gtk4::Widget>(),
        ),
        password_row.clone(),
        user_cert_row.clone(),
    ]));

    let machine_auth = Select::new(
        &[t("settings_vpn.auth_shared_secret"), t("settings_vpn.auth_certificate")],
        u32::from(current_set.conf.machine_auth == "certificate"),
    );
    let (psk_row, psk_entry) =
        field_row(t("settings_vpn.auth_shared_secret"), required, &current_set.psk, true);
    let machine_cert = Rc::new(RefCell::new(current_set.conf.machine_cert.clone()));
    let (machine_cert_row, refresh_machine_cert) =
        certificate_row(parent, &machine_cert, refresh_ok.clone());
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[
        list::row(
            t("settings_vpn.field_machine_authentication"),
            None,
            machine_auth.widget().upcast_ref::<gtk4::Widget>(),
        ),
        psk_row.clone(),
        machine_cert_row.clone(),
    ]));

    let (group_row, group_entry) = field_row(
        t("settings_vpn.field_group_name"),
        t("settings_vpn.placeholder_optional"),
        &current_set.conf.group_name,
        false,
    );
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[group_row]));
    stack.add_named(&page, Some("vpn"));

    let sync_auth_rows = {
        let (ua, ma) = (user_auth.clone(), machine_auth.clone());
        let rows = (password_row, user_cert_row, psk_row, machine_cert_row);
        move || {
            let auth = UserAuth::ALL[ua.selected() as usize];
            rows.0.set_visible(auth == UserAuth::Password);
            rows.1.set_visible(auth == UserAuth::Certificate);
            rows.2.set_visible(ma.selected() == 0);
            rows.3.set_visible(ma.selected() == 1);
        }
    };
    sync_auth_rows();
    let sync_auth_rows = Rc::new(sync_auth_rows);
    for sel in [&user_auth, &machine_auth] {
        let (s, r) = (sync_auth_rows.clone(), refresh_ok.clone());
        sel.connect_changed(move |_| {
            s();
            r();
        });
    }

    // Leer y escribir los campos de la configuración en pantalla.
    let capture: Rc<dyn Fn() -> ConfigSet> = {
        let (sets, cur) = (sets.clone(), cur.clone());
        let (srv, acc, ua, pw, uc, ma, psk, mc, grp) = (
            server_entry.clone(),
            account_entry.clone(),
            user_auth.clone(),
            password_entry.clone(),
            user_cert.clone(),
            machine_auth.clone(),
            psk_entry.clone(),
            machine_cert.clone(),
            group_entry.clone(),
        );
        Rc::new(move || ConfigSet {
            conf: VpnConfiguration {
                name: sets.borrow().get(cur.get()).map(|s| s.conf.name.clone()).unwrap_or_default(),
                gateway: srv.text().trim().to_string(),
                user: acc.text().trim().to_string(),
                user_auth: UserAuth::ALL[ua.selected() as usize].id().to_string(),
                user_cert: uc.borrow().clone(),
                machine_auth: if ma.selected() == 1 { "certificate" } else { "psk" }.to_string(),
                machine_cert: mc.borrow().clone(),
                group_name: grp.text().trim().to_string(),
            },
            password: pw.text().to_string(),
            psk: psk.text().to_string(),
        })
    };
    let load_set: Rc<dyn Fn(&ConfigSet)> = {
        let (srv, acc, ua, pw, uc, ma, psk, mc, grp) = (
            server_entry.clone(),
            account_entry.clone(),
            user_auth.clone(),
            password_entry.clone(),
            user_cert.clone(),
            machine_auth.clone(),
            psk_entry.clone(),
            machine_cert.clone(),
            group_entry.clone(),
        );
        let (ruc, rmc, sync, r) =
            (refresh_user_cert, refresh_machine_cert, sync_auth_rows.clone(), refresh_ok.clone());
        Rc::new(move |set: &ConfigSet| {
            srv.set_text(&set.conf.gateway);
            acc.set_text(&set.conf.user);
            ua.set_selected(UserAuth::from_id(&set.conf.user_auth).index());
            pw.set_text(&set.password);
            *uc.borrow_mut() = set.conf.user_cert.clone();
            ma.set_selected(u32::from(set.conf.machine_auth == "certificate"));
            psk.set_text(&set.psk);
            *mc.borrow_mut() = set.conf.machine_cert.clone();
            grp.set_text(&set.conf.group_name);
            ruc();
            rmc();
            sync();
            r();
        })
    };

    // Menú «Configuración»: opciones y «Agregar…», «Renombrar…», «Eliminar…».
    let rebuild_menu: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let rebuild: Rc<dyn Fn()> = {
        let holder = rebuild_menu.clone();
        Rc::new(move || {
            let f = holder.borrow().clone();
            if let Some(f) = f {
                f();
            }
        })
    };
    *rebuild_menu.borrow_mut() = Some({
        let sel_w = Rc::downgrade(&config_sel);
        let (sets, cur, parent, capture, load_set, rebuild) =
            (sets.clone(), cur.clone(), parent.clone(), capture.clone(), load_set.clone(), rebuild.clone());
        Rc::new(move || {
            let Some(sel) = sel_w.upgrade() else { return };
            let names: Vec<String> =
                sets.borrow().iter().enumerate().map(|(i, s)| config_display_name(i, s)).collect();
            let idx = cur.get();
            let current_name = names.get(idx).cloned().unwrap_or_default();
            sel.set_items(names.clone(), idx as u32);
            let is_custom = idx != 0;
            let unique = {
                let names = names.clone();
                move |n: &str, except: Option<usize>| {
                    !n.is_empty()
                        && !names.iter().enumerate().any(|(i, x)| Some(i) != except && x == n)
                }
            };

            let add: Rc<dyn Fn()> = {
                let (sets, cur, parent, capture, load_set, rebuild, unique) = (
                    sets.clone(),
                    cur.clone(),
                    parent.clone(),
                    capture.clone(),
                    load_set.clone(),
                    rebuild.clone(),
                    unique.clone(),
                );
                Rc::new(move || {
                    let (sets, cur, capture, load_set, rebuild) =
                        (sets.clone(), cur.clone(), capture.clone(), load_set.clone(), rebuild.clone());
                    let unique = unique.clone();
                    crate::mac_dialogs::show_name_prompt(
                        &parent,
                        t("settings_vpn.config_add_prompt"),
                        "",
                        move |n| unique(n, None),
                        move |name| {
                            let captured = capture();
                            let new_set = ConfigSet {
                                conf: VpnConfiguration {
                                    name,
                                    user_auth: UserAuth::Password.id().to_string(),
                                    machine_auth: "psk".to_string(),
                                    ..Default::default()
                                },
                                ..Default::default()
                            };
                            {
                                let mut all = sets.borrow_mut();
                                all[cur.get()] = captured;
                                all.push(new_set.clone());
                                cur.set(all.len() - 1);
                            }
                            rebuild();
                            load_set(&new_set);
                        },
                    );
                })
            };
            let rename: Rc<dyn Fn()> = {
                let (sets, cur, parent, rebuild, unique, current_name) = (
                    sets.clone(),
                    cur.clone(),
                    parent.clone(),
                    rebuild.clone(),
                    unique.clone(),
                    current_name.clone(),
                );
                Rc::new(move || {
                    let (sets, cur, rebuild) = (sets.clone(), cur.clone(), rebuild.clone());
                    let unique = unique.clone();
                    let idx = cur.get();
                    crate::mac_dialogs::show_name_prompt(
                        &parent,
                        t("settings_vpn.config_rename_prompt"),
                        &current_name,
                        move |n| unique(n, Some(idx)),
                        move |name| {
                            if let Some(s) = sets.borrow_mut().get_mut(cur.get()) {
                                s.conf.name = name;
                            }
                            rebuild();
                        },
                    );
                })
            };
            let delete: Rc<dyn Fn()> = {
                let (sets, cur, parent, load_set, rebuild, current_name) = (
                    sets.clone(),
                    cur.clone(),
                    parent.clone(),
                    load_set.clone(),
                    rebuild.clone(),
                    current_name.clone(),
                );
                Rc::new(move || {
                    let (sets, cur, load_set, rebuild) =
                        (sets.clone(), cur.clone(), load_set.clone(), rebuild.clone());
                    crate::mac_dialogs::show_mac_confirm(
                        &parent,
                        &tf("settings_vpn.config_delete_title", &[("name", &current_name)]),
                        t("settings_vpn.config_delete_body"),
                        t("settings_vpn.delete_button"),
                        surface::Pill::Accent,
                        move || {
                            let first = {
                                let mut all = sets.borrow_mut();
                                if cur.get() == 0 || cur.get() >= all.len() {
                                    return;
                                }
                                all.remove(cur.get());
                                cur.set(0);
                                all[0].clone()
                            };
                            rebuild();
                            load_set(&first);
                        },
                    );
                })
            };
            sel.set_actions(vec![
                SelectAction {
                    label: t("settings_vpn.config_add").to_string(),
                    enabled: true,
                    on_activate: add,
                },
                SelectAction {
                    label: tf("settings_vpn.config_rename", &[("name", &current_name)]),
                    enabled: is_custom,
                    on_activate: rename,
                },
                SelectAction {
                    label: tf("settings_vpn.config_delete", &[("name", &current_name)]),
                    enabled: is_custom,
                    on_activate: delete,
                },
            ]);
        })
    });
    rebuild();
    {
        let (sets, cur, capture, load_set, rebuild) =
            (sets.clone(), cur.clone(), capture.clone(), load_set.clone(), rebuild.clone());
        config_sel.connect_changed(move |new| {
            let new = new as usize;
            if new == cur.get() {
                return;
            }
            let captured = capture();
            let next = {
                let mut all = sets.borrow_mut();
                all[cur.get()] = captured;
                cur.set(new);
                all.get(new).cloned().unwrap_or_default()
            };
            rebuild();
            load_set(&next);
        });
    }

    // ---------- Opciones ----------
    let options_page = details_page_box();
    let switch_user_sw = switch(prefs.disconnect_on_user_switch);
    let logout_sw = switch(prefs.disconnect_on_logout);
    let all_traffic_sw = switch(cfg.send_all_traffic);
    let debug_sw = switch(cfg.debug);
    options_page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[
        list::row(t("settings_vpn.disconnect_on_user_switch"), None, switch_user_sw.upcast_ref::<gtk4::Widget>()),
        list::row(t("settings_vpn.disconnect_on_logout"), None, logout_sw.upcast_ref::<gtk4::Widget>()),
        list::row(t("settings_vpn.send_all_traffic"), None, all_traffic_sw.upcast_ref::<gtk4::Widget>()),
    ]));
    options_page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[list::row(
        t("settings_vpn.verbose_logging"),
        None,
        debug_sw.upcast_ref::<gtk4::Widget>(),
    )]));
    stack.add_named(&options_page, Some("options"));

    // ---------- TCP/IP ----------
    let tcp_page = details_page_box();
    let ipv4_sel = Select::new(
        &[t("settings_vpn.config_use_ppp"), t("settings_wifi.config_manual")],
        u32::from(cfg.ipv4_manual),
    );
    let (v4_addr, v4_prefix, v4_router) = if cfg.ipv4_manual {
        (cfg.ipv4_address.clone(), cfg.ipv4_prefix, cfg.ipv4_router.clone())
    } else {
        (active_ip.ipv4_address.clone(), active_ip.ipv4_prefix, active_ip.ipv4_router.clone())
    };
    let (ip4_row, ip4_entry) = field_row(t("settings_wifi.field_ipv4_address"), "", &v4_addr, false);
    let (mask_row, mask_entry) = field_row(
        t("settings_wifi.field_subnet_mask"),
        "",
        &v4_prefix.map(ipv4_prefix_to_mask).unwrap_or_default(),
        false,
    );
    let (router4_row, router4_entry) = field_row(t("settings_wifi.field_router"), "", &v4_router, false);
    tcp_page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[
        list::row(t("settings_wifi.configure_ipv4"), None, ipv4_sel.widget().upcast_ref::<gtk4::Widget>()),
        ip4_row,
        mask_row,
        router4_row,
    ]));
    let sync_v4 = {
        let sel = ipv4_sel.clone();
        let entries = [ip4_entry.clone(), mask_entry.clone(), router4_entry.clone()];
        move || {
            let manual = sel.selected() == 1;
            for e in &entries {
                e.set_editable(manual);
                e.set_can_focus(manual);
            }
        }
    };
    sync_v4();
    ipv4_sel.connect_changed(move |_| sync_v4());

    let ipv6_methods = ["auto", "link-local", "disabled"];
    let ipv6_sel = Select::new(
        &[
            t("settings_wifi.config_automatic"),
            t("settings_wifi.config_link_local"),
            t("settings_wifi.config_off"),
        ],
        ipv6_methods.iter().position(|m| *m == cfg.ipv6_method).unwrap_or(0) as u32,
    );
    tcp_page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[
        list::row(t("settings_wifi.configure_ipv6"), None, ipv6_sel.widget().upcast_ref::<gtk4::Widget>()),
        list::value_row(t("settings_wifi.field_ipv6_address"), &active_ip.ipv6_address).0,
        list::value_row(
            t("settings_wifi.field_prefix_length"),
            &active_ip.ipv6_prefix.map(|p| p.to_string()).unwrap_or_default(),
        )
        .0,
        list::value_row(t("settings_wifi.field_router"), &active_ip.ipv6_router).0,
    ]));
    stack.add_named(&tcp_page, Some("tcpip"));

    // ---------- DNS ----------
    let (dns_page, dns_list, search_list) = vpn_dns_page(&cfg.dns_servers, &cfg.dns_search);
    stack.add_named(&dns_page, Some("dns"));

    // ---------- Proxies (se aplican al sistema mientras la VPN está conectada) ----------
    let proxy = vpn_proxy_page(&prefs, cfg.uuid.clone());
    stack.add_named(&proxy.page, Some("proxies"));

    // ---------- Pie ----------
    let footer = vpn_modal_footer(&dialog, cfg.uuid.clone(), &ok_wrap, banner, trigger_reload);

    let (root, nav) = details_modal_layout(&nav_items, &stack, &footer);

    // «Crear» se activa con servidor, cuenta y la credencial del equipo (como en macOS).
    *update_ok.borrow_mut() = Some({
        let (srv, acc, psk, ma, mc, ua, uc, ok_b, ok_w) = (
            server_entry.clone(),
            account_entry.clone(),
            psk_entry.clone(),
            machine_auth.clone(),
            machine_cert.clone(),
            user_auth.clone(),
            user_cert.clone(),
            ok_btn.clone(),
            ok_wrap.clone(),
        );
        let plugin_ok = plugin_installed;
        Rc::new(move || {
            let machine_ok = if ma.selected() == 0 {
                !psk.text().is_empty()
            } else {
                !mc.borrow().is_empty()
            };
            let user_ok = UserAuth::ALL[ua.selected() as usize] != UserAuth::Certificate
                || !uc.borrow().is_empty();
            let ready = plugin_ok
                && !srv.text().trim().is_empty()
                && !acc.text().trim().is_empty()
                && machine_ok
                && user_ok;
            ok_b.set_sensitive(ready);
            ok_w.set_sensitive(ready);
        })
    });
    refresh_ok();
    for e in [&server_entry, &account_entry, &psk_entry] {
        let r = refresh_ok.clone();
        e.connect_changed(move |_| r());
    }

    // ---------- Guardar ----------
    let d_ok = dialog.clone();
    let ban_ok = banner.clone();
    let rel_ok = trigger_reload.clone();
    let base = cfg;
    ok_btn.connect_clicked(move |_| {
        let jump = |i: usize| {
            if let Some((_, b)) = nav.borrow().get(i) {
                b.emit_clicked();
            }
        };
        let manual = ipv4_sel.selected() == 1;
        let prefix = ipv4_mask_to_prefix(mask_entry.text().trim());
        if manual {
            let mut ok = true;
            if ip4_entry.text().trim().parse::<std::net::Ipv4Addr>().is_err() {
                ip4_entry.add_css_class("error");
                ok = false;
            }
            if prefix.is_none() {
                mask_entry.add_css_class("error");
                ok = false;
            }
            let router = router4_entry.text();
            if !router.trim().is_empty() && router.trim().parse::<std::net::Ipv4Addr>().is_err() {
                router4_entry.add_css_class("error");
                ok = false;
            }
            if !ok {
                jump(2);
                return;
            }
        }
        if !proxy.validate() {
            jump(4);
            return;
        }

        let new_cfg = L2tpConfig {
            uuid: base.uuid.clone(),
            name: {
                let n = name_entry.text().trim().to_string();
                if n.is_empty() { t("settings_vpn.default_shown_name").to_string() } else { n }
            },
            gateway: server_entry.text().trim().to_string(),
            user: account_entry.text().trim().to_string(),
            user_auth: UserAuth::ALL[user_auth.selected() as usize],
            password: password_entry.text().to_string(),
            user_cert: user_cert.borrow().clone(),
            machine_tls: machine_auth.selected() == 1,
            psk: psk_entry.text().to_string(),
            machine_cert: machine_cert.borrow().clone(),
            group_name: group_entry.text().trim().to_string(),
            debug: debug_sw.is_active(),
            send_all_traffic: all_traffic_sw.is_active(),
            ipv4_manual: manual,
            ipv4_address: if manual { ip4_entry.text().trim().to_string() } else { String::new() },
            ipv4_prefix: if manual { prefix } else { None },
            ipv4_router: if manual { router4_entry.text().trim().to_string() } else { String::new() },
            ipv6_method: ipv6_methods[ipv6_sel.selected() as usize].to_string(),
            dns_servers: dns_list.values(),
            dns_search: search_list.values(),
            data_extra: base.data_extra.clone(),
        };
        let captured = capture();
        let all_sets = {
            let mut all = sets.borrow_mut();
            all[cur.get()] = captured;
            all.clone()
        };
        let active = cur.get();
        // Sin configuraciones añadidas no hace falta guardarlas.
        let configurations = if all_sets.len() > 1 {
            all_sets.iter().map(|s| s.conf.clone()).collect()
        } else {
            Vec::new()
        };
        let inactive_secrets: Vec<(usize, String, String)> = all_sets
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != active)
            .map(|(i, s)| (i, s.password.clone(), s.psk.clone()))
            .collect();
        let profile_prefs = VpnProfilePrefs {
            disconnect_on_user_switch: switch_user_sw.is_active(),
            disconnect_on_logout: logout_sw.is_active(),
            proxy: proxy.full_settings(),
            active_configuration: if configurations.is_empty() { 0 } else { active },
            configurations,
        };
        crate::close_attached_modal(&d_ok);
        let name = new_cfg.name.clone();
        spawn_vpn_save(
            &ban_ok,
            &rel_ok,
            &name,
            move || {
                let uuid = save_l2tp_config(&new_cfg)?;
                save_config_secrets(&uuid, &inactive_secrets)?;
                Ok(uuid)
            },
            profile_prefs,
        );
    });

    dialog.set_child(Some(&root));
    crate::present_attached_modal(&dialog, parent);
}

// ---------- Piezas comunes de los modales de VPN (L2TP, Cisco IPSec) ----------

/// Ventana del modal, sin decoración y con el velo sobre Ajustes.
pub(crate) fn vpn_modal_window(parent: &ApplicationWindow, kind: VpnProtocolKind) -> gtk4::Window {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(kind.title())
        .default_width(WIFI_DETAILS_WIDTH)
        .build();
    attach_scrim(&dialog, parent);
    dialog
}

pub(crate) fn vpn_modal_stack() -> gtk4::Stack {
    gtk4::Stack::builder()
        .transition_type(gtk4::StackTransitionType::None)
        .hhomogeneous(true)
        .vhomogeneous(false)
        .build()
}

/// Barra lateral: la cabecera con el protocolo (página `vpn`) y las pestañas `(clave, página)`.
pub(crate) fn vpn_nav_items(
    kind: VpnProtocolKind,
    tabs: &[(&str, &'static str)],
) -> Vec<(gtk4::Widget, &'static str)> {
    let header_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-details-nav-header"])
        .build();
    let badge = badge::blue(26, "network-vpn-symbolic", 15, WIFI_BADGE_SQUIRCLE_RADIUS * 0.85);
    badge.set_valign(Align::Center);
    header_row.append(&badge);
    header_row.append(
        &Label::builder()
            .label(kind.title())
            .css_classes(["wifi-details-nav-title"])
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .width_chars(1)
            .build(),
    );
    let mut items: Vec<(gtk4::Widget, &'static str)> = vec![(header_row.upcast(), "vpn")];
    for (key, name) in tabs {
        let lbl = Label::builder()
            .label(t(key))
            .css_classes(["wifi-details-nav-label"])
            .xalign(0.0)
            .build();
        items.push((lbl.upcast(), *name));
    }
    items
}

type OkUpdater = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

/// Botón «Crear»/«OK» y el refresco de su estado (se rellena cuando existen los campos).
pub(crate) fn vpn_ok_button(is_new: bool) -> (gtk4::Widget, Button, OkUpdater, Rc<dyn Fn()>) {
    let (ok_wrap, ok_btn) = button::pill(if is_new { t("settings_vpn.create_button") } else { t("settings_wifi.ok_short") }, surface::Pill::Accent);
    let update_ok: OkUpdater = Rc::new(RefCell::new(None));
    let refresh_ok: Rc<dyn Fn()> = {
        let u = update_ok.clone();
        Rc::new(move || {
            if let Some(f) = u.borrow().as_ref() {
                f();
            }
        })
    };
    (ok_wrap.upcast(), ok_btn, update_ok, refresh_ok)
}

/// Aviso cuando falta el plugin de NetworkManager. Devuelve si está instalado.
pub(crate) fn append_plugin_warning(
    page: &GtkBox,
    kind: VpnProtocolKind,
    installed_plugins: &BTreeSet<String>,
) -> bool {
    let installed = kind.nm_vpn_type().is_none_or(|p| installed_plugins.contains(p));
    if !installed {
        let warn_row = GtkBox::builder()
            .css_classes(["mui-row"])
            .build();
        warn_row.append(
            &Label::builder()
                .label(tf(
                    "settings_vpn.plugin_missing_warning",
                    &[("proto", kind.title()), ("pkg", kind.required_fedora_package())],
                ))
                .css_classes(["mui-row-subtitle"])
                .xalign(0.0)
                .hexpand(true)
                .wrap(true)
                .build(),
        );
        page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[warn_row]));
    }
    installed
}

/// Página DNS: servidores (IPv4 o IPv6) y dominios de búsqueda, con listas «+ / −».
pub(crate) fn vpn_dns_page(
    servers: &[String],
    search: &[String],
) -> (GtkBox, Rc<DetailsEditableList>, Rc<DetailsEditableList>) {
    let dns_page = details_page_box();
    dns_page.set_spacing(22);
    let dns_list = DetailsEditableList::new(Vec::new(), t("settings_wifi.no_dns_servers"), 0, true, is_ip_address);
    dns_list.set_values(servers.to_vec());
    let search_list =
        DetailsEditableList::new(Vec::new(), t("settings_vpn.no_search_domains"), 0, true, is_search_domain);
    search_list.set_values(search.to_vec());
    for (header, list) in [
        (
            details_section_header(
                t("settings_wifi.dns_servers_heading"),
                Some(t("settings_vpn.dns_servers_sub")),
            ),
            &dns_list,
        ),
        (details_section_header(t("settings_wifi.search_domains_heading"), None), &search_list),
    ] {
        let section = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).build();
        section.append(&header);
        section.append(&list.card);
        dns_page.append(&section);
    }
    (dns_page, dns_list, search_list)
}

/// Página Proxies (se aplican al sistema mientras la VPN está conectada).
pub(crate) fn vpn_proxy_page(prefs: &VpnProfilePrefs, uuid: Option<String>) -> Rc<WifiProxyPage> {
    WifiProxyPage::build(&prefs.proxy, GnomeProxy::default(), move || match uuid {
        Some(u) => [
            read_vpn_proxy_secret(&u, "http"),
            read_vpn_proxy_secret(&u, "https"),
            read_vpn_proxy_secret(&u, "socks"),
        ],
        None => [None, None, None],
    })
}

/// Pie: «Eliminar configuración…» (en una VPN existente), «Cancelar» y el botón principal.
pub(crate) fn vpn_modal_footer(
    dialog: &gtk4::Window,
    uuid: Option<String>,
    ok_wrap: &gtk4::Widget,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) -> GtkBox {
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .css_classes(["wifi-details-footer"])
        .build();
    if let Some(uuid) = uuid {
        let (del_wrap, del_btn) = button::pill(t("settings_vpn.delete_config_button"), surface::Pill::Soft);
        let (d, b, r) = (dialog.clone(), banner.clone(), trigger_reload.clone());
        del_btn.connect_clicked(move |_| {
            crate::close_attached_modal(&d);
            delete_vpn_async(uuid.clone(), &b, &r);
        });
        footer.append(&del_wrap);
    }
    // Todo a la derecha: el espaciador va primero.
    footer.prepend(&GtkBox::builder().hexpand(true).build());
    let (cancel_wrap, cancel_btn) = button::pill(t("common.cancel"), surface::Pill::Soft);
    cancel_wrap.set_width_request(78);
    ok_wrap.set_width_request(78);
    footer.append(&cancel_wrap);
    footer.append(ok_wrap);
    let d_c = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d_c));
    footer
}

/// Guarda en segundo plano el perfil (`save` devuelve su UUID), sus preferencias y las
/// credenciales de los proxies; el aviso muestra el progreso o el error.
pub(crate) fn spawn_vpn_save(
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
    name: &str,
    save: impl FnOnce() -> Result<String, String> + Send + 'static,
    profile_prefs: VpnProfilePrefs,
) {
    banner.set_label(&tf("settings_vpn.saving_profile", &[("name", name)]));
    banner.set_visible(true);
    let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
    std::thread::spawn(move || {
        let save_err = |e: String| tf("settings_vpn.save_failed", &[("err", &e)]);
        let res = save().map_err(save_err).and_then(|uuid| {
            let proxy_settings = profile_prefs.proxy.clone();
            let mut all = VpnPreferences::load();
            all.profiles.insert(uuid.clone(), profile_prefs);
            all.save().map_err(save_err)?;
            save_proxy_secrets(&uuid, &proxy_settings)
                .map_err(|e| tf("settings_vpn.proxy_secret_failed", &[("err", &e)]))
        });
        let _ = tx.send_blocking(res);
    });
    let (b, r) = (banner.clone(), trigger_reload.clone());
    glib::spawn_future_local(async move {
        match rx.recv().await {
            Ok(Ok(())) => b.set_visible(false),
            Ok(Err(err)) => {
                b.set_label(&err);
                b.set_visible(true);
            }
            Err(_) => b.set_visible(false),
        }
        r();
    });
}

/// Sustituye en el llavero los secretos de las configuraciones inactivas.
fn save_config_secrets(uuid: &str, secrets: &[(usize, String, String)]) -> Result<(), String> {
    let _ = clear_vpn_config_secrets(uuid);
    for (i, password, psk) in secrets {
        write_vpn_config_secret(uuid, *i, "password", password)?;
        write_vpn_config_secret(uuid, *i, "psk", psk)?;
    }
    Ok(())
}

/// Guarda en el llavero las credenciales de los proxies activos con contraseña (y borra las
/// de los demás).
fn save_proxy_secrets(uuid: &str, p: &malus_de_common::system_proxy::ProxySettings) -> Result<(), String> {
    let mut result = Ok(());
    for (proto, server) in [("http", &p.http), ("https", &p.https), ("socks", &p.socks)] {
        let cred = (server.enabled && server.auth).then(|| (server.user.clone(), server.password.clone()));
        if let Err(e) = write_vpn_proxy_secret(uuid, proto, cred.as_ref()) {
            result = Err(e);
        }
    }
    result
}

/// Elimina la VPN de NetworkManager y sus preferencias.
fn delete_vpn_async(uuid: String, banner: &Label, trigger_reload: &Rc<dyn Fn()>) {
    let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
    std::thread::spawn(move || {
        let res = run_nmcli(&["connection", "delete", "uuid", &uuid]).map(|_| ());
        if res.is_ok() {
            let mut all = VpnPreferences::load();
            if all.profiles.remove(&uuid).is_some() {
                let _ = all.save();
            }
            for proto in ["http", "https", "socks"] {
                let _ = write_vpn_proxy_secret(&uuid, proto, None);
            }
            let _ = clear_vpn_config_secrets(&uuid);
        }
        let _ = tx.send_blocking(res);
    });
    let (b, r) = (banner.clone(), trigger_reload.clone());
    glib::spawn_future_local(async move {
        if let Ok(Err(err)) = rx.recv().await {
            b.set_label(&tf("settings_vpn.delete_failed", &[("err", &err)]));
            b.set_visible(true);
        } else {
            b.set_visible(false);
        }
        r();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_networkmanager_settings_that_serialize_as_dbus() {
        let cfg = L2tpConfig {
            name: "Oficina".into(),
            gateway: "vpn.example.com".into(),
            user: "ana".into(),
            psk: "k".into(),
            ipv4_manual: true,
            ipv4_address: "10.0.0.5".into(),
            ipv4_prefix: Some(24),
            ipv4_router: "10.0.0.1".into(),
            dns_servers: vec!["1.1.1.1".into(), "2606:4700:4700::1111".into()],
            dns_search: vec!["corp.lan".into()],
            ..Default::default()
        };
        validate_l2tp(&cfg).expect("válida");
        let mut settings = NmSettings::new();
        apply_l2tp_settings(&mut settings, &cfg, "u-1", true).expect("ajustes");
        assert!(settings["connection"].contains_key("uuid"));
        assert!(settings["ipv4"].contains_key("address-data"));
        assert!(settings["vpn"].contains_key("secrets"));
        let ctxt = zbus::zvariant::serialized::Context::new_dbus(zbus::zvariant::LE, 0);
        zbus::zvariant::to_bytes(ctxt, &(settings,)).expect("serializa como a{sa{sv}}");

        let bad = L2tpConfig { ipv4_manual: true, ipv4_address: "no".into(), ..cfg };
        assert!(validate_l2tp(&bad).is_err());
    }

    #[test]
    fn parses_nmcli_vpn_data_with_escapes() {
        let kv = parse_nm_vpn_kv("gateway = vpn.example.com, user = ana, ipsec-group-name = a\\,b");
        assert_eq!(kv["gateway"], "vpn.example.com");
        assert_eq!(kv["user"], "ana");
        assert_eq!(kv["ipsec-group-name"], "a,b");
        assert!(parse_nm_vpn_kv("").is_empty());
    }

    #[test]
    fn parses_l2tp_profile_from_nmcli() {
        let fields = "Oficina\n\
gateway = vpn.example.com, user = ana, ipsec-enabled = yes, machine-auth-type = psk, user-auth-type = password, ipsec-ike = aes256-sha1-modp2048, debug = yes\n\
auto\n\
\n\
\n\
no\n\
1.1.1.1,8.8.8.8\n\
corp.lan\n\
link-local\n\
2606\\:4700\\:4700\\:\\:1111\n";
        let cfg = parse_l2tp_config("u-1", fields, "password = s3cr3t, ipsec-psk = psk!");
        assert_eq!(cfg.uuid.as_deref(), Some("u-1"));
        assert_eq!(cfg.name, "Oficina");
        assert_eq!(cfg.gateway, "vpn.example.com");
        assert_eq!(cfg.user, "ana");
        assert!(cfg.user_auth == UserAuth::Password && !cfg.machine_tls);
        assert_eq!(cfg.password, "s3cr3t");
        assert_eq!(cfg.psk, "psk!");
        assert!(cfg.debug);
        assert!(cfg.send_all_traffic);
        assert!(!cfg.ipv4_manual);
        assert_eq!(cfg.ipv6_method, "link-local");
        assert_eq!(cfg.dns_servers, ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"]);
        assert_eq!(cfg.dns_search, ["corp.lan"]);
        // Las claves que no gestiona el modal se conservan.
        assert_eq!(cfg.data_extra.get("ipsec-ike").map(String::as_str), Some("aes256-sha1-modp2048"));
        assert!(!cfg.data_extra.contains_key("gateway"));
    }

    #[test]
    fn builds_l2tp_vpn_data_and_secrets() {
        let mut cfg = L2tpConfig {
            gateway: "vpn.example.com".into(),
            user: "ana".into(),
            password: "pw".into(),
            psk: "psk".into(),
            group_name: "grupo".into(),
            ..Default::default()
        };
        cfg.data_extra.insert("mtu".into(), "1400".into());
        let (data, secrets) = l2tp_vpn_maps(&cfg);
        assert_eq!(data["gateway"], "vpn.example.com");
        assert_eq!(data["ipsec-enabled"], "yes");
        assert_eq!(data["user-auth-type"], "password");
        assert_eq!(data["machine-auth-type"], "psk");
        assert_eq!(data["ipsec-group-name"], "grupo");
        assert_eq!(data["mtu"], "1400");
        assert!(!data.contains_key("debug"));
        assert_eq!(secrets["password"], "pw");
        assert_eq!(secrets["ipsec-psk"], "psk");

        cfg.user_auth = UserAuth::Certificate;
        cfg.user_cert = "/home/ana/cert.p12".into();
        cfg.machine_tls = true;
        cfg.machine_cert = "/home/ana/maquina.pem".into();
        let (data, secrets) = l2tp_vpn_maps(&cfg);
        assert_eq!(data["user-auth-type"], "tls");
        assert_eq!(data["user-cert"], "/home/ana/cert.p12");
        assert_eq!(data["machine-auth-type"], "tls");
        assert!(secrets.is_empty());
    }

    #[test]
    fn token_user_auth_asks_for_the_password_on_connect() {
        let cfg = L2tpConfig {
            gateway: "vpn.example.com".into(),
            password: "no-se-guarda".into(),
            psk: "psk".into(),
            user_auth: UserAuth::CryptoCard,
            ..Default::default()
        };
        let (data, secrets) = l2tp_vpn_maps(&cfg);
        assert_eq!(data["user-auth-type"], "password");
        assert_eq!(data["password-flags"], "2");
        assert!(!secrets.contains_key("password"));

        // NetworkManager no distingue los tipos de token: se conserva el guardado.
        let fields = "VPN\ngateway = vpn.example.com, user-auth-type = password, password-flags = 2\n";
        let read = parse_l2tp_config("u-1", fields, "");
        assert!(read.user_auth.asks_each_time());
        let stored = ConfigSet {
            conf: VpnConfiguration { name: "Casa".into(), user_auth: "kerberos".into(), ..Default::default() },
            ..Default::default()
        };
        let set = config_set_from_nm(&read, Some(&stored));
        assert_eq!(set.conf.user_auth, "kerberos");
        assert_eq!(set.conf.name, "Casa");
        assert_eq!(set.conf.gateway, "vpn.example.com");
        // Si en NetworkManager pasó a contraseña guardada, manda NetworkManager.
        let pw = L2tpConfig { user_auth: UserAuth::Password, ..read };
        assert_eq!(config_set_from_nm(&pw, Some(&stored)).conf.user_auth, "password");
        assert_eq!(UserAuth::from_id("desconocido"), UserAuth::Password);
    }

    #[test]
    fn parses_active_vpn_addresses() {
        let raw = "IP4.ADDRESS[1]:10.8.0.6/32\nIP4.GATEWAY:10.8.0.1\nIP6.ADDRESS[1]:fd00\\:\\:6/64\nIP6.GATEWAY:\n";
        let ip = parse_vpn_active_ip(raw);
        assert_eq!(ip.ipv4_address, "10.8.0.6");
        assert_eq!(ip.ipv4_prefix, Some(32));
        assert_eq!(ip.ipv4_router, "10.8.0.1");
        assert_eq!(ip.ipv6_address, "fd00::6");
        assert_eq!(ip.ipv6_prefix, Some(64));
        assert!(ip.ipv6_router.is_empty());
    }
}


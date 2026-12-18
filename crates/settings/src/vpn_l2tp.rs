//! Modal de una VPN «L2TP sobre IPSec» como en macOS Tahoe: la configuración (servidor,
//! cuenta, autenticación del usuario y del equipo, grupo), Opciones, TCP/IP, DNS y Proxies.
//!
//! - La conexión se guarda en NetworkManager (plugin `NetworkManager-l2tp`) por D-Bus, con los
//!   secretos (contraseña y secreto compartido) en `vpn.secrets`, nunca en la línea de órdenes.
//! - Lo que NetworkManager no guarda (desconectarse al cerrar la sesión o al cambiar de cuenta y
//!   los proxies) va a `malus_de_common::vpn_prefs`; la barra superior aplica los proxies
//!   mientras la VPN está conectada y `malus-de-ctl vpn session-end` la desconecta al salir.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, Entry, FileDialog, FileFilter, Label,
    Orientation,
};
use malus_de_common::i18n::{t, tf};
use malus_de_common::mac_switch::MacSwitch as Switch;
use malus_de_common::system_proxy::GnomeProxy;
use malus_de_common::vpn_prefs::{
    read_vpn_proxy_secret, write_vpn_proxy_secret, VpnPreferences, VpnProfilePrefs,
};
use zbus::zvariant::{OwnedValue, Value};

use crate::vpn_pane::{attach_scrim, run_nmcli, validate_vpn_field, VpnProtocolKind};
use crate::wifi_pane::{
    details_card, details_control_row, details_modal_layout, details_page_box,
    details_section_header, details_value_row, ipv4_mask_to_prefix, ipv4_prefix_to_mask,
    is_ip_address, is_search_domain, make_squircle_badge, make_squircle_button,
    DetailsEditableList, MacSelect, WifiProxyPage, WIFI_BADGE_SQUIRCLE_RADIUS,
    WIFI_DETAILS_WIDTH,
};

const L2TP_SERVICE: &str = "org.freedesktop.NetworkManager.l2tp";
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
    /// Autenticación del usuario con certificado (si no, con contraseña).
    pub user_tls: bool,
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
            user_tls: false,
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
    let user_tls = take("user-auth-type") == "tls";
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
        user_tls,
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
    if cfg.user_tls {
        put("user-auth-type", "tls");
        put("user-cert", &cfg.user_cert);
    } else {
        put("user-auth-type", "password");
        put("password-flags", "0");
        if !cfg.password.is_empty() {
            secrets.insert("password".to_string(), cfg.password.clone());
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
    vpn.insert("service-type".into(), ov(L2TP_SERVICE)?);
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
        .css_classes(["wifi-pref-row", "wifi-details-row"])
        .build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-details-title"])
            .xalign(0.0)
            .build(),
    );
    let entry = Entry::builder()
        .text(text)
        .placeholder_text(placeholder)
        .xalign(1.0)
        .hexpand(true)
        .visibility(!secret)
        .css_classes(["wifi-details-entry", "wifi-details-entry-strong"])
        .build();
    if secret {
        entry.set_input_purpose(gtk4::InputPurpose::Password);
    }
    entry.connect_changed(|e| e.remove_css_class("error"));
    row.append(&entry);
    (row, entry)
}

/// Fila de certificado: botón que abre el selector de archivos y muestra el elegido.
pub(crate) fn certificate_row(parent: &gtk4::Window, path: &Rc<RefCell<String>>, on_change: Rc<dyn Fn()>) -> GtkBox {
    let btn_label = |p: &str| {
        if p.is_empty() {
            t("settings_vpn.choose_certificate").to_string()
        } else {
            std::path::Path::new(p)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| p.to_string())
        }
    };
    let btn = Button::builder()
        .label(btn_label(&path.borrow()))
        .has_frame(false)
        .valign(Align::Center)
        .css_classes(["mac-select"])
        .build();
    if !path.borrow().is_empty() {
        btn.set_tooltip_text(Some(path.borrow().as_str()));
    }
    let parent = parent.clone();
    let path_c = path.clone();
    btn.connect_clicked(move |b| {
        let filter = FileFilter::new();
        filter.set_name(Some(t("settings_vpn.filter_certificates")));
        for ext in ["p12", "pfx", "pem", "crt", "cer", "der"] {
            filter.add_suffix(ext);
        }
        let filters = gtk4::gio::ListStore::new::<FileFilter>();
        filters.append(&filter);
        let dialog = FileDialog::builder()
            .title(t("settings_vpn.certificate_dialog_title"))
            .modal(true)
            .filters(&filters)
            .build();
        let (b, path_c, on_change) = (b.clone(), path_c.clone(), on_change.clone());
        dialog.open(Some(&parent), gtk4::gio::Cancellable::NONE, move |res| {
            if let Some(p) = res.ok().and_then(|f| f.path()) {
                let p = p.to_string_lossy().to_string();
                b.set_label(&btn_label(&p));
                b.set_tooltip_text(Some(&p));
                *path_c.borrow_mut() = p;
                on_change();
            }
        });
    });
    details_control_row(t("settings_vpn.field_certificate"), None, btn.upcast_ref())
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
    let (tx, rx) = async_channel::bounded::<Result<(L2tpConfig, VpnActiveIp), String>>(1);
    let uuid_r = uuid.to_string();
    std::thread::spawn(move || {
        let res = read_l2tp_config(&uuid_r).map(|cfg| (cfg, read_vpn_active_ip(&uuid_r)));
        let _ = tx.send_blocking(res);
    });
    let (parent, plugins, banner, reload) =
        (parent.clone(), installed_plugins.clone(), banner.clone(), trigger_reload.clone());
    glib::spawn_future_local(async move {
        match rx.recv().await {
            Ok(Ok((cfg, ip))) => show_l2tp_dialog(&parent, cfg, ip, &plugins, &banner, &reload),
            Ok(Err(err)) => {
                banner.set_label(&tf("settings_vpn.load_failed", &[("err", &err)]));
                banner.set_visible(true);
            }
            Err(_) => {}
        }
    });
}

/// Modal de una VPN L2TP: nueva (`cfg.uuid == None`, botón «Crear») o existente («OK»).
pub(crate) fn show_l2tp_dialog(
    parent: &ApplicationWindow,
    cfg: L2tpConfig,
    active_ip: VpnActiveIp,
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
    page.append(&details_card(&[name_row]));

    let config_sel = MacSelect::new(&[t("settings_vpn.config_default")], 0);
    let (server_row, server_entry) =
        field_row(t("settings_vpn.field_server_address"), required, &cfg.gateway, false);
    let (account_row, account_entry) =
        field_row(t("settings_vpn.field_account_name"), required, &cfg.user, false);
    page.append(&details_card(&[
        details_control_row(t("settings_vpn.field_configuration"), None, config_sel.widget.upcast_ref()),
        server_row,
        account_row,
    ]));

    let user_auth = MacSelect::new(
        &[t("settings_vpn.auth_password"), t("settings_vpn.auth_certificate")],
        u32::from(cfg.user_tls),
    );
    let (password_row, password_entry) =
        field_row(t("settings_vpn.auth_password"), "", &cfg.password, true);
    let user_cert = Rc::new(RefCell::new(cfg.user_cert.clone()));
    let user_cert_row = certificate_row(dialog.upcast_ref(), &user_cert, refresh_ok.clone());
    page.append(&details_card(&[
        details_control_row(
            t("settings_vpn.field_user_authentication"),
            None,
            user_auth.widget.upcast_ref(),
        ),
        password_row.clone(),
        user_cert_row.clone(),
    ]));

    let machine_auth = MacSelect::new(
        &[t("settings_vpn.auth_shared_secret"), t("settings_vpn.auth_certificate")],
        u32::from(cfg.machine_tls),
    );
    let (psk_row, psk_entry) = field_row(t("settings_vpn.auth_shared_secret"), required, &cfg.psk, true);
    let machine_cert = Rc::new(RefCell::new(cfg.machine_cert.clone()));
    let machine_cert_row = certificate_row(dialog.upcast_ref(), &machine_cert, refresh_ok.clone());
    page.append(&details_card(&[
        details_control_row(
            t("settings_vpn.field_machine_authentication"),
            None,
            machine_auth.widget.upcast_ref(),
        ),
        psk_row.clone(),
        machine_cert_row.clone(),
    ]));

    let (group_row, group_entry) = field_row(
        t("settings_vpn.field_group_name"),
        t("settings_vpn.placeholder_optional"),
        &cfg.group_name,
        false,
    );
    page.append(&details_card(&[group_row]));
    stack.add_named(&page, Some("vpn"));

    let sync_auth_rows = {
        let (ua, ma) = (user_auth.clone(), machine_auth.clone());
        let rows = (password_row, user_cert_row, psk_row, machine_cert_row);
        move || {
            rows.0.set_visible(ua.selected() == 0);
            rows.1.set_visible(ua.selected() == 1);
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

    // ---------- Opciones ----------
    let options_page = details_page_box();
    let switch_user_sw = switch(prefs.disconnect_on_user_switch);
    let logout_sw = switch(prefs.disconnect_on_logout);
    let all_traffic_sw = switch(cfg.send_all_traffic);
    let debug_sw = switch(cfg.debug);
    options_page.append(&details_card(&[
        details_control_row(t("settings_vpn.disconnect_on_user_switch"), None, switch_user_sw.upcast_ref()),
        details_control_row(t("settings_vpn.disconnect_on_logout"), None, logout_sw.upcast_ref()),
        details_control_row(t("settings_vpn.send_all_traffic"), None, all_traffic_sw.upcast_ref()),
    ]));
    options_page.append(&details_card(&[details_control_row(
        t("settings_vpn.verbose_logging"),
        None,
        debug_sw.upcast_ref(),
    )]));
    stack.add_named(&options_page, Some("options"));

    // ---------- TCP/IP ----------
    let tcp_page = details_page_box();
    let ipv4_sel = MacSelect::new(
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
    tcp_page.append(&details_card(&[
        details_control_row(t("settings_wifi.configure_ipv4"), None, ipv4_sel.widget.upcast_ref()),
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
    let ipv6_sel = MacSelect::new(
        &[
            t("settings_wifi.config_automatic"),
            t("settings_wifi.config_link_local"),
            t("settings_wifi.config_off"),
        ],
        ipv6_methods.iter().position(|m| *m == cfg.ipv6_method).unwrap_or(0) as u32,
    );
    tcp_page.append(&details_card(&[
        details_control_row(t("settings_wifi.configure_ipv6"), None, ipv6_sel.widget.upcast_ref()),
        details_value_row(t("settings_wifi.field_ipv6_address"), &active_ip.ipv6_address).0,
        details_value_row(
            t("settings_wifi.field_prefix_length"),
            &active_ip.ipv6_prefix.map(|p| p.to_string()).unwrap_or_default(),
        )
        .0,
        details_value_row(t("settings_wifi.field_router"), &active_ip.ipv6_router).0,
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
        let (srv, acc, psk, ma, mc, ok_b, ok_w) = (
            server_entry.clone(),
            account_entry.clone(),
            psk_entry.clone(),
            machine_auth.clone(),
            machine_cert.clone(),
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
            let ready = plugin_ok
                && !srv.text().trim().is_empty()
                && !acc.text().trim().is_empty()
                && machine_ok;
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
            user_tls: user_auth.selected() == 1,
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
        let profile_prefs = VpnProfilePrefs {
            disconnect_on_user_switch: switch_user_sw.is_active(),
            disconnect_on_logout: logout_sw.is_active(),
            proxy: proxy.full_settings(),
        };
        crate::close_attached_modal(&d_ok);
        let name = new_cfg.name.clone();
        spawn_vpn_save(&ban_ok, &rel_ok, &name, move || save_l2tp_config(&new_cfg), profile_prefs);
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
    let badge = make_squircle_badge(26, "network-vpn-symbolic", 15, WIFI_BADGE_SQUIRCLE_RADIUS * 0.85);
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
    let (ok_wrap, ok_btn) = make_squircle_button(
        if is_new { t("settings_vpn.create_button") } else { t("settings_wifi.ok_short") },
        true,
        None,
    );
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
            .css_classes(["wifi-pref-row", "wifi-details-row"])
            .build();
        warn_row.append(
            &Label::builder()
                .label(tf(
                    "settings_vpn.plugin_missing_warning",
                    &[("proto", kind.title()), ("pkg", kind.required_fedora_package())],
                ))
                .css_classes(["wifi-details-sub"])
                .xalign(0.0)
                .hexpand(true)
                .wrap(true)
                .build(),
        );
        page.append(&details_card(&[warn_row]));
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
        let (del_wrap, del_btn) = make_squircle_button(t("settings_vpn.delete_config_button"), false, None);
        let (d, b, r) = (dialog.clone(), banner.clone(), trigger_reload.clone());
        del_btn.connect_clicked(move |_| {
            crate::close_attached_modal(&d);
            delete_vpn_async(uuid.clone(), &b, &r);
        });
        footer.append(&del_wrap);
    }
    footer.append(&GtkBox::builder().hexpand(true).build());
    let (cancel_wrap, cancel_btn) = make_squircle_button(t("common.cancel"), false, None);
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
        assert!(!cfg.user_tls && !cfg.machine_tls);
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

        cfg.user_tls = true;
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

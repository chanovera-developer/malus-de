//! Modal de una VPN «Cisco IPSec» como en macOS Tahoe: nombre, servidor, cuenta y contraseña
//! (Xauth), autenticación de la máquina (secreto compartido o certificado) con el nombre del
//! grupo, y las pestañas DNS y Proxies.
//!
//! - La conexión se guarda en NetworkManager (plugin `NetworkManager-vpnc`) por D-Bus, con la
//!   contraseña y el secreto del grupo en `vpn.secrets`, nunca en la línea de órdenes.
//! - «Certificado» usa el modo híbrido de vpnc (`IKE Authmode = hybrid`): el servidor se
//!   autentica con certificado (se elige la CA) y el usuario con su cuenta.
//! - Las preferencias de sesión y los proxies van a `malus_de_common::vpn_prefs`, como en L2TP.

use malus_de_ui::list;
use malus_de_ui::select::Select;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{ApplicationWindow, Box as GtkBox, Label, Orientation};
use malus_de_common::i18n::{t, tf};
use malus_de_common::vpn_prefs::{VpnPreferences, VpnProfilePrefs};

use crate::vpn_l2tp::{
    append_plugin_warning, certificate_row, field_row, nmcli_unescape, ov, parse_nm_vpn_kv,
    save_nm_connection, spawn_vpn_save, split_dns, split_list, vpn_dns_page, vpn_modal_footer,
    vpn_modal_stack, vpn_modal_window, vpn_nav_items, vpn_ok_button, vpn_proxy_page, NmSettings,
};
use crate::vpn_pane::{run_nmcli, validate_vpn_field, VpnProtocolKind};
use crate::wifi_pane::{details_modal_layout, details_page_box, details_section_header, WIFI_CARD_SQUIRCLE_RADIUS};

const KEY_GATEWAY: &str = "IPSec gateway";
const KEY_GROUP: &str = "IPSec ID";
const KEY_SECRET: &str = "IPSec secret";
const KEY_SECRET_FLAGS: &str = "IPSec secret-flags";
const KEY_USER: &str = "Xauth username";
const KEY_PASSWORD: &str = "Xauth password";
const KEY_PASSWORD_FLAGS: &str = "Xauth password-flags";
const KEY_AUTHMODE: &str = "IKE Authmode";
const KEY_CA_FILE: &str = "CA-File";

/// Claves de `vpn.data` que gestiona el modal (el resto del perfil se conserva).
const MANAGED_DATA_KEYS: &[&str] = &[
    KEY_GATEWAY,
    KEY_GROUP,
    KEY_SECRET_FLAGS,
    KEY_USER,
    KEY_PASSWORD_FLAGS,
    KEY_AUTHMODE,
    KEY_CA_FILE,
];

/// Configuración de una VPN Cisco IPSec tal como la muestra el modal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CiscoConfig {
    /// `None` para una VPN nueva.
    pub uuid: Option<String>,
    pub name: String,
    pub gateway: String,
    pub user: String,
    pub password: String,
    /// Autenticación con certificado (modo híbrido); si no, con secreto compartido.
    pub cert_auth: bool,
    pub secret: String,
    pub ca_file: String,
    pub group_name: String,
    pub dns_servers: Vec<String>,
    pub dns_search: Vec<String>,
    /// Otras claves de `vpn.data` (NAT, DH, Vendor…), que se conservan.
    pub data_extra: BTreeMap<String, String>,
}

impl Default for CiscoConfig {
    fn default() -> Self {
        Self {
            uuid: None,
            name: t("settings_vpn.default_shown_name").to_string(),
            gateway: String::new(),
            user: String::new(),
            password: String::new(),
            cert_auth: false,
            secret: String::new(),
            ca_file: String::new(),
            group_name: String::new(),
            dns_servers: Vec::new(),
            dns_search: Vec::new(),
            data_extra: BTreeMap::new(),
        }
    }
}

// ---------- Lectura ----------

const READ_FIELDS: &str = "connection.id,vpn.data,ipv4.dns,ipv4.dns-search,ipv6.dns";

/// Construye la configuración a partir de `nmcli -g READ_FIELDS` y `nmcli -s -g vpn.secrets`.
pub(crate) fn parse_cisco_config(uuid: &str, fields_raw: &str, secrets_raw: &str) -> CiscoConfig {
    let lines: Vec<&str> = fields_raw.lines().collect();
    let field = |i: usize| lines.get(i).copied().unwrap_or("");
    let mut data = parse_nm_vpn_kv(field(1));
    let secrets = parse_nm_vpn_kv(secrets_raw);
    let mut take = |k: &str| data.remove(k).unwrap_or_default();

    let gateway = take(KEY_GATEWAY);
    let user = take(KEY_USER);
    let group_name = take(KEY_GROUP);
    let cert_auth = take(KEY_AUTHMODE) == "hybrid";
    let ca_file = take(KEY_CA_FILE);
    for k in MANAGED_DATA_KEYS {
        data.remove(*k);
    }
    let mut dns_servers = split_list(&nmcli_unescape(field(2)));
    dns_servers.extend(split_list(&nmcli_unescape(field(4))));
    CiscoConfig {
        uuid: Some(uuid.to_string()),
        name: nmcli_unescape(field(0)),
        gateway,
        user,
        password: secrets.get(KEY_PASSWORD).cloned().unwrap_or_default(),
        cert_auth,
        secret: secrets.get(KEY_SECRET).cloned().unwrap_or_default(),
        ca_file,
        group_name,
        dns_servers,
        dns_search: split_list(&nmcli_unescape(field(3))),
        data_extra: data,
    }
}

fn read_cisco_config(uuid: &str) -> Result<CiscoConfig, String> {
    let fields = run_nmcli(&["-g", READ_FIELDS, "connection", "show", "uuid", uuid])?;
    let secrets =
        run_nmcli(&["-s", "-g", "vpn.secrets", "connection", "show", "uuid", uuid]).unwrap_or_default();
    Ok(parse_cisco_config(uuid, &fields, &secrets))
}

// ---------- Escritura ----------

/// `vpn.data` y `vpn.secrets` del perfil.
pub(crate) fn cisco_vpn_maps(cfg: &CiscoConfig) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut data: HashMap<String, String> =
        cfg.data_extra.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut secrets = HashMap::new();
    let mut put = |k: &str, v: &str| {
        data.insert(k.to_string(), v.to_string());
    };
    put(KEY_GATEWAY, cfg.gateway.trim());
    if !cfg.user.trim().is_empty() {
        put(KEY_USER, cfg.user.trim());
    }
    put(KEY_PASSWORD_FLAGS, "0");
    if !cfg.password.is_empty() {
        secrets.insert(KEY_PASSWORD.to_string(), cfg.password.clone());
    }
    if !cfg.group_name.trim().is_empty() {
        put(KEY_GROUP, cfg.group_name.trim());
    }
    if cfg.cert_auth {
        put(KEY_AUTHMODE, "hybrid");
        put(KEY_CA_FILE, &cfg.ca_file);
    } else {
        put(KEY_SECRET_FLAGS, "0");
        if !cfg.secret.is_empty() {
            secrets.insert(KEY_SECRET.to_string(), cfg.secret.clone());
        }
    }
    (data, secrets)
}

fn validate_cisco(cfg: &CiscoConfig) -> Result<(), String> {
    validate_vpn_field(t("settings_vpn.validate_name"), &cfg.name, true)?;
    validate_vpn_field(t("settings_vpn.validate_server"), &cfg.gateway, false)?;
    validate_vpn_field(t("settings_vpn.validate_user"), &cfg.user, false)?;
    validate_vpn_field(t("settings_vpn.validate_password"), &cfg.password, true)?;
    validate_vpn_field(t("settings_vpn.validate_psk"), &cfg.secret, true)?;
    validate_vpn_field(t("settings_vpn.field_group_name"), &cfg.group_name, false)?;
    validate_vpn_field(t("settings_vpn.field_certificate"), &cfg.ca_file, false)?;
    if cfg.name.trim().is_empty() || cfg.gateway.trim().is_empty() {
        return Err(t("settings_vpn.err_name_server_required").to_string());
    }
    Ok(())
}

/// Escribe en `settings` las secciones que gestiona el modal (y conserva el resto).
fn apply_cisco_settings(
    settings: &mut NmSettings,
    cfg: &CiscoConfig,
    uuid: &str,
    is_new: bool,
) -> Result<(), String> {
    let conn = settings.entry("connection".to_string()).or_default();
    conn.insert("id".into(), ov(cfg.name.trim())?);
    if is_new {
        conn.insert("type".into(), ov("vpn")?);
        conn.insert("uuid".into(), ov(uuid)?);
        conn.insert("autoconnect".into(), ov(false)?);
    }

    let (data, secrets) = cisco_vpn_maps(cfg);
    let vpn = settings.entry("vpn".to_string()).or_default();
    vpn.insert("service-type".into(), ov(VpnProtocolKind::CiscoIpsec.nm_vpn_service_type())?);
    vpn.insert("data".into(), ov(data)?);
    // Siempre se envían: `Update` sustituye el perfil entero, secretos incluidos.
    vpn.insert("secrets".into(), ov(secrets)?);

    let (dns4, dns6) = split_dns(&cfg.dns_servers);
    let ipv4 = settings.entry("ipv4".to_string()).or_default();
    for k in ["dns", "dns-data", "dns-search"] {
        ipv4.remove(k);
    }
    if !ipv4.contains_key("method") {
        ipv4.insert("method".into(), ov("auto")?);
    }
    ipv4.insert("dns".into(), ov(dns4)?);
    ipv4.insert("dns-search".into(), ov(cfg.dns_search.clone())?);

    let ipv6 = settings.entry("ipv6".to_string()).or_default();
    for k in ["dns", "dns-data"] {
        ipv6.remove(k);
    }
    if !ipv6.contains_key("method") {
        ipv6.insert("method".into(), ov("auto")?);
    }
    ipv6.insert("dns".into(), ov(dns6)?);
    Ok(())
}

fn save_cisco_config(cfg: &CiscoConfig) -> Result<String, String> {
    validate_cisco(cfg)?;
    save_nm_connection(cfg.uuid.as_deref(), |settings, uuid, is_new| {
        apply_cisco_settings(settings, cfg, uuid, is_new)
    })
}

// ---------- Interfaz ----------

/// Abre el modal de una VPN Cisco IPSec existente (lee el perfil antes de mostrarlo).
pub(crate) fn open_cisco_dialog(
    parent: &ApplicationWindow,
    uuid: &str,
    installed_plugins: &BTreeSet<String>,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let (tx, rx) = async_channel::bounded::<Result<CiscoConfig, String>>(1);
    let uuid_r = uuid.to_string();
    std::thread::spawn(move || {
        let _ = tx.send_blocking(read_cisco_config(&uuid_r));
    });
    let (parent, plugins, banner, reload) =
        (parent.clone(), installed_plugins.clone(), banner.clone(), trigger_reload.clone());
    glib::spawn_future_local(async move {
        match rx.recv().await {
            Ok(Ok(cfg)) => show_cisco_dialog(&parent, cfg, &plugins, &banner, &reload),
            Ok(Err(err)) => {
                banner.set_label(&tf("settings_vpn.load_failed", &[("err", &err)]));
                banner.set_visible(true);
            }
            Err(_) => {}
        }
    });
}

/// Modal de una VPN Cisco IPSec: nueva (`cfg.uuid == None`, botón «Crear») o existente («OK»).
pub(crate) fn show_cisco_dialog(
    parent: &ApplicationWindow,
    cfg: CiscoConfig,
    installed_plugins: &BTreeSet<String>,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let is_new = cfg.uuid.is_none();
    let prefs = cfg
        .uuid
        .as_ref()
        .and_then(|u| VpnPreferences::load().profiles.get(u).cloned())
        .unwrap_or_default();

    let kind = VpnProtocolKind::CiscoIpsec;
    let dialog = vpn_modal_window(parent, kind);
    let stack = vpn_modal_stack();
    let nav_items = vpn_nav_items(
        kind,
        &[("settings_wifi.details_tab_dns", "dns"), ("settings_wifi.details_tab_proxies", "proxies")],
    );
    let (ok_wrap, ok_btn, update_ok, refresh_ok) = vpn_ok_button(is_new);

    // ---------- Página principal ----------
    let page = details_page_box();
    let plugin_installed = append_plugin_warning(&page, kind, installed_plugins);
    let required = t("settings_vpn.placeholder_required");

    let (name_row, name_entry) = field_row(t("settings_vpn.field_shown_name"), "", &cfg.name, false);
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[name_row]));

    let (server_row, server_entry) =
        field_row(t("settings_vpn.field_server_address"), required, &cfg.gateway, false);
    let (account_row, account_entry) =
        field_row(t("settings_vpn.field_account_name"), required, &cfg.user, false);
    let (password_row, password_entry) =
        field_row(t("settings_vpn.auth_password"), "", &cfg.password, true);
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[server_row, account_row, password_row]));

    let auth_sel = Select::new(
        &[t("settings_vpn.auth_shared_secret"), t("settings_vpn.auth_certificate")],
        u32::from(cfg.cert_auth),
    );
    let (secret_row, secret_entry) =
        field_row(t("settings_vpn.auth_shared_secret"), required, &cfg.secret, true);
    let ca_file = Rc::new(RefCell::new(cfg.ca_file.clone()));
    let (cert_row, _) = certificate_row(parent, &ca_file, refresh_ok.clone());
    let (group_row, group_entry) = field_row(t("settings_vpn.field_group_name"), "", &cfg.group_name, false);
    let auth_section = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).build();
    auth_section.append(&details_section_header(t("settings_vpn.section_authentication"), None));
    auth_section.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[
        list::row(t("settings_vpn.field_type"), None, auth_sel.widget().upcast_ref::<gtk4::Widget>()),
        secret_row.clone(),
        cert_row.clone(),
        group_row,
    ]));
    page.append(&auth_section);
    stack.add_named(&page, Some("vpn"));

    let sync_auth_rows = {
        let sel = auth_sel.clone();
        move || {
            secret_row.set_visible(sel.selected() == 0);
            cert_row.set_visible(sel.selected() == 1);
        }
    };
    sync_auth_rows();
    {
        let r = refresh_ok.clone();
        auth_sel.connect_changed(move |_| {
            sync_auth_rows();
            r();
        });
    }

    // ---------- DNS y Proxies ----------
    let (dns_page, dns_list, search_list) = vpn_dns_page(&cfg.dns_servers, &cfg.dns_search);
    stack.add_named(&dns_page, Some("dns"));
    let proxy = vpn_proxy_page(&prefs, cfg.uuid.clone());
    stack.add_named(&proxy.page, Some("proxies"));

    let footer = vpn_modal_footer(&dialog, cfg.uuid.clone(), &ok_wrap, banner, trigger_reload);
    let (root, nav) = details_modal_layout(&nav_items, &stack, &footer);

    // «Crear» se activa con servidor, cuenta y el secreto compartido (o el certificado).
    *update_ok.borrow_mut() = Some({
        let (srv, acc, sec, sel, ca, ok_b, ok_w) = (
            server_entry.clone(),
            account_entry.clone(),
            secret_entry.clone(),
            auth_sel.clone(),
            ca_file.clone(),
            ok_btn.clone(),
            ok_wrap.clone(),
        );
        Rc::new(move || {
            let machine_ok =
                if sel.selected() == 0 { !sec.text().is_empty() } else { !ca.borrow().is_empty() };
            let ready = plugin_installed
                && !srv.text().trim().is_empty()
                && !acc.text().trim().is_empty()
                && machine_ok;
            ok_b.set_sensitive(ready);
            ok_w.set_sensitive(ready);
        })
    });
    refresh_ok();
    for e in [&server_entry, &account_entry, &secret_entry] {
        let r = refresh_ok.clone();
        e.connect_changed(move |_| r());
    }

    // ---------- Guardar ----------
    let d_ok = dialog.clone();
    let (ban_ok, rel_ok) = (banner.clone(), trigger_reload.clone());
    ok_btn.connect_clicked(move |_| {
        if !proxy.validate() {
            if let Some((_, b)) = nav.borrow().get(2) {
                b.emit_clicked();
            }
            return;
        }
        let new_cfg = CiscoConfig {
            uuid: cfg.uuid.clone(),
            name: {
                let n = name_entry.text().trim().to_string();
                if n.is_empty() { t("settings_vpn.default_shown_name").to_string() } else { n }
            },
            gateway: server_entry.text().trim().to_string(),
            user: account_entry.text().trim().to_string(),
            password: password_entry.text().to_string(),
            cert_auth: auth_sel.selected() == 1,
            secret: secret_entry.text().to_string(),
            ca_file: ca_file.borrow().clone(),
            group_name: group_entry.text().trim().to_string(),
            dns_servers: dns_list.values(),
            dns_search: search_list.values(),
            data_extra: cfg.data_extra.clone(),
        };
        let profile_prefs = VpnProfilePrefs { proxy: proxy.full_settings(), ..prefs.clone() };
        crate::close_attached_modal(&d_ok);
        let name = new_cfg.name.clone();
        spawn_vpn_save(&ban_ok, &rel_ok, &name, move || save_cisco_config(&new_cfg), profile_prefs);
    });

    dialog.set_child(Some(&root));
    crate::present_attached_modal(&dialog, parent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cisco_profile_from_nmcli() {
        let fields = "Oficina\n\
IPSec gateway = vpn.example.com, IPSec ID = ventas, Xauth username = ana, IKE DH Group = dh2, NAT Traversal Mode = natt\n\
1.1.1.1\n\
corp.lan\n\
2606\\:4700\\:4700\\:\\:1111\n";
        let cfg = parse_cisco_config("u-1", fields, "IPSec secret = grupo!, Xauth password = pw");
        assert_eq!(cfg.name, "Oficina");
        assert_eq!(cfg.gateway, "vpn.example.com");
        assert_eq!(cfg.user, "ana");
        assert_eq!(cfg.group_name, "ventas");
        assert_eq!(cfg.password, "pw");
        assert_eq!(cfg.secret, "grupo!");
        assert!(!cfg.cert_auth);
        assert_eq!(cfg.dns_servers, ["1.1.1.1", "2606:4700:4700::1111"]);
        assert_eq!(cfg.dns_search, ["corp.lan"]);
        assert_eq!(cfg.data_extra.get("IKE DH Group").map(String::as_str), Some("dh2"));
        assert!(!cfg.data_extra.contains_key(KEY_GATEWAY));
    }

    #[test]
    fn builds_vpnc_data_and_secrets() {
        let mut cfg = CiscoConfig {
            gateway: "vpn.example.com".into(),
            user: "ana".into(),
            password: "pw".into(),
            secret: "grupo!".into(),
            group_name: "ventas".into(),
            ..Default::default()
        };
        let (data, secrets) = cisco_vpn_maps(&cfg);
        assert_eq!(data[KEY_GATEWAY], "vpn.example.com");
        assert_eq!(data[KEY_USER], "ana");
        assert_eq!(data[KEY_GROUP], "ventas");
        assert!(!data.contains_key(KEY_AUTHMODE));
        assert_eq!(secrets[KEY_PASSWORD], "pw");
        assert_eq!(secrets[KEY_SECRET], "grupo!");

        cfg.cert_auth = true;
        cfg.ca_file = "/etc/pki/ca.pem".into();
        let (data, secrets) = cisco_vpn_maps(&cfg);
        assert_eq!(data[KEY_AUTHMODE], "hybrid");
        assert_eq!(data[KEY_CA_FILE], "/etc/pki/ca.pem");
        assert!(!secrets.contains_key(KEY_SECRET));

        validate_cisco(&cfg).expect("válida");
        let mut settings = NmSettings::new();
        apply_cisco_settings(&mut settings, &cfg, "u-1", true).expect("ajustes");
        let ctxt = zbus::zvariant::serialized::Context::new_dbus(zbus::zvariant::LE, 0);
        zbus::zvariant::to_bytes(ctxt, &(settings,)).expect("serializa como a{sa{sv}}");
    }
}


//! Modal de una VPN «IKEv2» como en macOS Tahoe: nombre, servidor, ID remoto e ID local, y la
//! autenticación del usuario (Ninguno, Nombre de usuario o Certificado) y del equipo (secreto
//! compartido o certificado), con las pestañas DNS y Proxies.
//!
//! Se guarda con el plugin `NetworkManager-strongswan` (charon-nm), el único cliente IKEv2 de
//! NetworkManager con EAP (nombre de usuario) y certificados en archivo. strongSwan autentica de
//! una sola forma por conexión:
//! - Ninguno + secreto compartido → `method = psk` (mínimo 20 caracteres).
//! - Ninguno + certificado → `method = key`: certificado propio y su clave privada.
//! - Nombre de usuario → `method = eap`; Certificado → `method = eap-tls`. El servidor se
//!   identifica con su certificado: el elegido en «Autenticación del equipo» (su CA) o, sin
//!   ninguno, los del sistema. Con secreto compartido no es posible.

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

/// Longitud mínima del secreto compartido que acepta strongSwan.
pub(crate) const MIN_PSK_LEN: usize = 20;

/// Claves de `vpn.data` que gestiona el modal (el resto del perfil se conserva).
const MANAGED_DATA_KEYS: &[&str] = &[
    "address",
    "remote-identity",
    "local-identity",
    "method",
    "user",
    "certificate",
    "usercert",
    "userkey",
    "password-flags",
];

/// «Autenticación del usuario» de IKEv2.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum IkeUserAuth {
    Certificate,
    Username,
    #[default]
    None,
}

impl IkeUserAuth {
    /// En el orden del menú de macOS.
    pub const ALL: [IkeUserAuth; 3] = [Self::Certificate, Self::Username, Self::None];

    fn label(self) -> &'static str {
        match self {
            Self::Certificate => t("settings_vpn.auth_certificate"),
            Self::Username => t("settings_vpn.auth_username"),
            Self::None => t("settings_vpn.auth_none"),
        }
    }

    fn index(self) -> u32 {
        Self::ALL.iter().position(|a| *a == self).unwrap_or(2) as u32
    }
}

/// Configuración de una VPN IKEv2 tal como la muestra el modal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IkeConfig {
    /// `None` para una VPN nueva.
    pub uuid: Option<String>,
    pub name: String,
    pub gateway: String,
    pub remote_id: String,
    pub local_id: String,
    pub user_auth: IkeUserAuth,
    pub username: String,
    pub password: String,
    pub user_cert: String,
    /// Autenticación del equipo con certificado (si no, con secreto compartido).
    pub machine_cert_auth: bool,
    pub psk: String,
    pub machine_cert: String,
    pub dns_servers: Vec<String>,
    pub dns_search: Vec<String>,
    /// Otras claves de `vpn.data` (propuestas IKE/ESP, encapsulado…), que se conservan.
    pub data_extra: BTreeMap<String, String>,
}

impl Default for IkeConfig {
    fn default() -> Self {
        Self {
            uuid: None,
            name: t("settings_vpn.default_shown_name").to_string(),
            gateway: String::new(),
            remote_id: String::new(),
            local_id: String::new(),
            user_auth: IkeUserAuth::None,
            username: String::new(),
            password: String::new(),
            user_cert: String::new(),
            machine_cert_auth: false,
            psk: String::new(),
            machine_cert: String::new(),
            dns_servers: Vec::new(),
            dns_search: Vec::new(),
            data_extra: BTreeMap::new(),
        }
    }
}

impl IkeConfig {
    /// strongSwan no combina secreto compartido con autenticación del usuario.
    pub fn combination_supported(&self) -> bool {
        self.user_auth == IkeUserAuth::None || self.machine_cert_auth
    }
}

// ---------- Lectura ----------

const READ_FIELDS: &str = "connection.id,vpn.data,ipv4.dns,ipv4.dns-search,ipv6.dns";

/// Construye la configuración a partir de `nmcli -g READ_FIELDS` y `nmcli -s -g vpn.secrets`.
pub(crate) fn parse_ike_config(uuid: &str, fields_raw: &str, secrets_raw: &str) -> IkeConfig {
    let lines: Vec<&str> = fields_raw.lines().collect();
    let field = |i: usize| lines.get(i).copied().unwrap_or("");
    let mut data = parse_nm_vpn_kv(field(1));
    let secrets = parse_nm_vpn_kv(secrets_raw);
    let mut take = |k: &str| data.remove(k).unwrap_or_default();

    let gateway = take("address");
    let remote_id = take("remote-identity");
    let local_id = take("local-identity");
    let method = take("method");
    let username = take("user");
    let certificate = take("certificate");
    let usercert = take("usercert");
    for k in MANAGED_DATA_KEYS {
        data.remove(*k);
    }
    let secret = secrets.get("password").cloned().unwrap_or_default();

    let mut cfg = IkeConfig {
        uuid: Some(uuid.to_string()),
        name: nmcli_unescape(field(0)),
        gateway,
        remote_id,
        local_id,
        data_extra: data,
        ..Default::default()
    };
    match method.as_str() {
        "psk" => {
            cfg.user_auth = IkeUserAuth::None;
            cfg.psk = secret;
        }
        "key" | "agent" | "smartcard" => {
            cfg.user_auth = IkeUserAuth::None;
            cfg.machine_cert_auth = true;
            cfg.machine_cert = usercert;
        }
        "eap-tls" => {
            cfg.user_auth = IkeUserAuth::Certificate;
            cfg.user_cert = usercert;
            cfg.machine_cert_auth = true;
            cfg.machine_cert = certificate;
        }
        _ => {
            cfg.user_auth = IkeUserAuth::Username;
            cfg.username = username;
            cfg.password = secret;
            cfg.machine_cert_auth = true;
            cfg.machine_cert = certificate;
        }
    }
    let mut dns_servers = split_list(&nmcli_unescape(field(2)));
    dns_servers.extend(split_list(&nmcli_unescape(field(4))));
    cfg.dns_servers = dns_servers;
    cfg.dns_search = split_list(&nmcli_unescape(field(3)));
    cfg
}

fn read_ike_config(uuid: &str) -> Result<IkeConfig, String> {
    let fields = run_nmcli(&["-g", READ_FIELDS, "connection", "show", "uuid", uuid])?;
    let secrets =
        run_nmcli(&["-s", "-g", "vpn.secrets", "connection", "show", "uuid", uuid]).unwrap_or_default();
    Ok(parse_ike_config(uuid, &fields, &secrets))
}

// ---------- Escritura ----------

/// Clave privada de un certificado: el archivo hermano `.key` si existe; si no, el propio
/// archivo (PEM con certificado y clave, o PKCS#12).
fn private_key_for(cert: &str) -> String {
    let key = std::path::Path::new(cert).with_extension("key");
    if key.is_file() {
        key.to_string_lossy().to_string()
    } else {
        cert.to_string()
    }
}

/// `vpn.data` y `vpn.secrets` del perfil.
pub(crate) fn ike_vpn_maps(cfg: &IkeConfig) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut data: HashMap<String, String> =
        cfg.data_extra.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut secrets = HashMap::new();
    let mut put = |k: &str, v: &str| {
        if !v.is_empty() {
            data.insert(k.to_string(), v.to_string());
        }
    };
    put("address", cfg.gateway.trim());
    put("remote-identity", cfg.remote_id.trim());
    put("local-identity", cfg.local_id.trim());
    data.entry("virtual".to_string()).or_insert_with(|| "yes".to_string());
    data.insert("password-flags".to_string(), "0".to_string());
    let mut put = |k: &str, v: &str| {
        if !v.is_empty() {
            data.insert(k.to_string(), v.to_string());
        }
    };
    let secret = match (cfg.user_auth, cfg.machine_cert_auth) {
        (IkeUserAuth::None, false) => {
            put("method", "psk");
            cfg.psk.clone()
        }
        (IkeUserAuth::None, true) => {
            put("method", "key");
            put("usercert", &cfg.machine_cert);
            put("userkey", &private_key_for(&cfg.machine_cert));
            String::new()
        }
        (IkeUserAuth::Username, _) => {
            put("method", "eap");
            put("user", cfg.username.trim());
            put("certificate", &cfg.machine_cert);
            cfg.password.clone()
        }
        (IkeUserAuth::Certificate, _) => {
            put("method", "eap-tls");
            put("usercert", &cfg.user_cert);
            put("userkey", &private_key_for(&cfg.user_cert));
            put("certificate", &cfg.machine_cert);
            String::new()
        }
    };
    if !secret.is_empty() {
        secrets.insert("password".to_string(), secret);
    }
    (data, secrets)
}

fn validate_ike(cfg: &IkeConfig) -> Result<(), String> {
    validate_vpn_field(t("settings_vpn.validate_name"), &cfg.name, true)?;
    validate_vpn_field(t("settings_vpn.validate_server"), &cfg.gateway, false)?;
    validate_vpn_field(t("settings_vpn.validate_remote_id"), &cfg.remote_id, false)?;
    validate_vpn_field(t("settings_vpn.field_local_id"), &cfg.local_id, false)?;
    validate_vpn_field(t("settings_vpn.validate_user"), &cfg.username, false)?;
    validate_vpn_field(t("settings_vpn.validate_password"), &cfg.password, true)?;
    validate_vpn_field(t("settings_vpn.validate_psk"), &cfg.psk, true)?;
    validate_vpn_field(t("settings_vpn.field_certificate"), &cfg.user_cert, false)?;
    validate_vpn_field(t("settings_vpn.field_certificate"), &cfg.machine_cert, false)?;
    if cfg.name.trim().is_empty() || cfg.gateway.trim().is_empty() {
        return Err(t("settings_vpn.err_name_server_required").to_string());
    }
    if !cfg.combination_supported() {
        return Err(t("settings_vpn.ikev2_psk_with_user_unsupported").to_string());
    }
    if cfg.user_auth == IkeUserAuth::None && !cfg.machine_cert_auth && cfg.psk.chars().count() < MIN_PSK_LEN {
        return Err(tf("settings_vpn.ikev2_psk_too_short_body", &[("n", &MIN_PSK_LEN.to_string())]));
    }
    Ok(())
}

fn apply_ike_settings(settings: &mut NmSettings, cfg: &IkeConfig, uuid: &str, is_new: bool) -> Result<(), String> {
    let conn = settings.entry("connection".to_string()).or_default();
    conn.insert("id".into(), ov(cfg.name.trim())?);
    if is_new {
        conn.insert("type".into(), ov("vpn")?);
        conn.insert("uuid".into(), ov(uuid)?);
        conn.insert("autoconnect".into(), ov(false)?);
    }

    let (data, secrets) = ike_vpn_maps(cfg);
    let vpn = settings.entry("vpn".to_string()).or_default();
    vpn.insert("service-type".into(), ov(VpnProtocolKind::Ikev2.nm_vpn_service_type())?);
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

fn save_ike_config(cfg: &IkeConfig) -> Result<String, String> {
    validate_ike(cfg)?;
    save_nm_connection(cfg.uuid.as_deref(), |settings, uuid, is_new| {
        apply_ike_settings(settings, cfg, uuid, is_new)
    })
}

// ---------- Interfaz ----------

/// Abre el modal de una VPN IKEv2 existente (lee el perfil antes de mostrarlo).
pub(crate) fn open_ike_dialog(
    parent: &ApplicationWindow,
    uuid: &str,
    installed_plugins: &BTreeSet<String>,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let (tx, rx) = async_channel::bounded::<Result<IkeConfig, String>>(1);
    let uuid_r = uuid.to_string();
    std::thread::spawn(move || {
        let _ = tx.send_blocking(read_ike_config(&uuid_r));
    });
    let (parent, plugins, banner, reload) =
        (parent.clone(), installed_plugins.clone(), banner.clone(), trigger_reload.clone());
    glib::spawn_future_local(async move {
        match rx.recv().await {
            Ok(Ok(cfg)) => show_ike_dialog(&parent, cfg, &plugins, &banner, &reload),
            Ok(Err(err)) => {
                banner.set_label(&tf("settings_vpn.load_failed", &[("err", &err)]));
                banner.set_visible(true);
            }
            Err(_) => {}
        }
    });
}

/// Modal de una VPN IKEv2: nueva (`cfg.uuid == None`, botón «Crear») o existente («OK»).
pub(crate) fn show_ike_dialog(
    parent: &ApplicationWindow,
    cfg: IkeConfig,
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

    let kind = VpnProtocolKind::Ikev2;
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
    let (remote_row, remote_entry) =
        field_row(t("settings_vpn.field_remote_id"), required, &cfg.remote_id, false);
    let (local_row, local_entry) = field_row(t("settings_vpn.field_local_id"), "", &cfg.local_id, false);
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[server_row, remote_row, local_row]));

    let user_labels: Vec<&str> = IkeUserAuth::ALL.iter().map(|a| a.label()).collect();
    let user_auth = Select::new(&user_labels, cfg.user_auth.index());
    let (username_row, username_entry) =
        field_row(t("settings_vpn.auth_username"), required, &cfg.username, false);
    let (password_row, password_entry) =
        field_row(t("settings_vpn.auth_password"), "", &cfg.password, true);
    let user_cert = Rc::new(RefCell::new(cfg.user_cert.clone()));
    let (user_cert_row, _) = certificate_row(parent, &user_cert, refresh_ok.clone());

    let machine_auth = Select::new(
        &[t("settings_vpn.auth_shared_secret"), t("settings_vpn.auth_certificate")],
        u32::from(cfg.machine_cert_auth),
    );
    let (psk_row, psk_entry) = field_row(t("settings_vpn.auth_shared_secret"), required, &cfg.psk, true);
    let machine_cert = Rc::new(RefCell::new(cfg.machine_cert.clone()));
    let (machine_cert_row, _) = certificate_row(parent, &machine_cert, refresh_ok.clone());

    let unsupported_row = GtkBox::builder()
        .css_classes(["mui-row"])
        .build();
    unsupported_row.append(
        &Label::builder()
            .label(t("settings_vpn.ikev2_psk_with_user_unsupported"))
            .css_classes(["mui-row-subtitle"])
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .build(),
    );

    let auth_section = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).build();
    auth_section.append(&details_section_header(t("settings_vpn.section_authentication"), None));
    auth_section.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[
        list::row(
            t("settings_vpn.field_user_authentication"),
            None,
            user_auth.widget().upcast_ref::<gtk4::Widget>(),
        ),
        username_row.clone(),
        password_row.clone(),
        user_cert_row.clone(),
        list::row(
            t("settings_vpn.field_machine_authentication"),
            None,
            machine_auth.widget().upcast_ref::<gtk4::Widget>(),
        ),
        psk_row.clone(),
        machine_cert_row.clone(),
        unsupported_row.clone(),
    ]));
    page.append(&auth_section);
    stack.add_named(&page, Some("vpn"));

    let current_user_auth = {
        let ua = user_auth.clone();
        move || IkeUserAuth::ALL[ua.selected() as usize]
    };
    let sync_auth_rows = {
        let (ua, ma) = (current_user_auth.clone(), machine_auth.clone());
        move || {
            let user = ua();
            let machine_cert = ma.selected() == 1;
            username_row.set_visible(user == IkeUserAuth::Username);
            password_row.set_visible(user == IkeUserAuth::Username);
            user_cert_row.set_visible(user == IkeUserAuth::Certificate);
            psk_row.set_visible(!machine_cert);
            machine_cert_row.set_visible(machine_cert);
            unsupported_row.set_visible(user != IkeUserAuth::None && !machine_cert);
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

    // ---------- DNS y Proxies ----------
    let (dns_page, dns_list, search_list) = vpn_dns_page(&cfg.dns_servers, &cfg.dns_search);
    stack.add_named(&dns_page, Some("dns"));
    let proxy = vpn_proxy_page(&prefs, cfg.uuid.clone());
    stack.add_named(&proxy.page, Some("proxies"));

    let footer = vpn_modal_footer(&dialog, cfg.uuid.clone(), &ok_wrap, banner, trigger_reload);
    let (root, nav) = details_modal_layout(&nav_items, &stack, &footer);

    // «Crear» se activa con servidor, ID remoto y las credenciales que pide la combinación.
    *update_ok.borrow_mut() = Some({
        let (srv, rid, user, psk, ma, mc, uc, ua, ok_b, ok_w) = (
            server_entry.clone(),
            remote_entry.clone(),
            username_entry.clone(),
            psk_entry.clone(),
            machine_auth.clone(),
            machine_cert.clone(),
            user_cert.clone(),
            current_user_auth.clone(),
            ok_btn.clone(),
            ok_wrap.clone(),
        );
        Rc::new(move || {
            let machine_cert = ma.selected() == 1;
            let creds_ok = match ua() {
                IkeUserAuth::None if machine_cert => !mc.borrow().is_empty(),
                IkeUserAuth::None => !psk.text().is_empty(),
                IkeUserAuth::Username => machine_cert && !user.text().trim().is_empty(),
                IkeUserAuth::Certificate => machine_cert && !uc.borrow().is_empty(),
            };
            let ready = plugin_installed
                && !srv.text().trim().is_empty()
                && !rid.text().trim().is_empty()
                && creds_ok;
            ok_b.set_sensitive(ready);
            ok_w.set_sensitive(ready);
        })
    });
    refresh_ok();
    for e in [&server_entry, &remote_entry, &username_entry, &psk_entry] {
        let r = refresh_ok.clone();
        e.connect_changed(move |_| r());
    }

    // ---------- Guardar ----------
    let d_ok = dialog.clone();
    let (ban_ok, rel_ok, parent_ok) = (banner.clone(), trigger_reload.clone(), parent.clone());
    ok_btn.connect_clicked(move |_| {
        let new_cfg = IkeConfig {
            uuid: cfg.uuid.clone(),
            name: {
                let n = name_entry.text().trim().to_string();
                if n.is_empty() { t("settings_vpn.default_shown_name").to_string() } else { n }
            },
            gateway: server_entry.text().trim().to_string(),
            remote_id: remote_entry.text().trim().to_string(),
            local_id: local_entry.text().trim().to_string(),
            user_auth: current_user_auth(),
            username: username_entry.text().trim().to_string(),
            password: password_entry.text().to_string(),
            user_cert: user_cert.borrow().clone(),
            machine_cert_auth: machine_auth.selected() == 1,
            psk: psk_entry.text().to_string(),
            machine_cert: machine_cert.borrow().clone(),
            dns_servers: dns_list.values(),
            dns_search: search_list.values(),
            data_extra: cfg.data_extra.clone(),
        };
        // strongSwan rechaza secretos compartidos cortos: avisar antes de cerrar el modal.
        if new_cfg.user_auth == IkeUserAuth::None
            && !new_cfg.machine_cert_auth
            && new_cfg.psk.chars().count() < MIN_PSK_LEN
        {
            psk_entry.add_css_class("error");
            crate::mac_dialogs::show_mac_alert(
                &parent_ok,
                t("settings_vpn.ikev2_psk_too_short_title"),
                &tf("settings_vpn.ikev2_psk_too_short_body", &[("n", &MIN_PSK_LEN.to_string())]),
            );
            return;
        }
        if !proxy.validate() {
            if let Some((_, b)) = nav.borrow().get(2) {
                b.emit_clicked();
            }
            return;
        }
        let profile_prefs = VpnProfilePrefs { proxy: proxy.full_settings(), ..prefs.clone() };
        crate::close_attached_modal(&d_ok);
        let name = new_cfg.name.clone();
        spawn_vpn_save(&ban_ok, &rel_ok, &name, move || save_ike_config(&new_cfg), profile_prefs);
    });

    dialog.set_child(Some(&root));
    crate::present_attached_modal(&dialog, parent);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> IkeConfig {
        IkeConfig {
            name: "Oficina".into(),
            gateway: "vpn.example.com".into(),
            remote_id: "vpn.example.com".into(),
            local_id: "ana@example.com".into(),
            ..Default::default()
        }
    }

    #[test]
    fn maps_macos_combinations_to_strongswan_methods() {
        let mut cfg = base();
        cfg.psk = "x".repeat(MIN_PSK_LEN);
        let (data, secrets) = ike_vpn_maps(&cfg);
        assert_eq!(data["method"], "psk");
        assert_eq!(data["address"], "vpn.example.com");
        assert_eq!(data["remote-identity"], "vpn.example.com");
        assert_eq!(data["local-identity"], "ana@example.com");
        assert_eq!(data["virtual"], "yes");
        assert_eq!(secrets["password"], cfg.psk);
        validate_ike(&cfg).expect("válida");

        cfg.psk = "corto".into();
        assert!(validate_ike(&cfg).is_err());

        let eap = IkeConfig {
            user_auth: IkeUserAuth::Username,
            username: "ana".into(),
            password: "pw".into(),
            machine_cert_auth: true,
            machine_cert: "/etc/pki/ca.pem".into(),
            ..base()
        };
        let (data, secrets) = ike_vpn_maps(&eap);
        assert_eq!(data["method"], "eap");
        assert_eq!(data["user"], "ana");
        assert_eq!(data["certificate"], "/etc/pki/ca.pem");
        assert_eq!(secrets["password"], "pw");
        validate_ike(&eap).expect("válida");

        let tls = IkeConfig {
            user_auth: IkeUserAuth::Certificate,
            user_cert: "/home/ana/ana.p12".into(),
            machine_cert_auth: true,
            ..base()
        };
        let (data, secrets) = ike_vpn_maps(&tls);
        assert_eq!(data["method"], "eap-tls");
        assert_eq!(data["usercert"], "/home/ana/ana.p12");
        assert_eq!(data["userkey"], "/home/ana/ana.p12");
        assert!(!data.contains_key("certificate"));
        assert!(secrets.is_empty());

        // Secreto compartido + nombre de usuario: strongSwan no lo admite.
        let bad = IkeConfig { machine_cert_auth: false, ..eap };
        assert!(!bad.combination_supported());
        assert!(validate_ike(&bad).is_err());

        let mut settings = NmSettings::new();
        apply_ike_settings(&mut settings, &tls, "u-1", true).expect("ajustes");
        let ctxt = zbus::zvariant::serialized::Context::new_dbus(zbus::zvariant::LE, 0);
        zbus::zvariant::to_bytes(ctxt, &(settings,)).expect("serializa como a{sa{sv}}");
    }

    #[test]
    fn parses_strongswan_profile_from_nmcli() {
        let fields = "Oficina\n\
address = vpn.example.com, remote-identity = vpn.example.com, method = eap, user = ana, certificate = /etc/pki/ca.pem, virtual = yes, proposal = yes\n\
1.1.1.1\n\
corp.lan\n\
\n";
        let cfg = parse_ike_config("u-1", fields, "password = pw");
        assert_eq!(cfg.gateway, "vpn.example.com");
        assert_eq!(cfg.user_auth, IkeUserAuth::Username);
        assert_eq!(cfg.username, "ana");
        assert_eq!(cfg.password, "pw");
        assert!(cfg.machine_cert_auth);
        assert_eq!(cfg.machine_cert, "/etc/pki/ca.pem");
        assert_eq!(cfg.dns_servers, ["1.1.1.1"]);
        assert_eq!(cfg.dns_search, ["corp.lan"]);
        assert_eq!(cfg.data_extra.get("proposal").map(String::as_str), Some("yes"));
        assert_eq!(cfg.data_extra.get("virtual").map(String::as_str), Some("yes"));

        let psk = parse_ike_config("u-2", "VPN\naddress = a, method = psk\n", "password = 12345678901234567890");
        assert_eq!(psk.user_auth, IkeUserAuth::None);
        assert!(!psk.machine_cert_auth);
        assert_eq!(psk.psk, "12345678901234567890");
    }
}


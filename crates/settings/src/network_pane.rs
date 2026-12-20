use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, DropDown, Entry, Image, Label,
    Orientation, Overlay, PolicyType, Popover, ScrolledWindow, StringList,
};
use malus_de_common::mac_switch::MacSwitch as Switch;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use crate::wifi_pane::{
    build_squircle_chevron_menu_button, detail_kv_row, make_help_circle_button,
    details_card, details_control_row, make_popover_menu_row, make_squircle_badge, make_squircle_button, make_squircle_colored_badge,
    wrap_squircle_card, MacSelect, WIFI_BADGE_SQUIRCLE_RADIUS, WIFI_CARD_SQUIRCLE_RADIUS,
};

const FIREWALL_BADGE_TOP: (f64, f64, f64) = (0.988, 0.584, 0.129);
const FIREWALL_BADGE_BOT: (f64, f64, f64) = (0.945, 0.459, 0.039);
const GRAY_BADGE_TOP: (f64, f64, f64) = (0.612, 0.620, 0.647);
const GRAY_BADGE_BOT: (f64, f64, f64) = (0.486, 0.494, 0.522);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceDotState {
    Connected,
    Pending,
    Disconnected,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkServiceEntry {
    pub id: String,
    pub display_name: String,
    pub device: String,
    pub dev_type: String,
    pub connection_name: String,
    pub state_raw: String,
    pub dot: ServiceDotState,
    pub status_label: String,
    pub icon_name: String,
    pub hwaddr: String,
    pub ipv4: Vec<String>,
    pub gateway: String,
    pub dns: Vec<String>,
    pub route_metric: Option<i32>,
    pub autoconnect: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FirewallAppAction {
    Allow,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallAppRule {
    pub app_name: String,
    pub service_or_port: String,
    pub action: FirewallAppAction,
    pub is_custom_binary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirewallPreferences {
    /// «Permitir automáticamente que el software integrado reciba conexiones entrantes»: mantiene
    /// abiertos los servicios y puertos que la zona de Fedora trae de serie (su XML en
    /// /usr/lib/firewalld/zones) y los oculta de la lista. El nombre se conserva por
    /// compatibilidad con firewall-settings.toml.
    pub allow_builtin_signed: bool,
    /// Zona anterior antes de activar "Bloquear todas las conexiones entrantes" (ej. FedoraWorkstation / public).
    pub previous_zone: String,
    pub custom_rules: Vec<FirewallAppRule>,
}

impl Default for FirewallPreferences {
    fn default() -> Self {
        Self {
            allow_builtin_signed: true,
            previous_zone: "public".to_string(),
            custom_rules: Vec::new(),
        }
    }
}

impl FirewallPreferences {
    fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/firewall-settings.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(parsed) = toml::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(raw) = toml::to_string_pretty(self) {
            let _ = std::fs::write(path, raw);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkLocationsConfig {
    pub active_location: String,
    pub locations: Vec<String>,
}

impl Default for NetworkLocationsConfig {
    fn default() -> Self {
        Self {
            active_location: "Automática".to_string(),
            locations: vec![
                "Automática".to_string(),
                "Casa".to_string(),
                "Oficina".to_string(),
            ],
        }
    }
}

impl NetworkLocationsConfig {
    fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/network-locations.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(parsed) = toml::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(raw) = toml::to_string_pretty(self) {
            let _ = std::fs::write(path, raw);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FirewallSnapshot {
    pub firewalld_available: bool,
    pub active: bool,
    pub active_zone: String,
    pub block_all_incoming: bool,
    pub stealth_mode: bool,
    pub open_services: Vec<String>,
    pub open_ports: Vec<String>,
    pub merged_rules: Vec<FirewallAppRule>,
    /// `true` si zona, servicios, puertos y modo encubierto vienen de firewalld. Leerlos exige
    /// la contraseña de un administrador con la política de servidor de Fedora, así que sólo se
    /// consultan al abrir «Opciones…» (o tras aplicar cambios), no al abrir el panel.
    pub details_known: bool,
}

/// Configuración de firewalld leída como administrador (zona, servicios, puertos, ICMP).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FirewallDetails {
    pub zone: String,
    pub services: Vec<String>,
    pub ports: Vec<String>,
    pub icmp_blocked: bool,
}

/// Última configuración leída en esta sesión de Ajustes: el panel la reutiliza en cada
/// refresco sin volver a pedir la contraseña.
static FIREWALL_DETAILS_CACHE: std::sync::Mutex<Option<FirewallDetails>> =
    std::sync::Mutex::new(None);

/// Script estático que imprime la configuración de firewalld en bloques separados por `@@`.
const FIREWALL_DETAILS_SCRIPT: &str = r#"firewall-cmd --get-default-zone
echo @@
firewall-cmd --list-services
echo @@
firewall-cmd --list-ports
echo @@
if firewall-cmd --query-icmp-block=echo-request >/dev/null 2>&1; then echo yes; else echo no; fi
"#;
/// Marca que separa la salida del lote de cambios de la configuración resultante.
const FIREWALL_DETAILS_MARKER: &str = "@@MALUS-FIREWALL-DETAILS@@";

pub(crate) fn parse_firewall_details(out: &str) -> Option<FirewallDetails> {
    // Bloques separados por líneas «@@»; se toleran `\r`, espacios y avisos previos del shell.
    let mut blocks: Vec<Vec<&str>> = vec![Vec::new()];
    for line in out.lines() {
        let line = line.trim();
        if line == "@@" {
            blocks.push(Vec::new());
        } else if !line.is_empty() {
            blocks.last_mut()?.push(line);
        }
    }
    if blocks.len() != 4 {
        return None;
    }
    let words = |b: &[&str]| {
        b.iter()
            .flat_map(|l| l.split_whitespace())
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    };
    // La zona es la última línea del primer bloque (una sola palabra válida).
    let zone = blocks[0].last()?.to_string();
    if !is_valid_firewall_name(&zone) {
        return None;
    }
    Some(FirewallDetails {
        zone,
        services: words(&blocks[1]),
        ports: words(&blocks[2]),
        icmp_blocked: blocks[3].last().is_some_and(|l| *l == "yes"),
    })
}

fn store_firewall_details(details: Option<FirewallDetails>) {
    if let Ok(mut cache) = FIREWALL_DETAILS_CACHE.lock() {
        *cache = details;
    }
}

fn cached_firewall_details() -> Option<FirewallDetails> {
    FIREWALL_DETAILS_CACHE.lock().ok().and_then(|c| c.clone())
}

fn pkexec_error(stderr: &[u8]) -> String {
    let err = String::from_utf8_lossy(stderr).trim().to_string();
    if err.is_empty() {
        t("settings_network.err_cancelled_or_denied").to_string()
    } else {
        err
    }
}

/// Lee zona, servicios, puertos y modo encubierto con un único `pkexec` (una sola contraseña).
fn read_firewall_details_privileged() -> Result<FirewallDetails, String> {
    let out = Command::new("pkexec")
        .args(["sh", "-c", FIREWALL_DETAILS_SCRIPT, "malus-firewall-details"])
        .output()
        .map_err(|e| format!("pkexec: {e}"))?;
    if !out.status.success() {
        return Err(pkexec_error(&out.stderr));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_firewall_details(&stdout).ok_or_else(|| {
        let raw = format!("{} {}", stdout.trim(), String::from_utf8_lossy(&out.stderr).trim());
        let raw: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let raw: String = raw.chars().take(200).collect();
        eprintln!("[settings] salida de firewall-cmd no reconocida: {raw}");
        format!("{} ({raw})", t("settings_network.err_firewall_read"))
    })
}

/// Lee zona, servicios, puertos y modo encubierto por D-Bus. Las consultas en tiempo de
/// ejecución de firewalld usan la acción `org.fedoraproject.FirewallD1.info`, que polkit permite
/// sin contraseña incluso con la política de servidor de Fedora (`firewall-cmd` en cambio lee la
/// configuración permanente y pide la de un administrador). Aplicar cambios termina con
/// `firewall-cmd --reload`, así que lo que hay en ejecución coincide con lo guardado.
fn read_firewall_details_dbus() -> Result<FirewallDetails, String> {
    const ZONE: &str = "org.fedoraproject.FirewallD1.zone";
    let conn = zbus::blocking::Connection::system().map_err(|e| e.to_string())?;
    let zone: String = firewalld_call(&conn, "org.fedoraproject.FirewallD1", "getDefaultZone", &())?;
    if !is_valid_firewall_name(&zone) {
        return Err(t("settings_network.err_firewall_read").to_string());
    }
    let z = zone.as_str();
    let services: Vec<String> = firewalld_call(&conn, ZONE, "getServices", &(z,))?;
    let ports: Vec<Vec<String>> = firewalld_call(&conn, ZONE, "getPorts", &(z,))?;
    let icmp_blocked: bool = firewalld_call(&conn, ZONE, "queryIcmpBlock", &(z, "echo-request"))?;
    Ok(FirewallDetails {
        zone,
        services,
        ports: ports
            .into_iter()
            .filter_map(|p| match p.as_slice() {
                [port, proto] => Some(format!("{port}/{proto}")),
                _ => None,
            })
            .collect(),
        icmp_blocked,
    })
}

fn firewalld_call<B, R>(
    conn: &zbus::blocking::Connection,
    iface: &str,
    method: &str,
    body: &B,
) -> Result<R, String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: serde::de::DeserializeOwned + zbus::zvariant::Type,
{
    conn.call_method(
        Some("org.fedoraproject.FirewallD1"),
        "/org/fedoraproject/FirewallD1",
        Some(iface),
        method,
        body,
    )
    .and_then(|reply| reply.body().deserialize::<R>())
    .map_err(|e| format!("firewalld {method}: {e}"))
}

/// Aplica a la instantánea la configuración leída como administrador.
fn apply_firewall_details(fw: &mut FirewallSnapshot, d: &FirewallDetails) {
    fw.active_zone = d.zone.clone();
    fw.block_all_incoming = d.zone == "block" || d.zone == "drop";
    fw.open_services = d.services.clone();
    fw.open_ports = d.ports.clone();
    fw.stealth_mode = fw.stealth_mode || d.icmp_blocked;
    fw.details_known = true;
}

#[derive(Debug, Clone)]
pub struct NetworkOverviewSnapshot {
    pub nm_available: bool,
    pub wifi_dot: ServiceDotState,
    pub wifi_status: String,
    pub firewall: FirewallSnapshot,
    pub other_services: Vec<NetworkServiceEntry>,
}

impl Default for NetworkOverviewSnapshot {
    fn default() -> Self {
        Self {
            nm_available: false,
            wifi_dot: ServiceDotState::Unavailable,
            wifi_status: "Desactivado".to_string(),
            firewall: FirewallSnapshot::default(),
            other_services: Vec::new(),
        }
    }
}

/// Crea tanto el panel principal de "Red" (`Red00.png`) como el subpanel "Firewall" (`Red01.png`..`Red03.png`).
/// Devolver ambos permite navegar con `< | >` en la cabecera de Ajustes igual que en macOS.
pub fn create_network_panes(
    parent_window: &ApplicationWindow,
    open_wifi: Rc<dyn Fn()>,
    open_firewall: Rc<dyn Fn()>,
) -> (
    (ScrolledWindow, Rc<dyn Fn()>),
    (ScrolledWindow, Rc<dyn Fn()>),
) {
    let latest_snap = Rc::new(RefCell::new(NetworkOverviewSnapshot::default()));
    let reload_lock = Rc::new(Cell::new(false));

    // =========================================================
    // 1. Vista principal "Red" (assets/screenshots/Red00.png)
    // =========================================================
    let net_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .build();

    let net_pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .css_classes(["wifi-content-pane"])
        .valign(Align::Start)
        .vexpand(false)
        .build();

    let net_banner = Label::builder()
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    net_pane.append(&net_banner);

    // Tarjeta 1: Wi-Fi -> navega a panel Wi-Fi
    let (wifi_row_btn, wifi_dot_lbl, wifi_sub_lbl) = build_nav_service_card_row(
        make_squircle_badge(
            32,
            "network-wireless-symbolic",
            17,
            WIFI_BADGE_SQUIRCLE_RADIUS,
        ),
        t("settings_network.wifi_title"),
        t("settings_network.status_connected"),
        ServiceDotState::Connected,
    );
    let open_wifi_c = open_wifi.clone();
    wifi_row_btn.connect_clicked(move |_| open_wifi_c());
    let wifi_card_box = GtkBox::builder().orientation(Orientation::Vertical).build();
    wifi_card_box.append(&wifi_row_btn);
    net_pane.append(&wrap_squircle_card(
        &wifi_card_box,
        WIFI_CARD_SQUIRCLE_RADIUS,
    ));

    // Tarjeta 2: Firewall -> navega a subvista Firewall
    let (fw_row_btn, fw_dot_lbl, fw_sub_lbl) = build_nav_service_card_row(
        make_squircle_colored_badge(
            32,
            "security-high-symbolic",
            17,
            WIFI_BADGE_SQUIRCLE_RADIUS,
            FIREWALL_BADGE_TOP,
            FIREWALL_BADGE_BOT,
        ),
        t("settings_network.firewall_title"),
        t("settings_network.status_active"),
        ServiceDotState::Connected,
    );
    let open_fw_c = open_firewall.clone();
    fw_row_btn.connect_clicked(move |_| open_fw_c());
    let fw_card_box = GtkBox::builder().orientation(Orientation::Vertical).build();
    fw_card_box.append(&fw_row_btn);
    net_pane.append(&wrap_squircle_card(&fw_card_box, WIFI_CARD_SQUIRCLE_RADIUS));

    // Sección "Otros servicios"
    let other_title = Label::builder()
        .label(t("settings_network.other_services"))
        .css_classes(["wifi-section-title"])
        .xalign(0.0)
        .margin_top(6)
        .build();
    net_pane.append(&other_title);

    let other_list_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();
    net_pane.append(&wrap_squircle_card(
        &other_list_box,
        WIFI_CARD_SQUIRCLE_RADIUS,
    ));

    // Fila inferior derecha: [ ••• ⌄ ] [ ? ]
    let bottom_actions = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .margin_top(2)
        .build();

    let (more_pill_wrap, more_menu_btn) =
        build_squircle_chevron_menu_button("view-more-symbolic", t("settings_network.service_actions_tooltip"));
    bottom_actions.append(&more_pill_wrap);

    let (net_help_wrap, net_help_btn) = make_help_circle_button(t("settings_network.help_tooltip"));
    let net_help_pop = build_help_popover(
        t("settings_network.help_title"),
        t("settings_network.help_body"),
    );
    net_help_btn.set_popover(Some(&net_help_pop));
    bottom_actions.append(&net_help_wrap);
    net_pane.append(&bottom_actions);
    net_scroll.set_child(Some(&net_pane));

    // =========================================================
    // 2. Subvista "Firewall" (assets/screenshots/Red01.png)
    // =========================================================
    let fw_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .build();

    let fw_pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .css_classes(["wifi-content-pane"])
        .valign(Align::Start)
        .vexpand(false)
        .build();

    let fw_status_banner = Label::builder()
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    fw_pane.append(&fw_status_banner);

    let fw_hero_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();

    let fw_top_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();

    let fw_hero_badge = make_squircle_colored_badge(
        34,
        "security-high-symbolic",
        18,
        WIFI_BADGE_SQUIRCLE_RADIUS,
        FIREWALL_BADGE_TOP,
        FIREWALL_BADGE_BOT,
    );
    let fw_text_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .build();
    let fw_hero_title = Label::builder()
        .label(t("settings_network.firewall_title"))
        .css_classes(["card-section-title"])
        .xalign(0.0)
        .build();
    let fw_hero_desc = Label::builder()
        .label(t("settings_network.fw_hero_active_desc"))
        .css_classes(["card-section-sub"])
        .wrap(true)
        .xalign(0.0)
        .build();
    fw_text_col.append(&fw_hero_title);
    fw_text_col.append(&fw_hero_desc);

    let fw_switch = Switch::builder()
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();

    fw_top_row.append(&fw_hero_badge);
    fw_top_row.append(&fw_text_col);
    fw_top_row.append(&*fw_switch);
    fw_hero_card.append(&fw_top_row);

    let fw_sep = GtkBox::builder().css_classes(["wifi-hairline-sep"]).build();
    fw_hero_card.append(&fw_sep);

    let fw_warn_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .build();
    let fw_warn_icon = Image::builder()
        .icon_name("dialog-warning-symbolic")
        .pixel_size(15)
        .valign(Align::Start)
        .margin_top(2)
        .css_classes(["net-warn-icon"])
        .build();
    let fw_warn_lbl = Label::builder()
        .label(t("settings_network.fw_checking_status"))
        .css_classes(["card-section-sub"])
        .wrap(true)
        .xalign(0.0)
        .hexpand(true)
        .build();
    fw_warn_row.append(&fw_warn_icon);
    fw_warn_row.append(&fw_warn_lbl);
    fw_hero_card.append(&fw_warn_row);

    fw_pane.append(&wrap_squircle_card(
        &fw_hero_card,
        WIFI_CARD_SQUIRCLE_RADIUS,
    ));

    // Botones "Opciones..." y "?" bajo la tarjeta del Firewall (Red01.png)
    let fw_actions = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .margin_top(2)
        .build();

    let (fw_opt_wrap, fw_opt_btn) = make_squircle_button(t("settings_network.fw_options_button"), false, None);
    fw_actions.append(&fw_opt_wrap);

    let (fw_help_wrap, fw_help_btn) = make_help_circle_button(t("settings_network.fw_help_tooltip"));
    let fw_help_pop = build_help_popover(
        t("settings_network.fw_help_title"),
        t("settings_network.fw_help_body"),
    );
    fw_help_btn.set_popover(Some(&fw_help_pop));
    fw_actions.append(&fw_help_wrap);

    fw_pane.append(&fw_actions);
    fw_scroll.set_child(Some(&fw_pane));

    // =========================================================
    // 3. Sincronización de estado y callbacks compartidos
    // =========================================================
    let syncing_fw_switch = Rc::new(Cell::new(false));
    let trigger_reload: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    let run_reload: Rc<dyn Fn()> = {
        let snap_ref = latest_snap.clone();
        let lock_c = reload_lock.clone();
        let win_c = parent_window.clone();
        let net_ban = net_banner.clone();
        let fw_ban = fw_status_banner.clone();
        let wifi_dot_c = wifi_dot_lbl.clone();
        let wifi_sub_c = wifi_sub_lbl.clone();
        let fw_dot_c = fw_dot_lbl.clone();
        let fw_sub_c = fw_sub_lbl.clone();
        let other_box_c = other_list_box.clone();
        let fw_desc_c = fw_hero_desc.clone();
        let fw_sw_c = fw_switch.clone();
        let fw_sync_c = syncing_fw_switch.clone();
        let fw_warn_ico_c = fw_warn_icon.clone();
        let fw_warn_lbl_c = fw_warn_lbl.clone();
        let fw_opt_btn_c = fw_opt_btn.clone();
        let trig_ref = trigger_reload.clone();

        Rc::new(move || {
            if lock_c.replace(true) {
                return;
            }
            let (tx, rx) = async_channel::bounded::<NetworkOverviewSnapshot>(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(collect_network_snapshot());
            });

            let snap_c = snap_ref.clone();
            let lock_done = lock_c.clone();
            let win_d = win_c.clone();
            let net_ban_d = net_ban.clone();
            let fw_ban_d = fw_ban.clone();
            let wifi_dot_d = wifi_dot_c.clone();
            let wifi_sub_d = wifi_sub_c.clone();
            let fw_dot_d = fw_dot_c.clone();
            let fw_sub_d = fw_sub_c.clone();
            let other_box_d = other_box_c.clone();
            let fw_desc_d = fw_desc_c.clone();
            let fw_sw_d = fw_sw_c.clone();
            let fw_sync_d = fw_sync_c.clone();
            let fw_warn_ico_d = fw_warn_ico_c.clone();
            let fw_warn_lbl_d = fw_warn_lbl_c.clone();
            let fw_opt_btn_d = fw_opt_btn_c.clone();
            let trig_d = trig_ref.clone();

            glib::spawn_future_local(async move {
                if let Ok(snapshot) = rx.recv().await {
                    *snap_c.borrow_mut() = snapshot.clone();

                    if !snapshot.nm_available {
                        net_ban_d.set_label(
                            t("settings_network.nm_unavailable"),
                        );
                        net_ban_d.set_visible(true);
                    } else {
                        net_ban_d.set_visible(false);
                    }

                    apply_dot_style(&wifi_dot_d, snapshot.wifi_dot);
                    wifi_sub_d.set_label(&snapshot.wifi_status);

                    let (fw_dot, fw_text) = if !snapshot.firewall.firewalld_available {
                        (ServiceDotState::Unavailable, t("settings_network.status_unavailable").to_string())
                    } else if snapshot.firewall.active {
                        (ServiceDotState::Connected, t("settings_network.status_active").to_string())
                    } else {
                        (ServiceDotState::Disconnected, t("settings_network.status_inactive").to_string())
                    };
                    apply_dot_style(&fw_dot_d, fw_dot);
                    fw_sub_d.set_label(&fw_text);

                    let reload_cb: Rc<dyn Fn()> = Rc::new({
                        let t = trig_d.clone();
                        move || {
                            if let Some(cb) = t.borrow().as_ref() {
                                cb();
                            }
                        }
                    });
                    populate_other_services_card(
                        &other_box_d,
                        &snapshot.other_services,
                        &win_d,
                        &net_ban_d,
                        &reload_cb,
                    );

                    fw_sync_d.set(true);
                    fw_sw_d.set_active(snapshot.firewall.active);
                    fw_sw_d.set_sensitive(snapshot.firewall.firewalld_available);
                    fw_sync_d.set(false);
                    fw_opt_btn_d.set_sensitive(snapshot.firewall.firewalld_available);

                    if !snapshot.firewall.firewalld_available {
                        fw_desc_d.set_label(
                            t("settings_network.fw_hero_unavailable_desc"),
                        );
                        fw_warn_ico_d.set_icon_name(Some("dialog-information-symbolic"));
                        fw_warn_ico_d.remove_css_class("net-warn-icon");
                        fw_warn_lbl_d.set_label(
                            t("settings_network.fw_unavailable_hint"),
                        );
                        fw_ban_d.set_visible(false);
                    } else if snapshot.firewall.active {
                        fw_desc_d.set_label(
                            t("settings_network.fw_hero_active_desc"),
                        );
                        if !snapshot.firewall.details_known {
                            fw_warn_ico_d.set_icon_name(Some("dialog-information-symbolic"));
                            fw_warn_ico_d.remove_css_class("net-warn-icon");
                            fw_warn_lbl_d.set_label(t("settings_network.fw_details_locked"));
                        } else if snapshot.firewall.block_all_incoming {
                            fw_warn_ico_d.set_icon_name(Some("dialog-warning-symbolic"));
                            fw_warn_ico_d.add_css_class("net-warn-icon");
                            fw_warn_lbl_d.set_label(
                                t("settings_network.fw_block_all_warning"),
                            );
                        } else {
                            fw_warn_ico_d.set_icon_name(Some("dialog-information-symbolic"));
                            fw_warn_ico_d.remove_css_class("net-warn-icon");
                            let summary_key = if snapshot.firewall.stealth_mode {
                                "settings_network.fw_zone_summary_stealth"
                            } else {
                                "settings_network.fw_zone_summary"
                            };
                            fw_warn_lbl_d.set_label(&tf(
                                summary_key,
                                &[
                                    ("zone", &snapshot.firewall.active_zone),
                                    ("services", &snapshot.firewall.open_services.len().to_string()),
                                    ("ports", &snapshot.firewall.open_ports.len().to_string()),
                                ],
                            ));
                        }
                    } else {
                        fw_desc_d.set_label(
                            t("settings_network.fw_hero_inactive_desc"),
                        );
                        fw_warn_ico_d.set_icon_name(Some("dialog-warning-symbolic"));
                        fw_warn_ico_d.add_css_class("net-warn-icon");
                        fw_warn_lbl_d.set_label(
                            t("settings_network.fw_inactive_hint"),
                        );
                    }
                }
                lock_done.set(false);
            });
        })
    };

    *trigger_reload.borrow_mut() = Some(run_reload.clone());

    // Conectar menú [••• ⌄] de Red00.png
    {
        let pop =
            build_network_actions_popover(parent_window, &latest_snap, &net_banner, &run_reload);
        more_menu_btn.set_popover(Some(&pop));
    }

    // Conectar switch principal de Firewall (Red01.png)
    {
        let sync_c = syncing_fw_switch.clone();
        let ban_c = fw_status_banner.clone();
        let rel_c = run_reload.clone();
        fw_switch.connect_state_set(move |sw, enabled| {
            if sync_c.get() {
                return glib::Propagation::Proceed;
            }
            sw.set_sensitive(false);
            ban_c.set_label(if enabled {
                t("settings_network.fw_enabling")
            } else {
                t("settings_network.fw_disabling")
            });
            ban_c.set_visible(true);

            let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
            std::thread::spawn(move || {
                let res = set_firewalld_enabled(enabled);
                let _ = tx.send_blocking(res);
            });

            let sw_done = sw.clone();
            let ban_done = ban_c.clone();
            let rel_done = rel_c.clone();
            let sync_done = sync_c.clone();
            glib::spawn_future_local(async move {
                match rx.recv().await {
                    Ok(Ok(())) => ban_done.set_visible(false),
                    Ok(Err(err)) => {
                        ban_done.set_label(&tf("settings_network.fw_toggle_failed", &[("err", &err)]));
                        ban_done.set_visible(true);
                        sync_done.set(true);
                        sw_done.set_active(!enabled);
                        sync_done.set(false);
                    }
                    Err(_) => ban_done.set_visible(false),
                }
                sw_done.set_sensitive(true);
                rel_done();
            });
            glib::Propagation::Proceed
        });
    }

    // Botón "Opciones..." -> modal Red02.png
    {
        let win_c = parent_window.clone();
        let snap_c = latest_snap.clone();
        let ban_c = fw_status_banner.clone();
        let rel_c = run_reload.clone();
        fw_opt_btn.connect_clicked(move |btn| {
            let snap = snap_c.borrow().firewall.clone();
            // La configuración ya se leyó sin contraseña: la contraseña sólo se pide al aplicar.
            if !snap.active || snap.details_known {
                show_firewall_options_dialog(&win_c, &snap, &ban_c, &rel_c);
                return;
            }
            // Una sola contraseña para leer la configuración actual antes de mostrarla.
            btn.set_sensitive(false);
            let (tx, rx) = async_channel::bounded::<Result<FirewallDetails, String>>(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(read_firewall_details_privileged());
            });
            let (btn, win, ban, rel) = (btn.clone(), win_c.clone(), ban_c.clone(), rel_c.clone());
            glib::spawn_future_local(async move {
                let res = rx.recv().await.unwrap_or_else(|e| Err(e.to_string()));
                btn.set_sensitive(true);
                match res {
                    Ok(details) => {
                        store_firewall_details(Some(details.clone()));
                        let mut snap = snap;
                        apply_firewall_details(&mut snap, &details);
                        let prefs = FirewallPreferences::load();
                        snap.merged_rules = merge_firewall_rules(
                            &snap.open_services,
                            &snap.open_ports,
                            &prefs.custom_rules,
                        );
                        ban.set_visible(false);
                        show_firewall_options_dialog(&win, &snap, &ban, &rel);
                        rel();
                    }
                    Err(err) => {
                        ban.set_label(&err);
                        ban.set_visible(true);
                    }
                }
            });
        });
    }

    let net_refresh: Rc<dyn Fn()> = run_reload.clone();
    let fw_refresh: Rc<dyn Fn()> = run_reload;
    ((net_scroll, net_refresh), (fw_scroll, fw_refresh))
}

fn build_nav_service_card_row(
    badge: Overlay,
    title: &str,
    subtitle: &str,
    dot: ServiceDotState,
) -> (Button, Label, Label) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .build();

    let text_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    let title_lbl = Label::builder()
        .label(title)
        .css_classes(["wifi-row-title"])
        .xalign(0.0)
        .build();

    let sub_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();
    let dot_lbl = Label::builder().label("●").valign(Align::Center).build();
    apply_dot_style(&dot_lbl, dot);
    let sub_lbl = Label::builder()
        .label(subtitle)
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    sub_row.append(&dot_lbl);
    sub_row.append(&sub_lbl);

    text_col.append(&title_lbl);
    text_col.append(&sub_row);

    let chev = Image::builder()
        .icon_name("go-next-symbolic")
        .pixel_size(14)
        .css_classes(["net-row-chevron"])
        .valign(Align::Center)
        .build();

    badge.set_valign(Align::Center);
    row.append(&badge);
    row.append(&text_col);
    row.append(&chev);

    let btn = Button::builder()
        .child(&row)
        .css_classes(["net-service-row"])
        .has_frame(false)
        .hexpand(true)
        .build();

    (btn, dot_lbl, sub_lbl)
}

fn apply_dot_style(lbl: &Label, state: ServiceDotState) {
    for cls in [
        "net-dot-green",
        "net-dot-amber",
        "net-dot-red",
        "net-dot-gray",
    ] {
        lbl.remove_css_class(cls);
    }
    let cls = match state {
        ServiceDotState::Connected => "net-dot-green",
        ServiceDotState::Pending => "net-dot-amber",
        ServiceDotState::Disconnected => "net-dot-red",
        ServiceDotState::Unavailable => "net-dot-gray",
    };
    lbl.add_css_class(cls);
}

fn populate_other_services_card(
    container: &GtkBox,
    services: &[NetworkServiceEntry],
    parent_window: &ApplicationWindow,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }

    if services.is_empty() {
        let empty = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            .css_classes(["wifi-pref-row"])
            .build();
        let badge = make_squircle_colored_badge(
            32,
            "thunderbolt-symbolic",
            17,
            WIFI_BADGE_SQUIRCLE_RADIUS,
            GRAY_BADGE_TOP,
            GRAY_BADGE_BOT,
        );
        badge.set_valign(Align::Center);
        let text_col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(Align::Center)
            .build();
        text_col.append(
            &Label::builder()
                .label(t("settings_network.no_other_services_title"))
                .css_classes(["wifi-row-title"])
                .xalign(0.0)
                .build(),
        );
        text_col.append(
            &Label::builder()
                .label(t("settings_network.no_other_services_sub"))
                .css_classes(["card-section-sub"])
                .wrap(true)
                .xalign(0.0)
                .build(),
        );
        empty.append(&badge);
        empty.append(&text_col);
        container.append(&empty);
        return;
    }

    for (idx, svc) in services.iter().enumerate() {
        if idx > 0 {
            container.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        let (top_rgb, bot_rgb) = match svc.dot {
            ServiceDotState::Connected => ((0.259, 0.565, 0.976), (0.235, 0.518, 0.949)),
            _ => (GRAY_BADGE_TOP, GRAY_BADGE_BOT),
        };
        let badge = make_squircle_colored_badge(
            32,
            &svc.icon_name,
            17,
            WIFI_BADGE_SQUIRCLE_RADIUS,
            top_rgb,
            bot_rgb,
        );
        let (row_btn, _, _) =
            build_nav_service_card_row(badge, &svc.display_name, &svc.status_label, svc.dot);
        let svc_c = svc.clone();
        let win_c = parent_window.clone();
        let ban_c = banner.clone();
        let rel_c = trigger_reload.clone();
        row_btn.connect_clicked(move |_| {
            show_service_details_dialog(&win_c, &svc_c, &ban_c, &rel_c);
        });
        container.append(&row_btn);
    }
}

fn build_network_actions_popover(
    parent_window: &ApplicationWindow,
    latest_snap: &Rc<RefCell<NetworkOverviewSnapshot>>,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) -> Popover {
    let popover = Popover::builder()
        .has_arrow(false)
        .css_classes(["wifi-macos-popover"])
        .build();
    let menu_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .margin_top(4)
        .margin_bottom(4)
        .margin_start(4)
        .margin_end(4)
        .build();

    let (add_wrap, add_btn) = make_popover_menu_row(None, t("settings_network.menu_add_service"));
    let (order_wrap, order_btn) = make_popover_menu_row(None, t("settings_network.menu_set_service_order"));
    let (loc_wrap, loc_btn) = make_popover_menu_row(None, t("settings_network.menu_locations"));

    let pop1 = popover.clone();
    let win1 = parent_window.clone();
    let ban1 = banner.clone();
    let rel1 = trigger_reload.clone();
    add_btn.connect_clicked(move |_| {
        pop1.popdown();
        show_add_service_dialog(&win1, &ban1, &rel1);
    });

    let pop2 = popover.clone();
    let win2 = parent_window.clone();
    let snap2 = latest_snap.clone();
    let ban2 = banner.clone();
    let rel2 = trigger_reload.clone();
    order_btn.connect_clicked(move |_| {
        pop2.popdown();
        let services = snap2.borrow().other_services.clone();
        show_service_order_dialog(&win2, &services, &ban2, &rel2);
    });

    let pop3 = popover.clone();
    let win3 = parent_window.clone();
    loc_btn.connect_clicked(move |_| {
        pop3.popdown();
        show_locations_dialog(&win3);
    });

    menu_box.append(&add_wrap);
    menu_box.append(&order_wrap);
    menu_box.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    menu_box.append(&loc_wrap);

    popover.set_child(Some(&menu_box));
    popover
}

fn build_help_popover(title: &str, body: &str) -> Popover {
    let pop = Popover::builder()
        .has_arrow(false)
        .css_classes(["wifi-macos-popover"])
        .build();
    let box_inner = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .width_request(280)
        .build();
    box_inner.append(
        &Label::builder()
            .label(title)
            .css_classes(["card-section-title"])
            .xalign(0.0)
            .build(),
    );
    box_inner.append(
        &Label::builder()
            .label(body)
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    pop.set_child(Some(&box_inner));
    pop
}

fn attach_scrim_lifecycle(dialog: &gtk4::Window, parent: &ApplicationWindow) {
    crate::set_modal_scrim_visible(parent, true);
    let p1 = parent.clone();
    dialog.connect_close_request(move |_| {
        crate::set_modal_scrim_visible(&p1, false);
        glib::Propagation::Proceed
    });
    let p2 = parent.clone();
    dialog.connect_destroy(move |_| {
        crate::set_modal_scrim_visible(&p2, false);
    });
}

fn show_service_details_dialog(
    parent: &ApplicationWindow,
    svc: &NetworkServiceEntry,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(&svc.display_name)
        .default_width(410)
        .build();
    attach_scrim_lifecycle(&dialog, parent);

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();
    card.append(&detail_kv_row(t("settings_network.field_service"), &svc.display_name));
    card.append(&detail_kv_row(
        t("settings_network.field_interface"),
        if svc.device.is_empty() {
            t("settings_network.interface_virtual_unassigned")
        } else {
            &svc.device
        },
    ));
    card.append(&detail_kv_row(t("settings_network.field_type"), &svc.dev_type));
    card.append(&detail_kv_row(t("settings_network.field_state"), &svc.status_label));
    if !svc.hwaddr.is_empty() {
        card.append(&detail_kv_row(t("settings_network.field_mac_address"), &svc.hwaddr));
    }
    if !svc.ipv4.is_empty() {
        card.append(&detail_kv_row(t("settings_network.field_ipv4"), &svc.ipv4.join(", ")));
    }
    if !svc.gateway.is_empty() {
        card.append(&detail_kv_row(t("settings_network.field_router"), &svc.gateway));
    }
    if !svc.dns.is_empty() {
        card.append(&detail_kv_row(t("settings_network.field_dns"), &svc.dns.join(", ")));
    }
    if let Some(metric) = svc.route_metric {
        card.append(&detail_kv_row(t("settings_network.field_route_metric"), &metric.to_string()));
    }
    vbox.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();

    if !svc.connection_name.is_empty() {
        let is_connected = svc.dot == ServiceDotState::Connected;
        let (toggle_wrap, toggle_btn) = make_squircle_button(
            if is_connected {
                t("settings_network.deactivate_button")
            } else {
                t("settings_network.connect_button")
            },
            false,
            None,
        );
        let d_c = dialog.clone();
        let conn = svc.connection_name.clone();
        let ban_c = banner.clone();
        let rel_c = trigger_reload.clone();
        toggle_btn.connect_clicked(move |_| {
            crate::close_attached_modal(&d_c);
            let c_name = conn.clone();
            let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
            std::thread::spawn(move || {
                let sub = if is_connected { "down" } else { "up" };
                let res = run_nmcli(&["connection", sub, "id", &c_name]).map(|_| ());
                let _ = tx.send_blocking(res);
            });
            let b = ban_c.clone();
            let r = rel_c.clone();
            glib::spawn_future_local(async move {
                match rx.recv().await {
                    Ok(Ok(())) => b.set_visible(false),
                    Ok(Err(err)) => {
                        b.set_label(&tf("settings_network.service_error", &[("err", &err)]));
                        b.set_visible(true);
                    }
                    Err(_) => {}
                }
                r();
            });
        });
        footer.append(&toggle_wrap);
    }

    // Todo a la derecha: el espaciador va primero.
    footer.prepend(&GtkBox::builder().hexpand(true).build());
    let (ok_wrap, ok_btn) = make_squircle_button(t("common.ok"), true, None);
    let d_ok = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d_ok));
    footer.append(&ok_wrap);

    vbox.append(&footer);
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn show_add_service_dialog(
    parent: &ApplicationWindow,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_network.add_service_title"))
        .default_width(390)
        .build();
    attach_scrim_lifecycle(&dialog, parent);

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();

    let types = StringList::new(&[t("settings_network.service_type_bridge"), t("settings_network.service_type_ethernet"), t("settings_network.service_type_vlan")]);
    let type_dd = DropDown::builder().model(&types).selected(0).build();
    let name_entry = Entry::builder()
        .placeholder_text(t("settings_network.service_name_placeholder"))
        .build();
    let if_entry = Entry::builder()
        .placeholder_text(t("settings_network.service_iface_placeholder"))
        .build();

    card.append(
        &Label::builder()
            .label(t("settings_network.field_interface"))
            .css_classes(["card-section-title"])
            .xalign(0.0)
            .build(),
    );
    card.append(&type_dd);
    card.append(&name_entry);
    card.append(&if_entry);
    card.append(
        &Label::builder()
            .label(t("settings_network.add_service_note"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );

    vbox.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let (cancel_wrap, cancel_btn) = make_squircle_button(t("common.cancel"), false, None);
    let (ok_wrap, ok_btn) = make_squircle_button(t("settings_network.create_button"), true, None);
    footer.append(&cancel_wrap);
    footer.append(&ok_wrap);

    let d_c = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d_c));

    let d_ok = dialog.clone();
    let ban_c = banner.clone();
    let rel_c = trigger_reload.clone();
    ok_btn.connect_clicked(move |_| {
        let name = name_entry.text().trim().to_string();
        if name.is_empty() {
            return;
        }
        let iface = if_entry.text().trim().to_string();
        let kind_idx = type_dd.selected();
        crate::close_attached_modal(&d_ok);

        let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
        std::thread::spawn(move || {
            let con_type = match kind_idx {
                0 => "bridge",
                1 => "ethernet",
                _ => "vlan",
            };
            let mut args = vec!["connection", "add", "type", con_type, "con-name", &name];
            if !iface.is_empty() {
                args.push("ifname");
                args.push(&iface);
            }
            let res = run_nmcli(&args).map(|_| ());
            let _ = tx.send_blocking(res);
        });
        let b = ban_c.clone();
        let r = rel_c.clone();
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(Ok(())) => b.set_visible(false),
                Ok(Err(err)) => {
                    b.set_label(&tf("settings_network.create_service_failed", &[("err", &err)]));
                    b.set_visible(true);
                }
                Err(_) => {}
            }
            r();
        });
    });

    vbox.append(&footer);
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn show_service_order_dialog(
    parent: &ApplicationWindow,
    services: &[NetworkServiceEntry],
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_network.service_order_title"))
        .default_width(420)
        .build();
    attach_scrim_lifecycle(&dialog, parent);

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    vbox.append(
        &Label::builder()
            .label(t("settings_network.service_order_desc"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );

    let ordered: Rc<RefCell<Vec<NetworkServiceEntry>>> = Rc::new(RefCell::new(services.to_vec()));
    let list_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();

    let render_order: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let render_fn: Rc<dyn Fn()> = {
        let ord_c = ordered.clone();
        let box_c = list_card.clone();
        let self_ref = render_order.clone();
        Rc::new(move || {
            while let Some(c) = box_c.first_child() {
                box_c.remove(&c);
            }
            let items = ord_c.borrow();
            if items.is_empty() {
                box_c.append(
                    &Label::builder()
                        .label(t("settings_network.service_order_empty"))
                        .css_classes(["card-section-sub", "wifi-pref-row"])
                        .xalign(0.0)
                        .build(),
                );
                return;
            }
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    box_c.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
                }
                let row = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .spacing(8)
                    .css_classes(["wifi-pref-row"])
                    .build();
                row.append(
                    &Label::builder()
                        .label(&format!("{}. {}", idx + 1, item.display_name))
                        .css_classes(["wifi-row-title"])
                        .hexpand(true)
                        .xalign(0.0)
                        .build(),
                );
                let up_btn = Button::builder()
                    .icon_name("go-up-symbolic")
                    .has_frame(false)
                    .sensitive(idx > 0)
                    .build();
                let down_btn = Button::builder()
                    .icon_name("go-down-symbolic")
                    .has_frame(false)
                    .sensitive(idx + 1 < items.len())
                    .build();
                let o1 = ord_c.clone();
                let s1 = self_ref.clone();
                up_btn.connect_clicked(move |_| {
                    o1.borrow_mut().swap(idx - 1, idx);
                    if let Some(f) = s1.borrow().as_ref() {
                        f();
                    }
                });
                let o2 = ord_c.clone();
                let s2 = self_ref.clone();
                down_btn.connect_clicked(move |_| {
                    o2.borrow_mut().swap(idx, idx + 1);
                    if let Some(f) = s2.borrow().as_ref() {
                        f();
                    }
                });
                row.append(&up_btn);
                row.append(&down_btn);
                box_c.append(&row);
            }
        })
    };
    *render_order.borrow_mut() = Some(render_fn.clone());
    render_fn();

    vbox.append(&wrap_squircle_card(&list_card, WIFI_CARD_SQUIRCLE_RADIUS));

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let (cancel_wrap, cancel_btn) = make_squircle_button(t("common.cancel"), false, None);
    let (ok_wrap, ok_btn) = make_squircle_button(t("settings_network.ok_short"), true, None);
    footer.append(&cancel_wrap);
    footer.append(&ok_wrap);

    let d_c = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d_c));

    let d_ok = dialog.clone();
    let ord_ok = ordered.clone();
    let ban_ok = banner.clone();
    let rel_ok = trigger_reload.clone();
    ok_btn.connect_clicked(move |_| {
        let final_items: Vec<String> = ord_ok
            .borrow()
            .iter()
            .filter(|s| !s.connection_name.is_empty())
            .map(|s| s.connection_name.clone())
            .collect();
        crate::close_attached_modal(&d_ok);
        let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
        std::thread::spawn(move || {
            for (i, conn_name) in final_items.iter().enumerate() {
                let metric = ((i as i32 + 1) * 100).to_string();
                if let Err(e) = run_nmcli(&[
                    "connection",
                    "modify",
                    "id",
                    conn_name,
                    "ipv4.route-metric",
                    &metric,
                ]) {
                    let _ = tx.send_blocking(Err(e));
                    return;
                }
            }
            let _ = tx.send_blocking(Ok(()));
        });
        let b = ban_ok.clone();
        let r = rel_ok.clone();
        glib::spawn_future_local(async move {
            if let Ok(Err(err)) = rx.recv().await {
                b.set_label(&tf("settings_network.update_order_failed", &[("err", &err)]));
                b.set_visible(true);
            }
            r();
        });
    });

    vbox.append(&footer);
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn show_locations_dialog(parent: &ApplicationWindow) {
    let cfg = Rc::new(RefCell::new(NetworkLocationsConfig::load()));
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_network.locations_title"))
        .default_width(380)
        .build();
    attach_scrim_lifecycle(&dialog, parent);

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["wifi-card-compact", "wifi-header-section"])
        .build();
    let (model, selected_idx) = {
        let cfg_b = cfg.borrow();
        let cur_locs: Vec<&str> = cfg_b.locations.iter().map(|s| s.as_str()).collect();
        let model = StringList::new(&cur_locs);
        let selected_idx = cfg_b
            .locations
            .iter()
            .position(|l| l == &cfg_b.active_location)
            .unwrap_or(0) as u32;
        (model, selected_idx)
    };
    let dd = DropDown::builder()
        .model(&model)
        .selected(selected_idx)
        .build();

    card.append(
        &Label::builder()
            .label(t("settings_network.active_location"))
            .css_classes(["card-section-title"])
            .xalign(0.0)
            .build(),
    );
    card.append(&dd);
    // TODO(malus-red): Enlazar ubicaciones con snapshots reales de perfiles/DNS/proxy en NetworkManager.
    card.append(
        &Label::builder()
            .label(t("settings_network.locations_note"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    vbox.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let (cancel_wrap, cancel_btn) = make_squircle_button(t("common.cancel"), false, None);
    let (ok_wrap, ok_btn) = make_squircle_button(t("settings_network.ok_short"), true, None);
    footer.append(&cancel_wrap);
    footer.append(&ok_wrap);

    let d_c = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d_c));

    let d_ok = dialog.clone();
    let cfg_ok = cfg.clone();
    ok_btn.connect_clicked(move |_| {
        let idx = dd.selected() as usize;
        let mut c = cfg_ok.borrow_mut();
        if let Some(name) = c.locations.get(idx).cloned() {
            c.active_location = name;
            c.save();
        }
        crate::close_attached_modal(&d_ok);
    });

    vbox.append(&footer);
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

/// Modal "Opciones de Firewall" inspirado fielmente en `assets/screenshots/Red02.png`.
fn show_firewall_options_dialog(
    parent: &ApplicationWindow,
    snap: &FirewallSnapshot,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let prefs = Rc::new(RefCell::new(FirewallPreferences::load()));
    let draft_rules = Rc::new(RefCell::new(snap.merged_rules.clone()));
    let selected_idx: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));

    // «Software integrado»: lo que la zona de Fedora abre de serie (servicios y puertos de su
    // XML en /usr/lib/firewalld/zones). Con el interruptor encendido esas entradas se mantienen
    // abiertas y no aparecen en la lista, como macOS oculta el software de Apple.
    let builtin_zone = firewall_builtin_zone(snap, &prefs.borrow().previous_zone);
    let builtin: Rc<BTreeSet<String>> = Rc::new(read_zone_builtin_entries(&builtin_zone));
    let builtin_on = Rc::new(Cell::new(prefs.borrow().allow_builtin_signed));

    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_network.fw_options_title"))
        .default_width(560)
        .build();
    attach_scrim_lifecycle(&dialog, parent);

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(20)
        .margin_bottom(20)
        .margin_start(20)
        .margin_end(20)
        .build();

    // 1. «Bloquear todas las conexiones entrantes»
    let block_sw = Switch::builder()
        .active(snap.block_all_incoming)
        .css_classes(["macos-switch"])
        .build();
    content.append(&details_card(&[details_control_row(
        t("settings_network.fw_block_all_title"),
        Some(t("settings_network.fw_block_all_sub")),
        block_sw.upcast_ref(),
    )]));

    // 2. Lista de servicios/aplicaciones con la barra [+ | −] al pie, dentro de la tarjeta.
    let rules_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .build();
    let rules_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .min_content_height(176)
        .max_content_height(176)
        .build();
    let rules_list = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();
    rules_scroll.set_child(Some(&rules_list));
    rules_card.append(&rules_scroll);
    rules_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let toolbar = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(0)
        .css_classes(["fw-apps-toolbar"])
        .build();
    let add_rule_btn = Button::builder()
        .icon_name("list-add-symbolic")
        .has_frame(false)
        .css_classes(["fw-apps-tool-btn"])
        .tooltip_text(t("settings_network.fw_add_rule_tooltip"))
        .build();
    let remove_rule_btn = Button::builder()
        .icon_name("list-remove-symbolic")
        .has_frame(false)
        .css_classes(["fw-apps-tool-btn"])
        .tooltip_text(t("settings_network.fw_remove_rule_tooltip"))
        .sensitive(false)
        .build();
    toolbar.append(&add_rule_btn);
    toolbar.append(
        &GtkBox::builder()
            .css_classes(["fw-apps-tool-sep"])
            .valign(Align::Center)
            .build(),
    );
    toolbar.append(&remove_rule_btn);
    rules_card.append(&toolbar);
    content.append(&wrap_squircle_card(&rules_card, WIFI_CARD_SQUIRCLE_RADIUS));

    let render_rules: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let render_rules_fn: Rc<dyn Fn()> = {
        let list_c = rules_list.clone();
        let rules_c = draft_rules.clone();
        let sel_c = selected_idx.clone();
        let rem_c = remove_rule_btn.clone();
        let builtin_c = builtin.clone();
        let builtin_on_c = builtin_on.clone();
        let self_ref = render_rules.clone();
        Rc::new(move || {
            while let Some(child) = list_c.first_child() {
                list_c.remove(&child);
            }
            let rules = rules_c.borrow();
            let visible: Vec<usize> = (0..rules.len())
                .filter(|&i| {
                    !(builtin_on_c.get()
                        && !rules[i].is_custom_binary
                        && builtin_c.contains(&rules[i].service_or_port))
                })
                .collect();
            if sel_c.get().is_some_and(|i| !visible.contains(&i)) {
                sel_c.set(None);
            }
            rem_c.set_sensitive(sel_c.get().is_some());

            if visible.is_empty() {
                list_c.append(
                    &Label::builder()
                        .label(t("settings_network.fw_rules_empty"))
                        .css_classes(["wifi-details-sub"])
                        .halign(Align::Center)
                        .valign(Align::Center)
                        .vexpand(true)
                        .build(),
                );
                return;
            }

            for (pos, &idx) in visible.iter().enumerate() {
                let rule = &rules[idx];
                if pos > 0 {
                    list_c.append(&GtkBox::builder().css_classes(["wifi-row-separator"]).build());
                }
                let row = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .spacing(10)
                    .css_classes(if sel_c.get() == Some(idx) {
                        vec!["fw-app-row", "fw-app-row-selected"]
                    } else {
                        vec!["fw-app-row"]
                    })
                    .build();

                row.append(
                    &Image::builder()
                        .icon_name(firewall_rule_icon(rule))
                        .pixel_size(24)
                        .valign(Align::Center)
                        .build(),
                );

                let name_lbl = Label::builder()
                    .label(firewall_rule_label(rule))
                    .css_classes(["wifi-details-title"])
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .tooltip_text(&rule.service_or_port)
                    .build();
                if rule.is_custom_binary {
                    name_lbl.set_tooltip_text(Some(t("settings_network.fw_binary_rule_tooltip")));
                }
                row.append(&name_lbl);

                let action_sel = build_rule_action_select(rule.action, {
                    let rules_m = rules_c.clone();
                    move |new_action| {
                        if let Some(entry) = rules_m.borrow_mut().get_mut(idx) {
                            entry.action = new_action;
                        }
                    }
                });
                row.append(&action_sel);

                let click = gtk4::GestureClick::new();
                let sel_click = sel_c.clone();
                let ref_click = self_ref.clone();
                click.connect_released(move |_, _, _, _| {
                    if sel_click.get() == Some(idx) {
                        return;
                    }
                    sel_click.set(Some(idx));
                    // Se redibuja al terminar el clic, no en mitad del gesto de la fila.
                    let r = ref_click.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(f) = r.borrow().as_ref() {
                            f();
                        }
                    });
                });
                row.add_controller(click);
                list_c.append(&row);
            }
        })
    };
    *render_rules.borrow_mut() = Some(render_rules_fn.clone());
    render_rules_fn();

    {
        let rules_c = draft_rules.clone();
        let sel_c = selected_idx.clone();
        let ref_c = render_rules.clone();
        remove_rule_btn.connect_clicked(move |_| {
            if let Some(idx) = sel_c.get() {
                let mut rules = rules_c.borrow_mut();
                if idx < rules.len() {
                    rules.remove(idx);
                    sel_c.set(None);
                }
                drop(rules);
                if let Some(f) = ref_c.borrow().as_ref() {
                    f();
                }
            }
        });
    }

    {
        let dlg_parent = dialog.clone();
        let rules_c = draft_rules.clone();
        let ref_c = render_rules.clone();
        add_rule_btn.connect_clicked(move |_| {
            show_add_firewall_rule_dialog(&dlg_parent, &rules_c, &ref_c);
        });
    }

    // 3. Software integrado y modo encubierto.
    let builtin_sw = Switch::builder()
        .active(builtin_on.get())
        .css_classes(["macos-switch"])
        .build();
    let builtin_row = details_control_row(
        t("settings_network.fw_allow_builtin_title"),
        None,
        builtin_sw.upcast_ref(),
    );
    builtin_row.set_tooltip_text(Some(&tf(
        "settings_network.fw_allow_builtin_tooltip",
        &[("zone", &builtin_zone)],
    )));
    {
        let on_c = builtin_on.clone();
        let ref_c = render_rules.clone();
        builtin_sw.connect_state_set(move |_, on| {
            on_c.set(on);
            if let Some(f) = ref_c.borrow().as_ref() {
                f();
            }
            glib::Propagation::Proceed
        });
    }
    let stealth_sw = Switch::builder()
        .active(snap.stealth_mode)
        .css_classes(["macos-switch"])
        .build();
    let stealth_row = details_control_row(
        t("settings_network.fw_stealth_title"),
        Some(t("settings_network.fw_stealth_sub")),
        stealth_sw.upcast_ref(),
    );
    content.append(&details_card(&[builtin_row, stealth_row]));

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .propagate_natural_height(true)
        .max_content_height(600)
        .child(&content)
        .build();

    // Pie Cancelar / OK, como en el resto de modales.
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .css_classes(["wifi-details-footer"])
        .build();
    let (cancel_wrap, cancel_btn) = make_squircle_button(t("common.cancel"), false, None);
    let (ok_wrap, ok_btn) = make_squircle_button(t("settings_network.ok_short"), true, None);
    cancel_wrap.set_width_request(78);
    ok_wrap.set_width_request(78);
    footer.append(&cancel_wrap);
    footer.append(&ok_wrap);

    let d_c = dialog.clone();
    cancel_btn.connect_clicked(move |_| crate::close_attached_modal(&d_c));

    let d_ok = dialog.clone();
    let snap_init = snap.clone();
    let rules_ok = draft_rules.clone();
    let prefs_ok = prefs.clone();
    let ban_ok = banner.clone();
    let rel_ok = trigger_reload.clone();
    let builtin_ok = builtin.clone();
    ok_btn.connect_clicked(move |_| {
        let block_all = block_sw.is_active();
        let stealth = stealth_sw.is_active();
        let allow_builtin = builtin_sw.is_active();
        let new_rules = rules_ok.borrow().clone();

        {
            let mut p = prefs_ok.borrow_mut();
            p.allow_builtin_signed = allow_builtin;
            if !snap_init.block_all_incoming
                && !snap_init.active_zone.is_empty()
                && snap_init.active_zone != "block"
                && snap_init.active_zone != "drop"
            {
                p.previous_zone = snap_init.active_zone.clone();
            }
            p.custom_rules = new_rules
                .iter()
                .filter(|r| r.is_custom_binary || r.action == FirewallAppAction::Block)
                .cloned()
                .collect();
            p.save();
        }

        let prev_zone = prefs_ok.borrow().previous_zone.clone();
        let old_snap = snap_init.clone();
        let always_allowed: BTreeSet<String> =
            if allow_builtin { (*builtin_ok).clone() } else { BTreeSet::new() };
        crate::close_attached_modal(&d_ok);

        ban_ok.set_label(t("settings_network.fw_applying_options"));
        ban_ok.set_visible(true);

        let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
        std::thread::spawn(move || {
            let res = apply_firewall_options_batch(
                &old_snap,
                &prev_zone,
                block_all,
                stealth,
                &new_rules,
                &always_allowed,
            );
            let _ = tx.send_blocking(res);
        });

        let b = ban_ok.clone();
        let r = rel_ok.clone();
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(Ok(())) => b.set_visible(false),
                Ok(Err(err)) => {
                    b.set_label(&tf("settings_network.fw_apply_failed", &[("err", &err)]));
                    b.set_visible(true);
                }
                Err(_) => b.set_visible(false),
            }
            r();
        });
    });

    let vbox = GtkBox::builder().orientation(Orientation::Vertical).build();
    vbox.append(&scroll);
    vbox.append(&GtkBox::builder().css_classes(["wifi-details-footer-sep"]).build());
    vbox.append(&footer);
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

/// Selector «Permitir/Bloquear las conexiones entrantes» de una regla: el pop-up de macOS
/// (`MacSelect`) con el punto verde o rojo delante del valor.
fn build_rule_action_select<F: Fn(FirewallAppAction) + 'static>(
    action: FirewallAppAction,
    on_select: F,
) -> Button {
    let dot_class = |a: FirewallAppAction| match a {
        FirewallAppAction::Allow => "net-dot-green",
        FirewallAppAction::Block => "net-dot-red",
    };
    let select = MacSelect::new(
        &[t("settings_network.fw_rule_allow"), t("settings_network.fw_rule_block")],
        match action {
            FirewallAppAction::Allow => 0,
            FirewallAppAction::Block => 1,
        },
    );
    let dot = Label::builder()
        .label("●")
        .css_classes(["fw-rule-dot", dot_class(action)])
        .valign(Align::Center)
        .build();
    if let Some(content) = select.widget.child().and_downcast::<GtkBox>() {
        content.prepend(&dot);
    }
    select.connect_changed(move |sel| {
        let new_action =
            if sel == 0 { FirewallAppAction::Allow } else { FirewallAppAction::Block };
        dot.remove_css_class(dot_class(FirewallAppAction::Allow));
        dot.remove_css_class(dot_class(FirewallAppAction::Block));
        dot.add_css_class(dot_class(new_action));
        on_select(new_action);
    });
    select.widget.clone()
}

/// Zona cuyos servicios de serie cuentan como «software integrado»: la activa o, si está en
/// «Bloquear todas», la que había antes.
fn firewall_builtin_zone(snap: &FirewallSnapshot, previous_zone: &str) -> String {
    let usable = |z: &str| !z.is_empty() && z != "block" && z != "drop";
    if usable(&snap.active_zone) {
        snap.active_zone.clone()
    } else if usable(previous_zone) {
        previous_zone.to_string()
    } else {
        "public".to_string()
    }
}

/// Servicios y puertos que la zona trae de serie según su XML del sistema (legible sin
/// privilegios, a diferencia de /etc/firewalld).
fn read_zone_builtin_entries(zone: &str) -> BTreeSet<String> {
    if !is_valid_firewall_name(zone) {
        return BTreeSet::new();
    }
    std::fs::read_to_string(format!("/usr/lib/firewalld/zones/{zone}.xml"))
        .map(|xml| parse_zone_builtin_entries(&xml))
        .unwrap_or_default()
}

/// `<service name="ssh"/>` → `ssh`; `<port protocol="tcp" port="1025-65535"/>` → `1025-65535/tcp`.
pub(crate) fn parse_zone_builtin_entries(xml: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for tag in xml.split('<').skip(1) {
        let tag = tag.split('>').next().unwrap_or("");
        if let Some(rest) = tag.strip_prefix("service ") {
            if let Some(name) = xml_attr(rest, "name") {
                if is_valid_firewall_name(name) {
                    out.insert(name.to_string());
                }
            }
        } else if let Some(rest) = tag.strip_prefix("port ") {
            if let (Some(port), Some(proto)) = (xml_attr(rest, "port"), xml_attr(rest, "protocol")) {
                let spec = format!("{port}/{proto}");
                if is_valid_firewall_port_spec(&spec) {
                    out.insert(spec);
                }
            }
        }
    }
    out
}

fn xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    for quote in ['"', '\''] {
        let pat = format!("{name}={quote}");
        let mut from = 0;
        while let Some(pos) = attrs[from..].find(&pat) {
            let start = from + pos;
            let at_word_start = start == 0
                || attrs[..start].ends_with(|c: char| c.is_ascii_whitespace());
            let value = &attrs[start + pat.len()..];
            if at_word_start {
                return value.find(quote).map(|end| &value[..end]);
            }
            from = start + pat.len();
        }
    }
    None
}

/// Nombre a mostrar de una regla: el nombre corto del servicio de firewalld («SSH»,
/// «Samba Client»…) o lo que escribió el usuario.
fn firewall_rule_label(rule: &FirewallAppRule) -> String {
    if rule.is_custom_binary || is_port_spec(&rule.service_or_port) {
        return rule.app_name.clone();
    }
    let svc = &rule.service_or_port;
    if !is_valid_firewall_name(svc) {
        return rule.app_name.clone();
    }
    ["/etc/firewalld/services", "/usr/lib/firewalld/services"]
        .iter()
        .find_map(|dir| std::fs::read_to_string(format!("{dir}/{svc}.xml")).ok())
        .and_then(|xml| {
            let start = xml.find("<short>")? + "<short>".len();
            let end = xml[start..].find("</short>")? + start;
            let short = xml[start..end].trim();
            (!short.is_empty()).then(|| short.to_string())
        })
        .unwrap_or_else(|| rule.app_name.clone())
}

/// Icono a color de la app o del servicio (con su variante simbólica si el tema no lo tiene).
fn firewall_rule_icon(rule: &FirewallAppRule) -> String {
    let svc = rule.service_or_port.as_str();
    let app = rule.app_name.to_lowercase();
    let mut candidates: Vec<String> = Vec::new();
    if rule.is_custom_binary {
        candidates.push(app.clone());
    }
    let service_icon = if is_port_spec(svc) {
        "network-server"
    } else if svc.starts_with("ssh") {
        "utilities-terminal"
    } else if svc.starts_with("samba") || svc.starts_with("nfs") || svc == "afp" {
        "folder-remote"
    } else if svc.starts_with("ipp") || svc.contains("print") || svc == "cups" {
        "printer"
    } else if svc == "mdns" || svc == "llmnr" || svc.contains("upnp") || svc == "ws-discovery" {
        "network-workgroup"
    } else if svc.starts_with("dhcp") {
        "network-wired"
    } else if svc.starts_with("http") {
        "web-browser"
    } else if svc.contains("kdeconnect") || svc.contains("gsconnect") {
        "phone"
    } else if svc.starts_with("vnc") || svc.starts_with("rdp") {
        "preferences-desktop-remote-desktop"
    } else if svc.contains("cockpit") {
        "utilities-system-monitor"
    } else if rule.is_custom_binary {
        "application-x-executable"
    } else {
        "network-server"
    };
    candidates.push(service_icon.to_string());
    candidates.push(format!("{service_icon}-symbolic"));

    let theme = gtk4::gdk::Display::default().map(|d| gtk4::IconTheme::for_display(&d));
    candidates
        .into_iter()
        .find(|name| theme.as_ref().is_some_and(|th| th.has_icon(name)))
        .unwrap_or_else(|| "network-server-symbolic".to_string())
}

fn show_add_firewall_rule_dialog(
    parent: &gtk4::Window,
    draft_rules: &Rc<RefCell<Vec<FirewallAppRule>>>,
    render_rules: &Rc<RefCell<Option<Rc<dyn Fn()>>>>,
) {
    let dlg = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_network.fw_add_rule_title"))
        .default_width(360)
        .build();

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(18)
        .margin_end(18)
        .build();

    vbox.append(
        &Label::builder()
            .label(t("settings_network.fw_add_rule_prompt"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    let entry = Entry::builder()
        .placeholder_text(t("settings_network.fw_add_rule_placeholder"))
        .build();
    vbox.append(&entry);

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let (c_wrap, c_btn) = make_squircle_button(t("common.cancel"), false, None);
    let (a_wrap, a_btn) = make_squircle_button(t("common.add"), true, None);
    footer.append(&c_wrap);
    footer.append(&a_wrap);

    let d1 = dlg.clone();
    c_btn.connect_clicked(move |_| crate::close_attached_modal(&d1));

    let d2 = dlg.clone();
    let r_c = draft_rules.clone();
    let f_c = render_rules.clone();
    a_btn.connect_clicked(move |_| {
        let raw = entry.text().trim().to_string();
        if raw.is_empty() {
            return;
        }
        let mapped = map_binary_to_firewalld_service(&raw);
        let is_bin = mapped.as_ref().is_some_and(|m| m != &raw);
        let svc_or_port = mapped.unwrap_or_else(|| raw.clone());
        r_c.borrow_mut().push(FirewallAppRule {
            app_name: raw,
            service_or_port: svc_or_port,
            action: FirewallAppAction::Allow,
            is_custom_binary: is_bin,
        });
        crate::close_attached_modal(&d2);
        if let Some(f) = f_c.borrow().as_ref() {
            f();
        }
    });

    vbox.append(&footer);
    dlg.set_child(Some(&vbox));
    crate::present_attached_modal(&dlg, parent);
}

// ============================================================================
// Backend NetworkManager (nmcli) + firewalld (firewall-cmd) + parseos testables
// ============================================================================

fn run_nmcli(args: &[&str]) -> Result<String, String> {
    let out = Command::new("nmcli")
        .args(args)
        .output()
        .map_err(|e| format!("nmcli: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            tf("settings_network.err_nmcli_exit", &[("status", &out.status.to_string())])
        } else {
            err
        })
    }
}

fn set_firewalld_enabled(enable: bool) -> Result<(), String> {
    let subcmd = if enable { "enable" } else { "disable" };
    let out = Command::new("pkexec")
        .args(["systemctl", subcmd, "--now", "--", "firewalld"])
        .output()
        .map_err(|e| format!("pkexec: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            t("settings_network.err_cancelled_or_denied").to_string()
        } else {
            err
        })
    }
}

fn is_valid_firewall_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn is_valid_firewall_port_spec(s: &str) -> bool {
    let Some((ports, proto)) = s.split_once('/') else {
        return false;
    };
    if !matches!(proto, "tcp" | "udp" | "sctp" | "dccp") {
        return false;
    }
    let parts: Vec<&str> = ports.split('-').collect();
    if parts.is_empty() || parts.len() > 2 {
        return false;
    }
    parts
        .iter()
        .all(|p| !p.is_empty() && p.parse::<u16>().is_ok_and(|n| n > 0))
}

fn apply_firewall_options_batch(
    old_snap: &FirewallSnapshot,
    previous_zone: &str,
    block_all: bool,
    stealth: bool,
    new_rules: &[FirewallAppRule],
    always_allowed: &BTreeSet<String>,
) -> Result<(), String> {
    let mut ops: Vec<String> = Vec::new();
    let target_zone = if block_all {
        "block".to_string()
    } else if previous_zone.is_empty() || previous_zone == "block" || previous_zone == "drop" {
        "public".to_string()
    } else {
        previous_zone.to_string()
    };

    if !is_valid_firewall_name(&target_zone) {
        return Err(tf("settings_network.err_invalid_zone", &[("zone", &target_zone)]));
    }

    if block_all != old_snap.block_all_incoming {
        ops.push(format!("set-default-zone:{target_zone}"));
    }

    if stealth != old_snap.stealth_mode {
        if stealth {
            ops.push(format!("stealth-on:{target_zone}"));
        } else {
            ops.push(format!("stealth-off:{target_zone}"));
        }
    }

    let old_allowed: BTreeSet<String> = old_snap
        .open_services
        .iter()
        .chain(old_snap.open_ports.iter())
        .cloned()
        .collect();
    // El software integrado de la zona queda abierto aunque no figure en la lista.
    let mut desired_allowed: BTreeSet<String> = always_allowed.clone();
    for rule in new_rules {
        if rule.action == FirewallAppAction::Allow && !rule.service_or_port.is_empty() {
            desired_allowed.insert(rule.service_or_port.clone());
        }
    }

    for to_add in desired_allowed.difference(&old_allowed) {
        if is_port_spec(to_add) {
            if !is_valid_firewall_port_spec(to_add) {
                return Err(tf("settings_network.err_invalid_port", &[("port", to_add)]));
            }
            ops.push(format!("add-port:{target_zone}:{to_add}"));
        } else {
            if !is_valid_firewall_name(to_add) {
                return Err(tf("settings_network.err_invalid_service", &[("service", to_add)]));
            }
            ops.push(format!("add-service:{target_zone}:{to_add}"));
        }
    }
    for to_rem in old_allowed.difference(&desired_allowed) {
        if is_port_spec(to_rem) {
            if !is_valid_firewall_port_spec(to_rem) {
                return Err(tf("settings_network.err_invalid_port", &[("port", to_rem)]));
            }
            ops.push(format!("remove-port:{target_zone}:{to_rem}"));
        } else {
            if !is_valid_firewall_name(to_rem) {
                return Err(tf("settings_network.err_invalid_service", &[("service", to_rem)]));
            }
            ops.push(format!("remove-service:{target_zone}:{to_rem}"));
        }
    }

    if ops.is_empty() {
        return Ok(());
    }

    // Script completamente estático sin interpolación de datos de usuario; todos los valores
    // pasan como argumentos posicionales validados.
    const FIREWALL_BATCH_RUNNER: &str = r#"set -e
for op in "$@"; do
  case "$op" in
    set-default-zone:*)
      firewall-cmd "--set-default-zone=${op#set-default-zone:}"
      ;;
    stealth-on:*)
      firewall-cmd --permanent "--zone=${op#stealth-on:}" --add-icmp-block=echo-request
      sysctl -w net.ipv4.icmp_echo_ignore_all=1
      ;;
    stealth-off:*)
      firewall-cmd --permanent "--zone=${op#stealth-off:}" --remove-icmp-block=echo-request
      sysctl -w net.ipv4.icmp_echo_ignore_all=0
      ;;
    add-port:*)
      rest="${op#add-port:}"
      firewall-cmd --permanent "--zone=${rest%%:*}" "--add-port=${rest#*:}"
      ;;
    remove-port:*)
      rest="${op#remove-port:}"
      firewall-cmd --permanent "--zone=${rest%%:*}" "--remove-port=${rest#*:}"
      ;;
    add-service:*)
      rest="${op#add-service:}"
      firewall-cmd --permanent "--zone=${rest%%:*}" "--add-service=${rest#*:}"
      ;;
    remove-service:*)
      rest="${op#remove-service:}"
      firewall-cmd --permanent "--zone=${rest%%:*}" "--remove-service=${rest#*:}"
      ;;
    *)
      exit 2
      ;;
  esac
done
firewall-cmd --reload
"#;
    // Tras aplicar, el mismo proceso con privilegios imprime la configuración resultante para
    // que el panel la muestre sin pedir otra contraseña.
    let runner = format!(
        "{FIREWALL_BATCH_RUNNER}echo {FIREWALL_DETAILS_MARKER}\n{FIREWALL_DETAILS_SCRIPT}"
    );

    let mut cmd = Command::new("pkexec");
    cmd.args(["sh", "-c", &runner, "malus-firewall-batch"]);
    for op in &ops {
        cmd.arg(op);
    }
    let out = cmd.output().map_err(|e| format!("pkexec: {e}"))?;
    if !out.status.success() {
        return Err(pkexec_error(&out.stderr));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let details = stdout
        .split_once(&format!("{FIREWALL_DETAILS_MARKER}\n"))
        .and_then(|(_, rest)| parse_firewall_details(rest));
    store_firewall_details(details);
    Ok(())
}

pub(crate) fn is_port_spec(s: &str) -> bool {
    s.contains('/')
        && s.split('/')
            .next()
            .is_some_and(|p| p.chars().all(|c| c.is_ascii_digit() || c == '-'))
}

pub(crate) fn map_binary_to_firewalld_service(name: &str) -> Option<String> {
    let lower = name.trim().to_lowercase();
    match lower.as_str() {
        "cupsd" => Some("ipp".to_string()),
        "smbd" | "nmbd" => Some("samba".to_string()),
        "sshd" | "sshd-keygen-wrapper" => Some("ssh".to_string()),
        "avahi-daemon" => Some("mdns".to_string()),
        "cockpit-ws" => Some("cockpit".to_string()),
        _ if lower.contains("ssh") => Some("ssh".to_string()),
        _ if is_port_spec(&lower) => Some(lower),
        _ => None,
    }
}

fn collect_network_snapshot() -> NetworkOverviewSnapshot {
    let mut snap = NetworkOverviewSnapshot::default();

    // 1. Estado de Wi-Fi y "Otros servicios" desde nmcli
    if let Ok(radio) = run_nmcli(&["radio", "wifi"]) {
        snap.nm_available = true;
        let radio_on = radio.trim().eq_ignore_ascii_case("enabled");
        if !radio_on {
            snap.wifi_dot = ServiceDotState::Disconnected;
            snap.wifi_status = t("settings_network.status_off").to_string();
        } else if let Ok(dev_raw) =
            run_nmcli(&["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"])
        {
            let mut found_wifi = false;
            for line in dev_raw.lines() {
                let parts = split_nmcli_terse_row(line);
                if parts.len() >= 4 && parts[1] == "wifi" {
                    found_wifi = true;
                    if parts[2].starts_with("connected") {
                        snap.wifi_dot = ServiceDotState::Connected;
                        snap.wifi_status = t("settings_network.status_connected").to_string();
                    } else if parts[2].contains("connecting") {
                        snap.wifi_dot = ServiceDotState::Pending;
                        snap.wifi_status = t("settings_network.status_connecting").to_string();
                    } else {
                        snap.wifi_dot = ServiceDotState::Disconnected;
                        snap.wifi_status = t("settings_network.status_not_connected").to_string();
                    }
                    break;
                }
            }
            if !found_wifi {
                snap.wifi_dot = ServiceDotState::Disconnected;
                snap.wifi_status = t("settings_network.status_not_connected").to_string();
            }
        }
    }

    if snap.nm_available {
        let dev_raw =
            run_nmcli(&["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"]).unwrap_or_default();
        let conn_raw = run_nmcli(&[
            "-t",
            "-f",
            "NAME,TYPE,DEVICE,AUTOCONNECT",
            "connection",
            "show",
        ])
        .unwrap_or_default();
        let mut services = parse_other_network_services(&dev_raw, &conn_raw);

        for svc in &mut services {
            if !svc.device.is_empty() {
                if let Ok(det) =
                    run_nmcli(&["-t", "-f", "GENERAL,IP4", "device", "show", &svc.device])
                {
                    enrich_service_device_details(svc, &det);
                }
            }
        }
        snap.other_services = services;
    }

    // 2. Estado de firewalld
    snap.firewall = collect_firewall_snapshot();
    snap
}

fn collect_firewall_snapshot() -> FirewallSnapshot {
    let mut fw = FirewallSnapshot::default();
    let prefs = FirewallPreferences::load();

    // Estado del servicio por systemd: no pasa por polkit, así que abrir el panel no pide
    // contraseña (`firewall-cmd` sí la pide incluso para leer con la política de servidor).
    let load_state = Command::new("systemctl")
        .args(["show", "-p", "LoadState", "--value", "firewalld.service"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    fw.firewalld_available = load_state == "loaded";
    fw.active = fw.firewalld_available
        && Command::new("systemctl")
            .args(["is-active", "--quiet", "firewalld.service"])
            .status()
            .is_ok_and(|s| s.success());

    if fw.active {
        fw.stealth_mode = std::fs::read_to_string("/proc/sys/net/ipv4/icmp_echo_ignore_all")
            .map(|s| s.trim() == "1")
            .unwrap_or(false);
        // Por D-Bus, sin contraseña; si falla, la última lectura como administrador.
        match read_firewall_details_dbus() {
            Ok(details) => apply_firewall_details(&mut fw, &details),
            Err(err) => {
                eprintln!("[settings] firewalld por D-Bus: {err}");
                if let Some(details) = cached_firewall_details() {
                    apply_firewall_details(&mut fw, &details);
                }
            }
        }
    }

    fw.merged_rules = merge_firewall_rules(&fw.open_services, &fw.open_ports, &prefs.custom_rules);
    fw
}

pub(crate) fn merge_firewall_rules(
    open_services: &[String],
    open_ports: &[String],
    custom_rules: &[FirewallAppRule],
) -> Vec<FirewallAppRule> {
    let mut merged: Vec<FirewallAppRule> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    for rule in custom_rules {
        seen.insert(rule.service_or_port.clone());
        merged.push(rule.clone());
    }
    for svc in open_services {
        if seen.insert(svc.clone()) {
            merged.push(FirewallAppRule {
                app_name: svc.clone(),
                service_or_port: svc.clone(),
                action: FirewallAppAction::Allow,
                is_custom_binary: false,
            });
        }
    }
    for port in open_ports {
        if seen.insert(port.clone()) {
            merged.push(FirewallAppRule {
                app_name: port.clone(),
                service_or_port: port.clone(),
                action: FirewallAppAction::Allow,
                is_custom_binary: false,
            });
        }
    }
    merged.sort_by(|a, b| a.app_name.to_lowercase().cmp(&b.app_name.to_lowercase()));
    merged
}

pub(crate) fn parse_other_network_services(
    dev_raw: &str,
    conn_raw: &str,
) -> Vec<NetworkServiceEntry> {
    let mut services: Vec<NetworkServiceEntry> = Vec::new();
    let mut by_conn: HashMap<String, (String, bool)> = HashMap::new();

    for line in conn_raw.lines() {
        let parts = split_nmcli_terse_row(line);
        if parts.len() >= 4 {
            by_conn.insert(
                parts[0].clone(),
                (parts[1].clone(), parts[3].eq_ignore_ascii_case("yes")),
            );
        }
    }

    let mut seen_conns: BTreeSet<String> = BTreeSet::new();
    for line in dev_raw.lines() {
        let parts = split_nmcli_terse_row(line);
        if parts.len() < 4 {
            continue;
        }
        let dev = &parts[0];
        let dev_type = &parts[1];
        let state = &parts[2];
        let conn = &parts[3];

        if matches!(
            dev_type.as_str(),
            "wifi" | "loopback" | "wifi-p2p" | "dummy"
        ) {
            continue;
        }
        if !conn.is_empty() {
            seen_conns.insert(conn.clone());
        }

        let (dot, status_label) = if state.starts_with("connected") {
            (ServiceDotState::Connected, t("settings_network.status_connected").to_string())
        } else if state.contains("connecting") {
            (ServiceDotState::Pending, t("settings_network.status_connecting").to_string())
        } else {
            (ServiceDotState::Disconnected, t("settings_network.status_not_connected").to_string())
        };

        let (display_name, icon_name) = friendly_service_label_and_icon(dev, dev_type, conn);
        let autoconnect = by_conn.get(conn).map(|(_, a)| *a).unwrap_or(false);

        services.push(NetworkServiceEntry {
            id: format!("dev:{dev}"),
            display_name,
            device: dev.clone(),
            dev_type: dev_type.clone(),
            connection_name: conn.clone(),
            state_raw: state.clone(),
            dot,
            status_label,
            icon_name,
            hwaddr: String::new(),
            ipv4: Vec::new(),
            gateway: String::new(),
            dns: Vec::new(),
            route_metric: None,
            autoconnect,
        });
    }

    // Perfiles guardados no Wi-Fi sin dispositivo asignado (por ej. Puente Thunderbolt sin cable conectado)
    for line in conn_raw.lines() {
        let parts = split_nmcli_terse_row(line);
        if parts.len() < 4 {
            continue;
        }
        let name = &parts[0];
        let ctype = &parts[1];
        let device = &parts[2];
        let auto = parts[3].eq_ignore_ascii_case("yes");
        if ctype.contains("wireless")
            || ctype == "loopback"
            || ctype == "vpn"
            || ctype == "wireguard"
        {
            continue;
        }
        if seen_conns.contains(name) || !device.is_empty() && device != "--" {
            continue;
        }
        let (display_name, icon_name) = friendly_service_label_and_icon("", ctype, name);
        services.push(NetworkServiceEntry {
            id: format!("conn:{name}"),
            display_name,
            device: String::new(),
            dev_type: ctype.clone(),
            connection_name: name.clone(),
            state_raw: "disconnected".to_string(),
            dot: ServiceDotState::Disconnected,
            status_label: t("settings_network.status_not_connected").to_string(),
            icon_name,
            hwaddr: String::new(),
            ipv4: Vec::new(),
            gateway: String::new(),
            dns: Vec::new(),
            route_metric: None,
            autoconnect: auto,
        });
    }

    services.sort_by(|a, b| {
        let rank = |d: ServiceDotState| match d {
            ServiceDotState::Connected => 0,
            ServiceDotState::Pending => 1,
            ServiceDotState::Disconnected => 2,
            ServiceDotState::Unavailable => 3,
        };
        rank(a.dot).cmp(&rank(b.dot)).then_with(|| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        })
    });
    services
}

fn friendly_service_label_and_icon(dev: &str, dev_type: &str, conn: &str) -> (String, String) {
    let lower_all = format!("{} {} {}", dev, dev_type, conn).to_lowercase();
    if lower_all.contains("thunderbolt") || lower_all.contains("tbt") {
        let title = if conn.is_empty() {
            t("settings_network.service_thunderbolt_bridge").to_string()
        } else {
            conn.to_string()
        };
        (title, "thunderbolt-symbolic".to_string())
    } else if dev_type == "bridge" || lower_all.contains("bridge") || lower_all.contains("puente") {
        let title = if !conn.is_empty() {
            conn.to_string()
        } else {
            tf("settings_network.service_bridge_dev", &[("dev", dev)])
        };
        (title, "network-workgroup-symbolic".to_string())
    } else if dev_type == "ethernet" || dev_type == "802-3-ethernet" {
        let title = if !conn.is_empty() {
            conn.to_string()
        } else if !dev.is_empty() {
            tf("settings_network.service_ethernet_dev", &[("dev", dev)])
        } else {
            t("settings_network.service_ethernet").to_string()
        };
        (title, "network-wired-symbolic".to_string())
    } else if dev_type == "gsm" || dev_type == "cdma" {
        (
            t("settings_network.service_cellular").to_string(),
            "network-cellular-symbolic".to_string(),
        )
    } else {
        let title = if !conn.is_empty() {
            conn.to_string()
        } else {
            dev.to_string()
        };
        (title, "network-wired-symbolic".to_string())
    }
}

fn enrich_service_device_details(svc: &mut NetworkServiceEntry, raw: &str) {
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once(':') {
            let val = v.replace("\\:", ":");
            if k == "GENERAL.HWADDR" {
                svc.hwaddr = val;
            } else if k.starts_with("IP4.ADDRESS") {
                svc.ipv4.push(val);
            } else if k == "IP4.GATEWAY" && val != "--" {
                svc.gateway = val;
            } else if k.starts_with("IP4.DNS") {
                svc.dns.push(val);
            }
        }
    }
}

fn split_nmcli_terse_row(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek() {
                if next == ':' || next == '\\' {
                    cur.push(next);
                    chars.next();
                    continue;
                }
            }
            cur.push(c);
        } else if c == ':' {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_zone_builtin_entries() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<zone>
  <short>Fedora Workstation</short>
  <service name="dhcpv6-client"/>
  <service name='ssh'/>
  <port protocol="udp" port="1025-65535"/>
  <port port="631" protocol="tcp"/>
  <service name="bad name"/>
  <forward/>
</zone>"#;
        let got: Vec<String> = parse_zone_builtin_entries(xml).into_iter().collect();
        assert_eq!(got, vec!["1025-65535/udp", "631/tcp", "dhcpv6-client", "ssh"]);
    }

    #[test]
    fn parses_privileged_firewall_details() {
        let out = "public\n@@\ndhcpv6-client mdns ssh\n@@\n8080/tcp 5353/udp\n@@\nno\n";
        let d = parse_firewall_details(out).expect("detalles");
        assert_eq!(d.zone, "public");
        assert_eq!(d.services, ["dhcpv6-client", "mdns", "ssh"]);
        assert_eq!(d.ports, ["8080/tcp", "5353/udp"]);
        assert!(!d.icmp_blocked);

        let empty = parse_firewall_details("block\n@@\n\n@@\n\n@@\nyes\n").expect("vacía");
        assert!(empty.services.is_empty() && empty.ports.is_empty() && empty.icmp_blocked);

        assert_eq!(parse_firewall_details(""), None);
        assert_eq!(parse_firewall_details("\n@@\n\n@@\n\n@@\nno\n"), None);
    }

    #[test]
    fn parses_other_network_services_excludes_wifi_and_detects_thunderbolt_and_ethernet() {
        let devs = "wlp4s0:wifi:connected:Mega_5G\nlo:loopback:connected (externally):lo\nenp6s0:ethernet:unavailable:\n";
        let conns = "Mega_5G:802-11-wireless:wlp4s0:yes\nPuente Thunderbolt:bridge::no\nOficina Ethernet:802-3-ethernet:enp6s0:yes\n";
        let parsed = parse_other_network_services(devs, conns);
        assert_eq!(parsed.len(), 2);
        assert!(parsed
            .iter()
            .all(|s| s.dev_type != "wifi" && s.dev_type != "loopback"));
        let tb = parsed
            .iter()
            .find(|s| s.display_name == "Puente Thunderbolt")
            .unwrap();
        assert_eq!(tb.icon_name, "thunderbolt-symbolic");
        assert_eq!(tb.dot, ServiceDotState::Disconnected);
        assert_eq!(tb.status_label, "Sin conexión");
    }

    #[test]
    fn merges_firewalld_rules_and_maps_common_daemons() {
        assert_eq!(
            map_binary_to_firewalld_service("cupsd").as_deref(),
            Some("ipp")
        );
        assert_eq!(
            map_binary_to_firewalld_service("smbd").as_deref(),
            Some("samba")
        );
        assert_eq!(
            map_binary_to_firewalld_service("8080/tcp").as_deref(),
            Some("8080/tcp")
        );

        let open_svcs = vec!["ssh".to_string(), "mdns".to_string()];
        let open_ports = vec!["8080/tcp".to_string()];
        let custom = vec![FirewallAppRule {
            app_name: "python3".to_string(),
            service_or_port: "python3".to_string(),
            action: FirewallAppAction::Allow,
            is_custom_binary: true,
        }];
        let merged = merge_firewall_rules(&open_svcs, &open_ports, &custom);
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0].app_name, "8080/tcp");
        assert_eq!(merged[2].app_name, "python3");
    }

    #[test]
    fn validates_firewall_names_and_port_specs() {
        assert!(is_valid_firewall_name("public"));
        assert!(is_valid_firewall_name("dhcpv6-client"));
        assert!(!is_valid_firewall_name("--bad"));
        assert!(!is_valid_firewall_name("ssh;id"));
        assert!(!is_valid_firewall_name(""));

        assert!(is_valid_firewall_port_spec("8080/tcp"));
        assert!(is_valid_firewall_port_spec("5000-5010/udp"));
        assert!(!is_valid_firewall_port_spec("0/tcp"));
        assert!(!is_valid_firewall_port_spec("8080/http"));
        assert!(!is_valid_firewall_port_spec("8080/tcp;rm"));
    }
}

use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, FileDialog, FileFilter,
    Label, Orientation, PolicyType, Popover, ScrolledWindow,
};
use malus_de_common::mac_switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::process::Command;
use std::rc::Rc;

use crate::wifi_pane::{
    build_squircle_chevron_menu_button, detail_kv_row, make_help_circle_button,
    make_popover_action_row, make_squircle_badge, make_squircle_button, wrap_squircle_card,
    wrap_squircle_round_control, RoundControlStyle, WIFI_BADGE_SQUIRCLE_RADIUS,
    WIFI_CARD_SQUIRCLE_RADIUS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VpnProtocolKind {
    L2tpIpsec,
    CiscoIpsec,
    Ikev2,
}

impl VpnProtocolKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::L2tpIpsec => t("settings_vpn.proto_l2tp_ipsec"),
            Self::CiscoIpsec => t("settings_vpn.proto_cisco_ipsec"),
            Self::Ikev2 => t("settings_vpn.proto_ikev2"),
        }
    }

    pub fn nm_vpn_type(self) -> Option<&'static str> {
        match self {
            Self::L2tpIpsec => Some("l2tp"),
            Self::CiscoIpsec => Some("vpnc"),
            Self::Ikev2 => Some("strongswan"),
        }
    }

    pub fn nm_vpn_service_type(self) -> &'static str {
        match self {
            Self::L2tpIpsec => "org.freedesktop.NetworkManager.l2tp",
            Self::CiscoIpsec => "org.freedesktop.NetworkManager.vpnc",
            Self::Ikev2 => "org.freedesktop.NetworkManager.strongswan",
        }
    }

    pub fn required_fedora_package(self) -> &'static str {
        match self {
            Self::L2tpIpsec => "NetworkManager-l2tp",
            Self::CiscoIpsec => "NetworkManager-vpnc",
            Self::Ikev2 => "NetworkManager-strongswan",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VpnProfileEntry {
    pub uuid: String,
    pub name: String,
    pub conn_type: String,
    pub protocol_label: String,
    pub device: String,
    pub connected: bool,
    pub connecting: bool,
    pub autoconnect: bool,
    pub remote_server: String,
    /// Perfil L2TP sobre IPSec (se edita en su modal propio).
    pub is_l2tp: bool,
    pub is_cisco: bool,
    pub is_ikev2: bool,
}

#[derive(Debug, Clone, Default)]
pub struct VpnSnapshot {
    pub nm_available: bool,
    pub profiles: Vec<VpnProfileEntry>,
    pub installed_plugins: BTreeSet<String>,
}

/// Crea el panel de configuración de VPN inspirado en `assets/screenshots/VPN.png`.
pub fn create_vpn_pane(parent_window: &ApplicationWindow) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .build();

    let pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .css_classes(["wifi-content-pane"])
        .valign(Align::Start)
        .vexpand(false)
        .build();

    let status_banner = Label::builder()
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    pane.append(&status_banner);

    // Tarjeta principal squircle: muestra "Sin configuraciones de VPN" si está vacía o los perfiles configurados.
    let profiles_card_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();
    pane.append(&wrap_squircle_card(
        &profiles_card_box,
        WIFI_CARD_SQUIRCLE_RADIUS,
    ));

    // Fila inferior bajo la tarjeta:
    // Izquierda: [Acerca de las redes VPN y la privacidad...]
    // Derecha: [+ ⌄] [?]
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_top(2)
        .build();

    let (privacy_wrap, privacy_btn) = make_squircle_button(
        t("settings_vpn.about_privacy_button"),
        false,
        Some(t("settings_vpn.about_privacy_tooltip")),
    );
    footer.append(&privacy_wrap);
    footer.append(&GtkBox::builder().hexpand(true).build());

    let (add_wrap, add_menu_btn) =
        build_squircle_chevron_menu_button("list-add-symbolic", t("settings_vpn.add_vpn_tooltip"));
    footer.append(&add_wrap);

    let (help_wrap, help_btn) = make_help_circle_button(t("settings_vpn.help_tooltip"));
    let help_pop = build_vpn_help_popover();
    help_btn.set_popover(Some(&help_pop));
    footer.append(&help_wrap);

    pane.append(&footer);
    scrolled.set_child(Some(&pane));

    // =========================================================================
    // Estado reactivo y refresco vía nmcli
    // =========================================================================
    let latest_snap = Rc::new(RefCell::new(VpnSnapshot::default()));
    let reload_lock = Rc::new(Cell::new(false));
    let trigger_reload: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    let run_reload: Rc<dyn Fn()> = {
        let lock_c = reload_lock.clone();
        let snap_ref = latest_snap.clone();
        let box_c = profiles_card_box.clone();
        let win_c = parent_window.clone();
        let ban_c = status_banner.clone();
        let trig_ref = trigger_reload.clone();

        Rc::new(move || {
            if lock_c.replace(true) {
                return;
            }
            let (tx, rx) = async_channel::bounded::<VpnSnapshot>(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking(collect_vpn_snapshot());
            });

            let lock_d = lock_c.clone();
            let snap_d = snap_ref.clone();
            let box_d = box_c.clone();
            let win_d = win_c.clone();
            let ban_d = ban_c.clone();
            let trig_d = trig_ref.clone();

            glib::spawn_future_local(async move {
                if let Ok(snapshot) = rx.recv().await {
                    *snap_d.borrow_mut() = snapshot.clone();
                    if !snapshot.nm_available {
                        ban_d.set_label(
                            t("settings_vpn.nm_unavailable"),
                        );
                        ban_d.set_visible(true);
                    } else if ban_d.text().contains("NetworkManager (nmcli)") {
                        ban_d.set_visible(false);
                    }
                    let reload_cb: Rc<dyn Fn()> = Rc::new({
                        let t = trig_d.clone();
                        move || {
                            if let Some(f) = t.borrow().as_ref() {
                                f();
                            }
                        }
                    });
                    populate_vpn_profiles_card(&box_d, &snapshot, &win_d, &ban_d, &reload_cb);
                }
                lock_d.set(false);
            });
        })
    };
    *trigger_reload.borrow_mut() = Some(run_reload.clone());

    // Acciones estáticas: Privacidad y Menú [+ ⌄]
    {
        let win_c = parent_window.clone();
        privacy_btn.connect_clicked(move |_| {
            show_vpn_privacy_dialog(&win_c);
        });
    }
    {
        let add_pop =
            build_add_vpn_popover(parent_window, &latest_snap, &status_banner, &run_reload);
        add_menu_btn.set_popover(Some(&add_pop));
    }

    run_reload();
    (scrolled, run_reload)
}

fn populate_vpn_profiles_card(
    container: &GtkBox,
    snap: &VpnSnapshot,
    parent_window: &ApplicationWindow,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let installed_plugins = &snap.installed_plugins;
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }

    if snap.profiles.is_empty() {
        let empty_lbl = Label::builder()
            .label(t("settings_vpn.empty_profiles"))
            .css_classes(["vpn-empty-label"])
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(true)
            .build();
        container.append(&empty_lbl);
        return;
    }

    for (idx, profile) in snap.profiles.iter().enumerate() {
        if idx > 0 {
            container.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        let row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            .css_classes(["bt-device-row"])
            .build();

        let badge = make_squircle_badge(30, "network-vpn-symbolic", 16, WIFI_BADGE_SQUIRCLE_RADIUS);
        badge.set_valign(Align::Center);

        let text_col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(Align::Center)
            .build();
        text_col.append(
            &Label::builder()
                .label(&profile.name)
                .css_classes(["wifi-row-title"])
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build(),
        );

        let sub_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .build();
        let (dot_cls, status_txt) = if profile.connected {
            ("net-dot-green", t("settings_vpn.status_connected"))
        } else if profile.connecting {
            ("net-dot-amber", t("settings_vpn.status_connecting"))
        } else {
            ("net-dot-red", t("settings_vpn.status_not_connected"))
        };
        let dot = Label::builder()
            .label("●")
            .css_classes([dot_cls])
            .valign(Align::Center)
            .build();
        let sub_lbl = Label::builder()
            .label(&format!("{status_txt} · {}", profile.protocol_label))
            .css_classes(["card-section-sub"])
            .xalign(0.0)
            .build();
        sub_row.append(&dot);
        sub_row.append(&sub_lbl);
        text_col.append(&sub_row);

        let sw = Switch::builder()
            .active(profile.connected || profile.connecting)
            .css_classes(["macos-switch"])
            .valign(Align::Center)
            .build();
        let uuid_sw = profile.uuid.clone();
        let name_sw = profile.name.clone();
        let ban_sw = banner.clone();
        let rel_sw = trigger_reload.clone();
        sw.connect_state_set(move |s, active| {
            s.set_sensitive(false);
            let u = uuid_sw.clone();
            let n = name_sw.clone();
            let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
            std::thread::spawn(move || {
                let sub = if active { "up" } else { "down" };
                let res = run_nmcli(&["connection", sub, "uuid", &u]).map(|_| ());
                let _ = tx.send_blocking(res);
            });
            let s_d = s.clone();
            let b_d = ban_sw.clone();
            let r_d = rel_sw.clone();
            glib::spawn_future_local(async move {
                match rx.recv().await {
                    Ok(Ok(())) => b_d.set_visible(false),
                    Ok(Err(err)) => {
                        b_d.set_label(&format!("VPN ({n}): {err}"));
                        b_d.set_visible(true);
                    }
                    Err(_) => {}
                }
                s_d.set_sensitive(true);
                r_d();
            });
            glib::Propagation::Proceed
        });

        let info_lbl = Label::builder()
            .label("i")
            .css_classes(["bt-info-glyph"])
            .halign(Align::Center)
            .valign(Align::Center)
            .build();
        let info_btn = Button::builder()
            .child(&info_lbl)
            .css_classes(["wifi-more-btn"])
            .has_frame(false)
            .valign(Align::Center)
            .tooltip_text(t("settings_vpn.details_tooltip"))
            .build();
        let info_wrap =
            wrap_squircle_round_control(&info_btn, 20, RoundControlStyle::CircleOutline);

        let win_i = parent_window.clone();
        let prof_i = profile.clone();
        let ban_i = banner.clone();
        let rel_i = trigger_reload.clone();
        let plugins_i = installed_plugins.clone();
        info_btn.connect_clicked(move |_| {
            if prof_i.is_l2tp {
                crate::vpn_l2tp::open_l2tp_dialog(&win_i, &prof_i.uuid, &plugins_i, &ban_i, &rel_i);
            } else if prof_i.is_cisco {
                crate::vpn_cisco::open_cisco_dialog(&win_i, &prof_i.uuid, &plugins_i, &ban_i, &rel_i);
            } else if prof_i.is_ikev2 {
                crate::vpn_ikev2::open_ike_dialog(&win_i, &prof_i.uuid, &plugins_i, &ban_i, &rel_i);
            } else {
                show_vpn_details_dialog(&win_i, &prof_i, &ban_i, &rel_i);
            }
        });

        row.append(&badge);
        row.append(&text_col);
        row.append(&*sw);
        row.append(&info_wrap);
        container.append(&row);
    }
}

fn build_add_vpn_popover(
    parent_window: &ApplicationWindow,
    latest_snap: &Rc<RefCell<VpnSnapshot>>,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) -> Popover {
    let pop = Popover::builder()
        .has_arrow(false)
        .css_classes(["wifi-macos-popover", "mac-menu"])
        .build();

    // Mismo relleno que los menús «⋯» y MacSelect (`.mac-menu`, filas de 22 px).
    let menu_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();

    for (label, proto) in [
        (t("settings_vpn.menu_l2tp_ipsec"), VpnProtocolKind::L2tpIpsec),
        (t("settings_vpn.menu_cisco_ipsec"), VpnProtocolKind::CiscoIpsec),
        (t("settings_vpn.menu_ikev2"), VpnProtocolKind::Ikev2),
    ] {
        let (wrap, btn) = make_popover_action_row(label, false, None);
        btn.add_css_class("mac-select-item");
        let pop_c = pop.clone();
        let win_c = parent_window.clone();
        let snap_c = latest_snap.clone();
        let ban_c = banner.clone();
        let rel_c = trigger_reload.clone();
        btn.connect_clicked(move |_| {
            pop_c.popdown();
            let plugins = snap_c.borrow().installed_plugins.clone();
            if proto == VpnProtocolKind::L2tpIpsec {
                crate::vpn_l2tp::show_l2tp_dialog(
                    &win_c,
                    crate::vpn_l2tp::L2tpConfig::default(),
                    crate::vpn_l2tp::VpnActiveIp::default(),
                    Vec::new(),
                    0,
                    &plugins,
                    &ban_c,
                    &rel_c,
                );
            } else if proto == VpnProtocolKind::CiscoIpsec {
                crate::vpn_cisco::show_cisco_dialog(
                    &win_c,
                    crate::vpn_cisco::CiscoConfig::default(),
                    &plugins,
                    &ban_c,
                    &rel_c,
                );
            } else {
                crate::vpn_ikev2::show_ike_dialog(
                    &win_c,
                    crate::vpn_ikev2::IkeConfig::default(),
                    &plugins,
                    &ban_c,
                    &rel_c,
                );
            }
        });
        menu_box.append(&wrap);
    }

    // Separador sutil + importación nativa Linux (.ovpn / WireGuard .conf)
    menu_box.append(&GtkBox::builder().css_classes(["mac-select-separator"]).build());

    let (ovpn_wrap, ovpn_btn) = make_popover_action_row(t("settings_vpn.menu_import_openvpn"), false, None);
    let (wg_wrap, wg_btn) = make_popover_action_row(t("settings_vpn.menu_import_wireguard"), false, None);
    ovpn_btn.add_css_class("mac-select-item");
    wg_btn.add_css_class("mac-select-item");

    let pop_o = pop.clone();
    let win_o = parent_window.clone();
    let ban_o = banner.clone();
    let rel_o = trigger_reload.clone();
    ovpn_btn.connect_clicked(move |_| {
        pop_o.popdown();
        prompt_import_vpn_file(
            &win_o,
            "openvpn",
            t("settings_vpn.filter_openvpn"),
            &["ovpn", "conf"],
            &ban_o,
            &rel_o,
        );
    });

    let pop_w = pop.clone();
    let win_w = parent_window.clone();
    let ban_w = banner.clone();
    let rel_w = trigger_reload.clone();
    wg_btn.connect_clicked(move |_| {
        pop_w.popdown();
        prompt_import_vpn_file(
            &win_w,
            "wireguard",
            t("settings_vpn.filter_wireguard"),
            &["conf"],
            &ban_w,
            &rel_w,
        );
    });

    menu_box.append(&ovpn_wrap);
    menu_box.append(&wg_wrap);

    pop.set_child(Some(&menu_box));
    pop
}

fn build_vpn_help_popover() -> Popover {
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
            .label(t("settings_vpn.help_title"))
            .css_classes(["card-section-title"])
            .xalign(0.0)
            .build(),
    );
    box_inner.append(
        &Label::builder()
            .label(t("settings_vpn.help_body"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    pop.set_child(Some(&box_inner));
    pop
}

pub(crate) fn attach_scrim(dialog: &gtk4::Window, parent: &ApplicationWindow) {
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

fn show_vpn_privacy_dialog(parent: &ApplicationWindow) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_vpn.privacy_dialog_title"))
        .default_width(420)
        .build();
    attach_scrim(&dialog, parent);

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
    card.append(
        &Label::builder()
            .label(t("settings_vpn.privacy_dialog_title"))
            .css_classes(["card-section-title"])
            .xalign(0.0)
            .build(),
    );
    card.append(
        &Label::builder()
            .label(t("settings_vpn.privacy_dialog_body"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    vbox.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let (ok_wrap, ok_btn) = make_squircle_button(t("common.ok"), true, None);
    ok_wrap.set_halign(Align::End);
    let d_c = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d_c));
    vbox.append(&ok_wrap);

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn show_vpn_details_dialog(
    parent: &ApplicationWindow,
    profile: &VpnProfileEntry,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(&profile.name)
        .default_width(400)
        .build();
    attach_scrim(&dialog, parent);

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
    card.append(&detail_kv_row(t("settings_vpn.field_configuration"), &profile.name));
    card.append(&detail_kv_row(t("settings_vpn.field_type"), &profile.protocol_label));
    if !profile.remote_server.is_empty() {
        card.append(&detail_kv_row(t("settings_vpn.field_server"), &profile.remote_server));
    }
    card.append(&detail_kv_row(
        t("settings_vpn.field_state"),
        if profile.connected {
            t("settings_vpn.status_connected")
        } else {
            t("settings_vpn.status_not_connected")
        },
    ));
    if !profile.device.is_empty() {
        card.append(&detail_kv_row(t("settings_vpn.field_interface"), &profile.device));
    }

    let auto_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .build();
    auto_row.append(
        &Label::builder()
            .label(t("settings_vpn.autoconnect_toggle"))
            .css_classes(["card-section-sub"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let auto_sw = Switch::builder()
        .active(profile.autoconnect)
        .css_classes(["macos-switch"])
        .build();
    let u_auto = profile.uuid.clone();
    let r_auto = trigger_reload.clone();
    auto_sw.connect_state_set(move |_, val| {
        let u = u_auto.clone();
        let r = r_auto.clone();
        let (tx, rx) = async_channel::bounded::<()>(1);
        std::thread::spawn(move || {
            let _ = run_nmcli(&[
                "connection",
                "modify",
                "uuid",
                &u,
                "connection.autoconnect",
                if val { "yes" } else { "no" },
            ]);
            let _ = tx.send_blocking(());
        });
        glib::spawn_future_local(async move {
            let _ = rx.recv().await;
            r();
        });
        glib::Propagation::Proceed
    });
    auto_row.append(&*auto_sw);
    card.append(&auto_row);
    vbox.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();
    let (del_wrap, del_btn) = make_squircle_button(t("settings_vpn.delete_config_button"), false, None);
    let d_del = dialog.clone();
    let u_del = profile.uuid.clone();
    let b_del = banner.clone();
    let r_del = trigger_reload.clone();
    del_btn.connect_clicked(move |_| {
        crate::close_attached_modal(&d_del);
        let u = u_del.clone();
        let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
        std::thread::spawn(move || {
            let res = run_nmcli(&["connection", "delete", "uuid", &u]).map(|_| ());
            let _ = tx.send_blocking(res);
        });
        let b = b_del.clone();
        let r = r_del.clone();
        glib::spawn_future_local(async move {
            if let Ok(Err(err)) = rx.recv().await {
                b.set_label(&tf("settings_vpn.delete_failed", &[("err", &err)]));
                b.set_visible(true);
            } else {
                b.set_visible(false);
            }
            r();
        });
    });

    footer.append(&del_wrap);
    footer.append(&GtkBox::builder().hexpand(true).build());
    let (ok_wrap, ok_btn) = make_squircle_button(t("common.ok"), true, None);
    let d_ok = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d_ok));
    footer.append(&ok_wrap);

    vbox.append(&footer);
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn prompt_import_vpn_file(
    parent: &ApplicationWindow,
    nm_import_type: &'static str,
    filter_name: &str,
    patterns: &[&str],
    banner: &Label,
    trigger_reload: &Rc<dyn Fn()>,
) {
    let filter = FileFilter::new();
    filter.set_name(Some(filter_name));
    for pat in patterns {
        filter.add_suffix(pat);
    }
    let filters = gtk4::gio::ListStore::new::<FileFilter>();
    filters.append(&filter);

    let dialog = FileDialog::builder()
        .title(t("settings_vpn.import_dialog_title"))
        .accept_label(t("settings_vpn.import_accept_label"))
        .modal(true)
        .filters(&filters)
        .default_filter(&filter)
        .build();

    let b = banner.clone();
    let r = trigger_reload.clone();
    dialog.open(Some(parent), None::<&gtk4::gio::Cancellable>, move |res| {
        if let Ok(file) = res {
            if let Some(path) = file.path() {
                let path_str = path.to_string_lossy().to_string();
                let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
                std::thread::spawn(move || {
                    let res = run_nmcli(&[
                        "connection",
                        "import",
                        "type",
                        nm_import_type,
                        "file",
                        &path_str,
                    ])
                    .map(|_| ());
                    let _ = tx.send_blocking(res);
                });
                let b_d = b.clone();
                let r_d = r.clone();
                glib::spawn_future_local(async move {
                    match rx.recv().await {
                        Ok(Ok(())) => b_d.set_visible(false),
                        Ok(Err(err)) => {
                            b_d.set_label(&tf("settings_vpn.import_failed", &[("err", &err)]));
                            b_d.set_visible(true);
                        }
                        Err(_) => {}
                    }
                    r_d();
                });
            }
        }
    });
}

// ============================================================================
// Backend NetworkManager (nmcli) y utilidades testables
// ============================================================================

pub(crate) fn run_nmcli(args: &[&str]) -> Result<String, String> {
    let out = Command::new("nmcli")
        .args(args)
        .output()
        .map_err(|e| format!("nmcli: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            tf("settings_vpn.err_nmcli_exit", &[("status", &out.status.to_string())])
        } else {
            err
        })
    }
}

pub(crate) fn validate_vpn_field(label: &str, value: &str, allow_separators: bool) -> Result<(), String> {
    if value.chars().any(|c| c.is_control()) {
        return Err(tf("settings_vpn.err_field_control_chars", &[("label", label)]));
    }
    if !allow_separators && value.chars().any(|c| matches!(c, ',' | '=')) {
        return Err(tf("settings_vpn.err_field_invalid_chars", &[("label", label)]));
    }
    Ok(())
}

fn collect_vpn_snapshot() -> VpnSnapshot {
    let mut snap = VpnSnapshot {
        installed_plugins: detect_installed_vpn_plugins(),
        ..Default::default()
    };

    let Ok(conns_raw) = run_nmcli(&[
        "-t",
        "-f",
        "UUID,NAME,TYPE,DEVICE,AUTOCONNECT",
        "connection",
        "show",
    ]) else {
        return snap;
    };
    snap.nm_available = true;
    let active_raw = run_nmcli(&[
        "-t",
        "-f",
        "UUID,TYPE,STATE,DEVICE",
        "connection",
        "show",
        "--active",
    ])
    .unwrap_or_default();

    let mut profiles = parse_nmcli_vpn_connections(&conns_raw, &active_raw);
    for p in &mut profiles {
        if p.conn_type == "vpn" {
            if let Ok(det) = run_nmcli(&[
                "-t",
                "-f",
                "vpn.service-type,vpn.data",
                "connection",
                "show",
                "uuid",
                &p.uuid,
            ]) {
                enrich_vpn_profile_metadata(p, &det);
            }
        }
    }
    snap.profiles = profiles;
    snap
}

pub(crate) fn detect_installed_vpn_plugins() -> BTreeSet<String> {
    let mut plugins = BTreeSet::new();
    for dir in [
        "/usr/lib/NetworkManager/VPN",
        "/usr/lib64/NetworkManager/VPN",
        "/etc/NetworkManager/VPN",
    ] {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                if let Some(name) = parse_nm_vpn_plugin_filename(&entry.path()) {
                    plugins.insert(name);
                }
            }
        }
    }
    plugins
}

pub(crate) fn parse_nm_vpn_plugin_filename(path: &Path) -> Option<String> {
    let fname = path.file_name()?.to_str()?;
    let trimmed = fname.strip_prefix("nm-")?.strip_suffix("-service.name")?;
    Some(trimmed.to_lowercase())
}

pub(crate) fn parse_nmcli_vpn_connections(
    conns_raw: &str,
    active_raw: &str,
) -> Vec<VpnProfileEntry> {
    let mut active_states: HashMap<String, (String, String)> = HashMap::new();
    for line in active_raw.lines() {
        let parts = split_terse(line);
        if parts.len() >= 4 {
            active_states.insert(parts[0].clone(), (parts[2].clone(), parts[3].clone()));
        }
    }

    let mut list = Vec::new();
    for line in conns_raw.lines() {
        let parts = split_terse(line);
        if parts.len() < 5 {
            continue;
        }
        let uuid = &parts[0];
        let name = &parts[1];
        let ctype = &parts[2];
        let device = &parts[3];
        let autoconnect = parts[4].eq_ignore_ascii_case("yes");

        if ctype != "vpn" && ctype != "wireguard" {
            continue;
        }

        let (state_str, active_dev) = active_states
            .get(uuid)
            .cloned()
            .unwrap_or_else(|| (String::new(), device.clone()));
        let connected = state_str == "activated";
        let connecting = state_str == "activating";
        let protocol_label = if ctype == "wireguard" {
            "WireGuard".to_string()
        } else {
            "VPN".to_string()
        };

        list.push(VpnProfileEntry {
            uuid: uuid.clone(),
            name: name.clone(),
            conn_type: ctype.clone(),
            protocol_label,
            device: if active_dev == "--" {
                String::new()
            } else {
                active_dev
            },
            connected,
            connecting,
            autoconnect,
            remote_server: String::new(),
            is_l2tp: false,
            is_cisco: false,
            is_ikev2: false,
        });
    }

    list.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

fn enrich_vpn_profile_metadata(profile: &mut VpnProfileEntry, detail_raw: &str) {
    for line in detail_raw.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k == "vpn.service-type" {
                profile.protocol_label = friendly_vpn_service_label(v.trim());
                profile.is_l2tp = v.trim().to_lowercase().contains("l2tp");
                profile.is_cisco = v.trim().to_lowercase().contains("vpnc");
                profile.is_ikev2 = v.trim().to_lowercase().contains("strongswan");
            } else if k == "vpn.data" {
                for kv in v.split(',') {
                    if let Some((dk, dv)) = kv.trim().split_once('=') {
                        let key_l = dk.trim().to_lowercase();
                        if matches!(
                            key_l.as_str(),
                            "right" | "gateway" | "remote" | "ipsec gateway"
                        ) {
                            profile.remote_server = dv.trim().to_string();
                        }
                    }
                }
            }
        }
    }
}

pub(crate) fn friendly_vpn_service_label(service_type: &str) -> String {
    let lower = service_type.to_lowercase();
    if lower.contains("libreswan") || lower.contains("strongswan") {
        t("settings_vpn.proto_ikev2").to_string()
    } else if lower.contains("l2tp") {
        t("settings_vpn.proto_l2tp_ipsec").to_string()
    } else if lower.contains("vpnc") {
        t("settings_vpn.proto_cisco_ipsec").to_string()
    } else if lower.contains("openvpn") {
        "OpenVPN".to_string()
    } else if lower.contains("openconnect") {
        "OpenConnect".to_string()
    } else if lower.contains("ssh") {
        "SSH VPN".to_string()
    } else {
        "VPN".to_string()
    }
}

fn split_terse(line: &str) -> Vec<String> {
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
    fn parses_nmcli_vpn_and_wireguard_connections() {
        let conns = "\
1111:Casa WG:wireguard:wg0:yes
2222:Trabajo IKEv2:vpn:--:no
3333:Mega_5G:802-11-wireless:wlp4s0:yes
";
        let active = "1111:wireguard:activated:wg0\n";
        let parsed = parse_nmcli_vpn_connections(conns, active);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "Casa WG");
        assert!(parsed[0].connected);
        assert_eq!(parsed[0].protocol_label, "WireGuard");
        assert_eq!(parsed[1].name, "Trabajo IKEv2");
        assert!(!parsed[1].connected);
        assert_eq!(parsed[1].device, "");
    }

    #[test]
    fn parses_nm_vpn_plugin_descriptors_and_labels() {
        assert_eq!(
            parse_nm_vpn_plugin_filename(Path::new(
                "/usr/lib/NetworkManager/VPN/nm-libreswan-service.name"
            ))
            .as_deref(),
            Some("libreswan")
        );
        assert_eq!(
            friendly_vpn_service_label("org.freedesktop.NetworkManager.libreswan"),
            "IKEv2"
        );
        assert_eq!(
            friendly_vpn_service_label("org.freedesktop.NetworkManager.l2tp"),
            "L2TP sobre IPSec"
        );
        assert_eq!(
            friendly_vpn_service_label("org.freedesktop.NetworkManager.vpnc"),
            "Cisco IPSec"
        );
    }

    #[test]
    fn validates_vpn_fields_against_separator_and_control_injection() {
        assert!(validate_vpn_field("Servidor", "vpn.example.com", false).is_ok());
        assert!(validate_vpn_field("Servidor", "vpn.example.com, evil=1", false).is_err());
        assert!(validate_vpn_field("Usuario", "alice=admin", false).is_err());
        assert!(validate_vpn_field("Contraseña", "p@ss,word=123", true).is_ok());
        assert!(validate_vpn_field("Contraseña", "bad\nline", true).is_err());
    }
}

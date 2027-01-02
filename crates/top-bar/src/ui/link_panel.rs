//! Contenido de PollenDrop: estado, opciones de recepción con ✓, dispositivos cercanos,
//! compatibilidad con AirDrop y acciones. Uno solo para el menú de la bandeja
//! (`status_tray`) y la subvista del Centro de Control: cada uno pone alrededor su título y su
//! marco. Las explicaciones van en las ayudas emergentes para que no crezca.

use gtk4::prelude::*;
use gtk4::{glib, Align, Box as GtkBox, Button, Label, Orientation, PolicyType, ScrolledWindow};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::button::{check_row, menu_row, set_checked};
use malus_de_ui::bubble::{heading, separator};
use malus_de_ui::switch::MacSwitch;
use std::cell::Cell;
use std::process::Command;
use std::rc::Rc;

/// El contenido y la función que lo pone al día desde `malus-de-link` (llamarla al mostrarlo).
pub(crate) struct LinkPanel {
    pub widget: GtkBox,
    pub refresh: Rc<dyn Fn()>,
}

/// Construye el contenido. `close` cierra lo que lo contiene (al enviar un archivo o abrir
/// Descargas); `on_mode` recibe el modo de recepción cada vez que cambia (`off`, `contacts`,
/// `everyone`).
pub(crate) fn build(close: Rc<dyn Fn()>, on_mode: Rc<dyn Fn(&str)>) -> LinkPanel {
    let root = GtkBox::builder().orientation(Orientation::Vertical).build();

    // Estado: puede ser largo (nombre del equipo, puerto…), así que una sola línea, completo en
    // la ayuda emergente. La descripción de PollenDrop, en la suya.
    let status_lbl = Label::builder()
        .label(t("tray.airdrop_checking"))
        .css_classes(["cc-item-subtitle"])
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(1)
        .hexpand(true)
        .margin_start(6)
        .margin_end(6)
        .tooltip_text(t("tray.airdrop_desc"))
        .build();
    root.append(&status_lbl);
    root.append(&separator());

    // Opciones de recepción.
    let option = |text: &str, tip: &str| {
        let row = check_row(text, false);
        row.set_tooltip_text(Some(tip));
        root.append(&row);
        row
    };
    let row_off = option(t("tray.airdrop_off"), t("tray.airdrop_off_sub"));
    let row_contacts = option(t("tray.airdrop_contacts"), t("tray.airdrop_contacts_sub"));
    let row_everyone = option(t("tray.airdrop_everyone"), t("tray.airdrop_everyone_sub"));

    // Dispositivos cercanos: solo si hay, con alto máximo.
    let peers_box = GtkBox::builder().orientation(Orientation::Vertical).build();
    let peers_section = GtkBox::builder().orientation(Orientation::Vertical).visible(false).build();
    peers_section.append(&separator());
    peers_section.append(&heading(t("tray.link_nearby")));
    peers_section.append(
        &ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .max_content_height(PEERS_MAX_HEIGHT)
            .propagate_natural_height(true)
            .child(&peers_box)
            .build(),
    );
    root.append(&peers_section);

    // Widget «Teléfono Android» (ADR 0019, Fase 5): visible solo si hay un teléfono conectado/emparejado.
    let phone_section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .visible(false)
        .build();
    phone_section.append(&separator());
    phone_section.append(&heading(t("tray.phone_heading")));
    let phone_info_lbl = Label::builder()
        .label("")
        .css_classes(["cc-item-subtitle"])
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .margin_start(8)
        .margin_end(8)
        .margin_bottom(2)
        .build();
    phone_section.append(&phone_info_lbl);
    let phone_mirror_btn = menu_row(t("tray.phone_mirror"));
    let phone_cam_btn = menu_row(t("tray.phone_camera_on"));
    let phone_ring_btn = menu_row(t("tray.phone_ring"));
    phone_section.append(&phone_mirror_btn);
    phone_section.append(&phone_cam_btn);
    phone_section.append(&phone_ring_btn);
    root.append(&phone_section);

    let phone_cam_active = Rc::new(Cell::new(false));
    let phone_kdc_id = Rc::new(std::cell::RefCell::new(String::new()));
    let phone_adb_serial = Rc::new(std::cell::RefCell::new(String::new()));

    {
        let close_c = close.clone();
        let adb_s = phone_adb_serial.clone();
        phone_mirror_btn.connect_clicked(move |_| {
            close_c();
            let serial = adb_s.borrow().clone();
            glib::MainContext::default().spawn_local(async move {
                if let Ok(conn) = malus_de_common::dbus::session().await {
                    let _ = conn
                        .call_method(
                            Some("org.malus_de.Link"),
                            "/org/malus_de/Link",
                            Some("org.malus_de.Link"),
                            "MirrorAndroidDevice",
                            &(serial.as_str(), false),
                        )
                        .await;
                }
            });
        });
    }
    {
        let cam_flag = phone_cam_active.clone();
        let adb_s = phone_adb_serial.clone();
        phone_cam_btn.connect_clicked(move |btn| {
            let currently_on = cam_flag.get();
            let serial = adb_s.borrow().clone();
            let cam_flag_c = cam_flag.clone();
            let btn_c = btn.clone();
            glib::MainContext::default().spawn_local(async move {
                if let Ok(conn) = malus_de_common::dbus::session().await {
                    if currently_on {
                        let _ = conn
                            .call_method(
                                Some("org.malus_de.Link"),
                                "/org/malus_de/Link",
                                Some("org.malus_de.Link"),
                                "StopPhoneCamera",
                                &(),
                            )
                            .await;
                        cam_flag_c.set(false);
                        set_link_row_text(&btn_c, t("tray.phone_camera_on"));
                    } else {
                        let ok = conn
                            .call_method(
                                Some("org.malus_de.Link"),
                                "/org/malus_de/Link",
                                Some("org.malus_de.Link"),
                                "StartPhoneCamera",
                                &(serial.as_str(), "back", 1920u32, 1080u32, 30u32, false),
                            )
                            .await
                            .ok()
                            .and_then(|r| r.body().deserialize::<(bool, String)>().ok())
                            .map(|(b, _)| b)
                            .unwrap_or(false);
                        if ok {
                            cam_flag_c.set(true);
                            set_link_row_text(&btn_c, t("tray.phone_camera_off"));
                        }
                    }
                }
            });
        });
    }
    {
        let kdc_id = phone_kdc_id.clone();
        phone_ring_btn.connect_clicked(move |_| {
            let id = kdc_id.borrow().clone();
            glib::MainContext::default().spawn_local(async move {
                if let Ok(conn) = malus_de_common::dbus::session().await {
                    let _ = conn
                        .call_method(
                            Some("org.malus_de.Link"),
                            "/org/malus_de/Link",
                            Some("org.malus_de.Link"),
                            "RingDevice",
                            &(id.as_str(),),
                        )
                        .await;
                }
            });
        });
    }

    // Compatibilidad con AirDrop (AWDL), con el interruptor del sistema.
    root.append(&separator());
    let awdl_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_start(10)
        .margin_end(6)
        .margin_top(2)
        .margin_bottom(2)
        .tooltip_text(t("tray.airdrop_awdl_toggle_sub"))
        .build();
    awdl_row.append(
        &Label::builder()
            .label(t("tray.link_airdrop_compat"))
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    let awdl_switch = MacSwitch::builder().valign(Align::Center).active(false).build();
    awdl_row.append(&*awdl_switch);
    root.append(&awdl_row);
    let syncing_awdl = Rc::new(Cell::new(false));

    // Acciones.
    root.append(&separator());
    let scan_btn = menu_row(t("tray.link_scan"));
    scan_btn.set_tooltip_text(Some(t("tray.airdrop_scan_tooltip")));
    let send_btn = menu_row(t("tray.link_send"));
    send_btn.set_tooltip_text(Some(t("tray.airdrop_send_tooltip")));
    let down_btn = menu_row(t("tray.link_open_downloads"));
    root.append(&scan_btn);
    root.append(&send_btn);
    root.append(&down_btn);

    {
        let close = close.clone();
        down_btn.connect_clicked(move |_| {
            close();
            open_link_downloads();
        });
    }
    {
        let close = close.clone();
        send_btn.connect_clicked(move |_| {
            close();
            pick_and_send_airdrop_file("auto".to_string());
        });
    }

    // La ✓ sigue al modo, y quien contiene el panel se entera (el mosaico del Centro de Control).
    let update_ui_mode: Rc<dyn Fn(&str)> = {
        let (ro, rc, re) = (row_off.clone(), row_contacts.clone(), row_everyone.clone());
        Rc::new(move |mode: &str| {
            set_checked(&ro, !matches!(mode, "contacts" | "everyone"));
            set_checked(&rc, mode == "contacts");
            set_checked(&re, mode == "everyone");
            on_mode(mode);
        })
    };

    {
        let status = status_lbl.clone();
        let peers = (peers_section.clone(), peers_box.clone());
        let close = close.clone();
        scan_btn.connect_clicked(move |btn| {
            btn.set_sensitive(false);
            set_link_row_text(btn, t("tray.link_scanning"));
            set_link_status(&status, t("tray.airdrop_searching_peers"));
            let (btn, status, (section, list), close) = (btn.clone(), status.clone(), peers.clone(), close.clone());
            glib::MainContext::default().spawn_local(async move {
                let found = scan_airdrop_peers_dbus(6).await;
                btn.set_sensitive(true);
                set_link_row_text(&btn, t("tray.link_scan"));
                populate_airdrop_peers_list(&section, &list, &found, &close);
                if found.is_empty() {
                    set_link_status(&status, t("tray.airdrop_no_peers"));
                } else {
                    set_link_status(
                        &status,
                        &tf("tray.airdrop_peers_found", &[("count", &found.len().to_string())]),
                    );
                }
            });
        });
    }

    let refresh: Rc<dyn Fn()> = {
        let u_mode = update_ui_mode.clone();
        let status = status_lbl.clone();
        let peers = (peers_section.clone(), peers_box.clone());
        let close = close.clone();
        let awdl_sw = awdl_switch.clone();
        let sync_awdl = syncing_awdl.clone();
        let ph_sec = phone_section.clone();
        let ph_lbl = phone_info_lbl.clone();
        let ph_mir = phone_mirror_btn.clone();
        let ph_cam = phone_cam_btn.clone();
        let ph_ring = phone_ring_btn.clone();
        let ph_cam_flag = phone_cam_active.clone();
        let ph_kdc_id = phone_kdc_id.clone();
        let ph_adb_ser = phone_adb_serial.clone();
        Rc::new(move || {
            let (u, s, (section, list), close) = (u_mode.clone(), status.clone(), peers.clone(), close.clone());
            let (sw, sync_flag) = (awdl_sw.clone(), sync_awdl.clone());
            let (ph_sec, ph_lbl, ph_mir, ph_cam, ph_ring, ph_cam_flag, ph_kdc_id, ph_adb_ser) = (
                ph_sec.clone(),
                ph_lbl.clone(),
                ph_mir.clone(),
                ph_cam.clone(),
                ph_ring.clone(),
                ph_cam_flag.clone(),
                ph_kdc_id.clone(),
                ph_adb_ser.clone(),
            );
            glib::MainContext::default().spawn_local(async move {
                refresh_phone_widget_section(
                    &ph_sec,
                    &ph_lbl,
                    &ph_mir,
                    &ph_cam,
                    &ph_ring,
                    &ph_cam_flag,
                    &ph_kdc_id,
                    &ph_adb_ser,
                )
                .await;
                if let Some(v) = get_airdrop_status_json_dbus().await {
                    u(v["mode"].as_str().unwrap_or("off"));
                    let awdl_on = v["awdl_enabled"].as_bool().unwrap_or(false);
                    if sw.is_active() != awdl_on {
                        sync_flag.set(true);
                        sw.set_active(awdl_on);
                        sync_flag.set(false);
                    }
                    set_link_status(&s, &format_airdrop_status_text(&v));
                    let found: Vec<(String, String, String)> = v["peers"]
                        .as_array()
                        .map(|arr| {
                            arr.iter()
                                .map(|item| {
                                    (
                                        item["id"].as_str().unwrap_or("").to_string(),
                                        item["name"].as_str().unwrap_or("Apple").to_string(),
                                        item["address"].as_str().unwrap_or("").to_string(),
                                    )
                                })
                                .filter(|(id, _, _)| !id.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    populate_airdrop_peers_list(&section, &list, &found, &close);
                } else {
                    u(&get_link_mode_dbus().await);
                    set_link_status(&s, t("tray.airdrop_dbus_unavailable"));
                }
                // Recién arrancado aún no sabe qué teléfonos hay: se vuelve a mirar.
                glib::timeout_future(std::time::Duration::from_millis(2500)).await;
                refresh_phone_widget_section(
                    &ph_sec,
                    &ph_lbl,
                    &ph_mir,
                    &ph_cam,
                    &ph_ring,
                    &ph_cam_flag,
                    &ph_kdc_id,
                    &ph_adb_ser,
                )
                .await;
            });
        })
    };

    for (row, mode) in [(&row_off, "off"), (&row_contacts, "contacts"), (&row_everyone, "everyone")] {
        let (u, r) = (update_ui_mode.clone(), refresh.clone());
        let (status, sw) = (status_lbl.clone(), awdl_switch.clone());
        row.connect_clicked(move |_| {
            u(mode);
            if mode == "everyone" && sw.is_active() {
                set_link_status(&status, t("tray.airdrop_starting_radio"));
            }
            set_link_mode_dbus_and_refresh(mode, r.clone());
        });
    }

    {
        let sync_awdl = syncing_awdl.clone();
        let r = refresh.clone();
        awdl_switch.connect_state_set(move |_, enabled| {
            if sync_awdl.get() {
                return glib::Propagation::Proceed;
            }
            let r = r.clone();
            glib::MainContext::default().spawn_local(async move {
                set_awdl_enabled(enabled).await;
                r();
            });
            glib::Propagation::Proceed
        });
    }

    LinkPanel { widget: root, refresh }
}

/// Ancho del menú de PollenDrop en la bandeja: el de los menús de la bandeja.
pub(crate) const WIDTH: i32 = 260;
/// Alto máximo de la lista de dispositivos cercanos; con más, se desplaza.
const PEERS_MAX_HEIGHT: i32 = 150;

/// Pone el estado de PollenDrop en su línea, recortado, y entero en la ayuda emergente.
fn set_link_status(label: &Label, text: &str) {
    label.set_label(text);
    label.set_tooltip_text(Some(text));
}

/// Cambia el texto de una fila de menú del crate sin perder su fondo.
fn set_link_row_text(row: &Button, text: &str) {
    if let Some(label) = malus_de_ui::button::content(row).and_downcast::<Label>() {
        label.set_label(text);
    }
}

/// Actualiza el widget «Teléfono Android» del Centro de Control (ADR 0019, Fase 5).
#[allow(clippy::too_many_arguments)]
async fn refresh_phone_widget_section(
    section: &GtkBox,
    info_lbl: &Label,
    mirror_btn: &Button,
    cam_btn: &Button,
    ring_btn: &Button,
    cam_active_flag: &Rc<Cell<bool>>,
    kdc_id_slot: &Rc<std::cell::RefCell<String>>,
    adb_serial_slot: &Rc<std::cell::RefCell<String>>,
) {
    let Ok(conn) = malus_de_common::dbus::session().await else {
        section.set_visible(false);
        return;
    };
    let adb_st = conn
        .call_method(
            Some("org.malus_de.Link"),
            "/org/malus_de/Link",
            Some("org.malus_de.Link"),
            "GetAndroidStatusJson",
            &(),
        )
        .await
        .ok()
        .and_then(|r| r.body().deserialize::<String>().ok())
        .and_then(|j| serde_json::from_str::<malus_de_common::phone::AndroidMirrorStatus>(&j).ok());

    let cam_st = conn
        .call_method(
            Some("org.malus_de.Link"),
            "/org/malus_de/Link",
            Some("org.malus_de.Link"),
            "GetPhoneCameraStatusJson",
            &(),
        )
        .await
        .ok()
        .and_then(|r| r.body().deserialize::<String>().ok())
        .and_then(|j| serde_json::from_str::<malus_de_common::phone::PhoneCameraStatus>(&j).ok());

    let kdc_st = conn
        .call_method(
            Some("org.malus_de.Link"),
            "/org/malus_de/Link",
            Some("org.malus_de.Link"),
            "ListKdeConnectDevicesJson",
            &(),
        )
        .await
        .ok()
        .and_then(|r| r.body().deserialize::<String>().ok())
        .and_then(|j| serde_json::from_str::<malus_de_common::phone::KdeConnectStatus>(&j).ok());

    let ready_adb = adb_st
        .as_ref()
        .and_then(|s| s.devices.iter().find(|d| d.state == "device").cloned());
    let scrcpy_ok = adb_st.as_ref().is_some_and(|s| s.scrcpy_available);
    let paired_kdc = kdc_st
        .as_ref()
        .and_then(|s| s.devices.iter().find(|d| d.paired && d.reachable).cloned());

    if ready_adb.is_none() && paired_kdc.is_none() {
        section.set_visible(false);
        return;
    }

    let mut summary_parts = Vec::new();
    if let Some(ref kdc) = paired_kdc {
        summary_parts.push(kdc.name.clone());
        if kdc.battery_charge >= 0 {
            if kdc.battery_charging {
                summary_parts.push(format!("{}% ⚡", kdc.battery_charge));
            } else {
                summary_parts.push(format!("{}%", kdc.battery_charge));
            }
        }
        *kdc_id_slot.borrow_mut() = kdc.device_id.clone();
        ring_btn.set_visible(true);
    } else {
        kdc_id_slot.borrow_mut().clear();
        ring_btn.set_visible(false);
    }

    if let Some(ref adb) = ready_adb {
        if summary_parts.is_empty() {
            summary_parts.push(adb.model.clone());
        }
        *adb_serial_slot.borrow_mut() = adb.serial.clone();
        mirror_btn.set_visible(scrcpy_ok);
        cam_btn.set_visible(scrcpy_ok);
    } else {
        adb_serial_slot.borrow_mut().clear();
        mirror_btn.set_visible(false);
        cam_btn.set_visible(false);
    }

    let is_cam_on = cam_st.as_ref().is_some_and(|c| c.active);
    cam_active_flag.set(is_cam_on);
    set_link_row_text(
        cam_btn,
        if is_cam_on {
            t("tray.phone_camera_off")
        } else {
            t("tray.phone_camera_on")
        },
    );

    info_lbl.set_label(&summary_parts.join(" · "));
    section.set_visible(true);
}

/// Abre la carpeta donde se guarda lo recibido.
pub(super) fn open_link_downloads() {
    let dl_dir = resolve_airdrop_downloads_dir();
    let mut command = Command::new("malus-de-branches");
    malus_de_common::config::set_cursor_environment(&mut command);
    if command.arg(&dl_dir).spawn().is_err() {
        let _ = Command::new("xdg-open").arg(&dl_dir).spawn();
    }
}

/// Activa o desactiva la compatibilidad con AirDrop (AWDL).
pub(super) async fn set_awdl_enabled(enabled: bool) {
    if let Ok(conn) = malus_de_common::dbus::session().await {
        let _ = conn
            .call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "SetAwdlEnabled",
                &(enabled,),
            )
            .await;
    }
}

fn resolve_airdrop_downloads_dir() -> std::path::PathBuf {
    let home = glib::home_dir();
    let es = home.join("Descargas");
    if es.exists() {
        es
    } else {
        home.join("Downloads")
    }
}

fn format_airdrop_status_text(v: &serde_json::Value) -> String {
    let radio_state = v["radio_state"].as_str().unwrap_or("off");
    let rem = v["remaining_seconds"].as_u64().unwrap_or(0);
    let station = v["station"].as_str().unwrap_or("Wi-Fi");
    let rmode = v["radio_mode"].as_str().unwrap_or("");
    let hw_ready = v["hardware_ready"].as_bool().unwrap_or(false);
    if let Some(err) = v["last_error"].as_str() {
        if !err.trim().is_empty() {
            return format!("⚠️ {}", err);
        }
    }
    match radio_state {
        "localsend_active" => {
            let name = v["device_name"].as_str().unwrap_or("Malus DE");
            let port = v["localsend_port"].as_u64().unwrap_or(53317).to_string();
            tf(
                "tray.airdrop_status_localsend_active",
                &[("name", name), ("port", &port)],
            )
        }
        "localsend_contacts" => {
            let name = v["device_name"].as_str().unwrap_or("Malus DE");
            tf("tray.airdrop_status_localsend_contacts", &[("name", name)])
        }
        "localsend_off" => t("tray.airdrop_status_localsend_off").to_string(),
        "starting" => tf("tray.airdrop_status_starting", &[("station", station)]),
        "active" => {
            let name = v["device_name"].as_str().unwrap_or("Malus DE");
            let time_part = if rem > 0 {
                format!(" · {}:{:02}", rem / 60, rem % 60)
            } else {
                String::new()
            };
            tf(
                "tray.airdrop_status_active",
                &[("name", name), ("time", &time_part)],
            )
        }
        "error" => t("tray.airdrop_status_error").to_string(),
        _ => {
            if hw_ready {
                if rmode == "exclusive" {
                    tf("tray.airdrop_status_ready_exclusive", &[("station", station)])
                } else {
                    tf("tray.airdrop_status_ready_shared", &[("station", station)])
                }
            } else {
                t("tray.airdrop_status_not_ready").to_string()
            }
        }
    }
}

fn populate_airdrop_peers_list(
    section: &GtkBox,
    peers_box: &GtkBox,
    peers: &[(String, String, String)],
    close: &Rc<dyn Fn()>,
) {
    while let Some(child) = peers_box.first_child() {
        peers_box.remove(&child);
    }
    section.set_visible(!peers.is_empty());
    for (id, name, addr) in peers {
        let via = if addr.is_empty() {
            t("tray.airdrop_send_via").to_string()
        } else if addr.starts_with("LocalSend") {
            addr.clone()
        } else {
            format!("AWDL · {}", addr)
        };
        let row = malus_de_ui::button::menu_row(name);
        row.set_tooltip_text(Some(&via));
        let target_id = id.clone();
        let close = close.clone();
        row.connect_clicked(move |_| {
            close();
            pick_and_send_airdrop_file(target_id.clone());
        });
        peers_box.append(&row);
    }
}

pub(super) fn pick_and_send_airdrop_file(target: String) {
    // Sin ventana padre: el panel se abre como ventana suelta, no como hoja.
    let request =
        malus_de_common::file_chooser::ChooserRequest::open(t("tray.airdrop_file_dialog_title"));
    malus_de_ui::file_chooser::choose(None, request, move |paths| {
        if let Some(path) = paths.into_iter().next() {
            let path_str = path.to_string_lossy().into_owned();
            let target_c = target.clone();
            glib::MainContext::default().spawn_local(async move {
                if let Ok(conn) = malus_de_common::dbus::session().await {
                    let _ = conn
                        .call_method(
                            Some("org.malus_de.Link"),
                            "/org/malus_de/Link",
                            Some("org.malus_de.Link"),
                            "SendAirDropFile",
                            &(target_c, path_str),
                        )
                        .await;
                }
            });
        }
    });
}

pub(super) fn set_link_mode_dbus_and_refresh(mode: &'static str, refresh: Rc<dyn Fn()>) {
    glib::MainContext::default().spawn_local(async move {
        if let Ok(conn) = malus_de_common::dbus::session().await {
            let _ = conn
                .call_method(
                    Some("org.malus_de.Link"),
                    "/org/malus_de/Link",
                    Some("org.malus_de.Link"),
                    "SetAirDropMode",
                    &(mode,),
                )
                .await;
        }
        refresh();
        if mode == "everyone" {
            let ref_later = refresh.clone();
            glib::timeout_add_local_once(std::time::Duration::from_secs(4), move || {
                ref_later();
            });
        }
    });
}

/// Modo de recepción sin arrancar PollenDrop: si no está en marcha, nadie puede enviar nada.
pub(super) async fn link_mode_if_running() -> String {
    let Ok(conn) = malus_de_common::dbus::session().await else {
        return "off".to_string();
    };
    malus_de_common::link::call_if_running(&conn, "GetAirDropMode", &())
        .await
        .unwrap_or_else(|| "off".to_string())
}

pub(super) async fn get_airdrop_status_json_dbus() -> Option<serde_json::Value> {
    let conn = malus_de_common::dbus::session().await.ok()?;
    let reply = conn
        .call_method(
            Some("org.malus_de.Link"),
            "/org/malus_de/Link",
            Some("org.malus_de.Link"),
            "GetAirDropStatusJson",
            &(),
        )
        .await
        .ok()?;
    let raw: String = reply.body().deserialize().ok()?;
    serde_json::from_str(&raw).ok()
}

async fn scan_airdrop_peers_dbus(seconds: u32) -> Vec<(String, String, String)> {
    if let Ok(conn) = malus_de_common::dbus::session().await {
        if let Ok(reply) = conn
            .call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "ScanAirDropPeers",
                &(seconds,),
            )
            .await
        {
            if let Ok(peers) = reply.body().deserialize::<Vec<(String, String, String)>>() {
                return peers;
            }
        }
    }
    Vec::new()
}

pub(super) async fn get_link_mode_dbus() -> String {
    if let Ok(conn) = malus_de_common::dbus::session().await {
        if let Ok(reply) = conn
            .call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "GetAirDropMode",
                &(),
            )
            .await
        {
            if let Ok(mode) = reply.body().deserialize::<String>() {
                return mode;
            }
        }
    }
    "off".to_string()
}


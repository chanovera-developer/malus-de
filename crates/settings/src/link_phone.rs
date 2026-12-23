//! «Teléfono Android» (ADR 0019): sección de Ajustes > General > Malus Link y continuidad
//! con Duplicación de pantalla (`adb`/`scrcpy` + QR/código Wi-Fi), Cámara del teléfono como
//! webcam (`v4l2loopback` + PipeWire) y Continuidad nativa (protocolo KDE Connect).

use crate::general_pane::link_dbus_call;
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, DrawingArea, Entry, Image, Label, Orientation, Stack,
    StackTransitionType,
};
use malus_de_common::i18n::{t, tf};
use malus_de_common::phone::{
    AdbTransport, AndroidMirrorStatus, KdeConnectStatus, PhoneCameraBackend, PhoneCameraFacing,
    PhoneCameraStatus, PhoneContinuityPrefs, V4l2LoopbackState,
};
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch as Switch;
use malus_de_ui::{button, surface};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

fn link_dbus_call_timeout(
    method: &str,
    args: Option<&glib::Variant>,
    reply: &str,
    timeout_ms: i32,
) -> Option<glib::Variant> {
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    conn.call_sync(
        Some("org.malus_de.Link"),
        "/org/malus_de/Link",
        "org.malus_de.Link",
        method,
        args,
        Some(glib::VariantTy::new(reply).ok()?),
        gio::DBusCallFlags::NONE,
        timeout_ms,
        gio::Cancellable::NONE,
    )
    .ok()
}

fn fetch_android_status() -> Option<AndroidMirrorStatus> {
    let (json,) = link_dbus_call("GetAndroidStatusJson", None, "(s)")?.get::<(String,)>()?;
    serde_json::from_str(&json).ok()
}

fn fetch_camera_status() -> Option<PhoneCameraStatus> {
    let (json,) = link_dbus_call("GetPhoneCameraStatusJson", None, "(s)")?.get::<(String,)>()?;
    serde_json::from_str(&json).ok()
}

fn fetch_kdeconnect_status() -> Option<KdeConnectStatus> {
    let (json,) = link_dbus_call("ListKdeConnectDevicesJson", None, "(s)")?.get::<(String,)>()?;
    serde_json::from_str(&json).ok()
}

fn push_phone_prefs(prefs: &PhoneContinuityPrefs) {
    let _ = prefs.save();
    if let Ok(json) = serde_json::to_string(prefs) {
        std::thread::spawn(move || {
            let _ = link_dbus_call("SetPhonePrefsJson", Some(&(json,).to_variant()), "(b)");
        });
    }
}

fn sep() -> GtkBox {
    GtkBox::builder().css_classes(["wifi-hairline-sep"]).build()
}

fn make_switch_row(
    title: &str,
    desc: Option<&str>,
    initial: bool,
    on_toggle: impl Fn(bool) + 'static,
) -> (GtkBox, Switch) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    let col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    col.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );
    if let Some(d) = desc {
        col.append(
            &Label::builder()
                .label(d)
                .css_classes(["card-section-sub"])
                .xalign(0.0)
                .wrap(true)
                .build(),
        );
    }
    let sw = Switch::builder()
        .active(initial)
        .valign(Align::Center)
        .build();
    sw.connect_state_set(move |_, val| {
        on_toggle(val);
        glib::Propagation::Proceed
    });
    row.append(&col);
    row.append(&*sw);
    (row, sw)
}

fn make_select_row(title: &str, select: &Select) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    select.widget().set_valign(Align::Center);
    row.append(select.widget());
    row
}

pub(crate) fn build_android_phone_section(parent_window: &ApplicationWindow) -> GtkBox {
    let section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(6)
        .build();

    let prefs = Rc::new(RefCell::new(PhoneContinuityPrefs::load()));

    // Cabecera de sección: «Teléfono Android» + botón «Guía de configuración…»
    let hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();
    hdr.append(
        &Label::builder()
            .label(t("settings_general.phone_section"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let (guide_wrap, guide_btn) = button::pill(
        t("settings_general.phone_guide_btn"),
        surface::Pill::Soft,
    );
    {
        let win = parent_window.clone();
        guide_btn.connect_clicked(move |_| show_android_setup_guide(&win));
    }
    hdr.append(&guide_wrap);
    section.append(&hdr);

    // =========================================================================
    // 1. Tarjeta de Duplicación de pantalla (ADB + scrcpy)
    // =========================================================================
    let mirror_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let mirror_hdr_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    let mirror_hdr_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .build();
    mirror_hdr_col.append(
        &Label::builder()
            .label(t("settings_general.phone_mirror_title"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .build(),
    );
    mirror_hdr_col.append(
        &Label::builder()
            .label(t("settings_general.phone_mirror_desc"))
            .css_classes(["card-section-sub"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );
    let mirror_tools_note = Label::builder()
        .label("")
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    mirror_hdr_col.append(&mirror_tools_note);
    let (wifi_pair_wrap, wifi_pair_btn) = button::pill(
        t("settings_general.phone_wifi_pair_btn"),
        surface::Pill::Soft,
    );
    wifi_pair_wrap.set_valign(Align::Center);
    mirror_hdr_row.append(&mirror_hdr_col);
    mirror_hdr_row.append(&wifi_pair_wrap);
    mirror_card.append(&mirror_hdr_row);
    mirror_card.append(&sep());

    let adb_devices_box = GtkBox::builder().orientation(Orientation::Vertical).build();
    mirror_card.append(&adb_devices_box);
    mirror_card.append(&sep());

    let (turn_off_row, _) = make_switch_row(
        t("settings_general.phone_mirror_turn_off"),
        None,
        prefs.borrow().mirror_turn_off_screen,
        {
            let p = prefs.clone();
            move |val| {
                p.borrow_mut().mirror_turn_off_screen = val;
                push_phone_prefs(&p.borrow());
            }
        },
    );
    mirror_card.append(&turn_off_row);
    section.append(&surface::section_card(&mirror_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // =========================================================================
    // 2. Tarjeta de Cámara del teléfono como webcam
    // =========================================================================
    let cam_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let cam_status_lbl = Label::builder()
        .label(t("settings_general.phone_cam_checking"))
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .build();
    let cam_syncing = Rc::new(Cell::new(false));
    let (cam_toggle_row, cam_switch) = make_switch_row(
        t("settings_general.phone_cam_title"),
        Some(t("settings_general.phone_cam_desc")),
        false,
        {
            let p = prefs.clone();
            let syncing = cam_syncing.clone();
            let st_lbl = cam_status_lbl.clone();
            move |val| {
                if syncing.get() {
                    return;
                }
                let (w, h) = p.borrow().camera_dimensions();
                let facing = p.borrow().camera_facing.as_str().to_string();
                let fps = p.borrow().camera_fps;
                let mic = p.borrow().camera_mic_enabled;
                let (tx, rx) = async_channel::bounded::<(bool, String)>(1);
                std::thread::spawn(move || {
                    let res = if val {
                        link_dbus_call_timeout(
                            "StartPhoneCamera",
                            Some(&("", facing, w, h, fps, mic).to_variant()),
                            "(bs)",
                            8000,
                        )
                        .and_then(|v| v.get::<(bool, String)>())
                        .unwrap_or_else(|| {
                            (
                                false,
                                t("settings_general.airdrop_link_unavailable").to_string(),
                            )
                        })
                    } else {
                        let ok = link_dbus_call("StopPhoneCamera", None, "(b)")
                            .and_then(|v| v.get::<(bool,)>())
                            .map(|(b,)| b)
                            .unwrap_or(false);
                        (ok, String::new())
                    };
                    let _ = tx.send_blocking(res);
                });
                let st_lbl = st_lbl.clone();
                glib::spawn_future_local(async move {
                    if let Ok((ok, msg)) = rx.recv().await {
                        if ok && val {
                            st_lbl.set_label(t("settings_general.phone_cam_active"));
                        } else if !ok && !msg.is_empty() {
                            st_lbl.set_label(&msg);
                        } else {
                            st_lbl.set_label(t("settings_general.phone_cam_idle"));
                        }
                    }
                });
            }
        },
    );
    cam_card.append(&cam_toggle_row);
    cam_card.append(&sep());

    let facing_select = Select::new(
        &[
            t("settings_general.phone_cam_back"),
            t("settings_general.phone_cam_front"),
        ],
        if prefs.borrow().camera_facing == PhoneCameraFacing::Front {
            1
        } else {
            0
        },
    );
    {
        let p = prefs.clone();
        facing_select.connect_changed(move |idx| {
            p.borrow_mut().camera_facing = if idx == 1 {
                PhoneCameraFacing::Front
            } else {
                PhoneCameraFacing::Back
            };
            push_phone_prefs(&p.borrow());
        });
    }
    cam_card.append(&make_select_row(
        t("settings_general.phone_cam_lens"),
        &facing_select,
    ));
    cam_card.append(&sep());

    let res_select = Select::new(
        &["1080p (Full HD)", "720p (HD)"],
        prefs.borrow().camera_resolution_idx as u32,
    );
    {
        let p = prefs.clone();
        res_select.connect_changed(move |idx| {
            p.borrow_mut().camera_resolution_idx = (idx.min(1)) as u8;
            push_phone_prefs(&p.borrow());
        });
    }
    cam_card.append(&make_select_row(
        t("settings_general.phone_cam_quality"),
        &res_select,
    ));
    cam_card.append(&sep());

    let fps_select = Select::new(
        &["30 fps", "60 fps"],
        if prefs.borrow().camera_fps >= 60 { 1 } else { 0 },
    );
    {
        let p = prefs.clone();
        fps_select.connect_changed(move |idx| {
            p.borrow_mut().camera_fps = if idx == 1 { 60 } else { 30 };
            push_phone_prefs(&p.borrow());
        });
    }
    cam_card.append(&make_select_row(
        t("settings_general.phone_cam_fps"),
        &fps_select,
    ));
    cam_card.append(&sep());

    let (mic_row, _) = make_switch_row(
        t("settings_general.phone_cam_mic"),
        Some(t("settings_general.phone_cam_mic_desc")),
        prefs.borrow().camera_mic_enabled,
        {
            let p = prefs.clone();
            move |val| {
                p.borrow_mut().camera_mic_enabled = val;
                push_phone_prefs(&p.borrow());
            }
        },
    );
    cam_card.append(&mic_row);
    cam_card.append(&sep());

    let cam_footer_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    cam_status_lbl.set_hexpand(true);
    let (setup_cam_wrap, setup_cam_btn) = button::pill(
        t("settings_general.phone_cam_setup_btn"),
        surface::Pill::Soft,
    );
    setup_cam_wrap.set_valign(Align::Center);
    {
        let st_lbl = cam_status_lbl.clone();
        setup_cam_btn.connect_clicked(move |btn| {
            btn.set_sensitive(false);
            let (tx, rx) = async_channel::bounded::<(bool, String)>(1);
            std::thread::spawn(move || {
                let res = link_dbus_call_timeout("SetupPhoneCameraModule", None, "(bs)", 30_000)
                    .and_then(|v| v.get::<(bool, String)>())
                    .unwrap_or_else(|| {
                        (
                            false,
                            t("settings_general.airdrop_link_unavailable").to_string(),
                        )
                    });
                let _ = tx.send_blocking(res);
            });
            let btn = btn.clone();
            let st_lbl = st_lbl.clone();
            glib::spawn_future_local(async move {
                if let Ok((_, msg)) = rx.recv().await {
                    if !msg.is_empty() {
                        st_lbl.set_label(&msg);
                    }
                }
                btn.set_sensitive(true);
            });
        });
    }
    cam_footer_row.append(&cam_status_lbl);
    cam_footer_row.append(&setup_cam_wrap);
    cam_card.append(&cam_footer_row);
    section.append(&surface::section_card(&cam_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // =========================================================================
    // 3. Tarjeta de Continuidad Android (KDE Connect nativo en Rust)
    // =========================================================================
    let kdc_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let (kdc_enable_row, _) = make_switch_row(
        t("settings_general.phone_kdc_title"),
        Some(t("settings_general.phone_kdc_desc")),
        prefs.borrow().kdeconnect_enabled,
        {
            let p = prefs.clone();
            move |val| {
                p.borrow_mut().kdeconnect_enabled = val;
                push_phone_prefs(&p.borrow());
            }
        },
    );
    kdc_card.append(&kdc_enable_row);
    kdc_card.append(&sep());

    let kdc_conflict_lbl = Label::builder()
        .label("")
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .margin_start(14)
        .margin_end(14)
        .margin_top(6)
        .margin_bottom(6)
        .visible(false)
        .build();
    kdc_card.append(&kdc_conflict_lbl);

    let kdc_devices_box = GtkBox::builder().orientation(Orientation::Vertical).build();
    kdc_card.append(&kdc_devices_box);
    kdc_card.append(&sep());

    let (notif_row, _) = make_switch_row(
        t("settings_general.phone_kdc_notifications"),
        None,
        prefs.borrow().sync_notifications,
        {
            let p = prefs.clone();
            move |val| {
                p.borrow_mut().sync_notifications = val;
                push_phone_prefs(&p.borrow());
            }
        },
    );
    let (clip_row, _) = make_switch_row(
        t("settings_general.phone_kdc_clipboard"),
        None,
        prefs.borrow().share_clipboard,
        {
            let p = prefs.clone();
            move |val| {
                p.borrow_mut().share_clipboard = val;
                push_phone_prefs(&p.borrow());
            }
        },
    );
    let (media_row, _) = make_switch_row(
        t("settings_general.phone_kdc_media"),
        None,
        prefs.borrow().sync_media,
        {
            let p = prefs.clone();
            move |val| {
                p.borrow_mut().sync_media = val;
                push_phone_prefs(&p.borrow());
            }
        },
    );
    kdc_card.append(&notif_row);
    kdc_card.append(&sep());
    kdc_card.append(&clip_row);
    kdc_card.append(&sep());
    kdc_card.append(&media_row);
    kdc_card.append(&sep());

    let scan_kdc_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["wifi-pref-row"])
        .build();
    let (scan_kdc_wrap, scan_kdc_btn) = button::pill(
        t("settings_general.phone_kdc_scan_btn"),
        surface::Pill::Soft,
    );
    scan_kdc_wrap.set_halign(Align::End);
    scan_kdc_wrap.set_hexpand(true);
    scan_kdc_row.append(&scan_kdc_wrap);
    kdc_card.append(&scan_kdc_row);
    section.append(&surface::section_card(&kdc_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // Función de refresco completo (ADB + Webcam + KDE Connect)
    let refresh_all: Rc<dyn Fn()> = {
        let adb_box = adb_devices_box.clone();
        let tools_note = mirror_tools_note.clone();
        let cam_lbl = cam_status_lbl.clone();
        let cam_sw = cam_switch.clone();
        let cam_sync = cam_syncing.clone();
        let kdc_box = kdc_devices_box.clone();
        let kdc_conf = kdc_conflict_lbl.clone();
        let prefs_c = prefs.clone();
        Rc::new(move || {
            let (tx, rx) = async_channel::bounded::<(
                Option<AndroidMirrorStatus>,
                Option<PhoneCameraStatus>,
                Option<KdeConnectStatus>,
            )>(1);
            std::thread::spawn(move || {
                let _ = tx.send_blocking((
                    fetch_android_status(),
                    fetch_camera_status(),
                    fetch_kdeconnect_status(),
                ));
            });
            let adb_box = adb_box.clone();
            let tools_note = tools_note.clone();
            let cam_lbl = cam_lbl.clone();
            let cam_sw = cam_sw.clone();
            let cam_sync = cam_sync.clone();
            let kdc_box = kdc_box.clone();
            let kdc_conf = kdc_conf.clone();
            let prefs_c = prefs_c.clone();
            glib::spawn_future_local(async move {
                let Ok((adb_opt, cam_opt, kdc_opt)) = rx.recv().await else {
                    return;
                };
                // 1. Lista ADB
                while let Some(c) = adb_box.first_child() {
                    adb_box.remove(&c);
                }
                match adb_opt {
                    None => {
                        adb_box.append(&empty_row(t("settings_general.airdrop_link_unavailable")));
                    }
                    Some(st) => {
                        if !st.adb_available || !st.scrcpy_available {
                            let mut missing = Vec::new();
                            if !st.adb_available {
                                missing.push("adb (android-tools)");
                            }
                            if !st.scrcpy_available {
                                missing.push("scrcpy");
                            }
                            tools_note.set_label(&tf(
                                "settings_general.phone_missing_tools_fmt",
                                &[("tools", &missing.join(", "))],
                            ));
                            tools_note.set_visible(true);
                        } else {
                            tools_note.set_visible(false);
                        }
                        if st.devices.is_empty() {
                            adb_box.append(&empty_row(t("settings_general.phone_mirror_empty")));
                        } else {
                            for (i, dev) in st.devices.iter().enumerate() {
                                if i > 0 {
                                    adb_box.append(&sep());
                                }
                                let row = GtkBox::builder()
                                    .orientation(Orientation::Horizontal)
                                    .spacing(10)
                                    .css_classes(["wifi-pref-row"])
                                    .build();
                                row.append(
                                    &Image::builder()
                                        .icon_name("phone-symbolic")
                                        .pixel_size(20)
                                        .build(),
                                );
                                let info = GtkBox::builder()
                                    .orientation(Orientation::Vertical)
                                    .spacing(2)
                                    .hexpand(true)
                                    .build();
                                info.append(
                                    &Label::builder()
                                        .label(&dev.model)
                                        .css_classes(["wifi-row-title"])
                                        .xalign(0.0)
                                        .build(),
                                );
                                let sub = format!(
                                    "{} · {}",
                                    if dev.transport == AdbTransport::Wifi {
                                        "Wi-Fi"
                                    } else {
                                        "USB"
                                    },
                                    dev.state
                                );
                                info.append(
                                    &Label::builder()
                                        .label(&sub)
                                        .css_classes(["card-section-sub"])
                                        .xalign(0.0)
                                        .build(),
                                );
                                row.append(&info);

                                let is_mirroring = dev.mirroring_active;
                                let (m_wrap, m_btn) = button::pill(
                                    if is_mirroring {
                                        t("settings_general.phone_stop_btn")
                                    } else {
                                        t("settings_general.phone_mirror_btn")
                                    },
                                    surface::Pill::Accent,
                                );
                                m_btn.set_sensitive(dev.state == "device" && st.scrcpy_available);
                                let serial_m = dev.serial.clone();
                                let p_m = prefs_c.clone();
                                m_btn.connect_clicked(move |btn| {
                                    btn.set_sensitive(false);
                                    let s = serial_m.clone();
                                    let turn_off = p_m.borrow().mirror_turn_off_screen;
                                    std::thread::spawn(move || {
                                        if is_mirroring {
                                            let _ = link_dbus_call(
                                                "StopAndroidMirror",
                                                Some(&(s,).to_variant()),
                                                "(b)",
                                            );
                                        } else {
                                            let _ = link_dbus_call(
                                                "MirrorAndroidDevice",
                                                Some(&(s, turn_off).to_variant()),
                                                "(bs)",
                                            );
                                        }
                                    });
                                });
                                row.append(&m_wrap);

                                let (f_wrap, f_btn) = button::pill(
                                    t("settings_general.phone_forget_btn"),
                                    surface::Pill::Soft,
                                );
                                let serial_f = dev.serial.clone();
                                f_btn.connect_clicked(move |btn| {
                                    btn.set_sensitive(false);
                                    let s = serial_f.clone();
                                    std::thread::spawn(move || {
                                        let _ = link_dbus_call(
                                            "ForgetAndroidDevice",
                                            Some(&(s,).to_variant()),
                                            "(bs)",
                                        );
                                    });
                                });
                                row.append(&f_wrap);
                                adb_box.append(&row);
                            }
                        }
                    }
                }

                // 2. Estado de cámara
                if let Some(cam) = cam_opt {
                    cam_sync.set(true);
                    cam_sw.set_active(cam.active);
                    cam_sync.set(false);
                    let txt = if cam.active {
                        match cam.backend {
                            PhoneCameraBackend::V4l2 => tf(
                                "settings_general.phone_cam_active_v4l2_fmt",
                                &[("dev", cam.v4l2_device.as_deref().unwrap_or("/dev/video"))],
                            ),
                            PhoneCameraBackend::PipeWire => {
                                t("settings_general.phone_cam_active_pw").to_string()
                            }
                            PhoneCameraBackend::None => {
                                t("settings_general.phone_cam_active").to_string()
                            }
                        }
                    } else {
                        match cam.v4l2_state {
                            V4l2LoopbackState::Ready => {
                                t("settings_general.phone_cam_v4l2_ready").to_string()
                            }
                            V4l2LoopbackState::SecureBootBlocked => {
                                t("settings_general.phone_cam_v4l2_secureboot").to_string()
                            }
                            V4l2LoopbackState::DeviceMissing | V4l2LoopbackState::ModuleMissing => {
                                if cam.pipewire_fallback_available {
                                    t("settings_general.phone_cam_v4l2_missing_pw").to_string()
                                } else {
                                    t("settings_general.phone_cam_v4l2_missing").to_string()
                                }
                            }
                        }
                    };
                    cam_lbl.set_label(&txt);
                }

                // 3. Lista KDE Connect
                while let Some(c) = kdc_box.first_child() {
                    kdc_box.remove(&c);
                }
                if let Some(kdc) = kdc_opt {
                    if let Some(reason) = kdc.conflict_reason {
                        kdc_conf.set_label(&reason);
                        kdc_conf.set_visible(true);
                    } else {
                        kdc_conf.set_visible(false);
                    }
                    if kdc.devices.is_empty() {
                        kdc_box.append(&empty_row(t("settings_general.phone_kdc_empty")));
                    } else {
                        for (i, dev) in kdc.devices.iter().enumerate() {
                            if i > 0 {
                                kdc_box.append(&sep());
                            }
                            let row = GtkBox::builder()
                                .orientation(Orientation::Horizontal)
                                .spacing(10)
                                .css_classes(["wifi-pref-row"])
                                .build();
                            row.append(
                                &Image::builder()
                                    .icon_name("phone-symbolic")
                                    .pixel_size(20)
                                    .build(),
                            );
                            let col = GtkBox::builder()
                                .orientation(Orientation::Vertical)
                                .spacing(2)
                                .hexpand(true)
                                .build();
                            col.append(
                                &Label::builder()
                                    .label(&dev.name)
                                    .css_classes(["wifi-row-title"])
                                    .xalign(0.0)
                                    .build(),
                            );
                            let mut meta = Vec::new();
                            if dev.paired {
                                meta.push(t("settings_general.phone_kdc_paired").to_string());
                            }
                            if dev.battery_charge >= 0 {
                                let charge_txt = if dev.battery_charging {
                                    format!("{}% ⚡", dev.battery_charge)
                                } else {
                                    format!("{}%", dev.battery_charge)
                                };
                                meta.push(charge_txt);
                            }
                            if !dev.verification_key.is_empty() && !dev.paired {
                                meta.push(tf(
                                    "settings_general.phone_kdc_key_fmt",
                                    &[("key", &dev.verification_key)],
                                ));
                            }
                            if !dev.reachable {
                                meta.push(t("settings_general.phone_kdc_offline").to_string());
                            }
                            col.append(
                                &Label::builder()
                                    .label(&meta.join(" · "))
                                    .css_classes(["card-section-sub"])
                                    .xalign(0.0)
                                    .wrap(true)
                                    .build(),
                            );
                            row.append(&col);

                            if dev.pending_incoming_pair {
                                let (acc_wrap, acc_btn) = button::pill(
                                    t("settings_general.phone_kdc_accept_btn"),
                                    surface::Pill::Accent,
                                );
                                let id = dev.device_id.clone();
                                acc_btn.connect_clicked(move |b| {
                                    b.set_sensitive(false);
                                    let id = id.clone();
                                    std::thread::spawn(move || {
                                        let _ = link_dbus_call(
                                            "AcceptKdeConnectPair",
                                            Some(&(id,).to_variant()),
                                            "(bs)",
                                        );
                                    });
                                });
                                row.append(&acc_wrap);
                            } else if !dev.paired && dev.reachable {
                                let (p_wrap, p_btn) = button::pill(
                                    t("settings_general.phone_kdc_pair_btn"),
                                    surface::Pill::Accent,
                                );
                                let id = dev.device_id.clone();
                                p_btn.connect_clicked(move |b| {
                                    b.set_sensitive(false);
                                    let id = id.clone();
                                    std::thread::spawn(move || {
                                        let _ = link_dbus_call(
                                            "RequestKdeConnectPair",
                                            Some(&(id,).to_variant()),
                                            "(bs)",
                                        );
                                    });
                                });
                                row.append(&p_wrap);
                            } else if dev.paired {
                                if dev.reachable {
                                    let (ring_wrap, ring_btn) = button::pill(
                                        t("settings_general.phone_kdc_ring_btn"),
                                        surface::Pill::Soft,
                                    );
                                    let id = dev.device_id.clone();
                                    ring_btn.connect_clicked(move |_| {
                                        let id = id.clone();
                                        std::thread::spawn(move || {
                                            let _ = link_dbus_call(
                                                "RingDevice",
                                                Some(&(id,).to_variant()),
                                                "()",
                                            );
                                        });
                                    });
                                    row.append(&ring_wrap);
                                }
                                let (rm_wrap, rm_btn) =
                                    button::pill(t("common.remove"), surface::Pill::Soft);
                                let id = dev.device_id.clone();
                                rm_btn.connect_clicked(move |b| {
                                    b.set_sensitive(false);
                                    let id = id.clone();
                                    std::thread::spawn(move || {
                                        let _ = link_dbus_call(
                                            "UnpairKdeConnectDevice",
                                            Some(&(id,).to_variant()),
                                            "(b)",
                                        );
                                    });
                                });
                                row.append(&rm_wrap);
                            }
                            kdc_box.append(&row);
                        }
                    }
                }
            });
        })
    };

    {
        let win = parent_window.clone();
        let rf = refresh_all.clone();
        wifi_pair_btn.connect_clicked(move |_| {
            let rf_c = rf.clone();
            show_wireless_qr_modal(&win, move || rf_c());
        });
    }
    {
        let rf = refresh_all.clone();
        scan_kdc_btn.connect_clicked(move |_| {
            std::thread::spawn(|| {
                let _ = link_dbus_call("ScanKdeConnect", None, "(b)");
            });
            let rf_c = rf.clone();
            glib::timeout_add_local_once(Duration::from_millis(800), move || rf_c());
        });
    }

    refresh_all();
    section
}

fn empty_row(text: &str) -> Label {
    Label::builder()
        .label(text)
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .margin_start(14)
        .margin_end(14)
        .margin_top(10)
        .margin_bottom(10)
        .build()
}

/// Modal de emparejamiento inalámbrico ADB (Android 11+): código QR + código de 6 dígitos.
fn show_wireless_qr_modal(parent: &ApplicationWindow, on_done: impl Fn() + 'static) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(t("settings_general.phone_wifi_modal_title"))
        .default_width(440)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

    let on_done = Rc::new(on_done);
    let qr_payload: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(22)
        .margin_bottom(16)
        .margin_start(20)
        .margin_end(20)
        .build();
    content.append(
        &Label::builder()
            .label(t("settings_general.phone_wifi_modal_title"))
            .css_classes(["link-privacy-title"])
            .xalign(0.0)
            .build(),
    );

    let tabs_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();
    let (qr_tab_wrap, qr_tab_btn) =
        button::pill(t("settings_general.phone_wifi_tab_qr"), surface::Pill::Accent);
    let (code_tab_wrap, code_tab_btn) =
        button::pill(t("settings_general.phone_wifi_tab_code"), surface::Pill::Soft);
    tabs_row.append(&qr_tab_wrap);
    tabs_row.append(&code_tab_wrap);
    content.append(&tabs_row);

    let stack = Stack::builder()
        .transition_type(StackTransitionType::Crossfade)
        .transition_duration(140)
        .vhomogeneous(false)
        .build();

    // Página 1: Código QR dibujado con `qrcode` en un DrawingArea
    let qr_page = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .build();
    qr_page.append(
        &Label::builder()
            .label(t("settings_general.phone_wifi_qr_desc"))
            .css_classes(["card-section-sub"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );
    let qr_area = DrawingArea::builder()
        .content_width(210)
        .content_height(210)
        .halign(Align::Center)
        .build();
    {
        let payload_ref = qr_payload.clone();
        qr_area.set_draw_func(move |_, cr, w, h| {
            cr.set_source_rgb(1.0, 1.0, 1.0);
            let _ = cr.paint();
            let Some(ref data) = *payload_ref.borrow() else {
                return;
            };
            let Ok(code) = qrcode::QrCode::new(data.as_bytes()) else {
                return;
            };
            let side = code.width();
            if side == 0 {
                return;
            }
            let quiet = 4usize;
            let total = (side + quiet * 2) as f64;
            let cell = (w.min(h) as f64 / total).floor().max(1.0);
            let off_x = (w as f64 - cell * total) * 0.5;
            let off_y = (h as f64 - cell * total) * 0.5;
            cr.set_source_rgb(0.06, 0.07, 0.09);
            for y in 0..side {
                for x in 0..side {
                    if code[(x, y)] == qrcode::Color::Dark {
                        cr.rectangle(
                            off_x + (x + quiet) as f64 * cell,
                            off_y + (y + quiet) as f64 * cell,
                            cell,
                            cell,
                        );
                    }
                }
            }
            let _ = cr.fill();
        });
    }
    qr_page.append(&qr_area);
    let qr_status = Label::builder()
        .label(t("settings_general.phone_wifi_qr_waiting"))
        .css_classes(["card-section-sub"])
        .halign(Align::Center)
        .wrap(true)
        .build();
    qr_page.append(&qr_status);
    stack.add_named(&qr_page, Some("qr"));

    // Página 2: Código de 6 dígitos
    let code_page = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .build();
    code_page.append(
        &Label::builder()
            .label(t("settings_general.phone_wifi_code_desc"))
            .css_classes(["card-section-sub"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );
    let host_entry = Entry::builder()
        .placeholder_text("192.168.1.42:37421")
        .build();
    let code_entry = Entry::builder()
        .placeholder_text(t("settings_general.graft_pair_code_placeholder"))
        .max_length(7)
        .build();
    let code_status = Label::builder()
        .label("")
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .build();
    let (pair_wrap, pair_btn) =
        button::pill(t("settings_general.graft_pair_submit_btn"), surface::Pill::Accent);
    pair_wrap.set_halign(Align::End);
    {
        let h_ent = host_entry.clone();
        let c_ent = code_entry.clone();
        let st_lbl = code_status.clone();
        let dlg_c = dialog.clone();
        let done_c = on_done.clone();
        pair_btn.connect_clicked(move |btn| {
            let addr = h_ent.text().to_string();
            let code = c_ent.text().to_string();
            btn.set_sensitive(false);
            st_lbl.set_visible(false);
            let (tx, rx) = async_channel::bounded::<(bool, String)>(1);
            std::thread::spawn(move || {
                let res = link_dbus_call_timeout(
                    "PairAndroidWithCode",
                    Some(&(addr, code).to_variant()),
                    "(bs)",
                    15_000,
                )
                .and_then(|v| v.get::<(bool, String)>())
                .unwrap_or_else(|| {
                    (
                        false,
                        t("settings_general.airdrop_link_unavailable").to_string(),
                    )
                });
                let _ = tx.send_blocking(res);
            });
            let btn = btn.clone();
            let st_lbl = st_lbl.clone();
            let dlg_c = dlg_c.clone();
            let done_c = done_c.clone();
            glib::spawn_future_local(async move {
                match rx.recv().await {
                    Ok((true, _)) => {
                        done_c();
                        crate::close_attached_modal(&dlg_c);
                    }
                    Ok((false, msg)) => {
                        st_lbl.set_label(&msg);
                        st_lbl.set_visible(true);
                        btn.set_sensitive(true);
                    }
                    Err(_) => btn.set_sensitive(true),
                }
            });
        });
    }
    code_page.append(&host_entry);
    code_page.append(&code_entry);
    code_page.append(&code_status);
    code_page.append(&pair_wrap);
    stack.add_named(&code_page, Some("code"));
    content.append(&stack);

    {
        let st = stack.clone();
        qr_tab_btn.connect_clicked(move |_| st.set_visible_child_name("qr"));
    }
    {
        let st = stack.clone();
        code_tab_btn.connect_clicked(move |_| st.set_visible_child_name("code"));
    }

    let (close_wrap, close_btn) = button::pill(t("common.cancel"), surface::Pill::Soft);
    close_wrap.set_halign(Align::End);
    {
        let dlg = dialog.clone();
        close_btn.connect_clicked(move |_| {
            std::thread::spawn(|| {
                let _ = link_dbus_call("CancelWirelessPairing", None, "(b)");
            });
            crate::close_attached_modal(&dlg);
        });
    }
    content.append(&close_wrap);

    // Pedir QR inicial a malus-de-link
    {
        let (tx, rx) = async_channel::bounded::<(bool, String, u32)>(1);
        std::thread::spawn(move || {
            let res = link_dbus_call("StartWirelessQrPairing", None, "(bsu)")
                .and_then(|v| v.get::<(bool, String, u32)>())
                .unwrap_or_else(|| {
                    (
                        false,
                        t("settings_general.airdrop_link_unavailable").to_string(),
                        0,
                    )
                });
            let _ = tx.send_blocking(res);
        });
        let qr_payload = qr_payload.clone();
        let qr_area = qr_area.clone();
        let qr_status = qr_status.clone();
        glib::spawn_future_local(async move {
            if let Ok((ok, payload_or_err, secs)) = rx.recv().await {
                if ok {
                    *qr_payload.borrow_mut() = Some(payload_or_err);
                    qr_area.queue_draw();
                    qr_status.set_label(&tf(
                        "settings_general.graft_pair_expires_fmt",
                        &[("time", &format!("{}:{:02}", secs / 60, secs % 60))],
                    ));
                } else {
                    qr_status.set_label(&payload_or_err);
                }
            }
        });
    }

    dialog.set_child(Some(&content));
    crate::present_attached_modal(&dialog, parent);
}

fn show_android_setup_guide(parent: &ApplicationWindow) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(t("settings_general.phone_guide_title"))
        .default_width(480)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(22)
        .margin_bottom(16)
        .margin_start(22)
        .margin_end(22)
        .build();
    content.append(
        &Label::builder()
            .label(t("settings_general.phone_guide_title"))
            .css_classes(["link-privacy-title"])
            .xalign(0.0)
            .build(),
    );
    for key in [
        "settings_general.phone_guide_step1",
        "settings_general.phone_guide_step2",
        "settings_general.phone_guide_step3",
        "settings_general.phone_guide_step4",
    ] {
        content.append(
            &Label::builder()
                .label(t(key))
                .css_classes(["link-privacy-text"])
                .xalign(0.0)
                .wrap(true)
                .build(),
        );
    }
    let (ok_wrap, ok_btn) = button::pill(t("settings_wifi.ok_short"), surface::Pill::Accent);
    ok_wrap.set_halign(Align::End);
    ok_wrap.set_margin_top(6);
    {
        let dlg = dialog.clone();
        ok_btn.connect_clicked(move |_| crate::close_attached_modal(&dlg));
    }
    content.append(&ok_wrap);

    dialog.set_child(Some(&content));
    crate::present_attached_modal(&dialog, parent);
}

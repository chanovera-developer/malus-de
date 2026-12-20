use crate::wifi_pane::{
    details_card, details_control_row, details_value_row, detail_kv_row, make_help_circle_button, make_squircle_badge, make_squircle_button,
    wrap_squircle_card, wrap_squircle_round_control, RoundControlStyle, WIFI_BADGE_SQUIRCLE_RADIUS,
    WIFI_CARD_SQUIRCLE_RADIUS,
};
use malus_de_common::i18n::{t, tf};
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, Entry, EventControllerMotion, Image, Label,
    Orientation, PolicyType, Popover, ScrolledWindow, Spinner,
};
use malus_de_common::mac_switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtAdapterInfo {
    pub path: String,
    pub name: String,
    pub alias: String,
    pub address: String,
    pub powered: bool,
    pub discoverable: bool,
    pub discovering: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtDeviceEntry {
    pub path: String,
    pub address: String,
    pub name: String,
    pub icon_name: String,
    pub paired: bool,
    pub bonded: bool,
    pub trusted: bool,
    pub connected: bool,
    pub is_audio: bool,
    pub has_audio_profile_issue: bool,
    pub battery: Option<u8>,
    pub rssi: Option<i16>,
    pub device_type_label: String,
}

#[derive(Debug, Clone, Default)]
pub struct BluetoothSnapshot {
    pub bluez_available: bool,
    pub adapter: Option<BtAdapterInfo>,
    pub my_devices: Vec<BtDeviceEntry>,
    pub nearby_devices: Vec<BtDeviceEntry>,
}

/// Construye el panel completo de **Bluetooth** inspirado fielmente en macOS Tahoe (`Bluetooth.png`).
pub fn create_bluetooth_pane(parent_window: &ApplicationWindow) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .build();

    let pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .css_classes(["wifi-content-pane"])
        .valign(Align::Start)
        .vexpand(false)
        .build();

    let status_banner = Label::builder()
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .valign(Align::Start)
        .vexpand(false)
        .build();

    // =========================================================================
    // 1. Tarjeta Superior: Cabecera Bluetooth + Nota de visibilidad local
    // =========================================================================
    let top_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .valign(Align::Start)
        .vexpand(false)
        .build();

    let header_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-header-section"])
        .build();

    let icon_badge = make_squircle_badge(
        34,
        "bluetooth-active-symbolic",
        18,
        WIFI_BADGE_SQUIRCLE_RADIUS,
    );

    let header_text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .build();

    let bt_title = Label::builder()
        .label(t("settings_bluetooth.title"))
        .css_classes(["card-section-title"])
        .xalign(0.0)
        .build();

    let desc_lbl = Label::builder()
        .use_markup(true)
        .label(t("settings_bluetooth.description_markup"))
        .css_classes(["card-section-sub", "bt-inline-desc"])
        .wrap(true)
        .xalign(0.0)
        .build();

    header_text.append(&bt_title);
    header_text.append(&desc_lbl);

    let bt_switch = Switch::builder()
        .valign(Align::Start)
        .css_classes(["macos-switch"])
        .build();

    header_row.append(&icon_badge);
    header_row.append(&header_text);
    header_row.append(&*bt_switch);
    top_card.append(&header_row);

    let top_sep = GtkBox::builder()
        .css_classes(["wifi-row-separator"])
        .build();
    top_card.append(&top_sep);

    let visibility_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["wifi-active-section"])
        .build();
    let visibility_lbl = Label::builder()
        .label(t("settings_bluetooth.checking_adapter"))
        .css_classes(["card-section-sub"])
        .wrap(true)
        .xalign(0.0)
        .hexpand(true)
        .build();
    visibility_row.append(&visibility_lbl);
    top_card.append(&visibility_row);

    pane.append(&wrap_squircle_card(&top_card, WIFI_CARD_SQUIRCLE_RADIUS));
    pane.append(&status_banner);

    // =========================================================================
    // 2. Sección: Mis dispositivos + Botón '?' debajo a la derecha
    // =========================================================================
    let my_section_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .valign(Align::Start)
        .vexpand(false)
        .build();
    let my_title = Label::builder()
        .label(t("settings_bluetooth.my_devices"))
        .css_classes(["wifi-section-title"])
        .xalign(0.0)
        .valign(Align::Start)
        .vexpand(false)
        .build();
    let my_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .valign(Align::Start)
        .vexpand(false)
        .build();
    my_section_box.append(&my_title);
    my_section_box.append(&wrap_squircle_card(&my_card, WIFI_CARD_SQUIRCLE_RADIUS));

    let help_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .halign(Align::End)
        .valign(Align::Start)
        .vexpand(false)
        .margin_top(2)
        .build();
    let (help_wrap, help_btn) = make_help_circle_button(t("settings_bluetooth.help_tooltip"));
    help_row.append(&help_wrap);
    my_section_box.append(&help_row);

    pane.append(&my_section_box);

    // =========================================================================
    // 3. Sección: Dispositivos cercanos + Spinner de búsqueda
    // =========================================================================
    let nearby_section_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .valign(Align::Start)
        .vexpand(false)
        .build();
    let nearby_hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .valign(Align::Center)
        .build();
    let nearby_title = Label::builder()
        .label(t("settings_bluetooth.nearby_devices"))
        .css_classes(["wifi-section-title"])
        .hexpand(true)
        .xalign(0.0)
        .valign(Align::Center)
        .build();
    let scan_spinner = Spinner::builder()
        .spinning(false)
        .visible(false)
        .valign(Align::Center)
        .build();
    let rescan_btn = Button::builder()
        .icon_name("view-refresh-symbolic")
        .css_classes(["wifi-more-btn"])
        .has_frame(false)
        .valign(Align::Center)
        .tooltip_text(t("settings_bluetooth.rescan_tooltip"))
        .build();
    let rescan_wrap = wrap_squircle_round_control(&rescan_btn, 22, RoundControlStyle::SubtleHover);
    nearby_hdr.append(&nearby_title);
    nearby_hdr.append(&scan_spinner);
    nearby_hdr.append(&rescan_wrap);

    let nearby_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["wifi-card-compact"])
        .valign(Align::Start)
        .vexpand(false)
        .build();

    nearby_section_box.append(&nearby_hdr);
    nearby_section_box.append(&wrap_squircle_card(&nearby_card, WIFI_CARD_SQUIRCLE_RADIUS));
    pane.append(&nearby_section_box);

    scrolled.set_child(Some(&pane));

    // =========================================================================
    // Estado compartido y refresco reactivo vía BlueZ D-Bus
    // =========================================================================
    let latest_snapshot: Rc<RefCell<Option<BluetoothSnapshot>>> = Rc::new(RefCell::new(None));
    let pending_ops: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(HashSet::new()));
    let is_syncing_switch = Rc::new(Cell::new(false));
    let discovery_active = Rc::new(Cell::new(false));
    let refresh_gen = Rc::new(Cell::new(0u64));
    let refresh_slot: Rc<RefCell<Option<Rc<dyn Fn(bool)>>>> = Rc::new(RefCell::new(None));
    let rendered_my_devices: Rc<RefCell<Vec<BtDeviceEntry>>> = Rc::new(RefCell::new(Vec::new()));
    let rendered_nearby_devices: Rc<RefCell<Vec<BtDeviceEntry>>> =
        Rc::new(RefCell::new(Vec::new()));
    let remembered_my_devices: Rc<RefCell<HashMap<String, BtDeviceEntry>>> =
        Rc::new(RefCell::new(HashMap::new()));

    let win_ref = parent_window.clone();
    let snap_ref = latest_snapshot.clone();
    let ops_ref = pending_ops.clone();
    let sync_sw_ref = is_syncing_switch.clone();
    let gen_ref = refresh_gen.clone();
    let sw_ref = bt_switch.clone();
    let vis_ref = visibility_lbl.clone();
    let my_sec_ref = my_section_box.clone();
    let my_card_ref = my_card.clone();
    let near_sec_ref = nearby_section_box.clone();
    let near_card_ref = nearby_card.clone();
    let spinner_ref = scan_spinner.clone();
    let banner_ref = status_banner.clone();
    let slot_inner = refresh_slot.clone();
    let rendered_my_ref = rendered_my_devices.clone();
    let rendered_nearby_ref = rendered_nearby_devices.clone();
    let remembered_my_ref = remembered_my_devices.clone();

    let run_refresh: Rc<dyn Fn(bool)> = Rc::new(move |start_scan: bool| {
        let my_gen = gen_ref.get().wrapping_add(1);
        gen_ref.set(my_gen);

        let snap_dest = snap_ref.clone();
        let ops_c = ops_ref.clone();
        let sync_sw = sync_sw_ref.clone();
        let gen_check = gen_ref.clone();
        let sw = sw_ref.clone();
        let vis_lbl = vis_ref.clone();
        let my_sec = my_sec_ref.clone();
        let my_c = my_card_ref.clone();
        let near_sec = near_sec_ref.clone();
        let near_c = near_card_ref.clone();
        let spin = spinner_ref.clone();
        let banner = banner_ref.clone();
        let win = win_ref.clone();
        let slot = slot_inner.clone();
        let rendered_my = rendered_my_ref.clone();
        let rendered_nearby = rendered_nearby_ref.clone();
        let remembered_my = remembered_my_ref.clone();

        glib::spawn_future_local(async move {
            if start_scan {
                if let Err(err) = ensure_adapter_discovering(true).await {
                    banner.set_label(&tf("settings_bluetooth.err_start_scan", &[("err", &err)]));
                    banner.set_visible(true);
                } else {
                    banner.set_visible(false);
                }
            }
            let mut snap = collect_bluetooth_snapshot().await;
            if gen_check.get() != my_gen {
                return;
            }

            // BlueZ puede omitir momentaneamente Paired/Trusted al emitir actualizaciones.
            // Conservamos los dispositivos ya enlazados en memoria para que Ajustes
            // no haga desaparecer filas durante el refresco cada 3 segundos.
            {
                let mut remembered = remembered_my.borrow_mut();
                for dev in &snap.my_devices {
                    remembered.insert(dev.path.clone(), dev.clone());
                }

                let remembered_paths: HashSet<String> = remembered.keys().cloned().collect();
                snap.nearby_devices
                    .retain(|dev| !remembered_paths.contains(&dev.path));
                snap.my_devices = remembered.values().cloned().collect();
                snap.my_devices.sort_by(|a, b| {
                    b.connected
                        .cmp(&a.connected)
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
            }
            *snap_dest.borrow_mut() = Some(snap.clone());

            let powered = snap.adapter.as_ref().is_some_and(|a| a.powered);
            sync_sw.set(true);
            sw.set_sensitive(snap.adapter.is_some());
            sw.set_active(powered);
            sync_sw.set(false);

            if !snap.bluez_available || snap.adapter.is_none() {
                vis_lbl.set_label(t("settings_bluetooth.no_adapter"));
                my_sec.set_visible(false);
                near_sec.set_visible(false);
                spin.set_spinning(false);
                spin.set_visible(false);
                return;
            }

            let adapter = snap.adapter.as_ref().unwrap();
            if powered {
                vis_lbl.set_label(&tf(
                    "settings_bluetooth.discoverable_as",
                    &[("alias", &adapter.alias)],
                ));
                my_sec.set_visible(true);
                near_sec.set_visible(true);
                let scanning = adapter.discovering || start_scan;
                spin.set_visible(scanning);
                spin.set_spinning(scanning);
            } else {
                vis_lbl.set_label(t("settings_bluetooth.bluetooth_off"));
                my_sec.set_visible(false);
                near_sec.set_visible(false);
                spin.set_spinning(false);
                spin.set_visible(false);
                return;
            }

            let trigger_reload: Rc<dyn Fn(bool)> = {
                let slot_c = slot.clone();
                Rc::new(move |scan| {
                    if let Some(ref f) = *slot_c.borrow() {
                        f(scan);
                    }
                })
            };

            if *rendered_my.borrow() != snap.my_devices {
                populate_bluetooth_devices_card(
                    &my_c,
                    &snap.my_devices,
                    true,
                    &ops_c,
                    &win,
                    &banner,
                    &trigger_reload,
                    &remembered_my,
                );
                *rendered_my.borrow_mut() = snap.my_devices.clone();
            }
            if *rendered_nearby.borrow() != snap.nearby_devices {
                populate_bluetooth_devices_card(
                    &near_c,
                    &snap.nearby_devices,
                    false,
                    &ops_c,
                    &win,
                    &banner,
                    &trigger_reload,
                    &remembered_my,
                );
                *rendered_nearby.borrow_mut() = snap.nearby_devices.clone();
            }
        });
    });

    *refresh_slot.borrow_mut() = Some(run_refresh.clone());

    // Descubrimiento activo + registro de agente BlueZ + sincronización instantánea vía D-Bus
    let dbus_sub: Rc<
        RefCell<Option<(gtk4::gio::DBusConnection, Vec<gtk4::gio::SignalSubscriptionId>)>>,
    > = Rc::new(RefCell::new(None));
    let disc_map = discovery_active.clone();
    let ref_map = run_refresh.clone();
    let dbus_map = dbus_sub.clone();
    pane.connect_map(move |p| {
        disc_map.set(true);
        glib::spawn_future_local(async {
            let _ = malus_de_common::bluetooth::ensure_default_agent_registered().await;
        });
        ref_map(true);

        if dbus_map.borrow().is_none() {
            if let Ok(bus) = gtk4::gio::bus_get_sync(
                gtk4::gio::BusType::System,
                gtk4::gio::Cancellable::NONE,
            ) {
                let pending = Rc::new(RefCell::new(false));
                let schedule_rf: Rc<dyn Fn()> = {
                    let pend = pending.clone();
                    let rf = ref_map.clone();
                    let pw = p.downgrade();
                    Rc::new(move || {
                        if *pend.borrow() {
                            return;
                        }
                        *pend.borrow_mut() = true;
                        let pend_i = pend.clone();
                        let rf_i = rf.clone();
                        let pw_i = pw.clone();
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(180),
                            move || {
                                *pend_i.borrow_mut() = false;
                                if pw_i.upgrade().is_some_and(|w| w.is_mapped()) {
                                    rf_i(false);
                                }
                            },
                        );
                    })
                };

                let rf_props = schedule_rf.clone();
                let sub_props = bus.signal_subscribe(
                    Some("org.bluez"),
                    Some("org.freedesktop.DBus.Properties"),
                    Some("PropertiesChanged"),
                    None,
                    None,
                    gtk4::gio::DBusSignalFlags::NONE,
                    move |_conn, _sender, _path, _iface, _signal, params| {
                        let Some(iface) = params.try_child_get::<String>(0).ok().flatten() else {
                            return;
                        };
                        let Some(dict) =
                            params.try_child_get::<glib::VariantDict>(1).ok().flatten()
                        else {
                            return;
                        };
                        let relevant = (iface == "org.bluez.Adapter1"
                            && (dict.contains("Powered") || dict.contains("Discovering")))
                            || (iface == "org.bluez.Device1"
                                && (dict.contains("Connected")
                                    || dict.contains("Paired")
                                    || dict.contains("Bonded")
                                    || dict.contains("Trusted")
                                    || dict.contains("Name")
                                    || dict.contains("Alias")
                                    || dict.contains("RSSI")))
                            || (iface == "org.bluez.Battery1" && dict.contains("Percentage"));
                        if relevant {
                            rf_props();
                        }
                    },
                );

                let rf_added = schedule_rf.clone();
                let sub_added = bus.signal_subscribe(
                    Some("org.bluez"),
                    Some("org.freedesktop.DBus.ObjectManager"),
                    Some("InterfacesAdded"),
                    None,
                    None,
                    gtk4::gio::DBusSignalFlags::NONE,
                    move |_conn, _sender, _path, _iface, _signal, _params| {
                        rf_added();
                    },
                );

                let rf_removed = schedule_rf;
                let sub_removed = bus.signal_subscribe(
                    Some("org.bluez"),
                    Some("org.freedesktop.DBus.ObjectManager"),
                    Some("InterfacesRemoved"),
                    None,
                    None,
                    gtk4::gio::DBusSignalFlags::NONE,
                    move |_conn, _sender, _path, _iface, _signal, _params| {
                        rf_removed();
                    },
                );

                *dbus_map.borrow_mut() = Some((bus, vec![sub_props, sub_added, sub_removed]));
            }
        }
    });

    let disc_unmap = discovery_active.clone();
    let dbus_unmap = dbus_sub;
    pane.connect_unmap(move |_| {
        if let Some((bus, sub_ids)) = dbus_unmap.borrow_mut().take() {
            for sub_id in sub_ids {
                bus.signal_unsubscribe(sub_id);
            }
        }
        if disc_unmap.replace(false) {
            glib::spawn_future_local(async move {
                let _ = ensure_adapter_discovering(false).await;
            });
        }
    });

    // Switch de encendido/apagado de Bluetooth
    let sync_sw_ev = is_syncing_switch.clone();
    let ref_sw = run_refresh.clone();
    let banner_sw = status_banner.clone();
    let snap_sw = latest_snapshot.clone();
    bt_switch.connect_state_set(move |_, state| {
        if sync_sw_ev.get() {
            return glib::Propagation::Proceed;
        }
        let adapter_path = snap_sw
            .borrow()
            .as_ref()
            .and_then(|s| s.adapter.as_ref().map(|a| a.path.clone()))
            .unwrap_or_else(|| "/org/bluez/hci0".to_string());
        banner_sw.set_label(if state {
            t("settings_bluetooth.enabling")
        } else {
            t("settings_bluetooth.disabling")
        });
        banner_sw.set_visible(true);
        let ref_after = ref_sw.clone();
        let b_after = banner_sw.clone();
        glib::spawn_future_local(async move {
            if let Err(err) = set_adapter_powered(&adapter_path, state).await {
                b_after.set_label(&tf("settings_bluetooth.toggle_failed", &[("err", &err)]));
                b_after.set_visible(true);
            } else {
                b_after.set_visible(false);
            }
            ref_after(state);
        });
        glib::Propagation::Proceed
    });

    // Enlace "Obtén detalles..."
    let win_gd = parent_window.clone();
    let snap_gd = latest_snapshot.clone();
    desc_lbl.connect_activate_link(move |_, uri| {
        if uri == "details" {
            if let Some(ref snap) = *snap_gd.borrow() {
                show_bluetooth_adapter_details_dialog(&win_gd, snap);
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });

    // Botón refrescar búsqueda cercana
    let ref_rescan = run_refresh.clone();
    rescan_btn.connect_clicked(move |_| {
        ref_rescan(true);
    });

    // Popover de ayuda '?'
    let help_popover = Popover::builder()
        .has_arrow(false)
        .css_classes(["wifi-macos-popover"])
        .build();
    let help_pop_box = GtkBox::builder().orientation(Orientation::Vertical).build();
    let help_lbl_pop = Label::builder()
        .label(t("settings_bluetooth.help_body"))
        .wrap(true)
        .max_width_chars(38)
        .xalign(0.0)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();
    help_pop_box.append(&help_lbl_pop);
    help_popover.set_child(Some(&help_pop_box));
    help_btn.set_popover(Some(&help_popover));

    // Refresco periódico únicamente mientras el panel esté mapeado (se detiene al cambiar de panel)
    let timer_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    {
        let timer_slot = timer_source.clone();
        let ref_timer = run_refresh.clone();
        pane.connect_map(move |p| {
            if timer_slot.borrow().is_some() {
                return;
            }
            let p_weak = p.downgrade();
            let ref_cb = ref_timer.clone();
            let slot_clear = timer_slot.clone();
            let id = glib::timeout_add_local(std::time::Duration::from_secs(3), move || {
                let Some(w) = p_weak.upgrade() else {
                    let _ = slot_clear.borrow_mut().take();
                    return glib::ControlFlow::Break;
                };
                if w.is_mapped() {
                    // Consultar el estado de conexión sin reiniciar el escaneo ni
                    // reconstruir la lista de dispositivos.
                    ref_cb(false);
                    glib::ControlFlow::Continue
                } else {
                    let _ = slot_clear.borrow_mut().take();
                    glib::ControlFlow::Break
                }
            });
            *timer_slot.borrow_mut() = Some(id);
        });
    }
    {
        let timer_slot = timer_source;
        pane.connect_unmap(move |_| {
            if let Some(id) = timer_slot.borrow_mut().take() {
                id.remove();
            }
        });
    }

    let public_refresh: Rc<dyn Fn()> = Rc::new(move || {
        run_refresh(true);
    });

    (scrolled, public_refresh)
}

fn populate_bluetooth_devices_card(
    card: &GtkBox,
    devices: &[BtDeviceEntry],
    is_my_devices: bool,
    pending_ops: &Rc<RefCell<HashSet<String>>>,
    parent_window: &ApplicationWindow,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn(bool)>,
    remembered_my_devices: &Rc<RefCell<HashMap<String, BtDeviceEntry>>>,
) {
    while let Some(child) = card.first_child() {
        card.remove(&child);
    }

    if devices.is_empty() {
        let empty = Label::builder()
            .label(if is_my_devices {
                t("settings_bluetooth.empty_saved")
            } else {
                t("settings_bluetooth.searching")
            })
            .css_classes(["card-section-sub"])
            .xalign(if is_my_devices { 0.0 } else { 0.5 })
            .halign(if is_my_devices {
                Align::Start
            } else {
                Align::Center
            })
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(14)
            .margin_end(14)
            .build();
        card.append(&empty);
        return;
    }

    for (idx, dev) in devices.iter().enumerate() {
        if idx > 0 {
            let sep = GtkBox::builder()
                .css_classes(["wifi-row-separator"])
                .build();
            card.append(&sep);
        }

        let row_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(10)
            .css_classes(["bt-device-row"])
            .build();
        if is_my_devices && dev.connected {
            row_box.add_css_class("bt-device-row-active");
        }

        let dev_icon = Image::builder()
            .icon_name(&dev.icon_name)
            .pixel_size(24)
            .valign(Align::Center)
            .css_classes(["bt-device-icon"])
            .build();
        row_box.append(&dev_icon);

        let info_col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(1)
            .hexpand(true)
            .valign(Align::Center)
            .build();

        let name_lbl = Label::builder()
            .label(&dev.name)
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();

        let in_progress = pending_ops.borrow().contains(&dev.path);
        let subtitle_text = if in_progress {
            if dev.has_audio_profile_issue {
                t("settings_bluetooth.reconnecting_audio").to_string()
            } else if dev.connected {
                t("settings_bluetooth.disconnecting").to_string()
            } else if !dev.paired {
                t("settings_bluetooth.pairing").to_string()
            } else {
                t("settings_bluetooth.connecting").to_string()
            }
        } else if is_my_devices {
            if dev.has_audio_profile_issue {
                t("settings_bluetooth.connected_no_audio").to_string()
            } else {
                format_my_device_subtitle(dev.connected, dev.battery)
            }
        } else if let Some(rssi) = dev.rssi {
            tf(
                "settings_bluetooth.nearby_signal_sub",
                &[
                    ("device_type", &dev.device_type_label),
                    ("rssi", &rssi.to_string()),
                ],
            )
        } else {
            dev.device_type_label.clone()
        };

        let sub_lbl = Label::builder()
            .label(&subtitle_text)
            .css_classes(["card-section-sub"])
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();

        info_col.append(&name_lbl);
        info_col.append(&sub_lbl);

        // Hacer clic en el área de texto/icono también permite conectar/desconectar/activar audio
        let row_click_btn = Button::builder()
            .child(&info_col)
            .has_frame(false)
            .hexpand(true)
            .css_classes(["wifi-row-btn"])
            .build();
        row_box.append(&row_click_btn);

        let right_controls = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .valign(Align::Center)
            .build();

        let action_label = if dev.has_audio_profile_issue {
            t("settings_bluetooth.reconnect_audio_button")
        } else if dev.connected {
            t("settings_bluetooth.disconnect_button")
        } else {
            t("settings_bluetooth.connect_button")
        };
        let (action_wrap, action_btn) =
            make_squircle_button(action_label, dev.has_audio_profile_issue, None);
        action_btn.set_sensitive(!in_progress);
        let always_show_action = dev.has_audio_profile_issue || in_progress;
        action_wrap.set_visible(always_show_action);
        right_controls.append(&action_wrap);

        if !always_show_action {
            let motion = EventControllerMotion::new();
            let wrap_enter = action_wrap.clone();
            motion.connect_enter(move |_, _, _| {
                wrap_enter.set_visible(true);
            });
            let wrap_leave = action_wrap.clone();
            motion.connect_leave(move |_| {
                wrap_leave.set_visible(false);
            });
            row_box.add_controller(motion);
        }

        let trigger_toggle: Rc<dyn Fn()> = {
            let dev_c = dev.clone();
            let ops_c = pending_ops.clone();
            let ban_c = banner.clone();
            let rel_c = trigger_reload.clone();
            Rc::new(move || {
                if ops_c.borrow().contains(&dev_c.path) {
                    return;
                }
                ops_c.borrow_mut().insert(dev_c.path.clone());
                rel_c(false);

                let d = dev_c.clone();
                let ops_done = ops_c.clone();
                let ban_done = ban_c.clone();
                let rel_done = rel_c.clone();
                glib::spawn_future_local(async move {
                    let res = if d.has_audio_profile_issue {
                        reconnect_bt_audio_device(&d.path, &d.address).await
                    } else if d.connected {
                        disconnect_bt_device(&d.path).await
                    } else if d.paired {
                        connect_bt_device(&d.path, &d.address, d.is_audio).await
                    } else {
                        pair_and_connect_bt_device(&d.path, &d.address, d.is_audio).await
                    };
                    ops_done.borrow_mut().remove(&d.path);
                    match res {
                        Ok(()) => ban_done.set_visible(false),
                        Err(err) => {
                            ban_done.set_label(&tf(
                                "settings_bluetooth.device_error",
                                &[("name", &d.name), ("err", &err)],
                            ));
                            ban_done.set_visible(true);
                        }
                    }
                    // Reanudar búsqueda si fue pausada durante Pair/Connect
                    rel_done(true);
                });
            })
        };

        let t1 = trigger_toggle.clone();
        row_click_btn.connect_clicked(move |_| t1());
        let t2 = trigger_toggle.clone();
        action_btn.connect_clicked(move |_| t2());

        if is_my_devices {
            let info_glyph = Label::builder()
                .label("i")
                .css_classes(["bt-info-glyph"])
                .halign(Align::Center)
                .valign(Align::Center)
                .build();
            let info_btn = Button::builder()
                .child(&info_glyph)
                .css_classes(["wifi-more-btn"])
                .has_frame(false)
                .valign(Align::Center)
                .tooltip_text(t("settings_bluetooth.device_info_tooltip"))
                .build();
            let info_wrap =
                wrap_squircle_round_control(&info_btn, 20, RoundControlStyle::CircleOutline);
            right_controls.append(&info_wrap);

            let win_d = parent_window.clone();
            let dev_d = dev.clone();
            let ban_d = banner.clone();
            let rel_d = trigger_reload.clone();
            let remembered_d = remembered_my_devices.clone();
            info_btn.connect_clicked(move |_| {
                show_bt_device_details_dialog(&win_d, &dev_d, &ban_d, &rel_d, &remembered_d);
            });
        }

        row_box.append(&right_controls);
        card.append(&row_box);
    }
}

fn show_bluetooth_adapter_details_dialog(parent: &ApplicationWindow, snap: &BluetoothSnapshot) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_bluetooth.adapter_dialog_title"))
        .default_width(390)
        .build();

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

    if let Some(ref adapter) = snap.adapter {
        card.append(&detail_kv_row(t("settings_bluetooth.field_visible_name"), &adapter.alias));
        card.append(&detail_kv_row(t("settings_bluetooth.field_controller"), &adapter.name));
        card.append(&detail_kv_row(t("settings_bluetooth.field_mac_address"), &adapter.address));
        card.append(&detail_kv_row(
            t("settings_bluetooth.field_state"),
            if adapter.powered {
                t("settings_bluetooth.state_on")
            } else {
                t("settings_bluetooth.state_off")
            },
        ));
        card.append(&detail_kv_row(
            t("settings_bluetooth.field_visibility"),
            if adapter.discoverable {
                t("settings_bluetooth.visibility_discoverable")
            } else {
                t("settings_bluetooth.visibility_hidden")
            },
        ));
        card.append(&detail_kv_row(
            t("settings_bluetooth.field_saved_devices"),
            &snap.my_devices.len().to_string(),
        ));
    } else {
        card.append(&detail_kv_row(t("settings_bluetooth.field_adapter"), t("settings_bluetooth.adapter_not_detected")));
    }

    vbox.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let (ok_wrap, ok_btn) = make_squircle_button(t("common.ok"), true, None);
    ok_wrap.set_halign(Align::End);
    let d_c = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&d_c));
    vbox.append(&ok_wrap);

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn show_bt_device_details_dialog(
    parent: &ApplicationWindow,
    dev: &BtDeviceEntry,
    banner: &Label,
    trigger_reload: &Rc<dyn Fn(bool)>,
    remembered_my_devices: &Rc<RefCell<HashMap<String, BtDeviceEntry>>>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(&dev.name)
        .default_width(500)
        .build();

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(20)
        .margin_bottom(20)
        .margin_start(20)
        .margin_end(20)
        .build();

    // Nombre (alias de BlueZ), editable como en macOS: texto gris alineado a la derecha.
    let name_entry = Entry::builder()
        .text(&dev.name)
        .css_classes(["wifi-details-entry", "bt-details-name-entry"])
        .xalign(1.0)
        .hexpand(true)
        .has_frame(false)
        .build();
    let name_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(16)
        .css_classes(["wifi-pref-row", "wifi-details-row"])
        .build();
    name_row.append(
        &Label::builder()
            .label(t("settings_bluetooth.field_name"))
            .css_classes(["wifi-details-title"])
            .xalign(0.0)
            .build(),
    );
    name_row.append(&name_entry);
    content.append(&details_card(&[name_row]));

    // Tipo, dirección MAC, versión (si BlueZ la conoce) y reconexión automática (`Trusted`).
    let (version_row, version_lbl) =
        details_value_row(t("settings_bluetooth.field_version"), "");
    version_row.set_visible(false);
    let trust_sw = Switch::builder()
        .active(dev.trusted)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    let path_trust = dev.path.clone();
    let rel_trust = trigger_reload.clone();
    trust_sw.connect_state_set(move |_, val| {
        let p = path_trust.clone();
        let r = rel_trust.clone();
        glib::spawn_future_local(async move {
            let _ = set_device_trusted(&p, val).await;
            r(false);
        });
        glib::Propagation::Proceed
    });
    content.append(&details_card(&[
        details_value_row(t("settings_bluetooth.field_device_type"), &dev.device_type_label).0,
        details_value_row(t("settings_bluetooth.field_mac_address"), &dev.address).0,
        version_row.clone(),
        details_control_row(t("settings_bluetooth.auto_reconnect"), None, trust_sw.upcast_ref()),
    ]));

    // Alias y versión se leen aparte: la instantánea de la lista no los trae.
    {
        let path = dev.path.clone();
        let original = dev.name.clone();
        let (entry, row, lbl) = (name_entry.clone(), version_row.clone(), version_lbl.clone());
        glib::spawn_future_local(async move {
            let Ok(info) = malus_de_common::bluetooth::read_device_extra_info(&path).await else {
                return;
            };
            if let Some(alias) = info.alias {
                if entry.text() == original.as_str() {
                    entry.set_text(&alias);
                }
            }
            if let Some(ver) = info.version {
                lbl.set_label(&ver);
                row.set_visible(true);
            }
        });
    }

    // Pie: Olvidar…, Conectar/Desconectar (según el estado) y Listo.
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .css_classes(["wifi-details-footer"])
        .build();

    let (forget_wrap, forget_btn) =
        make_squircle_button(t("settings_bluetooth.forget_device_button"), false, None);
    let d_f = dialog.clone();
    let dev_path_f = dev.path.clone();
    let dev_name_f = dev.name.clone();
    let ban_f = banner.clone();
    let rel_f = trigger_reload.clone();
    let remembered_f = remembered_my_devices.clone();
    forget_btn.connect_clicked(move |_| {
        crate::close_attached_modal(&d_f);
        let p = dev_path_f.clone();
        let n = dev_name_f.clone();
        let b = ban_f.clone();
        let r = rel_f.clone();
        let remembered_done = remembered_f.clone();
        glib::spawn_future_local(async move {
            if let Err(err) = remove_bt_device(&p).await {
                b.set_label(&tf(
                    "settings_bluetooth.forget_device_failed",
                    &[("name", &n), ("err", &err)],
                ));
                b.set_visible(true);
            } else {
                remembered_done.borrow_mut().remove(&p);
                b.set_visible(false);
            }
            r(false);
        });
    });
    footer.append(&forget_wrap);

    // (conectado, audio sin perfil): decide la acción y el texto del botón.
    let link_state = Rc::new(Cell::new((dev.connected, dev.has_audio_profile_issue)));
    let link_label = |(connected, audio_issue): (bool, bool)| {
        if audio_issue {
            t("settings_bluetooth.reconnect_audio_button")
        } else if connected {
            t("settings_bluetooth.disconnect_button")
        } else {
            t("settings_bluetooth.connect_button")
        }
    };
    let (toggle_wrap, toggle_btn) =
        make_squircle_button(link_label(link_state.get()), false, None);
    let dev_t = dev.clone();
    let ban_t = banner.clone();
    let rel_t = trigger_reload.clone();
    let wrap_t = toggle_wrap.clone();
    toggle_btn.connect_clicked(move |btn| {
        let (connected, audio_issue) = link_state.get();
        btn.set_sensitive(false);
        wrap_t.set_sensitive(false);
        let d = dev_t.clone();
        let b = ban_t.clone();
        let r = rel_t.clone();
        let (btn, wrap, state) = (btn.clone(), wrap_t.clone(), link_state.clone());
        glib::spawn_future_local(async move {
            let res = if audio_issue {
                reconnect_bt_audio_device(&d.path, &d.address).await
            } else if connected {
                disconnect_bt_device(&d.path).await
            } else {
                connect_bt_device(&d.path, &d.address, d.is_audio).await
            };
            match res {
                Ok(()) => {
                    let next = if audio_issue || !connected { (true, false) } else { (false, false) };
                    state.set(next);
                    btn.set_label(link_label(next));
                    b.set_visible(false);
                }
                Err(err) => {
                    b.set_label(&tf(
                        "settings_bluetooth.device_error",
                        &[("name", &d.name), ("err", &err)],
                    ));
                    b.set_visible(true);
                }
            }
            btn.set_sensitive(true);
            wrap.set_sensitive(true);
            r(false);
        });
    });
    footer.append(&toggle_wrap);

    // Todo a la derecha: el espaciador va primero.
    footer.prepend(&GtkBox::builder().hexpand(true).build());

    let (done_wrap, done_btn) =
        make_squircle_button(t("settings_bluetooth.done_button"), true, None);
    done_wrap.set_width_request(64);
    let d_ok = dialog.clone();
    let entry_ok = name_entry.clone();
    let path_ok = dev.path.clone();
    let name_ok = dev.name.clone();
    let ban_ok = banner.clone();
    let rel_ok = trigger_reload.clone();
    let apply_and_close = Rc::new(move || {
        let new_name = entry_ok.text().trim().to_string();
        crate::close_attached_modal(&d_ok);
        if new_name.is_empty() || new_name == name_ok {
            return;
        }
        let (p, n, b, r) = (path_ok.clone(), name_ok.clone(), ban_ok.clone(), rel_ok.clone());
        glib::spawn_future_local(async move {
            if let Err(err) = malus_de_common::bluetooth::set_device_alias(&p, &new_name).await {
                b.set_label(&tf(
                    "settings_bluetooth.rename_failed",
                    &[("name", &n), ("err", &err)],
                ));
                b.set_visible(true);
            }
            r(false);
        });
    });
    let apply_c = apply_and_close.clone();
    done_btn.connect_clicked(move |_| apply_c());
    name_entry.connect_activate(move |_| apply_and_close());
    footer.append(&done_wrap);

    let vbox = GtkBox::builder().orientation(Orientation::Vertical).build();
    vbox.append(&content);
    vbox.append(&GtkBox::builder().css_classes(["wifi-details-footer-sep"]).build());
    vbox.append(&footer);
    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

// =========================================================================
// Backend BlueZ (org.bluez D-Bus) y utilidades de clasificación testables
// =========================================================================

pub(crate) fn format_my_device_subtitle(connected: bool, battery: Option<u8>) -> String {
    match (connected, battery) {
        (true, Some(pct)) => tf(
            "settings_bluetooth.connected_battery",
            &[("pct", &pct.to_string())],
        ),
        (true, None) => t("settings_bluetooth.connected").to_string(),
        (false, _) => t("settings_bluetooth.not_connected").to_string(),
    }
}

pub(crate) fn resolve_bt_icon_and_type(raw_icon: &str, name: &str) -> (String, String) {
    let icon_l = raw_icon.to_lowercase();
    let name_l = name.to_lowercase();
    if icon_l.contains("audio-headset")
        || icon_l.contains("audio-headphones")
        || name_l.contains("airpods")
        || name_l.contains("buds")
        || name_l.contains("headset")
        || name_l.contains("headphones")
        || name_l.contains("wh-")
        || name_l.contains("wf-")
        || name_l.contains("beats")
    {
        (
            "audio-headset-symbolic".to_string(),
            t("settings_bluetooth.type_headphones").to_string(),
        )
    } else if icon_l.contains("audio-card")
        || icon_l.contains("speaker")
        || name_l.contains("speaker")
    {
        ("audio-speakers-symbolic".to_string(), t("settings_bluetooth.type_speaker").to_string())
    } else if icon_l.contains("input-keyboard")
        || name_l.contains("keyboard")
        || name_l.contains("teclado")
    {
        ("input-keyboard-symbolic".to_string(), t("settings_bluetooth.type_keyboard").to_string())
    } else if icon_l.contains("input-mouse")
        || name_l.contains("mouse")
        || name_l.contains("ratón")
        || name_l.contains("raton")
    {
        ("input-mouse-symbolic".to_string(), t("settings_bluetooth.type_mouse").to_string())
    } else if icon_l.contains("input-gaming")
        || name_l.contains("controller")
        || name_l.contains("gamepad")
        || name_l.contains("dualsense")
        || name_l.contains("xbox")
    {
        ("input-gaming-symbolic".to_string(), t("settings_bluetooth.type_controller").to_string())
    } else if icon_l.contains("phone")
        || name_l.contains("iphone")
        || name_l.contains("pixel")
        || name_l.contains("galaxy")
    {
        ("phone-symbolic".to_string(), t("settings_bluetooth.type_phone").to_string())
    } else if icon_l.contains("computer") || name_l.contains("macbook") || name_l.contains("laptop")
    {
        ("computer-symbolic".to_string(), t("settings_bluetooth.type_computer").to_string())
    } else {
        (
            "bluetooth-active-symbolic".to_string(),
            t("settings_bluetooth.type_generic").to_string(),
        )
    }
}

#[cfg(test)]
pub(crate) fn classify_bluetooth_devices(
    raw_devices: Vec<BtDeviceEntry>,
) -> (Vec<BtDeviceEntry>, Vec<BtDeviceEntry>) {
    let mut my_devices = Vec::new();
    let mut nearby_devices = Vec::new();

    for dev in raw_devices {
        if dev.paired || dev.bonded || dev.connected {
            my_devices.push(dev);
        } else if dev.rssi.is_some() {
            nearby_devices.push(dev);
        }
    }

    my_devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    nearby_devices.sort_by(|a, b| {
        b.trusted
            .cmp(&a.trusted)
            .then_with(|| b.rssi.unwrap_or(i16::MIN).cmp(&a.rssi.unwrap_or(i16::MIN)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    (my_devices, nearby_devices)
}

fn from_common_bt_device(dev: malus_de_common::bluetooth::BtDeviceInfo) -> BtDeviceEntry {
    let (icon_name, device_type_label) = resolve_bt_icon_and_type(&dev.raw_icon, &dev.name);
    BtDeviceEntry {
        path: dev.path,
        address: dev.address,
        name: dev.name,
        icon_name,
        paired: dev.paired,
        bonded: dev.bonded,
        trusted: dev.trusted,
        connected: dev.connected,
        is_audio: dev.is_audio,
        has_audio_profile_issue: dev.has_audio_profile_issue,
        battery: dev.battery,
        rssi: dev.rssi,
        device_type_label,
    }
}

async fn collect_bluetooth_snapshot() -> BluetoothSnapshot {
    let snap = malus_de_common::bluetooth::collect_bluetooth_snapshot().await;
    let adapter = snap.adapter.map(|a| BtAdapterInfo {
        path: a.path,
        name: a.name,
        alias: a.alias,
        address: a.address,
        powered: a.powered,
        discoverable: a.discoverable,
        discovering: a.discovering,
    });
    let my_devices = snap
        .my_devices
        .into_iter()
        .map(from_common_bt_device)
        .collect();
    let nearby_devices = snap
        .nearby_devices
        .into_iter()
        .map(from_common_bt_device)
        .collect();

    BluetoothSnapshot {
        bluez_available: snap.bluez_available,
        adapter,
        my_devices,
        nearby_devices,
    }
}

async fn ensure_adapter_discovering(enable: bool) -> Result<(), String> {
    malus_de_common::bluetooth::set_adapter_discovering(enable, true).await
}

async fn set_adapter_powered(adapter_path: &str, powered: bool) -> Result<(), String> {
    malus_de_common::bluetooth::set_adapter_powered(Some(adapter_path), powered).await
}

async fn connect_bt_device(path: &str, address: &str, is_audio: bool) -> Result<(), String> {
    malus_de_common::bluetooth::connect_device_and_ensure_audio(path, address, is_audio).await
}

async fn reconnect_bt_audio_device(path: &str, address: &str) -> Result<(), String> {
    malus_de_common::bluetooth::reconnect_audio_device(path, address).await
}

async fn disconnect_bt_device(path: &str) -> Result<(), String> {
    malus_de_common::bluetooth::disconnect_device(path).await
}

async fn set_device_trusted(path: &str, trusted: bool) -> Result<(), String> {
    malus_de_common::bluetooth::set_device_trusted(path, trusted).await
}

async fn pair_and_connect_bt_device(
    path: &str,
    address: &str,
    is_audio: bool,
) -> Result<(), String> {
    malus_de_common::bluetooth::pair_and_connect_device(path, address, is_audio).await
}

async fn remove_bt_device(path: &str) -> Result<(), String> {
    malus_de_common::bluetooth::remove_device(path).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_paired_and_nearby_bluetooth_devices_cleanly() {
        let raw = vec![
            BtDeviceEntry {
                path: "/org/bluez/hci0/dev_11_22".into(),
                address: "11:22:33:44:55:66".into(),
                name: "Cristian Graciano’s AirPods".into(),
                icon_name: "audio-headset-symbolic".into(),
                paired: true,
                bonded: true,
                trusted: true,
                connected: false,
                is_audio: true,
                has_audio_profile_issue: false,
                battery: None,
                rssi: None,
                device_type_label: "Auriculares".into(),
            },
            BtDeviceEntry {
                path: "/org/bluez/hci0/dev_AA_BB".into(),
                address: "AA:BB:CC:DD:EE:FF".into(),
                name: "Keychron K3".into(),
                icon_name: "input-keyboard-symbolic".into(),
                paired: true,
                bonded: true,
                trusted: true,
                connected: true,
                is_audio: false,
                has_audio_profile_issue: false,
                battery: Some(85),
                rssi: None,
                device_type_label: "Teclado".into(),
            },
            BtDeviceEntry {
                path: "/org/bluez/hci0/dev_CC_DD".into(),
                address: "CC:DD:EE:FF:00:11".into(),
                name: "CC:DD:EE:FF:00:11".into(),
                icon_name: "bluetooth-active-symbolic".into(),
                paired: false,
                bonded: false,
                trusted: false,
                connected: false,
                is_audio: false,
                has_audio_profile_issue: false,
                battery: None,
                rssi: Some(-80),
                device_type_label: "Dispositivo Bluetooth".into(),
            },
            BtDeviceEntry {
                path: "/org/bluez/hci0/dev_EE_FF".into(),
                address: "EE:FF:00:11:22:33".into(),
                name: "Sony WH-1000XM5".into(),
                icon_name: "audio-headset-symbolic".into(),
                paired: false,
                bonded: false,
                trusted: false,
                connected: false,
                is_audio: true,
                has_audio_profile_issue: false,
                battery: None,
                rssi: Some(-52),
                device_type_label: "Auriculares".into(),
            },
        ];

        let (my, nearby) = classify_bluetooth_devices(raw);
        assert_eq!(my.len(), 2);
        assert_eq!(my[0].name, "Keychron K3");
        assert!(my[0].connected);
        assert_eq!(
            format_my_device_subtitle(my[0].connected, my[0].battery),
            "Conectado · Batería 85%"
        );
        assert_eq!(
            format_my_device_subtitle(my[1].connected, my[1].battery),
            "Sin conexión"
        );

        // Los cercanos pueden aparecer inicialmente solo con su dirección MAC.
        assert_eq!(nearby.len(), 2);
        assert_eq!(nearby[0].name, "Sony WH-1000XM5");
        assert_eq!(nearby[1].name, "CC:DD:EE:FF:00:11");
    }

    #[test]
    fn resolves_bluetooth_icons_and_types() {
        assert_eq!(
            resolve_bt_icon_and_type("", "Cristian’s AirPods"),
            ("audio-headset-symbolic".into(), "Auriculares".into())
        );
        assert_eq!(
            resolve_bt_icon_and_type("input-mouse", "MX Master 3S"),
            ("input-mouse-symbolic".into(), "Ratón".into())
        );
        assert_eq!(
            resolve_bt_icon_and_type("input-keyboard", "Magic Keyboard"),
            ("input-keyboard-symbolic".into(), "Teclado".into())
        );
    }
}

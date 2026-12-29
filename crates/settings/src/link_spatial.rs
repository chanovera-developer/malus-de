//! Continuidad entre equipos (Graft, ADR 0025), en Ajustes > General > PollenDrop y continuidad:
//! Control Universal, y extender el escritorio o mandar una ventana a otro equipo.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Label, Orientation};
use malus_de_common::graft::MyDevice;
use malus_de_common::i18n::t;
use malus_de_common::spatial::{SpatialConfig, SpatialStatusSnapshot};
use malus_de_ui::select::Select;
use malus_de_ui::surface::Pill;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{button, list};

use crate::general_pane::link_dbus_call;
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;

const SIZES: [(u32, u32); 4] = [(1920, 1080), (2560, 1440), (1600, 900), (1280, 720)];
const SIDES: [&str; 2] = ["right", "left"];
const FRAMES: u32 = 30;

fn save(cfg: &SpatialConfig) {
    let _ = cfg.save();
    let args = (
        cfg.universal_control_enabled,
        cfg.push_through_edge,
        cfg.auto_reconnect,
        cfg.left_edge_device.clone().unwrap_or_default(),
        cfg.right_edge_device.clone().unwrap_or_default(),
    );
    std::thread::spawn(move || {
        let _ = link_dbus_call("SetUniversalControlConfig", Some(&args.to_variant()), "(b)");
    });
}

fn device_name(device: &MyDevice) -> String {
    if device.alias.is_empty() {
        device.fingerprint.chars().take(12).collect()
    } else {
        device.alias.clone()
    }
}

/// El lugar de `fingerprint` en un selector que empieza por «Desactivado».
fn edge_index(devices: &[MyDevice], fingerprint: Option<&str>) -> u32 {
    fingerprint
        .and_then(|fp| devices.iter().position(|d| d.fingerprint.eq_ignore_ascii_case(fp)))
        .map_or(0, |i| i as u32 + 1)
}

/// Lo que devuelve `work`, fuera del hilo de la interfaz.
async fn in_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(work());
    });
    rx.recv().await.ok()
}

fn json<T: serde::de::DeserializeOwned>(method: &str) -> Option<T> {
    let (text,) = link_dbus_call(method, None, "(s)")?.get::<(String,)>()?;
    serde_json::from_str(&text).ok()
}

/// Un botón que empieza algo en otro equipo y, mientras dura, lo termina.
struct Session {
    button: gtk4::Button,
    active: Cell<bool>,
    start: &'static str,
    stop: &'static str,
    running: &'static str,
}

impl Session {
    fn set_active(&self, active: bool, status: &Label) {
        self.active.set(active);
        self.button.set_label(t(if active { self.stop } else { self.start }));
        status.set_label(t(if active { self.running } else { "settings_general.spatial_status_idle" }));
    }

    /// `begin` da el método y los argumentos para empezar, o `None` si falta el equipo.
    fn connect(self: &Rc<Self>, status: &Label, end: &'static str, begin: impl Fn() -> Option<(&'static str, glib::Variant)> + 'static) {
        let (session, status) = (self.clone(), status.clone());
        self.button.connect_clicked(move |button| {
            let stopping = session.active.get();
            let call = if stopping { None } else { begin() };
            if !stopping && call.is_none() {
                status.set_label(t("settings_general.spatial_no_devices"));
                return;
            }
            button.set_sensitive(false);
            let (session, status) = (session.clone(), status.clone());
            glib::spawn_future_local(async move {
                let done = in_thread(move || match call {
                    None => {
                        let _ = link_dbus_call(end, None, "(b)");
                        Ok(())
                    }
                    Some((method, args)) => match link_dbus_call(method, Some(&args), "(bs)").and_then(|v| v.get::<(bool, String)>()) {
                        Some((true, _)) => Ok(()),
                        Some((false, why)) => Err(why),
                        None => Err(t("settings_general.airdrop_link_unavailable").to_string()),
                    },
                })
                .await;
                match done {
                    Some(Ok(())) => session.set_active(!stopping, &status),
                    Some(Err(why)) => status.set_label(&why),
                    None => {}
                }
                session.button.set_sensitive(true);
            });
        });
    }
}

fn section(title: &str) -> (GtkBox, list::Grouped) {
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).margin_top(6).build();
    column.append(&Label::builder().label(title).css_classes(["wifi-section-title"]).xalign(0.0).build());
    let group = list::Grouped::section(WIFI_CARD_SQUIRCLE_RADIUS);
    column.append(&group.root);
    (column, group)
}

/// Las tarjetas de Graft, y lo que vuelve a leer los equipos emparejados.
pub(crate) fn build() -> (GtkBox, Rc<dyn Fn()>) {
    let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).build();
    let devices: Rc<RefCell<Vec<MyDevice>>> = Rc::default();
    let cfg = Rc::new(RefCell::new(SpatialConfig::load()));

    // Control Universal: los permisos y a qué equipo lleva cada borde.
    let (column, group) = section(t("settings_general.link_section_title"));
    type Flag = fn(&mut SpatialConfig) -> &mut bool;
    let switches: [(&str, &str, Flag); 3] = [
        ("settings_general.link_share_pointer_title", "settings_general.link_share_pointer_desc", |c| &mut c.universal_control_enabled),
        ("settings_general.link_push_edge_title", "settings_general.link_push_edge_desc", |c| &mut c.push_through_edge),
        ("settings_general.link_auto_reconnect_title", "settings_general.link_auto_reconnect_desc", |c| &mut c.auto_reconnect),
    ];
    for (title, about, flag) in switches {
        let switch = MacSwitch::new(*flag(&mut cfg.borrow_mut()));
        let cfg = cfg.clone();
        switch.connect_state_set(move |_, on| {
            *flag(&mut cfg.borrow_mut()) = on;
            save(&cfg.borrow());
            glib::Propagation::Proceed
        });
        group.append(&list::row(t(title), Some(t(about)), switch.widget()));
    }
    type Edge = fn(&mut SpatialConfig) -> &mut Option<String>;
    let edges: [(&str, Edge); 2] = [
        ("settings_general.spatial_uc_left", |c| &mut c.left_edge_device),
        ("settings_general.spatial_uc_right", |c| &mut c.right_edge_device),
    ];
    let edges = edges.map(|(title, edge)| {
        let select = Select::new(&[t("settings_general.spatial_none_opt")], 0);
        let (devices, cfg) = (devices.clone(), cfg.clone());
        select.connect_changed(move |i| {
            let chosen = (i as usize).checked_sub(1).and_then(|i| devices.borrow().get(i).map(|d| d.fingerprint.clone()));
            *edge(&mut cfg.borrow_mut()) = chosen;
            save(&cfg.borrow());
        });
        group.append(&list::row(t(title), None, select.widget()));
        (select, edge)
    });
    root.append(&column);

    // El otro equipo como pantalla, o con una sola ventana.
    let (column, group) = section(t("settings_general.spatial_section_title"));
    let target = Select::new(&[t("settings_general.spatial_no_devices")], 0);
    let sizes = SIZES.map(|(w, h)| format!("{w} × {h}"));
    let size = Select::new(&sizes.each_ref().map(String::as_str), 0);
    let side = Select::new(&[t("settings_general.spatial_side_right"), t("settings_general.spatial_side_left")], 0);
    group.append(&list::row(t("settings_general.spatial_target_device"), None, target.widget()));
    group.append(&list::row(t("settings_general.spatial_resolution"), None, size.widget()));
    group.append(&list::row(t("settings_general.spatial_side"), None, side.widget()));

    let actions = GtkBox::builder().spacing(10).css_classes(["mui-row"]).build();
    let status = Label::builder()
        .label(t("settings_general.spatial_status_idle"))
        .css_classes(["mui-row-subtitle"])
        .xalign(0.0)
        .hexpand(true)
        .wrap(true)
        .build();
    actions.append(&status);
    let session = |start, stop, running, look| {
        let (wrap, button) = button::pill(t(start), look);
        wrap.set_valign(Align::Center);
        actions.append(&wrap);
        Rc::new(Session { button, active: Cell::new(false), start, stop, running })
    };
    let window = session(
        "settings_general.spatial_send_win_btn",
        "settings_general.spatial_stop_win_btn",
        "settings_general.spatial_status_window",
        Pill::Soft,
    );
    let display = session(
        "settings_general.spatial_extend_btn",
        "settings_general.spatial_disconnect_btn",
        "settings_general.spatial_status_extended",
        Pill::Accent,
    );
    group.append(&actions);
    root.append(&column);

    let chosen = {
        let (devices, target) = (devices.clone(), target.clone());
        move || devices.borrow().get(target.selected() as usize).map(|d| d.fingerprint.clone())
    };
    window.connect(&status, "StopRemoteWindow", {
        let chosen = chosen.clone();
        // 0: la ventana activa.
        move || Some(("StartRemoteWindow", (chosen()?, 0u64, FRAMES).to_variant()))
    });
    display.connect(&status, "StopVirtualDisplay", move || {
        let (w, h) = SIZES[(size.selected() as usize).min(SIZES.len() - 1)];
        let side = SIDES[(side.selected() as usize).min(1)];
        Some(("StartVirtualDisplay", (chosen()?, w, h, FRAMES, side).to_variant()))
    });

    let reload: Rc<dyn Fn()> = Rc::new(move || {
        let (devices, cfg, edges, target) = (devices.clone(), cfg.clone(), edges.clone(), target.clone());
        let (window, display, status) = (window.clone(), display.clone(), status.clone());
        glib::spawn_future_local(async move {
            let work = || (json::<Vec<MyDevice>>("ListMyDevicesJson").unwrap_or_default(), json::<SpatialStatusSnapshot>("GetSpatialStatusJson"));
            let Some((found, state)) = in_thread(work).await else { return };
            let names: Vec<String> = found.iter().map(device_name).collect();
            let mut with_none = vec![t("settings_general.spatial_none_opt").to_string()];
            with_none.extend(names.iter().cloned());
            for (select, edge) in &edges {
                let at = edge_index(&found, edge(&mut cfg.borrow_mut()).as_deref());
                select.set_items(with_none.clone(), at);
            }
            let at = (target.selected() as usize).min(found.len().saturating_sub(1)) as u32;
            target.set_items(if names.is_empty() { vec![t("settings_general.spatial_no_devices").to_string()] } else { names }, at);
            *devices.borrow_mut() = found;
            if let Some(state) = state {
                if state.active_virtual_display_session.is_some() {
                    display.set_active(true, &status);
                }
                if state.active_remote_window_session.is_some() {
                    window.set_active(true, &status);
                }
            }
        });
    });
    (root, reload)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(fingerprint: &str) -> MyDevice {
        MyDevice {
            fingerprint: fingerprint.into(),
            alias: String::new(),
            device_model: String::new(),
            device_type: String::new(),
            added: 0,
            group_id: None,
        }
    }

    #[test]
    fn edges_start_with_none() {
        let devices = [device("aa"), device("BB")];
        assert_eq!(edge_index(&devices, None), 0);
        assert_eq!(edge_index(&devices, Some("bb")), 2);
        assert_eq!(edge_index(&devices, Some("cc")), 0);
    }

    #[test]
    fn devices_without_a_name_show_their_fingerprint() {
        assert_eq!(device_name(&device("0123456789abcdef")), "0123456789ab");
    }
}

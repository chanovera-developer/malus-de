//! Paneles de submenú del Centro de Control: Wi-Fi, Bluetooth, AirDrop (PollenDrop), Enfoque,
//! Pantalla, Duplicar pantalla, Sonido y Portapapeles. Las piezas están en `cc_panel`.

use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, Label, Orientation, PolicyType, Scale, ScrolledWindow, Stack,
    Window,
};
use malus_de_common::app_audio::{AudioEvent, AudioWatcher};
use malus_de_common::config::{DisplayOutputConfig, DisplaysConfig};
use malus_de_common::edid::Edid;
use malus_de_common::focus::{next_local_hour_unix, FocusConfig};
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_common::night_shift::NightShiftConfig;
use malus_de_ui::range_bar::RangeBar;
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use tracing::info;

use crate::services::audio::AudioService;
use crate::services::bluetooth::{BluetoothService, BtDeviceInfo};
use crate::services::brightness::BrightnessService;
use crate::services::network::{NetworkService, WifiApInfo};
use crate::ui::cc_dnd::{wrap_scrolled_with_edge_fade, ScrollEdgeFadeBin};
use crate::ui::cc_glyphs::{CcGlyph, Glyph};
use crate::ui::cc_panel::{
    circle, disclosure, list_box, note, row, section_label, separator, text_row, ListIcon, Panel,
};
use crate::ui::cc_tiles::{slider, slider_bar, slider_icon};
use crate::ui::clipboard_tray;
use crate::ui::app_mixer::{AppMixer, Look};
use crate::ui::control_center::unix_now;
use crate::ui::link_panel;

pub type Action = Rc<dyn Fn()>;

/// Un panel terminado y la función que lo pone al día.
pub struct Subview {
    pub panel: Panel,
    pub refresh: Action,
}

fn clear(container: &GtkBox) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn vbox() -> GtkBox {
    GtkBox::builder().orientation(Orientation::Vertical).build()
}

/// Lista que se desplaza a partir de `max` px de alto, desvaneciéndose por donde sigue.
fn scrolling(content: &GtkBox, max: i32) -> ScrollEdgeFadeBin {
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .max_content_height(max)
        .propagate_natural_height(true)
        .child(content)
        .build();
    wrap_scrolled_with_edge_fade(&scrolled, 22.0)
}

/// `true` mientras el panel `page` está a la vista.
fn is_showing(popover: &glib::WeakRef<Window>, stack: &glib::WeakRef<Stack>, page: &str) -> bool {
    popover.upgrade().is_some_and(|p| p.is_visible())
        && stack.upgrade().and_then(|s| s.visible_child_name()).as_deref() == Some(page)
}

// ---------------------------------------------------------------------------------------------
// Wi-Fi
// ---------------------------------------------------------------------------------------------

struct WifiPanel {
    list: GtkBox,
    popover: glib::WeakRef<Window>,
    switch: Switch,
    others_open: Cell<bool>,
    /// Pone al día la tarjeta de la rejilla.
    on_changed: Action,
}

impl WifiPanel {
    fn reload(self: &Rc<Self>) {
        let this = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let (enabled, networks) = NetworkService::scan_networks().await;
            this.switch.set_state(enabled);
            this.fill(enabled, &networks);
            (this.on_changed)();
        });
    }

    fn network_row(self: &Rc<Self>, net: &WifiApInfo) -> Button {
        let level = match net.signal {
            65.. => 3,
            35..=64 => 2,
            10..=34 => 1,
            _ => 0,
        };
        let r = row(ListIcon::Glyph(Glyph::Wifi(level)), &net.ssid, net.in_use);
        if net.is_encrypted {
            let lock = CcGlyph::new(Glyph::Lock, 1.0);
            lock.area.add_css_class("cct-lock");
            r.trailing(&lock.area);
        }
        let (this, net) = (self.clone(), net.clone());
        r.button.connect_clicked(move |_| {
            if net.in_use {
                return;
            }
            let (this, popover) = (this.clone(), this.popover.clone());
            let hide = move || {
                if let Some(p) = popover.upgrade() {
                    p.set_visible(false);
                }
            };
            crate::ui::wifi_join::connect(&net, hide, move || this.reload());
        });
        r.button
    }

    fn fill(self: &Rc<Self>, enabled: bool, networks: &[WifiApInfo]) {
        clear(&self.list);
        if !enabled {
            return;
        }
        let (known, others): (Vec<_>, Vec<_>) = networks.iter().partition(|n| n.known);
        self.list.append(&separator());
        if !known.is_empty() {
            let rows = list_box();
            rows.append(&section_label(t("control_center.panel_known_networks")));
            for net in known {
                rows.append(&self.network_row(net));
            }
            self.list.append(&rows);
            self.list.append(&separator());
        }
        let rows = vbox();
        rows.set_margin_bottom(5);
        if others.is_empty() {
            rows.append(&note(t("tray.wifi_no_other_networks")));
        }
        for net in others {
            rows.append(&self.network_row(net));
        }
        let this = self.clone();
        self.list.append(&disclosure(
            t("control_center.panel_other_networks"),
            &scrolling(&rows, 260),
            self.others_open.get(),
            move |open| this.others_open.set(open),
        ));
    }
}

pub fn wifi(popover: &Window, on_changed: Action) -> Subview {
    let switch = Switch::builder().build();
    let mut panel = Panel::new(t("tray.wifi")).with_switch(&switch);
    let state = Rc::new(WifiPanel {
        list: vbox(),
        popover: popover.downgrade(),
        switch: switch.clone(),
        others_open: Cell::new(false),
        on_changed,
    });
    panel.body.append(&state.list);
    panel.settings_footer(t("control_center.panel_wifi_settings"), popover, "wifi");
    {
        let state = state.clone();
        switch.connect_state_set(move |_, on| {
            info!("Switch Wi-Fi cambiado a: {}", on);
            let state = state.clone();
            glib::MainContext::default().spawn_local(async move {
                let _ = NetworkService::set_wifi_enabled(on).await;
                state.reload();
            });
            glib::Propagation::Proceed
        });
    }
    Subview { panel, refresh: Rc::new(move || state.reload()) }
}

// ---------------------------------------------------------------------------------------------
// Bluetooth
// ---------------------------------------------------------------------------------------------

struct BtPanel {
    list: GtkBox,
    switch: Switch,
    others_open: Cell<bool>,
    /// Lo último pintado: el sondeo cada 2 s solo rehace la lista si algo cambió.
    shown: RefCell<String>,
    on_changed: Action,
}

impl BtPanel {
    fn reload(self: &Rc<Self>) {
        let this = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let snap = BluetoothService::get_snapshot().await;
            let powered = snap.adapter.as_ref().is_some_and(|a| a.powered);
            this.switch.set_state(powered);
            let nearby: Vec<BtDeviceInfo> = snap
                .nearby_devices
                .into_iter()
                .filter(|d| d.rssi.is_some() && !d.name.trim().is_empty() && d.name != d.address)
                .take(8)
                .collect();
            let key = std::iter::once(format!("{powered}"))
                .chain(snap.my_devices.iter().chain(&nearby).map(|d| {
                    format!("{}|{}|{}|{:?}|{}", d.path, d.name, d.connected, d.battery, d.paired)
                }))
                .collect::<Vec<_>>()
                .join("\n");
            if *this.shown.borrow() != key {
                *this.shown.borrow_mut() = key;
                this.fill(powered, &snap.my_devices, &nearby);
            }
            (this.on_changed)();
        });
    }

    fn device_row(self: &Rc<Self>, dev: &BtDeviceInfo, nearby: bool) -> Button {
        let on = dev.connected && !dev.has_audio_profile_issue;
        let r = row(ListIcon::Named(&dev.icon_name), &dev.name, on);
        let status = if dev.has_audio_profile_issue {
            Some(t("tray.bluetooth_no_audio").to_string())
        } else {
            dev.battery.filter(|_| dev.connected).map(|b| format!("{b} %"))
        };
        let status = r.trailing_text(&status.unwrap_or_default());
        let (this, dev) = (self.clone(), dev.clone());
        r.button.connect_clicked(move |btn| {
            btn.set_sensitive(false);
            status.set_label(if nearby {
                t("tray.bluetooth_pairing")
            } else {
                t("tray.bluetooth_connecting")
            });
            let (this, d) = (this.clone(), dev.clone());
            glib::MainContext::default().spawn_local(async move {
                if nearby || !d.paired {
                    let _ =
                        BluetoothService::pair_and_connect_device(&d.path, &d.address, d.is_audio)
                            .await;
                } else if d.has_audio_profile_issue {
                    let _ = BluetoothService::reconnect_audio_device(&d.path, &d.address).await;
                } else if d.connected {
                    let _ = BluetoothService::disconnect_device(&d.path).await;
                } else {
                    let _ =
                        BluetoothService::connect_device(&d.path, &d.address, d.is_audio).await;
                }
                super::status_tray::refresh_volume_tray();
                // Aunque nada haya cambiado hay que rehacer la fila, que está desactivada.
                this.shown.borrow_mut().clear();
                this.reload();
            });
        });
        r.button
    }

    fn fill(self: &Rc<Self>, powered: bool, mine: &[BtDeviceInfo], nearby: &[BtDeviceInfo]) {
        clear(&self.list);
        if !powered {
            return;
        }
        self.list.append(&separator());
        let rows = list_box();
        if mine.is_empty() {
            rows.append(&note(t("tray.bluetooth_no_devices")));
        }
        for dev in mine {
            rows.append(&self.device_row(dev, false));
        }
        self.list.append(&scrolling(&rows, 240));
        if !nearby.is_empty() {
            self.list.append(&separator());
            let rows = vbox();
            rows.set_margin_bottom(5);
            for dev in nearby {
                rows.append(&self.device_row(dev, true));
            }
            let this = self.clone();
            self.list.append(&disclosure(
                t("control_center.panel_other_devices"),
                &rows,
                self.others_open.get(),
                move |open| this.others_open.set(open),
            ));
        }
    }
}

pub fn bluetooth(stack: &Stack, popover: &Window, on_changed: Action) -> Subview {
    let switch = Switch::builder().build();
    let mut panel = Panel::new(t("tray.bluetooth")).with_switch(&switch);
    let state = Rc::new(BtPanel {
        list: vbox(),
        switch: switch.clone(),
        others_open: Cell::new(false),
        shown: RefCell::new(String::new()),
        on_changed,
    });
    panel.body.append(&state.list);
    panel.settings_footer(t("control_center.panel_bt_settings"), popover, "bluetooth");
    {
        let state = state.clone();
        switch.connect_state_set(move |_, on| {
            info!("Switch Bluetooth cambiado a: {}", on);
            let state = state.clone();
            glib::MainContext::default().spawn_local(async move {
                let _ = BluetoothService::set_powered(on).await;
                state.reload();
            });
            glib::Propagation::Proceed
        });
    }
    let refresh: Action = Rc::new(move || state.reload());

    // Mientras el panel está a la vista se buscan dispositivos y se pone al día cada 2 s.
    let discovering = Rc::new(Cell::new(false));
    let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    let stop: Action = {
        let (discovering, timer) = (discovering.clone(), timer.clone());
        Rc::new(move || {
            if let Some(id) = timer.borrow_mut().take() {
                id.remove();
            }
            if discovering.replace(false) {
                glib::MainContext::default().spawn_local(async {
                    let _ = BluetoothService::set_discovering(false).await;
                });
            }
        })
    };
    {
        let (stop_hidden, refresh) = (stop.clone(), refresh.clone());
        let (pop_w, st_w) = (popover.downgrade(), stack.downgrade());
        stack.connect_visible_child_name_notify(move |st| {
            if st.visible_child_name().as_deref() != Some("bluetooth") {
                stop();
                return;
            }
            let (disc, rf) = (discovering.clone(), refresh.clone());
            glib::MainContext::default().spawn_local(async move {
                if BluetoothService::is_powered().await
                    && BluetoothService::set_discovering(true).await.is_ok()
                {
                    disc.set(true);
                }
                rf();
            });
            if timer.borrow().is_none() {
                let (pop_w, st_w) = (pop_w.clone(), st_w.clone());
                let (rf, slot) = (refresh.clone(), timer.clone());
                let id = glib::timeout_add_local(Duration::from_secs(2), move || {
                    if is_showing(&pop_w, &st_w, "bluetooth") {
                        rf();
                        glib::ControlFlow::Continue
                    } else {
                        slot.borrow_mut().take();
                        glib::ControlFlow::Break
                    }
                });
                *timer.borrow_mut() = Some(id);
            }
        });
        popover.connect_hide(move |_| stop_hidden());
    }
    Subview { panel, refresh }
}

// ---------------------------------------------------------------------------------------------
// AirDrop (PollenDrop)
// ---------------------------------------------------------------------------------------------

pub fn airdrop(popover: &Window, on_mode: Rc<dyn Fn(&str)>) -> Subview {
    let switch = Switch::builder().build();
    let panel = Panel::new(t("tray.airdrop_title")).with_switch(&switch);
    let list = vbox();
    panel.body.append(&list);
    let more_open = Rc::new(Cell::new(false));
    // Al encender el interruptor se vuelve al último modo usado.
    let last_on: Rc<Cell<&'static str>> = Rc::new(Cell::new("everyone"));

    let holder: Rc<RefCell<Option<Action>>> = Rc::new(RefCell::new(None));
    let reload: Action = {
        let holder = holder.clone();
        Rc::new(move || {
            if let Some(f) = holder.borrow().clone() {
                f();
            }
        })
    };
    let show: Rc<dyn Fn(&str, &serde_json::Value)> = {
        let (switch, last_on, reload) = (switch.clone(), last_on.clone(), reload.clone());
        let popover = popover.clone();
        Rc::new(move |mode: &str, status: &serde_json::Value| {
            on_mode(mode);
            switch.set_state(matches!(mode, "contacts" | "everyone"));
            clear(&list);
            list.append(&separator());
            let rows = list_box();
            for (id, glyph, label) in [
                ("contacts", Glyph::Contact, t("control_center.contacts_only")),
                ("everyone", Glyph::People, t("control_center.everyone")),
            ] {
                if mode == id {
                    last_on.set(id);
                }
                let r = row(ListIcon::Glyph(glyph), label, mode == id);
                let reload = reload.clone();
                r.button.connect_clicked(move |_| {
                    link_panel::set_link_mode_dbus_and_refresh(id, reload.clone());
                });
                rows.append(&r.button);
            }
            list.append(&rows);
            list.append(&separator());

            // Lo que macOS no tiene aquí queda plegado.
            let more = vbox();
            more.set_margin_bottom(5);
            for peer in status["peers"].as_array().into_iter().flatten() {
                let id = peer["id"].as_str().unwrap_or("").to_string();
                if id.is_empty() {
                    continue;
                }
                let name = peer["name"].as_str().unwrap_or("Apple");
                let r = row(ListIcon::Glyph(Glyph::Laptop), name, false);
                let pop = popover.clone();
                r.button.connect_clicked(move |_| {
                    pop.set_visible(false);
                    link_panel::pick_and_send_airdrop_file(id.clone());
                });
                more.append(&r.button);
            }
            let send = text_row(t("tray.link_send"));
            let pop = popover.clone();
            send.connect_clicked(move |_| {
                pop.set_visible(false);
                link_panel::pick_and_send_airdrop_file("auto".to_string());
            });
            more.append(&send);
            let downloads = text_row(t("tray.link_open_downloads"));
            let pop = popover.clone();
            downloads.connect_clicked(move |_| {
                pop.set_visible(false);
                link_panel::open_link_downloads();
            });
            more.append(&downloads);
            let compat = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .height_request(32)
                .margin_start(14)
                .margin_end(14)
                .tooltip_text(t("tray.airdrop_awdl_toggle_sub"))
                .build();
            compat.append(
                &Label::builder()
                    .label(t("tray.link_airdrop_compat"))
                    .css_classes(["cct-text"])
                    .xalign(0.0)
                    .hexpand(true)
                    .build(),
            );
            let awdl = Switch::builder()
                .active(status["awdl_enabled"].as_bool().unwrap_or(false))
                .valign(Align::Center)
                .build();
            let reload_awdl = reload.clone();
            awdl.connect_state_set(move |_, on| {
                let reload = reload_awdl.clone();
                glib::MainContext::default().spawn_local(async move {
                    link_panel::set_awdl_enabled(on).await;
                    reload();
                });
                glib::Propagation::Proceed
            });
            compat.append(&*awdl);
            more.append(&compat);
            let flag = more_open.clone();
            list.append(&disclosure(
                t("control_center.panel_more"),
                &more,
                more_open.get(),
                move |open| flag.set(open),
            ));
        })
    };
    show("off", &serde_json::Value::Null);
    *holder.borrow_mut() = Some(Rc::new(move || {
        let show = show.clone();
        glib::MainContext::default().spawn_local(async move {
            match link_panel::get_airdrop_status_json_dbus().await {
                Some(v) => show(v["mode"].as_str().unwrap_or("off"), &v),
                None => show(&link_panel::get_link_mode_dbus().await, &serde_json::Value::Null),
            }
        });
    }));
    {
        let reload = reload.clone();
        switch.connect_state_set(move |_, on| {
            let mode = if on { last_on.get() } else { "off" };
            link_panel::set_link_mode_dbus_and_refresh(mode, reload.clone());
            glib::Propagation::Proceed
        });
    }
    Subview { panel, refresh: reload }
}

// ---------------------------------------------------------------------------------------------
// Enfoque
// ---------------------------------------------------------------------------------------------

/// Glifo de un perfil de Enfoque; los personalizados usan el icono que se les eligió.
pub fn focus_icon(id: &str, icon: &str, scale: f64) -> gtk4::Widget {
    match id {
        "do-not-disturb" => CcGlyph::new(Glyph::Moon, scale).area.upcast(),
        "reduce-interruptions" => CcGlyph::new(Glyph::Focus, scale).area.upcast(),
        _ => gtk4::Image::builder()
            .icon_name(icon)
            .pixel_size((19.0 * scale) as i32)
            .build()
            .upcast(),
    }
}

pub fn focus(popover: &Window, on_changed: Action) -> Subview {
    let (mut panel, subtitle) = Panel::new(t("control_center.focus_title")).with_subtitle();
    let list = vbox();
    panel.body.append(&separator());
    panel.body.append(&list);
    panel.settings_footer(t("control_center.panel_focus_settings"), popover, "focus");

    let holder: Rc<RefCell<Option<Action>>> = Rc::new(RefCell::new(None));
    let refresh: Action = {
        let holder = holder.clone();
        Rc::new(move || {
            if let Some(f) = holder.borrow().clone() {
                f();
            }
        })
    };
    let reload = refresh.clone();
    *holder.borrow_mut() = Some(Rc::new(move || {
        clear(&list);
        list.set_margin_top(5);
        list.set_margin_bottom(5);
        let cfg = FocusConfig::load();
        let active = cfg.active_mode_now().map(|m| m.id.clone());
        subtitle.set_label(t("control_center.on"));
        subtitle.set_visible(active.is_some());
        let choose: Rc<dyn Fn(Option<&str>, Option<i64>)> = {
            let (reload, on_changed) = (reload.clone(), on_changed.clone());
            Rc::new(move |mode, until| {
                crate::services::focus::turn(mode, until);
                on_changed();
                // La fila pulsada se destruye al rehacer la lista: después de su señal.
                let reload = reload.clone();
                glib::idle_add_local_once(move || reload());
            })
        };
        for mode in &cfg.modes {
            let on = active.as_deref() == Some(mode.id.as_str());
            let r = row(ListIcon::Named(""), mode.display_name(), on);
            if let Some(old) = r.content.first_child() {
                r.content.remove(&old);
            }
            let icon = circle(&focus_icon(&mode.id, &mode.icon, 0.74), 26, on);
            icon.add_css_class("cct-indigo");
            r.content.prepend(&icon);
            let (choose_c, id) = (choose.clone(), mode.id.clone());
            r.button.connect_clicked(move |_| choose_c(if on { None } else { Some(&id) }, None));
            list.append(&r.button);
            if !on {
                continue;
            }
            // Cuánto dura: franja más clara de lado a lado.
            let band = vbox();
            band.add_css_class("cct-band");
            band.set_margin_top(4);
            band.set_margin_bottom(4);
            let evening = !(4..18).contains(&local_hour());
            let options = [
                (t("control_center.focus_one_hour"), None),
                if evening {
                    (t("control_center.focus_until_morning"), Some(7u8))
                } else {
                    (t("control_center.focus_until_evening"), Some(19))
                },
            ];
            for (i, (label, hour)) in options.into_iter().enumerate() {
                let btn = text_row(label);
                btn.set_height_request(22);
                btn.add_css_class("cct-indent");
                if i == 0 {
                    btn.set_margin_top(6);
                } else {
                    btn.set_margin_bottom(6);
                }
                let (choose, id) = (choose.clone(), mode.id.clone());
                btn.connect_clicked(move |_| {
                    let until = hour.map_or_else(|| unix_now() + 3600, next_local_hour_unix);
                    choose(Some(&id), Some(until));
                });
                band.append(&btn);
            }
            list.append(&band);
        }
    }));
    refresh();
    Subview { panel, refresh }
}

fn local_hour() -> i32 {
    glib::DateTime::now_local().map_or(12, |d| d.hour())
}

// ---------------------------------------------------------------------------------------------
// Pantalla
// ---------------------------------------------------------------------------------------------

/// Botón redondo con rótulo y estado debajo.
#[derive(Clone)]
struct Quick {
    root: GtkBox,
    button: Button,
    state: Label,
}

impl Quick {
    fn new(glyph: Glyph, title: &str, tooltip: &str) -> Self {
        let button = Button::builder()
            .css_classes(["cct-plain", "cct-circle", "cct-circle-btn"])
            .has_frame(false)
            .focus_on_click(false)
            .width_request(36)
            .height_request(36)
            .halign(Align::Center)
            .tooltip_text(tooltip)
            .child(&CcGlyph::new(glyph, if glyph == Glyph::DarkMode { 0.78 } else { 1.0 }).area)
            .build();
        let root = vbox();
        root.append(&button);
        root.append(
            &Label::builder().label(title).css_classes(["cct-caption"]).margin_top(5).build(),
        );
        let state = Label::builder().css_classes(["cct-caption-sub"]).build();
        root.append(&state);
        Self { root, button, state }
    }

    fn set(&self, on: bool) {
        if on {
            self.button.add_css_class("cct-circle-on");
        } else {
            self.button.remove_css_class("cct-circle-on");
        }
        self.state.set_label(t(if on { "control_center.on" } else { "control_center.off" }));
    }
}

/// Barra igual que la de la tarjeta (comparten el valor), con el tirador siempre a la vista.
fn panel_slider(main: &Scale, low: &CcGlyph, high: &CcGlyph) -> RangeBar {
    let s = slider(0.0, 100.0, 0.0);
    s.set_adjustment(&main.adjustment());
    s.add_css_class("cct-slider-panel");
    let bar = slider_bar(&s, low, high);
    bar.show_knob(1.0);
    bar
}

pub fn display(popover: &Window, brightness: &Scale, dark_btn: &Button) -> Subview {
    let mut panel = Panel::new(t("control_center.display_title")).with_slider_header(40, 8);
    let bar = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .height_request(22)
        .spacing(5)
        .margin_start(15)
        .margin_end(15)
        .build();
    let (low, high) = (slider_icon(Glyph::SunSmall), slider_icon(Glyph::SunBig));
    bar.append(&low.area);
    bar.append(&panel_slider(brightness, &low, &high));
    bar.append(&high.area);
    panel.body.append(&bar);

    let dark = Quick::new(
        Glyph::DarkMode,
        t("control_center.dark_mode_short"),
        t("control_center.dark_mode_quick_tooltip"),
    );
    let night = Quick::new(
        Glyph::NightShift,
        t("control_center.night_shift_short"),
        t("control_center.night_shift_tooltip"),
    );
    let truesize = Quick::new(
        Glyph::TrueTone,
        t("control_center.truesize_short"),
        t("control_center.truesize_tooltip"),
    );
    let quick = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .homogeneous(true)
        .margin_top(12)
        .margin_bottom(11)
        .margin_start(2)
        .margin_end(2)
        .build();
    for q in [&dark, &night, &truesize] {
        quick.append(&q.root);
    }
    panel.body.append(&quick);
    panel.settings_footer(t("control_center.panel_display_settings"), popover, "displays");

    let refresh: Action = {
        let (dark, night, truesize) = (dark.clone(), night.clone(), truesize.clone());
        Rc::new(move || {
            dark.set(malus_de_common::config::is_dark_mode_active());
            night.set(NightShiftConfig::load().is_active());
            let cfg = DisplaysConfig::load();
            // Enlaza la escala de dos monitores: con uno no pinta nada.
            truesize.root.set_visible(cfg.outputs.len() > 1);
            truesize.set(cfg.linked_physical_1to1);
        })
    };
    {
        let (main, rf) = (dark_btn.clone(), refresh.clone());
        dark.button.connect_clicked(move |_| {
            main.emit_clicked();
            let rf = rf.clone();
            glib::timeout_add_local_once(Duration::from_millis(80), move || rf());
        });
    }
    {
        let q = night.clone();
        night.button.connect_clicked(move |_| {
            let on = !NightShiftConfig::load().is_active();
            BrightnessService::set_night_shift(on);
            q.set(on);
            crate::ui::cc_controls::refresh();
        });
    }
    {
        let rf = refresh.clone();
        truesize.button.connect_clicked(move |_| {
            let mut cfg = DisplaysConfig::load();
            cfg.linked_physical_1to1 = !cfg.linked_physical_1to1;
            if !cfg.linked_physical_1to1 {
                cfg.recalculate_layout();
            } else if cfg.current_linked_preset().is_none() {
                cfg.apply_linked_preset(1);
            } else {
                cfg.apply_1to1_link();
            }
            save_displays(&cfg);
            rf();
        });
    }
    refresh();
    Subview { panel, refresh }
}

fn save_displays(cfg: &DisplaysConfig) {
    let _ = cfg.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadDisplaysConfig);
}

/// El nombre de una pantalla; si no le han puesto ninguno, el que da el propio monitor.
fn display_name(out: &DisplayOutputConfig) -> String {
    let name = out.name.trim();
    if !name.is_empty() && name != out.connector {
        return name.to_string();
    }
    Edid::of_connector(&out.connector).and_then(|edid| edid.name).unwrap_or_else(|| out.connector.clone())
}

/// «Duplicar pantalla». Con varios monitores, qué muestra cada uno y cuál es el principal.
pub fn mirror(popover: &Window) -> Subview {
    let mut panel = Panel::new(t("control_center.panel_mirror"));
    let list = vbox();
    panel.body.append(&list);
    panel.settings_footer(t("control_center.panel_display_settings"), popover, "displays");
    let holder: Rc<RefCell<Option<Action>>> = Rc::new(RefCell::new(None));
    let refresh: Action = {
        let holder = holder.clone();
        Rc::new(move || {
            if let Some(f) = holder.borrow().clone() {
                f();
            }
        })
    };
    let reload = refresh.clone();
    *holder.borrow_mut() = Some(Rc::new(move || {
        clear(&list);
        let cfg = DisplaysConfig::load();
        if cfg.outputs.len() < 2 {
            return;
        }
        let choice = |rows: &GtkBox, glyph: Glyph, name: &str, on: bool, index: usize, change: Rc<dyn Fn(&mut DisplaysConfig)>| {
            let r = row(ListIcon::Glyph(glyph), name, on);
            let reload = reload.clone();
            r.button.connect_clicked(move |_| {
                let mut cfg = DisplaysConfig::load();
                if !on && index < cfg.outputs.len() {
                    change(&mut cfg);
                    save_displays(&cfg);
                }
                let reload = reload.clone();
                glib::idle_add_local_once(move || reload());
            });
            rows.append(&r.button);
        };
        let names: Vec<String> = cfg.outputs.iter().map(display_name).collect();
        let desktop = cfg.desktop_outputs();
        for (i, out) in cfg.outputs.iter().enumerate().filter(|(_, out)| !out.primary) {
            list.append(&separator());
            let rows = list_box();
            rows.append(&section_label(&names[i]));
            choice(&rows, Glyph::Display, t("control_center.panel_extend"), !out.is_mirror(), i, Rc::new(move |cfg| cfg.set_mirror(i, None)));
            for &source in desktop.iter().filter(|&&source| source != i) {
                let on = out.mirror_of.as_deref() == Some(cfg.outputs[source].connector.as_str());
                let label = tf("control_center.panel_mirror_of", &[("name", &names[source])]);
                choice(&rows, Glyph::Display, &label, on, i, Rc::new(move |cfg| {
                    if source < cfg.outputs.len() {
                        cfg.set_mirror(i, Some(source));
                    }
                }));
            }
            list.append(&rows);
        }
        if desktop.len() > 1 {
            list.append(&separator());
            let rows = list_box();
            rows.append(&section_label(t("control_center.panel_main_display")));
            for &i in &desktop {
                choice(&rows, Glyph::Display, &names[i], cfg.outputs[i].primary, i, Rc::new(move |cfg| cfg.set_primary_output(i)));
            }
            list.append(&rows);
        }
    }));
    refresh();
    Subview { panel, refresh }
}

// ---------------------------------------------------------------------------------------------
// Sonido
// ---------------------------------------------------------------------------------------------

struct SoundPanel {
    list: GtkBox,
    mixer: Rc<AppMixer>,
    /// Pone al día el volumen (tarjeta y panel).
    on_volume: Action,
}

impl SoundPanel {
    fn reload(self: &Rc<Self>) {
        let this = self.clone();
        glib::MainContext::default().spawn_local(async move {
            let devices = AudioService::list_output_devices().await;
            let linked = BluetoothService::get_linked_audio_devices_without_sink().await;
            let streams = AudioService::list_app_streams().await;
            clear(&this.list);
            let rows = list_box();
            rows.append(&section_label(t("control_center.panel_output")));
            for dev in &devices {
                let r = row(ListIcon::Named(dev.icon_name), &dev.description, dev.is_default);
                let (this, sink) = (this.clone(), dev.name.clone());
                r.button.connect_clicked(move |_| {
                    let (this, sink) = (this.clone(), sink.clone());
                    glib::MainContext::default().spawn_local(async move {
                        AudioService::set_default_sink(sink).await;
                        (this.on_volume)();
                        super::status_tray::refresh_volume_tray();
                        this.reload();
                    });
                });
                rows.append(&r.button);
            }
            // Auriculares y altavoces Bluetooth vinculados que ahora no dan sonido.
            for bt in &linked {
                let r = row(ListIcon::Named(&bt.icon_name), &bt.name, false);
                let status = r.trailing_text(if bt.has_audio_profile_issue {
                    t("tray.sound_bt_activate_audio")
                } else {
                    t("tray.sound_bt_connect")
                });
                let (this, bt) = (this.clone(), bt.clone());
                r.button.connect_clicked(move |btn| {
                    btn.set_sensitive(false);
                    status.set_label(t("tray.sound_bt_connecting"));
                    let (this, d) = (this.clone(), bt.clone());
                    glib::MainContext::default().spawn_local(async move {
                        if d.has_audio_profile_issue {
                            let _ =
                                BluetoothService::reconnect_audio_device(&d.path, &d.address).await;
                        } else {
                            let _ =
                                BluetoothService::connect_device(&d.path, &d.address, true).await;
                        }
                        (this.on_volume)();
                        super::status_tray::refresh_volume_tray();
                        this.reload();
                    });
                });
                rows.append(&r.button);
            }
            this.list.append(&rows);

            this.mixer.show(streams, devices);
        });
    }
}

pub fn sound(stack: &Stack, popover: &Window, volume: &Scale, on_volume: Action) -> Subview {
    let mut panel = Panel::new(t("control_center.sound_title")).with_slider_header(36, 7);
    let bar = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .height_request(21)
        .margin_start(16)
        .margin_end(16)
        .margin_bottom(7)
        .build();
    let (low, high) = (slider_icon(Glyph::Speaker), slider_icon(Glyph::SpeakerWaves(3)));
    let scale = panel_slider(volume, &low, &high);
    scale.set_margin_start(8);
    scale.set_margin_end(6);
    bar.append(&low.area);
    bar.append(&scale);
    bar.append(&high.area);
    panel.body.append(&bar);
    panel.body.append(&separator());
    let state = Rc::new(SoundPanel {
        list: vbox(),
        mixer: AppMixer::new(Look::Glass),
        on_volume,
    });
    panel.body.append(&state.list);
    panel.body.append(&separator());
    let title = section_label(t("control_center.panel_apps"));
    title.set_margin_top(5);
    panel.body.append(&title);
    let mixer = state.mixer.scrolling(300);
    mixer.set_margin_start(14);
    mixer.set_margin_end(14);
    mixer.set_margin_bottom(8);
    panel.body.append(&mixer);
    panel.settings_footer(t("control_center.panel_sound_settings"), popover, "sound");

    // Cambios de PipeWire en vivo (`pactl subscribe`), solo con el panel a la vista.
    let watcher: Rc<RefCell<Option<AudioWatcher>>> = Rc::new(RefCell::new(None));
    {
        let (watcher, state) = (watcher.clone(), state.clone());
        let (pop_w, st_w) = (popover.downgrade(), stack.downgrade());
        stack.connect_visible_child_name_notify(move |st| {
            if st.visible_child_name().as_deref() != Some("sound") {
                *watcher.borrow_mut() = None;
                return;
            }
            if watcher.borrow().is_some() {
                return;
            }
            let (tx, rx) = async_channel::bounded::<AudioEvent>(32);
            *watcher.borrow_mut() = Some(AudioWatcher::start(move |event| tx.send_blocking(event).is_ok()));
            let (state, pop_w, st_w) = (state.clone(), pop_w.clone(), st_w.clone());
            let pending = Rc::new(Cell::new(false));
            glib::MainContext::default().spawn_local(async move {
                while let Ok(kind) = rx.recv().await {
                    let own_write = kind == AudioEvent::Change && state.mixer.is_own_change();
                    if own_write || pending.get() || !is_showing(&pop_w, &st_w, "sound") {
                        continue;
                    }
                    pending.set(true);
                    let (pending, state) = (pending.clone(), state.clone());
                    glib::timeout_add_local_once(Duration::from_millis(180), move || {
                        pending.set(false);
                        state.reload();
                    });
                }
            });
        });
    }
    popover.connect_hide(move |_| *watcher.borrow_mut() = None);
    Subview { panel, refresh: Rc::new(move || state.reload()) }
}

// ---------------------------------------------------------------------------------------------
// Portapapeles
// ---------------------------------------------------------------------------------------------

pub fn clipboard(popover: &Window) -> Subview {
    let mut panel = Panel::new(t("config_ui.widget_clipboard"));
    let list = list_box();
    panel.body.append(&separator());
    panel.body.append(&scrolling(&list, 320));
    panel.footer(t("clipboard.tray_open"), popover, clipboard_tray::open_clipboard_window);
    let pop = popover.clone();
    let refresh: Action = Rc::new(move || {
        clear(&list);
        let close: Action = {
            let pop = pop.clone();
            Rc::new(move || pop.set_visible(false))
        };
        let status = note("");
        status.set_visible(false);
        let sections = clipboard_tray::history_sections();
        if sections.is_empty() {
            list.append(&note(t("clipboard.tray_empty")));
        }
        for (title, entries) in &sections {
            list.append(&section_label(title));
            for entry in entries {
                let r = row(ListIcon::Named(entry.kind.icon_name()), &entry.preview, false);
                r.button.set_tooltip_text(Some(&entry.preview.chars().take(400).collect::<String>()));
                clipboard_tray::connect_entry(&r.button, entry.id, close.clone(), &status);
                list.append(&r.button);
            }
        }
        list.append(&status);
    });
    Subview { panel, refresh }
}

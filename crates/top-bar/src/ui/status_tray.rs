use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropTarget, GestureClick, Image, Label, MenuButton, Orientation,
    PolicyType, Popover, Scale, ScrolledWindow, Separator, Spinner,
};
use malus_de_common::config::ControlWidgetKind;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::process::Command;
use std::rc::Rc;
use tracing::info;

use crate::services::audio::AudioService;
use crate::services::bluetooth::{BluetoothService, BtDeviceInfo};
use crate::services::network::{NetworkService, WifiApInfo, WifiStatus};
use crate::ui::cc_dnd::{attach_drag_source, pin_widget_to_tray, DragPayload};

thread_local! {
    static KEYBOARD_CONFIG_MONITOR: RefCell<Option<gtk4::gio::FileMonitor>> = const { RefCell::new(None) };
    static SYSTEM_DBUS_CONN: RefCell<Option<gtk4::gio::DBusConnection>> = const { RefCell::new(None) };
    static SYSTEM_DBUS_SUBS: RefCell<Vec<gtk4::gio::SignalSubscriptionId>> = const { RefCell::new(Vec::new()) };
    /// Punto de acceso en uso: de los demás no interesan los cambios de señal.
    static ACTIVE_WIFI_AP: RefCell<Option<String>> = const { RefCell::new(None) };
    static TRAY_EDIT_MODE_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static TRAY_DRAG_ACTIVE: Cell<bool> = const { Cell::new(false) };
}


/// Relleno de los paneles al estilo del de Sonido (arriba, lados, abajo).
pub(crate) const SOUND_PANEL_PADDING: (i32, i32, i32) = (10, 8, 8);
/// Relleno de los demás paneles de la bandeja.
pub(crate) const PANEL_PADDING: (i32, i32, i32) = (12, 12, 12);

/// Pone `content` en `popover` como panel de cristal de la bandeja (malus-de-ui, radio de
/// panel). `padding` es el relleno del panel: se suma como margen a `content`, porque el cuerpo
/// del cristal ya trae el suyo (`bubble::BODY_PADDING`).
pub(crate) fn set_tray_panel(popover: &Popover, content: &impl IsA<gtk4::Widget>, padding: (i32, i32, i32)) {
    let (top, sides, bottom) = padding;
    let body = malus_de_ui::bubble::BODY_PADDING as i32;
    let w = content.as_ref();
    w.set_margin_top(w.margin_top() + top - body);
    w.set_margin_bottom(w.margin_bottom() + bottom - body);
    w.set_margin_start(w.margin_start() + sides - body);
    w.set_margin_end(w.margin_end() + sides - body);
    malus_de_ui::popover::set_panel_content(popover, content);
    popover.set_offset(0, 4);
}

pub fn set_tray_edit_mode(active: bool) {
    TRAY_EDIT_MODE_ACTIVE.with(|c| c.set(active));
    super::bar_registry::call(super::bar_registry::Hook::TrayDropSlot);
}

pub fn set_tray_drag_highlight(active: bool) {
    TRAY_DRAG_ACTIVE.with(|c| c.set(active));
    super::bar_registry::call(super::bar_registry::Hook::TrayDropSlot);
}

fn system_dbus_connection() -> Option<gtk4::gio::DBusConnection> {
    SYSTEM_DBUS_CONN.with(|cell| {
        if let Some(conn) = cell.borrow().as_ref() {
            return Some(conn.clone());
        }
        let conn = gtk4::gio::bus_get_sync(gtk4::gio::BusType::System, gtk4::gio::Cancellable::NONE)
            .ok()?;
        *cell.borrow_mut() = Some(conn.clone());
        Some(conn)
    })
}

fn dbus_props_changed_matches(
    params: &glib::Variant,
    expected_iface: &str,
    keys: &[&str],
) -> bool {
    let Some(iface) = params.try_child_get::<String>(0).ok().flatten() else {
        return false;
    };
    if iface != expected_iface {
        return false;
    }
    let Some(dict) = params.try_child_get::<glib::VariantDict>(1).ok().flatten() else {
        return false;
    };
    keys.iter().any(|k| dict.contains(k))
}

fn dbus_props_changed_bool(
    params: &glib::Variant,
    expected_iface: &str,
    key: &str,
) -> Option<bool> {
    let iface = params.try_child_get::<String>(0).ok().flatten()?;
    if iface != expected_iface {
        return None;
    }
    let dict = params.try_child_get::<glib::VariantDict>(1).ok().flatten()?;
    dict.lookup::<bool>(key).ok().flatten()
}

pub fn refresh_keyboard_layout_badge() {
    super::bar_registry::call(super::bar_registry::Hook::KeyboardLabel);
}

pub fn refresh_tray_visibility() {
    super::bar_registry::call(super::bar_registry::Hook::TrayVisibility);
    refresh_volume_tray();
}

pub fn refresh_volume_tray() {
    super::bar_registry::call(super::bar_registry::Hook::Volume);
}

pub fn create_status_tray_widget() -> GtkBox {
    let tray = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .css_classes(["status-tray-box"])
        .build();

    let open_cc_on_drag: Rc<dyn Fn()> = Rc::new(|| {
        super::control_center::open_control_center_for_drag();
    });

    // Iconos de apps externas (Telegram, Zoom…): a la izquierda de los del sistema, como en macOS.
    tray.append(&super::sni_tray::create_sni_tray_box());

    // 0. Indicador y selector rápido de Teclado (LAT / ES / US)
    let kb_widget = create_keyboard_tray_button();
    tray.append(&kb_widget);

    // 1. Malus Link / AirDrop Menu Extra
    let link_widget = create_link_tray_button();
    attach_drag_source(
        &link_widget,
        DragPayload::FromTray(ControlWidgetKind::AirDrop),
        Some(open_cc_on_drag.clone()),
        None,
    );
    tray.append(&link_widget);

    // 2. Bluetooth Menu Extra (Popover con dispositivos y switch)
    let bt_widget = create_bluetooth_tray_button();
    attach_drag_source(
        &bt_widget,
        DragPayload::FromTray(ControlWidgetKind::Bluetooth),
        Some(open_cc_on_drag.clone()),
        None,
    );
    tray.append(&bt_widget);

    // 3. Wi-Fi / Red Menu Extra (Popover con redes y switch)
    let wifi_widget = create_wifi_tray_button();
    attach_drag_source(
        &wifi_widget,
        DragPayload::FromTray(ControlWidgetKind::Wifi),
        Some(open_cc_on_drag.clone()),
        None,
    );
    tray.append(&wifi_widget);

    // 4. Sonido / Volumen Menu Extra (Popover con slider y salida de audio)
    let vol_widget = create_volume_tray_button();
    attach_drag_source(
        &vol_widget,
        DragPayload::FromTray(ControlWidgetKind::Sound),
        Some(open_cc_on_drag.clone()),
        None,
    );
    tray.append(&vol_widget);

    // 5. Canopy Search (Lupa macOS)
    let canopy_btn = create_canopy_button();
    tray.append(&canopy_btn);

    // 6. Módulos adicionales configurables desde Barra de menús (Batería, Enfoque, Ahora suena, Pantalla, Usuario, Clima, Temporizador...)
    let extras = super::menubar_extras::create_menubar_extra_widgets();
    attach_drag_source(
        &extras.focus,
        DragPayload::FromTray(ControlWidgetKind::Focus),
        Some(open_cc_on_drag.clone()),
        None,
    );
    attach_drag_source(
        &extras.screen_mirroring,
        DragPayload::FromTray(ControlWidgetKind::ScreenMirroring),
        Some(open_cc_on_drag.clone()),
        None,
    );
    attach_drag_source(
        &extras.display,
        DragPayload::FromTray(ControlWidgetKind::Display),
        Some(open_cc_on_drag.clone()),
        None,
    );
    attach_drag_source(
        &extras.now_playing,
        DragPayload::FromTray(ControlWidgetKind::NowPlaying),
        Some(open_cc_on_drag.clone()),
        None,
    );
    extras.append_to(&tray);

    // 6b. Controles rápidos fijables desde el Centro de Control (Modo oscuro, Organizador visual y Escritorio y Finder)
    let (dark_mode_widget, refresh_dark_mode_tray) = create_dark_mode_tray_button();
    attach_drag_source(
        &dark_mode_widget,
        DragPayload::FromTray(ControlWidgetKind::DarkMode),
        Some(open_cc_on_drag.clone()),
        None,
    );
    tray.append(&dark_mode_widget);

    let (stage_widget, refresh_stage_tray) = super::stage_manager::create_tray_button();
    attach_drag_source(
        &stage_widget,
        DragPayload::FromTray(ControlWidgetKind::StageManager),
        Some(open_cc_on_drag.clone()),
        None,
    );
    tray.append(&stage_widget);

    let desktop_finder_widget = create_desktop_finder_tray_button();
    attach_drag_source(
        &desktop_finder_widget,
        DragPayload::FromTray(ControlWidgetKind::DesktopFinder),
        Some(open_cc_on_drag.clone()),
        None,
    );
    tray.append(&desktop_finder_widget);

    let clipboard_widget = super::clipboard_tray::create_clipboard_tray_button();
    attach_drag_source(
        &clipboard_widget,
        DragPayload::FromTray(ControlWidgetKind::Clipboard),
        Some(open_cc_on_drag.clone()),
        None,
    );
    tray.append(&clipboard_widget);

    // Los demás controles de la galería.
    let (pinned, refresh_pinned) = super::cc_controls::pinned_icons(open_cc_on_drag);
    tray.append(&pinned);

    // 6c. Ranura visual compacta [+] de destino en modo edición o mientras se arrastra un control al tray
    let drop_plus_slot = GtkBox::builder()
        .css_classes(["cc-tray-drop-slot"])
        .width_request(22)
        .height_request(22)
        .valign(Align::Center)
        .halign(Align::Center)
        .hexpand(false)
        .vexpand(false)
        .visible(false)
        .tooltip_text(t("tray.drop_slot_tooltip"))
        .build();
    let plus_ico = Image::builder()
        .icon_name("list-add-symbolic")
        .pixel_size(12)
        .css_classes(["cc-tray-drop-slot-icon"])
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(true)
        .vexpand(true)
        .build();
    drop_plus_slot.append(&plus_ico);
    tray.append(&drop_plus_slot);

    {
        let slot_c = drop_plus_slot.clone();
        let update_slot: Rc<dyn Fn()> = Rc::new(move || {
            let show = TRAY_EDIT_MODE_ACTIVE.with(|c| c.get())
                || TRAY_DRAG_ACTIVE.with(|c| c.get());
            slot_c.set_visible(show);
        });
        super::bar_registry::register(super::bar_registry::Hook::TrayDropSlot, update_slot);
    }

    // DropTarget sobre la bandeja del sistema (acepta controles arrastrados desde el Centro de Control o Editar controles)
    let attach_tray_drop = |target_widget: &GtkBox, visual_slot: &GtkBox| {
        let drop_target = DropTarget::new(
            glib::Type::STRING,
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        let slot_enter = visual_slot.clone();
        drop_target.connect_enter(move |_, _, _| {
            slot_enter.set_visible(true);
            slot_enter.add_css_class("cc-tray-drop-slot-hover");
            gdk::DragAction::COPY
        });
        let slot_leave = visual_slot.clone();
        drop_target.connect_leave(move |_| {
            slot_leave.remove_css_class("cc-tray-drop-slot-hover");
            let keep = TRAY_EDIT_MODE_ACTIVE.with(|c| c.get())
                || TRAY_DRAG_ACTIVE.with(|c| c.get());
            slot_leave.set_visible(keep);
        });
        let slot_drop = visual_slot.clone();
        drop_target.connect_drop(move |_, value, _, _| {
            slot_drop.remove_css_class("cc-tray-drop-slot-hover");
            let Ok(raw) = value.get::<String>() else {
                return false;
            };
            let Some(payload) = DragPayload::decode(&raw) else {
                return false;
            };
            match payload {
                DragPayload::FromControlCenter(kind) => {
                    info!("📌 [TopBar] Fijando control {:?} en la bandeja del sistema", kind);
                    pin_widget_to_tray(kind);
                    true
                }
                // Soltado donde estaba: se queda.
                DragPayload::FromTray(_) => true,
            }
        });
        target_widget.add_controller(drop_target);
    };
    attach_tray_drop(&tray, &drop_plus_slot);

    // 7. Centro de Control macOS Unificado (Esquina derecha junto al Reloj)
    let cc_widget = super::control_center::create_control_center_widget();
    tray.append(&cc_widget);

    let apply_vis: Rc<dyn Fn()> = Rc::new(move || {
        let cfg = malus_de_common::config::MenuBarConfig::load();
        kb_widget.set_visible(cfg.input_source);
        link_widget.set_visible(cfg.airdrop);
        bt_widget.set_visible(cfg.bluetooth);
        wifi_widget.set_visible(cfg.wifi);
        vol_widget.set_visible(cfg.sound);
        canopy_btn.set_visible(cfg.canopy);
        dark_mode_widget.set_visible(cfg.dark_mode);
        stage_widget.set_visible(cfg.stage_manager);
        desktop_finder_widget.set_visible(cfg.desktop_finder);
        clipboard_widget.set_visible(cfg.clipboard);
        refresh_dark_mode_tray();
        refresh_stage_tray();
        refresh_pinned();
        super::power_profile::refresh_power_profile_visibility();
        super::auto_tiling::refresh_auto_tiling_visibility();
        extras.refresh(&cfg);
    });
    apply_vis();
    super::bar_registry::register(super::bar_registry::Hook::TrayVisibility, apply_vis);

    tray
}

fn create_dark_mode_tray_button() -> (Button, Rc<dyn Fn()>) {
    let btn = Button::builder()
        .css_classes(["network-pill", "topbar-btn"])
        .tooltip_text(t("tray.dark_mode_tooltip"))
        .has_frame(false)
        .build();

    let ico = Image::builder()
        .icon_name("dark-mode-symbolic")
        .pixel_size(16)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    btn.set_child(Some(&ico));

    let ico_ref = ico.clone();
    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        ico_ref.queue_draw();
    });

    let rf_click = refresh.clone();
    btn.connect_clicked(move |_| {
        let next = !malus_de_common::config::is_dark_mode_active();
        super::control_center::apply_system_appearance_mode(next);
        rf_click();
    });

    (btn, refresh)
}

fn create_desktop_finder_tray_button() -> Button {
    let btn = Button::builder()
        .css_classes(["network-pill", "topbar-btn"])
        .tooltip_text(t("tray.desktop_finder_tooltip"))
        .has_frame(false)
        .build();
    let ico = Image::builder()
        .icon_name("user-desktop-symbolic")
        .pixel_size(15)
        .build();
    btn.set_child(Some(&ico));

    btn.connect_clicked(move |_| {
        let _ = malus_de_common::ipc::IpcClient::send_command(
            malus_de_common::ipc::IpcMessage::ToggleShowDesktop,
        );
    });

    let rclick = GestureClick::new();
    rclick.set_button(3);
    rclick.connect_pressed(move |_, _, _, _| {
        let mut cmd = Command::new("malus-de-branches");
        malus_de_common::config::set_cursor_environment(&mut cmd);
        let _ = cmd.spawn();
    });
    btn.add_controller(rclick);

    btn
}

fn create_keyboard_tray_button() -> Button {
    let input_cfg = malus_de_common::config::InputConfig::load();
    let btn = Button::builder()
        .css_classes(["network-pill", "topbar-btn"])
        .label(&format!("⌨ {}", input_cfg.layout_short_badge()))
        .tooltip_text(&tf(
            "tray.kbd_tooltip",
            &[("layout", input_cfg.layout_display_name())],
        ))
        .has_frame(false)
        .build();

    let btn_click = btn.clone();
    btn.connect_clicked(move |_| {
        let mut cfg = malus_de_common::config::InputConfig::load();
        let next_layout = match cfg.keyboard_layout.as_str() {
            "latam" => "es",
            "es" => "us",
            _ => "latam",
        };
        cfg.keyboard_layout = next_layout.to_string();
        cfg.keyboard_variant = String::new();
        let _ = cfg.save();
        let _ = malus_de_common::ipc::IpcClient::send_command(
            malus_de_common::ipc::IpcMessage::SetKeyboardLayout {
                layout: next_layout.to_string(),
                variant: String::new(),
            },
        );
        btn_click.set_label(&format!("⌨ {}", cfg.layout_short_badge()));
        btn_click.set_tooltip_text(Some(&tf(
            "tray.kbd_tooltip",
            &[("layout", cfg.layout_display_name())],
        )));
    });

    let btn_sync = btn.clone();
    let refresh_kb: Rc<dyn Fn()> = Rc::new(move || {
        let cfg = malus_de_common::config::InputConfig::load();
        let expected = format!("⌨ {}", cfg.layout_short_badge());
        if btn_sync.label().as_deref() != Some(expected.as_str()) {
            btn_sync.set_label(&expected);
            btn_sync.set_tooltip_text(Some(&tf(
                "tray.kbd_tooltip",
                &[("layout", cfg.layout_display_name())],
            )));
        }
    });
    super::bar_registry::register(super::bar_registry::Hook::KeyboardLabel, refresh_kb);
    // Un solo vigilante del archivo para todas las barras.
    let has_monitor = KEYBOARD_CONFIG_MONITOR.with(|cell| cell.borrow().is_some());
    let input_file = gtk4::gio::File::for_path(malus_de_common::config::InputConfig::config_path());
    if has_monitor {
        // Ya vigilado por otra barra.
    } else if let Ok(monitor) = input_file.monitor_file(
        gtk4::gio::FileMonitorFlags::NONE,
        gtk4::gio::Cancellable::NONE,
    ) {
        monitor.connect_changed(move |_, _, _, _| {
            refresh_keyboard_layout_badge();
        });
        KEYBOARD_CONFIG_MONITOR.with(|cell| {
            *cell.borrow_mut() = Some(monitor);
        });
    }

    btn
}

// ==========================================
// 1. Wi-Fi Menu Extra
// ==========================================

fn create_wifi_tray_button() -> MenuButton {
    let menu_btn = MenuButton::builder()
        .css_classes(["network-pill", "topbar-btn"])
        .tooltip_text(t("tray.wifi"))
        .has_frame(false)
        .always_show_arrow(false)
        .build();

    let icon = Image::from_icon_name("network-wireless-symbolic");
    menu_btn.set_child(Some(&icon));

    let popover = Popover::builder()
        .css_classes(["control-center-popover", "sound-menu-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(Align::End)
        .build();
    popover.set_offset(0, 4);
    crate::ui::theme::register_popover(&popover);

    let popover_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .width_request(292)
        .spacing(7)
        .build();

    // Header: Título + Switch
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .margin_start(6)
        .margin_end(6)
        .build();

    let title_lbl = Label::builder()
        .label(t("tray.wifi"))
        .css_classes(["sound-menu-title"])
        .hexpand(true)
        .xalign(0.0)
        .valign(Align::Center)
        .build();

    let wifi_switch = Switch::builder().valign(Align::Center).build();

    header.append(&title_lbl);
    header.append(&*wifi_switch);
    popover_box.append(&header);

    let sep_top = Separator::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["sound-menu-sep"])
        .margin_start(6)
        .margin_end(6)
        .build();
    popover_box.append(&sep_top);

    // Lista ajustada dinámicamente al contenido (sin altura mínima vacía ni padding extra)
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .max_content_height(260)
        .propagate_natural_height(true)
        .vexpand(false)
        .build();

    let content_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .vexpand(false)
        .build();
    scrolled.set_child(Some(&content_box));
    popover_box.append(&scrolled);

    // Footer: Separador y Preferencias de Wi-Fi
    let sep = Separator::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["sound-menu-sep"])
        .margin_start(6)
        .margin_end(6)
        .build();
    let pref_btn = Button::builder()
        .css_classes(["sound-menu-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .build();
    pref_btn.set_child(Some(
        &Label::builder()
            .label(t("tray.wifi_settings"))
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .build(),
    ));
    crate::ui::system_menu::attach_tray_squircle_button(&pref_btn, false, false, 4, 6);

    let pop_c = popover.clone();
    pref_btn.connect_clicked(move |_| {
        pop_c.popdown();
        let settings_bin = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("malus-de-settings")))
            .filter(|p| p.exists())
            .unwrap_or_else(|| std::path::PathBuf::from("malus-de-settings"));
        let mut command = Command::new(settings_bin);
        malus_de_common::config::set_cursor_environment(&mut command);
        let _ = command.args(["--panel", "wifi"]).spawn();
    });

    popover_box.append(&sep);
    popover_box.append(&pref_btn);

    set_tray_panel(&popover, &popover_box, SOUND_PANEL_PADDING);
    menu_btn.set_popover(Some(&popover));

    // Conectar Switch
    let is_updating_switch = Rc::new(RefCell::new(false));
    let is_upd_sw = is_updating_switch.clone();
    let cb_for_sw = content_box.clone();
    let sw_for_sw = wifi_switch.clone();
    let po_for_sw = popover.clone();
    let icon_sw = icon.clone();

    wifi_switch.connect_state_set(move |_sw, state| {
        if *is_upd_sw.borrow() {
            return glib::Propagation::Proceed;
        }
        info!("Tray Wi-Fi switch cambiado a: {}", state);

        let cb_inner = cb_for_sw.clone();
        let sw_inner = sw_for_sw.clone();
        let upd_inner = is_upd_sw.clone();
        let po_inner = po_for_sw.clone();
        let ico_inner = icon_sw.clone();

        glib::MainContext::default().spawn_local(async move {
            let _ = NetworkService::set_wifi_enabled(state).await;
            update_wifi_tray_icon(&ico_inner).await;
            refresh_wifi_tray_list(&cb_inner, &sw_inner, &upd_inner, &po_inner, &ico_inner).await;
        });

        glib::Propagation::Proceed
    });

    // Actualizar al abrir el Popover
    let cb_pop = content_box.clone();
    let sw_pop = wifi_switch.clone();
    let upd_pop = is_updating_switch.clone();
    let po_pop = popover.clone();
    let ico_pop = icon.clone();

    popover.connect_show(move |_| {
        let cb = cb_pop.clone();
        let sw = sw_pop.clone();
        let upd = upd_pop.clone();
        let po = po_pop.clone();
        let ico = ico_pop.clone();

        glib::MainContext::default().spawn_local(async move {
            update_wifi_tray_icon(&ico).await;
            refresh_wifi_tray_list(&cb, &sw, &upd, &po, &ico).await;
        });
    });

    // Actualización inicial del icono
    let ico_init = icon.clone();
    glib::MainContext::default().spawn_local(async move {
        update_wifi_tray_icon(&ico_init).await;
    });

    // Sincronización en tiempo real con NetworkManager (ej. si se alterna Wi-Fi desde Ajustes o Centro de Control)
    if let Some(bus) = system_dbus_connection() {
        let cb_sig = content_box.clone();
        let sw_sig = wifi_switch.clone();
        let upd_sig = is_updating_switch.clone();
        let po_sig = popover.clone();
        let ico_sig = icon.clone();
        let pending = Rc::new(Cell::new(false));
        let list_due = Rc::new(Cell::new(false));
        // Agrupa las ráfagas de avisos. `with_list` rehace también la lista de redes si está a la
        // vista; con los cambios de señal no, porque rehacerla lanza otro escaneo.
        let schedule: Rc<dyn Fn(bool)> = Rc::new(move |with_list| {
            list_due.set(list_due.get() || with_list);
            if pending.replace(true) {
                return;
            }
            let (pending, list_due) = (pending.clone(), list_due.clone());
            let cb = cb_sig.clone();
            let sw = sw_sig.clone();
            let upd = upd_sig.clone();
            let po = po_sig.clone();
            let ico = ico_sig.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(160), move || {
                pending.set(false);
                let with_list = list_due.replace(false);
                glib::MainContext::default().spawn_local(async move {
                    update_wifi_tray_icon(&ico).await;
                    if with_list && po.is_visible() {
                        refresh_wifi_tray_list(&cb, &sw, &upd, &po, &ico).await;
                    }
                });
            });
        });

        // (interfaz, propiedades que importan, si afectan a la lista de redes)
        const WATCHED: [(&str, &[&str], bool); 4] = [
            (
                "org.freedesktop.NetworkManager",
                &["WirelessEnabled", "PrimaryConnection", "State", "Connectivity"],
                true,
            ),
            (
                "org.freedesktop.NetworkManager.Device",
                &["State", "Ip4Connectivity", "Ip6Connectivity"],
                false,
            ),
            ("org.freedesktop.NetworkManager.Device.Wireless", &["ActiveAccessPoint"], false),
            (NM_ACCESS_POINT_IFACE, &["Strength"], false),
        ];
        for (iface, keys, with_list) in WATCHED {
            let schedule = schedule.clone();
            let sub_id = bus.signal_subscribe(
                Some("org.freedesktop.NetworkManager"),
                Some("org.freedesktop.DBus.Properties"),
                Some("PropertiesChanged"),
                None,
                Some(iface),
                gtk4::gio::DBusSignalFlags::NONE,
                move |_conn, _sender, path, _iface, _signal, params| {
                    let other_ap = iface == NM_ACCESS_POINT_IFACE
                        && ACTIVE_WIFI_AP.with(|ap| ap.borrow().as_deref() != Some(path));
                    if !other_ap && dbus_props_changed_matches(params, iface, keys) {
                        schedule(with_list);
                    }
                },
            );
            SYSTEM_DBUS_SUBS.with(|subs| subs.borrow_mut().push(sub_id));
        }
    }

    menu_btn
}

async fn refresh_wifi_tray_list(
    content_box: &GtkBox,
    wifi_switch: &Switch,
    is_upd_sw: &Rc<RefCell<bool>>,
    popover: &Popover,
    tray_icon: &Image,
) {
    while let Some(child) = content_box.first_child() {
        content_box.remove(&child);
    }

    let (enabled, networks) = NetworkService::scan_networks().await;

    *is_upd_sw.borrow_mut() = true;
    wifi_switch.set_state(enabled);
    *is_upd_sw.borrow_mut() = false;

    if !enabled {
        let disabled_lbl = Label::builder()
            .label(t("tray.wifi_off"))
            .css_classes(["sound-menu-section"])
            .xalign(0.0)
            .halign(Align::Start)
            .margin_start(6)
            .margin_end(6)
            .margin_top(2)
            .margin_bottom(2)
            .build();
        content_box.append(&disabled_lbl);
        return;
    }

    // Red conectada actualmente
    if let Some(active) = networks.iter().find(|n| n.in_use) {
        let active_header = Label::builder()
            .label(t("tray.wifi_current_network"))
            .css_classes(["sound-menu-section"])
            .xalign(0.0)
            .halign(Align::Start)
            .margin_start(6)
            .margin_end(6)
            .build();
        content_box.append(&active_header);

        let active_card = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Fill)
            .valign(Align::Center)
            .hexpand(true)
            .vexpand(false)
            .spacing(8)
            .margin_top(2)
            .margin_bottom(2)
            .margin_start(6)
            .margin_end(6)
            .build();

        let circle = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .width_request(24)
            .height_request(24)
            .halign(Align::Start)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .css_classes(["sound-menu-device-circle", "sound-menu-device-circle-active"])
            .build();
        let sig_icon = Image::builder()
            .icon_name(get_wifi_signal_icon(active.signal))
            .pixel_size(13)
            .width_request(24)
            .height_request(24)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .build();
        circle.append(&sig_icon);

        let ssid_lbl = Label::builder()
            .label(&active.ssid)
            .css_classes(["sound-menu-device-name"])
            .hexpand(true)
            .halign(Align::Start)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();

        let check_icon = Image::builder()
            .icon_name("object-select-symbolic")
            .css_classes(["cc-item-check"])
            .pixel_size(13)
            .hexpand(false)
            .halign(Align::End)
            .build();

        active_card.append(&circle);
        active_card.append(&ssid_lbl);
        active_card.append(&check_icon);
        content_box.append(&active_card);
    }

    // Otras redes disponibles
    let other_networks: Vec<&WifiApInfo> = networks.iter().filter(|n| !n.in_use).collect();
    if other_networks.is_empty() {
        let empty_lbl = Label::builder()
            .label(t("tray.wifi_no_other_networks"))
            .css_classes(["sound-menu-section"])
            .xalign(0.0)
            .halign(Align::Start)
            .margin_start(6)
            .margin_end(6)
            .margin_top(2)
            .build();
        content_box.append(&empty_lbl);
    } else {
        let others_lbl = Label::builder()
            .label(t("tray.wifi_other_networks"))
            .css_classes(["sound-menu-section"])
            .xalign(0.0)
            .halign(Align::Start)
            .margin_start(6)
            .margin_end(6)
            .margin_top(4)
            .build();
        content_box.append(&others_lbl);

        let list_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .vexpand(false)
            .build();

        for net in other_networks {
            let row_btn = Button::builder()
                .css_classes(["sound-menu-device-row"])
                .has_frame(false)
                .halign(Align::Fill)
                .hexpand(true)
                .build();

            let row_content = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .halign(Align::Fill)
                .valign(Align::Center)
                .hexpand(true)
                .vexpand(false)
                .spacing(8)
                .build();

            let circle = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .width_request(24)
                .height_request(24)
                .halign(Align::Start)
                .valign(Align::Center)
                .hexpand(false)
                .vexpand(false)
                .css_classes(["sound-menu-device-circle"])
                .build();
            let sig_icon = Image::builder()
                .icon_name(get_wifi_signal_icon(net.signal))
                .pixel_size(13)
                .width_request(24)
                .height_request(24)
                .halign(Align::Center)
                .valign(Align::Center)
                .hexpand(false)
                .vexpand(false)
                .build();
            circle.append(&sig_icon);

            let ssid_lbl = Label::builder()
                .label(&net.ssid)
                .css_classes(["sound-menu-device-name"])
                .hexpand(true)
                .halign(Align::Start)
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build();

            row_content.append(&circle);
            row_content.append(&ssid_lbl);

            if net.is_encrypted {
                let lock_icon = Image::builder()
                    .icon_name("channel-secure-symbolic")
                    .css_classes(["cc-item-lock"])
                    .pixel_size(12)
                    .hexpand(false)
                    .halign(Align::End)
                    .build();
                row_content.append(&lock_icon);
            }

            row_btn.set_child(Some(&row_content));
            crate::ui::system_menu::attach_tray_squircle_button(&row_btn, false, false, 2, 6);

            let target = net.clone();
            let cb_c = content_box.clone();
            let sw_c = wifi_switch.clone();
            let upd_c = is_upd_sw.clone();
            let po_c = popover.clone();
            let ico_c = tray_icon.clone();

            row_btn.connect_clicked(move |_| {
                let cb = cb_c.clone();
                let sw = sw_c.clone();
                let upd = upd_c.clone();
                let po = po_c.clone();
                let ico = ico_c.clone();

                let menu = po.clone();
                crate::ui::wifi_join::connect(&target, move || menu.popdown(), move || {
                    let (cb, sw, upd, po, ico) = (cb.clone(), sw.clone(), upd.clone(), po.clone(), ico.clone());
                    glib::spawn_future_local(async move {
                        update_wifi_tray_icon(&ico).await;
                        refresh_wifi_tray_list(&cb, &sw, &upd, &po, &ico).await;
                    });
                });
            });

            list_box.append(&row_btn);
        }

        content_box.append(&list_box);
    }
}

const NM_ACCESS_POINT_IFACE: &str = "org.freedesktop.NetworkManager.AccessPoint";

async fn update_wifi_tray_icon(icon: &Image) {
    let status = NetworkService::wifi_status().await;
    icon.set_icon_name(Some(wifi_status_icon(&status)));
    if let Some(button) = icon.ancestor(MenuButton::static_type()) {
        button.set_tooltip_text(Some(&wifi_status_tooltip(&status)));
    }
    ACTIVE_WIFI_AP.with(|ap| {
        *ap.borrow_mut() = match status {
            WifiStatus::Connected { ap_path, .. } => Some(ap_path),
            _ => None,
        };
    });
}

fn wifi_status_icon(status: &WifiStatus) -> &'static str {
    match status {
        WifiStatus::Off => "network-wireless-offline-symbolic",
        WifiStatus::Disconnected => "network-wireless-signal-none-symbolic",
        WifiStatus::Connecting => "network-wireless-acquiring-symbolic",
        WifiStatus::Connected { internet: false, .. } => "network-wireless-no-route-symbolic",
        WifiStatus::Connected { signal, .. } => get_wifi_signal_icon(*signal),
    }
}

fn wifi_status_tooltip(status: &WifiStatus) -> String {
    match status {
        WifiStatus::Off => t("tray.wifi_off").to_string(),
        WifiStatus::Disconnected => t("tray.wifi_disconnected").to_string(),
        WifiStatus::Connecting => t("tray.wifi_connecting").to_string(),
        WifiStatus::Connected { ssid, signal, internet, .. } => {
            let ssid = ssid.as_deref().unwrap_or_else(|| t("tray.wifi"));
            if *internet {
                format!("{ssid} · {signal} %")
            } else {
                format!("{ssid} · {}", t("tray.wifi_no_internet"))
            }
        }
    }
}

fn get_wifi_signal_icon(signal: u8) -> &'static str {
    if signal >= 80 {
        "network-wireless-signal-excellent-symbolic"
    } else if signal >= 55 {
        "network-wireless-signal-good-symbolic"
    } else if signal >= 30 {
        "network-wireless-signal-ok-symbolic"
    } else if signal >= 10 {
        "network-wireless-signal-weak-symbolic"
    } else {
        "network-wireless-signal-none-symbolic"
    }
}

// ==========================================
// 2. Bluetooth Menu Extra
// ==========================================

fn create_bluetooth_tray_button() -> MenuButton {
    // Registrar el agente D-Bus org.bluez.Agent1 de Malus DE al iniciar la sesión
    // para que el emparejamiento cree enlaces permanentes y los auriculares puedan reconectarse.
    glib::MainContext::default().spawn_local(async {
        BluetoothService::ensure_agent_registered().await;
    });

    let menu_btn = MenuButton::builder()
        .css_classes(["bluetooth-pill", "topbar-btn"])
        .tooltip_text(t("tray.bluetooth"))
        .has_frame(false)
        .always_show_arrow(false)
        .build();

    let icon = Image::from_icon_name("bluetooth-active-symbolic");
    menu_btn.set_child(Some(&icon));

    let popover = Popover::builder()
        .css_classes(["control-center-popover", "sound-menu-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(Align::End)
        .build();
    popover.set_offset(0, 4);
    crate::ui::theme::register_popover(&popover);

    let popover_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .width_request(296)
        .spacing(7)
        .build();

    // Header: Título + Spinner de búsqueda + Switch
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .margin_start(6)
        .margin_end(6)
        .build();

    let title_lbl = Label::builder()
        .label(t("tray.bluetooth"))
        .css_classes(["sound-menu-title"])
        .hexpand(true)
        .xalign(0.0)
        .valign(Align::Center)
        .build();

    let scan_spinner = Spinner::builder()
        .spinning(false)
        .visible(false)
        .valign(Align::Center)
        .build();

    let bt_switch = Switch::builder().valign(Align::Center).build();

    header.append(&title_lbl);
    header.append(&scan_spinner);
    header.append(&*bt_switch);
    popover_box.append(&header);

    let error_lbl = Label::builder()
        .css_classes(["sound-menu-section"])
        .xalign(0.0)
        .wrap(true)
        .visible(false)
        .margin_start(6)
        .margin_end(6)
        .build();
    popover_box.append(&error_lbl);

    let sep_top = Separator::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["sound-menu-sep"])
        .margin_start(6)
        .margin_end(6)
        .build();
    popover_box.append(&sep_top);

    // Lista ajustada dinámicamente al contenido (sin altura mínima vacía)
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .max_content_height(320)
        .propagate_natural_height(true)
        .vexpand(false)
        .build();

    let content_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .vexpand(false)
        .build();
    scrolled.set_child(Some(&content_box));
    popover_box.append(&scrolled);

    // Footer: Separador y Configuración de Bluetooth...
    let sep = Separator::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["sound-menu-sep"])
        .margin_start(6)
        .margin_end(6)
        .build();
    let pref_btn = Button::builder()
        .css_classes(["sound-menu-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .build();
    pref_btn.set_child(Some(
        &Label::builder()
            .label(t("tray.bluetooth_settings"))
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .build(),
    ));
    crate::ui::system_menu::attach_tray_squircle_button(&pref_btn, false, false, 4, 6);

    let pop_c = popover.clone();
    pref_btn.connect_clicked(move |_| {
        pop_c.popdown();
        let settings_bin = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("malus-de-settings")))
            .filter(|p| p.exists())
            .unwrap_or_else(|| std::path::PathBuf::from("malus-de-settings"));
        let mut command = Command::new(settings_bin);
        malus_de_common::config::set_cursor_environment(&mut command);
        if let Err(err) = command.args(["--panel", "bluetooth"]).spawn() {
            tracing::error!("No se pudieron abrir los ajustes de Bluetooth de Malus DE: {err}");
        }
    });

    popover_box.append(&sep);
    popover_box.append(&pref_btn);

    set_tray_panel(&popover, &popover_box, SOUND_PANEL_PADDING);
    menu_btn.set_popover(Some(&popover));

    let is_updating_switch = Rc::new(RefCell::new(false));
    let pending_ops: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(HashSet::new()));
    let discovery_owned = Rc::new(Cell::new(false));

    // Conectar Switch
    {
        let is_upd_sw = is_updating_switch.clone();
        let cb_for_sw = content_box.clone();
        let sw_for_sw = bt_switch.clone();
        let po_for_sw = popover.clone();
        let icon_sw = icon.clone();
        let sp_sw = scan_spinner.clone();
        let err_sw = error_lbl.clone();
        let ops_sw = pending_ops.clone();
        let disc_sw = discovery_owned.clone();

        bt_switch.connect_state_set(move |_sw, state| {
            if *is_upd_sw.borrow() {
                return glib::Propagation::Proceed;
            }
            info!("Tray Bluetooth switch cambiado a: {}", state);
            err_sw.set_visible(false);

            let cb_inner = cb_for_sw.clone();
            let sw_inner = sw_for_sw.clone();
            let upd_inner = is_upd_sw.clone();
            let po_inner = po_for_sw.clone();
            let ico_inner = icon_sw.clone();
            let sp_inner = sp_sw.clone();
            let err_inner = err_sw.clone();
            let ops_inner = ops_sw.clone();
            let disc_inner = disc_sw.clone();

            glib::MainContext::default().spawn_local(async move {
                let _ = BluetoothService::set_powered(state).await;
                if state && po_inner.is_visible() {
                    if BluetoothService::set_discovering(true).await.is_ok() {
                        disc_inner.set(true);
                    }
                } else if !state {
                    disc_inner.set(false);
                }
                update_bluetooth_tray_icon(&ico_inner).await;
                refresh_bt_tray_list(
                    &cb_inner,
                    &sw_inner,
                    &upd_inner,
                    &po_inner,
                    &ico_inner,
                    &sp_inner,
                    &err_inner,
                    &ops_inner,
                )
                .await;
            });

            glib::Propagation::Proceed
        });
    }

    // Actualizar y activar búsqueda ligera al abrir Popover
    {
        let cb_pop = content_box.clone();
        let sw_pop = bt_switch.clone();
        let upd_pop = is_updating_switch.clone();
        let po_pop = popover.clone();
        let ico_pop = icon.clone();
        let sp_pop = scan_spinner.clone();
        let err_pop = error_lbl.clone();
        let ops_pop = pending_ops.clone();
        let disc_pop = discovery_owned.clone();

        popover.connect_show(move |_| {
            err_pop.set_visible(false);
            let cb = cb_pop.clone();
            let sw = sw_pop.clone();
            let upd = upd_pop.clone();
            let po = po_pop.clone();
            let ico = ico_pop.clone();
            let sp = sp_pop.clone();
            let err = err_pop.clone();
            let ops = ops_pop.clone();
            let disc = disc_pop.clone();

            glib::MainContext::default().spawn_local(async move {
                update_bluetooth_tray_icon(&ico).await;
                if BluetoothService::is_powered().await
                    && BluetoothService::set_discovering(true).await.is_ok()
                {
                    disc.set(true);
                    sp.set_visible(true);
                    sp.set_spinning(true);
                }
                refresh_bt_tray_list(&cb, &sw, &upd, &po, &ico, &sp, &err, &ops).await;
            });
        });
    }

    // Detener la búsqueda al cerrar el popover para no interferir con conexiones A2DP
    {
        let disc_close = discovery_owned.clone();
        let sp_close = scan_spinner.clone();
        popover.connect_closed(move |_| {
            sp_close.set_spinning(false);
            sp_close.set_visible(false);
            if disc_close.replace(false) {
                glib::MainContext::default().spawn_local(async {
                    let _ = BluetoothService::set_discovering(false).await;
                });
            }
        });
    }

    // Actualización inicial del icono
    let ico_init = icon.clone();
    glib::MainContext::default().spawn_local(async move {
        update_bluetooth_tray_icon(&ico_init).await;
    });

    // Sincronización en tiempo real con BlueZ (PropertiesChanged + ObjectManager InterfacesAdded/Removed)
    // más auto-recuperación silenciosa cuando un auricular Bluetooth se reconecta sin perfil A2DP activo.
    if let Some(bus) = system_dbus_connection() {
        let cb_sig = content_box.clone();
        let sw_sig = bt_switch.clone();
        let upd_sig = is_updating_switch.clone();
        let po_sig = popover.clone();
        let ico_sig = icon.clone();
        let sp_sig = scan_spinner.clone();
        let err_sig = error_lbl.clone();
        let ops_sig = pending_ops.clone();
        let pending = Rc::new(RefCell::new(false));
        let healing_paths: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(HashSet::new()));

        let schedule_refresh: Rc<dyn Fn()> = {
            let pend = pending.clone();
            let cb = cb_sig.clone();
            let sw = sw_sig.clone();
            let upd = upd_sig.clone();
            let po = po_sig.clone();
            let ico = ico_sig.clone();
            let sp = sp_sig.clone();
            let err = err_sig.clone();
            let ops = ops_sig.clone();
            Rc::new(move || {
                if *pend.borrow() {
                    return;
                }
                *pend.borrow_mut() = true;
                let pend_i = pend.clone();
                let cb_i = cb.clone();
                let sw_i = sw.clone();
                let upd_i = upd.clone();
                let po_i = po.clone();
                let ico_i = ico.clone();
                let sp_i = sp.clone();
                let err_i = err.clone();
                let ops_i = ops.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(180), move || {
                    *pend_i.borrow_mut() = false;
                    glib::MainContext::default().spawn_local(async move {
                        update_bluetooth_tray_icon(&ico_i).await;
                        if po_i.is_visible() {
                            refresh_bt_tray_list(
                                &cb_i, &sw_i, &upd_i, &po_i, &ico_i, &sp_i, &err_i, &ops_i,
                            )
                            .await;
                        }
                    });
                });
            })
        };

        let ref_props = schedule_refresh.clone();
        let heal_props = healing_paths.clone();
        let sub_props = bus.signal_subscribe(
            Some("org.bluez"),
            Some("org.freedesktop.DBus.Properties"),
            Some("PropertiesChanged"),
            None,
            None,
            gtk4::gio::DBusSignalFlags::NONE,
            move |_conn, _sender, path, _iface, _signal, params| {
                let adapter_changed = dbus_props_changed_matches(
                    params,
                    "org.bluez.Adapter1",
                    &["Powered", "Discovering"],
                );
                let device_changed = dbus_props_changed_matches(
                    params,
                    "org.bluez.Device1",
                    &["Connected", "Paired", "Bonded", "Trusted", "Alias", "Name", "RSSI"],
                );
                let battery_changed =
                    dbus_props_changed_matches(params, "org.bluez.Battery1", &["Percentage"]);

                // Si un dispositivo de audio se acaba de conectar automáticamente en segundo plano,
                // verificar tras ~1.2s si PipeWire levantó su sink A2DP y repararlo si quedó en `off`.
                if dbus_props_changed_bool(params, "org.bluez.Device1", "Connected") == Some(true)
                    && path.starts_with("/org/bluez/")
                {
                    let dev_path = path.to_string();
                    if heal_props.borrow_mut().insert(dev_path.clone()) {
                        let heal_done = heal_props.clone();
                        let ref_after_heal = ref_props.clone();
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(1200),
                            move || {
                                glib::MainContext::default().spawn_local(async move {
                                    let snap = BluetoothService::get_snapshot().await;
                                    if let Some(dev) =
                                        snap.my_devices.into_iter().find(|d| d.path == dev_path)
                                    {
                                        if dev.has_audio_profile_issue {
                                            tracing::info!(
                                                "🎧 [TopBar BT] Auto-reparando perfil A2DP de '{}' ({}) tras reconexión",
                                                dev.name,
                                                dev.address
                                            );
                                            let _ = BluetoothService::ensure_bt_audio_ready(
                                                &dev.path,
                                                &dev.address,
                                            )
                                            .await;
                                            refresh_volume_tray();
                                            ref_after_heal();
                                        }
                                    }
                                    heal_done.borrow_mut().remove(&dev_path);
                                });
                            },
                        );
                    }
                }

                if adapter_changed || device_changed || battery_changed {
                    ref_props();
                }
            },
        );
        SYSTEM_DBUS_SUBS.with(|subs| subs.borrow_mut().push(sub_props));

        let ref_added = schedule_refresh.clone();
        let sub_added = bus.signal_subscribe(
            Some("org.bluez"),
            Some("org.freedesktop.DBus.ObjectManager"),
            Some("InterfacesAdded"),
            None,
            None,
            gtk4::gio::DBusSignalFlags::NONE,
            move |_conn, _sender, _path, _iface, _signal, _params| {
                ref_added();
            },
        );
        SYSTEM_DBUS_SUBS.with(|subs| subs.borrow_mut().push(sub_added));

        let ref_removed = schedule_refresh;
        let sub_removed = bus.signal_subscribe(
            Some("org.bluez"),
            Some("org.freedesktop.DBus.ObjectManager"),
            Some("InterfacesRemoved"),
            None,
            None,
            gtk4::gio::DBusSignalFlags::NONE,
            move |_conn, _sender, _path, _iface, _signal, _params| {
                ref_removed();
            },
        );
        SYSTEM_DBUS_SUBS.with(|subs| subs.borrow_mut().push(sub_removed));
    }

    menu_btn
}

#[allow(clippy::too_many_arguments)]
async fn refresh_bt_tray_list(
    content_box: &GtkBox,
    bt_switch: &Switch,
    is_upd_sw: &Rc<RefCell<bool>>,
    popover: &Popover,
    tray_icon: &Image,
    scan_spinner: &Spinner,
    error_lbl: &Label,
    pending_ops: &Rc<RefCell<HashSet<String>>>,
) {
    let snap = BluetoothService::get_snapshot().await;
    let powered = snap.adapter.as_ref().is_some_and(|a| a.powered);
    let discovering = snap.adapter.as_ref().is_some_and(|a| a.discovering);

    *is_upd_sw.borrow_mut() = true;
    bt_switch.set_state(powered);
    *is_upd_sw.borrow_mut() = false;

    scan_spinner.set_visible(powered && discovering);
    scan_spinner.set_spinning(powered && discovering);

    while let Some(child) = content_box.first_child() {
        content_box.remove(&child);
    }

    if !powered {
        let disabled_lbl = Label::builder()
            .label(t("tray.bluetooth_off"))
            .css_classes(["sound-menu-section"])
            .xalign(0.0)
            .halign(Align::Start)
            .margin_start(6)
            .margin_end(6)
            .margin_top(2)
            .margin_bottom(2)
            .build();
        content_box.append(&disabled_lbl);
        return;
    }

    let make_bt_row = |dev: BtDeviceInfo, is_nearby: bool| -> Button {
        let row_btn = Button::builder()
            .css_classes(["sound-menu-device-row"])
            .has_frame(false)
            .halign(Align::Fill)
            .hexpand(true)
            .build();

        let row_content = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::Fill)
            .valign(Align::Center)
            .hexpand(true)
            .vexpand(false)
            .build();

        let circle = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .width_request(24)
            .height_request(24)
            .halign(Align::Start)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .css_classes(if dev.connected && !dev.has_audio_profile_issue {
                ["sound-menu-device-circle", "sound-menu-device-circle-active"].as_slice()
            } else {
                ["sound-menu-device-circle"].as_slice()
            })
            .build();
        let dev_icon = Image::builder()
            .icon_name(&dev.icon_name)
            .pixel_size(13)
            .width_request(24)
            .height_request(24)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .build();
        circle.append(&dev_icon);

        let name_lbl = Label::builder()
            .label(&dev.name)
            .css_classes(["sound-menu-device-name"])
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();

        row_content.append(&circle);
        row_content.append(&name_lbl);

        let in_progress = pending_ops.borrow().contains(&dev.path);
        let trailing_text: Option<String> = if in_progress {
            Some(
                if is_nearby {
                    t("tray.bluetooth_pairing")
                } else {
                    t("tray.bluetooth_connecting")
                }
                .to_string(),
            )
        } else if dev.has_audio_profile_issue {
            Some(t("tray.bluetooth_no_audio").to_string())
        } else if dev.connected {
            dev.battery.map(|bat| format!("{bat}%"))
        } else if is_nearby {
            Some(t("tray.bluetooth_connect_short").to_string())
        } else {
            None
        };

        if let Some(status_txt) = trailing_text {
            let st_lbl = Label::builder()
                .label(&status_txt)
                .css_classes(["sound-menu-section"])
                .xalign(1.0)
                .halign(Align::End)
                .hexpand(false)
                .valign(Align::Center)
                .build();
            row_content.append(&st_lbl);
        }

        row_btn.set_child(Some(&row_content));
        row_btn.set_sensitive(!in_progress);
        crate::ui::system_menu::attach_tray_squircle_button(&row_btn, false, false, 2, 6);

        let dev_click = dev.clone();
        let cb_c = content_box.clone();
        let sw_c = bt_switch.clone();
        let upd_c = is_upd_sw.clone();
        let po_c = popover.clone();
        let ico_c = tray_icon.clone();
        let sp_c = scan_spinner.clone();
        let err_c = error_lbl.clone();
        let ops_c = pending_ops.clone();

        row_btn.connect_clicked(move |_| {
            if ops_c.borrow().contains(&dev_click.path) {
                return;
            }
            ops_c.borrow_mut().insert(dev_click.path.clone());
            err_c.set_visible(false);

            let d = dev_click.clone();
            let cb = cb_c.clone();
            let sw = sw_c.clone();
            let upd = upd_c.clone();
            let po = po_c.clone();
            let ico = ico_c.clone();
            let sp = sp_c.clone();
            let err = err_c.clone();
            let ops = ops_c.clone();

            glib::MainContext::default().spawn_local(async move {
                refresh_bt_tray_list(&cb, &sw, &upd, &po, &ico, &sp, &err, &ops).await;
                let res = if is_nearby || !d.paired {
                    BluetoothService::pair_and_connect_device(&d.path, &d.address, d.is_audio).await
                } else if d.has_audio_profile_issue {
                    BluetoothService::reconnect_audio_device(&d.path, &d.address).await
                } else if d.connected {
                    BluetoothService::disconnect_device(&d.path).await
                } else {
                    BluetoothService::connect_device(&d.path, &d.address, d.is_audio).await
                };
                ops.borrow_mut().remove(&d.path);
                if let Err(msg) = res {
                    err.set_label(&format!("{}: {}", d.name, msg));
                    err.set_visible(true);
                } else {
                    err.set_visible(false);
                }
                update_bluetooth_tray_icon(&ico).await;
                refresh_volume_tray();
                refresh_bt_tray_list(&cb, &sw, &upd, &po, &ico, &sp, &err, &ops).await;
            });
        });

        row_btn
    };

    // 1. Mis dispositivos (vinculados / conectados)
    let dev_lbl = Label::builder()
        .label(t("tray.bluetooth_devices"))
        .css_classes(["sound-menu-section"])
        .xalign(0.0)
        .halign(Align::Start)
        .margin_start(6)
        .margin_end(6)
        .build();
    content_box.append(&dev_lbl);

    if snap.my_devices.is_empty() {
        let empty_lbl = Label::builder()
            .label(t("tray.bluetooth_no_devices"))
            .css_classes(["sound-menu-section"])
            .xalign(0.0)
            .halign(Align::Start)
            .margin_start(6)
            .margin_end(6)
            .margin_top(2)
            .margin_bottom(2)
            .build();
        content_box.append(&empty_lbl);
    } else {
        let list_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .vexpand(false)
            .build();
        for dev in snap.my_devices {
            list_box.append(&make_bt_row(dev, false));
        }
        content_box.append(&list_box);
    }

    // 2. Dispositivos cercanos detectados activamente con nombre real para emparejar en 1 clic
    let visible_nearby: Vec<BtDeviceInfo> = snap
        .nearby_devices
        .into_iter()
        .filter(|d| d.rssi.is_some() && !d.name.trim().is_empty() && d.name != d.address)
        .take(8)
        .collect();

    if !visible_nearby.is_empty() || discovering {
        let sep_mid = Separator::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["sound-menu-sep"])
            .margin_start(6)
            .margin_end(6)
            .margin_top(2)
            .build();
        content_box.append(&sep_mid);

        let nearby_lbl = Label::builder()
            .label(t("tray.bluetooth_nearby"))
            .css_classes(["sound-menu-section"])
            .xalign(0.0)
            .halign(Align::Start)
            .margin_start(6)
            .margin_end(6)
            .build();
        content_box.append(&nearby_lbl);

        if visible_nearby.is_empty() {
            let searching_lbl = Label::builder()
                .label(t("tray.bluetooth_searching"))
                .css_classes(["sound-menu-section"])
                .xalign(0.0)
                .halign(Align::Start)
                .margin_start(6)
                .margin_end(6)
                .margin_top(2)
                .margin_bottom(2)
                .build();
            content_box.append(&searching_lbl);
        } else {
            let nearby_box = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(2)
                .vexpand(false)
                .build();
            for dev in visible_nearby {
                nearby_box.append(&make_bt_row(dev, true));
            }
            content_box.append(&nearby_box);
        }
    }
}

async fn update_bluetooth_tray_icon(icon: &Image) {
    let powered = BluetoothService::is_powered().await;
    if powered {
        icon.set_icon_name(Some("bluetooth-active-symbolic"));
    } else {
        icon.set_icon_name(Some("bluetooth-disabled-symbolic"));
    }
}

// ==========================================
// 3. Sonido / Volumen Menu Extra
// ==========================================

fn create_volume_tray_button() -> MenuButton {
    let menu_btn = MenuButton::builder()
        .css_classes(["volume-pill", "topbar-btn"])
        .tooltip_text(t("tray.sound"))
        .has_frame(false)
        .always_show_arrow(false)
        .build();

    let icon = Image::from_icon_name("audio-volume-high-symbolic");
    menu_btn.set_child(Some(&icon));

    let popover = Popover::builder()
        .css_classes(["control-center-popover", "sound-menu-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(Align::End)
        .build();
    popover.set_offset(0, 4);
    crate::ui::theme::register_popover(&popover);

    let popover_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .width_request(292)
        .spacing(7)
        .build();

    // Cabecera "Sonido" + slider estilo macOS Tahoe (sin tarjeta anidada)
    let sound_section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .margin_start(6)
        .margin_end(6)
        .build();

    let sound_title = Label::builder()
        .label(t("tray.sound"))
        .css_classes(["sound-menu-title"])
        .xalign(0.0)
        .build();
    sound_section.append(&sound_title);

    let slider_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();

    let mute_btn = Button::builder()
        .css_classes(["sound-menu-vol-btn"])
        .has_frame(false)
        .valign(Align::Center)
        .tooltip_text(t("tray.sound_mute_tooltip"))
        .build();
    let vol_low_icon = Image::builder()
        .icon_name("audio-volume-low-symbolic")
        .pixel_size(14)
        .build();
    mute_btn.set_child(Some(&vol_low_icon));

    let volume_scale = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    crate::ui::control_center::disable_scale_scroll(&volume_scale);
    volume_scale.set_value(75.0);
    volume_scale.set_draw_value(false);
    volume_scale.set_hexpand(true);
    volume_scale.set_valign(Align::Center);
    volume_scale.set_css_classes(&["sound-menu-scale"]);
    malus_de_ui::range::style(&volume_scale);

    let max_vol_btn = Button::builder()
        .css_classes(["sound-menu-vol-btn"])
        .has_frame(false)
        .valign(Align::Center)
        .tooltip_text(t("tray.sound_vol_up_tooltip"))
        .build();
    let vol_high_icon = Image::builder()
        .icon_name("audio-volume-high-symbolic")
        .pixel_size(15)
        .build();
    max_vol_btn.set_child(Some(&vol_high_icon));

    slider_row.append(&mute_btn);
    slider_row.append(&volume_scale);
    slider_row.append(&max_vol_btn);
    sound_section.append(&slider_row);
    popover_box.append(&sound_section);

    let sep_top = Separator::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["sound-menu-sep"])
        .margin_start(6)
        .margin_end(6)
        .build();
    popover_box.append(&sep_top);

    // Sección "Salida" con lista real de dispositivos PipeWire y círculo azul activo
    let output_section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(5)
        .build();

    let output_lbl = Label::builder()
        .label(t("tray.sound_output"))
        .css_classes(["sound-menu-section"])
        .xalign(0.0)
        .margin_start(6)
        .margin_end(6)
        .build();
    output_section.append(&output_lbl);

    let devices_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .build();
    output_section.append(&devices_box);
    popover_box.append(&output_section);

    // Sección "Aplicaciones" (Mezclador por aplicación PipeWire, visible solo cuando hay flujos activos)
    let apps_section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(5)
        .visible(false)
        .build();
    let apps_sep = Separator::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["sound-menu-sep"])
        .margin_start(6)
        .margin_end(6)
        .build();
    let apps_lbl = Label::builder()
        .label(t("tray.sound_apps"))
        .css_classes(["sound-menu-section"])
        .xalign(0.0)
        .margin_start(6)
        .margin_end(6)
        .build();
    let apps_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .margin_start(6)
        .margin_end(6)
        .build();
    apps_section.append(&apps_sep);
    apps_section.append(&apps_lbl);
    apps_section.append(&apps_box);
    popover_box.append(&apps_section);

    let sep_bottom = Separator::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["sound-menu-sep"])
        .margin_start(6)
        .margin_end(6)
        .build();
    popover_box.append(&sep_bottom);

    // Footer: "Configuración de Sonido..." -> abre Malus DE Settings (--panel sound)
    let pref_btn = Button::builder()
        .css_classes(["sound-menu-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .build();
    pref_btn.set_child(Some(
        &Label::builder()
            .label(t("tray.sound_settings"))
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .build(),
    ));
    crate::ui::system_menu::attach_tray_squircle_button(&pref_btn, false, false, 4, 6);

    let pop_c = popover.clone();
    pref_btn.connect_clicked(move |_| {
        pop_c.popdown();
        let settings_bin = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("malus-de-settings")))
            .filter(|p| p.exists())
            .unwrap_or_else(|| std::path::PathBuf::from("malus-de-settings"));
        let mut command = Command::new(settings_bin);
        malus_de_common::config::set_cursor_environment(&mut command);
        if let Err(err) = command.args(["--panel", "sound"]).spawn() {
            tracing::error!("No se pudieron abrir los ajustes de Sonido de Malus DE: {err}");
        }
    });
    popover_box.append(&pref_btn);

    set_tray_panel(&popover, &popover_box, SOUND_PANEL_PADDING);
    menu_btn.set_popover(Some(&popover));

    // Lógica del Slider de volumen
    let is_updating_vol = Rc::new(RefCell::new(false));
    let is_upd_scale = is_updating_vol.clone();
    let low_ico_scale = vol_low_icon.clone();
    let tray_ico_scale = icon.clone();
    let last_tray_vol_feedback = Rc::new(RefCell::new(
        std::time::Instant::now() - std::time::Duration::from_secs(1),
    ));

    volume_scale.connect_value_changed(move |scale| {
        if *is_upd_scale.borrow() {
            return;
        }
        let val = scale.value();
        let tray_icon_name = if val < 1.0 {
            "audio-volume-muted-symbolic"
        } else if val < 35.0 {
            "audio-volume-low-symbolic"
        } else if val < 70.0 {
            "audio-volume-medium-symbolic"
        } else {
            "audio-volume-high-symbolic"
        };
        low_ico_scale.set_icon_name(Some(if val < 1.0 {
            "audio-volume-muted-symbolic"
        } else {
            "audio-volume-low-symbolic"
        }));
        tray_ico_scale.set_icon_name(Some(tray_icon_name));

        AudioService::set_volume(val);
        let now = std::time::Instant::now();
        if now.duration_since(*last_tray_vol_feedback.borrow())
            >= std::time::Duration::from_millis(180)
        {
            *last_tray_vol_feedback.borrow_mut() = now;
            AudioService::play_volume_feedback_if_enabled();
        }
    });

    // Botón izquierdo: silenciar / reactivar
    {
        let sc = volume_scale.clone();
        let li = vol_low_icon.clone();
        let ti = icon.clone();
        let lk = is_updating_vol.clone();
        mute_btn.connect_clicked(move |_| {
            AudioService::toggle_mute();
            let sc_c = sc.clone();
            let li_c = li.clone();
            let ti_c = ti.clone();
            let lk_c = lk.clone();
            glib::MainContext::default().spawn_local(async move {
                refresh_volume_tray_ui(&sc_c, &li_c, &ti_c, &lk_c).await;
            });
        });
    }

    // Botón derecho: subir volumen (+10%)
    {
        let sc = volume_scale.clone();
        max_vol_btn.connect_clicked(move |_| {
            let next = (sc.value() + 10.0).min(100.0);
            sc.set_value(next);
        });
    }

    let last_tray_mixer_write = Rc::new(RefCell::new(
        std::time::Instant::now() - std::time::Duration::from_secs(5),
    ));
    let refresh_holder: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let refresh_devices_and_vol: Rc<dyn Fn()> = {
        let sc = volume_scale.clone();
        let li = vol_low_icon.clone();
        let ti = icon.clone();
        let lk = is_updating_vol.clone();
        let dev_box = devices_box.clone();
        let app_sec = apps_section.clone();
        let app_box = apps_box.clone();
        let lw = last_tray_mixer_write.clone();
        let rf_h = refresh_holder.clone();
        Rc::new(move || {
            let sc_c = sc.clone();
            let li_c = li.clone();
            let ti_c = ti.clone();
            let lk_c = lk.clone();
            let dev_box_c = dev_box.clone();
            let app_sec_c = app_sec.clone();
            let app_box_c = app_box.clone();
            let lw_c = lw.clone();
            let rf_c = rf_h.clone();
            glib::MainContext::default().spawn_local(async move {
                refresh_volume_tray_ui(&sc_c, &li_c, &ti_c, &lk_c).await;
                let devices = AudioService::list_output_devices().await;
                let linked_bt = BluetoothService::get_linked_audio_devices_without_sink().await;
                populate_sound_output_rows(
                    &dev_box_c,
                    &devices,
                    &linked_bt,
                    &sc_c,
                    &li_c,
                    &ti_c,
                    &lk_c,
                );
                let streams = AudioService::list_app_streams().await;
                while let Some(child) = app_box_c.first_child() {
                    app_box_c.remove(&child);
                }
                if streams.is_empty() {
                    app_sec_c.set_visible(false);
                } else {
                    let on_routed: Rc<dyn Fn()> = {
                        let rf_inner = rf_c.clone();
                        Rc::new(move || {
                            if let Some(rf) = rf_inner.borrow().as_ref() {
                                rf();
                            }
                        })
                    };
                    for stream in &streams {
                        app_box_c.append(&super::control_center::build_per_app_mixer_row(
                            stream,
                            &devices,
                            &lw_c,
                            on_routed.clone(),
                        ));
                    }
                    app_sec_c.set_visible(true);
                }
            });
        })
    };
    *refresh_holder.borrow_mut() = Some(refresh_devices_and_vol.clone());

    // Actualizar al abrir Popover + suscripción reactiva en vivo (`pactl subscribe`) mientras permanezca abierto
    let tray_sound_watcher: Rc<RefCell<Option<crate::services::audio::PactlWatcher>>> =
        Rc::new(RefCell::new(None));
    {
        let rf = refresh_devices_and_vol.clone();
        let sw_c = tray_sound_watcher.clone();
        let lw_c = last_tray_mixer_write.clone();
        let pop_weak = popover.downgrade();
        popover.connect_show(move |_| {
            rf();
            if sw_c.borrow().is_some() {
                return;
            }
            let (tx, rx) = async_channel::bounded::<crate::services::audio::PactlEventKind>(32);
            let watcher = crate::services::audio::PactlWatcher::start(tx);
            *sw_c.borrow_mut() = Some(watcher);
            let rf_loop = rf.clone();
            let lw_loop = lw_c.clone();
            let pop_w = pop_weak.clone();
            let pending_debounce = Rc::new(RefCell::new(false));
            glib::MainContext::default().spawn_local(async move {
                while let Ok(kind) = rx.recv().await {
                    if !pop_w.upgrade().is_some_and(|p| p.is_visible()) {
                        continue;
                    }
                    if matches!(kind, crate::services::audio::PactlEventKind::Change)
                        && std::time::Instant::now().duration_since(*lw_loop.borrow())
                            < std::time::Duration::from_millis(500)
                    {
                        continue;
                    }
                    if *pending_debounce.borrow() {
                        continue;
                    }
                    *pending_debounce.borrow_mut() = true;
                    let pd = pending_debounce.clone();
                    let rf_fire = rf_loop.clone();
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(180),
                        move || {
                            *pd.borrow_mut() = false;
                            rf_fire();
                        },
                    );
                }
            });
        });
    }
    {
        let sw_close = tray_sound_watcher.clone();
        popover.connect_closed(move |_| {
            *sw_close.borrow_mut() = None;
        });
    }

    // Actualización inicial y registro para refresco en vivo (teclas multimedia / IPC)
    let sc_init = volume_scale.clone();
    let li_init = vol_low_icon.clone();
    let ti_init = icon.clone();
    let lk_init = is_updating_vol.clone();
    let trigger_vol_refresh: Rc<dyn Fn()> = Rc::new(move || {
        let sc = sc_init.clone();
        let li = li_init.clone();
        let ti = ti_init.clone();
        let lk = lk_init.clone();
        glib::MainContext::default().spawn_local(async move {
            refresh_volume_tray_ui(&sc, &li, &ti, &lk).await;
        });
    });
    trigger_vol_refresh();
    super::bar_registry::register(super::bar_registry::Hook::Volume, trigger_vol_refresh);

    menu_btn
}

fn populate_sound_output_rows(
    devices_box: &GtkBox,
    devices: &[crate::services::audio::AudioOutputDevice],
    linked_bt: &[BtDeviceInfo],
    scale: &Scale,
    low_icon: &Image,
    tray_icon: &Image,
    is_updating: &Rc<RefCell<bool>>,
) {
    while let Some(child) = devices_box.first_child() {
        devices_box.remove(&child);
    }

    for dev in devices {
        let row_btn = Button::builder()
            .css_classes(["sound-menu-device-row"])
            .has_frame(false)
            .halign(Align::Fill)
            .hexpand(true)
            .build();

        let row_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::Fill)
            .valign(Align::Center)
            .hexpand(true)
            .vexpand(false)
            .build();

        let circle = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .width_request(24)
            .height_request(24)
            .halign(Align::Start)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .css_classes(if dev.is_default {
                ["sound-menu-device-circle", "sound-menu-device-circle-active"].as_slice()
            } else {
                ["sound-menu-device-circle"].as_slice()
            })
            .build();
        let dev_img = Image::builder()
            .icon_name(dev.icon_name)
            .pixel_size(13)
            .width_request(24)
            .height_request(24)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .build();
        circle.append(&dev_img);

        let name_lbl = Label::builder()
            .label(&dev.description)
            .css_classes(["sound-menu-device-name"])
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();

        row_box.append(&circle);
        row_box.append(&name_lbl);
        if dev.is_default {
            let check = Image::builder()
                .icon_name("object-select-symbolic")
                .css_classes(["cc-item-check"])
                .pixel_size(13)
                .hexpand(false)
                .halign(Align::End)
                .build();
            row_box.append(&check);
        }
        row_btn.set_child(Some(&row_box));
        crate::ui::system_menu::attach_tray_squircle_button(&row_btn, false, false, 2, 6);

        let sink_name = dev.name.clone();
        let box_c = devices_box.clone();
        let sc_c = scale.clone();
        let li_c = low_icon.clone();
        let ti_c = tray_icon.clone();
        let lk_c = is_updating.clone();
        row_btn.connect_clicked(move |_| {
            let sink_target = sink_name.clone();
            let box_r = box_c.clone();
            let sc_r = sc_c.clone();
            let li_r = li_c.clone();
            let ti_r = ti_c.clone();
            let lk_r = lk_c.clone();
            glib::MainContext::default().spawn_local(async move {
                AudioService::set_default_sink(sink_target).await;
                refresh_volume_tray_ui(&sc_r, &li_r, &ti_r, &lk_r).await;
                let updated = AudioService::list_output_devices().await;
                let updated_bt = BluetoothService::get_linked_audio_devices_without_sink().await;
                populate_sound_output_rows(
                    &box_r,
                    &updated,
                    &updated_bt,
                    &sc_r,
                    &li_r,
                    &ti_r,
                    &lk_r,
                );
            });
        });

        devices_box.append(&row_btn);
    }

    // Dispositivos de audio Bluetooth vinculados que todavía no tienen sink activo (o quedaron sin perfil A2DP):
    // permite conectar y cambiar la salida de audio en 1 clic directamente desde el menú de Sonido.
    for bt in linked_bt {
        let row_btn = Button::builder()
            .css_classes(["sound-menu-device-row"])
            .has_frame(false)
            .halign(Align::Fill)
            .hexpand(true)
            .build();

        let row_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::Fill)
            .valign(Align::Center)
            .hexpand(true)
            .vexpand(false)
            .build();

        let circle = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .width_request(24)
            .height_request(24)
            .halign(Align::Start)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .css_classes(["sound-menu-device-circle"])
            .build();
        let dev_img = Image::builder()
            .icon_name(&bt.icon_name)
            .pixel_size(13)
            .width_request(24)
            .height_request(24)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .build();
        circle.append(&dev_img);

        let name_lbl = Label::builder()
            .label(&bt.name)
            .css_classes(["sound-menu-device-name"])
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();

        let status_lbl = Label::builder()
            .label(if bt.has_audio_profile_issue {
                t("tray.sound_bt_activate_audio")
            } else {
                t("tray.sound_bt_connect")
            })
            .css_classes(["sound-menu-section"])
            .xalign(1.0)
            .halign(Align::End)
            .hexpand(false)
            .valign(Align::Center)
            .build();

        row_box.append(&circle);
        row_box.append(&name_lbl);
        row_box.append(&status_lbl);
        row_btn.set_child(Some(&row_box));
        crate::ui::system_menu::attach_tray_squircle_button(&row_btn, false, false, 2, 6);

        let bt_c = bt.clone();
        let box_c = devices_box.clone();
        let sc_c = scale.clone();
        let li_c = low_icon.clone();
        let ti_c = tray_icon.clone();
        let lk_c = is_updating.clone();
        let st_c = status_lbl.clone();
        let btn_c = row_btn.clone();
        row_btn.connect_clicked(move |_| {
            btn_c.set_sensitive(false);
            st_c.set_label(t("tray.sound_bt_connecting"));
            let d = bt_c.clone();
            let box_r = box_c.clone();
            let sc_r = sc_c.clone();
            let li_r = li_c.clone();
            let ti_r = ti_c.clone();
            let lk_r = lk_c.clone();
            glib::MainContext::default().spawn_local(async move {
                if d.has_audio_profile_issue {
                    let _ = BluetoothService::reconnect_audio_device(&d.path, &d.address).await;
                } else {
                    let _ = BluetoothService::connect_device(&d.path, &d.address, true).await;
                }
                refresh_volume_tray_ui(&sc_r, &li_r, &ti_r, &lk_r).await;
                let updated = AudioService::list_output_devices().await;
                let updated_bt = BluetoothService::get_linked_audio_devices_without_sink().await;
                populate_sound_output_rows(
                    &box_r,
                    &updated,
                    &updated_bt,
                    &sc_r,
                    &li_r,
                    &ti_r,
                    &lk_r,
                );
            });
        });

        devices_box.append(&row_btn);
    }
}

async fn refresh_volume_tray_ui(
    scale: &Scale,
    low_icon: &Image,
    tray_icon: &Image,
    is_updating: &Rc<RefCell<bool>>,
) {
    let (vol, is_muted) = AudioService::get_volume().await;

    *is_updating.borrow_mut() = true;
    scale.set_value(if is_muted { 0.0 } else { vol });
    *is_updating.borrow_mut() = false;

    if is_muted || vol < 1.0 {
        low_icon.set_icon_name(Some("audio-volume-muted-symbolic"));
        tray_icon.set_icon_name(Some("audio-volume-muted-symbolic"));
    } else {
        low_icon.set_icon_name(Some("audio-volume-low-symbolic"));
        let icon_name = if vol < 35.0 {
            "audio-volume-low-symbolic"
        } else if vol < 70.0 {
            "audio-volume-medium-symbolic"
        } else {
            "audio-volume-high-symbolic"
        };
        tray_icon.set_icon_name(Some(icon_name));
    }
}

// ==========================================
// 4. Malus Link / AirDrop Menu Extra
// ==========================================

fn create_link_tray_button() -> MenuButton {
    let menu_btn = MenuButton::builder()
        .css_classes(["link-pill", "topbar-btn"])
        .tooltip_text(t("tray.airdrop_tooltip"))
        .has_frame(false)
        .always_show_arrow(false)
        .build();
    menu_btn.set_child(Some(&Image::from_icon_name("network-wireless-hotspot-symbolic")));

    let popover = Popover::builder()
        .css_classes(["control-center-popover", "sound-menu-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(Align::End)
        .build();
    popover.set_offset(0, 4);
    crate::ui::theme::register_popover(&popover);

    // Título, como en Wi-Fi o Bluetooth, y el contenido común con el Centro de Control.
    let popover_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .width_request(super::link_panel::WIDTH)
        .build();
    popover_box.append(
        &Label::builder()
            .label(t("tray.airdrop_title"))
            .css_classes(["sound-menu-title"])
            .xalign(0.0)
            .margin_start(6)
            .margin_end(6)
            .build(),
    );
    let close: Rc<dyn Fn()> = {
        let pop = popover.downgrade();
        Rc::new(move || {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
        })
    };
    let panel = super::link_panel::build(close, Rc::new(|_| {}));
    popover_box.append(&panel.widget);
    let refresh = panel.refresh.clone();
    popover.connect_show(move |_| refresh());

    set_tray_panel(&popover, &popover_box, SOUND_PANEL_PADDING);
    menu_btn.set_popover(Some(&popover));
    menu_btn
}

// ==========================================
// 5. Canopy Search Button
// ==========================================

fn create_canopy_button() -> Button {
    let canopy_btn = Button::builder()
        .css_classes(["canopy-pill", "topbar-btn"])
        .tooltip_text(t("tray.canopy_tooltip"))
        .has_frame(false)
        .build();
    let canopy_icon = Image::from_icon_name("system-search-symbolic");
    canopy_btn.set_child(Some(&canopy_icon));

    canopy_btn.connect_clicked(|_| {
        info!("Alternando Canopy nativo del compositor desde la barra superior...");
        if let Err(e) = malus_de_common::ipc::IpcClient::send_command(
            malus_de_common::ipc::IpcMessage::ToggleCanopy,
        ) {
            tracing::error!("Error al enviar ToggleCanopy al compositor: {:?}", e);
        }
    });

    canopy_btn
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connected(signal: u8, internet: bool) -> WifiStatus {
        WifiStatus::Connected { ap_path: "/ap".into(), ssid: Some("Casa".into()), signal, internet }
    }

    #[test]
    fn wifi_icon_follows_signal_and_state() {
        let icons = [
            wifi_status_icon(&WifiStatus::Off),
            wifi_status_icon(&WifiStatus::Disconnected),
            wifi_status_icon(&WifiStatus::Connecting),
            wifi_status_icon(&connected(100, false)),
            wifi_status_icon(&connected(90, true)),
            wifi_status_icon(&connected(60, true)),
            wifi_status_icon(&connected(40, true)),
            wifi_status_icon(&connected(15, true)),
        ];
        let unique: HashSet<_> = icons.iter().collect();
        assert_eq!(unique.len(), icons.len(), "cada estado tiene su icono: {icons:?}");
    }
}

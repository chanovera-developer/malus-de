use gtk4::prelude::*;
use gtk4::{
    Adjustment, Align, ApplicationWindow, Box as GtkBox, CheckButton, DrawingArea, Image, Label,
    MenuButton, Orientation, PolicyType, Popover, Scale, ScrolledWindow,
};
use malus_de_common::config::{ControlCenterConfig, MenuBarConfig};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::wifi_pane::{
    make_help_circle_button, make_popover_action_row, make_squircle_button,
    make_squircle_colored_badge, wrap_squircle_card, WIFI_CARD_SQUIRCLE_RADIUS,
};

const RECENT_OPTIONS: [(u32, Option<&str>); 7] = [
    (0, Some("settings_menubar.recent_none")),
    (5, None),
    (10, None),
    (15, None),
    (20, None),
    (30, None),
    (50, None),
];

const AUTO_HIDE_OPTION_KEYS: [&str; 4] = [
    "settings_menubar.auto_hide_fullscreen",
    "settings_menubar.auto_hide_always",
    "settings_menubar.auto_hide_desktop",
    "settings_menubar.auto_hide_never",
];

const VISIBILITY_MODE_OPTION_KEYS: [&str; 2] = [
    "settings_menubar.vis_always",
    "settings_menubar.vis_when_active",
];

const FOCUS_MODE_OPTION_KEYS: [&str; 3] = [
    "settings_menubar.vis_always",
    "settings_menubar.vis_when_active",
    "settings_menubar.vis_dont_show",
];

const USER_SWITCH_MODE_OPTION_KEYS: [&str; 3] = [
    "settings_menubar.user_full_name",
    "settings_menubar.user_account_name",
    "settings_menubar.user_icon",
];

#[derive(Clone)]
struct MenuBarControlSpec {
    label: &'static str,
    icon_name: &'static str,
    top_rgb: (f64, f64, f64),
    bot_rgb: (f64, f64, f64),
    has_checkbox: bool,
    get_checked: fn(&MenuBarConfig) -> bool,
    set_checked: fn(&mut MenuBarConfig, bool),
    extra: ControlRowExtra,
}

#[derive(Clone, Copy)]
enum ControlRowExtra {
    None,
    ClockOptions,
    BatteryOptions,
    ModeSelector {
        option_keys: &'static [&'static str],
        get_mode: fn(&MenuBarConfig) -> usize,
        set_mode: fn(&mut MenuBarConfig, usize),
        dim_when_unchecked: bool,
    },
}

fn control_specs() -> Vec<MenuBarControlSpec> {
    vec![
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_clock"),
            icon_name: "preferences-system-time-symbolic",
            top_rgb: (0.64, 0.65, 0.68),
            bot_rgb: (0.48, 0.49, 0.52),
            has_checkbox: false,
            get_checked: |_| true,
            set_checked: |_, _| {},
            extra: ControlRowExtra::ClockOptions,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_canopy"),
            icon_name: "system-search-symbolic",
            top_rgb: (0.20, 0.56, 0.99),
            bot_rgb: (0.04, 0.42, 0.92),
            has_checkbox: true,
            get_checked: |c| c.canopy,
            set_checked: |c, v| c.canopy = v,
            extra: ControlRowExtra::None,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_wifi"),
            icon_name: "network-wireless-symbolic",
            top_rgb: (0.16, 0.56, 0.99),
            bot_rgb: (0.03, 0.44, 0.94),
            has_checkbox: true,
            get_checked: |c| c.wifi,
            set_checked: |c, v| c.wifi = v,
            extra: ControlRowExtra::None,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_bluetooth"),
            icon_name: "bluetooth-active-symbolic",
            top_rgb: (0.15, 0.52, 0.98),
            bot_rgb: (0.04, 0.39, 0.88),
            has_checkbox: true,
            get_checked: |c| c.bluetooth,
            set_checked: |c, v| c.bluetooth = v,
            extra: ControlRowExtra::None,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_battery"),
            icon_name: "battery-level-100-symbolic",
            top_rgb: (0.31, 0.82, 0.41),
            bot_rgb: (0.18, 0.69, 0.29),
            has_checkbox: true,
            get_checked: |c| c.battery,
            set_checked: |c, v| c.battery = v,
            extra: ControlRowExtra::BatteryOptions,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_airdrop"),
            icon_name: "emblem-shared-symbolic",
            top_rgb: (0.35, 0.72, 0.99),
            bot_rgb: (0.17, 0.56, 0.95),
            has_checkbox: true,
            get_checked: |c| c.airdrop,
            set_checked: |c, v| c.airdrop = v,
            extra: ControlRowExtra::None,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_focus"),
            icon_name: "weather-clear-night-symbolic",
            top_rgb: (0.43, 0.41, 0.94),
            bot_rgb: (0.32, 0.30, 0.82),
            has_checkbox: true,
            get_checked: |c| c.focus,
            set_checked: |c, v| c.focus = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &FOCUS_MODE_OPTION_KEYS,
                get_mode: |c| c.focus_mode as usize,
                set_mode: |c, v| c.focus_mode = v as u8,
                dim_when_unchecked: false,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_screen_mirroring"),
            icon_name: "video-display-symbolic",
            top_rgb: (0.28, 0.74, 0.98),
            bot_rgb: (0.11, 0.55, 0.90),
            has_checkbox: true,
            get_checked: |c| c.screen_mirroring,
            set_checked: |c, v| c.screen_mirroring = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &VISIBILITY_MODE_OPTION_KEYS,
                get_mode: |c| c.screen_mirroring_mode as usize,
                set_mode: |c, v| c.screen_mirroring_mode = v as u8,
                dim_when_unchecked: false,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_display"),
            icon_name: "display-brightness-symbolic",
            top_rgb: (0.20, 0.56, 0.99),
            bot_rgb: (0.04, 0.43, 0.91),
            has_checkbox: true,
            get_checked: |c| c.display,
            set_checked: |c, v| c.display = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &VISIBILITY_MODE_OPTION_KEYS,
                get_mode: |c| c.display_mode as usize,
                set_mode: |c, v| c.display_mode = v as u8,
                dim_when_unchecked: false,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_sound"),
            icon_name: "audio-volume-high-symbolic",
            top_rgb: (0.98, 0.30, 0.35),
            bot_rgb: (0.86, 0.16, 0.22),
            has_checkbox: true,
            get_checked: |c| c.sound,
            set_checked: |c, v| c.sound = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &VISIBILITY_MODE_OPTION_KEYS,
                get_mode: |c| c.sound_mode as usize,
                set_mode: |c, v| c.sound_mode = v as u8,
                dim_when_unchecked: false,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_now_playing"),
            icon_name: "multimedia-player-symbolic",
            top_rgb: (0.98, 0.26, 0.44),
            bot_rgb: (0.86, 0.14, 0.32),
            has_checkbox: true,
            get_checked: |c| c.now_playing,
            set_checked: |c, v| c.now_playing = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &VISIBILITY_MODE_OPTION_KEYS,
                get_mode: |c| c.now_playing_mode as usize,
                set_mode: |c, v| c.now_playing_mode = v as u8,
                dim_when_unchecked: false,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_fast_user_switching"),
            icon_name: "avatar-default-symbolic",
            top_rgb: (0.64, 0.65, 0.68),
            bot_rgb: (0.48, 0.49, 0.52),
            has_checkbox: true,
            get_checked: |c| c.fast_user_switching,
            set_checked: |c, v| c.fast_user_switching = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &USER_SWITCH_MODE_OPTION_KEYS,
                get_mode: |c| c.fast_user_switching_mode as usize,
                set_mode: |c, v| c.fast_user_switching_mode = v as u8,
                dim_when_unchecked: true,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_input_source"),
            icon_name: "input-keyboard-symbolic",
            top_rgb: (0.64, 0.65, 0.68),
            bot_rgb: (0.48, 0.49, 0.52),
            has_checkbox: true,
            get_checked: |c| c.input_source,
            set_checked: |c, v| c.input_source = v,
            extra: ControlRowExtra::None,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_time_machine"),
            icon_name: "document-open-recent-symbolic",
            top_rgb: (0.24, 0.78, 0.72),
            bot_rgb: (0.12, 0.62, 0.57),
            has_checkbox: true,
            get_checked: |c| c.time_machine,
            set_checked: |c, v| c.time_machine = v,
            extra: ControlRowExtra::None,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_keyboard_brightness"),
            icon_name: "keyboard-brightness-symbolic",
            top_rgb: (0.64, 0.65, 0.68),
            bot_rgb: (0.48, 0.49, 0.52),
            has_checkbox: true,
            get_checked: |c| c.keyboard_brightness,
            set_checked: |c, v| c.keyboard_brightness = v,
            extra: ControlRowExtra::None,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_timer"),
            icon_name: "alarm-symbolic",
            top_rgb: (0.98, 0.62, 0.16),
            bot_rgb: (0.89, 0.47, 0.05),
            has_checkbox: true,
            get_checked: |c| c.timer,
            set_checked: |c, v| c.timer = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &VISIBILITY_MODE_OPTION_KEYS,
                get_mode: |c| c.timer_mode as usize,
                set_mode: |c, v| c.timer_mode = v as u8,
                dim_when_unchecked: false,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_weather"),
            icon_name: "weather-few-clouds-symbolic",
            top_rgb: (0.31, 0.71, 0.99),
            bot_rgb: (0.16, 0.53, 0.94),
            has_checkbox: true,
            get_checked: |c| c.weather,
            set_checked: |c, v| c.weather = v,
            extra: ControlRowExtra::None,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_power_profile"),
            icon_name: "power-profile-balanced-symbolic",
            top_rgb: (0.28, 0.76, 0.52),
            bot_rgb: (0.16, 0.62, 0.39),
            has_checkbox: true,
            get_checked: |c| c.power_profile,
            set_checked: |c, v| c.power_profile = v,
            extra: ControlRowExtra::None,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_window_tiling"),
            icon_name: "view-grid-symbolic",
            top_rgb: (0.36, 0.52, 0.96),
            bot_rgb: (0.22, 0.37, 0.85),
            has_checkbox: true,
            get_checked: |c| c.window_tiling,
            set_checked: |c, v| c.window_tiling = v,
            extra: ControlRowExtra::None,
        },
    ]
}

fn save_menubar_and_reload(cfg: &MenuBarConfig) {
    let _ = cfg.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadMenuBarConfig);
}

fn save_cc_appearance_and_reload(appearance: &ControlCenterConfig) {
    let mut latest = ControlCenterConfig::load();
    latest.background_opacity = appearance.background_opacity;
    latest.blur_enabled = appearance.blur_enabled;
    latest.refraction_enabled = appearance.refraction_enabled;
    latest.refraction_intensity = appearance.refraction_intensity;
    let _ = latest.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadControlCenterConfig);
}

fn cc_opacity_to_transparency_pct(opacity: f32) -> f64 {
    ((1.0 - (opacity.clamp(0.0, 0.95) / 0.95)) * 100.0)
        .round()
        .clamp(0.0, 100.0) as f64
}

fn cc_transparency_pct_to_opacity(pct: f64) -> f32 {
    (((1.0 - (pct.clamp(0.0, 100.0) / 100.0)) * 0.95).clamp(0.0, 0.95)) as f32
}

fn cc_intensity_to_pct(intensity: f32) -> f64 {
    (intensity.clamp(0.10, 1.50) * 100.0)
        .round()
        .clamp(10.0, 150.0) as f64
}

fn cc_pct_to_intensity(pct: f64) -> f32 {
    (pct.clamp(10.0, 150.0) / 100.0).clamp(0.10, 1.50) as f32
}

pub fn create_menubar_pane(
    parent_window: &ApplicationWindow,
    navigate: Rc<dyn Fn(&str)>,
) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Automatic)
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

    let cfg = Rc::new(RefCell::new(MenuBarConfig::load()));
    let cc_cfg = Rc::new(RefCell::new(ControlCenterConfig::load()));
    let syncing = Rc::new(Cell::new(false));
    let sync_hooks: Rc<RefCell<Vec<Box<dyn Fn(&MenuBarConfig)>>>> =
        Rc::new(RefCell::new(Vec::new()));
    let cc_sync_hooks: Rc<RefCell<Vec<Box<dyn Fn(&ControlCenterConfig)>>>> =
        Rc::new(RefCell::new(Vec::new()));

    // ------------------------------------------------------------------------
    // Tarjeta 1: Comportamiento general de la barra de menús
    // ------------------------------------------------------------------------
    let top_card = GtkBox::builder().orientation(Orientation::Vertical).build();

    let (bg_row, bg_sw) = build_switch_row(
        t("settings_menubar.show_background"),
        cfg.borrow().show_background,
        {
            let cfg_c = cfg.clone();
            let sync_c = syncing.clone();
            move |active| {
                if sync_c.get() {
                    return;
                }
                let mut b = cfg_c.borrow_mut();
                b.show_background = active;
                save_menubar_and_reload(&b);
            }
        },
    );

    let auto_hide_labels: Vec<&str> = AUTO_HIDE_OPTION_KEYS.iter().map(|k| t(k)).collect();
    let (auto_hide_row, set_auto_hide_idx) = build_dropdown_row(
        t("settings_menubar.auto_hide_label"),
        &auto_hide_labels,
        cfg.borrow().auto_hide_mode as usize,
        {
            let cfg_c = cfg.clone();
            let sync_c = syncing.clone();
            let bg_sw_c = bg_sw.clone();
            move |idx| {
                if sync_c.get() {
                    return;
                }
                let mode = idx as u8;
                let auto_hides = matches!(mode, 1 | 2);
                let mut b = cfg_c.borrow_mut();
                b.auto_hide_mode = mode;
                if auto_hides && !b.show_background {
                    b.show_background = true;
                    sync_c.set(true);
                    bg_sw_c.set_active(true);
                    sync_c.set(false);
                }
                save_menubar_and_reload(&b);
            }
        },
    );
    sync_hooks.borrow_mut().push(Box::new(move |c| {
        set_auto_hide_idx(c.auto_hide_mode as usize);
    }));
    sync_hooks.borrow_mut().push(Box::new(move |c| {
        bg_sw.set_active(c.show_background);
    }));
    // Mostrar en la pantalla secundaria (cada barra secundaria tiene su sección más abajo).
    let secondary_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .build();
    let rebuild_secondary: Rc<dyn Fn(&MenuBarConfig)> =
        build_secondary_bar_sections(&secondary_box, &cfg, &syncing);
    let (secondary_row, secondary_sw) = build_switch_row(
        t("settings_menubar.show_on_secondary"),
        cfg.borrow().show_on_secondary_displays,
        {
            let cfg_c = cfg.clone();
            let sync_c = syncing.clone();
            let rebuild_c = rebuild_secondary.clone();
            move |active| {
                if sync_c.get() {
                    return;
                }
                let snapshot = {
                    let mut b = cfg_c.borrow_mut();
                    b.show_on_secondary_displays = active;
                    save_menubar_and_reload(&b);
                    b.clone()
                };
                rebuild_c(&snapshot);
            }
        },
    );
    {
        let rebuild_c = rebuild_secondary.clone();
        sync_hooks.borrow_mut().push(Box::new(move |c| {
            secondary_sw.set_active(c.show_on_secondary_displays);
            rebuild_c(c);
        }));
    }
    // Al conectar o desconectar pantallas.
    if let Some(display) = gtk4::gdk::Display::default() {
        let cfg_c = cfg.clone();
        let rebuild_w = Rc::downgrade(&rebuild_secondary);
        let box_w = secondary_box.downgrade();
        display.monitors().connect_items_changed(move |_, _, _, _| {
            let (Some(rebuild), Some(_)) = (rebuild_w.upgrade(), box_w.upgrade()) else {
                return;
            };
            let snapshot = cfg_c.borrow().clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
                rebuild(&snapshot);
            });
        });
    }

    top_card.append(&auto_hide_row);
    top_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    top_card.append(&secondary_row);
    top_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    top_card.append(&bg_row);
    top_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let recent_owned: Vec<String> = RECENT_OPTIONS
        .iter()
        .map(|(n, key)| key.map(|k| t(k).to_string()).unwrap_or_else(|| n.to_string()))
        .collect();
    let recent_labels: Vec<&str> = recent_owned.iter().map(String::as_str).collect();
    let initial_recent_idx = recent_idx_for_count(cfg.borrow().recent_items_count);
    let (recent_row, set_recent_idx) = build_dropdown_row(
        t("settings_menubar.recent_items_label"),
        &recent_labels,
        initial_recent_idx,
        {
            let cfg_c = cfg.clone();
            let sync_c = syncing.clone();
            move |idx| {
                if sync_c.get() {
                    return;
                }
                let mut b = cfg_c.borrow_mut();
                b.recent_items_count = RECENT_OPTIONS.get(idx).map(|(n, _)| *n).unwrap_or(10);
                save_menubar_and_reload(&b);
            }
        },
    );
    sync_hooks.borrow_mut().push(Box::new(move |c| {
        set_recent_idx(recent_idx_for_count(c.recent_items_count));
    }));
    top_card.append(&recent_row);

    pane.append(&wrap_squircle_card(&top_card, WIFI_CARD_SQUIRCLE_RADIUS));
    pane.append(&secondary_box);

    // ------------------------------------------------------------------------
    // Tarjeta 2: Sugerencias en galería de controles
    // ------------------------------------------------------------------------
    let gallery_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let (gallery_row, gallery_sw) = build_switch_row(
        t("settings_menubar.show_gallery_suggestions"),
        cfg.borrow().show_gallery_suggestions,
        {
            let cfg_c = cfg.clone();
            let sync_c = syncing.clone();
            move |active| {
                if sync_c.get() {
                    return;
                }
                let mut b = cfg_c.borrow_mut();
                b.show_gallery_suggestions = active;
                save_menubar_and_reload(&b);
            }
        },
    );
    sync_hooks.borrow_mut().push(Box::new(move |c| {
        gallery_sw.set_active(c.show_gallery_suggestions);
    }));
    gallery_card.append(&gallery_row);
    pane.append(&wrap_squircle_card(&gallery_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // ------------------------------------------------------------------------
    // Sección: Controles de la barra de menús
    // ------------------------------------------------------------------------
    pane.append(
        &Label::builder()
            .label(t("settings_menubar.section_controls"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

    // Banner descriptivo con miniatura del Centro de control y botón Agregar controles...
    let banner_card = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    let banner_left = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    banner_left.append(
        &Label::builder()
            .label(t("settings_menubar.banner_desc"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    let (add_btn_wrap, add_btn) =
        make_squircle_button(t("settings_menubar.btn_add_controls"), false, None);
    add_btn_wrap.set_halign(Align::Start);
    banner_left.append(&add_btn_wrap);

    let preview_area = DrawingArea::new();
    preview_area.set_content_width(148);
    preview_area.set_content_height(78);
    preview_area.set_halign(Align::End);
    preview_area.set_valign(Align::Center);
    preview_area.set_draw_func(|_, cr, w, h| {
        draw_control_center_illustration(cr, w as f64, h as f64);
    });

    banner_card.append(&banner_left);
    banner_card.append(&preview_area);
    pane.append(&wrap_squircle_card(&banner_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // ------------------------------------------------------------------------
    // Tarjeta: Apariencia aislada del Centro de Control (Transparencia + Blur XOR Refracción)
    // ------------------------------------------------------------------------
    pane.append(
        &Label::builder()
            .label(t("settings_menubar.section_cc_appearance"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

    let cc_card = GtkBox::builder().orientation(Orientation::Vertical).build();

    let make_range_header = |title: &str, initial_val: &str| -> (GtkBox, Label) {
        let header = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .hexpand(true)
            .build();
        header.append(
            &Label::builder()
                .label(title)
                .css_classes(["wifi-row-title"])
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        let value_lbl = Label::builder()
            .label(initial_val)
            .css_classes(["dock-range-value"])
            .xalign(1.0)
            .build();
        header.append(&value_lbl);
        (header, value_lbl)
    };

    let make_range_marks = |left: &str, right: &str| -> GtkBox {
        let marks_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            .hexpand(true)
            .css_classes(["dock-range-marks"])
            .build();
        marks_box.append(
            &Label::builder()
                .label(left)
                .halign(Align::Start)
                .hexpand(true)
                .css_classes(["dock-range-mark-label"])
                .build(),
        );
        marks_box.append(
            &Label::builder()
                .label(right)
                .halign(Align::End)
                .css_classes(["dock-range-mark-label"])
                .build(),
        );
        marks_box
    };

    // Transparencia aislada de los widgets del Centro de Control
    let init_cc_transparency =
        cc_opacity_to_transparency_pct(cc_cfg.borrow().clamped_background_opacity());
    let cc_bg_row = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["wifi-pref-row", "dock-sliders-row"])
        .build();
    let (cc_bg_header, cc_bg_val_lbl) = make_range_header(
        t("settings_menubar.cc_bg_transparency_label"),
        &format!("{init_cc_transparency:.0}%"),
    );
    cc_bg_row.append(&cc_bg_header);
    let cc_bg_adj = Adjustment::new(init_cc_transparency, 0.0, 100.0, 2.0, 5.0, 0.0);
    let cc_bg_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&cc_bg_adj)
        .draw_value(false)
        .css_classes(["bat-limit-slider", "dock-range-slider"])
        .hexpand(true)
        .build();
    malus_de_ui::range::style(&cc_bg_slider);
    cc_bg_slider.add_mark(0.0, gtk4::PositionType::Bottom, None);
    cc_bg_slider.add_mark(50.0, gtk4::PositionType::Bottom, None);
    cc_bg_slider.add_mark(100.0, gtk4::PositionType::Bottom, None);
    {
        let cc = cc_cfg.clone();
        let sc = syncing.clone();
        let lbl = cc_bg_val_lbl.clone();
        cc_bg_slider.connect_value_changed(move |s| {
            let pct = s.value().round().clamp(0.0, 100.0);
            lbl.set_label(&format!("{pct:.0}%"));
            if sc.get() {
                return;
            }
            let mut b = cc.borrow_mut();
            b.background_opacity = cc_transparency_pct_to_opacity(pct);
            save_cc_appearance_and_reload(&b);
        });
    }
    {
        let sld = cc_bg_slider.clone();
        let lbl = cc_bg_val_lbl.clone();
        cc_sync_hooks.borrow_mut().push(Box::new(move |c| {
            let pct = cc_opacity_to_transparency_pct(c.clamped_background_opacity());
            lbl.set_label(&format!("{pct:.0}%"));
            sld.set_value(pct);
        }));
    }
    cc_bg_row.append(&cc_bg_slider);
    cc_bg_row.append(&make_range_marks(
        t("settings_menubar.cc_bg_transparency_solid"),
        t("settings_menubar.cc_bg_transparency_clear"),
    ));
    cc_card.append(&cc_bg_row);
    cc_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Capas visuales (excluyentes): Fondo esmerilado XOR Refracción de luz -> Intensidad del lente
    let init_cc_blur = cc_cfg.borrow().effective_blur_enabled();
    let init_cc_refract = cc_cfg.borrow().effective_refraction_enabled();
    let init_cc_lens_pct = cc_intensity_to_pct(cc_cfg.borrow().clamped_refraction_intensity());

    let cc_lens_row = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["wifi-pref-row", "dock-sliders-row"])
        .build();
    let (cc_lens_header, cc_lens_val_lbl) = make_range_header(
        t("settings_menubar.cc_refraction_intensity_label"),
        &format!("{init_cc_lens_pct:.0}%"),
    );
    cc_lens_row.append(&cc_lens_header);
    let cc_lens_adj = Adjustment::new(init_cc_lens_pct, 10.0, 150.0, 5.0, 10.0, 0.0);
    let cc_lens_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&cc_lens_adj)
        .draw_value(false)
        .css_classes(["bat-limit-slider", "dock-range-slider"])
        .hexpand(true)
        .build();
    malus_de_ui::range::style(&cc_lens_slider);
    cc_lens_slider.add_mark(10.0, gtk4::PositionType::Bottom, None);
    cc_lens_slider.add_mark(65.0, gtk4::PositionType::Bottom, None);
    cc_lens_slider.add_mark(150.0, gtk4::PositionType::Bottom, None);
    {
        let cc = cc_cfg.clone();
        let sc = syncing.clone();
        let lbl = cc_lens_val_lbl.clone();
        cc_lens_slider.connect_value_changed(move |s| {
            let pct = s.value().round().clamp(10.0, 150.0);
            lbl.set_label(&format!("{pct:.0}%"));
            if sc.get() {
                return;
            }
            let mut b = cc.borrow_mut();
            b.refraction_intensity = cc_pct_to_intensity(pct);
            save_cc_appearance_and_reload(&b);
        });
    }
    cc_lens_row.append(&cc_lens_slider);
    cc_lens_row.append(&make_range_marks(
        t("settings_menubar.cc_refraction_intensity_subtle"),
        t("settings_menubar.cc_refraction_intensity_strong"),
    ));
    cc_lens_slider.set_sensitive(init_cc_refract);
    cc_lens_row.set_opacity(if init_cc_refract { 1.0 } else { 0.55 });

    let cc_blur_sw_slot: Rc<RefCell<Option<Switch>>> = Rc::new(RefCell::new(None));
    let (cc_refract_row, cc_refract_sw) = build_switch_row_with_sub(
        t("settings_menubar.cc_refraction_layer_label"),
        t("settings_menubar.cc_refraction_layer_sub"),
        init_cc_refract,
        {
            let cc = cc_cfg.clone();
            let sc = syncing.clone();
            let l_row = cc_lens_row.clone();
            let l_sld = cc_lens_slider.clone();
            let blur_slot = cc_blur_sw_slot.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = cc.borrow_mut();
                b.refraction_enabled = active;
                if active {
                    b.blur_enabled = false;
                    if let Some(ref b_sw) = *blur_slot.borrow() {
                        sc.set(true);
                        b_sw.set_active(false);
                        sc.set(false);
                    }
                }
                l_sld.set_sensitive(active);
                l_row.set_opacity(if active { 1.0 } else { 0.55 });
                save_cc_appearance_and_reload(&b);
            }
        },
    );

    let (cc_blur_row, cc_blur_sw) = build_switch_row_with_sub(
        t("settings_menubar.cc_blur_layer_label"),
        t("settings_menubar.cc_blur_layer_sub"),
        init_cc_blur,
        {
            let cc = cc_cfg.clone();
            let sc = syncing.clone();
            let refr_sw = cc_refract_sw.clone();
            let l_row = cc_lens_row.clone();
            let l_sld = cc_lens_slider.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = cc.borrow_mut();
                b.blur_enabled = active;
                if active {
                    b.refraction_enabled = false;
                    sc.set(true);
                    refr_sw.set_active(false);
                    sc.set(false);
                    l_sld.set_sensitive(false);
                    l_row.set_opacity(0.55);
                }
                save_cc_appearance_and_reload(&b);
            }
        },
    );
    *cc_blur_sw_slot.borrow_mut() = Some(cc_blur_sw.clone());
    {
        let b_sw = cc_blur_sw.clone();
        let r_sw = cc_refract_sw.clone();
        let l_row = cc_lens_row.clone();
        let l_lbl = cc_lens_val_lbl.clone();
        let l_sld = cc_lens_slider.clone();
        cc_sync_hooks.borrow_mut().push(Box::new(move |c| {
            let eff_blur = c.effective_blur_enabled();
            let eff_refr = c.effective_refraction_enabled();
            let pct = cc_intensity_to_pct(c.clamped_refraction_intensity());
            b_sw.set_active(eff_blur);
            r_sw.set_active(eff_refr);
            l_sld.set_sensitive(eff_refr);
            l_row.set_opacity(if eff_refr { 1.0 } else { 0.55 });
            l_lbl.set_label(&format!("{pct:.0}%"));
            l_sld.set_value(pct);
        }));
    }

    cc_card.append(&cc_blur_row);
    cc_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    cc_card.append(&cc_refract_row);
    cc_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    cc_card.append(&cc_lens_row);
    pane.append(&wrap_squircle_card(&cc_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // Lista principal de controles de la barra de menús
    let controls_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let specs = control_specs();
    for (idx, spec) in specs.iter().enumerate() {
        if idx > 0 {
            controls_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        build_control_row(
            &controls_card,
            spec,
            parent_window,
            &navigate,
            &cfg,
            &syncing,
            &mut sync_hooks.borrow_mut(),
        );
    }
    pane.append(&wrap_squircle_card(&controls_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // Pie inferior: [Restablecer el centro de control...] [?]
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .margin_top(2)
        .build();
    let (reset_wrap, reset_btn) =
        make_squircle_button(t("settings_menubar.btn_reset_cc"), false, None);
    let (help_wrap, _) = make_help_circle_button(t("settings_menubar.help_tooltip"));
    footer.append(&reset_wrap);
    footer.append(&help_wrap);
    pane.append(&footer);

    let sync_all: Rc<dyn Fn(MenuBarConfig)> = Rc::new({
        let cfg_c = cfg.clone();
        let sync_c = syncing.clone();
        let hooks_c = sync_hooks;
        move |next_cfg: MenuBarConfig| {
            *cfg_c.borrow_mut() = next_cfg;
            let snapshot = cfg_c.borrow().clone();
            sync_c.set(true);
            for hook in hooks_c.borrow().iter() {
                hook(&snapshot);
            }
            sync_c.set(false);
        }
    });

    let sync_cc: Rc<dyn Fn(ControlCenterConfig)> = Rc::new({
        let cc_c = cc_cfg.clone();
        let sync_c = syncing.clone();
        let hooks_c = cc_sync_hooks;
        move |next_cc: ControlCenterConfig| {
            *cc_c.borrow_mut() = next_cc;
            let snapshot = cc_c.borrow().clone();
            sync_c.set(true);
            for hook in hooks_c.borrow().iter() {
                hook(&snapshot);
            }
            sync_c.set(false);
        }
    });

    {
        let parent_c = parent_window.clone();
        let cfg_c = cfg.clone();
        let sync_c = sync_all.clone();
        add_btn.connect_clicked(move |_| {
            open_add_controls_dialog(&parent_c, &cfg_c, &sync_c);
        });
    }

    {
        let sync_c = sync_all.clone();
        let sync_cc_c = sync_cc.clone();
        reset_btn.connect_clicked(move |_| {
            let defaults = MenuBarConfig::default();
            let cc_defaults = ControlCenterConfig::default();
            let _ = cc_defaults.save();
            save_menubar_and_reload(&defaults);
            sync_c(defaults);
            sync_cc_c(cc_defaults);
        });
    }

    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        sync_all(MenuBarConfig::load());
        sync_cc(ControlCenterConfig::load());
    });

    // La barra de menús también cambia estos ajustes (su menú contextual): seguirlos para no
    // sobrescribirlos al guardar desde aquí.
    {
        let file = gtk4::gio::File::for_path(MenuBarConfig::config_path());
        if let Ok(monitor) =
            file.monitor_file(gtk4::gio::FileMonitorFlags::NONE, gtk4::gio::Cancellable::NONE)
        {
            let refresh_w = Rc::downgrade(&refresh);
            let cfg_c = cfg.clone();
            monitor.connect_changed(move |_, _, _, event| {
                if !matches!(
                    event,
                    gtk4::gio::FileMonitorEvent::ChangesDoneHint
                        | gtk4::gio::FileMonitorEvent::Created
                ) {
                    return;
                }
                let next = MenuBarConfig::load();
                if *cfg_c.borrow() == next {
                    return;
                }
                if let Some(refresh) = refresh_w.upgrade() {
                    refresh();
                }
            });
            // Vive lo que viva el panel.
            unsafe {
                scrolled.set_data("menubar-config-monitor", monitor);
            }
        }
    }

    scrolled.set_child(Some(&pane));
    (scrolled, refresh)
}

/// Pantalla secundaria conectada: identidad (clave de sus ajustes) y nombre legible.
pub(crate) fn connected_secondary_displays() -> Vec<(String, String)> {
    let Some(display) = gtk4::gdk::Display::default() else {
        return Vec::new();
    };
    let monitors: Vec<gtk4::gdk::Monitor> = {
        let list = display.monitors();
        (0..list.n_items())
            .filter_map(|i| list.item(i))
            .filter_map(|m| m.downcast::<gtk4::gdk::Monitor>().ok())
            .collect()
    };
    // Misma elección de pantalla principal que la barra de menús.
    let displays_cfg = malus_de_common::config::DisplaysConfig::load();
    let primary = displays_cfg
        .primary_output()
        .and_then(|primary_cfg| {
            monitors.iter().find(|monitor| {
                let geo = monitor.geometry();
                primary_cfg.matches_monitor_identity(
                    monitor.connector().as_deref(),
                    monitor.model().as_deref(),
                    monitor.description().as_deref(),
                    geo.x(),
                    geo.y(),
                )
            })
        })
        .or_else(|| monitors.first())
        .cloned();
    monitors
        .iter()
        .filter(|m| Some(*m) != primary.as_ref())
        .map(|m| {
            let key = malus_de_common::config::menubar_display_key(
                m.manufacturer().as_deref(),
                m.model().as_deref(),
                m.connector().as_deref(),
            );
            let name = m
                .description()
                .map(|d| d.to_string())
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| key.clone());
            (key, name)
        })
        .collect()
}

/// Secciones de Ajustes de las barras de las pantallas secundarias: una por pantalla conectada,
/// con su propia ocultación automática y su propio fondo. Devuelve la función que las rehace
/// (solo si cambian las pantallas o la opción; si no, actualiza sus valores).
fn build_secondary_bar_sections(
    container: &GtkBox,
    cfg: &Rc<RefCell<MenuBarConfig>>,
    syncing: &Rc<Cell<bool>>,
) -> Rc<dyn Fn(&MenuBarConfig)> {
    let shown: Rc<RefCell<Option<Vec<(String, String)>>>> = Rc::new(RefCell::new(None));
    let setters: Rc<RefCell<Vec<Box<dyn Fn(&MenuBarConfig)>>>> =
        Rc::new(RefCell::new(Vec::new()));
    let container_w = container.downgrade();
    let initial = cfg.borrow().clone();
    let cfg = cfg.clone();
    let syncing = syncing.clone();
    let rebuild: Rc<dyn Fn(&MenuBarConfig)> = Rc::new(move |c: &MenuBarConfig| {
        let Some(container) = container_w.upgrade() else {
            return;
        };
        let wanted = if c.show_on_secondary_displays {
            connected_secondary_displays()
        } else {
            Vec::new()
        };
        if shown.borrow().as_ref() == Some(&wanted) {
            let was_syncing = syncing.replace(true);
            for setter in setters.borrow().iter() {
                setter(c);
            }
            syncing.set(was_syncing);
            return;
        }
        *shown.borrow_mut() = Some(wanted.clone());
        setters.borrow_mut().clear();
        while let Some(child) = container.first_child() {
            container.remove(&child);
        }
        container.set_visible(!wanted.is_empty());

        for (key, name) in wanted {
            container.append(
                &Label::builder()
                    .label(malus_de_common::i18n::tf(
                        "settings_menubar.secondary_bar_section",
                        &[("name", &name)],
                    ))
                    .css_classes(["wifi-section-title"])
                    .xalign(0.0)
                    .margin_top(6)
                    .build(),
            );
            let card = GtkBox::builder().orientation(Orientation::Vertical).build();
            let bar = c.secondary_bar(&key);

            let (bg_row, bg_sw) = build_switch_row(t("settings_menubar.show_background"), bar.show_background, {
                let cfg_c = cfg.clone();
                let sync_c = syncing.clone();
                let key = key.clone();
                let name = name.clone();
                move |active| {
                    if sync_c.get() {
                        return;
                    }
                    let mut b = cfg_c.borrow_mut();
                    let mut bar = b.secondary_bar(&key);
                    bar.show_background = active;
                    bar.name = name.clone();
                    b.secondary_bars.insert(key.clone(), bar);
                    save_menubar_and_reload(&b);
                }
            });

            let auto_hide_labels: Vec<&str> = AUTO_HIDE_OPTION_KEYS.iter().map(|k| t(k)).collect();
            let (auto_hide_row, set_auto_hide_idx) = build_dropdown_row(
                t("settings_menubar.auto_hide_label"),
                &auto_hide_labels,
                bar.auto_hide_mode as usize,
                {
                    let cfg_c = cfg.clone();
                    let sync_c = syncing.clone();
                    let bg_sw_c = bg_sw.clone();
                    let key = key.clone();
                    let name = name.clone();
                    move |idx| {
                        if sync_c.get() {
                            return;
                        }
                        let mode = idx as u8;
                        let mut b = cfg_c.borrow_mut();
                        let mut bar = b.secondary_bar(&key);
                        bar.auto_hide_mode = mode;
                        bar.name = name.clone();
                        // Como en la principal: si se oculta, necesita fondo para leerse.
                        if matches!(mode, 1 | 2) && !bar.show_background {
                            bar.show_background = true;
                            sync_c.set(true);
                            bg_sw_c.set_active(true);
                            sync_c.set(false);
                        }
                        b.secondary_bars.insert(key.clone(), bar);
                        save_menubar_and_reload(&b);
                    }
                },
            );
            {
                let key = key.clone();
                setters.borrow_mut().push(Box::new(move |c| {
                    let bar = c.secondary_bar(&key);
                    set_auto_hide_idx(bar.auto_hide_mode as usize);
                    bg_sw.set_active(bar.show_background);
                }));
            }
            card.append(&auto_hide_row);
            card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
            card.append(&bg_row);
            container.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));
        }
    });
    rebuild(&initial);
    rebuild
}

fn recent_idx_for_count(count: u32) -> usize {
    RECENT_OPTIONS
        .iter()
        .position(|(n, _)| *n == count)
        .unwrap_or(2)
}

fn build_switch_row_with_sub<F: Fn(bool) + 'static>(
    title: &str,
    subtitle: &str,
    initial: bool,
    on_toggle: F,
) -> (GtkBox, Switch) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    let text_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    text_col.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    text_col.append(
        &Label::builder()
            .label(subtitle)
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    row.append(&text_col);
    let sw = Switch::builder()
        .active(initial)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    sw.connect_state_set(move |_, active| {
        on_toggle(active);
        glib::Propagation::Proceed
    });
    row.append(&*sw);
    (row, sw)
}

fn build_switch_row<F: Fn(bool) + 'static>(
    title: &str,
    initial: bool,
    on_toggle: F,
) -> (GtkBox, Switch) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    let sw = Switch::builder()
        .active(initial)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    sw.connect_state_set(move |_, active| {
        on_toggle(active);
        glib::Propagation::Proceed
    });
    row.append(&*sw);
    (row, sw)
}

fn build_compact_dropdown<F: Fn(usize) + 'static>(
    options: &[&str],
    initial_idx: usize,
    on_select: F,
) -> (MenuButton, Rc<dyn Fn(usize)>) {
    let selected = Rc::new(Cell::new(initial_idx.min(options.len().saturating_sub(1))));
    let opts: Vec<String> = options.iter().map(|s| s.to_string()).collect();
    let cb = Rc::new(on_select);

    let inner = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    let cur_lbl = Label::builder()
        .label(opts.get(selected.get()).map(String::as_str).unwrap_or(""))
        .css_classes(["card-section-sub"])
        .build();
    inner.append(&cur_lbl);
    inner.append(
        &Image::builder()
            .icon_name("pan-down-symbolic")
            .pixel_size(12)
            .build(),
    );

    let btn = MenuButton::builder()
        .child(&inner)
        .has_frame(false)
        .always_show_arrow(false)
        .css_classes(["fw-rule-action-btn"])
        .valign(Align::Center)
        .build();
    let pop = Popover::builder()
        .has_arrow(false)
        .css_classes(["wifi-macos-popover"])
        .build();
    btn.set_popover(Some(&pop));

    let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let reb_fn: Rc<dyn Fn()> = {
        let pop_c = pop;
        let sel_c = selected.clone();
        let lbl_c = cur_lbl.clone();
        let opts_c = opts.clone();
        let cb_c = cb;
        let self_ref = rebuild.clone();
        Rc::new(move || {
            let mbox = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(1)
                .margin_top(4)
                .margin_bottom(4)
                .margin_start(4)
                .margin_end(4)
                .build();
            let cur = sel_c.get();
            for (idx, opt) in opts_c.iter().enumerate() {
                let (w, b) = make_popover_action_row(opt, true, (idx == cur).then_some("✓"));
                let pc = pop_c.clone();
                let sc = sel_c.clone();
                let lc = lbl_c.clone();
                let os = opt.clone();
                let cbc = cb_c.clone();
                let rfc = self_ref.clone();
                b.connect_clicked(move |_| {
                    pc.popdown();
                    sc.set(idx);
                    lc.set_label(&os);
                    if let Some(f) = rfc.borrow().as_ref() {
                        f();
                    }
                    cbc(idx);
                });
                mbox.append(&w);
            }
            pop_c.set_child(Some(&mbox));
        })
    };
    *rebuild.borrow_mut() = Some(reb_fn.clone());
    reb_fn();

    let set_selected: Rc<dyn Fn(usize)> = {
        let sel_c = selected;
        let lbl_c = cur_lbl;
        let opts_c = opts;
        let reb_c = reb_fn;
        Rc::new(move |idx: usize| {
            let clamped = idx.min(opts_c.len().saturating_sub(1));
            sel_c.set(clamped);
            if let Some(txt) = opts_c.get(clamped) {
                lbl_c.set_label(txt);
            }
            reb_c();
        })
    };

    (btn, set_selected)
}

fn build_dropdown_row<F: Fn(usize) + 'static>(
    title: &str,
    options: &[&str],
    initial_idx: usize,
    on_select: F,
) -> (GtkBox, Rc<dyn Fn(usize)>) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .css_classes(["wifi-pref-row"])
        .build();
    row.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .wrap(true)
            .xalign(0.0)
            .hexpand(true)
            .valign(Align::Center)
            .build(),
    );
    let (btn, set_selected) = build_compact_dropdown(options, initial_idx, on_select);
    row.append(&btn);
    (row, set_selected)
}

fn build_control_row(
    parent_card: &GtkBox,
    spec: &MenuBarControlSpec,
    parent_window: &ApplicationWindow,
    navigate: &Rc<dyn Fn(&str)>,
    cfg: &Rc<RefCell<MenuBarConfig>>,
    syncing: &Rc<Cell<bool>>,
    sync_hooks: &mut Vec<Box<dyn Fn(&MenuBarConfig)>>,
) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["wifi-pref-row"])
        .build();

    let initial_checked = (spec.get_checked)(&cfg.borrow());
    let mut mode_widget_for_dim: Option<MenuButton> = None;

    if spec.has_checkbox {
        let chk = CheckButton::builder()
            .active(initial_checked)
            .css_classes(["menubar-check"])
            .valign(Align::Center)
            .build();
        let set_checked_fn = spec.set_checked;
        let cfg_c = cfg.clone();
        let sync_c = syncing.clone();
        row.append(&chk);

        let badge = make_squircle_colored_badge(
            26,
            spec.icon_name,
            14,
            13.0,
            spec.top_rgb,
            spec.bot_rgb,
        );
        badge.set_valign(Align::Center);
        row.append(&badge);

        row.append(
            &Label::builder()
                .label(spec.label)
                .css_classes(["wifi-row-title"])
                .wrap(true)
                .xalign(0.0)
                .hexpand(true)
                .valign(Align::Center)
                .build(),
        );

        match spec.extra {
            ControlRowExtra::None => {}
            ControlRowExtra::BatteryOptions => {
                let (opt_wrap, opt_btn) =
                    make_squircle_button(t("settings_menubar.btn_battery_options"), false, None);
                let pw = parent_window.clone();
                let cc = cfg.clone();
                let nav_c = navigate.clone();
                opt_btn.connect_clicked(move |_| {
                    open_battery_options_dialog(&pw, &cc, &nav_c);
                });
                row.append(&opt_wrap);
            }
            ControlRowExtra::ModeSelector {
                option_keys,
                get_mode,
                set_mode,
                dim_when_unchecked,
            } => {
                let options: Vec<&str> = option_keys.iter().map(|k| t(k)).collect();
                let (btn, set_idx) = build_compact_dropdown(&options, get_mode(&cfg.borrow()), {
                    let cfg_m = cfg.clone();
                    let sync_m = syncing.clone();
                    move |idx| {
                        if sync_m.get() {
                            return;
                        }
                        let mut b = cfg_m.borrow_mut();
                        set_mode(&mut b, idx);
                        save_menubar_and_reload(&b);
                    }
                });
                if dim_when_unchecked {
                    btn.set_sensitive(initial_checked);
                    mode_widget_for_dim = Some(btn.clone());
                }
                row.append(&btn);
                sync_hooks.push(Box::new(move |c| {
                    set_idx(get_mode(c));
                }));
            }
            ControlRowExtra::ClockOptions => {}
        }

        let get_checked_fn = spec.get_checked;
        let dim_btn = mode_widget_for_dim.clone();
        chk.connect_toggled(move |cb| {
            let active = cb.is_active();
            if let Some(ref b) = dim_btn {
                b.set_sensitive(active);
            }
            if sync_c.get() {
                return;
            }
            let mut b = cfg_c.borrow_mut();
            set_checked_fn(&mut b, active);
            save_menubar_and_reload(&b);
        });

        let dim_btn_sync = mode_widget_for_dim;
        sync_hooks.push(Box::new(move |c| {
            let v = get_checked_fn(c);
            chk.set_active(v);
            if let Some(ref b) = dim_btn_sync {
                b.set_sensitive(v);
            }
        }));
    } else {
        // Reloj: no tiene casilla de verificación, alinea con espaciador de 15 px
        let spacer = GtkBox::builder()
            .width_request(15)
            .height_request(15)
            .valign(Align::Center)
            .build();
        row.append(&spacer);

        let badge = make_squircle_colored_badge(
            26,
            spec.icon_name,
            14,
            13.0,
            spec.top_rgb,
            spec.bot_rgb,
        );
        badge.set_valign(Align::Center);
        row.append(&badge);

        row.append(
            &Label::builder()
                .label(spec.label)
                .css_classes(["wifi-row-title"])
                .wrap(true)
                .xalign(0.0)
                .hexpand(true)
                .valign(Align::Center)
                .build(),
        );

        let (opt_wrap, opt_btn) =
            make_squircle_button(t("settings_menubar.btn_clock_options"), false, None);
        let pw = parent_window.clone();
        let cc = cfg.clone();
        opt_btn.connect_clicked(move |_| {
            open_clock_options_dialog(&pw, &cc);
        });
        row.append(&opt_wrap);
    }

    parent_card.append(&row);
}

fn draw_control_center_illustration(cr: &gtk4::cairo::Context, w: f64, h: f64) {
    let dark = libadwaita::StyleManager::default().is_dark();
    let _ = cr.save();

    let (bar_r, bar_g, bar_b, bar_a) = if dark {
        (1.0, 1.0, 1.0, 0.14)
    } else {
        (0.0, 0.0, 0.0, 0.09)
    };
    let (card_r, card_g, card_b, card_a) = if dark {
        (1.0, 1.0, 1.0, 0.12)
    } else {
        (1.0, 1.0, 1.0, 0.72)
    };
    let (pill_r, pill_g, pill_b, pill_a) = if dark {
        (1.0, 1.0, 1.0, 0.18)
    } else {
        (0.0, 0.0, 0.0, 0.07)
    };

    // Barra superior miniatura
    cr.save().ok();
    crate::squircle_path(cr, w, 12.0, 5.0);
    cr.set_source_rgba(bar_r, bar_g, bar_b, bar_a);
    let _ = cr.fill();
    cr.restore().ok();

    for i in 0..6 {
        let cx = w - 10.0 - (i as f64) * 11.0;
        cr.arc(cx, 6.0, 2.2, 0.0, std::f64::consts::TAU);
        cr.set_source_rgba(
            if dark { 1.0 } else { 0.35 },
            if dark { 1.0 } else { 0.37 },
            if dark { 1.0 } else { 0.42 },
            0.55,
        );
        let _ = cr.fill();
    }

    // Panel flotante tipo Centro de control debajo de la barra
    let cc_x = 12.0;
    let cc_y = 16.0;
    let cc_w = w - 16.0;
    let cc_h = h - 18.0;

    cr.save().ok();
    cr.translate(cc_x, cc_y);
    crate::squircle_path(cr, cc_w, cc_h, 10.0);
    cr.set_source_rgba(card_r, card_g, card_b, card_a);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(
        if dark { 1.0 } else { 0.0 },
        if dark { 1.0 } else { 0.0 },
        if dark { 1.0 } else { 0.0 },
        if dark { 0.14 } else { 0.08 },
    );
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    cr.restore().ok();

    // Bloques internos del mini Centro de control (2 filas x 2 columnas)
    let tile_rects = [
        (cc_x + 7.0, cc_y + 7.0, 52.0, 22.0),
        (cc_x + 65.0, cc_y + 7.0, 58.0, 22.0),
        (cc_x + 7.0, cc_y + 34.0, 34.0, 20.0),
        (cc_x + 46.0, cc_y + 34.0, 77.0, 20.0),
    ];
    for (idx, (x, y, tw, th)) in tile_rects.iter().enumerate() {
        cr.save().ok();
        cr.translate(*x, *y);
        crate::squircle_path(cr, *tw, *th, 6.0);
        cr.set_source_rgba(pill_r, pill_g, pill_b, pill_a);
        let _ = cr.fill();
        cr.restore().ok();

        cr.arc(x + 9.0, y + th * 0.5, 4.5, 0.0, std::f64::consts::TAU);
        let (ar, ag, ab) = if idx == 0 {
            crate::accent_color()
        } else {
            (0.55, 0.56, 0.60)
        };
        cr.set_source_rgba(ar, ag, ab, if idx == 0 { 0.85 } else { 0.45 });
        let _ = cr.fill();
    }

    let _ = cr.restore();
}

fn open_clock_options_dialog(parent: &ApplicationWindow, cfg: &Rc<RefCell<MenuBarConfig>>) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_menubar.dlg_clock_title"))
        .default_width(430)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let card = GtkBox::builder().orientation(Orientation::Vertical).build();

    let (date_row, _) = build_dropdown_row(
        t("settings_menubar.clock_show_date"),
        &[
            t("settings_menubar.clock_date_when_space"),
            t("settings_menubar.clock_date_always"),
            t("settings_menubar.clock_date_never"),
        ],
        cfg.borrow().clock_show_date as usize,
        {
            let cc = cfg.clone();
            move |idx| {
                let mut b = cc.borrow_mut();
                b.clock_show_date = idx as u8;
                save_menubar_and_reload(&b);
            }
        },
    );
    card.append(&date_row);

    let switches: [(&str, fn(&MenuBarConfig) -> bool, fn(&mut MenuBarConfig, bool)); 5] = [
        (
            t("settings_menubar.clock_show_dow"),
            |c| c.clock_show_day_of_week,
            |c, v| c.clock_show_day_of_week = v,
        ),
        (
            t("settings_menubar.clock_24h"),
            |c| c.clock_24h,
            |c, v| c.clock_24h = v,
        ),
        (
            t("settings_menubar.clock_am_pm"),
            |c| c.clock_show_am_pm,
            |c, v| c.clock_show_am_pm = v,
        ),
        (
            t("settings_menubar.clock_seconds"),
            |c| c.clock_show_seconds,
            |c, v| c.clock_show_seconds = v,
        ),
        (
            t("settings_menubar.clock_flash_sep"),
            |c| c.clock_flash_separators,
            |c, v| c.clock_flash_separators = v,
        ),
    ];

    for (title, getter, setter) in switches {
        card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        let initial = getter(&cfg.borrow());
        let cc = cfg.clone();
        let (row, _) = build_switch_row(title, initial, move |active| {
            let mut b = cc.borrow_mut();
            setter(&mut b, active);
            save_menubar_and_reload(&b);
        });
        card.append(&row);
    }

    vbox.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let (ok_wrap, ok_btn) = make_squircle_button(t("common.ok"), true, None);
    ok_wrap.set_halign(Align::End);
    let dlg_c = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&dlg_c));
    vbox.append(&ok_wrap);

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn open_battery_options_dialog(
    parent: &ApplicationWindow,
    cfg: &Rc<RefCell<MenuBarConfig>>,
    navigate: &Rc<dyn Fn(&str)>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_menubar.dlg_battery_title"))
        .default_width(420)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();

    let card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let (pct_row, _) = build_switch_row(
        t("settings_menubar.battery_show_pct"),
        cfg.borrow().battery_show_percentage,
        {
            let cc = cfg.clone();
            move |active| {
                let mut b = cc.borrow_mut();
                b.battery_show_percentage = active;
                save_menubar_and_reload(&b);
            }
        },
    );
    card.append(&pct_row);
    card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    let (cc_row, _) = build_switch_row(
        t("settings_menubar.battery_show_cc"),
        cfg.borrow().battery_show_in_control_center,
        {
            let cc = cfg.clone();
            move |active| {
                let mut b = cc.borrow_mut();
                b.battery_show_in_control_center = active;
                save_menubar_and_reload(&b);
            }
        },
    );
    card.append(&cc_row);
    vbox.append(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let btn_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let (go_wrap, go_btn) = make_squircle_button(t("settings_menubar.btn_go_battery"), false, None);
    let dlg_nav = dialog.clone();
    let nav_c = navigate.clone();
    go_btn.connect_clicked(move |_| {
        crate::close_attached_modal(&dlg_nav);
        nav_c("battery");
    });
    let (ok_wrap, ok_btn) = make_squircle_button(t("common.ok"), true, None);
    let dlg_ok = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&dlg_ok));
    btn_row.append(&go_wrap);
    btn_row.append(&ok_wrap);
    vbox.append(&btn_row);

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn open_add_controls_dialog(
    parent: &ApplicationWindow,
    cfg: &Rc<RefCell<MenuBarConfig>>,
    sync_all: &Rc<dyn Fn(MenuBarConfig)>,
) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_menubar.dlg_add_controls_title"))
        .default_width(450)
        .default_height(480)
        .build();
    crate::attach_modal_scrim(&dialog, parent);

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
            .label(t("settings_menubar.dlg_add_controls_desc"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .build();
    let card = GtkBox::builder().orientation(Orientation::Vertical).build();

    let mut first = true;
    for spec in control_specs().into_iter().filter(|s| s.has_checkbox) {
        if !first {
            card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        first = false;
        let row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(10)
            .css_classes(["wifi-pref-row"])
            .build();
        let badge = make_squircle_colored_badge(
            24,
            spec.icon_name,
            13,
            12.0,
            spec.top_rgb,
            spec.bot_rgb,
        );
        badge.set_valign(Align::Center);
        row.append(&badge);
        row.append(
            &Label::builder()
                .label(spec.label)
                .css_classes(["wifi-row-title"])
                .xalign(0.0)
                .hexpand(true)
                .valign(Align::Center)
                .build(),
        );
        let sw = Switch::builder()
            .active((spec.get_checked)(&cfg.borrow()))
            .css_classes(["macos-switch"])
            .valign(Align::Center)
            .build();
        let cc = cfg.clone();
        let sa = sync_all.clone();
        let setter = spec.set_checked;
        sw.connect_state_set(move |_, active| {
            let mut next = cc.borrow().clone();
            setter(&mut next, active);
            save_menubar_and_reload(&next);
            sa(next);
            glib::Propagation::Proceed
        });
        row.append(&*sw);
        card.append(&row);
    }

    scroll.set_child(Some(&wrap_squircle_card(&card, WIFI_CARD_SQUIRCLE_RADIUS)));
    vbox.append(&scroll);

    let (ok_wrap, ok_btn) = make_squircle_button(t("settings_menubar.btn_done"), true, None);
    ok_wrap.set_halign(Align::End);
    let dlg_ok = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&dlg_ok));
    vbox.append(&ok_wrap);

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_specs_match_menubar_layout_order() {
        malus_de_common::i18n::set_language(malus_de_common::i18n::Language::Es);
        let specs = control_specs();
        let labels: Vec<&str> = specs.iter().map(|s| s.label).collect();
        assert_eq!(
            labels,
            vec![
                "Reloj",
                "Canopy",
                "Wi-Fi",
                "Bluetooth",
                "Batería",
                "Malus Link",
                "Enfoque",
                "Duplicar pantalla",
                "Pantalla",
                "Sonido",
                "Ahora suena",
                "Cambio rápido de usuario",
                "Entrada de texto",
                "Time Machine",
                "Brillo del teclado",
                "Temporizador",
                "Clima",
                "Perfil de rendimiento",
                "Ordenamiento de ventanas",
            ]
        );
        assert!(!specs[0].has_checkbox);
        assert!(specs[1..].iter().all(|s| s.has_checkbox));
    }

    #[test]
    fn cc_appearance_slider_conversions_roundtrip_and_clamp() {
        assert_eq!(cc_opacity_to_transparency_pct(0.95), 0.0);
        assert_eq!(cc_opacity_to_transparency_pct(0.0), 100.0);
        assert!((cc_transparency_pct_to_opacity(0.0) - 0.95).abs() < 1e-5);
        assert!((cc_transparency_pct_to_opacity(100.0) - 0.0).abs() < 1e-5);
        let mid_opacity = cc_transparency_pct_to_opacity(50.0);
        assert_eq!(cc_opacity_to_transparency_pct(mid_opacity), 50.0);

        assert_eq!(cc_intensity_to_pct(0.65), 65.0);
        assert_eq!(cc_intensity_to_pct(3.0), 150.0);
        assert_eq!(cc_intensity_to_pct(0.0), 10.0);
        assert!((cc_pct_to_intensity(65.0) - 0.65).abs() < 1e-5);
    }
}

use malus_de_ui::{badge, button, range, surface};
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, CheckButton, DrawingArea, Image, Label,
    Orientation, PolicyType, ScrolledWindow,
};
use malus_de_common::config::{ControlCenterConfig, MenuBarConfig};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_common::menubar_apps::MenuBarApps;
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::wifi_pane::{WIFI_CARD_SQUIRCLE_RADIUS};

const RECENT_OPTIONS: [(u32, Option<&str>); 7] = [
    (0, Some("settings_menubar.recent_none")),
    (5, None),
    (10, None),
    (15, None),
    (20, None),
    (30, None),
    (50, None),
];

/// Insignias de la lista de controles.
const BADGE_SIZE: i32 = 20;
const BADGE_RADIUS: f64 = 10.0;

const ILLUSTRATION_WIDTH: i32 = 222;
const ILLUSTRATION_HEIGHT: i32 = 92;

/// La mayor opacidad de los controles del Centro de Control (casi sólidos).
const MAX_CC_OPACITY: f64 = 0.95;

/// Modos de ocultación (`auto_hide_mode`), en el orden del menú.
const AUTO_HIDE_OPTIONS: [(u8, &str); 4] = [
    (1, "settings_menubar.auto_hide_always"),
    (2, "settings_menubar.auto_hide_desktop"),
    (0, "settings_menubar.auto_hide_fullscreen"),
    (3, "settings_menubar.auto_hide_never"),
];

fn auto_hide_index(mode: u8) -> usize {
    AUTO_HIDE_OPTIONS.iter().position(|(m, _)| *m == mode).unwrap_or(2)
}

const VISIBILITY_MODE_OPTION_KEYS: [&str; 2] = [
    "settings_menubar.vis_always",
    "settings_menubar.vis_when_active",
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
    /// Glifo dibujado en lugar del icono, para las insignias de más de un color.
    drawn: Option<fn(&gtk4::cairo::Context, f64)>,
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
    },
}

fn control_specs() -> Vec<MenuBarControlSpec> {
    vec![
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_clock"),
            icon_name: "preferences-system-time-symbolic",
            top_rgb: (0.64, 0.65, 0.68),
            bot_rgb: (0.48, 0.49, 0.52),
            drawn: None,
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
            drawn: None,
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
            drawn: None,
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
            drawn: None,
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
            drawn: None,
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
            drawn: None,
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
            drawn: None,
            has_checkbox: true,
            // El modo 2 («No mostrar») ya no se ofrece: es la casilla desmarcada.
            get_checked: |c| c.focus && c.focus_mode != 2,
            set_checked: |c, v| {
                c.focus = v;
                c.focus_mode = c.focus_mode.min(1);
            },
            extra: ControlRowExtra::ModeSelector {
                option_keys: &VISIBILITY_MODE_OPTION_KEYS,
                get_mode: |c| c.focus_mode as usize,
                set_mode: |c, v| c.focus_mode = v as u8,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_screen_mirroring"),
            icon_name: "video-display-symbolic",
            top_rgb: (0.28, 0.74, 0.98),
            bot_rgb: (0.11, 0.55, 0.90),
            drawn: None,
            has_checkbox: true,
            get_checked: |c| c.screen_mirroring,
            set_checked: |c, v| c.screen_mirroring = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &VISIBILITY_MODE_OPTION_KEYS,
                get_mode: |c| c.screen_mirroring_mode as usize,
                set_mode: |c, v| c.screen_mirroring_mode = v as u8,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_display"),
            icon_name: "display-brightness-symbolic",
            top_rgb: (0.20, 0.56, 0.99),
            bot_rgb: (0.04, 0.43, 0.91),
            drawn: None,
            has_checkbox: true,
            get_checked: |c| c.display,
            set_checked: |c, v| c.display = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &VISIBILITY_MODE_OPTION_KEYS,
                get_mode: |c| c.display_mode as usize,
                set_mode: |c, v| c.display_mode = v as u8,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_sound"),
            icon_name: "audio-volume-high-symbolic",
            top_rgb: (0.98, 0.30, 0.35),
            bot_rgb: (0.86, 0.16, 0.22),
            drawn: None,
            has_checkbox: true,
            get_checked: |c| c.sound,
            set_checked: |c, v| c.sound = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &VISIBILITY_MODE_OPTION_KEYS,
                get_mode: |c| c.sound_mode as usize,
                set_mode: |c, v| c.sound_mode = v as u8,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_now_playing"),
            icon_name: "multimedia-player-symbolic",
            top_rgb: (1.0, 1.0, 1.0),
            bot_rgb: (0.94, 0.94, 0.95),
            drawn: Some(draw_now_playing),
            has_checkbox: true,
            get_checked: |c| c.now_playing,
            set_checked: |c, v| c.now_playing = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &VISIBILITY_MODE_OPTION_KEYS,
                get_mode: |c| c.now_playing_mode as usize,
                set_mode: |c, v| c.now_playing_mode = v as u8,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_fast_user_switching"),
            icon_name: "avatar-default-symbolic",
            top_rgb: (0.64, 0.65, 0.68),
            bot_rgb: (0.48, 0.49, 0.52),
            drawn: None,
            has_checkbox: true,
            get_checked: |c| c.fast_user_switching,
            set_checked: |c, v| c.fast_user_switching = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &USER_SWITCH_MODE_OPTION_KEYS,
                get_mode: |c| c.fast_user_switching_mode as usize,
                set_mode: |c, v| c.fast_user_switching_mode = v as u8,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_input_source"),
            icon_name: "input-keyboard-symbolic",
            top_rgb: (0.64, 0.65, 0.68),
            bot_rgb: (0.48, 0.49, 0.52),
            drawn: None,
            has_checkbox: true,
            get_checked: |c| c.input_source,
            set_checked: |c, v| c.input_source = v,
            extra: ControlRowExtra::None,
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_time_machine"),
            icon_name: "document-open-recent-symbolic",
            top_rgb: (1.0, 1.0, 1.0),
            bot_rgb: (0.94, 0.94, 0.95),
            drawn: Some(draw_time_machine),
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
            drawn: None,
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
            drawn: None,
            has_checkbox: true,
            get_checked: |c| c.timer,
            set_checked: |c, v| c.timer = v,
            extra: ControlRowExtra::ModeSelector {
                option_keys: &VISIBILITY_MODE_OPTION_KEYS,
                get_mode: |c| c.timer_mode as usize,
                set_mode: |c, v| c.timer_mode = v as u8,
            },
        },
        MenuBarControlSpec {
            label: t("settings_menubar.ctrl_weather"),
            icon_name: "weather-few-clouds-symbolic",
            top_rgb: (0.31, 0.71, 0.99),
            bot_rgb: (0.16, 0.53, 0.94),
            drawn: Some(draw_weather),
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
            drawn: None,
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
            drawn: None,
            has_checkbox: true,
            get_checked: |c| c.window_tiling,
            set_checked: |c, v| c.window_tiling = v,
            extra: ControlRowExtra::None,
        },
    ]
}

pub(crate) fn save_menubar_and_reload(cfg: &MenuBarConfig) {
    let _ = cfg.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadMenuBarConfig);
}

fn save_cc_opacity_and_reload(opacity: f32) {
    let mut latest = ControlCenterConfig::load();
    latest.background_opacity = opacity;
    let _ = latest.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadControlCenterConfig);
}

/// Línea entre las filas de una tarjeta.
pub(crate) fn hairline() -> GtkBox {
    GtkBox::builder().css_classes(["wifi-hairline-sep"]).build()
}

pub fn create_menubar_pane(
    parent_window: &ApplicationWindow,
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
    let syncing = Rc::new(Cell::new(false));
    let sync_hooks: Rc<RefCell<Vec<Box<dyn Fn(&MenuBarConfig)>>>> =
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

    let auto_hide_labels = AUTO_HIDE_OPTIONS.map(|(_, key)| t(key));
    let (auto_hide_row, set_auto_hide_idx) = build_dropdown_row(
        t("settings_menubar.auto_hide_label"),
        &auto_hide_labels,
        auto_hide_index(cfg.borrow().auto_hide_mode),
        {
            let cfg_c = cfg.clone();
            let sync_c = syncing.clone();
            let bg_sw_c = bg_sw.clone();
            move |idx| {
                if sync_c.get() {
                    return;
                }
                let mode = AUTO_HIDE_OPTIONS[idx].0;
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
        set_auto_hide_idx(auto_hide_index(c.auto_hide_mode));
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
    top_card.append(&hairline());
    top_card.append(&bg_row);
    top_card.append(&hairline());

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
    top_card.append(&hairline());
    top_card.append(&secondary_row);

    pane.append(&surface::section_card(&top_card, WIFI_CARD_SQUIRCLE_RADIUS));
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
    pane.append(&surface::section_card(&gallery_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // ------------------------------------------------------------------------
    // Sección: Controles de la barra de menús
    // ------------------------------------------------------------------------
    pane.append(&section_title(t("settings_menubar.section_controls")));

    // Qué son, con el dibujo pegado a la esquina de la tarjeta y botón «Agregar controles…»
    let banner = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .height_request(ILLUSTRATION_HEIGHT)
        .css_classes(["wifi-pref-row"])
        .build();
    banner.append(
        &Label::builder()
            .label(t("settings_menubar.banner_desc"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .margin_end(ILLUSTRATION_WIDTH)
            .build(),
    );
    let (add_btn_wrap, add_btn) =
        button::pill(t("settings_menubar.btn_add_controls"), surface::Pill::Soft);
    add_btn_wrap.set_halign(Align::Start);
    banner.append(&add_btn_wrap);
    let illustration = DrawingArea::builder()
        .content_width(ILLUSTRATION_WIDTH)
        .halign(Align::End)
        .can_target(false)
        .build();
    illustration.set_draw_func(|_, cr, w, h| {
        draw_control_center_illustration(cr, w as f64, h as f64);
    });
    let banner_card = surface::section_card(&banner, WIFI_CARD_SQUIRCLE_RADIUS);
    banner_card.add_overlay(&illustration);
    pane.append(&banner_card);

    // Lista principal de controles de la barra de menús
    let controls_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let specs = control_specs();
    for (idx, spec) in specs.iter().enumerate() {
        if idx > 0 {
            controls_card.append(&hairline());
        }
        build_control_row(
            &controls_card,
            spec,
            parent_window,
            &cfg,
            &syncing,
            &mut sync_hooks.borrow_mut(),
        );
    }
    pane.append(&surface::section_card(&controls_card, WIFI_CARD_SQUIRCLE_RADIUS));

    let refresh_apps = build_allowed_apps(&pane);

    // Apariencia del Centro de Control: lo que se ve el fondo por los controles.
    pane.append(&section_title(t("settings_menubar.section_cc_appearance")));
    let cc_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["wifi-pref-row", "dock-sliders-row"])
        .build();
    cc_card.append(
        &Label::builder()
            .label(t("settings_menubar.cc_bg_transparency_label"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .build(),
    );
    let opacity_scale = range::new(0.0, MAX_CC_OPACITY, 0.01);
    opacity_scale.set_hexpand(true);
    range::add_marks(&opacity_scale, &[(0.0, None), (MAX_CC_OPACITY / 2.0, None), (MAX_CC_OPACITY, None)]);
    opacity_scale.set_value(f64::from(ControlCenterConfig::load().clamped_background_opacity()));
    {
        let sync_c = syncing.clone();
        opacity_scale.connect_value_changed(move |s| {
            if !sync_c.get() {
                save_cc_opacity_and_reload(s.value() as f32);
            }
        });
    }
    cc_card.append(&opacity_scale);
    let ends = GtkBox::builder().css_classes(["dock-range-marks"]).build();
    for (key, align) in [
        ("settings_menubar.cc_bg_transparency_clear", Align::Start),
        ("settings_menubar.cc_bg_transparency_solid", Align::End),
    ] {
        ends.append(
            &Label::builder()
                .label(t(key))
                .halign(align)
                .hexpand(true)
                .css_classes(["dock-range-mark-label"])
                .build(),
        );
    }
    cc_card.append(&ends);
    pane.append(&surface::section_card(&cc_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // Pie inferior: [Restablecer el centro de control...] [?]
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .margin_top(2)
        .build();
    let (reset_wrap, reset_btn) =
        button::pill(t("settings_menubar.btn_reset_cc"), surface::Pill::Soft);
    let (help_wrap, _) = button::help(t("settings_menubar.help_tooltip"));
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

    // Abre el Centro de Control en edición, con la galería.
    add_btn.connect_clicked(|_| {
        let _ = IpcClient::send_command(IpcMessage::EditControlCenter);
    });

    // Solo la disposición: ni la apariencia ni lo que hay en la barra de menús.
    let window = parent_window.clone();
    reset_btn.connect_clicked(move |_| {
        crate::mac_dialogs::show_mac_confirm(
            &window,
            t("settings_menubar.reset_cc_title"),
            t("settings_menubar.reset_cc_body"),
            t("settings_menubar.reset_cc_confirm"),
            surface::Pill::Destructive,
            || {
                let mut cc = ControlCenterConfig::load();
                cc.widgets = ControlCenterConfig::default().widgets;
                let _ = cc.save();
                let _ = IpcClient::send_command(IpcMessage::ReloadControlCenterConfig);
            },
        );
    });

    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        sync_all(MenuBarConfig::load());
        syncing.set(true);
        opacity_scale.set_value(f64::from(ControlCenterConfig::load().clamped_background_opacity()));
        syncing.set(false);
        refresh_apps();
    });

    // La barra de menús también cambia estos ajustes (su menú contextual): seguirlos para no
    // sobrescribirlos al guardar desde aquí.
    {
        let (known, refresh) = (cfg.clone(), Rc::downgrade(&refresh));
        let changed: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(refresh) = refresh.upgrade().filter(|_| *known.borrow() != MenuBarConfig::load()) {
                refresh();
            }
        });
        follow_file(&scrolled, &MenuBarConfig::config_path(), &changed);
        // El aviso solo guarda una referencia débil.
        scrolled.connect_destroy(move |_| {
            let _ = &changed;
        });
    }

    scrolled.set_child(Some(&pane));
    (scrolled, refresh)
}

fn section_title(text: &str) -> Label {
    Label::builder().label(text).css_classes(["wifi-section-title"]).xalign(0.0).margin_top(6).build()
}

/// «Permitir en la barra de menús»: las apps que han puesto alguna vez un icono en ella. Devuelve la
/// función que relee la lista.
fn build_allowed_apps(pane: &GtkBox) -> Rc<dyn Fn()> {
    let heading = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).build();
    heading.append(&section_title(t("settings_menubar.section_allowed")));
    heading.append(
        &Label::builder()
            .label(t("settings_menubar.allowed_desc"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    pane.append(&heading);
    let list = GtkBox::builder().orientation(Orientation::Vertical).build();
    pane.append(&surface::section_card(&list, WIFI_CARD_SQUIRCLE_RADIUS));

    let shown: RefCell<Option<MenuBarApps>> = RefCell::default();
    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        let known = MenuBarApps::load();
        if shown.borrow().as_ref() == Some(&known) {
            return;
        }
        while let Some(child) = list.first_child() {
            list.remove(&child);
        }
        if known.apps.is_empty() {
            list.append(
                &Label::builder()
                    .label(t("settings_menubar.allowed_none"))
                    .css_classes(["card-section-sub", "wifi-pref-row"])
                    .xalign(0.0)
                    .build(),
            );
        }
        let mut apps: Vec<_> = known.apps.iter().collect();
        apps.sort_by_key(|(_, app)| app.name.to_lowercase());
        for (i, (id, app)) in apps.into_iter().enumerate() {
            if i > 0 {
                list.append(&hairline());
            }
            let id = id.clone();
            let (row, _) = build_switch_row(&app.name, app.allowed, move |allowed| {
                let mut apps = MenuBarApps::load();
                if let Some(app) = apps.apps.get_mut(&id) {
                    app.allowed = allowed;
                    let _ = apps.save();
                    let _ = IpcClient::send_command(IpcMessage::ReloadMenuBarConfig);
                }
            });
            row.prepend(&app_icon(&app.icon));
            list.append(&row);
        }
        shown.replace(Some(known));
    });
    refresh();
    follow_file(pane, &MenuBarApps::config_path(), &refresh);
    refresh
}

/// Icono de app de 20 px, o el genérico si no está en el tema.
pub(crate) fn app_icon(icon: &str) -> Image {
    let image = Image::builder().pixel_size(20).build();
    if icon.starts_with('/') && std::path::Path::new(icon).is_file() {
        image.set_from_file(Some(icon));
    } else {
        let known = gtk4::IconTheme::for_display(&image.display()).has_icon(icon);
        image.set_icon_name(Some(if known { icon } else { "application-x-executable" }));
    }
    image
}

/// Llama a `refresh` cuando otro proceso cambia el archivo `path`, mientras viva `owner`.
fn follow_file(owner: &impl IsA<gtk4::Widget>, path: &std::path::Path, refresh: &Rc<dyn Fn()>) {
    let file = gtk4::gio::File::for_path(path);
    let Ok(monitor) = file.monitor_file(gtk4::gio::FileMonitorFlags::NONE, gtk4::gio::Cancellable::NONE) else {
        return;
    };
    let refresh = Rc::downgrade(refresh);
    monitor.connect_changed(move |_, _, _, event| {
        use gtk4::gio::FileMonitorEvent::{ChangesDoneHint, Created};
        if let (ChangesDoneHint | Created, Some(refresh)) = (event, refresh.upgrade()) {
            refresh();
        }
    });
    let monitor = RefCell::new(Some(monitor));
    owner.connect_destroy(move |_| {
        monitor.take();
    });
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

            let auto_hide_labels = AUTO_HIDE_OPTIONS.map(|(_, key)| t(key));
            let (auto_hide_row, set_auto_hide_idx) = build_dropdown_row(
                t("settings_menubar.auto_hide_label"),
                &auto_hide_labels,
                auto_hide_index(bar.auto_hide_mode),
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
                        let mode = AUTO_HIDE_OPTIONS[idx].0;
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
                    set_auto_hide_idx(auto_hide_index(bar.auto_hide_mode));
                    bg_sw.set_active(bar.show_background);
                }));
            }
            card.append(&auto_hide_row);
            card.append(&hairline());
            card.append(&bg_row);
            container.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));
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

pub(crate) fn build_switch_row<F: Fn(bool) + 'static>(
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

pub(crate) fn build_dropdown_row<F: Fn(usize) + 'static>(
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
    let (btn, set_selected) = crate::select_row::compact(options, initial_idx, on_select);
    row.append(&btn);
    (row, set_selected)
}

fn control_badge(spec: &MenuBarControlSpec) -> gtk4::Overlay {
    let badge = match spec.drawn {
        Some(draw) => badge::drawn(BADGE_SIZE, BADGE_RADIUS, spec.top_rgb, spec.bot_rgb, draw),
        None => badge::badge(BADGE_SIZE, spec.icon_name, 12, BADGE_RADIUS, spec.top_rgb, spec.bot_rgb),
    };
    badge.set_valign(Align::Center);
    badge
}

/// Onda roja que se apaga hacia la derecha.
fn draw_now_playing(cr: &gtk4::cairo::Context, side: f64) {
    cr.set_line_width(side * 0.065);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    for (i, height) in [0.50, 0.42, 0.24, 0.13, 0.02].into_iter().enumerate() {
        let x = side * (0.31 + i as f64 * 0.105);
        cr.set_source_rgb(0.95, 0.22, 0.37);
        cr.move_to(x, side * (0.5 - height / 2.0));
        cr.line_to(x, side * (0.5 + height / 2.0));
        let _ = cr.stroke();
    }
}

/// Reloj blanco sobre un círculo verde azulado, con la flecha que va hacia atrás.
fn draw_time_machine(cr: &gtk4::cairo::Context, side: f64) {
    use std::f64::consts::{PI, TAU};
    let c = side / 2.0;
    cr.arc(c, c, side * 0.38, 0.0, TAU);
    cr.set_source_rgb(0.09, 0.71, 0.65);
    let _ = cr.fill();
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.set_line_width(side * 0.06);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    let r = side * 0.235;
    cr.arc(c, c, r, -PI * 0.95, PI * 0.80);
    let _ = cr.stroke();
    cr.move_to(c, c - r * 0.55);
    cr.line_to(c, c);
    cr.line_to(c + r * 0.42, c + r * 0.30);
    let _ = cr.stroke();
    // Punta de la flecha, a la izquierda.
    let (x, y) = (c - r, c - side * 0.02);
    cr.move_to(x - side * 0.075, y - side * 0.05);
    cr.line_to(x + side * 0.075, y - side * 0.05);
    cr.line_to(x, y + side * 0.06);
    cr.close_path();
    let _ = cr.fill();
}

/// Nube blanca con el sol asomando por detrás.
fn draw_weather(cr: &gtk4::cairo::Context, side: f64) {
    use std::f64::consts::TAU;
    let disc = |x: f64, y: f64, r: f64| {
        cr.new_sub_path();
        cr.arc(side * x, side * y, side * r, 0.0, TAU);
    };
    disc(0.66, 0.37, 0.16);
    cr.set_source_rgb(1.0, 0.80, 0.20);
    let _ = cr.fill();
    disc(0.32, 0.60, 0.135);
    disc(0.48, 0.50, 0.185);
    disc(0.66, 0.61, 0.125);
    cr.rectangle(side * 0.32, side * 0.55, side * 0.34, side * 0.185);
    cr.set_source_rgb(1.0, 1.0, 1.0);
    let _ = cr.fill();
}

fn build_control_row(
    parent_card: &GtkBox,
    spec: &MenuBarControlSpec,
    parent_window: &ApplicationWindow,
    cfg: &Rc<RefCell<MenuBarConfig>>,
    syncing: &Rc<Cell<bool>>,
    sync_hooks: &mut Vec<Box<dyn Fn(&MenuBarConfig)>>,
) {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .css_classes(["wifi-pref-row", "menubar-control-row"])
        .build();

    let initial_checked = (spec.get_checked)(&cfg.borrow());
    let mut mode_widget_for_dim: Option<Button> = None;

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

        row.append(&control_badge(spec));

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
                    button::pill(t("settings_menubar.btn_battery_options"), surface::Pill::Soft);
                let pw = parent_window.clone();
                let cc = cfg.clone();
                opt_btn.connect_clicked(move |_| {
                    crate::menubar_options::open_battery_options(&pw, &cc);
                });
                row.append(&opt_wrap);
            }
            ControlRowExtra::ModeSelector {
                option_keys,
                get_mode,
                set_mode,
            } => {
                let options: Vec<&str> = option_keys.iter().map(|k| t(k)).collect();
                let (btn, set_idx) = crate::select_row::compact(&options, get_mode(&cfg.borrow()), {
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
                btn.set_sensitive(initial_checked);
                mode_widget_for_dim = Some(btn.clone());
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

        row.append(&control_badge(spec));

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
            button::pill(t("settings_menubar.btn_clock_options"), surface::Pill::Soft);
        let pw = parent_window.clone();
        let cc = cfg.clone();
        opt_btn.connect_clicked(move |_| {
            crate::menubar_options::open_clock_options(&pw, &cc);
        });
        row.append(&opt_wrap);
    }

    parent_card.append(&row);
}

/// Barra de menús que se desvanece hacia la izquierda, con el Centro de Control debajo. Pegada a la
/// esquina de la tarjeta, que la recorta; medidas de macOS, desde el borde derecho.
fn draw_control_center_illustration(cr: &gtk4::cairo::Context, w: f64, h: f64) {
    use gtk4::cairo::{LinearGradient, Operator};
    use std::f64::consts::TAU;

    const BAR: f64 = 11.0;
    let ink = if libadwaita::StyleManager::default().is_dark() { 1.0 } else { 0.0 };
    let alpha = if ink > 0.5 { 0.17 } else { 0.13 };
    let _ = cr.save();
    // La tarjeta entera: solo se ven sus esquinas derechas.
    cr.translate(0.5 - w, 0.5);
    crate::squircle_path(cr, 2.0 * w - 1.0, h - 1.0, WIFI_CARD_SQUIRCLE_RADIUS);
    cr.translate(w - 0.5, -0.5);
    cr.clip();

    let pill = |x: f64, y: f64, pw: f64, ph: f64, radius: f64| {
        let _ = cr.save();
        cr.translate(w - x, y);
        crate::squircle_path(cr, pw, ph, radius);
        let _ = cr.restore();
    };
    let dot = |x: f64, y: f64, r: f64| {
        cr.new_sub_path();
        cr.arc(w - x, y, r, 0.0, TAU);
    };
    cr.push_group();
    let bar = LinearGradient::new(0.0, 0.0, w, 0.0);
    bar.add_color_stop_rgba(0.0, ink, ink, ink, 0.0);
    bar.add_color_stop_rgba(0.24, ink, ink, ink, alpha);
    cr.rectangle(0.0, 0.0, w, BAR);
    let _ = cr.set_source(&bar);
    let _ = cr.fill();
    cr.set_source_rgba(ink, ink, ink, alpha);
    for (x, y, tw, th, radius) in [
        (95.0, 15.0, 44.5, 21.0, 10.5),
        (48.0, 15.0, 44.5, 45.0, 11.0),
        (95.0, 62.0, 44.5, 21.0, 10.5),
        // La última asoma por el borde de abajo.
        (95.0, 86.0, 91.5, h, 9.0),
    ] {
        pill(x, y, tw, th, radius);
        let _ = cr.fill();
    }
    for (x, y) in [(84.5, 49.0), (61.0, 49.0), (37.5, 72.5), (14.0, 72.5)] {
        dot(x, y, 10.5);
        let _ = cr.fill();
    }
    // Lo de dentro se recorta y deja ver la tarjeta.
    cr.set_operator(Operator::DestOut);
    cr.set_source_rgb(0.0, 0.0, 0.0);
    for i in 0..7 {
        dot(114.0 - f64::from(i) * 11.25, BAR / 2.0, 2.7);
    }
    let _ = cr.fill();
    pill(37.5, 3.5, 32.0, 4.0, 2.0);
    let _ = cr.fill();
    for y in [25.5, 72.5] {
        dot(84.5, y, 6.3);
        let _ = cr.fill();
        for (dy, length) in [(-3.0, 13.0), (3.0, 17.0)] {
            pill(75.0, y + dy - 1.0, length, 2.0, 1.0);
            let _ = cr.fill();
        }
    }
    pill(43.0, 19.0, 15.5, 15.5, 5.0);
    let _ = cr.fill();
    for (y, length) in [(21.5, 11.0), (26.0, 14.0), (30.5, 12.0)] {
        pill(24.0, y, length, 2.0, 1.0);
        let _ = cr.fill();
    }
    let _ = cr.pop_group_to_source();
    let _ = cr.paint();
    let _ = cr.restore();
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
                "PollenDrop",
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
    fn every_hiding_mode_is_offered_once_and_found_again() {
        for mode in 0..4 {
            assert_eq!(AUTO_HIDE_OPTIONS[auto_hide_index(mode)].0, mode);
        }
    }

    #[test]
    fn a_focus_set_to_never_show_reads_as_unchecked_and_can_come_back() {
        let focus = control_specs().into_iter().find(|s| s.icon_name.contains("night")).unwrap();
        let mut cfg = MenuBarConfig { focus: true, focus_mode: 2, ..Default::default() };
        assert!(!(focus.get_checked)(&cfg));
        (focus.set_checked)(&mut cfg, true);
        assert!((focus.get_checked)(&cfg));
    }
}

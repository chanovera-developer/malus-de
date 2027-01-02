use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, Image, Label, MenuButton, Orientation, Popover, Scale, Separator,
};
use malus_de_common::config::{brightness_label, DisplaysConfig, MenuBarConfig};
use malus_de_common::battery::{charging::Status, impact};
use malus_de_common::focus::FocusConfig;
use malus_de_common::i18n::{t, tf};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use crate::services::audio::MprisService;
use crate::services::brightness::BrightnessService;
use crate::services::{battery, clock, keyboard_light};
use crate::ui::cc_art::Art;
use crate::ui::cc_glyphs::{CcGlyph, Glyph};
use crate::ui::power_profile::PowerMode;

pub struct MenuBarExtraWidgets {
    pub battery: MenuButton,
    pub focus: MenuButton,
    pub screen_mirroring: MenuButton,
    pub display: MenuButton,
    pub now_playing: MenuButton,
    pub fast_user: MenuButton,
    pub time_machine: MenuButton,
    pub kbd_brightness: MenuButton,
    pub timer: MenuButton,
    pub weather: MenuButton,
    refresh_fn: Rc<dyn Fn()>,
}

impl MenuBarExtraWidgets {
    pub fn refresh(&self, cfg: &MenuBarConfig) {
        let _ = cfg;
        (self.refresh_fn)();
    }

    pub fn append_to(&self, tray: &GtkBox) {
        tray.append(&self.timer);
        tray.append(&self.now_playing);
        tray.append(&self.focus);
        tray.append(&self.screen_mirroring);
        tray.append(&self.display);
        tray.append(&self.kbd_brightness);
        tray.append(&self.time_machine);
        tray.append(&self.weather);
        tray.append(&self.battery);
        tray.append(&self.fast_user);
    }
}

fn make_extra_menu_button(tooltip: &str, width: i32) -> (MenuButton, Popover, GtkBox) {
    let menu_btn = MenuButton::builder()
        .css_classes(["network-pill", "topbar-btn"])
        .tooltip_text(tooltip)
        .has_frame(false)
        .always_show_arrow(false)
        .build();

    let popover = Popover::builder()
        .css_classes(["control-center-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(Align::End)
        .build();
    popover.set_offset(0, 4);
    crate::ui::theme::register_popover(&popover);

    let pop_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .width_request(width)
        .spacing(8)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(8)
        .margin_end(8)
        .build();

    crate::ui::status_tray::set_tray_panel(&popover, &pop_box, crate::ui::status_tray::PANEL_PADDING);
    menu_btn.set_popover(Some(&popover));
    (menu_btn, popover, pop_box)
}

fn launch_settings_panel(panel: &str) {
    let wayland_display =
        std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-1".to_string());
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join("malus-de-settings")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("malus-de-settings"));
    let mut cmd = Command::new(exe);
    malus_de_common::config::set_cursor_environment(&mut cmd);
    let _ = cmd
        .args(["--panel", panel])
        .env("WAYLAND_DISPLAY", wayland_display)
        .env("GDK_BACKEND", "wayland")
        .env("GSK_RENDERER", "cairo")
        .spawn();
}

fn duration_text(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn battery_status(pack: &malus_de_common::battery::Battery) -> String {
    let status = match pack.status.as_str() {
        "Charging" => t("tray.battery_status_charging"),
        "Discharging" => t("tray.battery_status_discharging"),
        "Full" => t("tray.battery_status_full"),
        "Not charging" => t("tray.battery_status_not_charging"),
        _ => t("tray.battery_status_unknown"),
    };
    if pack.status == "Full" {
        return status.to_string();
    }
    let mut parts = vec![status.to_string()];
    if let Some(watts) = pack.watts.filter(|w| *w >= 0.1) {
        parts.push(format!("{watts:.1} W"));
    }
    if let Some(minutes) = pack.minutes {
        let key = if pack.charging() { "tray.battery_until_full" } else { "tray.battery_remaining" };
        parts.push(tf(key, &[("time", &duration_text(minutes))]));
    }
    parts.join(" · ")
}

fn active_focus_status_text() -> String {
    match FocusConfig::load().active_mode_now() {
        Some(mode) => tf("tray.focus_mode_on", &[("mode", mode.display_name())]),
        None => t("tray.focus_off").to_string(),
    }
}

fn resolve_user_names() -> (String, String) {
    let acct = std::env::var("USER").unwrap_or_else(|_| t("tray.fast_user_fallback").to_string());
    if let Ok(passwd) = std::fs::read_to_string("/etc/passwd") {
        for line in passwd.lines() {
            let mut parts = line.split(':');
            if parts.next() == Some(acct.as_str()) {
                let gecos = parts.nth(3).unwrap_or("").split(',').next().unwrap_or("").trim();
                if !gecos.is_empty() {
                    return (gecos.to_string(), acct);
                }
            }
        }
    }
    let mut chars = acct.chars();
    let cap = match chars.next() {
        Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
        None => acct.clone(),
    };
    (cap, acct)
}

pub fn create_menubar_extra_widgets() -> MenuBarExtraWidgets {
    // 1. Batería — mismo patrón estructural que Wi-Fi, Bluetooth y Sonido
    // (`SOUND_PANEL_PADDING`, `sound-menu-*` y `attach_tray_squircle_button`).
    let bat_btn = MenuButton::builder()
        .css_classes(["network-pill", "topbar-btn"])
        .tooltip_text(t("tray.battery_title"))
        .has_frame(false)
        .always_show_arrow(false)
        .build();

    let bat_pop = Popover::builder()
        .css_classes(["control-center-popover", "sound-menu-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(Align::End)
        .build();
    bat_pop.set_offset(0, 4);
    crate::ui::theme::register_popover(&bat_pop);

    let bat_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .width_request(308)
        .spacing(7)
        .build();

    let bat_pill = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .valign(Align::Center)
        .build();
    let bat_pct_lbl = Label::builder().css_classes(["battery-percent"]).build();
    let bat_icon = CcGlyph::plain(Glyph::Art(Art::Battery(0, false)), 1.0);
    bat_pill.append(&bat_pct_lbl);
    bat_pill.append(&bat_icon.area);
    bat_btn.set_child(Some(&bat_pill));

    let bat_sep = || {
        Separator::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["sound-menu-sep"])
            .margin_start(6)
            .margin_end(6)
            .build()
    };

    // Cabecera: «Batería» (izq) + «100%» (der) + Fuente de alimentación + Estado
    let bat_header = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .margin_start(6)
        .margin_end(6)
        .build();
    let bat_title_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .valign(Align::Center)
        .build();
    let bat_title_lbl = Label::builder()
        .label(t("tray.battery_title"))
        .css_classes(["sound-menu-title"])
        .xalign(0.0)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    let bat_level = Label::builder()
        .css_classes(["battery-menu-pct"])
        .xalign(1.0)
        .valign(Align::Center)
        .build();
    bat_title_row.append(&bat_title_lbl);
    bat_title_row.append(&bat_level);
    bat_header.append(&bat_title_row);

    // Sin `wrap(true)` para evitar la altura fantasma de GtkOverlay/GtkLabel en popovers.
    let bat_source = Label::builder()
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .margin_top(3)
        .css_classes(["battery-menu-meta"])
        .build();
    let bat_status = Label::builder()
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["battery-menu-meta"])
        .build();
    let charge_plan = Label::builder()
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["battery-menu-meta"])
        .build();
    let finish = Button::builder()
        .css_classes(["sound-menu-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .build();
    finish.set_child(Some(
        &Label::builder()
            .label(t("tray.charge_now"))
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .build(),
    ));
    crate::ui::system_menu::attach_tray_squircle_button(&finish, false, false, 4, 6);
    finish.connect_clicked(|_| battery::charge_now());
    bat_header.append(&bat_source);
    bat_header.append(&bat_status);
    bat_header.append(&charge_plan);
    bat_box.append(&bat_header);
    bat_box.append(&finish);

    // Modo de energía: encabezado + fila compacta «Ahorrar batería» estilo macOS Tahoe
    let modes = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).build();
    modes.append(&bat_sep());
    modes.append(
        &Label::builder()
            .label(t("control_center.panel_power_mode"))
            .css_classes(["sound-menu-section"])
            .xalign(0.0)
            .margin_start(6)
            .margin_end(6)
            .build(),
    );

    // El glifo interno se expande para centrarse; el círculo NO debe expandirse.
    let low_power_circle = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .width_request(24)
        .height_request(24)
        .hexpand(false)
        .vexpand(false)
        .halign(Align::Start)
        .valign(Align::Center)
        .css_classes(["sound-menu-device-circle"])
        .build();
    let low_power_glyph = CcGlyph::plain(Glyph::Art(Art::Battery(28, false)), 0.64);
    low_power_glyph.area.set_halign(Align::Center);
    low_power_glyph.area.set_valign(Align::Center);
    low_power_glyph.area.set_hexpand(true);
    low_power_glyph.area.set_vexpand(true);
    low_power_circle.append(&low_power_glyph.area);

    let low_power_lbl = Label::builder()
        .label(t("tray.battery_low_power"))
        .xalign(0.0)
        .halign(Align::Start)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["sound-menu-device-name"])
        .build();
    let low_power_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .hexpand(true)
        .halign(Align::Fill)
        .valign(Align::Center)
        .build();
    low_power_row.append(&low_power_circle);
    low_power_row.append(&low_power_lbl);

    let low_power_btn = Button::builder()
        .css_classes(["sound-menu-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .build();
    low_power_btn.set_child(Some(&low_power_row));
    crate::ui::system_menu::attach_tray_squircle_button(&low_power_btn, false, false, 4, 6);

    let sync_low_power_visual: Rc<dyn Fn()> = {
        let circle = low_power_circle.clone();
        Rc::new(move || {
            let active = super::cc_controls::power_mode() == PowerMode::PowerSaver;
            if active {
                circle.add_css_class("battery-low-power-active");
            } else {
                circle.remove_css_class("battery-low-power-active");
            }
        })
    };
    {
        let sync = sync_low_power_visual.clone();
        low_power_btn.connect_clicked(move |_| {
            let next = if super::cc_controls::power_mode() == PowerMode::PowerSaver {
                PowerMode::Balanced
            } else {
                PowerMode::PowerSaver
            };
            super::cc_controls::set_power_mode(next);
            sync();
        });
    }
    {
        let sync = sync_low_power_visual.clone();
        super::cc_controls::watch(
            malus_de_common::config::ControlWidgetKind::PowerProfile,
            move || {
                sync();
                true
            },
        );
    }
    modes.append(&low_power_btn);

    let modes_shown = modes.clone();
    let sync_on_show = sync_low_power_visual.clone();
    bat_pop.connect_show(move |_| {
        super::cc_controls::sync_power_mode();
        let always = MenuBarConfig::load().battery_energy_mode == 0;
        modes_shown.set_visible(always || super::cc_controls::power_mode() != PowerMode::Balanced);
        sync_on_show();
    });
    bat_box.append(&modes);

    // Apps que usan mucha energía (o aviso «No hay apps que usen mucha energía»)
    bat_box.append(&bat_sep());
    let apps_section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .margin_start(6)
        .margin_end(6)
        .build();
    let apps_empty_lbl = Label::builder()
        .label(t("tray.battery_apps_none"))
        .css_classes(["battery-menu-meta"])
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    let apps_heading = Label::builder()
        .label(t("tray.battery_apps_significant"))
        .css_classes(["sound-menu-section"])
        .xalign(0.0)
        .build();
    let app_rows: Vec<_> = (0..3)
        .map(|_| {
            let line = GtkBox::new(Orientation::Horizontal, 8);
            let name = Label::builder()
                .css_classes(["sound-menu-device-name"])
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .max_width_chars(24)
                .build();
            let value = Label::builder()
                .css_classes(["battery-menu-meta"])
                .xalign(1.0)
                .build();
            line.append(&name);
            line.append(&value);
            (line, name, value)
        })
        .collect();
    apps_section.append(&apps_empty_lbl);
    apps_section.append(&apps_heading);
    for (line, _, _) in &app_rows {
        apps_section.append(line);
    }
    bat_box.append(&apps_section);

    let refresh_battery: Rc<dyn Fn()> = {
        let button = bat_btn.clone();
        Rc::new(move || {
            let reading = battery::latest();
            let Some(pack) = reading.battery else {
                button.set_visible(false);
                return;
            };
            let cfg = MenuBarConfig::load();
            let pct = format!("{}%", pack.level);
            let status = battery_status(&pack);
            let source_line = t(if pack.plugged {
                "tray.battery_source_label_ac"
            } else {
                "tray.battery_source_label_pack"
            });
            let source_short = t(if pack.plugged {
                "tray.battery_source_ac"
            } else {
                "tray.battery_source_pack"
            });
            bat_icon.set(Glyph::Art(Art::Battery(pack.level, pack.charging())));
            if pack.level <= 20 && !pack.plugged {
                bat_icon.area.add_css_class("battery-low");
            } else {
                bat_icon.area.remove_css_class("battery-low");
            }
            bat_pct_lbl.set_label(&pct);
            bat_pct_lbl.set_visible(cfg.battery_show_percentage);
            bat_level.set_label(&pct);
            bat_source.set_label(source_line);
            bat_status.set_label(&status);
            charge_plan.set_visible(pack.plugged && matches!(reading.charge,
                Status::Holding(_) | Status::Override | Status::Failed | Status::Unavailable));
            charge_plan.set_label(&reading.charge.text());
            finish.set_visible(matches!(reading.charge, Status::Holding(_)));

            let has_apps = !reading.apps.is_empty();
            apps_empty_lbl.set_visible(!has_apps);
            apps_heading.set_visible(has_apps);
            for (index, (line, name, value)) in app_rows.iter().enumerate() {
                line.set_visible(index < reading.apps.len());
                if let Some((app, amount)) = reading.apps.get(index) {
                    name.set_label(app);
                    value.set_label(&impact::format_energy(*amount));
                }
            }

            let description = format!("{} {pct} · {source_short} · {status}", t("tray.battery_title"));
            button.set_tooltip_text(Some(&description));
            button.update_property(&[gtk4::accessible::Property::Label(&description)]);
            button.set_visible(cfg.battery);
        })
    };
    super::bar_registry::register(super::bar_registry::Hook::Battery, refresh_battery.clone());

    let bat_settings_btn = Button::builder()
        .css_classes(["sound-menu-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .build();
    bat_settings_btn.set_child(Some(
        &Label::builder()
            .label(t("tray.battery_settings"))
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .build(),
    ));
    crate::ui::system_menu::attach_tray_squircle_button(&bat_settings_btn, false, false, 4, 6);
    let bp_c = bat_pop.clone();
    bat_settings_btn.connect_clicked(move |_| {
        bp_c.popdown();
        launch_settings_panel("battery");
    });
    bat_box.append(&bat_sep());
    bat_box.append(&bat_settings_btn);

    crate::ui::status_tray::set_tray_panel(
        &bat_pop,
        &bat_box,
        crate::ui::status_tray::SOUND_PANEL_PADDING,
    );
    bat_btn.set_popover(Some(&bat_pop));

    // 2. Enfoque (selector dinámico de perfiles: No molestar, Menos interrupciones y personalizados)
    let (focus_btn, focus_pop, focus_box) = make_extra_menu_button(t("tray.focus_title"), 240);
    let focus_icon = Image::from_icon_name("weather-clear-night-symbolic");
    focus_btn.set_child(Some(&focus_icon));
    let focus_status_lbl = Label::builder()
        .label(t("tray.focus_off"))
        .css_classes(["cc-tile-title"])
        .xalign(0.0)
        .build();
    let focus_modes_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .build();
    let focus_settings_btn = Button::builder()
        .label(t("tray.focus_settings"))
        .css_classes(["popover-menu-item"])
        .has_frame(false)
        .build();
    {
        let fp_s = focus_pop.clone();
        focus_settings_btn.connect_clicked(move |_| {
            fp_s.popdown();
            launch_settings_panel("focus");
        });
    }
    focus_box.append(&focus_status_lbl);
    focus_box.append(&Separator::new(Orientation::Horizontal));
    focus_box.append(&focus_modes_box);
    focus_box.append(&Separator::new(Orientation::Horizontal));
    focus_box.append(&focus_settings_btn);

    // 3. Duplicar pantalla / Pantallas
    let (mirror_btn, mirror_pop, mirror_box) = make_extra_menu_button(t("tray.mirror_title"), 240);
    mirror_btn.set_child(Some(&Image::from_icon_name("video-display-symbolic")));
    let mirror_info = Label::builder()
        .label(t("tray.mirror_connected"))
        .css_classes(["cc-tile-subtitle"])
        .wrap(true)
        .xalign(0.0)
        .build();
    let mirror_open_btn = Button::builder()
        .label(t("tray.display_settings"))
        .css_classes(["popover-menu-item"])
        .has_frame(false)
        .build();
    let mp_c = mirror_pop;
    mirror_open_btn.connect_clicked(move |_| {
        mp_c.popdown();
        launch_settings_panel("displays");
    });
    mirror_box.append(
        &Label::builder()
            .label(t("tray.mirror_title"))
            .css_classes(["cc-tile-title"])
            .xalign(0.0)
            .build(),
    );
    mirror_box.append(&mirror_info);
    mirror_box.append(&Separator::new(Orientation::Horizontal));
    mirror_box.append(&mirror_open_btn);

    // 4. Pantalla (Brillo)
    let (disp_btn, disp_pop, disp_box) =
        make_extra_menu_button(t("tray.display_brightness_tooltip"), 250);
    disp_btn.set_child(Some(&Image::from_icon_name("display-brightness-symbolic")));
    let disp_pct_lbl = Label::builder().label("80%").css_classes(["cc-tile-subtitle"]).build();
    let disp_hdr = GtkBox::builder().orientation(Orientation::Horizontal).spacing(8).build();
    disp_hdr.append(
        &Label::builder()
            .label(t("tray.display_title"))
            .css_classes(["cc-tile-title"])
            .hexpand(true)
            .xalign(0.0)
            .build(),
    );
    disp_hdr.append(&disp_pct_lbl);
    let displays = DisplaysConfig::load();
    let disp_scale = Scale::with_range(Orientation::Horizontal, displays.brightness_min_pct(), 100.0, 1.0);
    malus_de_ui::range::style(&disp_scale);
    crate::ui::control_center::disable_scale_scroll(&disp_scale);
    disp_scale.set_draw_value(false);
    disp_scale.set_value(displays.current_brightness_pct());
    let disp_lock = Rc::new(Cell::new(false));
    {
        let dl = disp_lock.clone();
        let dpl = disp_pct_lbl.clone();
        disp_scale.connect_value_changed(move |sc| {
            if dl.get() {
                return;
            }
            let v = sc.value();
            dpl.set_label(&brightness_label(v));
            BrightnessService::set_brightness(v);
        });
    }
    let disp_open_btn = Button::builder()
        .label(t("tray.display_settings"))
        .css_classes(["popover-menu-item"])
        .has_frame(false)
        .build();
    let dp_c = disp_pop.clone();
    disp_open_btn.connect_clicked(move |_| {
        dp_c.popdown();
        launch_settings_panel("displays");
    });
    disp_box.append(&disp_hdr);
    disp_box.append(&disp_scale);
    disp_box.append(&Separator::new(Orientation::Horizontal));
    disp_box.append(&disp_open_btn);
    {
        let dl = disp_lock;
        let ds = disp_scale;
        let dpl = disp_pct_lbl;
        disp_pop.connect_show(move |_| {
            let displays = DisplaysConfig::load();
            let b = displays.current_brightness_pct();
            dl.set(true);
            ds.set_range(displays.brightness_min_pct(), 100.0);
            ds.set_value(b);
            dpl.set_label(&brightness_label(b));
            dl.set(false);
        });
    }

    // 5. Ahora suena (MPRIS)
    let (np_btn, _np_pop, np_box) = make_extra_menu_button(t("tray.now_playing_title"), 250);
    np_btn.set_child(Some(&Image::from_icon_name("multimedia-player-symbolic")));
    let np_title = Label::builder()
        .label(t("tray.now_playing_idle"))
        .css_classes(["cc-tile-title"])
        .xalign(0.0)
        .wrap(true)
        .build();
    let np_artist = Label::builder().label("").css_classes(["cc-tile-subtitle"]).xalign(0.0).wrap(true).build();
    let np_ctrl_row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(6).halign(Align::Center).build();
    let np_prev = Button::builder()
        .icon_name("media-skip-backward-symbolic")
        .tooltip_text(t("control_center.prev_track"))
        .has_frame(false)
        .css_classes(["topbar-btn"])
        .build();
    let np_play = Button::builder()
        .icon_name("media-playback-start-symbolic")
        .tooltip_text(t("control_center.play_pause"))
        .has_frame(false)
        .css_classes(["topbar-btn"])
        .build();
    let np_next = Button::builder()
        .icon_name("media-skip-forward-symbolic")
        .tooltip_text(t("control_center.next_track"))
        .has_frame(false)
        .css_classes(["topbar-btn"])
        .build();
    let np_bus: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    {
        let b = np_bus.clone();
        np_prev.connect_clicked(move |_| {
            if let Some(bus) = b.borrow().clone() {
                glib::MainContext::default().spawn_local(async move { MprisService::previous(&bus).await; });
            }
        });
    }
    {
        let b = np_bus.clone();
        np_play.connect_clicked(move |_| {
            if let Some(bus) = b.borrow().clone() {
                glib::MainContext::default().spawn_local(async move { MprisService::play_pause(&bus).await; });
            }
        });
    }
    {
        let b = np_bus.clone();
        np_next.connect_clicked(move |_| {
            if let Some(bus) = b.borrow().clone() {
                glib::MainContext::default().spawn_local(async move { MprisService::next(&bus).await; });
            }
        });
    }
    np_ctrl_row.append(&np_prev);
    np_ctrl_row.append(&np_play);
    np_ctrl_row.append(&np_next);
    np_box.append(&np_title);
    np_box.append(&np_artist);
    np_box.append(&np_ctrl_row);

    // 6. Cambio rápido de usuario
    let (user_btn, user_pop, user_box) = make_extra_menu_button(t("tray.fast_user_tooltip"), 230);
    let user_row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(5).valign(Align::Center).build();
    user_row.append(&Image::from_icon_name("avatar-default-symbolic"));
    let user_lbl = Label::builder().css_classes(["cc-tile-subtitle"]).build();
    user_row.append(&user_lbl);
    user_btn.set_child(Some(&user_row));
    let (full_name, acct_name) = resolve_user_names();
    let lock_btn = Button::builder()
        .label(t("tray.lock_screen"))
        .css_classes(["popover-menu-item"])
        .has_frame(false)
        .build();
    let up_c = user_pop;
    lock_btn.connect_clicked(move |_| {
        up_c.popdown();
        let _ = Command::new("malus-de-session-lock").spawn();
    });
    user_box.append(&Label::builder().label(&full_name).css_classes(["cc-tile-title"]).xalign(0.0).build());
    user_box.append(
        &Label::builder()
            .label(&tf("tray.fast_user_account", &[("account", &acct_name)]))
            .css_classes(["cc-tile-subtitle"])
            .xalign(0.0)
            .build(),
    );
    user_box.append(&Separator::new(Orientation::Horizontal));
    user_box.append(&lock_btn);

    // 7. Time Machine
    let (tm_btn, tm_pop, tm_box) = make_extra_menu_button(t("tray.time_machine_title"), 230);
    tm_btn.set_child(Some(&Image::from_icon_name("document-open-recent-symbolic")));
    let tm_open_btn = Button::builder()
        .label(t("tray.time_machine_open"))
        .css_classes(["popover-menu-item"])
        .has_frame(false)
        .build();
    let tmp_c = tm_pop;
    tm_open_btn.connect_clicked(move |_| {
        tmp_c.popdown();
        launch_settings_panel("general-timemachine");
    });
    tm_box.append(
        &Label::builder()
            .label(t("tray.time_machine_title"))
            .css_classes(["cc-tile-title"])
            .xalign(0.0)
            .build(),
    );
    tm_box.append(
        &Label::builder()
            .label(t("tray.time_machine_subtitle"))
            .css_classes(["cc-tile-subtitle"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    tm_box.append(&Separator::new(Orientation::Horizontal));
    tm_box.append(&tm_open_btn);

    // 8. Brillo del teclado
    let (kbd_btn, _kbd_pop, kbd_box) = make_extra_menu_button(t("tray.kbd_brightness_title"), 240);
    kbd_btn.set_child(Some(&Image::from_icon_name("keyboard-brightness-symbolic")));
    kbd_box.append(
        &Label::builder()
            .label(t("tray.kbd_brightness_title"))
            .css_classes(["cc-tile-title"])
            .xalign(0.0)
            .build(),
    );
    if keyboard_light::device().is_some() {
        let ks = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
        malus_de_ui::range::style(&ks);
        crate::ui::control_center::disable_scale_scroll(&ks);
        ks.set_draw_value(false);
        ks.set_value(keyboard_light::level());
        ks.connect_value_changed(|sc| keyboard_light::set_level(sc.value()));
        kbd_box.append(&ks);
    } else {
        kbd_box.append(
            &Label::builder()
                .label(t("tray.kbd_brightness_missing"))
                .css_classes(["cc-tile-subtitle"])
                .wrap(true)
                .xalign(0.0)
                .build(),
        );
    }

    // 9. Temporizador
    let (timer_btn, _timer_pop, timer_box) = make_extra_menu_button(t("tray.timer_title"), 230);
    let timer_pill = GtkBox::builder().orientation(Orientation::Horizontal).spacing(4).valign(Align::Center).build();
    timer_pill.append(&Image::from_icon_name("alarm-symbolic"));
    let timer_lbl = Label::builder().css_classes(["cc-tile-subtitle"]).visible(false).build();
    timer_pill.append(&timer_lbl);
    timer_btn.set_child(Some(&timer_pill));

    let timer_status = Label::builder()
        .label(t("tray.timer_idle"))
        .css_classes(["cc-tile-title"])
        .xalign(0.0)
        .build();
    timer_box.append(&timer_status);
    let preset_row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(6).homogeneous(true).build();
    for mins in [1u64, 5, 10, 15] {
        let pb = Button::builder().label(format!("{mins}m")).css_classes(["cc-pill-btn"]).has_frame(false).build();
        pb.connect_clicked(move |_| clock::start_timer(mins * 60));
        preset_row.append(&pb);
    }
    let stop_btn = Button::builder()
        .label(t("tray.timer_stop"))
        .css_classes(["popover-menu-item"])
        .has_frame(false)
        .build();
    stop_btn.connect_clicked(|_| clock::stop_timer());
    {
        let (button, label, status) = (timer_btn.downgrade(), timer_lbl, timer_status);
        clock::on_change(move || {
            let Some(button) = button.upgrade() else {
                return false;
            };
            let left = clock::timer_left().map(clock::format_secs);
            label.set_visible(left.is_some());
            label.set_label(left.as_deref().unwrap_or_default());
            status.set_label(&match &left {
                Some(time) => tf("tray.timer_remaining", &[("time", time)]),
                None => t("tray.timer_idle").to_string(),
            });
            // Puede estar elegido que solo se vea mientras corre.
            let cfg = MenuBarConfig::load();
            button.set_visible(cfg.timer && (cfg.timer_mode == 0 || left.is_some()));
            true
        });
    }
    timer_box.append(&preset_row);
    timer_box.append(&stop_btn);

    // 10. Clima
    let (weather_btn, _w_pop, w_box) = make_extra_menu_button(t("tray.weather_title"), 220);
    weather_btn.set_child(Some(&Image::from_icon_name("weather-few-clouds-symbolic")));
    w_box.append(
        &Label::builder()
            .label(t("tray.weather_title"))
            .css_classes(["cc-tile-title"])
            .xalign(0.0)
            .build(),
    );
    w_box.append(
        &Label::builder()
            .label(t("tray.weather_subtitle"))
            .css_classes(["cc-tile-subtitle"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );

    let np_active = Rc::new(Cell::new(false));

    let refresh_fn: Rc<dyn Fn()> = {
        let focus_btn_c = focus_btn.clone();
        let focus_ico_c = focus_icon.clone();
        let focus_stat_c = focus_status_lbl.clone();
        let mirror_btn_c = mirror_btn.clone();
        let mirror_info_c = mirror_info.clone();
        let disp_btn_c = disp_btn.clone();
        let np_btn_c = np_btn.clone();
        let np_act_c = np_active.clone();
        let np_t_c = np_title.clone();
        let np_a_c = np_artist.clone();
        let np_p_c = np_play.clone();
        let np_bus_c = np_bus;
        let user_btn_c = user_btn.clone();
        let user_lbl_c = user_lbl.clone();
        let full_c = full_name;
        let acct_c = acct_name;
        let tm_btn_c = tm_btn.clone();
        let kbd_btn_c = kbd_btn.clone();
        let timer_btn_c = timer_btn.clone();
        let weather_btn_c = weather_btn.clone();

        Rc::new(move || {
            let cfg = MenuBarConfig::load();
            refresh_battery();

            let focus_cfg = FocusConfig::load();
            let active_mode = focus_cfg.active_mode_now();
            let focused = active_mode.is_some();
            focus_ico_c.set_icon_name(Some(
                active_mode
                    .map(|m| m.icon.as_str())
                    .unwrap_or("weather-clear-night-symbolic"),
            ));
            focus_stat_c.set_label(&active_focus_status_text());
            focus_btn_c.set_visible(cfg.focus && (cfg.focus_mode == 0 || (cfg.focus_mode == 1 && focused)));

            let dcfg = DisplaysConfig::load();
            let outs = dcfg.outputs.len().max(1);
            let mirror_txt = if outs == 1 {
                t("tray.mirror_configured_one").to_string()
            } else {
                tf("tray.mirror_configured_many", &[("count", &outs.to_string())])
            };
            mirror_info_c.set_label(&mirror_txt);
            mirror_btn_c.set_visible(cfg.screen_mirroring && (cfg.screen_mirroring_mode == 0 || outs > 1));
            disp_btn_c.set_visible(cfg.display && (cfg.display_mode == 0 || dcfg.current_brightness_pct() < 99.5));

            np_btn_c.set_visible(cfg.now_playing && (cfg.now_playing_mode == 0 || np_act_c.get()));

            user_btn_c.set_visible(cfg.fast_user_switching);
            match cfg.fast_user_switching_mode {
                0 => {
                    user_lbl_c.set_label(&full_c);
                    user_lbl_c.set_visible(true);
                }
                1 => {
                    user_lbl_c.set_label(&acct_c);
                    user_lbl_c.set_visible(true);
                }
                _ => user_lbl_c.set_visible(false),
            }

            tm_btn_c.set_visible(cfg.time_machine);
            kbd_btn_c.set_visible(cfg.keyboard_brightness);
            timer_btn_c.set_visible(cfg.timer && (cfg.timer_mode == 0 || clock::timer_left().is_some()));
            weather_btn_c.set_visible(cfg.weather);

            if cfg.now_playing {
                let np_b = np_btn_c.clone();
                let np_a = np_act_c.clone();
                let npt = np_t_c.clone();
                let npa = np_a_c.clone();
                let npp = np_p_c.clone();
                let npbus = np_bus_c.clone();
                let np_mode = cfg.now_playing_mode;
                glib::MainContext::default().spawn_local(async move {
                    let media = MprisService::get_current_media().await;
                    if let Some(m) = media {
                        np_a.set(true);
                        npt.set_label(&m.title);
                        npa.set_label(&m.artist);
                        npp.set_icon_name(if m.is_playing {
                            "media-playback-pause-symbolic"
                        } else {
                            "media-playback-start-symbolic"
                        });
                        *npbus.borrow_mut() = Some(m.player_bus);
                    } else {
                        np_a.set(false);
                        npt.set_label(t("tray.now_playing_idle"));
                        npa.set_label("");
                        npp.set_icon_name("media-playback-start-symbolic");
                        *npbus.borrow_mut() = None;
                    }
                    np_b.set_visible(np_mode == 0 || np_a.get());
                });
            }
        })
    };

    {
        let rf = refresh_fn.clone();
        let fp = focus_pop.clone();
        let mb = focus_modes_box;
        focus_pop.connect_show(move |_| {
            while let Some(child) = mb.first_child() {
                mb.remove(&child);
            }
            let focus_cfg = FocusConfig::load();
            let active_id = focus_cfg.active_mode_now().map(|m| m.id.clone());
            for mode in focus_cfg.modes {
                let is_active = active_id.as_deref() == Some(mode.id.as_str());
                let display_name = mode.display_name();
                let label = if is_active {
                    format!("✓ {}", display_name)
                } else {
                    display_name.to_string()
                };
                let item_btn = Button::builder()
                    .label(&label)
                    .css_classes(["popover-menu-item"])
                    .has_frame(false)
                    .build();
                let mode_id = mode.id.clone();
                let fp_c = fp.clone();
                let rf_c = rf.clone();
                item_btn.connect_clicked(move |_| {
                    crate::services::focus::turn((!is_active).then_some(&mode_id), None);
                    fp_c.popdown();
                    rf_c();
                });
                mb.append(&item_btn);
            }
        });
    }

    refresh_fn();
    {
        let rf = refresh_fn.clone();
        // Se para cuando su barra desaparece (las de las pantallas secundarias se quitan).
        let bat_weak = bat_btn.downgrade();
        let was_rooted = std::cell::Cell::new(false);
        glib::timeout_add_local(std::time::Duration::from_secs(15), move || {
            let rooted = bat_weak.upgrade().is_some_and(|b| b.root().is_some());
            if rooted {
                was_rooted.set(true);
            } else if was_rooted.get() {
                return glib::ControlFlow::Break;
            }
            rf();
            glib::ControlFlow::Continue
        });
    }

    MenuBarExtraWidgets {
        battery: bat_btn,
        focus: focus_btn,
        screen_mirroring: mirror_btn,
        display: disp_btn,
        now_playing: np_btn,
        fast_user: user_btn,
        time_machine: tm_btn,
        kbd_brightness: kbd_btn,
        timer: timer_btn,
        weather: weather_btn,
        refresh_fn,
    }
}


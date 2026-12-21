use malus_de_ui::{button, surface};
use gtk4::prelude::*;
use gtk4::{
    Adjustment, Align, ApplicationWindow, Box as GtkBox, CheckButton, Image, Label, MenuButton,
    Orientation, Popover, PolicyType, Scale, ScrolledWindow,
};
use malus_de_common::apps::index_applications;
use malus_de_common::config::{
    get_default_web_browser_desktop, set_default_web_browser_desktop,
    titlebar_double_click_gtk_action, AppSwitcherStyle, DesktopDockConfig, DesktopIconsConfig,
    DockConfig, DockDisplayLayout, DockPosition, HotCornerAction, InputConfig,
};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use crate::general_pane::make_pending_badge;
use crate::wifi_pane::{make_help_circle_button, make_popover_action_row, WIFI_CARD_SQUIRCLE_RADIUS};

const POSITION_OPTION_KEYS: [&str; 3] = [
    "settings_dock.pos_bottom",
    "settings_dock.pos_left",
    "settings_dock.pos_right",
];
const MINIMIZE_OPTION_KEYS: [&str; 2] = [
    "settings_dock.minimize_genie",
    "settings_dock.minimize_scale",
];
const DBLCLICK_OPTION_KEYS: [&str; 3] = [
    "settings_dock.dblclick_zoom",
    "settings_dock.dblclick_minimize",
    "settings_dock.dblclick_none",
];
const CLICK_WALLPAPER_OPTION_KEYS: [&str; 2] = [
    "settings_dock.click_wp_always",
    "settings_dock.click_wp_stage",
];
const APP_WINDOWS_OPTION_KEYS: [&str; 2] = [
    "settings_dock.app_win_all",
    "settings_dock.app_win_one",
];
const DIM_WIDGETS_OPTION_KEYS: [&str; 3] = [
    "settings_dock.dim_auto",
    "settings_dock.dim_always",
    "settings_dock.dim_never",
];
const PREFER_TABS_OPTION_KEYS: [&str; 3] = [
    "settings_dock.tabs_never",
    "settings_dock.tabs_always_docs",
    "settings_dock.tabs_fullscreen",
];
const SWITCHER_OPTION_KEYS: [&str; 2] = [
    "settings_dock.switcher_deck",
    "settings_dock.switcher_classic",
];

const HOT_CORNER_LABELS: [(HotCornerAction, &str); 5] = [
    (HotCornerAction::None, "settings_dock.hc_none"),
    (HotCornerAction::MissionControl, "settings_dock.hc_mission_control"),
    (HotCornerAction::NotificationCenter, "settings_dock.hc_notif_center"),
    (HotCornerAction::ShowDesktop, "settings_dock.hc_desktop"),
    (HotCornerAction::LockScreen, "settings_dock.hc_lock_screen"),
];

fn localized_options(keys: &[&str]) -> Vec<&'static str> {
    keys.iter().map(|k| t(k)).collect()
}

fn save_dock_and_reload(cfg: &DockConfig) {
    let _ = cfg.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadDockConfig);
}

fn save_desktop_dock_and_reload(cfg: &DesktopDockConfig) {
    let _ = cfg.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadDesktopDockConfig);
}

fn discover_installed_browsers() -> Vec<(String, String, String)> {
    let mut seen = HashSet::new();
    let mut browsers = Vec::new();
    for app in index_applications() {
        let desktop_id = app
            .desktop_file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        if desktop_id.is_empty() {
            continue;
        }
        let cats = app.categories.to_lowercase();
        let id_low = desktop_id.to_lowercase();
        if cats.contains("webbrowser")
            || id_low.contains("firefox")
            || id_low.contains("chrome")
            || id_low.contains("chromium")
            || id_low.contains("brave")
            || id_low.contains("epiphany")
            || id_low.contains("zen")
            || id_low.contains("edge")
            || id_low.contains("opera")
            || id_low.contains("vivaldi")
        {
            if seen.insert(desktop_id.clone()) {
                browsers.push((app.name, desktop_id, app.icon));
            }
        }
    }
    if browsers.is_empty() {
        browsers.push((
            "Firefox".to_string(),
            "firefox.desktop".to_string(),
            "firefox".to_string(),
        ));
    }
    browsers.sort_by(|a, b| a.0.cmp(&b.0));
    browsers
}

pub fn create_dock_pane(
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

    let dock_cfg = Rc::new(RefCell::new(DockConfig::load_or_create_default()));
    let dd_cfg = Rc::new(RefCell::new(DesktopDockConfig::load()));
    let syncing = Rc::new(Cell::new(false));
    let dock_hooks: Rc<RefCell<Vec<Box<dyn Fn(&DockConfig)>>>> =
        Rc::new(RefCell::new(Vec::new()));
    let dd_hooks: Rc<RefCell<Vec<Box<dyn Fn(&DesktopDockConfig)>>>> =
        Rc::new(RefCell::new(Vec::new()));

    // ========================================================================
    // Sección 1: Dock
    // ========================================================================
    pane.append(
        &Label::builder()
            .label(t("settings_dock.section_dock"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .build(),
    );

    let dock_card1 = GtkBox::builder().orientation(Orientation::Vertical).build();

    // Fila triple de deslizadores: Tamaño | Ampliación | Transparencia del fondo
    let sliders_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(36)
        .homogeneous(true)
        .css_classes(["wifi-pref-row", "dock-sliders-row"])
        .build();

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

    // Izquierda: Tamaño
    let initial_size = dock_cfg.borrow().icon_size.clamp(36, 96);
    let size_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["dock-range-col"])
        .build();
    let (size_header, size_val_lbl) =
        make_range_header(t("settings_dock.size_label"), &format!("{initial_size} px"));
    size_col.append(&size_header);
    let size_adj = Adjustment::new(initial_size as f64, 36.0, 96.0, 2.0, 4.0, 0.0);
    let size_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&size_adj)
        .draw_value(false)
        .css_classes(["bat-limit-slider", "dock-range-slider"])
        .hexpand(true)
        .build();
    malus_de_ui::range::style(&size_slider);
    size_slider.add_mark(36.0, gtk4::PositionType::Bottom, None);
    size_slider.add_mark(66.0, gtk4::PositionType::Bottom, None);
    size_slider.add_mark(96.0, gtk4::PositionType::Bottom, None);
    {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        let lbl = size_val_lbl.clone();
        size_slider.connect_value_changed(move |s| {
            let val = s.value().round().clamp(36.0, 96.0) as u32;
            lbl.set_label(&format!("{val} px"));
            if sc.get() {
                return;
            }
            let mut b = dc.borrow_mut();
            let extra = b.magnification_max_size.saturating_sub(b.icon_size);
            b.icon_size = val;
            if b.magnification_enabled {
                b.magnification_max_size = (val + extra.max(8)).clamp(val, 128);
            }
            save_dock_and_reload(&b);
        });
    }
    {
        let sld = size_slider.clone();
        let lbl = size_val_lbl.clone();
        dock_hooks.borrow_mut().push(Box::new(move |c| {
            let val = c.icon_size.clamp(36, 96);
            lbl.set_label(&format!("{val} px"));
            sld.set_value(val as f64);
        }));
    }
    size_col.append(&size_slider);
    size_col.append(&make_range_marks(
        t("settings_dock.size_small"),
        t("settings_dock.size_large"),
    ));

    // Centro: Ampliación
    let initial_mag_extra = if dock_cfg.borrow().magnification_enabled {
        dock_cfg
            .borrow()
            .magnification_max_size
            .saturating_sub(dock_cfg.borrow().icon_size)
            .clamp(4, 48)
    } else {
        0
    };
    let format_mag_value = |extra: u32| -> String {
        if extra == 0 {
            t("settings_dock.mag_off").to_string()
        } else {
            format!("+{extra} px")
        }
    };
    let mag_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["dock-range-col"])
        .build();
    let (mag_header, mag_val_lbl) = make_range_header(
        t("settings_dock.magnification_label"),
        &format_mag_value(initial_mag_extra),
    );
    mag_col.append(&mag_header);
    let mag_adj = Adjustment::new(initial_mag_extra as f64, 0.0, 48.0, 2.0, 4.0, 0.0);
    let mag_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&mag_adj)
        .draw_value(false)
        .css_classes(["bat-limit-slider", "dock-range-slider"])
        .hexpand(true)
        .build();
    malus_de_ui::range::style(&mag_slider);
    mag_slider.add_mark(0.0, gtk4::PositionType::Bottom, None);
    mag_slider.add_mark(24.0, gtk4::PositionType::Bottom, None);
    mag_slider.add_mark(48.0, gtk4::PositionType::Bottom, None);
    {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        let lbl = mag_val_lbl.clone();
        mag_slider.connect_value_changed(move |s| {
            let extra = s.value().round().clamp(0.0, 48.0) as u32;
            lbl.set_label(&format_mag_value(extra));
            if sc.get() {
                return;
            }
            let mut b = dc.borrow_mut();
            if extra == 0 {
                b.magnification_enabled = false;
            } else {
                b.magnification_enabled = true;
                b.magnification_max_size = (b.icon_size + extra).clamp(b.icon_size, 140);
            }
            save_dock_and_reload(&b);
        });
    }
    {
        let sld = mag_slider.clone();
        let lbl = mag_val_lbl.clone();
        dock_hooks.borrow_mut().push(Box::new(move |c| {
            let v = if c.magnification_enabled {
                c.magnification_max_size
                    .saturating_sub(c.icon_size)
                    .clamp(4, 48)
            } else {
                0
            };
            lbl.set_label(&format_mag_value(v));
            sld.set_value(v as f64);
        }));
    }
    mag_col.append(&mag_slider);
    mag_col.append(&make_range_marks(
        t("settings_dock.mag_off"),
        t("settings_dock.mag_large"),
    ));

    // Derecha: Transparencia del fondo del Dock (independiente del resto de transparencias)
    let opacity_to_transparency_pct = |opacity: f32| -> f64 {
        ((1.0 - (opacity.clamp(0.0, 0.95) / 0.95)) * 100.0)
            .round()
            .clamp(0.0, 100.0) as f64
    };
    let transparency_pct_to_opacity = |pct: f64| -> f32 {
        (((1.0 - (pct.clamp(0.0, 100.0) / 100.0)) * 0.95).clamp(0.0, 0.95)) as f32
    };
    let initial_transparency =
        opacity_to_transparency_pct(dock_cfg.borrow().clamped_background_opacity());
    let bg_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["dock-range-col"])
        .build();
    let (bg_header, bg_val_lbl) = make_range_header(
        t("settings_dock.bg_transparency_label"),
        &format!("{initial_transparency:.0}%"),
    );
    bg_col.append(&bg_header);
    let bg_adj = Adjustment::new(initial_transparency, 0.0, 100.0, 2.0, 5.0, 0.0);
    let bg_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&bg_adj)
        .draw_value(false)
        .css_classes(["bat-limit-slider", "dock-range-slider"])
        .hexpand(true)
        .build();
    malus_de_ui::range::style(&bg_slider);
    bg_slider.add_mark(0.0, gtk4::PositionType::Bottom, None);
    bg_slider.add_mark(50.0, gtk4::PositionType::Bottom, None);
    bg_slider.add_mark(100.0, gtk4::PositionType::Bottom, None);
    {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        let lbl = bg_val_lbl.clone();
        bg_slider.connect_value_changed(move |s| {
            let pct = s.value().round().clamp(0.0, 100.0);
            lbl.set_label(&format!("{pct:.0}%"));
            if sc.get() {
                return;
            }
            let mut b = dc.borrow_mut();
            b.background_opacity = transparency_pct_to_opacity(pct);
            save_dock_and_reload(&b);
        });
    }
    {
        let sld = bg_slider.clone();
        let lbl = bg_val_lbl.clone();
        dock_hooks.borrow_mut().push(Box::new(move |c| {
            let pct = opacity_to_transparency_pct(c.clamped_background_opacity());
            lbl.set_label(&format!("{pct:.0}%"));
            sld.set_value(pct);
        }));
    }
    bg_col.append(&bg_slider);
    bg_col.append(&make_range_marks(
        t("settings_dock.bg_transparency_solid"),
        t("settings_dock.bg_transparency_clear"),
    ));

    sliders_row.append(&size_col);
    sliders_row.append(&mag_col);
    sliders_row.append(&bg_col);
    dock_card1.append(&sliders_row);
    dock_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Capas visuales del Dock (excluyentes): Desenfoque clásico XOR Refracción Liquid Glass -> Intensidad del lente
    let initial_blur_enabled = dock_cfg.borrow().effective_blur_enabled();
    let initial_refraction_enabled = dock_cfg.borrow().effective_refraction_enabled();
    let intensity_to_pct = |intensity: f32| -> f64 {
        (intensity.clamp(0.10, 1.50) * 100.0)
            .round()
            .clamp(10.0, 150.0) as f64
    };
    let pct_to_intensity =
        |pct: f64| -> f32 { (pct.clamp(10.0, 150.0) / 100.0).clamp(0.10, 1.50) as f32 };
    let initial_lens_pct = intensity_to_pct(dock_cfg.borrow().clamped_refraction_intensity());

    let lens_row = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["wifi-pref-row", "dock-sliders-row"])
        .build();
    let (lens_header, lens_val_lbl) = make_range_header(
        t("settings_dock.refraction_intensity_label"),
        &format!("{initial_lens_pct:.0}%"),
    );
    lens_row.append(&lens_header);
    let lens_adj = Adjustment::new(initial_lens_pct, 10.0, 150.0, 5.0, 10.0, 0.0);
    let lens_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&lens_adj)
        .draw_value(false)
        .css_classes(["bat-limit-slider", "dock-range-slider"])
        .hexpand(true)
        .build();
    malus_de_ui::range::style(&lens_slider);
    lens_slider.add_mark(10.0, gtk4::PositionType::Bottom, None);
    lens_slider.add_mark(65.0, gtk4::PositionType::Bottom, None);
    lens_slider.add_mark(150.0, gtk4::PositionType::Bottom, None);
    {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        let lbl = lens_val_lbl.clone();
        lens_slider.connect_value_changed(move |s| {
            let pct = s.value().round().clamp(10.0, 150.0);
            lbl.set_label(&format!("{pct:.0}%"));
            if sc.get() {
                return;
            }
            let mut b = dc.borrow_mut();
            b.refraction_intensity = pct_to_intensity(pct);
            save_dock_and_reload(&b);
        });
    }
    lens_row.append(&lens_slider);
    lens_row.append(&make_range_marks(
        t("settings_dock.refraction_intensity_subtle"),
        t("settings_dock.refraction_intensity_strong"),
    ));
    lens_slider.set_sensitive(initial_refraction_enabled);
    lens_row.set_opacity(if initial_refraction_enabled { 1.0 } else { 0.55 });

    let blur_sw_slot: Rc<RefCell<Option<Switch>>> = Rc::new(RefCell::new(None));
    let (refraction_row, refraction_sw) = build_switch_row(
        t("settings_dock.refraction_layer_label"),
        Some(t("settings_dock.refraction_layer_sub")),
        initial_refraction_enabled,
        {
            let dc = dock_cfg.clone();
            let sc = syncing.clone();
            let l_row = lens_row.clone();
            let l_sld = lens_slider.clone();
            let blur_slot = blur_sw_slot.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = dc.borrow_mut();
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
                save_dock_and_reload(&b);
            }
        },
    );

    let (blur_row, blur_sw) = build_switch_row(
        t("settings_dock.blur_layer_label"),
        Some(t("settings_dock.blur_layer_sub")),
        initial_blur_enabled,
        {
            let dc = dock_cfg.clone();
            let sc = syncing.clone();
            let refr_sw = refraction_sw.clone();
            let l_row = lens_row.clone();
            let l_sld = lens_slider.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = dc.borrow_mut();
                b.blur_enabled = active;
                if active {
                    b.refraction_enabled = false;
                    sc.set(true);
                    refr_sw.set_active(false);
                    sc.set(false);
                    l_sld.set_sensitive(false);
                    l_row.set_opacity(0.55);
                }
                save_dock_and_reload(&b);
            }
        },
    );
    *blur_sw_slot.borrow_mut() = Some(blur_sw.clone());
    {
        let b_sw = blur_sw.clone();
        let r_sw = refraction_sw.clone();
        let l_row = lens_row.clone();
        let l_lbl = lens_val_lbl.clone();
        let l_sld = lens_slider.clone();
        dock_hooks.borrow_mut().push(Box::new(move |c| {
            let eff_blur = c.effective_blur_enabled();
            let eff_refr = c.effective_refraction_enabled();
            let pct = intensity_to_pct(c.clamped_refraction_intensity());
            b_sw.set_active(eff_blur);
            r_sw.set_active(eff_refr);
            l_sld.set_sensitive(eff_refr);
            l_row.set_opacity(if eff_refr { 1.0 } else { 0.55 });
            l_lbl.set_label(&format!("{pct:.0}%"));
            l_sld.set_value(pct);
        }));
    }
    dock_card1.append(&blur_row);
    dock_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    dock_card1.append(&refraction_row);
    dock_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    dock_card1.append(&lens_row);
    dock_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Radio de esquinas del Dock (0..52 px) con subsección expandible para arriba y abajo
    let (init_r_top, init_r_bot) = {
        let (t_r, b_r) = dock_cfg.borrow().dock_corner_radii();
        (t_r.round().clamp(0.0, 52.0), b_r.round().clamp(0.0, 52.0))
    };
    let format_radius_summary = |top: f64, bot: f64| -> String {
        if (top - bot).abs() < 0.5 {
            format!("{top:.0} px")
        } else {
            format!("{top:.0} / {bot:.0} px")
        }
    };

    let radius_row = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["wifi-pref-row", "dock-sliders-row"])
        .build();

    let radius_header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();
    let radius_title = Label::builder()
        .label(t("settings_dock.corner_radius_label"))
        .xalign(0.0)
        .hexpand(true)
        .css_classes(["wifi-row-title"])
        .build();
    let radius_val_lbl = Label::builder()
        .label(format_radius_summary(init_r_top as f64, init_r_bot as f64))
        .xalign(1.0)
        .css_classes(["dock-slider-value"])
        .build();
    let radius_expand_icon = gtk4::Image::builder()
        .icon_name("go-next-symbolic")
        .pixel_size(12)
        .css_classes(["dock-radius-chevron"])
        .build();
    let radius_expand_btn = gtk4::Button::builder()
        .child(&radius_expand_icon)
        .tooltip_text(t("settings_dock.corner_radius_expand_tip"))
        .css_classes(["flat", "dock-radius-expand-btn"])
        .valign(Align::Center)
        .build();
    radius_header.append(&radius_title);
    radius_header.append(&radius_val_lbl);
    radius_header.append(&radius_expand_btn);
    radius_row.append(&radius_header);

    let init_r_main = ((init_r_top + init_r_bot) * 0.5).round() as f64;
    let radius_main_adj = Adjustment::new(init_r_main, 0.0, 52.0, 1.0, 4.0, 0.0);
    let radius_main_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&radius_main_adj)
        .draw_value(false)
        .css_classes(["bat-limit-slider", "dock-range-slider"])
        .hexpand(true)
        .build();
    malus_de_ui::range::style(&radius_main_slider);
    radius_main_slider.add_mark(0.0, gtk4::PositionType::Bottom, None);
    radius_main_slider.add_mark(16.0, gtk4::PositionType::Bottom, None);
    radius_main_slider.add_mark(36.0, gtk4::PositionType::Bottom, None);
    radius_main_slider.add_mark(52.0, gtk4::PositionType::Bottom, None);
    radius_row.append(&radius_main_slider);
    radius_row.append(&make_range_marks(
        t("settings_dock.corner_radius_square"),
        t("settings_dock.corner_radius_round"),
    ));

    // Subsección expandible: esquinas superiores e inferiores independientes
    let radius_sub_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .css_classes(["dock-radius-subpanel"])
        .build();

    let (top_r_header, top_r_val_lbl) = make_range_header(
        t("settings_dock.corner_radius_top_label"),
        &format!("{init_r_top:.0} px"),
    );
    let top_r_adj = Adjustment::new(init_r_top as f64, 0.0, 52.0, 1.0, 4.0, 0.0);
    let top_r_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&top_r_adj)
        .draw_value(false)
        .css_classes(["bat-limit-slider", "dock-range-slider"])
        .hexpand(true)
        .build();
    malus_de_ui::range::style(&top_r_slider);
    top_r_slider.add_mark(0.0, gtk4::PositionType::Bottom, None);
    top_r_slider.add_mark(16.0, gtk4::PositionType::Bottom, None);
    top_r_slider.add_mark(36.0, gtk4::PositionType::Bottom, None);
    top_r_slider.add_mark(52.0, gtk4::PositionType::Bottom, None);
    let top_r_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .build();
    top_r_col.append(&top_r_header);
    top_r_col.append(&top_r_slider);

    let (bot_r_header, bot_r_val_lbl) = make_range_header(
        t("settings_dock.corner_radius_bottom_label"),
        &format!("{init_r_bot:.0} px"),
    );
    let bot_r_adj = Adjustment::new(init_r_bot as f64, 0.0, 52.0, 1.0, 4.0, 0.0);
    let bot_r_slider = Scale::builder()
        .orientation(Orientation::Horizontal)
        .adjustment(&bot_r_adj)
        .draw_value(false)
        .css_classes(["bat-limit-slider", "dock-range-slider"])
        .hexpand(true)
        .build();
    malus_de_ui::range::style(&bot_r_slider);
    bot_r_slider.add_mark(0.0, gtk4::PositionType::Bottom, None);
    bot_r_slider.add_mark(16.0, gtk4::PositionType::Bottom, None);
    bot_r_slider.add_mark(36.0, gtk4::PositionType::Bottom, None);
    bot_r_slider.add_mark(52.0, gtk4::PositionType::Bottom, None);
    let bot_r_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .build();
    bot_r_col.append(&bot_r_header);
    bot_r_col.append(&bot_r_slider);

    radius_sub_box.append(&top_r_col);
    radius_sub_box.append(&bot_r_col);

    let init_split_expanded = (init_r_top - init_r_bot).abs() >= 0.5;
    if init_split_expanded {
        radius_expand_btn.add_css_class("expanded");
    }
    let radius_revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .transition_duration(180)
        .reveal_child(init_split_expanded)
        .child(&radius_sub_box)
        .build();
    radius_row.append(&radius_revealer);

    {
        let rev = radius_revealer.clone();
        radius_expand_btn.connect_clicked(move |btn| {
            let next = !rev.reveals_child();
            rev.set_reveal_child(next);
            if next {
                btn.add_css_class("expanded");
            } else {
                btn.remove_css_class("expanded");
            }
        });
    }

    {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        let main_lbl = radius_val_lbl.clone();
        let t_lbl = top_r_val_lbl.clone();
        let b_lbl = bot_r_val_lbl.clone();
        let t_sld = top_r_slider.clone();
        let b_sld = bot_r_slider.clone();
        radius_main_slider.connect_value_changed(move |s| {
            let v = s.value().round().clamp(0.0, 52.0);
            if sc.get() {
                return;
            }
            sc.set(true);
            t_sld.set_value(v);
            b_sld.set_value(v);
            sc.set(false);
            main_lbl.set_label(&format!("{v:.0} px"));
            t_lbl.set_label(&format!("{v:.0} px"));
            b_lbl.set_label(&format!("{v:.0} px"));
            let mut b = dc.borrow_mut();
            let vu = v as u32;
            b.corner_radius = vu;
            b.corner_radius_top = Some(vu);
            b.corner_radius_bottom = Some(vu);
            save_dock_and_reload(&b);
        });
    }

    {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        let main_lbl = radius_val_lbl.clone();
        let main_sld = radius_main_slider.clone();
        let t_lbl = top_r_val_lbl.clone();
        let b_sld = bot_r_slider.clone();
        top_r_slider.connect_value_changed(move |s| {
            let top = s.value().round().clamp(0.0, 52.0);
            t_lbl.set_label(&format!("{top:.0} px"));
            if sc.get() {
                return;
            }
            let bot = b_sld.value().round().clamp(0.0, 52.0);
            main_lbl.set_label(&format_radius_summary(top, bot));
            sc.set(true);
            main_sld.set_value(((top + bot) * 0.5).round());
            sc.set(false);
            let mut b = dc.borrow_mut();
            b.corner_radius_top = Some(top as u32);
            if b.corner_radius_bottom.is_none() {
                b.corner_radius_bottom = Some(bot as u32);
            }
            save_dock_and_reload(&b);
        });
    }

    {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        let main_lbl = radius_val_lbl.clone();
        let main_sld = radius_main_slider.clone();
        let b_lbl = bot_r_val_lbl.clone();
        let t_sld = top_r_slider.clone();
        bot_r_slider.connect_value_changed(move |s| {
            let bot = s.value().round().clamp(0.0, 52.0);
            b_lbl.set_label(&format!("{bot:.0} px"));
            if sc.get() {
                return;
            }
            let top = t_sld.value().round().clamp(0.0, 52.0);
            main_lbl.set_label(&format_radius_summary(top, bot));
            sc.set(true);
            main_sld.set_value(((top + bot) * 0.5).round());
            sc.set(false);
            let mut b = dc.borrow_mut();
            b.corner_radius_bottom = Some(bot as u32);
            if b.corner_radius_top.is_none() {
                b.corner_radius_top = Some(top as u32);
            }
            save_dock_and_reload(&b);
        });
    }

    {
        let main_lbl = radius_val_lbl.clone();
        let main_sld = radius_main_slider.clone();
        let t_lbl = top_r_val_lbl.clone();
        let b_lbl = bot_r_val_lbl.clone();
        let t_sld = top_r_slider.clone();
        let b_sld = bot_r_slider.clone();
        dock_hooks.borrow_mut().push(Box::new(move |c| {
            let (t_r, b_r) = c.dock_corner_radii();
            let top = t_r.round().clamp(0.0, 52.0) as f64;
            let bot = b_r.round().clamp(0.0, 52.0) as f64;
            main_sld.set_value(((top + bot) * 0.5).round());
            t_sld.set_value(top);
            b_sld.set_value(bot);
            main_lbl.set_label(&format_radius_summary(top, bot));
            t_lbl.set_label(&format!("{top:.0} px"));
            b_lbl.set_label(&format!("{bot:.0} px"));
        }));
    }

    dock_card1.append(&radius_row);
    dock_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Interruptor para quitar el margen flotante del borde (estilo Mac OS X clásico)
    let initial_flush_edge = dock_cfg.borrow().floating_gap == 0;
    let (flush_edge_row, flush_edge_sw) = build_switch_row(
        t("settings_dock.flush_edge_label"),
        Some(t("settings_dock.flush_edge_sub")),
        initial_flush_edge,
        {
            let dc = dock_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = dc.borrow_mut();
                b.floating_gap = if active { 0 } else { 4 };
                save_dock_and_reload(&b);
            }
        },
    );
    dock_hooks.borrow_mut().push(Box::new(move |c| {
        flush_edge_sw.set_active(c.floating_gap == 0);
    }));
    dock_card1.append(&flush_edge_row);
    dock_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Posición del Dock
    let pos_idx = position_to_idx(dock_cfg.borrow().position);
    let pos_opts = localized_options(&POSITION_OPTION_KEYS);
    let (pos_row, set_pos) = build_dropdown_row(
        t("settings_dock.position_label"),
        None,
        &pos_opts,
        pos_idx,
        {
            let dc = dock_cfg.clone();
            let sc = syncing.clone();
            move |idx| {
                if sc.get() {
                    return;
                }
                let mut b = dc.borrow_mut();
                b.position = match idx {
                    1 => DockPosition::Left,
                    2 => DockPosition::Right,
                    _ => DockPosition::Bottom,
                };
                save_dock_and_reload(&b);
            }
        },
    );
    dock_hooks
        .borrow_mut()
        .push(Box::new(move |c| set_pos(position_to_idx(c.position))));
    dock_card1.append(&pos_row);
    dock_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Animación al minimizar
    let min_anim_idx = if dock_cfg.borrow().genie_effect { 0 } else { 1 };
    let min_opts = localized_options(&MINIMIZE_OPTION_KEYS);
    let (min_anim_row, set_min_anim) = build_dropdown_row(
        t("settings_dock.minimize_anim_label"),
        None,
        &min_opts,
        min_anim_idx,
        {
            let dc = dock_cfg.clone();
            let sc = syncing.clone();
            move |idx| {
                if sc.get() {
                    return;
                }
                let mut b = dc.borrow_mut();
                b.genie_effect = idx == 0;
                save_dock_and_reload(&b);
            }
        },
    );
    dock_hooks.borrow_mut().push(Box::new(move |c| {
        set_min_anim(if c.genie_effect { 0 } else { 1 });
    }));
    dock_card1.append(&min_anim_row);
    dock_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Doble clic en barra de título
    let dbl_opts = localized_options(&DBLCLICK_OPTION_KEYS);
    let (dbl_row, set_dbl) = build_dropdown_row(
        t("settings_dock.dblclick_label"),
        None,
        &dbl_opts,
        dock_cfg.borrow().titlebar_double_click_action as usize,
        {
            let dc = dock_cfg.clone();
            let sc = syncing.clone();
            move |idx| {
                if sc.get() {
                    return;
                }
                let mut b = dc.borrow_mut();
                b.titlebar_double_click_action = idx as u8;
                save_dock_and_reload(&b);
                let gtk_action = titlebar_double_click_gtk_action(b.titlebar_double_click_action);
                let wm = gtk4::gio::Settings::new("org.gnome.desktop.wm.preferences");
                let _ = wm.set_string("action-double-click-titlebar", gtk_action);
                gtk4::gio::Settings::sync();
                if let Some(gtk_settings) = gtk4::Settings::default() {
                    gtk_settings.set_property("gtk-titlebar-double-click", gtk_action);
                }
            }
        },
    );
    dock_hooks.borrow_mut().push(Box::new(move |c| {
        set_dbl(c.titlebar_double_click_action as usize);
    }));
    dock_card1.append(&dbl_row);
    dock_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Selector de aplicaciones (Alt+Tab)
    let sw_idx = match dock_cfg.borrow().app_switcher_style {
        AppSwitcherStyle::Deck => 0,
        AppSwitcherStyle::Classic => 1,
    };
    let switcher_opts = localized_options(&SWITCHER_OPTION_KEYS);
    let (switcher_row, set_switcher) = build_dropdown_row(
        t("settings_dock.switcher_label"),
        None,
        &switcher_opts,
        sw_idx,
        {
            let dc = dock_cfg.clone();
            let sc = syncing.clone();
            move |idx| {
                if sc.get() {
                    return;
                }
                let mut b = dc.borrow_mut();
                b.app_switcher_style = if idx == 1 {
                    AppSwitcherStyle::Classic
                } else {
                    AppSwitcherStyle::Deck
                };
                save_dock_and_reload(&b);
            }
        },
    );
    dock_hooks.borrow_mut().push(Box::new(move |c| {
        set_switcher(match c.app_switcher_style {
            AppSwitcherStyle::Deck => 0,
            AppSwitcherStyle::Classic => 1,
        });
    }));
    dock_card1.append(&switcher_row);
    dock_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Efecto Hoyo negro para cerrar
    let (black_hole_row, black_hole_sw) = build_switch_row(
        t("settings_dock.black_hole_label"),
        None,
        dd_cfg.borrow().black_hole_close_effect,
        {
            let dd = dd_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = dd.borrow_mut();
                b.black_hole_close_effect = active;
                save_desktop_dock_and_reload(&b);
            }
        },
    );
    dd_hooks.borrow_mut().push(Box::new(move |c| {
        black_hole_sw.set_active(c.black_hole_close_effect);
    }));
    dock_card1.append(&black_hole_row);
    dock_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    // Minimizar en el icono de la aplicación
    let (min_icon_row, min_icon_sw) = build_switch_row(
        t("settings_dock.minimize_to_icon_label"),
        None,
        dock_cfg.borrow().minimize_to_app_icon,
        {
            let dc = dock_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = dc.borrow_mut();
                b.minimize_to_app_icon = active;
                save_dock_and_reload(&b);
            }
        },
    );
    dock_hooks.borrow_mut().push(Box::new(move |c| {
        min_icon_sw.set_active(c.minimize_to_app_icon);
    }));
    dock_card1.append(&min_icon_row);

    pane.append(&surface::section_card(&dock_card1, WIFI_CARD_SQUIRCLE_RADIUS));

    // Dock Card 2: 5 toggles
    let dock_card2 = GtkBox::builder().orientation(Orientation::Vertical).build();
    let dock_switches: [(
        &str,
        fn(&DockConfig) -> bool,
        fn(&mut DockConfig, bool),
    ); 5] = [
        (
            t("settings_dock.auto_hide_label"),
            |c| c.auto_hide,
            |c, v| c.auto_hide = v,
        ),
        (
            t("settings_dock.show_on_secondary_label"),
            |c| c.show_on_secondary_displays,
            |c, v| c.show_on_secondary_displays = v,
        ),
        (
            t("settings_dock.animate_opening_label"),
            |c| c.animate_opening,
            |c, v| c.animate_opening = v,
        ),
        (
            t("settings_dock.show_indicators_label"),
            |c| c.show_indicators,
            |c, v| c.show_indicators = v,
        ),
        (
            t("settings_dock.show_recent_label"),
            |c| c.show_recent_apps,
            |c, v| c.show_recent_apps = v,
        ),
    ];
    for (idx, (title, getter, setter)) in dock_switches.into_iter().enumerate() {
        if idx > 0 {
            dock_card2.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        let initial = getter(&dock_cfg.borrow());
        let (row, sw) = build_switch_row(title, None, initial, {
            let dc = dock_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = dc.borrow_mut();
                setter(&mut b, active);
                save_dock_and_reload(&b);
            }
        });
        dock_hooks.borrow_mut().push(Box::new(move |c| {
            sw.set_active(getter(c));
        }));
        dock_card2.append(&row);
    }
    pane.append(&surface::section_card(&dock_card2, WIFI_CARD_SQUIRCLE_RADIUS));

    // Docks de las pantallas secundarias: cada uno con su ocultación, ampliación y posición.
    let secondary_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .build();
    let rebuild_secondary = build_secondary_dock_sections(&secondary_box, &syncing);
    rebuild_secondary(&dock_cfg.borrow());
    {
        let rebuild_c = rebuild_secondary.clone();
        dock_hooks.borrow_mut().push(Box::new(move |c| rebuild_c(c)));
    }
    // Al conectar o desconectar pantallas.
    if let Some(display) = gtk4::gdk::Display::default() {
        let dc = dock_cfg.clone();
        let rebuild_w = Rc::downgrade(&rebuild_secondary);
        display.monitors().connect_items_changed(move |_, _, _, _| {
            let Some(rebuild) = rebuild_w.upgrade() else {
                return;
            };
            let snapshot = dc.borrow().clone();
            gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
                rebuild(&snapshot);
            });
        });
    }
    pane.append(&secondary_box);

    // ========================================================================
    // Sección 2: Escritorio y Organizador visual
    // ========================================================================
    pane.append(
        &Label::builder()
            .label(t("settings_dock.section_desktop_stage"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

    let desk_card1 = GtkBox::builder().orientation(Orientation::Vertical).build();
    let (show_items_row, chk_items_desk, chk_items_sm) = build_dual_checkbox_row(
        t("settings_dock.show_items_label"),
        t("settings_dock.on_desktop"),
        DesktopIconsConfig::load().show_icons,
        t("settings_dock.in_stage_manager"),
        dd_cfg.borrow().show_items_in_stage_manager,
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut desk = DesktopIconsConfig::load();
                desk.show_icons = active;
                let _ = desk.save();
                let mut b = ddc.borrow_mut();
                b.show_items_on_desktop = active;
                save_desktop_dock_and_reload(&b);
            }
        },
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                b.show_items_in_stage_manager = active;
                save_desktop_dock_and_reload(&b);
            }
        },
    );
    dd_hooks.borrow_mut().push(Box::new(move |c| {
        chk_items_desk.set_active(DesktopIconsConfig::load().show_icons);
        chk_items_sm.set_active(c.show_items_in_stage_manager);
    }));
    show_items_row.insert_child_after(&make_pending_badge(), show_items_row.first_child().as_ref());
    desk_card1.append(&show_items_row);
    desk_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let click_wp_opts = localized_options(&CLICK_WALLPAPER_OPTION_KEYS);
    let (click_wp_row, set_click_wp) = build_dropdown_row(
        t("settings_dock.click_wallpaper_label"),
        Some(t("settings_dock.click_wallpaper_sub")),
        &click_wp_opts,
        dd_cfg.borrow().click_wallpaper_shows_desktop as usize,
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |idx| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                b.click_wallpaper_shows_desktop = idx as u8;
                save_desktop_dock_and_reload(&b);
            }
        },
    );
    dd_hooks.borrow_mut().push(Box::new(move |c| {
        set_click_wp(c.click_wallpaper_shows_desktop as usize);
    }));
    desk_card1.append(&click_wp_row);
    pane.append(&surface::section_card(&desk_card1, WIFI_CARD_SQUIRCLE_RADIUS));

    // Organizador visual Card 2
    let desk_card2 = GtkBox::builder().orientation(Orientation::Vertical).build();
    let (sm_row, sm_sw) = build_switch_row(
        t("settings_dock.stage_manager_label"),
        Some(t("settings_dock.stage_manager_sub")),
        dd_cfg.borrow().stage_manager_enabled,
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                b.stage_manager_enabled = active;
                save_desktop_dock_and_reload(&b);
            }
        },
    );
    dd_hooks
        .borrow_mut()
        .push(Box::new(move |c| sm_sw.set_active(c.stage_manager_enabled)));
    sm_row.insert_child_after(&make_pending_badge(), sm_row.first_child().as_ref());
    desk_card2.append(&sm_row);
    desk_card2.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let (sm_rec_row, sm_rec_sw) = build_switch_row(
        t("settings_dock.stage_recent_apps"),
        None,
        dd_cfg.borrow().stage_manager_recent_apps,
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                b.stage_manager_recent_apps = active;
                save_desktop_dock_and_reload(&b);
            }
        },
    );
    dd_hooks.borrow_mut().push(Box::new(move |c| {
        sm_rec_sw.set_active(c.stage_manager_recent_apps);
    }));
    desk_card2.append(&sm_rec_row);
    desk_card2.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let app_win_opts = localized_options(&APP_WINDOWS_OPTION_KEYS);
    let (sm_win_row, set_sm_win) = build_dropdown_row(
        t("settings_dock.stage_app_windows"),
        None,
        &app_win_opts,
        dd_cfg.borrow().stage_manager_app_windows as usize,
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |idx| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                b.stage_manager_app_windows = idx as u8;
                save_desktop_dock_and_reload(&b);
            }
        },
    );
    dd_hooks.borrow_mut().push(Box::new(move |c| {
        set_sm_win(c.stage_manager_app_windows as usize);
    }));
    desk_card2.append(&sm_win_row);
    pane.append(&surface::section_card(&desk_card2, WIFI_CARD_SQUIRCLE_RADIUS));

    // ========================================================================
    // Sección 3: Widgets & Navegador predeterminado
    // ========================================================================
    let widgets_hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_top(6)
        .build();
    widgets_hdr.append(
        &Label::builder()
            .label(t("settings_dock.section_widgets"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .build(),
    );
    widgets_hdr.append(&make_pending_badge());
    pane.append(&widgets_hdr);

    let widgets_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let (w_show_row, chk_w_desk, chk_w_sm) = build_dual_checkbox_row(
        t("settings_dock.show_widgets_label"),
        t("settings_dock.on_desktop"),
        dd_cfg.borrow().widgets_on_desktop,
        t("settings_dock.in_stage_manager"),
        dd_cfg.borrow().widgets_in_stage_manager,
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                b.widgets_on_desktop = active;
                save_desktop_dock_and_reload(&b);
            }
        },
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                b.widgets_in_stage_manager = active;
                save_desktop_dock_and_reload(&b);
            }
        },
    );
    dd_hooks.borrow_mut().push(Box::new(move |c| {
        chk_w_desk.set_active(c.widgets_on_desktop);
        chk_w_sm.set_active(c.widgets_in_stage_manager);
    }));
    widgets_card.append(&w_show_row);
    widgets_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let dim_opts = localized_options(&DIM_WIDGETS_OPTION_KEYS);
    let (dim_row, set_dim) = build_dropdown_row(
        t("settings_dock.dim_widgets_label"),
        None,
        &dim_opts,
        dd_cfg.borrow().dim_widgets_on_desktop as usize,
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |idx| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                b.dim_widgets_on_desktop = idx as u8;
                save_desktop_dock_and_reload(&b);
            }
        },
    );
    dd_hooks.borrow_mut().push(Box::new(move |c| {
        set_dim(c.dim_widgets_on_desktop as usize);
    }));
    widgets_card.append(&dim_row);
    pane.append(&surface::section_card(&widgets_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // Navegador predeterminado
    let browser_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let browsers = discover_installed_browsers();
    let browser_names: Vec<&str> = browsers.iter().map(|(n, _, _)| n.as_str()).collect();
    let active_browser_id = get_default_web_browser_desktop().unwrap_or_default();
    let initial_browser_idx = browsers
        .iter()
        .position(|(_, id, _)| id.eq_ignore_ascii_case(&active_browser_id))
        .unwrap_or(0);
    let browser_ids: Vec<String> = browsers.iter().map(|(_, id, _)| id.clone()).collect();
    let browser_icons: Vec<String> = browsers.iter().map(|(_, _, ic)| ic.clone()).collect();
    let (browser_row, _set_browser) = build_browser_selector_row(
        t("settings_dock.default_browser_label"),
        &browser_names,
        &browser_icons,
        initial_browser_idx,
        move |idx| {
            if let Some(desktop_id) = browser_ids.get(idx) {
                let id_c = desktop_id.clone();
                std::thread::spawn(move || {
                    let _ = set_default_web_browser_desktop(&id_c);
                });
            }
        },
    );
    browser_card.append(&browser_row);
    pane.append(&surface::section_card(&browser_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // ========================================================================
    // Sección 4: Ventanas
    // ========================================================================
    pane.append(
        &Label::builder()
            .label(t("settings_dock.section_windows"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

    let win_card1 = GtkBox::builder().orientation(Orientation::Vertical).build();
    let tabs_opts = localized_options(&PREFER_TABS_OPTION_KEYS);
    let (tabs_row, set_tabs) = build_dropdown_row(
        t("settings_dock.prefer_tabs_label"),
        None,
        &tabs_opts,
        dd_cfg.borrow().prefer_tabs_mode as usize,
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |idx| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                b.prefer_tabs_mode = idx as u8;
                save_desktop_dock_and_reload(&b);
            }
        },
    );
    dd_hooks.borrow_mut().push(Box::new(move |c| {
        set_tabs(c.prefer_tabs_mode as usize);
    }));
    tabs_row.insert_child_after(&make_pending_badge(), tabs_row.first_child().as_ref());
    win_card1.append(&tabs_row);
    win_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let (ask_row, ask_sw) = build_switch_row(
        t("settings_dock.ask_keep_changes_label"),
        None,
        dd_cfg.borrow().ask_to_keep_changes,
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                b.ask_to_keep_changes = active;
                save_desktop_dock_and_reload(&b);
            }
        },
    );
    dd_hooks
        .borrow_mut()
        .push(Box::new(move |c| ask_sw.set_active(c.ask_to_keep_changes)));
    ask_row.insert_child_after(&make_pending_badge(), ask_row.first_child().as_ref());
    win_card1.append(&ask_row);
    win_card1.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());

    let (close_q_row, close_q_sw) = build_switch_row(
        t("settings_dock.close_on_quit_label"),
        Some(t("settings_dock.close_on_quit_sub")),
        dd_cfg.borrow().close_windows_on_quit,
        {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                b.close_windows_on_quit = active;
                save_desktop_dock_and_reload(&b);
            }
        },
    );
    dd_hooks.borrow_mut().push(Box::new(move |c| {
        close_q_sw.set_active(c.close_windows_on_quit);
    }));
    close_q_row.insert_child_after(&make_pending_badge(), close_q_row.first_child().as_ref());
    win_card1.append(&close_q_row);
    pane.append(&surface::section_card(&win_card1, WIFI_CARD_SQUIRCLE_RADIUS));

    // Ventanas Card 2: Mosaico / Snap Layouts
    let win_card2 = GtkBox::builder().orientation(Orientation::Vertical).build();
    let tile_switches: [(
        &str,
        fn(&DesktopDockConfig) -> bool,
        fn(&mut DesktopDockConfig, bool),
    ); 4] = [
        (
            t("settings_dock.drag_edges_tile"),
            |c| c.drag_to_edges_tile,
            |c, v| c.drag_to_edges_tile = v,
        ),
        (
            t("settings_dock.drag_top_maximize"),
            |c| c.drag_to_top_maximize,
            |c, v| c.drag_to_top_maximize = v,
        ),
        (
            t("settings_dock.option_drag_tile"),
            |c| c.option_drag_tile,
            |c, v| c.option_drag_tile = v,
        ),
        (
            t("settings_dock.tiled_margins"),
            |c| c.tiled_windows_have_margins,
            |c, v| c.tiled_windows_have_margins = v,
        ),
    ];
    for (idx, (title, getter, setter)) in tile_switches.into_iter().enumerate() {
        if idx > 0 {
            win_card2.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        let initial = getter(&dd_cfg.borrow());
        let (row, sw) = build_switch_row(title, None, initial, {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                setter(&mut b, active);
                save_desktop_dock_and_reload(&b);
            }
        });
        dd_hooks.borrow_mut().push(Box::new(move |c| {
            sw.set_active(getter(c));
        }));
        if idx == 2 {
            row.insert_child_after(&make_pending_badge(), row.first_child().as_ref());
        }
        win_card2.append(&row);
    }
    pane.append(&surface::section_card(&win_card2, WIFI_CARD_SQUIRCLE_RADIUS));

    // ========================================================================
    // Sección 5: Mission Control
    // ========================================================================
    let mc_hdr = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .margin_top(6)
        .build();
    mc_hdr.append(
        &Label::builder()
            .label(t("settings_dock.section_mission_control"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .build(),
    );
    mc_hdr.append(
        &Label::builder()
            .label(t("settings_dock.mc_desc"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    pane.append(&mc_hdr);

    let mc_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let mc_switches: [(
        &str,
        fn(&DesktopDockConfig) -> bool,
        fn(&mut DesktopDockConfig, bool),
    ); 5] = [
        (
            t("settings_dock.mc_auto_rearrange"),
            |c| c.mc_auto_rearrange_spaces,
            |c, v| c.mc_auto_rearrange_spaces = v,
        ),
        (
            t("settings_dock.mc_switch_to_space"),
            |c| c.mc_switch_to_space_with_app,
            |c, v| c.mc_switch_to_space_with_app = v,
        ),
        (
            t("settings_dock.mc_group_by_app"),
            |c| c.mc_group_windows_by_app,
            |c, v| c.mc_group_windows_by_app = v,
        ),
        (
            t("settings_dock.mc_separate_spaces"),
            |c| c.mc_displays_have_separate_spaces,
            |c, v| c.mc_displays_have_separate_spaces = v,
        ),
        (
            t("settings_dock.mc_drag_top_expose"),
            |c| c.mc_drag_to_top_for_expose,
            |c, v| c.mc_drag_to_top_for_expose = v,
        ),
    ];
    for (idx, (title, getter, setter)) in mc_switches.into_iter().enumerate() {
        if idx > 0 {
            mc_card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        let initial = getter(&dd_cfg.borrow());
        let (row, sw) = build_switch_row(title, None, initial, {
            let ddc = dd_cfg.clone();
            let sc = syncing.clone();
            move |active| {
                if sc.get() {
                    return;
                }
                let mut b = ddc.borrow_mut();
                setter(&mut b, active);
                save_desktop_dock_and_reload(&b);
            }
        });
        dd_hooks.borrow_mut().push(Box::new(move |c| {
            sw.set_active(getter(c));
        }));
        if idx < 4 {
            row.insert_child_after(&make_pending_badge(), row.first_child().as_ref());
        }
        mc_card.append(&row);
    }
    pane.append(&surface::section_card(&mc_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // ========================================================================
    // Pie inferior: [Atajos...] [Esquinas activas...] [?]
    // ========================================================================
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .margin_top(2)
        .build();
    let (shortcuts_wrap, shortcuts_btn) =
        button::pill(t("settings_dock.btn_shortcuts"), surface::Pill::Soft);
    let (hot_corners_wrap, hot_corners_btn) =
        button::pill(t("settings_dock.btn_hot_corners"), surface::Pill::Soft);
    let (help_wrap, _) = make_help_circle_button(t("settings_dock.help_tooltip"));
    footer.append(&shortcuts_wrap);
    footer.append(&hot_corners_wrap);
    footer.append(&help_wrap);
    pane.append(&footer);

    {
        let pw = parent_window.clone();
        let nav = navigate;
        shortcuts_btn.connect_clicked(move |_| {
            open_shortcuts_dialog(&pw, &nav);
        });
    }
    {
        let pw = parent_window.clone();
        hot_corners_btn.connect_clicked(move |_| {
            open_hot_corners_dialog(&pw);
        });
    }

    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        let next_dock = DockConfig::load_or_create_default();
        let next_dd = DesktopDockConfig::load();
        *dock_cfg.borrow_mut() = next_dock.clone();
        *dd_cfg.borrow_mut() = next_dd.clone();
        syncing.set(true);
        for h in dock_hooks.borrow().iter() {
            h(&next_dock);
        }
        for h in dd_hooks.borrow().iter() {
            h(&next_dd);
        }
        syncing.set(false);
    });

    // Sincronizar en vivo cuando `dock.toml` se modifica desde el menú contextual del Dock
    let dock_file = gio::File::for_path(DockConfig::config_path());
    if let Ok(monitor) = dock_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
    {
        let rf_mon = refresh.clone();
        let sc_weak = scrolled.downgrade();
        monitor.connect_changed(move |_, _, _, ev| {
            if matches!(
                ev,
                gio::FileMonitorEvent::Changed
                    | gio::FileMonitorEvent::ChangesDoneHint
                    | gio::FileMonitorEvent::Created
                    | gio::FileMonitorEvent::MovedIn
            ) && sc_weak.upgrade().is_some()
            {
                rf_mon();
            }
        });
        unsafe {
            scrolled.set_data("malus-dock-cfg-monitor", monitor);
        }
    }

    scrolled.set_child(Some(&pane));
    (scrolled, refresh)
}

/// Secciones de los Docks de las pantallas secundarias (una por pantalla conectada, si la opción
/// está activa). Devuelve la función que las rehace si cambian las pantallas o la opción; si no,
/// solo actualiza sus valores.
fn build_secondary_dock_sections(
    container: &GtkBox,
    syncing: &Rc<Cell<bool>>,
) -> Rc<dyn Fn(&DockConfig)> {
    let shown: Rc<RefCell<Option<Vec<(String, String)>>>> = Rc::new(RefCell::new(None));
    let setters: Rc<RefCell<Vec<Box<dyn Fn(&DockConfig)>>>> = Rc::new(RefCell::new(Vec::new()));
    let container_w = container.downgrade();
    let syncing = syncing.clone();
    container.set_visible(false);
    Rc::new(move |c: &DockConfig| {
        let Some(container) = container_w.upgrade() else {
            return;
        };
        let wanted = if c.show_on_secondary_displays {
            crate::menubar_pane::connected_secondary_displays()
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
                        "settings_dock.secondary_dock_section",
                        &[("name", &name)],
                    ))
                    .css_classes(["wifi-section-title"])
                    .xalign(0.0)
                    .margin_top(6)
                    .build(),
            );
            let card = GtkBox::builder().orientation(Orientation::Vertical).build();
            let layout = c.layout_for_display(&key);
            // Cambia un ajuste del Dock `key` partiendo de lo guardado en disco.
            let update = {
                let key = key.clone();
                let syncing = syncing.clone();
                move |change: &dyn Fn(&mut DockDisplayLayout)| {
                    if syncing.get() {
                        return;
                    }
                    let mut layout = DockConfig::load_or_create_default().layout_for_display(&key);
                    change(&mut layout);
                    let _ = DockConfig::save_display_layout(&key, layout);
                    let _ = IpcClient::send_command(IpcMessage::ReloadDockConfig);
                }
            };
            let update = Rc::new(update);

            let pos_opts = localized_options(&POSITION_OPTION_KEYS);
            let (pos_row, set_pos) = build_dropdown_row(
                t("settings_dock.position_label"),
                None,
                &pos_opts,
                position_to_idx(layout.position),
                {
                    let update = update.clone();
                    move |idx| {
                        update(&|l| {
                            l.position = match idx {
                                1 => DockPosition::Left,
                                2 => DockPosition::Right,
                                _ => DockPosition::Bottom,
                            }
                        })
                    }
                },
            );
            let (mag_row, mag_sw) =
                build_switch_row(t("settings_dock.magnification_label"), None, layout.magnification_enabled, {
                    let update = update.clone();
                    move |active| update(&|l| l.magnification_enabled = active)
                });
            let (hide_row, hide_sw) =
                build_switch_row(t("settings_dock.auto_hide_label"), None, layout.auto_hide, {
                    let update = update.clone();
                    move |active| update(&|l| l.auto_hide = active)
                });
            {
                let key = key.clone();
                setters.borrow_mut().push(Box::new(move |c| {
                    let layout = c.layout_for_display(&key);
                    set_pos(position_to_idx(layout.position));
                    mag_sw.set_active(layout.magnification_enabled);
                    hide_sw.set_active(layout.auto_hide);
                }));
            }
            card.append(&pos_row);
            card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
            card.append(&mag_row);
            card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
            card.append(&hide_row);
            container.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));
        }
    })
}

fn position_to_idx(pos: DockPosition) -> usize {
    match pos {
        DockPosition::Bottom => 0,
        DockPosition::Left => 1,
        DockPosition::Right => 2,
    }
}

fn build_switch_row<F: Fn(bool) + 'static>(
    title: &str,
    subtitle: Option<&str>,
    initial: bool,
    on_toggle: F,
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
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    if let Some(sub) = subtitle {
        col.append(
            &Label::builder()
                .label(sub)
                .css_classes(["card-section-sub"])
                .wrap(true)
                .xalign(0.0)
                .build(),
        );
    }
    let sw = Switch::builder()
        .active(initial)
        .css_classes(["macos-switch"])
        .valign(Align::Center)
        .build();
    sw.connect_state_set(move |_, active| {
        on_toggle(active);
        glib::Propagation::Proceed
    });
    row.append(&col);
    row.append(&*sw);
    (row, sw)
}

fn build_dual_checkbox_row<F1: Fn(bool) + 'static, F2: Fn(bool) + 'static>(
    title: &str,
    opt1: &str,
    init1: bool,
    opt2: &str,
    init2: bool,
    on_toggle1: F1,
    on_toggle2: F2,
) -> (GtkBox, CheckButton, CheckButton) {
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
    let checks_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .valign(Align::Center)
        .build();

    let make_chk = |lbl: &str, active: bool| -> CheckButton {
        let chk = CheckButton::builder()
            .active(active)
            .css_classes(["menubar-check"])
            .valign(Align::Center)
            .build();
        let inner = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .build();
        inner.append(
            &Label::builder()
                .label(lbl)
                .css_classes(["wifi-row-title"])
                .build(),
        );
        chk.set_child(Some(&inner));
        chk
    };
    let chk1 = make_chk(opt1, init1);
    let chk2 = make_chk(opt2, init2);
    chk1.connect_toggled(move |c| on_toggle1(c.is_active()));
    chk2.connect_toggled(move |c| on_toggle2(c.is_active()));
    checks_box.append(&chk1);
    checks_box.append(&chk2);
    row.append(&checks_box);
    (row, chk1, chk2)
}

fn build_compact_dropdown<F: Fn(usize) + 'static>(
    options: &[&str],
    icons: Option<&[String]>,
    initial_idx: usize,
    on_select: F,
) -> (MenuButton, Rc<dyn Fn(usize)>) {
    let selected = Rc::new(Cell::new(initial_idx.min(options.len().saturating_sub(1))));
    let opts: Vec<String> = options.iter().map(|s| s.to_string()).collect();
    let icon_list: Vec<String> = icons.map(|s| s.to_vec()).unwrap_or_default();
    let cb = Rc::new(on_select);

    let inner = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();
    let leading_img = if let Some(ic) = icon_list.get(selected.get()) {
        let img = Image::builder().icon_name(ic).pixel_size(14).build();
        inner.append(&img);
        Some(img)
    } else {
        None
    };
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
        let img_c = leading_img.clone();
        let opts_c = opts.clone();
        let icons_c = icon_list.clone();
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
                let ic = img_c.clone();
                let ic_name = icons_c.get(idx).cloned();
                let os = opt.clone();
                let cbc = cb_c.clone();
                let rfc = self_ref.clone();
                b.connect_clicked(move |_| {
                    pc.popdown();
                    sc.set(idx);
                    lc.set_label(&os);
                    if let (Some(ref img), Some(ref name)) = (&ic, &ic_name) {
                        img.set_icon_name(Some(name));
                    }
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
        let img_c = leading_img;
        let opts_c = opts;
        let icons_c = icon_list;
        let reb_c = reb_fn;
        Rc::new(move |idx: usize| {
            let clamped = idx.min(opts_c.len().saturating_sub(1));
            sel_c.set(clamped);
            if let Some(txt) = opts_c.get(clamped) {
                lbl_c.set_label(txt);
            }
            if let (Some(ref img), Some(name)) = (&img_c, icons_c.get(clamped)) {
                img.set_icon_name(Some(name));
            }
            reb_c();
        })
    };

    (btn, set_selected)
}

fn build_dropdown_row<F: Fn(usize) + 'static>(
    title: &str,
    subtitle: Option<&str>,
    options: &[&str],
    initial_idx: usize,
    on_select: F,
) -> (GtkBox, Rc<dyn Fn(usize)>) {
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
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    if let Some(sub) = subtitle {
        col.append(
            &Label::builder()
                .label(sub)
                .css_classes(["card-section-sub"])
                .wrap(true)
                .xalign(0.0)
                .build(),
        );
    }
    let (btn, set_selected) = build_compact_dropdown(options, None, initial_idx, on_select);
    row.append(&col);
    row.append(&btn);
    (row, set_selected)
}

fn build_browser_selector_row<F: Fn(usize) + 'static>(
    title: &str,
    options: &[&str],
    icons: &[String],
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
    let (btn, set_selected) = build_compact_dropdown(options, Some(icons), initial_idx, on_select);
    row.append(&btn);
    (row, set_selected)
}

fn open_shortcuts_dialog(parent: &ApplicationWindow, navigate: &Rc<dyn Fn(&str)>) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_dock.dlg_shortcuts_title"))
        .default_width(440)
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
    let entries = [
        (t("settings_dock.sc_mission_control"), "Ctrl + ↑"),
        (t("settings_dock.sc_app_windows"), "Ctrl + ↓"),
        (t("settings_dock.sc_switch_space"), "Ctrl + ← / →"),
        (t("settings_dock.sc_canopy"), t("settings_dock.sc_canopy_keys")),
        (t("settings_dock.sc_window_tiling"), "⌘ + Y"),
        (t("settings_dock.sc_lock_screen"), "Ctrl + ⌘ + Q"),
    ];
    for (idx, (label, keys)) in entries.iter().enumerate() {
        if idx > 0 {
            card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        let r = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(12)
            .css_classes(["wifi-pref-row"])
            .build();
        r.append(
            &Label::builder()
                .label(*label)
                .css_classes(["wifi-row-title"])
                .hexpand(true)
                .xalign(0.0)
                .build(),
        );
        r.append(
            &Label::builder()
                .label(*keys)
                .css_classes(["card-section-sub"])
                .xalign(1.0)
                .build(),
        );
        card.append(&r);
    }
    vbox.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let btn_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let (kb_wrap, kb_btn) = button::pill(t("settings_dock.btn_go_keyboard"), surface::Pill::Soft);
    let dlg_nav = dialog.clone();
    let nav_c = navigate.clone();
    kb_btn.connect_clicked(move |_| {
        crate::close_attached_modal(&dlg_nav);
        nav_c("keyboard");
    });
    let (ok_wrap, ok_btn) = button::pill(t("common.ok"), surface::Pill::Accent);
    let dlg_ok = dialog.clone();
    ok_btn.connect_clicked(move |_| crate::close_attached_modal(&dlg_ok));
    btn_row.append(&kb_wrap);
    btn_row.append(&ok_wrap);
    vbox.append(&btn_row);

    dialog.set_child(Some(&vbox));
    crate::present_attached_modal(&dialog, parent);
}

fn hot_corner_to_idx(action: HotCornerAction) -> usize {
    HOT_CORNER_LABELS
        .iter()
        .position(|(a, _)| *a == action)
        .unwrap_or(0)
}

fn open_hot_corners_dialog(parent: &ApplicationWindow) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_dock.dlg_hot_corners_title"))
        .default_width(460)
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
            .label(t("settings_dock.dlg_hot_corners_desc"))
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );

    let input_cfg = Rc::new(RefCell::new(InputConfig::load()));
    let card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let corner_opts: Vec<&str> = HOT_CORNER_LABELS.iter().map(|(_, k)| t(k)).collect();

    let corners: [(
        &str,
        fn(&InputConfig) -> HotCornerAction,
        fn(&mut InputConfig, HotCornerAction),
    ); 4] = [
        (
            t("settings_dock.corner_top_left"),
            |c| c.hot_corners.top_left,
            |c, a| c.hot_corners.top_left = a,
        ),
        (
            t("settings_dock.corner_top_right"),
            |c| c.hot_corners.top_right,
            |c, a| c.hot_corners.top_right = a,
        ),
        (
            t("settings_dock.corner_bottom_left"),
            |c| c.hot_corners.bottom_left,
            |c, a| c.hot_corners.bottom_left = a,
        ),
        (
            t("settings_dock.corner_bottom_right"),
            |c| c.hot_corners.bottom_right,
            |c, a| c.hot_corners.bottom_right = a,
        ),
    ];

    for (idx, (label, getter, setter)) in corners.into_iter().enumerate() {
        if idx > 0 {
            card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        let initial = hot_corner_to_idx(getter(&input_cfg.borrow()));
        let ic = input_cfg.clone();
        let (row, _) = build_dropdown_row(label, None, &corner_opts, initial, move |sel| {
            let action = HOT_CORNER_LABELS
                .get(sel)
                .map(|(a, _)| *a)
                .unwrap_or(HotCornerAction::None);
            let mut b = ic.borrow_mut();
            setter(&mut b, action);
            b.hot_corners.enabled = b.hot_corners.top_left != HotCornerAction::None
                || b.hot_corners.top_right != HotCornerAction::None
                || b.hot_corners.bottom_left != HotCornerAction::None
                || b.hot_corners.bottom_right != HotCornerAction::None;
            let _ = b.save();
            let _ = IpcClient::send_command(IpcMessage::ReloadInputConfig);
        });
        card.append(&row);
    }

    vbox.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));

    let (ok_wrap, ok_btn) = button::pill(t("common.ok"), surface::Pill::Accent);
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
    fn hot_corner_mapping_roundtrips_all_actions() {
        for (action, _) in HOT_CORNER_LABELS {
            let idx = hot_corner_to_idx(action);
            assert_eq!(HOT_CORNER_LABELS[idx].0, action);
        }
    }
}

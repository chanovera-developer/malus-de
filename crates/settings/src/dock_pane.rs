use malus_de_ui::{button, range, surface};
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, CheckButton, DrawingArea, Label, Orientation, PolicyType, Scale,
    ScrolledWindow,
};
use malus_de_common::apps::index_applications;
use malus_de_common::config::{
    get_default_web_browser_desktop, set_default_web_browser_desktop,
    titlebar_double_click_gtk_action, AppSwitcherStyle, DesktopDockConfig, DesktopIconsConfig,
    DockConfig, DockDisplayLayout, DockPosition, HotCornerAction, HotCornersConfig, InputConfig, MissionKey,
    WallpaperConfig, DOCK_MAX_MAGNIFICATION,
};
use malus_de_common::i18n::{t, tf};
use malus_de_common::shortcuts::{ShortcutAction, ShortcutsConfig};
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use crate::general_pane::make_pending_badge;
use crate::wifi_pane::{WIFI_CARD_SQUIRCLE_RADIUS};

const POSITIONS: [(DockPosition, &str); 3] = [
    (DockPosition::Left, "settings_dock.pos_left"),
    (DockPosition::Bottom, "settings_dock.pos_bottom"),
    (DockPosition::Right, "settings_dock.pos_right"),
];
const GLASS_OPTION_KEYS: [&str; 3] = [
    "settings_dock.glass_refraction",
    "settings_dock.glass_blur",
    "settings_dock.glass_none",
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
    "settings_dock.tabs_always",
    "settings_dock.tabs_fullscreen",
];
const SWITCHER_OPTION_KEYS: [&str; 3] = [
    "settings_dock.switcher_deck",
    "settings_dock.switcher_classic",
    "settings_dock.switcher_row",
];

const HOT_CORNER_LABELS: [(HotCornerAction, &str); 9] = [
    (HotCornerAction::MissionControl, "settings_dock.hc_mission_control"),
    (HotCornerAction::AppWindows, "settings_dock.hc_app_windows"),
    (HotCornerAction::ShowDesktop, "settings_dock.hc_desktop"),
    (HotCornerAction::NotificationCenter, "settings_dock.hc_notif_center"),
    (HotCornerAction::Apps, "settings_dock.hc_apps"),
    (HotCornerAction::QuickNote, "settings_dock.hc_quick_note"),
    (HotCornerAction::DisplaySleep, "settings_dock.hc_display_sleep"),
    (HotCornerAction::LockScreen, "settings_dock.hc_lock_screen"),
    (HotCornerAction::None, "settings_dock.hc_none"),
];
/// Opciones con una línea delante en el menú.
const HOT_CORNER_SEPARATORS: [usize; 5] = [4, 5, 6, 7, 8];

fn localized_options(keys: &[&str]) -> Vec<&'static str> {
    keys.iter().map(|k| t(k)).collect()
}

fn save_dock_and_reload(cfg: &DockConfig) {
    let _ = cfg.save();
    let _ = IpcClient::send_command(IpcMessage::ReloadDockConfig);
}

pub(crate) fn save_desktop_dock_and_reload(cfg: &DesktopDockConfig) {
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

    // Tamaño y Ampliación.
    let initial_size = dock_cfg.borrow().icon_size.clamp(36, 96);
    let size = build_range_col(
        t("settings_dock.size_label"),
        (36.0, 96.0, 2.0),
        f64::from(initial_size),
        &[t("settings_dock.size_small"), t("settings_dock.size_large")],
    );
    size.value.set_label(&format!("{initial_size} px"));
    {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        let lbl = size.value.clone();
        size.slider.connect_value_changed(move |s| {
            let val = s.value().round() as u32;
            lbl.set_label(&format!("{val} px"));
            if sc.get() {
                return;
            }
            let mut b = dc.borrow_mut();
            let extra = b.magnification_max_size.saturating_sub(b.icon_size);
            b.icon_size = val;
            if b.magnification_enabled {
                b.magnification_max_size = val + extra.clamp(8, DOCK_MAX_MAGNIFICATION);
            }
            save_dock_and_reload(&b);
        });
    }
    {
        let sld = size.slider.clone();
        dock_hooks.borrow_mut().push(Box::new(move |c| {
            sld.set_value(f64::from(c.icon_size.clamp(36, 96)));
        }));
    }

    let magnification_of = |c: &DockConfig| -> u32 {
        if c.magnification_enabled {
            c.magnification_max_size.saturating_sub(c.icon_size).clamp(4, DOCK_MAX_MAGNIFICATION)
        } else {
            0
        }
    };
    let magnification_text = |extra: u32| -> String {
        if extra == 0 { String::new() } else { format!("+{extra} px") }
    };
    let initial_mag = magnification_of(&dock_cfg.borrow());
    let mag = build_range_col(
        t("settings_dock.magnification_label"),
        (0.0, f64::from(DOCK_MAX_MAGNIFICATION), 2.0),
        f64::from(initial_mag),
        &[t("settings_dock.mag_off"), t("settings_dock.mag_small"), t("settings_dock.mag_large")],
    );
    mag.value.set_label(&magnification_text(initial_mag));
    {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        let lbl = mag.value.clone();
        mag.slider.connect_value_changed(move |s| {
            let extra = s.value().round() as u32;
            lbl.set_label(&magnification_text(extra));
            if sc.get() {
                return;
            }
            let mut b = dc.borrow_mut();
            b.magnification_enabled = extra > 0;
            if extra > 0 {
                b.magnification_max_size = b.icon_size + extra;
            }
            save_dock_and_reload(&b);
        });
    }
    {
        let sld = mag.slider.clone();
        dock_hooks.borrow_mut().push(Box::new(move |c| sld.set_value(f64::from(magnification_of(c)))));
    }
    let size_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    size_card.append(&build_range_pair(&size.column, &mag.column));
    pane.append(&surface::section_card(&size_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // Aspecto: transparencia, esquinas, cristal y separación del borde.
    let look_card = GtkBox::builder().orientation(Orientation::Vertical).build();

    // El rango va de transparente a sólido, igual que el de los widgets del Centro de Control.
    let opacity = build_range_col(
        t("settings_dock.bg_transparency_label"),
        (0.0, 0.95, 0.01),
        f64::from(dock_cfg.borrow().clamped_background_opacity()),
        &[t("settings_dock.bg_transparency_clear"), t("settings_dock.bg_transparency_solid")],
    );
    {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        opacity.slider.connect_value_changed(move |s| {
            if sc.get() {
                return;
            }
            let mut b = dc.borrow_mut();
            b.background_opacity = s.value() as f32;
            save_dock_and_reload(&b);
        });
    }
    {
        let sld = opacity.slider.clone();
        dock_hooks
            .borrow_mut()
            .push(Box::new(move |c| sld.set_value(f64::from(c.clamped_background_opacity()))));
    }

    // Radio de las esquinas, con las de arriba y las de abajo por separado al desplegarlo.
    let corners_of = |c: &DockConfig| -> (f64, f64) {
        let (top, bottom) = c.dock_corner_radii();
        (f64::from(top.round().clamp(0.0, 52.0)), f64::from(bottom.round().clamp(0.0, 52.0)))
    };
    let corners_text = |top: f64, bottom: f64| -> String {
        if (top - bottom).abs() < 0.5 {
            format!("{top:.0} px")
        } else {
            format!("{top:.0} / {bottom:.0} px")
        }
    };
    let (initial_top, initial_bottom) = corners_of(&dock_cfg.borrow());
    let corners_range = |label: &str, value: f64, ends: &[&str]| build_range_col(label, (0.0, 52.0, 1.0), value, ends);
    let radius = corners_range(
        t("settings_dock.corner_radius_label"),
        ((initial_top + initial_bottom) * 0.5).round(),
        &[t("settings_dock.corner_radius_square"), t("settings_dock.corner_radius_round")],
    );
    radius.value.set_label(&corners_text(initial_top, initial_bottom));
    let top_corners = corners_range(t("settings_dock.corner_radius_top_label"), initial_top, &[]);
    let bottom_corners = corners_range(t("settings_dock.corner_radius_bottom_label"), initial_bottom, &[]);
    top_corners.value.set_label(&corners_text(initial_top, initial_top));
    bottom_corners.value.set_label(&corners_text(initial_bottom, initial_bottom));
    let split_corners = initial_top != initial_bottom;
    let corners_row = build_range_pair(&top_corners.column, &bottom_corners.column);
    let corners_revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .transition_duration(180)
        .reveal_child(split_corners)
        .child(&corners_row)
        .build();
    let expand_btn = gtk4::Button::builder()
        .child(
            &gtk4::Image::builder()
                .icon_name("go-next-symbolic")
                .pixel_size(12)
                .css_classes(["dock-radius-chevron"])
                .build(),
        )
        .tooltip_text(t("settings_dock.corner_radius_expand_tip"))
        .css_classes(["flat", "dock-radius-expand-btn"])
        .valign(Align::Center)
        .build();
    if split_corners {
        expand_btn.add_css_class("expanded");
    }
    radius.header.append(&expand_btn);
    {
        let rev = corners_revealer.clone();
        expand_btn.connect_clicked(move |btn| {
            let next = !rev.reveals_child();
            rev.set_reveal_child(next);
            if next {
                btn.add_css_class("expanded");
            } else {
                btn.remove_css_class("expanded");
            }
        });
    }
    // Guarda las dos esquinas y pone al día los tres rangos.
    let apply_corners: Rc<dyn Fn(f64, f64)> = {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        let (main, main_lbl) = (radius.slider.clone(), radius.value.clone());
        let (top_sld, top_lbl) = (top_corners.slider.clone(), top_corners.value.clone());
        let (bottom_sld, bottom_lbl) = (bottom_corners.slider.clone(), bottom_corners.value.clone());
        Rc::new(move |top, bottom| {
            let was_syncing = sc.replace(true);
            main.set_value(((top + bottom) * 0.5).round());
            top_sld.set_value(top);
            bottom_sld.set_value(bottom);
            sc.set(was_syncing);
            main_lbl.set_label(&corners_text(top, bottom));
            top_lbl.set_label(&corners_text(top, top));
            bottom_lbl.set_label(&corners_text(bottom, bottom));
            if was_syncing {
                return;
            }
            let mut b = dc.borrow_mut();
            if top == bottom {
                b.corner_radius = top as u32;
            }
            b.corner_radius_top = Some(top as u32);
            b.corner_radius_bottom = Some(bottom as u32);
            save_dock_and_reload(&b);
        })
    };
    for (slider, corners) in [
        (&radius.slider, None),
        (&top_corners.slider, Some((None, Some(bottom_corners.slider.clone())))),
        (&bottom_corners.slider, Some((Some(top_corners.slider.clone()), None))),
    ] {
        let sc = syncing.clone();
        let apply = Rc::downgrade(&apply_corners);
        slider.connect_value_changed(move |s| {
            let Some(apply) = apply.upgrade().filter(|_| !sc.get()) else { return };
            let value = s.value().round();
            let other = |slider: &Option<Scale>| slider.as_ref().map_or(value, |o| o.value().round());
            match &corners {
                None => apply(value, value),
                Some((top, bottom)) => apply(other(top), other(bottom)),
            }
        });
    }
    dock_hooks.borrow_mut().push(Box::new(move |c| {
        let (top, bottom) = corners_of(c);
        apply_corners(top, bottom);
    }));
    look_card.append(&build_range_pair(&opacity.column, &radius.column));
    look_card.append(&corners_revealer);
    look_card.append(&hairline());

    // Cristal: refracción (con la intensidad de su lente), desenfoque o nada.
    let lens = build_range_col(
        t("settings_dock.refraction_intensity_label"),
        (10.0, 150.0, 5.0),
        lens_percent(&dock_cfg.borrow()),
        &[t("settings_dock.refraction_intensity_subtle"), t("settings_dock.refraction_intensity_strong")],
    );
    {
        let dc = dock_cfg.clone();
        let sc = syncing.clone();
        lens.slider.connect_value_changed(move |s| {
            if sc.get() {
                return;
            }
            let mut b = dc.borrow_mut();
            b.refraction_intensity = (s.value().round() / 100.0) as f32;
            save_dock_and_reload(&b);
        });
    }
    lens.column.add_css_class("wifi-pref-row");
    lens.column.add_css_class("dock-sliders-row");
    let lens_revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .reveal_child(dock_cfg.borrow().effective_refraction_enabled())
        .child(&lens.column)
        .build();
    let glass_opts = localized_options(&GLASS_OPTION_KEYS);
    let (glass_row, set_glass) =
        build_dropdown_row(t("settings_dock.glass_label"), None, &glass_opts, glass_to_idx(&dock_cfg.borrow()), {
            let dc = dock_cfg.clone();
            let sc = syncing.clone();
            let rev = lens_revealer.clone();
            move |idx| {
                rev.set_reveal_child(idx == 0);
                if sc.get() {
                    return;
                }
                let mut b = dc.borrow_mut();
                b.refraction_enabled = idx == 0;
                b.blur_enabled = idx == 1;
                save_dock_and_reload(&b);
            }
        });
    {
        let rev = lens_revealer.clone();
        let sld = lens.slider.clone();
        dock_hooks.borrow_mut().push(Box::new(move |c| {
            set_glass(glass_to_idx(c));
            rev.set_reveal_child(c.effective_refraction_enabled());
            sld.set_value(lens_percent(c));
        }));
    }
    look_card.append(&glass_row);
    look_card.append(&lens_revealer);
    look_card.append(&hairline());

    // Sin el margen flotante, como en el Mac OS X clásico.
    let (flush_edge_row, flush_edge_sw) = build_switch_row(
        t("settings_dock.flush_edge_label"),
        Some(t("settings_dock.flush_edge_sub")),
        dock_cfg.borrow().floating_gap == 0,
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
    look_card.append(&flush_edge_row);
    pane.append(&surface::section_card(&look_card, WIFI_CARD_SQUIRCLE_RADIUS));

    let dock_card1 = GtkBox::builder().orientation(Orientation::Vertical).build();

    // Posición del Dock
    let pos_idx = position_to_idx(dock_cfg.borrow().position);
    let pos_opts = POSITIONS.map(|(_, key)| t(key));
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
                b.position = position_from_idx(idx);
                save_dock_and_reload(&b);
            }
        },
    );
    dock_hooks
        .borrow_mut()
        .push(Box::new(move |c| set_pos(position_to_idx(c.position))));
    dock_card1.append(&pos_row);
    dock_card1.append(&hairline());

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
    dock_card1.append(&hairline());

    // Doble clic en barra de título
    let dbl_opts = localized_options(&DBLCLICK_OPTION_KEYS);
    let (dbl_row, set_dbl) = build_separated_dropdown_row(
        t("settings_dock.dblclick_label"),
        &dbl_opts,
        &[2],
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
    dock_card1.append(&hairline());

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
    dock_card1.append(&hairline());

    // Selector de aplicaciones (Alt+Tab)
    let sw_idx = match dock_cfg.borrow().app_switcher_style {
        AppSwitcherStyle::Deck => 0,
        AppSwitcherStyle::Classic => 1,
        AppSwitcherStyle::Row => 2,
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
                b.app_switcher_style = match idx {
                    1 => AppSwitcherStyle::Classic,
                    2 => AppSwitcherStyle::Row,
                    _ => AppSwitcherStyle::Deck,
                };
                save_dock_and_reload(&b);
            }
        },
    );
    dock_hooks.borrow_mut().push(Box::new(move |c| {
        set_switcher(match c.app_switcher_style {
            AppSwitcherStyle::Deck => 0,
            AppSwitcherStyle::Classic => 1,
            AppSwitcherStyle::Row => 2,
        });
    }));
    dock_card1.append(&switcher_row);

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
            dock_card2.append(&hairline());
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
    desk_card1.append(&show_items_row);
    desk_card1.append(&hairline());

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
    desk_card2.append(&sm_row);
    desk_card2.append(&hairline());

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
    desk_card2.append(&hairline());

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
    pane.append(
        &Label::builder()
            .label(t("settings_dock.section_widgets"))
            .css_classes(["wifi-section-title"])
            .xalign(0.0)
            .margin_top(6)
            .build(),
    );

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
    widgets_card.append(&hairline());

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
    win_card1.append(&tabs_row);
    win_card1.append(&hairline());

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
    win_card1.append(&hairline());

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
            win_card2.append(&hairline());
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
        win_card2.append(&row);
    }
    pane.append(&surface::section_card(&win_card2, WIFI_CARD_SQUIRCLE_RADIUS));

    // Ventanas Card 3: efectos
    let effects_card = GtkBox::builder().orientation(Orientation::Vertical).build();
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
    effects_card.append(&black_hole_row);
    effects_card.append(&hairline());

    // Efecto Gelatina en las ventanas y, con él puesto, su intensidad
    let jelly_strength = build_range_col(
        t("settings_dock.jelly_strength_label"),
        (0.0, 100.0, 1.0),
        f64::from(dd_cfg.borrow().jelly_windows_strength),
        &[t("settings_dock.jelly_strength_soft"), t("settings_dock.jelly_strength_wild")],
    );
    jelly_strength.column.add_css_class("wifi-pref-row");
    jelly_strength.column.add_css_class("dock-sliders-row");
    let jelly_slider = jelly_strength.slider;
    jelly_slider.connect_value_changed({
        let dd = dd_cfg.clone();
        let sc = syncing.clone();
        move |s| {
            let strength = s.value().round() as u8;
            if sc.get() || dd.borrow().jelly_windows_strength == strength {
                return;
            }
            let mut b = dd.borrow_mut();
            b.jelly_windows_strength = strength;
            save_desktop_dock_and_reload(&b);
        }
    });
    let jelly_revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .reveal_child(dd_cfg.borrow().jelly_windows)
        .child(&jelly_strength.column)
        .build();
    let (jelly_row, jelly_sw) = build_switch_row(t("settings_dock.jelly_label"), None, dd_cfg.borrow().jelly_windows, {
        let dd = dd_cfg.clone();
        let sc = syncing.clone();
        let revealer = jelly_revealer.clone();
        move |active| {
            revealer.set_reveal_child(active);
            if sc.get() {
                return;
            }
            let mut b = dd.borrow_mut();
            b.jelly_windows = active;
            save_desktop_dock_and_reload(&b);
        }
    });
    dd_hooks.borrow_mut().push(Box::new(move |c| {
        jelly_sw.set_active(c.jelly_windows);
        jelly_slider.set_value(f64::from(c.jelly_windows_strength));
    }));
    effects_card.append(&jelly_row);
    effects_card.append(&jelly_revealer);
    pane.append(&surface::section_card(&effects_card, WIFI_CARD_SQUIRCLE_RADIUS));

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
            mc_card.append(&hairline());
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
        if idx == 3 {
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
    let (help_wrap, _) = button::help(t("settings_dock.help_tooltip"));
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

    // Sincronizar en vivo con el menú contextual del Dock (`dock.toml`) y con el botón Organizador
    // visual del Centro de Control (`desktop-dock.toml`)
    for (key, path) in [
        ("malus-dock-cfg-monitor", DockConfig::config_path()),
        ("malus-desktop-dock-cfg-monitor", DesktopDockConfig::config_path()),
    ] {
        let file = gio::File::for_path(path);
        let Ok(monitor) = file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        else {
            continue;
        };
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
            scrolled.set_data(key, monitor);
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
                    .label(tf(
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

            let pos_opts = POSITIONS.map(|(_, key)| t(key));
            let (pos_row, set_pos) = build_dropdown_row(
                t("settings_dock.position_label"),
                None,
                &pos_opts,
                position_to_idx(layout.position),
                {
                    let update = update.clone();
                    move |idx| {
                        update(&|l| l.position = position_from_idx(idx))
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
            card.append(&hairline());
            card.append(&mag_row);
            card.append(&hairline());
            card.append(&hide_row);
            container.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));
        }
    })
}

fn hairline() -> GtkBox {
    GtkBox::builder().css_classes(["wifi-hairline-sep"]).build()
}

/// Un rango con su nombre y su valor encima y lo que hay en cada extremo debajo.
struct RangeCol {
    column: GtkBox,
    header: GtkBox,
    value: Label,
    slider: Scale,
}

/// `ends` son los rótulos de debajo: el último va a la derecha y los demás, seguidos, a la izquierda.
fn build_range_col(title: &str, (min, max, step): (f64, f64, f64), initial: f64, ends: &[&str]) -> RangeCol {
    let column = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["dock-range-col"])
        .build();
    let header = GtkBox::builder().orientation(Orientation::Horizontal).spacing(6).build();
    header.append(
        &Label::builder()
            .label(title)
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    let value = Label::builder().css_classes(["dock-range-value"]).xalign(1.0).build();
    header.append(&value);
    let slider = range::new(min, max, step);
    slider.add_css_class("dock-range-slider");
    slider.set_hexpand(true);
    range::add_marks(&slider, &[(min, None), ((min + max) / 2.0, None), (max, None)]);
    slider.set_value(initial);
    column.append(&header);
    column.append(&slider);
    if let Some((last, first)) = ends.split_last() {
        let marks = GtkBox::builder().spacing(14).css_classes(["dock-range-marks"]).build();
        for text in first {
            marks.append(&Label::builder().label(*text).css_classes(["dock-range-mark-label"]).build());
        }
        marks.append(
            &Label::builder()
                .label(*last)
                .halign(Align::End)
                .hexpand(true)
                .css_classes(["dock-range-mark-label"])
                .build(),
        );
        column.append(&marks);
    }
    RangeCol { column, header, value, slider }
}

/// Fila con dos rangos, uno al lado del otro.
fn build_range_pair(left: &GtkBox, right: &GtkBox) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(36)
        .homogeneous(true)
        .css_classes(["wifi-pref-row", "dock-sliders-row"])
        .build();
    row.append(left);
    row.append(right);
    row
}

fn lens_percent(cfg: &DockConfig) -> f64 {
    f64::from((cfg.clamped_refraction_intensity() * 100.0).round())
}

fn glass_to_idx(cfg: &DockConfig) -> usize {
    if cfg.effective_refraction_enabled() {
        0
    } else if cfg.effective_blur_enabled() {
        1
    } else {
        2
    }
}

fn position_to_idx(pos: DockPosition) -> usize {
    POSITIONS.iter().position(|(p, _)| *p == pos).unwrap_or(1)
}

fn position_from_idx(idx: usize) -> DockPosition {
    POSITIONS.get(idx).map_or(DockPosition::Bottom, |(p, _)| *p)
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

fn build_dropdown_row<F: Fn(usize) + 'static>(
    title: &str,
    subtitle: Option<&str>,
    options: &[&str],
    initial_idx: usize,
    on_select: F,
) -> (GtkBox, Rc<dyn Fn(usize)>) {
    build_select_row(title, subtitle, options, &[], initial_idx, on_select)
}

/// [`build_dropdown_row`] con una línea en el menú antes de cada opción de `separators`.
fn build_separated_dropdown_row<F: Fn(usize) + 'static>(
    title: &str,
    options: &[&str],
    separators: &[usize],
    initial_idx: usize,
    on_select: F,
) -> (GtkBox, Rc<dyn Fn(usize)>) {
    build_select_row(title, None, options, separators, initial_idx, on_select)
}

fn build_select_row<F: Fn(usize) + 'static>(
    title: &str,
    subtitle: Option<&str>,
    options: &[&str],
    separators: &[usize],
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
    let (btn, set_selected) = crate::select_row::separated(options, separators, initial_idx, on_select);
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
    let (btn, set_selected) = crate::select_row::with_icons(options, icons, initial_idx, on_select);
    row.append(&btn);
    (row, set_selected)
}

/// Contenido de un diálogo de la sección, con su explicación arriba.
fn dialog_body(description: &str) -> GtkBox {
    let body = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();
    body.append(
        &Label::builder()
            .label(description)
            .css_classes(["card-section-sub"])
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    body
}

/// Rótulo de `key` en el menú; el de la combinación de siempre es `default`.
pub(crate) fn mission_key_label(key: MissionKey, default: &str) -> String {
    let side = |text: &str, name: &str| tf(text, &[("key", t(name))]);
    let (left, right) = ("settings_dock.key_left", "settings_dock.key_right");
    match key {
        MissionKey::Default => default.to_string(),
        MissionKey::RightShift => side(right, "settings_dock.key_shift"),
        MissionKey::RightControl => side(right, "settings_dock.key_control"),
        MissionKey::RightOption => side(right, "settings_dock.key_option"),
        MissionKey::RightCommand => side(right, "settings_dock.key_command"),
        MissionKey::LeftShift => side(left, "settings_dock.key_shift"),
        MissionKey::LeftControl => side(left, "settings_dock.key_control"),
        MissionKey::LeftOption => side(left, "settings_dock.key_option"),
        MissionKey::LeftCommand => side(left, "settings_dock.key_command"),
        MissionKey::None => "—".to_string(),
        function => format!("F{}", function.function_number().unwrap_or_default()),
    }
}

fn open_shortcuts_dialog(parent: &ApplicationWindow, navigate: &Rc<dyn Fn(&str)>) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_dock.dlg_shortcuts_title"))
        .default_width(460)
        .build();
    crate::attach_modal_scrim(&dialog, parent);
    let vbox = dialog_body(t("settings_dock.dlg_shortcuts_desc"));

    // Las que se pueden cambiar.
    let use_super = InputConfig::load().use_super_as_command;
    let shortcuts = ShortcutsConfig::load();
    let keys_of = |action: ShortcutAction| {
        shortcuts.active_combo(action, use_super).map_or_else(|| "—".to_string(), |combo| combo.spelled_out())
    };
    let cfg = Rc::new(RefCell::new(DesktopDockConfig::load()));
    let keys_card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let keys: [(&str, ShortcutAction, fn(&mut DesktopDockConfig) -> &mut MissionKey); 3] = [
        (
            "settings_dock.sc_mission_control",
            ShortcutAction::MissionControl,
            |c| &mut c.mission_control_key,
        ),
        (
            "settings_dock.sc_app_windows",
            ShortcutAction::AppWindows,
            |c| &mut c.app_windows_key,
        ),
        (
            "settings_dock.sc_show_desktop",
            ShortcutAction::ShowDesktop,
            |c| &mut c.show_desktop_key,
        ),
    ];
    for (idx, (title, action, field)) in keys.into_iter().enumerate() {
        if idx > 0 {
            keys_card.append(&hairline());
        }
        let default = keys_of(action);
        let labels: Vec<String> = MissionKey::ALL.into_iter().map(|k| mission_key_label(k, &default)).collect();
        let options: Vec<&str> = labels.iter().map(String::as_str).collect();
        let separators = [MissionKey::F1, MissionKey::RightShift, MissionKey::LeftShift, MissionKey::None];
        let initial = field(&mut cfg.borrow_mut()).index();
        let cfg = cfg.clone();
        let (row, _) =
            build_separated_dropdown_row(t(title), &options, &separators.map(MissionKey::index), initial, move |idx| {
                // Se relee: el resto de la sección pudo cambiar con el diálogo abierto.
                let mut b = cfg.borrow_mut();
                *b = DesktopDockConfig::load();
                *field(&mut b) = MissionKey::ALL[idx];
                save_desktop_dock_and_reload(&b);
            });
        keys_card.append(&row);
    }
    vbox.append(&surface::section_card(&keys_card, WIFI_CARD_SQUIRCLE_RADIUS));

    // Las que se cambian en Teclado.
    let card = GtkBox::builder().orientation(Orientation::Vertical).build();
    let entries = [
        (t("settings_dock.sc_switch_space"), format!("{} / {}", keys_of(ShortcutAction::SpaceLeft), keys_of(ShortcutAction::SpaceRight))),
        (t("settings_dock.sc_canopy"), keys_of(ShortcutAction::Canopy)),
        (t("settings_dock.sc_window_tiling"), keys_of(ShortcutAction::AutoTiling)),
        (t("settings_dock.sc_lock_screen"), keys_of(ShortcutAction::Lock)),
    ];
    for (idx, (label, keys)) in entries.iter().enumerate() {
        if idx > 0 {
            card.append(&hairline());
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
        r.append(&Label::builder().label(keys).css_classes(["card-section-sub"]).xalign(1.0).build());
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
        .unwrap_or(HOT_CORNER_LABELS.len() - 1)
}

/// La pantalla en miniatura, con su fondo y una marca en cada esquina.
fn build_screen_preview() -> DrawingArea {
    let screen = DrawingArea::builder()
        .content_width(168)
        .content_height(104)
        .valign(Align::Center)
        .build();
    let wallpaper = WallpaperConfig::load();
    screen.set_draw_func(move |area, cr, width, height| {
        const RADIUS: f64 = 8.0;
        const MARK: f64 = 15.0;
        const INSET: f64 = 5.0;
        let (w, h) = (f64::from(width), f64::from(height));
        let _ = cr.save();
        crate::squircle_path(cr, w, h, RADIUS);
        cr.clip();
        crate::wallpaper_pane::draw_wallpaper(area, cr, w, h, &wallpaper);
        let _ = cr.restore();
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.92);
        for (x, y, dx, dy) in [
            (INSET, INSET, MARK, MARK),
            (w - INSET, INSET, -MARK, MARK),
            (INSET, h - INSET, MARK, -MARK),
            (w - INSET, h - INSET, -MARK, -MARK),
        ] {
            cr.move_to(x, y);
            cr.line_to(x + dx, y);
            cr.line_to(x, y + dy);
            cr.close_path();
        }
        let _ = cr.fill();
        let _ = cr.save();
        cr.translate(0.5, 0.5);
        crate::squircle_path(cr, w - 1.0, h - 1.0, RADIUS);
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.16);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let _ = cr.restore();
    });
    screen
}

fn open_hot_corners_dialog(parent: &ApplicationWindow) {
    let dialog = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .title(t("settings_dock.dlg_hot_corners_title"))
        .default_width(640)
        .build();
    crate::attach_modal_scrim(&dialog, parent);
    let vbox = dialog_body(t("settings_dock.dlg_hot_corners_desc"));

    // Un selector en cada esquina de la pantalla en miniatura.
    let grid = gtk4::Grid::builder()
        .column_spacing(16)
        .row_spacing(40)
        .css_classes(["wifi-pref-row", "dock-sliders-row"])
        .build();
    grid.attach(&build_screen_preview(), 1, 0, 1, 2);
    let options: Vec<&str> = HOT_CORNER_LABELS.iter().map(|(_, k)| t(k)).collect();
    let corners: [(&str, i32, i32, fn(&mut HotCornersConfig) -> &mut HotCornerAction); 4] = [
        ("settings_dock.corner_top_left", 0, 0, |c| &mut c.top_left),
        ("settings_dock.corner_top_right", 2, 0, |c| &mut c.top_right),
        ("settings_dock.corner_bottom_left", 0, 1, |c| &mut c.bottom_left),
        ("settings_dock.corner_bottom_right", 2, 1, |c| &mut c.bottom_right),
    ];
    let side = gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal);
    let mut input_cfg = InputConfig::load();
    for (name, column, row, field) in corners {
        let initial = hot_corner_to_idx(*field(&mut input_cfg.hot_corners));
        let select = crate::select_row::wide(&options, &HOT_CORNER_SEPARATORS, initial, move |idx| {
            let mut cfg = InputConfig::load();
            *field(&mut cfg.hot_corners) = HOT_CORNER_LABELS[idx].0;
            let c = &mut cfg.hot_corners;
            c.enabled = [c.top_left, c.top_right, c.bottom_left, c.bottom_right]
                .into_iter()
                .any(|action| action != HotCornerAction::None);
            let _ = cfg.save();
            let _ = IpcClient::send_command(IpcMessage::ReloadInputConfig);
        });
        select.set_tooltip_text(Some(t(name)));
        select.set_valign(if row == 0 { Align::Start } else { Align::End });
        side.add_widget(&select);
        grid.attach(&select, column, row, 1, 1);
    }
    vbox.append(&surface::section_card(&grid, WIFI_CARD_SQUIRCLE_RADIUS));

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

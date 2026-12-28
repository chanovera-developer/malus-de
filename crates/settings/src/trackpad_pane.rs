//! Ajustes > Trackpad: tres pestañas de opciones y, encima, la vista previa animada del gesto de la fila
//! por la que pasa el puntero ([`crate::gesture_preview`]).

use malus_de_ui::{button, list, segmented, surface};
use gtk4::prelude::*;
use malus_de_common::i18n::t;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, Label, Orientation,
    Stack, StackTransitionType, Window,
};
use malus_de_common::config::{InputConfig, TrackpadPrefsConfig};
use std::process::Command;
use std::rc::Rc;

use crate::gesture_pane::{help, pending, reload_input, slider_idx_to_speed, speed_to_slider_idx, Choices, DemoOf, Pane, CURSOR_SPEEDS};
use crate::gesture_preview::{Corner, Demo};
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;

pub const TRACKPAD_PANEL_ID: &str = "trackpad";

const LOOKUP_OPTIONS: &[&str] = &[
    "settings_trackpad.opt_off",
    "settings_trackpad.lookup_force_1",
    "settings_trackpad.lookup_tap_3",
];

const SECONDARY_CLICK_OPTIONS: &[&str] = &[
    "settings_trackpad.opt_off",
    "settings_trackpad.sec_click_2_fingers",
    "settings_trackpad.sec_click_bottom_right",
    "settings_trackpad.sec_click_bottom_left",
];

const SWIPE_PAGES_OPTIONS: &[&str] = &[
    "settings_trackpad.opt_off",
    "settings_trackpad.swipe_pages_2",
    "settings_trackpad.swipe_pages_3",
    "settings_trackpad.swipe_pages_2_or_3",
];

const SWIPE_SPACES_OPTIONS: &[&str] = &[
    "settings_trackpad.opt_off",
    "settings_trackpad.swipe_spaces_3",
    "settings_trackpad.swipe_spaces_4",
];

const MISSION_CONTROL_OPTIONS: &[&str] = &[
    "settings_trackpad.opt_off",
    "settings_trackpad.mission_up_3",
    "settings_trackpad.mission_up_4",
];

const APP_EXPOSE_OPTIONS: &[&str] = &[
    "settings_trackpad.opt_off",
    "settings_trackpad.expose_down_3",
    "settings_trackpad.expose_down_4",
];

fn secondary_click_to_idx(mode: &str) -> u32 {
    match mode {
        "off" => 0,
        "bottom_right" => 2,
        "bottom_left" => 3,
        _ => 1,
    }
}

fn idx_to_secondary_click(idx: u32) -> &'static str {
    match idx {
        0 => "off",
        2 => "bottom_right",
        3 => "bottom_left",
        _ => "two_fingers",
    }
}

fn fingers_to_dropdown_idx(fingers: u8) -> u32 {
    match fingers {
        3 => 1,
        4 => 2,
        _ => 0,
    }
}

fn dropdown_idx_to_fingers(idx: u32) -> u8 {
    match idx {
        1 => 3,
        2 => 4,
        _ => 0,
    }
}

fn sync_gsettings_touchpad(cfg: &InputConfig) {
    let Some(source) = gtk4::gio::SettingsSchemaSource::default() else {
        return;
    };
    let schema = "org.gnome.desktop.peripherals.touchpad";
    if source.lookup(schema, true).is_none() {
        return;
    }
    let gs = gtk4::gio::Settings::new(schema);
    let _ = gs.set_double("speed", cfg.trackpad_speed.clamp(-1.0, 1.0));
    let _ = gs.set_boolean("tap-to-click", cfg.trackpad_tap_to_click);
    let _ = gs.set_boolean("disable-while-typing", cfg.trackpad_disable_while_typing);
    let _ = gs.set_boolean("natural-scroll", cfg.natural_scrolling);
    let click_method = match cfg.trackpad_secondary_click.as_str() {
        "bottom_right" | "bottom_left" => "areas",
        "off" => "none",
        _ => "fingers",
    };
    let _ = gs.set_string("click-method", click_method);
}

fn probe_bluetooth_devices() -> Vec<String> {
    let Ok(out) = Command::new("bluetoothctl").arg("devices").output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("Device ")?;
            let mut parts = rest.splitn(2, ' ');
            let mac = parts.next()?.trim();
            let name = parts.next().unwrap_or(mac).trim();
            if name.is_empty() {
                None
            } else {
                Some(format!("{name}  ({mac})"))
            }
        })
        .collect()
}

fn open_bluetooth_trackpad_modal(parent: &ApplicationWindow) {
    let dialog = Window::builder()
        .title(t("settings_trackpad.bt_modal_title"))
        .transient_for(parent)
        .modal(true)
        .default_width(430)
        .resizable(false)
        .build();

    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(14)
        .margin_top(20)
        .margin_bottom(18)
        .margin_start(22)
        .margin_end(22)
        .build();

    let title = Label::builder()
        .label(t("settings_trackpad.bt_modal_title"))
        .halign(Align::Start)
        .css_classes(["title-3"])
        .build();
    root.append(&title);

    let desc = Label::builder()
        .label(
            t("settings_trackpad.bt_modal_desc"),
        )
        .halign(Align::Start)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["card-section-sub"])
        .build();
    root.append(&desc);

    let list_card_inner = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();

    let status_lbl = Label::builder()
        .label(t("settings_trackpad.bt_searching"))
        .halign(Align::Start)
        .wrap(true)
        .xalign(0.0)
        .css_classes(["card-section-sub"])
        .build();
    list_card_inner.append(&status_lbl);

    let list_card = surface::section_card(&list_card_inner, WIFI_CARD_SQUIRCLE_RADIUS);
    root.append(&list_card);

    let btn_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .halign(Align::End)
        .margin_top(4)
        .build();

    let (close_wrap, close_btn) = button::pill(t("settings_trackpad.cancel_btn"), surface::Pill::Soft);
    let open_bt_btn = Button::builder()
        .label(t("settings_trackpad.open_bluetooth_btn"))
        .css_classes(["suggested-action"])
        .build();
    btn_row.append(&close_wrap);
    btn_row.append(&open_bt_btn);
    root.append(&btn_row);

    dialog.set_child(Some(&root));

    let dlg_c = dialog.clone();
    close_btn.connect_clicked(move |_| {
        crate::close_attached_modal(&dlg_c);
    });

    let dlg_bt = dialog.clone();
    open_bt_btn.connect_clicked(move |_| {
        crate::close_attached_modal(&dlg_bt);
        crate::navigate_to_panel("bluetooth");
    });

    let inner_c = list_card_inner.clone();
    let status_c = status_lbl.clone();
    glib::MainContext::default().spawn_local(async move {
        let Ok(devices) = gtk4::gio::spawn_blocking(probe_bluetooth_devices).await else {
            return;
        };
        if devices.is_empty() {
            status_c.set_label(
                t("settings_trackpad.bt_none_found"),
            );
            return;
        }
        status_c.set_label(t("settings_trackpad.bt_known_devices"));
        for dev in devices.into_iter().take(5) {
            let item = Label::builder()
                .label(&format!("• {dev}"))
                .halign(Align::Start)
                .wrap(true)
                .xalign(0.0)
                .css_classes(["wifi-row-title"])
                .build();
            inner_c.append(&item);
        }
    });

    crate::present_attached_modal(&dialog, parent);
}

/// Lo que se elige en la sección: `input.toml` y `trackpad.toml`.
struct Config {
    input: InputConfig,
    prefs: TrackpadPrefsConfig,
}

impl Choices for Config {
    fn load() -> Self {
        Self { input: InputConfig::load(), prefs: TrackpadPrefsConfig::load() }
    }

    fn save(&self) {
        let _ = self.prefs.save();
        let _ = self.input.save();
        sync_gsettings_touchpad(&self.input);
        reload_input();
    }
}

fn secondary_corner(config: &Config) -> Corner {
    match config.input.trackpad_secondary_click.as_str() {
        "bottom_right" => Corner::BottomRight,
        "bottom_left" => Corner::BottomLeft,
        _ => Corner::TwoFingers,
    }
}

/// Dedos que enseña la vista previa: con la opción desactivada, los de costumbre.
fn shown_fingers(fingers: u8) -> u8 {
    if fingers == 0 { 3 } else { fingers }
}

/// Pasar página y cambiar de espacio son el mismo movimiento: no pueden compartir los tres dedos. Cede el
/// que no se acaba de elegir, como en macOS.
fn choose_pages(config: &mut Config, index: u32) {
    config.prefs.swipe_pages_idx = index.min(3) as u8;
    if index >= 2 && config.input.trackpad_swipe_spaces_fingers == 3 {
        config.input.trackpad_swipe_spaces_fingers = 4;
    }
}

fn choose_spaces(config: &mut Config, index: u32) {
    config.input.trackpad_swipe_spaces_fingers = dropdown_idx_to_fingers(index);
    if index == 1 && config.prefs.swipe_pages_idx >= 2 {
        config.prefs.swipe_pages_idx = 1;
    }
}

fn look_up_demo(config: &Config) -> Demo {
    if config.prefs.lookup_data_detectors_idx == 2 { Demo::LookUpTap } else { Demo::ForceClick }
}

fn scroll_demo(config: &Config) -> Demo {
    Demo::Scroll(config.input.natural_scrolling)
}

fn pages_demo(config: &Config) -> Demo {
    Demo::Pages(if config.prefs.swipe_pages_idx == 2 { 3 } else { 2 })
}

pub fn create_trackpad_pane(parent: &ApplicationWindow) -> (GtkBox, Rc<dyn Fn()>) {
    let pane = Pane::<Config>::new(Demo::ForceClick);
    let container = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).css_classes(["wifi-content-pane"]).valign(Align::Start).build();
    if let Some(area) = pane.preview_area() {
        container.append(area);
    }

    // ---- Señalamiento y clic ----
    let speed = pane.range_row(
        t("settings_trackpad.tracking_speed"),
        CURSOR_SPEEDS.len() - 1,
        &["settings_trackpad.slow", "settings_trackpad.fast"],
        |c| speed_to_slider_idx(c.input.trackpad_speed),
        |c, index| c.input.trackpad_speed = slider_idx_to_speed(index),
    );
    let firmness = pending(pane.range_row(
        t("settings_trackpad.click_title"),
        2,
        &["settings_trackpad.click_light", "settings_trackpad.click_medium", "settings_trackpad.click_firm"],
        |c| c.prefs.click_firmness_idx.min(2) as f64,
        |c, index| c.prefs.click_firmness_idx = index.min(2) as u8,
    ));
    let (silent, _) = pane.switch_row(t("settings_trackpad.silent_click"), None, |c| c.prefs.silent_click, |c, on| c.prefs.silent_click = on);
    let (force, _) = pane.switch_row(
        t("settings_trackpad.force_click_title"),
        Some(t("settings_trackpad.force_click_sub")),
        |c| c.prefs.force_click_haptic,
        |c, on| c.prefs.force_click_haptic = on,
    );
    let (look_up, _) = pane.select_row(
        t("settings_trackpad.lookup_title"),
        LOOKUP_OPTIONS,
        |c| c.prefs.lookup_data_detectors_idx.min(2) as u32,
        |c, index| c.prefs.lookup_data_detectors_idx = index.min(2) as u8,
    );
    let look_up = pane.demo(pending(look_up), look_up_demo);
    let (secondary, secondary_select) = pane.select_row(
        t("settings_trackpad.secondary_click_title"),
        SECONDARY_CLICK_OPTIONS,
        |c| secondary_click_to_idx(&c.input.trackpad_secondary_click),
        |c, index| c.input.trackpad_secondary_click = idx_to_secondary_click(index).to_string(),
    );
    // Con «Presionar para hacer clic», los dos dedos también valen sin apretar.
    pane.on_sync(move |config| {
        let mut names: Vec<String> = SECONDARY_CLICK_OPTIONS.iter().map(|key| t(key).to_string()).collect();
        if config.input.trackpad_tap_to_click {
            names[1] = t("settings_trackpad.sec_click_or_tap_2_fingers").to_string();
        }
        secondary_select.set_items(names, secondary_click_to_idx(&config.input.trackpad_secondary_click));
    });
    let secondary = pane.demo(secondary, |c| Demo::Secondary(secondary_corner(c)));
    let (tap, _) = pane.switch_row(
        t("settings_trackpad.tap_to_click_title"),
        Some(t("settings_trackpad.tap_to_click_sub")),
        |c| c.input.trackpad_tap_to_click,
        |c, on| c.input.trackpad_tap_to_click = on,
    );
    let tap = pane.demo(tap, |_| Demo::Tap);
    let (typing, _) = pane.switch_row(
        t("settings_trackpad.dwt_title"),
        Some(t("settings_trackpad.dwt_sub")),
        |c| c.input.trackpad_disable_while_typing,
        |c, on| c.input.trackpad_disable_while_typing = on,
    );
    let point = [speed, firmness, pending(silent), pending(force), look_up.clone(), secondary, tap, typing];

    // ---- Desplazamiento y zoom ----
    let (natural, _) = pane.switch_row(
        t("settings_trackpad.natural_scroll_title"),
        Some(t("settings_trackpad.natural_scroll_sub")),
        |c| c.input.natural_scrolling,
        |c, on| c.input.natural_scrolling = on,
    );
    let natural = pane.demo(natural, scroll_demo);
    let (zoom, _) = pane.switch_row(
        t("settings_trackpad.pinch_zoom_title"),
        Some(t("settings_trackpad.pinch_zoom_sub")),
        |c| c.input.trackpad_pinch_zoom,
        |c, on| c.input.trackpad_pinch_zoom = on,
    );
    let (smart, smart_switch) = pane.switch_row(
        t("settings_trackpad.smart_zoom_title"),
        Some(t("settings_trackpad.smart_zoom_sub")),
        |c| c.prefs.smart_zoom,
        |c, on| c.prefs.smart_zoom = on,
    );
    // Los toques solo llegan con «Presionar para hacer clic».
    let smart_row = smart.downgrade();
    pane.on_sync(move |config| {
        let taps = config.input.trackpad_tap_to_click;
        smart_switch.set_sensitive(taps);
        if let Some(row) = smart_row.upgrade() {
            row.set_tooltip_text((!taps).then(|| t("settings_trackpad.smart_zoom_needs_tap")));
        }
    });
    let (rotate, _) = pane.switch_row(
        t("settings_trackpad.rotate_title"),
        Some(t("settings_trackpad.rotate_sub")),
        |c| c.input.trackpad_rotate_gesture,
        |c, on| c.input.trackpad_rotate_gesture = on,
    );
    let scroll = [natural.clone(), pane.demo(zoom, |_| Demo::Zoom), pane.demo(smart, |_| Demo::SmartZoom), pane.demo(rotate, |_| Demo::Rotate)];

    // ---- Más gestos ----
    let (pages, _) = pane.select_row(t("settings_trackpad.swipe_pages_title"), SWIPE_PAGES_OPTIONS, |c| c.prefs.swipe_pages_idx.min(3) as u32, choose_pages);
    let pages = pane.demo(pages, pages_demo);
    let (spaces, _) = pane.select_row(
        t("settings_trackpad.swipe_spaces_title"),
        SWIPE_SPACES_OPTIONS,
        |c| fingers_to_dropdown_idx(c.input.trackpad_swipe_spaces_fingers),
        choose_spaces,
    );
    let (mission, _) = pane.select_row(
        t("settings_trackpad.mission_control_title"),
        MISSION_CONTROL_OPTIONS,
        |c| fingers_to_dropdown_idx(c.input.trackpad_mission_control_fingers),
        |c, index| c.input.trackpad_mission_control_fingers = dropdown_idx_to_fingers(index),
    );
    let (expose, _) = pane.select_row(
        t("settings_trackpad.expose_title"),
        APP_EXPOSE_OPTIONS,
        |c| fingers_to_dropdown_idx(c.input.trackpad_app_expose_fingers),
        |c, index| c.input.trackpad_app_expose_fingers = dropdown_idx_to_fingers(index),
    );
    let (notifications, _) = pane.switch_row(
        t("settings_trackpad.notif_center_title"),
        Some(t("settings_trackpad.notif_center_sub")),
        |c| c.prefs.notification_center_gesture,
        |c, on| c.prefs.notification_center_gesture = on,
    );
    let (apps, _) = pane.switch_row(
        t("settings_trackpad.apps_title"),
        Some(t("settings_trackpad.apps_sub")),
        |c| c.input.trackpad_apps_gesture,
        |c, on| c.input.trackpad_apps_gesture = on,
    );
    let (desktop, _) = pane.switch_row(
        t("settings_trackpad.show_desktop_title"),
        Some(t("settings_trackpad.show_desktop_sub")),
        |c| c.input.show_desktop_gesture,
        |c, on| c.input.show_desktop_gesture = on,
    );
    let gestures = [
        pages.clone(),
        pane.demo(spaces, |c| Demo::Spaces(shown_fingers(c.input.trackpad_swipe_spaces_fingers))),
        pane.demo(mission, |c| Demo::MissionControl(shown_fingers(c.input.trackpad_mission_control_fingers))),
        pane.demo(expose, |c| Demo::AppExpose(shown_fingers(c.input.trackpad_app_expose_fingers))),
        pane.demo(notifications, |_| Demo::Notifications),
        pane.demo(apps, |_| Demo::Apps),
        pane.demo(desktop, |_| Demo::ShowDesktop),
    ];

    // ---- Pestañas ----
    let stack = Stack::builder().transition_type(StackTransitionType::Crossfade).transition_duration(120).vhomogeneous(false).hexpand(true).build();
    for (name, rows) in [("point", &point[..]), ("scroll", &scroll[..]), ("gestures", &gestures[..])] {
        stack.add_named(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, rows), Some(name));
    }
    let tabs = {
        let (stack, pane) = (stack.clone(), pane.clone());
        let first: [(GtkBox, DemoOf<Config>); 3] = [
            (look_up.clone(), look_up_demo),
            (natural, scroll_demo),
            (pages, pages_demo),
        ];
        segmented::new(
            &[t("settings_trackpad.tab_point_click"), t("settings_trackpad.tab_scroll_zoom"), t("settings_trackpad.tab_more_gestures")],
            0,
            move |index| {
                stack.set_visible_child_name(["point", "scroll", "gestures"][index]);
                pane.focus(&first[index].0, first[index].1);
            },
        )
    };
    container.append(&tabs);
    container.append(&stack);

    // ---- Pie ----
    let footer = GtkBox::builder().spacing(8).halign(Align::End).margin_top(2).build();
    let (setup_wrap, setup) = button::pill(t("settings_trackpad.setup_bt_btn"), surface::Pill::Soft);
    let window = parent.clone();
    setup.connect_clicked(move |_| open_bluetooth_trackpad_modal(&window));
    let help_wrap = help(t("settings_trackpad.help_tooltip"), t("settings_trackpad.help_body"));
    footer.append(&setup_wrap);
    footer.append(&help_wrap);
    container.append(&footer);

    pane.focus(&look_up, look_up_demo);
    pane.sync(&Config::load());
    // Al volver a la sección, lo que haya en el disco.
    let refresh = Rc::new(move || pane.sync(&Config::load()));
    (container, refresh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_and_spaces_never_share_the_three_fingers() {
        let mut config = Config { input: InputConfig::default(), prefs: TrackpadPrefsConfig::default() };
        assert_eq!((config.prefs.swipe_pages_idx, config.input.trackpad_swipe_spaces_fingers), (1, 3));
        choose_pages(&mut config, 3);
        assert_eq!((config.prefs.swipe_pages_idx, config.input.trackpad_swipe_spaces_fingers), (3, 4));
        choose_spaces(&mut config, 1);
        assert_eq!((config.prefs.swipe_pages_idx, config.input.trackpad_swipe_spaces_fingers), (1, 3));
        choose_spaces(&mut config, 2);
        choose_pages(&mut config, 2);
        assert_eq!((config.prefs.swipe_pages_idx, config.input.trackpad_swipe_spaces_fingers), (2, 4));
    }

    #[test]
    fn gesture_fingers_and_secondary_click_roundtrip() {
        for (fingers, expected_idx) in [(0u8, 0u32), (3, 1), (4, 2)] {
            assert_eq!(fingers_to_dropdown_idx(fingers), expected_idx);
            assert_eq!(dropdown_idx_to_fingers(expected_idx), fingers);
        }
        for (mode, expected_idx) in [
            ("off", 0u32),
            ("two_fingers", 1),
            ("bottom_right", 2),
            ("bottom_left", 3),
        ] {
            assert_eq!(secondary_click_to_idx(mode), expected_idx);
            assert_eq!(idx_to_secondary_click(expected_idx), mode);
        }
    }
}

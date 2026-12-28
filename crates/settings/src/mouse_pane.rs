//! Ajustes > Mouse: dos pestañas de opciones y, encima, la vista previa animada del gesto de la fila por
//! la que pasa el puntero ([`crate::gesture_preview`]). El zoom inteligente y «Más gestos» son de los
//! ratones con superficie táctil; los atiende el compositor.

use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Orientation, Stack, StackTransitionType};
use malus_de_common::config::{InputConfig, MousePrefsConfig};
use malus_de_common::i18n::t;
use malus_de_ui::switch::MacSwitch as Switch;
use malus_de_ui::{button, list, segmented, surface};
use std::path::Path;
use std::process::Command;
use std::rc::Rc;

use crate::battery_pane::BatteryHeaderCallback;
use crate::gesture_pane::{help, reload_input, slider_idx_to_speed, speed_to_slider_idx, Choices, DemoOf, Pane, CURSOR_SPEEDS};
use crate::gesture_preview::Demo;
use crate::sharing_sheets::Sheet;
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;

pub const MOUSE_PANEL_ID: &str = "mouse";

const SECONDARY_CLICK_OPTIONS: &[&str] = &[
    "settings_mouse.opt_off",
    "settings_mouse.sec_click_right",
    "settings_mouse.sec_click_left",
];

const SWIPE_PAGES_OPTIONS: &[&str] = &[
    "settings_mouse.opt_off",
    "settings_mouse.swipe_pages_1",
    "settings_mouse.swipe_pages_2",
    "settings_mouse.swipe_pages_1_or_2",
];

fn secondary_click_to_idx(mode: &str) -> u32 {
    match mode {
        "off" => 0,
        "left" => 2,
        _ => 1,
    }
}

fn idx_to_secondary_click(idx: u32) -> &'static str {
    match idx {
        0 => "off",
        2 => "left",
        _ => "right",
    }
}

fn sync_gsettings_mouse(cfg: &InputConfig) {
    let Some(source) = gtk4::gio::SettingsSchemaSource::default() else {
        return;
    };
    let schema = "org.gnome.desktop.peripherals.mouse";
    if source.lookup(schema, true).is_none() {
        return;
    }
    let gs = gtk4::gio::Settings::new(schema);
    let _ = gs.set_double("speed", cfg.mouse_speed.clamp(-1.0, 1.0));
    let _ = gs.set_boolean("natural-scroll", cfg.mouse_natural_scrolling);
    let _ = gs.set_boolean("left-handed", cfg.mouse_secondary_click == "left");
    let profile = if cfg.mouse_pointer_acceleration {
        "adaptive"
    } else {
        "flat"
    };
    let _ = gs.set_string("accel-profile", profile);
}

/// Si el dispositivo de una batería (`…/power_supply/X/device`) mueve el puntero: un teclado con batería
/// también aparece ahí.
fn moves_the_pointer(device: &Path) -> bool {
    let Ok(inputs) = std::fs::read_dir(device.join("input")) else {
        return false;
    };
    inputs.flatten().any(|input| {
        let axes = std::fs::read_to_string(input.path().join("capabilities/rel")).unwrap_or_default();
        // El último grupo de la máscara lleva los ejes X e Y.
        axes.split_whitespace().last().and_then(|bits| u64::from_str_radix(bits, 16).ok()).is_some_and(|bits| bits & 3 == 3)
    })
}

/// Batería del ratón inalámbrico entre las de `supplies` (`/sys/class/power_supply`).
fn battery_in(supplies: &Path) -> Option<u8> {
    std::fs::read_dir(supplies).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        let of_device = std::fs::read_to_string(path.join("scope")).is_ok_and(|scope| scope.trim() == "Device");
        if !of_device || !moves_the_pointer(&path.join("device")) {
            return None;
        }
        let level: u8 = std::fs::read_to_string(path.join("capacity")).ok()?.trim().parse().ok()?;
        Some(level.min(100))
    })
}

/// Batería del ratón inalámbrico, si dice cuánta le queda.
fn mouse_battery() -> Option<u8> {
    battery_in(Path::new("/sys/class/power_supply")).or_else(battery_from_upower)
}

/// Los que solo la dicen por Bluetooth.
fn battery_from_upower() -> Option<u8> {
    let out = Command::new("upower").arg("-e").output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().filter(|device| device.to_lowercase().contains("mouse")).find_map(|device| {
        let info = Command::new("upower").args(["-i", device.trim()]).output().ok()?;
        String::from_utf8_lossy(&info.stdout).lines().find_map(|line| {
            let level: f64 = line.trim().strip_prefix("percentage:")?.trim().trim_end_matches('%').parse().ok()?;
            Some(level.round().clamp(0.0, 100.0) as u8)
        })
    })
}

/// «Avanzado…»: la aceleración del puntero.
fn open_advanced(parent: &ApplicationWindow, pane: &Rc<Pane<Config>>) {
    let sheet = Sheet::new(parent, t("settings_mouse.advanced_modal_title"), 548);
    let accel = Switch::new(Config::load().input.mouse_pointer_acceleration);
    let for_switch = pane.clone();
    accel.connect_state_set(move |_, on| {
        for_switch.change(|config| config.input.mouse_pointer_acceleration = on);
        gtk4::glib::Propagation::Proceed
    });
    let row = list::row(t("settings_mouse.pointer_accel_title"), Some(t("settings_mouse.pointer_accel_sub")), accel.widget());
    sheet.body.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[row]));
    let done = sheet.closing_button(t("settings_mouse.done_btn"), surface::Pill::Accent);
    sheet.present();
    // Si no, Intro volvería a pulsar «Avanzado…», que se queda detrás con el foco.
    done.grab_focus();
}

/// Lo que se elige en la sección: `input.toml` y `mouse.toml`.
struct Config {
    input: InputConfig,
    prefs: MousePrefsConfig,
}

impl Choices for Config {
    fn load() -> Self {
        Self { input: InputConfig::load(), prefs: MousePrefsConfig::load() }
    }

    fn save(&self) {
        let _ = self.prefs.save();
        let _ = self.input.save();
        sync_gsettings_mouse(&self.input);
        reload_input();
    }
}

/// Pasar página con dos dedos y cambiar de aplicación son el mismo movimiento. Cede el que no se acaba de
/// elegir, como en macOS.
fn choose_pages(config: &mut Config, index: u32) {
    config.prefs.swipe_pages_idx = index.min(3) as u8;
    if index >= 2 {
        config.prefs.swipe_fullscreen_apps = false;
    }
}

fn choose_apps(config: &mut Config, on: bool) {
    config.prefs.swipe_fullscreen_apps = on;
    if on && config.prefs.swipe_pages_idx >= 2 {
        config.prefs.swipe_pages_idx = 1;
    }
}

fn scroll_demo(config: &Config) -> Demo {
    Demo::MouseScroll(config.input.mouse_natural_scrolling)
}

fn pages_demo(config: &Config) -> Demo {
    Demo::MousePages(if config.prefs.swipe_pages_idx == 2 { 2 } else { 1 })
}

/// `on_battery` enseña la batería del ratón bajo el título de la sección.
pub fn create_mouse_pane(parent: &ApplicationWindow, on_battery: BatteryHeaderCallback) -> (GtkBox, Rc<dyn Fn()>) {
    let pane = Pane::<Config>::new(scroll_demo(&Config::load()));
    let container = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).css_classes(["wifi-content-pane"]).valign(Align::Start).build();
    if let Some(area) = pane.preview_area() {
        container.append(area);
    }

    // ---- Señalamiento y clic ----
    let speed = pane.range_row(
        t("settings_mouse.tracking_speed"),
        CURSOR_SPEEDS.len() - 1,
        &["settings_mouse.slow", "settings_mouse.fast"],
        |c| speed_to_slider_idx(c.input.mouse_speed),
        |c, index| c.input.mouse_speed = slider_idx_to_speed(index),
    );
    let (natural, _) = pane.switch_row(
        t("settings_mouse.natural_scroll_title"),
        Some(t("settings_mouse.natural_scroll_sub")),
        |c| c.input.mouse_natural_scrolling,
        |c, on| c.input.mouse_natural_scrolling = on,
    );
    let natural = pane.demo(natural, scroll_demo);
    let (secondary, _) = pane.select_row(
        t("settings_mouse.secondary_click_title"),
        SECONDARY_CLICK_OPTIONS,
        |c| secondary_click_to_idx(&c.input.mouse_secondary_click),
        |c, index| c.input.mouse_secondary_click = idx_to_secondary_click(index).to_string(),
    );
    let (zoom, _) = pane.switch_row(
        t("settings_mouse.smart_zoom_title"),
        Some(t("settings_mouse.smart_zoom_sub")),
        |c| c.prefs.smart_zoom,
        |c, on| c.prefs.smart_zoom = on,
    );
    let point = [
        speed,
        natural.clone(),
        pane.demo(secondary, |c| Demo::MouseSecondary { left: c.input.mouse_secondary_click == "left" }),
        pane.demo(zoom, |_| Demo::MouseSmartZoom),
    ];

    // ---- Más gestos ----
    let (pages, _) = pane.select_row(t("settings_mouse.swipe_pages_title"), SWIPE_PAGES_OPTIONS, |c| c.prefs.swipe_pages_idx.min(3) as u32, choose_pages);
    let pages = pane.demo(pages, pages_demo);
    let (apps, _) = pane.switch_row(
        t("settings_mouse.fullscreen_apps_title"),
        Some(t("settings_mouse.swipe_pages_2")),
        |c| c.prefs.swipe_fullscreen_apps,
        choose_apps,
    );
    let (mission, _) = pane.switch_row(
        t("settings_mouse.mission_control_title"),
        Some(t("settings_mouse.mission_control_sub")),
        |c| c.prefs.mission_control_double_tap,
        |c, on| c.prefs.mission_control_double_tap = on,
    );
    let gestures = [pages.clone(), pane.demo(apps, |_| Demo::MouseSpaces), pane.demo(mission, |_| Demo::MouseMissionControl)];

    // ---- Pestañas ----
    let stack = Stack::builder().transition_type(StackTransitionType::Crossfade).transition_duration(120).vhomogeneous(false).hexpand(true).build();
    for (name, rows) in [("point", &point[..]), ("gestures", &gestures[..])] {
        stack.add_named(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, rows), Some(name));
    }
    let tabs = {
        let (stack, pane) = (stack.clone(), pane.clone());
        let first: [(GtkBox, DemoOf<Config>); 2] = [(natural.clone(), scroll_demo), (pages, pages_demo)];
        segmented::new(&[t("settings_mouse.tab_point_click"), t("settings_mouse.tab_more_gestures")], 0, move |index| {
            stack.set_visible_child_name(["point", "gestures"][index]);
            pane.focus(&first[index].0, first[index].1);
        })
    };
    container.append(&tabs);
    container.append(&stack);

    // ---- Pie ----
    let footer = GtkBox::builder().spacing(8).halign(Align::End).margin_top(2).build();
    let (advanced_wrap, advanced) = button::pill(t("settings_mouse.advanced_btn"), surface::Pill::Soft);
    let (window, for_dialog) = (parent.clone(), pane.clone());
    advanced.connect_clicked(move |_| open_advanced(&window, &for_dialog));
    let (setup_wrap, setup) = button::pill(t("settings_mouse.setup_bt_btn"), surface::Pill::Soft);
    setup.connect_clicked(|_| crate::navigate_to_panel("bluetooth"));
    footer.append(&advanced_wrap);
    footer.append(&setup_wrap);
    footer.append(&help(t("settings_mouse.help_tooltip"), t("settings_mouse.help_body")));
    container.append(&footer);

    pane.focus(&natural, scroll_demo);
    // Al entrar en la sección, lo que haya en el disco y la batería de ahora.
    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        pane.sync(&Config::load());
        let on_battery = on_battery.clone();
        gtk4::glib::spawn_future_local(async move {
            if let Ok(Some(level)) = gtk4::gio::spawn_blocking(mouse_battery).await {
                on_battery(&format!("battery-level-{}-symbolic", (level + 5) / 10 * 10), &format!("{level}%"));
            }
        });
    });
    refresh();
    (container, refresh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_and_apps_never_share_the_two_fingers() {
        let mut config = Config { input: InputConfig::default(), prefs: MousePrefsConfig::default() };
        choose_pages(&mut config, 1);
        assert_eq!((config.prefs.swipe_pages_idx, config.prefs.swipe_fullscreen_apps), (1, true));
        choose_pages(&mut config, 2);
        assert_eq!((config.prefs.swipe_pages_idx, config.prefs.swipe_fullscreen_apps), (2, false));
        choose_apps(&mut config, true);
        assert_eq!((config.prefs.swipe_pages_idx, config.prefs.swipe_fullscreen_apps), (1, true));
        choose_apps(&mut config, false);
        assert_eq!(config.prefs.swipe_pages_idx, 1);
    }

    #[test]
    fn the_battery_is_the_mouse_s_and_not_the_keyboard_s() {
        let dir = std::env::temp_dir().join(format!("malus-mouse-battery-{}", std::process::id()));
        let supply = |name: &str, scope: &str, axes: &str, level: &str| {
            let caps = dir.join(name).join("device/input/input7/capabilities");
            std::fs::create_dir_all(&caps).unwrap();
            std::fs::write(caps.join("rel"), axes).unwrap();
            std::fs::write(dir.join(name).join("scope"), scope).unwrap();
            std::fs::write(dir.join(name).join("capacity"), level).unwrap();
        };
        supply("hid-teclado-battery", "Device\n", "0\n", "12\n");
        supply("BAT0", "System\n", "3\n", "50\n");
        assert_eq!(battery_in(&dir), None);
        supply("hid-raton-battery", "Device\n", "1943\n", "83\n");
        assert_eq!(battery_in(&dir), Some(83));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mouse_secondary_click_roundtrips() {
        for (mode, expected_idx) in [("off", 0u32), ("right", 1), ("left", 2)] {
            assert_eq!(secondary_click_to_idx(mode), expected_idx);
            assert_eq!(idx_to_secondary_click(expected_idx), mode);
        }
    }
}

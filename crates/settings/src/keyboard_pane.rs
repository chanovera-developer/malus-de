//! Ajustes > Teclado: repetición, luz, tecla Globo, atajos, fuentes de entrada, sustituciones y dictado.
//! Las hojas están en [`crate::keyboard_shortcuts`], [`crate::keyboard_sources`] y [`crate::keyboard_text`].

use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Image, Label, Orientation, PolicyType, ScrolledWindow};
use malus_de_common::config::{read_keyboard_backlight_pct, set_keyboard_backlight_pct};
use malus_de_common::i18n::t;
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{button, list, range, surface};
use std::cell::{Cell, RefCell};
use std::process::Command;
use std::rc::Rc;

use crate::gesture_pane::{help, Pane};
use crate::keyboard_sources::{joined_names, Config};
use crate::sharing_pane::in_background;
use crate::sharing_sheets::pending as pending_badge;
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;

/// Velocidades de repetición (caracteres/segundo) mapeadas al deslizador 0..=7 (0 = Desactivada).
const REPEAT_RATES: [i32; 8] = [0, 10, 15, 20, 25, 33, 45, 60];
/// Espera hasta repetición (ms) mapeada al deslizador 0..=5 (0 = Larga 1000ms -> 5 = Corta 200ms).
const REPEAT_DELAYS_MS: [i32; 6] = [1000, 750, 550, 400, 280, 200];

fn repeat_rate_to_slider_idx(rate: i32) -> f64 {
    if rate <= 0 {
        return 0.0;
    }
    REPEAT_RATES
        .iter()
        .enumerate()
        .skip(1)
        .min_by_key(|(_, &r)| (r - rate).abs())
        .map(|(i, _)| i as f64)
        .unwrap_or(4.0)
}

fn repeat_delay_to_slider_idx(delay_ms: i32) -> f64 {
    REPEAT_DELAYS_MS
        .iter()
        .enumerate()
        .min_by_key(|(_, &d)| (d - delay_ms).abs())
        .map(|(i, _)| i as f64)
        .unwrap_or(3.0)
}

fn sync_gsettings_keyboard_repeat(rate: i32, delay_ms: i32) {
    let Some(source) = gtk4::gio::SettingsSchemaSource::default() else {
        return;
    };
    let schema = "org.gnome.desktop.peripherals.keyboard";
    if source.lookup(schema, true).is_none() {
        return;
    }
    let gs = gtk4::gio::Settings::new(schema);
    let enabled = rate > 0;
    let _ = gs.set_boolean("repeat", enabled);
    if enabled {
        let interval_ms = (1000 / rate.max(1)).clamp(15, 250) as u32;
        let _ = gs.set_uint("repeat-interval", interval_ms);
    }
    let _ = gs.set_uint("delay", delay_ms.clamp(150, 1500) as u32);
}

fn probe_microphone_sources() -> Vec<String> {
    let mut sources = vec![t("settings_keyboard.mic_automatic").to_string()];
    if let Ok(out) = Command::new("pactl")
        .args(["-f", "text", "list", "sources"])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let trimmed = line.trim();
                if let Some(desc) = trimmed.strip_prefix("Description:") {
                    let name = desc.trim();
                    if !name.is_empty()
                        && !name.to_lowercase().contains("monitor of")
                        && !name.to_lowercase().contains("monitor de")
                        && !sources.iter().any(|s| s == name)
                    {
                        sources.push(name.to_string());
                    }
                }
            }
        }
    }
    sources
}

const IDLE_OPTIONS: &[&str] = &[
    "settings_keyboard.idle_5s",
    "settings_keyboard.idle_10s",
    "settings_keyboard.idle_30s",
    "settings_keyboard.idle_1m",
    "settings_keyboard.idle_5m",
    "settings_keyboard.idle_never",
];

/// Lo que puede hacer la tecla Globo, con su número en `keyboard.toml`. El 2 es el dictado, que aún no
/// existe.
const GLOBE_ACTIONS: [(u8, &str); 3] =
    [(0, "settings_keyboard.globe_switch_input"), (1, "settings_keyboard.globe_emoji"), (3, "settings_keyboard.globe_nothing")];

const DICTATION_SHORTCUTS: &[&str] = &[
    "settings_keyboard.dictation_shortcut_mic",
    "settings_keyboard.dictation_shortcut_ctrl",
    "settings_keyboard.dictation_shortcut_globe",
    "settings_keyboard.dictation_shortcut_off",
];

/// Título, rango y los nombres de sus extremos, uno debajo de otro.
fn repeat_column(pane: &Rc<Pane<Config>>, title: &str, last: usize, ends: [&str; 2], get: fn(&Config) -> f64, set: fn(&mut Config, usize)) -> GtkBox {
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).hexpand(true).build();
    column.append(&Label::builder().label(t(title)).css_classes(["mui-row-title"]).xalign(0.0).build());
    let scale = range::new(0.0, last as f64, 1.0);
    scale.set_round_digits(0);
    range::add_marks(&scale, &(0..=last).map(|i| (i as f64, None)).collect::<Vec<_>>());
    let weak = Rc::downgrade(pane);
    scale.connect_value_changed(move |scale| {
        if let Some(pane) = weak.upgrade() {
            pane.change(|config| {
                set(config, scale.value().round() as usize);
                sync_gsettings_keyboard_repeat(config.input.keyboard_repeat_rate, config.input.keyboard_repeat_delay_ms);
            });
        }
    });
    column.append(&scale);
    let names = GtkBox::builder().build();
    let start = Label::builder().label(t(ends[0])).css_classes(["trackpad-range-label"]).xalign(0.0).hexpand(true).build();
    names.append(&start);
    names.append(&Label::builder().label(t(ends[1])).css_classes(["trackpad-range-label"]).build());
    column.append(&names);
    pane.on_sync(move |config| {
        if scale.value().round() != get(config) {
            scale.set_value(get(config));
        }
    });
    column
}

/// Botón a la derecha de su propia fila.
fn button_row(text: &str, on_click: impl Fn() + 'static) -> GtkBox {
    let row = list::empty_row();
    row.set_halign(Align::End);
    let (wrap, button) = button::pill(t(text), surface::Pill::Soft);
    button.add_css_class("sharing-button");
    button.connect_clicked(move |_| on_click());
    row.append(&wrap);
    row
}

/// Fila «título … valor [Editar…]».
fn edit_row(title: &str, value: &Label, on_click: impl Fn() + 'static) -> GtkBox {
    value.add_css_class("keyboard-value");
    value.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let end = GtkBox::builder().spacing(10).build();
    end.append(value);
    let (wrap, button) = button::pill(t("settings_keyboard.edit_btn"), surface::Pill::Soft);
    button.add_css_class("sharing-button");
    button.set_tooltip_text(Some(t(title)));
    button.connect_clicked(move |_| on_click());
    end.append(&wrap);
    list::row(t(title), None, &end)
}

fn section_title(text: &str) -> Label {
    Label::builder().label(t(text)).css_classes(["wifi-section-heading"]).xalign(0.0).margin_top(4).build()
}

/// Rango del brillo de las teclas, que se aplica al arrastrar, y lo que lo pone en un nivel.
fn backlight_row(pane: &Rc<Pane<Config>>) -> (GtkBox, impl Fn(f64)) {
    let scale = range::new(0.0, 100.0, 5.0);
    scale.set_width_request(212);
    let showing = Rc::new(Cell::new(false));
    let (weak, quiet) = (Rc::downgrade(pane), showing.clone());
    scale.connect_value_changed(move |scale| {
        let Some(pane) = weak.upgrade().filter(|_| !quiet.get()) else { return };
        let level = scale.value().round().clamp(0.0, 100.0);
        set_keyboard_backlight_pct(level);
        pane.change(|config| config.prefs.backlight_level_pct = level as u8);
    });
    let control = range::with_icons(&scale, "keyboard-brightness-symbolic", "keyboard-brightness-symbolic");
    let row = list::row(t("settings_keyboard.backlight_brightness_title"), None, &control);
    (row, move |level| {
        showing.set(true);
        scale.set_value(level);
        showing.set(false);
    })
}

/// «Presionar la tecla (globo) para»: el globo es un icono dentro del título.
fn globe_row(pane: &Rc<Pane<Config>>) -> GtkBox {
    let options: Vec<&str> = GLOBE_ACTIONS.iter().map(|(_, name)| t(name)).collect();
    let select = Select::new(&options, 0);
    let weak = Rc::downgrade(pane);
    select.connect_changed(move |index| {
        if let Some(pane) = weak.upgrade() {
            pane.change(|config| config.prefs.globe_key_action_idx = GLOBE_ACTIONS[index as usize].0);
        }
    });
    let shown = select.clone();
    pane.on_sync(move |config| {
        let at = GLOBE_ACTIONS.iter().position(|(action, _)| *action == config.prefs.globe_key_action_idx);
        shown.set_selected_silent(at.unwrap_or(GLOBE_ACTIONS.len() - 1) as u32);
    });
    let title = GtkBox::builder().spacing(4).hexpand(true).valign(Align::Center).build();
    let (before, after) = t("settings_keyboard.globe_key_title").split_once("{globe}").unwrap_or_default();
    title.append(&Label::builder().label(before.trim()).css_classes(["mui-row-title"]).build());
    title.append(&Image::builder().icon_name("accessories-character-map-symbolic").pixel_size(14).build());
    title.append(&Label::builder().label(after.trim()).css_classes(["mui-row-title"]).build());
    let row = list::empty_row();
    row.append(&title);
    row.append(select.widget());
    row
}

pub(crate) fn create_keyboard_pane(window: &ApplicationWindow) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let pane = Pane::<Config>::plain();
    let page = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).css_classes(["wifi-content-pane"]).valign(Align::Start).build();

    // ---- Repetición ----
    let repeat = GtkBox::builder().spacing(22).homogeneous(true).margin_top(10).margin_bottom(9).margin_start(12).margin_end(12).build();
    repeat.append(&repeat_column(
        &pane,
        "settings_keyboard.repeat_rate_title",
        REPEAT_RATES.len() - 1,
        ["settings_keyboard.repeat_rate_off_slow", "settings_keyboard.repeat_rate_fast"],
        |c| repeat_rate_to_slider_idx(c.input.keyboard_repeat_rate),
        |c, index| c.input.keyboard_repeat_rate = REPEAT_RATES[index.min(REPEAT_RATES.len() - 1)],
    ));
    repeat.append(&repeat_column(
        &pane,
        "settings_keyboard.repeat_delay_title",
        REPEAT_DELAYS_MS.len() - 1,
        ["settings_keyboard.repeat_delay_long", "settings_keyboard.repeat_delay_short"],
        |c| repeat_delay_to_slider_idx(c.input.keyboard_repeat_delay_ms),
        |c, index| c.input.keyboard_repeat_delay_ms = REPEAT_DELAYS_MS[index.min(REPEAT_DELAYS_MS.len() - 1)],
    ));
    page.append(&surface::section_card(&repeat, WIFI_CARD_SQUIRCLE_RADIUS));

    // ---- Luz, tecla Globo, navegación y atajos ----
    let (low_light, _) = pane.switch_row(
        t("settings_keyboard.low_light_title"),
        None,
        |c| c.prefs.adjust_backlight_low_light,
        |c, on| c.prefs.adjust_backlight_low_light = on,
    );
    let (backlight, show_level) = backlight_row(&pane);
    let (idle, _) = pane.select_row(
        t("settings_keyboard.backlight_idle_title"),
        IDLE_OPTIONS,
        |c| u32::from(c.prefs.backlight_idle_idx.min(5)),
        |c, index| c.prefs.backlight_idle_idx = index.min(5) as u8,
    );
    // Solo con luz en las teclas, como en macOS.
    let lit = [low_light.clone(), backlight.clone(), idle.clone()];
    let (navigation, _) = pane.switch_row(
        t("settings_keyboard.keyboard_nav_title"),
        Some(t("settings_keyboard.keyboard_nav_sub")),
        |c| c.prefs.keyboard_navigation,
        |c, on| c.prefs.keyboard_navigation = on,
    );
    let (use_ctrl, _) = pane.switch_row(
        t("settings_keyboard.use_ctrl_mode_title"),
        Some(t("settings_keyboard.use_ctrl_mode_sub")),
        |c| !c.input.use_super_as_command,
        |c, on| c.input.use_super_as_command = !on,
    );
    let win = window.clone();
    let shortcuts = button_row("settings_keyboard.shortcuts_btn", move || crate::keyboard_shortcuts::open(&win));
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[low_light, backlight, idle, globe_row(&pane), navigation, use_ctrl, shortcuts]));

    // ---- Entrada de texto ----
    page.append(&section_title("settings_keyboard.text_input_section"));
    let names = Label::new(None);
    let shown = names.clone();
    pane.on_sync(move |config| shown.set_label(&joined_names(&config.sources())));
    let (win, weak) = (window.clone(), Rc::downgrade(&pane));
    let sources = edit_row("settings_keyboard.input_sources_title", &names, move || {
        let weak = weak.clone();
        let changed: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(pane) = weak.upgrade() {
                pane.reload();
            }
        });
        crate::keyboard_sources::open(&win, changed);
    });
    let win = window.clone();
    let replacements = button_row("settings_keyboard.text_repl_btn", move || crate::keyboard_text::open_replacements(&win));
    page.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[sources, replacements]));

    // ---- Dictado ----
    let heading = GtkBox::builder().spacing(8).build();
    heading.append(&section_title("settings_keyboard.dictation_section"));
    let badge = pending_badge();
    badge.set_valign(Align::End);
    heading.append(&badge);
    page.append(&heading);
    let (dictation, fill_microphones) = dictation(window, &pane);
    page.append(&dictation);

    // ---- Pie ----
    let footer = GtkBox::builder().spacing(8).halign(Align::End).margin_top(2).build();
    let (setup_wrap, setup): (_, Button) = button::pill(t("settings_keyboard.setup_keyboard_btn"), surface::Pill::Soft);
    setup.add_css_class("sharing-button");
    setup.set_tooltip_text(Some(t("settings_keyboard.setup_keyboard_tooltip")));
    setup.connect_clicked(|_| crate::navigate_to_panel("bluetooth"));
    footer.append(&setup_wrap);
    footer.append(&help(t("settings_keyboard.help_tooltip"), t("settings_keyboard.help_body")));
    page.append(&footer);

    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        let level = read_keyboard_backlight_pct();
        lit.iter().for_each(|row| row.set_visible(level.is_some()));
        if let Some(level) = level {
            show_level(level);
        }
        pane.reload();
        fill_microphones();
    });
    refresh();
    let scrolled = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vscrollbar_policy(PolicyType::Automatic).vexpand(true).hexpand(true).child(&page).build();
    (scrolled, refresh)
}

/// La tarjeta del dictado y lo que vuelve a buscar los micrófonos.
fn dictation(window: &ApplicationWindow, pane: &Rc<Pane<Config>>) -> (gtk4::Overlay, impl Fn()) {
    let about = list::empty_row();
    about.append(&Image::builder().icon_name("audio-input-microphone-symbolic").pixel_size(20).valign(Align::Center).build());
    about.append(&Label::builder().label(t("settings_keyboard.dictation_desc")).css_classes(["mui-row-subtitle"]).wrap(true).xalign(0.0).hexpand(true).build());
    let switch = MacSwitch::new(false);
    switch.set_sensitive(false);
    about.append(switch.widget());

    let language = Label::new(None);
    let shown = language.clone();
    pane.on_sync(move |config| shown.set_label(&config.prefs.dictation_language));
    let win = window.clone();
    let languages = edit_row("settings_keyboard.dictation_languages", &language, move || crate::keyboard_text::open_dictation_languages(&win));

    let automatic = t("settings_keyboard.mic_automatic");
    let microphone = Select::new(&[automatic], 0);
    let found = Rc::new(RefCell::new(vec![automatic.to_string()]));
    let (weak, names) = (Rc::downgrade(pane), found.clone());
    microphone.connect_changed(move |index| {
        if let (Some(pane), Some(name)) = (weak.upgrade(), names.borrow().get(index as usize)) {
            pane.change(|config| config.prefs.dictation_mic_source = name.clone());
        }
    });
    let microphones = list::row(t("settings_keyboard.mic_source_title"), None, microphone.widget());

    let (shortcut, _) = pane.select_row(
        t("settings_keyboard.dictation_shortcut_title"),
        DICTATION_SHORTCUTS,
        |c| u32::from(c.prefs.dictation_shortcut_idx.min(3)),
        |c, index| c.prefs.dictation_shortcut_idx = index.min(3) as u8,
    );
    let win = window.clone();
    let privacy = button_row("settings_keyboard.dictation_privacy_btn", move || crate::keyboard_text::open_dictation_privacy(&win));
    let card = list::section(WIFI_CARD_SQUIRCLE_RADIUS, &[about, languages, microphones, shortcut, privacy]);
    let fill = move || {
        let (select, found) = (microphone.clone(), found.clone());
        in_background(probe_microphone_sources, move |sources| {
            let saved = malus_de_common::config::KeyboardPrefsConfig::load().dictation_mic_source;
            let at = sources.iter().position(|name| *name == saved).unwrap_or(0);
            select.set_items(sources.clone(), at as u32);
            found.replace(sources);
        });
    };
    (card, fill)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_repeat_sliders_map_cleanly_to_rates_and_delays() {
        assert_eq!(repeat_rate_to_slider_idx(0), 0.0);
        assert_eq!(repeat_rate_to_slider_idx(25), 4.0);
        assert_eq!(repeat_rate_to_slider_idx(60), 7.0);
        assert_eq!(repeat_delay_to_slider_idx(1000), 0.0);
        assert_eq!(repeat_delay_to_slider_idx(400), 3.0);
        assert_eq!(repeat_delay_to_slider_idx(200), 5.0);
    }
}

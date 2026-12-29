//! Ajustes > Canopy: qué sale en las búsquedas, el historial, las teclas rápidas y el portapapeles.
//!
//! Canopy lo vuelve a leer cada vez que se abre, así que basta con guardarlo en `canopy.toml`.

use crate::mac_dialogs::{show_mac_alert, show_mac_confirm};
use crate::notifications_pane::{row, scrolled_pane, select, switch_row};
use crate::wifi_pane::{WIFI_BADGE_SQUIRCLE_RADIUS, WIFI_CARD_SQUIRCLE_RADIUS};
use crate::{canopy_assistant, canopy_sheets, sharing_sheets as sheets};
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Label, Orientation, ScrolledWindow};
use malus_de_common::canopy::{History, QuickKeys, WebEngine};
use malus_de_common::clipboard;
use malus_de_common::config::CanopyConfig;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::{badge, button, surface};
use std::cell::RefCell;
use std::io;
use std::rc::Rc;

pub const CANOPY_PANEL_ID: &str = "canopy";
pub const CANOPY_PANEL_TITLE: &str = "Canopy";

const RETENTION_OPTIONS: &[(&str, u64)] = &[
    ("settings_canopy.retention_30m", 30),
    ("settings_canopy.retention_8h", 480),
    ("settings_canopy.retention_7d", 10_080),
];

/// La de siempre si alguien ha escrito otra en el archivo.
fn retention(minutes: u64) -> u64 {
    if RETENTION_OPTIONS.iter().any(|(_, known)| *known == minutes) { minutes } else { 480 }
}

/// La configuración que enseñan el panel y sus hojas.
pub(crate) type Shared = Rc<RefCell<CanopyConfig>>;

/// Cambia algo y lo guarda.
pub(crate) fn change(cfg: &Shared, edit: impl FnOnce(&mut CanopyConfig)) {
    edit(&mut cfg.borrow_mut());
    if let Err(err) = cfg.borrow().save() {
        tracing::warn!("no se pudo guardar canopy.toml: {err}");
    }
}

fn saving<T: 'static>(cfg: &Shared, edit: fn(&mut CanopyConfig, T)) -> impl Fn(T) + 'static {
    let cfg = cfg.clone();
    move |value| change(&cfg, |config| edit(config, value))
}

fn card() -> GtkBox {
    GtkBox::builder().orientation(Orientation::Vertical).build()
}

pub(crate) fn separator() -> GtkBox {
    GtkBox::builder().css_classes(["wifi-hairline-sep"]).build()
}

fn note(text: &str) -> Label {
    Label::builder().label(text).css_classes(["card-section-sub"]).wrap(true).xalign(0.0).build()
}

/// Título y explicación; lo que se elige va detrás.
pub(crate) fn row_with_note(title: &str, text: Option<&str>) -> GtkBox {
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).valign(Align::Center).build();
    texts.append(&Label::builder().label(title).css_classes(["wifi-row-title"]).xalign(0.0).build());
    if let Some(text) = text {
        texts.append(&note(text));
    }
    let row = GtkBox::builder().spacing(12).css_classes(["wifi-pref-row"]).build();
    row.append(&texts);
    row
}

fn banner() -> GtkBox {
    let banner = GtkBox::builder().spacing(12).css_classes(["wifi-card-compact", "wifi-header-section"]).build();
    let (light, dark) = ((0.20, 0.56, 0.99), (0.04, 0.42, 0.92));
    banner.append(&badge::badge(34, "system-search-symbolic", 18, WIFI_BADGE_SQUIRCLE_RADIUS, light, dark));
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).valign(Align::Center).build();
    texts.append(&Label::builder().label(CANOPY_PANEL_TITLE).css_classes(["card-section-title"]).xalign(0.0).build());
    texts.append(&note(t("settings_canopy.banner_desc")));
    banner.append(&texts);
    banner
}

/// Botón que borra algo después de preguntar. `name` es el principio de sus textos.
fn erase_button(window: &ApplicationWindow, name: &'static str, erase: fn() -> io::Result<()>) -> (gtk4::Overlay, gtk4::Button) {
    let text = move |part: &str| t(&format!("settings_canopy.{name}_{part}"));
    let (wrap, button) = button::pill(text("btn"), surface::Pill::Soft);
    let window = window.downgrade();
    button.connect_clicked(move |_| {
        let Some(window) = window.upgrade() else { return };
        let parent = window.clone();
        let on_confirm = move || {
            if let Err(err) = erase() {
                show_mac_alert(&parent, t("settings_canopy.erase_error"), &err.to_string());
            }
        };
        show_mac_confirm(&window, text("ask"), text("ask_desc"), text("confirm"), surface::Pill::Destructive, on_confirm);
    });
    (wrap, button)
}

pub fn create_canopy_pane(window: &ApplicationWindow) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let (scrolled, pane) = scrolled_pane();
    let add_card = |content: &GtkBox| pane.append(&surface::section_card(content, WIFI_CARD_SQUIRCLE_RADIUS));
    let cfg: Shared = Rc::new(RefCell::new(CanopyConfig::load()));
    let now = cfg.borrow().clone();
    add_card(&banner());

    // Internet
    let web = card();
    let header = row_with_note(t("settings_canopy.web_title"), Some(t("settings_canopy.web_desc")));
    let web_switch = malus_de_ui::switch::MacSwitch::new(now.search_web);
    web_switch.set_valign(Align::Start);
    header.append(web_switch.widget());
    web.append(&header);
    web.append(&separator());
    let engine_row = row(t("settings_canopy.web_engine"));
    let engine_at = |engine: WebEngine| WebEngine::ALL.iter().position(|known| *known == engine).unwrap_or(0);
    let names: Vec<&str> = WebEngine::ALL.iter().map(|engine| engine.name()).collect();
    let save = saving(&cfg, |config, at: usize| config.web_engine = WebEngine::ALL[at]);
    let (engine_button, set_engine) = crate::select_row::compact(&names, engine_at(now.web_engine), save);
    engine_button.set_sensitive(now.search_web);
    engine_row.append(&engine_button);
    web.append(&engine_row);
    add_card(&web);
    let (save, engine) = (saving(&cfg, |config, on| config.search_web = on), engine_button.clone());
    web_switch.connect_state_set(move |_, on| {
        save(on);
        engine.set_sensitive(on);
        glib::Propagation::Proceed
    });

    let assistant = canopy_assistant::Card::new(window, &cfg);
    add_card(&assistant.root);

    // Teclas rápidas e historial
    let memory = card();
    let keys = row_with_note(t("settings_canopy.reset_quick_keys_title"), Some(t("settings_canopy.reset_quick_keys_desc")));
    keys.append(&erase_button(window, "reset_quick_keys", QuickKeys::reset).0);
    memory.append(&keys);
    memory.append(&separator());
    let history = row_with_note(t("settings_canopy.search_history_title"), Some(t("settings_canopy.search_history_desc")));
    history.append(&erase_button(window, "search_history", History::forget).0);
    memory.append(&history);
    add_card(&memory);

    // Resultados del sistema
    let system = card();
    system.append(&row_with_note(t("settings_canopy.system_results_title"), Some(t("settings_canopy.system_results_desc"))));
    let item = |key: &str, on: bool, edit: fn(&mut CanopyConfig, bool)| {
        let (row, switch) = switch_row(t(key), on, saving(&cfg, edit));
        system.append(&separator());
        system.append(&row);
        (row, switch)
    };
    let (_, apps) = item("settings_canopy.item_apps", now.show_apps, |config, on| config.show_apps = on);
    let (files_row, files) = item("settings_canopy.item_files", now.show_files, |config, on| config.show_files = on);
    let info = button::info(t("settings_canopy.files_info_tooltip"));
    let (weak, shared) = (window.downgrade(), cfg.clone());
    info.connect_clicked(move |_| {
        if let Some(window) = weak.upgrade() {
            canopy_sheets::file_kinds(&window, &shared);
        }
    });
    // Entre el nombre y el interruptor.
    files_row.insert_child_after(&info, files_row.first_child().as_ref());
    let (_, folders) = item("settings_canopy.item_folders", now.show_folders, |config, on| config.show_folders = on);
    let (_, menus) = item("settings_canopy.item_menu_items", now.show_menu_items, |config, on| config.show_menu_items = on);
    let (_, sums) = item("settings_canopy.item_calculations", now.show_calculations, |config, on| config.show_calculations = on);
    add_card(&system);

    // Portapapeles
    let clips = card();
    let header = row_with_note(t("settings_canopy.clipboard_results_title"), Some(t("settings_canopy.clipboard_results_desc")));
    let clips_switch = malus_de_ui::switch::MacSwitch::new(now.show_clipboard);
    clips_switch.set_valign(Align::Start);
    header.append(clips_switch.widget());
    clips.append(&header);
    clips.append(&separator());
    let keep = row(t("settings_canopy.clipboard_retention_label"));
    let save = saving(&cfg, |config, minutes| config.clipboard_retention_minutes = minutes);
    let (keep_button, set_keep) = select(RETENTION_OPTIONS, retention(now.clipboard_retention_minutes), save);
    keep_button.set_sensitive(now.show_clipboard);
    keep.append(&keep_button);
    clips.append(&keep);
    clips.append(&separator());
    let clear = GtkBox::builder().halign(Align::End).css_classes(["wifi-pref-row"]).build();
    clear.append(&erase_button(window, "clear_clipboard", clipboard::clear).0);
    clips.append(&clear);
    add_card(&clips);
    let (save, keep) = (saving(&cfg, |config, on| config.show_clipboard = on), keep_button.clone());
    clips_switch.connect_state_set(move |_, on| {
        save(on);
        keep.set_sensitive(on);
        glib::Propagation::Proceed
    });

    // Pie
    let footer = GtkBox::builder().spacing(10).halign(Align::End).margin_top(2).build();
    let (wrap, privacy) = button::pill(t("settings_canopy.search_privacy_btn"), surface::Pill::Soft);
    let (weak, shared) = (window.downgrade(), cfg.clone());
    privacy.connect_clicked(move |_| {
        if let Some(window) = weak.upgrade() {
            canopy_sheets::privacy(&window, &shared);
        }
    });
    footer.append(&wrap);
    footer.append(&sheets::help(&tf("settings_canopy.help_body", &[("max", &QuickKeys::MAX_LEN.to_string())])));
    pane.append(&footer);

    let refresh = move || {
        let loaded = CanopyConfig::load();
        // Antes que los interruptores: cada uno, al moverse, guarda lo que haya en `cfg`.
        cfg.replace(loaded.clone());
        web_switch.set_active(loaded.search_web);
        engine_button.set_sensitive(loaded.search_web);
        set_engine(engine_at(loaded.web_engine));
        assistant.reload();
        apps.set_active(loaded.show_apps);
        files.set_active(loaded.show_files);
        folders.set_active(loaded.show_folders);
        menus.set_active(loaded.show_menu_items);
        sums.set_active(loaded.show_calculations);
        clips_switch.set_active(loaded.show_clipboard);
        keep_button.set_sensitive(loaded.show_clipboard);
        set_keep(retention(loaded.clipboard_retention_minutes));
    };
    (scrolled, Rc::new(refresh))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_retention_shows_the_usual_one() {
        assert_eq!(retention(30), 30);
        assert_eq!(retention(10_080), 10_080);
        assert_eq!(retention(999), 480);
    }
}

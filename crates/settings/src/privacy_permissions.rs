//! Las páginas de permisos de Privacidad y seguridad: qué apps pueden usar cada cosa. Quién lo hace
//! cumplir depende de lo que sea: Flatpak, el portal o la propia barra de Malus.

use crate::menubar_pane::app_icon;
use crate::privacy_flatpak::{self as flatpak, App, Kind, Token};
use crate::privacy_system::{self as system, Portal};
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{list_row, note, rows, ListCard, ListOptions, Sheet, INSET, LINE_START};
use glib::Propagation;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Image, Label, Orientation, ScrolledWindow};
use malus_de_common::config::{AppAccess, PrivacyConfig};
use malus_de_common::i18n::{t, tf};
use malus_de_common::privacy::{self, Sensor, Usage};
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{list, surface};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

type Rgb = (f64, f64, f64);
pub(crate) const BLUE: [Rgb; 2] = [(0.259, 0.565, 0.976), (0.235, 0.518, 0.949)];
pub(crate) const GRAY: [Rgb; 2] = [(0.60, 0.61, 0.63), (0.47, 0.48, 0.51)];
const CYAN: [Rgb; 2] = [(0.27, 0.78, 0.92), (0.14, 0.66, 0.84)];
const GREEN: [Rgb; 2] = [(0.30, 0.80, 0.42), (0.18, 0.67, 0.31)];
const ORANGE: [Rgb; 2] = [(1.00, 0.64, 0.20), (0.93, 0.50, 0.10)];
const RED: [Rgb; 2] = [(1.00, 0.38, 0.35), (0.90, 0.24, 0.22)];
const PINK: [Rgb; 2] = [(0.99, 0.37, 0.52), (0.88, 0.22, 0.40)];
const BROWN: [Rgb; 2] = [(0.72, 0.64, 0.54), (0.58, 0.50, 0.41)];

/// De qué trata una página.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Location,
    Flatpak(Kind),
    /// El micrófono o el sonido del equipo, que se silencian a cualquier app.
    Sound(Sensor),
}

pub(crate) struct Topic {
    pub page: Page,
    pub id: &'static str,
    pub icon: &'static str,
    pub colors: [Rgb; 2],
    title: &'static str,
    about: &'static str,
}

const fn topic(page: Page, id: &'static str, icon: &'static str, colors: [Rgb; 2], title: &'static str, about: &'static str) -> Topic {
    Topic { page, id, icon, colors, title, about }
}

macro_rules! topics {
    ($(($page:expr, $id:literal, $icon:literal, $colors:expr, $key:literal)),+ $(,)?) => {
        &[$(topic($page, concat!("privacy-", $id), concat!($icon, "-symbolic"), $colors,
            concat!("settings_privacy.", $key), concat!("settings_privacy.", $key, "_about"))),+]
    };
}

pub(crate) const LOCATION: &[Topic] = topics![(Page::Location, "location", "find-location", BLUE, "location")];

/// Lo que es de quien usa el equipo.
pub(crate) const DATA: &[Topic] = topics![
    (Page::Flatpak(Kind::FullDisk), "full-disk", "drive-harddisk", GRAY, "full_disk"),
    (Page::Flatpak(Kind::Files), "files", "folder", CYAN, "files"),
    (Page::Flatpak(Kind::Calendars), "calendars", "x-office-calendar", RED, "calendars"),
    (Page::Flatpak(Kind::Contacts), "contacts", "avatar-default", BROWN, "contacts"),
    (Page::Flatpak(Kind::Passwords), "passwords", "dialog-password", GRAY, "passwords"),
    (Page::Flatpak(Kind::Photos), "photos", "image-x-generic", ORANGE, "photos"),
    (Page::Flatpak(Kind::Music), "music", "audio-x-generic", PINK, "music"),
];

/// Lo que es del equipo.
pub(crate) const DEVICE: &[Topic] = topics![
    (Page::Flatpak(Kind::Automation), "automation", "emblem-system", GRAY, "automation"),
    (Page::Flatpak(Kind::Bluetooth), "bluetooth", "bluetooth-active", BLUE, "bluetooth"),
    (Page::Flatpak(Kind::Camera), "camera", "camera-web", GREEN, "camera"),
    (Page::Flatpak(Kind::Control), "control", "computer", BLUE, "control"),
    (Page::Sound(Sensor::SystemAudio), "system-audio", "media-record", RED, "system_audio"),
    (Page::Flatpak(Kind::DevTools), "dev-tools", "utilities-terminal", GRAY, "dev_tools"),
    (Page::Sound(Sensor::Microphone), "microphone", "audio-input-microphone", ORANGE, "microphone"),
    (Page::Flatpak(Kind::Input), "input", "input-keyboard", GRAY, "input"),
    (Page::Flatpak(Kind::Network), "network", "web-browser", BLUE, "network"),
];

pub(crate) fn all() -> impl Iterator<Item = &'static Topic> {
    LOCATION.iter().chain(DATA).chain(DEVICE)
}

impl Topic {
    pub(crate) fn title(&self) -> &'static str {
        t(self.title)
    }
}

// ---- Qué apps hay ------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Entry {
    /// El identificador de la app o la clave con la que la conoce la barra.
    key: String,
    name: String,
    icon: String,
    pub allowed: bool,
    /// Se añadió aquí: se puede quitar de la lista.
    removable: bool,
    /// La usó en las últimas 24 horas.
    recent: bool,
    folders: Vec<(Token, bool)>,
}

fn portal_entries(portal: Portal, apps: &[App]) -> Vec<Entry> {
    let now = privacy::now();
    let entry = |(id, answer): (String, Vec<String>)| {
        let app = apps.iter().find(|app| app.id == id);
        let known = app.is_none().then(|| malus_de_common::apps::application_for_window(&id)).flatten();
        let (name, icon) = match (app, known) {
            (Some(app), _) => (app.name.clone(), app.icon.clone()),
            (None, Some(app)) => (app.name, app.icon),
            _ => (id.clone(), id.clone()),
        };
        let recent = system::used_lately(&answer, now);
        Entry { allowed: system::portal_allows(&answer), key: id, name, icon, removable: false, recent, folders: Vec::new() }
    };
    // El portal apunta con un nombre vacío a las apps que no se identifican.
    portal.load().into_iter().filter(|(id, _)| !id.is_empty()).map(entry).collect()
}

fn sound_entries(sensor: Sensor) -> Vec<Entry> {
    let (config, usage) = (PrivacyConfig::load(), Usage::load());
    let access = sound_access(&config, sensor);
    let keys: BTreeSet<&String> = usage
        .0
        .iter()
        .filter(|(_, app)| app.last(sensor) > 0)
        .map(|(key, _)| key)
        .chain(&access.allowed)
        .chain(&access.blocked)
        .collect();
    let entry = |key: &String| {
        let app = usage.0.get(key);
        Entry {
            name: app.map(|a| a.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| key.clone()),
            icon: app.map(|a| a.icon.clone()).unwrap_or_default(),
            allowed: access.allows(key, config.lockdown_mode),
            key: key.clone(),
            removable: false,
            recent: false,
            folders: Vec::new(),
        }
    };
    keys.into_iter().map(entry).collect()
}

fn sound_access(config: &PrivacyConfig, sensor: Sensor) -> &AppAccess {
    if sensor == Sensor::SystemAudio { &config.system_audio } else { &config.microphone }
}

/// Las apps de una página, por su nombre. Lee archivos y pregunta al portal: nunca en el hilo de la ventana.
pub(crate) fn entries(page: Page, apps: &[App]) -> Vec<Entry> {
    let mut found = match page {
        Page::Location => portal_entries(Portal::Location, apps),
        Page::Sound(sensor) => sound_entries(sensor),
        Page::Flatpak(kind) => {
            let from_app = |app: &App| {
                let access = app.access(kind)?;
                Some(Entry {
                    key: app.id.clone(),
                    name: app.name.clone(),
                    icon: app.icon.clone(),
                    allowed: access.allowed,
                    removable: access.added,
                    recent: false,
                    folders: if kind == Kind::Files { app.folders() } else { Vec::new() },
                })
            };
            let mut found: Vec<Entry> = apps.iter().filter_map(from_app).collect();
            if kind == Kind::Camera {
                for asked in portal_entries(Portal::Camera, apps) {
                    match found.iter_mut().find(|entry| entry.key == asked.key) {
                        Some(entry) => entry.allowed |= asked.allowed,
                        None => found.push(asked),
                    }
                }
            }
            found
        }
    };
    found.sort_by_key(|entry| entry.name.to_lowercase());
    found
}

fn find<'a>(apps: &'a [App], id: &str) -> std::io::Result<&'a App> {
    apps.iter().find(|app| app.id == id).ok_or_else(|| std::io::ErrorKind::NotFound.into())
}

/// Da o quita el permiso a una app.
fn set(page: Page, key: &str, allow: bool) -> Result<(), String> {
    let text = |err: &dyn std::fmt::Display| err.to_string();
    match page {
        Page::Location => Portal::Location.set(key, allow).map_err(|e| text(&e)),
        Page::Sound(sensor) => {
            let mut config = PrivacyConfig::load();
            let access = if sensor == Sensor::SystemAudio { &mut config.system_audio } else { &mut config.microphone };
            access.set(key, allow);
            config.save().map_err(|e| text(&e))
        }
        Page::Flatpak(kind) => {
            let apps = flatpak::load();
            let app = find(&apps, key);
            if kind == Kind::Camera {
                let asked = Portal::Camera.load().contains_key(key);
                if asked {
                    Portal::Camera.set(key, allow).map_err(|e| text(&e))?;
                }
                match app {
                    Ok(app) if app.access(kind).is_some() || !asked => return app.set(kind, allow).map_err(|e| text(&e)),
                    _ => return Ok(()),
                }
            }
            app.and_then(|app| app.set(kind, allow)).map_err(|e| text(&e))
        }
    }
}

/// Quita de la lista a una app añadida aquí.
fn forget(kind: Kind, key: &str) -> Result<(), String> {
    find(&flatpak::load(), key).and_then(|app| app.forget(kind)).map_err(|e| e.to_string())
}

fn set_folder(key: &str, folder: &Token, allow: bool) -> Result<(), String> {
    find(&flatpak::load(), key).and_then(|app| app.set_folder(folder, allow)).map_err(|e| e.to_string())
}

/// El nombre con el que se conoce una carpeta que Flatpak llama `xdg-download/Juegos`.
fn folder_name(token: &Token) -> String {
    let raw = token.folder().unwrap_or_default();
    if ["/mnt", "/media", "/run/media"].contains(&raw) {
        return t("settings_privacy.folder_disks").to_string();
    }
    let (base, rest) = raw.split_once('/').map_or((raw, ""), |(base, rest)| (base, rest));
    let key = match base {
        "home" | "~" if rest.is_empty() => "settings_privacy.folder_home",
        "xdg-desktop" => "settings_privacy.folder_desktop",
        "xdg-documents" => "settings_privacy.folder_documents",
        "xdg-download" => "settings_privacy.folder_downloads",
        "xdg-videos" => "settings_privacy.folder_videos",
        "xdg-public-share" => "settings_privacy.folder_public",
        "xdg-templates" => "settings_privacy.folder_templates",
        _ => return raw.to_string(),
    };
    if rest.is_empty() { t(key).to_string() } else { format!("{} › {rest}", t(key)) }
}

// ---- La página ---------------------------------------------------------------------------

fn can_add(page: Page) -> bool {
    use Kind::*;
    matches!(page, Page::Flatpak(FullDisk | Bluetooth | Control | DevTools | Input | Network))
}

struct PermissionPane {
    window: ApplicationWindow,
    topic: &'static Topic,
    card: ListCard,
    /// La tarjeta con su nota, y el texto que se ve en su lugar mientras nadie lo haya pedido.
    listed: GtkBox,
    empty: Label,
    /// Interruptor general, si lo hay: localización y cámara.
    general: Option<(MacSwitch, GtkBox)>,
    location_note: Label,
    shown: RefCell<Vec<Entry>>,
}

pub(crate) fn build(window: &ApplicationWindow, topic: &'static Topic) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let (scrolled, column) = crate::privacy_pane::page();
    let about = GtkBox::builder().margin_start(INSET).margin_end(INSET).margin_top(9).margin_bottom(10).build();
    about.append(&Label::builder().label(t(topic.about)).css_classes(["privacy-about"]).wrap(true).xalign(0.0).hexpand(true).build());
    let adds = can_add(topic.page);
    let options = ListOptions { header: Some(&about), min_height: 0, accent: false, selectable: adds, bar: adds.then_some(false) };
    let card = ListCard::lined(options);
    card.list.set_placeholder(Some(
        &Label::builder().label(t("settings_privacy.no_items")).css_classes(["privacy-about"]).margin_top(7).margin_bottom(7).build(),
    ));

    let general = match topic.page {
        Page::Location => Some(t("settings_privacy.location_switch")),
        Page::Flatpak(Kind::Camera) => Some(t("settings_privacy.camera_switch")),
        _ => None,
    }
    .map(|text| {
        let switch = MacSwitch::new(true);
        let about = if topic.page == Page::Location { "settings_privacy.location_switch_about" } else { "settings_privacy.camera_switch_about" };
        let row = list::row(text, Some(t(about)), switch.widget());
        column.append(&rows(&[row.clone()]));
        (switch, row)
    });

    let listed = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).build();
    listed.append(&card.root);
    let location_note = note(t("settings_privacy.location_recent"));
    if topic.page == Page::Location {
        let line = GtkBox::builder().spacing(8).margin_start(INSET).visible(false).build();
        line.append(&recent_mark());
        line.append(&location_note);
        listed.append(&line);
    }
    let footnote = note(t(match topic.page {
        Page::Sound(_) => "settings_privacy.sound_note",
        Page::Location => "settings_privacy.location_note",
        Page::Flatpak(Kind::Input) => "settings_privacy.input_note",
        Page::Flatpak(Kind::Camera) => "settings_privacy.camera_note",
        _ => "settings_privacy.flatpak_note",
    }));
    footnote.set_margin_start(INSET);
    footnote.set_margin_end(INSET);
    listed.append(&footnote);
    column.append(&listed);

    let empty = Label::builder()
        .label(tf("settings_privacy.empty_page", &[("what", topic.title())]))
        .css_classes(["privacy-empty"])
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .max_width_chars(46)
        .halign(Align::Center)
        .margin_top(if general.is_some() { 90 } else { 170 })
        .visible(false)
        .build();
    column.append(&empty);

    let pane = Rc::new(PermissionPane {
        window: window.clone(),
        topic,
        card,
        listed,
        empty,
        general,
        location_note,
        shown: RefCell::default(),
    });
    pane.connect();
    (scrolled, Rc::new(move || pane.refresh()))
}

/// La flecha de lo que se ha usado hace poco.
fn recent_mark() -> Image {
    let mark = Image::builder().icon_name("find-location-symbolic").pixel_size(12).valign(Align::Center).build();
    mark.add_css_class("dim-label");
    mark
}

impl PermissionPane {
    fn connect(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        self.card.list.connect_selected_rows_changed(move |list| {
            let Some(pane) = me.upgrade() else { return };
            let removable = list.selected_row().and_then(|row| pane.shown.borrow().get(row.index() as usize).map(|e| e.removable));
            pane.card.remove.set_sensitive(removable == Some(true));
        });
        let me = Rc::downgrade(self);
        self.card.remove.connect_clicked(move |_| {
            let Some(pane) = me.upgrade() else { return };
            let key = pane.card.list.selected_row().and_then(|row| pane.shown.borrow().get(row.index() as usize).map(|e| e.key.clone()));
            if let (Some(key), Page::Flatpak(kind)) = (key, pane.topic.page) {
                pane.run(move || forget(kind, &key));
            }
        });
        let me = Rc::downgrade(self);
        self.card.add.connect_clicked(move |_| {
            if let Some(pane) = me.upgrade() {
                pane.choose_app();
            }
        });
        let Some((switch, _)) = &self.general else { return };
        let me = Rc::downgrade(self);
        switch.connect_state_set(move |switch, on| {
            let Some(pane) = me.upgrade() else { return Propagation::Proceed };
            if pane.topic.page == Page::Location {
                system::set_location(on);
                pane.refresh();
                return Propagation::Proceed;
            }
            switch.set_sensitive(false);
            in_background(
                move || system::set(system::Switch::Camera, on),
                move |outcome| {
                    if let Some((switch, _)) = &pane.general {
                        switch.set_sensitive(true);
                    }
                    pane.refresh();
                    if let Err(failure) = outcome {
                        crate::users_sheets::show_failure(&pane.window, t("settings_privacy.err_title"), failure);
                    }
                },
            );
            Propagation::Proceed
        });
    }

    /// Hace un cambio y vuelve a leer lo que ha quedado.
    fn run(self: &Rc<Self>, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let me = Rc::downgrade(self);
        in_background(work, move |outcome| {
            let Some(pane) = me.upgrade() else { return };
            pane.refresh();
            if let Err(err) = outcome {
                crate::mac_dialogs::show_mac_alert(&pane.window, t("settings_privacy.err_title"), &err);
            }
        });
    }

    fn refresh(self: &Rc<Self>) {
        let (me, page) = (Rc::downgrade(self), self.topic.page);
        in_background(
            move || {
                let general = match page {
                    Page::Location => system::location_on(),
                    _ => Some(system::camera_on()),
                };
                (general, entries(page, &flatpak::load()))
            },
            move |(general, entries)| {
                if let Some(pane) = me.upgrade() {
                    pane.show(general, entries);
                }
            },
        );
    }

    fn show(self: &Rc<Self>, general: Option<bool>, entries: Vec<Entry>) {
        if let Some((switch, _)) = &self.general {
            switch.set_active(general.unwrap_or(false));
            switch.set_sensitive(general.is_some());
        }
        let on = self.general.is_none() || general == Some(true);
        let has_list = !entries.is_empty() || can_add(self.topic.page);
        self.listed.set_visible(has_list);
        self.empty.set_visible(!has_list);
        self.card.list.set_sensitive(on);
        if let Some(line) = self.location_note.parent() {
            line.set_visible(entries.iter().any(|entry| entry.recent));
        }
        if *self.shown.borrow() == entries && self.card.list.row_at_index(0).is_some() {
            return;
        }
        let chosen = self.card.list.selected_row().map(|row| row.index());
        self.card.set_rows(entries.iter().map(|entry| self.row(entry)).collect());
        self.shown.replace(entries);
        self.card.remove.set_sensitive(false);
        if let Some(row) = chosen.and_then(|index| self.card.list.row_at_index(index)) {
            self.card.list.select_row(Some(&row));
        }
    }

    fn row(self: &Rc<Self>, entry: &Entry) -> GtkBox {
        let head = list_row(Some(&app_icon(&entry.icon)), &entry.name, 34);
        let toggle = |on: bool, change: Box<dyn Fn(&Rc<Self>, bool)>| {
            let switch = MacSwitch::new(on);
            let me = Rc::downgrade(self);
            switch.connect_state_set(move |_, on| {
                if let Some(pane) = me.upgrade() {
                    change(&pane, on);
                }
                Propagation::Proceed
            });
            switch.set_valign(Align::Center);
            switch
        };
        let (page, key) = (self.topic.page, entry.key.clone());
        if entry.folders.is_empty() {
            if entry.recent {
                head.append(&recent_mark());
            }
            let switch = toggle(entry.allowed, Box::new(move |pane, on| {
                let key = key.clone();
                pane.run(move || set(page, &key, on));
            }));
            switch.widget().update_property(&[gtk4::accessible::Property::Label(&entry.name)]);
            head.append(switch.widget());
            return head;
        }
        // Las carpetas, debajo de su app y cada una con su interruptor.
        let column = GtkBox::builder().orientation(Orientation::Vertical).margin_bottom(4).build();
        column.append(&head);
        for (folder, on) in &entry.folders {
            let line = GtkBox::builder().spacing(9).height_request(28).margin_start(LINE_START as i32).margin_end(INSET).build();
            let name = folder_name(folder);
            line.append(&Label::builder().label(&name).css_classes(["mui-row-subtitle"]).xalign(0.0).hexpand(true).build());
            let (key, folder) = (key.clone(), folder.clone());
            let switch = toggle(*on, Box::new(move |pane, on| {
                let (key, folder) = (key.clone(), folder.clone());
                pane.run(move || set_folder(&key, &folder, on));
            }));
            switch.widget().update_property(&[gtk4::accessible::Property::Label(&format!("{}: {name}", entry.name))]);
            line.append(switch.widget());
            column.append(&line);
        }
        column
    }

    /// Hoja con las apps Flatpak que no están en la lista.
    fn choose_app(self: &Rc<Self>) {
        let listed: Vec<String> = self.shown.borrow().iter().map(|entry| entry.key.clone()).collect();
        let me = Rc::downgrade(self);
        in_background(flatpak::load, move |apps| {
            let Some(pane) = me.upgrade() else { return };
            let apps: Vec<App> = apps.into_iter().filter(|app| !listed.contains(&app.id)).collect();
            if apps.is_empty() {
                let body = t("settings_privacy.add_none_body");
                return crate::mac_dialogs::show_mac_alert(&pane.window, t("settings_privacy.add_none_title"), body);
            }
            let sheet = Sheet::plain(&pane.window, pane.topic.title(), 380);
            sheet.body.append(&crate::sharing_sheets::title(&tf("settings_privacy.add_title", &[("what", pane.topic.title())])));
            let card = ListCard::scrolling(ListOptions { header: None, min_height: 240, accent: true, selectable: true, bar: None });
            card.set_rows(apps.iter().map(|app| list_row(Some(&app_icon(&app.icon)), &app.name, 30)).collect());
            sheet.body.append(&card.root);
            sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
            let add = sheet.button(t("settings_privacy.add_btn"), surface::Pill::Accent);
            add.set_sensitive(false);
            let go = add.clone();
            card.list.connect_selected_rows_changed(move |list| go.set_sensitive(list.selected_row().is_some()));
            let (list, dialog) = (card.list.clone(), sheet.dialog.clone());
            add.connect_clicked(move |_| {
                let id = list.selected_row().and_then(|row| apps.get(row.index() as usize)).map(|app| app.id.clone());
                if let Some(id) = id {
                    let page = pane.topic.page;
                    pane.run(move || set(page, &id, true));
                }
                crate::close_attached_modal(&dialog);
            });
            // Doble clic o Intro sobre una app la añaden.
            card.list.set_activate_on_single_click(false);
            card.list.connect_row_activated(move |_, _| add.emit_clicked());
            sheet.present();
            card.list.grab_focus();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_have_a_name() {
        let app_folder = |value: &str| {
            let dir = std::env::temp_dir().join(format!("malus-carpetas-{}", std::process::id()));
            let active = dir.join("app/org.demo.App/current/active");
            std::fs::create_dir_all(&active).unwrap();
            std::fs::write(active.join("metadata"), format!("[Context]\nfilesystems={value};\n")).unwrap();
            std::env::set_var("FLATPAK_SYSTEM_DIR", &dir);
            std::env::set_var("FLATPAK_USER_DIR", dir.join("mio"));
            let apps = flatpak::load();
            let found = entries(Page::Flatpak(Kind::Files), &apps);
            std::fs::remove_dir_all(&dir).unwrap();
            found[0].folders.iter().map(|(token, _)| folder_name(token)).collect::<Vec<_>>()
        };
        assert_eq!(app_folder("xdg-download/Juegos"), [format!("{} › Juegos", t("settings_privacy.folder_downloads"))]);
        assert_eq!(app_folder("home"), [t("settings_privacy.folder_home")]);
        assert_eq!(app_folder("~/Juegos"), ["~/Juegos"]);
        assert_eq!(app_folder("/run/media"), [t("settings_privacy.folder_disks")]);
    }

    #[test]
    fn every_page_has_its_texts() {
        let mut ids = BTreeSet::new();
        for topic in all() {
            assert!(ids.insert(topic.id), "{}", topic.id);
            for key in [topic.title, topic.about] {
                assert_ne!(t(key), key, "falta {key}");
            }
        }
    }
}

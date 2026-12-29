//! Privacidad y seguridad: la página principal y la de Análisis y mejoras. Los permisos de las apps están en
//! [`crate::privacy_permissions`] y lo que protege el equipo, en [`crate::privacy_security`].

use crate::mac_dialogs::{show_mac_alert, show_mac_confirm};
use crate::privacy_flatpak as flatpak;
use crate::privacy_permissions::{self as permissions, Topic, BLUE, GRAY};
use crate::privacy_security as security;
use crate::privacy_system as system;
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{help, note, rows, select_row, INSET};
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;
use gio::prelude::*;
use glib::Propagation;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Image, Label, Orientation, Overlay, PolicyType, ScrolledWindow, Stack};
use malus_de_common::config::PrivacyConfig;
use malus_de_common::crash;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{badge, button, list, surface};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub const PRIVACY_PANEL_ID: &str = "privacy";
const ANALYTICS: &str = "privacy-analytics";

pub(crate) type Refresh = Rc<dyn Fn()>;
pub(crate) type Navigate = Rc<dyn Fn(&str)>;

pub fn is_privacy_subpanel(id: &str) -> bool {
    privacy_subpanel_title(id).is_some()
}

pub fn privacy_subpanel_title(id: &str) -> Option<&'static str> {
    let key = match id {
        PRIVACY_PANEL_ID => "settings_privacy.title",
        ANALYTICS => "settings_privacy.analytics",
        security::DISK => "settings_privacy.disk",
        security::ACCESSORIES => "settings_privacy.accessories_title",
        security::UPDATES => "settings_privacy.updates",
        security::LOCKDOWN => "settings_privacy.lockdown",
        _ => return permissions::all().find(|topic| topic.id == id).map(Topic::title),
    };
    Some(t(key))
}

/// Construye cada página la primera vez que se abre y la vuelve a leer las demás.
pub fn create_privacy_pane_loader(window: &ApplicationWindow, stack: &Stack, navigate: Navigate) -> Rc<dyn Fn(&str)> {
    let (window, stack) = (window.clone(), stack.clone());
    let built: RefCell<HashMap<String, Refresh>> = RefCell::default();
    Rc::new(move |id: &str| {
        let known = built.borrow().get(id).cloned();
        let refresh = known.unwrap_or_else(|| {
            let (pane, refresh) = build(&window, id, &navigate);
            crate::configure_right_pane_widget(pane.upcast_ref());
            stack.add_named(&pane, Some(id));
            built.borrow_mut().insert(id.to_string(), refresh.clone());
            refresh
        });
        refresh();
    })
}

fn build(window: &ApplicationWindow, id: &str, navigate: &Navigate) -> (ScrolledWindow, Refresh) {
    match id {
        ANALYTICS => build_analytics(window),
        security::DISK => security::build_disk(window),
        security::ACCESSORIES => security::build_accessories(window),
        security::UPDATES => security::build_updates(window, navigate),
        security::LOCKDOWN => security::build_lockdown(window, navigate),
        _ => match permissions::all().find(|topic| topic.id == id) {
            Some(topic) => permissions::build(window, topic),
            None => build_main(window, navigate),
        },
    }
}

/// Un panel vacío que se desplaza, y donde va su contenido.
pub(crate) fn page() -> (ScrolledWindow, GtkBox) {
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).css_classes(["wifi-content-pane"]).valign(Align::Start).build();
    let scrolled = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).hexpand(true).vexpand(true).child(&column).build();
    (scrolled, column)
}

/// Tarjeta de cabecera: insignia, título, explicación (con un enlace al final) y, a la derecha, `end`.
pub(crate) fn banner(
    icon: (&str, [(f64, f64, f64); 2]),
    title: &str,
    about: &str,
    link: Option<(&str, Box<dyn Fn()>)>,
    end: Option<&gtk4::Widget>,
) -> (Overlay, Label) {
    let (row, label) = banner_row(icon, title, about, link, end);
    (surface::section_card(&row, WIFI_CARD_SQUIRCLE_RADIUS), label)
}

/// El contenido de [`banner`], para una tarjeta con más filas.
pub(crate) fn banner_row(
    icon: (&str, [(f64, f64, f64); 2]),
    title: &str,
    about: &str,
    link: Option<(&str, Box<dyn Fn()>)>,
    end: Option<&gtk4::Widget>,
) -> (GtkBox, Label) {
    let row = GtkBox::builder().spacing(12).margin_start(10).margin_end(10).margin_top(10).margin_bottom(11).build();
    let (name, [top, bottom]) = icon;
    let badge = badge::badge(28, name, 17, 13.0, top, bottom);
    row.append(&badge);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).build();
    texts.append(&Label::builder().label(title).css_classes(["mui-row-title"]).xalign(0.0).build());
    let label = Label::builder().label(about).css_classes(["mui-row-subtitle", "privacy-link"]).wrap(true).xalign(0.0).build();
    if let Some((text, open)) = link {
        let escape = |text: &str| glib::markup_escape_text(text).to_string();
        label.set_markup(&format!("{} <a href=\"details\">{}</a>", escape(about), escape(text)));
        label.connect_activate_link(move |_, _| {
            open();
            Propagation::Stop
        });
    }
    texts.append(&label);
    row.append(&texts);
    if let Some(end) = end {
        end.set_valign(Align::Start);
        row.append(end);
    }
    (row, label)
}

// ---- Página principal --------------------------------------------------------------------

/// Fila que abre otra página, con su estado debajo del nombre o a la derecha.
struct NavRow {
    button: Button,
    state: Label,
}

fn nav_row(icon: &str, [top, bottom]: [(f64, f64, f64); 2], title: &str, below: bool, id: &'static str, navigate: &Navigate) -> NavRow {
    let row = GtkBox::builder().spacing(9).build();
    let badge = badge::badge(20, icon, 12, 9.0, top, bottom);
    badge.set_valign(Align::Center);
    row.append(&badge);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).build();
    texts.append(&Label::builder().label(title).css_classes(["mui-row-title"]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build());
    row.append(&texts);
    let state = Label::builder().css_classes([if below { "mui-row-subtitle" } else { "mui-row-value" }]).xalign(0.0).build();
    if below {
        texts.append(&state);
    } else {
        row.append(&state);
    }
    row.append(&Image::builder().icon_name("go-next-symbolic").pixel_size(13).css_classes(["wifi-chevron"]).valign(Align::Center).build());
    let button = Button::builder().child(&row).has_frame(false).css_classes(["privacy-nav-row", if below { "tall" } else { "short" }]).build();
    let navigate = navigate.clone();
    button.connect_clicked(move |_| navigate(id));
    NavRow { button, state }
}

fn nav_card(rows: &[&NavRow]) -> Overlay {
    let group = list::Grouped::section(WIFI_CARD_SQUIRCLE_RADIUS);
    for row in rows {
        group.append(&row.button);
    }
    group.root
}

pub(crate) fn on_off(on: bool) -> &'static str {
    t(if on { "settings_privacy.status_on" } else { "settings_privacy.status_off" })
}

fn apps_text(count: usize) -> String {
    match count {
        0 => t("settings_privacy.apps_none").to_string(),
        1 => t("settings_privacy.apps_one").to_string(),
        n => tf("settings_privacy.apps_many", &[("n", &n.to_string())]),
    }
}

/// Lo que enseña la página principal, que se lee entero fuera del hilo de la ventana.
struct Overview {
    /// Apps con permiso en cada página.
    counts: HashMap<&'static str, usize>,
    location: Option<bool>,
    camera: bool,
    encrypted: bool,
    guarded: bool,
    updates: bool,
    config: PrivacyConfig,
}

impl Overview {
    fn load() -> Self {
        let apps = flatpak::load();
        let count = |topic: &Topic| permissions::entries(topic.page, &apps).iter().filter(|entry| entry.allowed).count();
        Self {
            counts: permissions::all().map(|topic| (topic.id, count(topic))).collect(),
            location: system::location_on(),
            camera: system::camera_on(),
            encrypted: system::disks().iter().any(|disk| disk.is_system()),
            guarded: system::usb_guarded(),
            updates: system::updates_on(),
            config: PrivacyConfig::load(),
        }
    }
}

fn build_main(window: &ApplicationWindow, navigate: &Navigate) -> (ScrolledWindow, Refresh) {
    let (scrolled, column) = page();
    let parent = window.clone();
    let details: Box<dyn Fn()> = Box::new(move || crate::link_privacy::show_data_privacy(&parent));
    let hand = ("preferences-system-privacy-symbolic", BLUE);
    let link = Some((t("settings_privacy.details_link"), details));
    column.append(&banner(hand, t("settings_privacy.banner_title"), t("settings_privacy.banner_about"), link, None).0);

    let topic_rows = |topics: &'static [Topic], below: bool| -> Vec<(&'static str, NavRow)> {
        let row = |topic: &'static Topic| (topic.id, nav_row(topic.icon, topic.colors, topic.title(), below, topic.id, navigate));
        topics.iter().map(row).collect()
    };
    let mut topics = Vec::new();
    for (group, below) in [(permissions::LOCATION, false), (permissions::DATA, true), (permissions::DEVICE, false)] {
        let rows = topic_rows(group, below);
        column.append(&nav_card(&rows.iter().map(|(_, row)| row).collect::<Vec<_>>()));
        topics.extend(rows.into_iter().map(|(id, row)| (id, row.state, below)));
    }
    let plain = |icon, colors, key, id| nav_row(icon, colors, t(key), false, id, navigate);
    column.append(&nav_card(&[&plain("utilities-system-monitor-symbolic", BLUE, "settings_privacy.analytics", ANALYTICS)]));

    let section = Label::builder().label(t("settings_privacy.section_security")).css_classes(["wifi-section-title"]).xalign(0.0).margin_start(INSET).margin_top(14).build();
    column.append(&section);
    let sources = Select::new(&[t("settings_privacy.sources_installed"), t("settings_privacy.sources_trusted")], 1);
    let sources_row = select_row(t("settings_privacy.sources"), &sources);
    column.append(&rows(&[sources_row]));

    let disk = plain("system-lock-screen-symbolic", GRAY, "settings_privacy.disk", security::DISK);
    let accessories = plain("drive-removable-media-symbolic", GRAY, "settings_privacy.accessories", security::ACCESSORIES);
    let updates = plain("security-high-symbolic", BLUE, "settings_privacy.updates", security::UPDATES);
    column.append(&nav_card(&[&disk, &accessories, &updates]));
    let lockdown = plain("preferences-system-privacy-symbolic", BLUE, "settings_privacy.lockdown", security::LOCKDOWN);
    column.append(&nav_card(&[&lockdown]));
    let footnote = note(t("settings_privacy.lockdown_note"));
    footnote.set_margin_start(INSET);
    footnote.set_margin_end(INSET);
    column.append(&footnote);

    let footer = GtkBox::builder().spacing(8).halign(Align::End).margin_top(6).build();
    let (wrap, advanced) = button::pill(t("settings_privacy.advanced_btn"), surface::Pill::Soft);
    let parent = window.clone();
    advanced.connect_clicked(move |_| security::show_advanced(&parent));
    footer.append(&wrap);
    footer.append(&help(t("settings_privacy.help_body")));
    column.append(&footer);

    let parent = window.clone();
    sources.connect_changed(move |index| {
        change(&parent, |config| config.installed_apps_only = index == 0);
    });

    let show = move |now: Overview| {
        for (id, state, below) in &topics {
            let count = now.counts.get(id).copied().unwrap_or(0);
            let off = match *id {
                "privacy-location" => now.location != Some(true),
                "privacy-camera" => !now.camera,
                _ => false,
            };
            state.set_label(&match (off, below) {
                (true, _) => t("settings_privacy.status_off_fem").to_string(),
                (false, true) => apps_text(count),
                (false, false) => count.to_string(),
            });
        }
        // En modo hermético solo valen las instaladas.
        sources.set_selected_silent(if now.config.installed_apps_only || now.config.lockdown_mode { 0 } else { 1 });
        sources.set_sensitive(!now.config.lockdown_mode);
        disk.state.set_label(on_off(now.encrypted));
        accessories.state.set_label(security::accessories_text(&now.config, now.guarded));
        updates.state.set_label(on_off(now.updates));
        lockdown.state.set_label(on_off(now.config.lockdown_mode));
    };
    let show = Rc::new(show);
    let refresh = move || {
        let show = show.clone();
        in_background(Overview::load, move |now| show(now));
    };
    (scrolled, Rc::new(refresh))
}

/// Cambia `privacy.toml` a partir de lo que tenga ahora, por si otro lo ha cambiado.
pub(crate) fn change(window: &ApplicationWindow, edit: impl FnOnce(&mut PrivacyConfig)) {
    let mut config = PrivacyConfig::load();
    edit(&mut config);
    if let Err(err) = config.save() {
        show_mac_alert(window, t("settings_privacy.err_title"), &err.to_string());
    }
}

// ---- Análisis y mejoras ------------------------------------------------------------------

const RECENT: (&str, &str) = ("org.gnome.desktop.privacy", "remember-recent-files");

fn recent_settings() -> Option<gio::Settings> {
    let schema = gio::SettingsSchemaSource::default()?.lookup(RECENT.0, true)?;
    schema.has_key(RECENT.1).then(|| gio::Settings::new(RECENT.0))
}

fn build_analytics(window: &ApplicationWindow) -> (ScrolledWindow, Refresh) {
    let (scrolled, column) = page();
    let about = list::empty_row();
    about.append(&Label::builder().label(t("settings_privacy.analytics_about")).css_classes(["privacy-about"]).wrap(true).xalign(0.0).hexpand(true).build());
    let reports = MacSwitch::new(true);
    let recent = MacSwitch::new(true);
    let reports_row = list::row(t("settings_privacy.reports"), Some(t("settings_privacy.reports_about")), reports.widget());
    let recent_row = list::row(t("settings_privacy.recent"), Some(t("settings_privacy.recent_about")), recent.widget());
    let actions = list::empty_row();
    actions.set_halign(Align::End);
    let (wrap, clear) = button::pill(t("settings_privacy.recent_clear"), surface::Pill::Soft);
    actions.append(&wrap);
    let (wrap, details) = button::pill(t("settings_privacy.analytics_details"), surface::Pill::Soft);
    actions.append(&wrap);
    column.append(&rows(&[about, reports_row, recent_row, actions]));

    let parent = window.clone();
    reports.connect_state_set(move |_, on| {
        if let Err(err) = crash::set_offers_reports(on) {
            show_mac_alert(&parent, t("settings_privacy.err_title"), &err.to_string());
        }
        Propagation::Proceed
    });
    recent.connect_state_set(|_, on| {
        if let Some(settings) = recent_settings() {
            let _ = settings.set_boolean(RECENT.1, on);
        }
        Propagation::Proceed
    });
    let parent = window.clone();
    clear.connect_clicked(move |_| {
        let body = t("settings_privacy.recent_clear_body");
        show_mac_confirm(&parent, t("settings_privacy.recent_clear_title"), body, t("settings_privacy.recent_clear_confirm"), surface::Pill::Accent, || {
            if let Err(err) = gtk4::RecentManager::default().purge_items() {
                tracing::warn!("no se pudo vaciar la lista de archivos recientes: {err}");
            }
        });
    });
    let parent = window.clone();
    details.connect_clicked(move |_| crate::link_privacy::show_data_privacy(&parent));
    let refresh = move || {
        reports.set_active(crash::offers_reports());
        let settings = recent_settings();
        recent.set_active(settings.as_ref().is_none_or(|s| s.boolean(RECENT.1)));
        recent.set_sensitive(settings.is_some_and(|s| s.is_writable(RECENT.1)));
    };
    (scrolled, Rc::new(refresh))
}

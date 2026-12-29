//! Tiempo en pantalla: la página principal, la del código y lo que comparten las demás. El informe está en
//! [`crate::screentime_report`]; las apps y los sitios, en [`crate::screentime_apps`]; el horario y los límites, en
//! [`crate::screentime_schedule`], y las restricciones, en [`crate::screentime_content`].

use crate::mac_dialogs::{show_mac_alert, show_mac_confirm};
use crate::privacy_pane::{banner, banner_row, page};
pub(crate) use crate::privacy_pane::{Navigate, Refresh};
use crate::screentime_chart::{Bar, Chart, Data, Ink, Unit};
use crate::sharing_sheets::{help, INSET};
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;
use crate::{screentime_apps as apps, screentime_code as code, screentime_content as content, screentime_report as report, screentime_schedule as schedule};
use glib::Propagation;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Image, Label, Orientation, Overlay, ScrolledWindow, Stack};
use malus_de_common::config::MenuBarConfig;
use malus_de_common::i18n::{t, tf};
use malus_de_common::screen_time::{Category, Group, ScreenTimeConfig};
use malus_de_common::usage::{duration, Log, Moment};
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{badge, button, list, surface};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

pub const SCREENTIME_PANEL_ID: &str = "screentime";
pub(crate) const REPORT: &str = "screentime-report";
pub(crate) const APPS: &str = "screentime-apps";
pub(crate) const ALWAYS: &str = "screentime-always";
pub(crate) const SCHEDULE: &str = "screentime-schedule";
pub(crate) const LIMITS: &str = "screentime-limits";
pub(crate) const CONTENT: &str = "screentime-content";
pub(crate) const PASSCODE: &str = "screentime-passcode";

type Colors = [(f64, f64, f64); 2];
pub(crate) const INDIGO: Colors = [(0.42, 0.38, 0.93), (0.33, 0.29, 0.82)];
pub(crate) const BLUE: Colors = [(0.20, 0.58, 0.98), (0.09, 0.47, 0.92)];
pub(crate) const GREEN: Colors = [(0.27, 0.78, 0.42), (0.16, 0.67, 0.32)];
pub(crate) const ORANGE: Colors = [(0.98, 0.60, 0.22), (0.92, 0.48, 0.12)];
pub(crate) const RED: Colors = [(0.95, 0.31, 0.30), (0.86, 0.20, 0.21)];
pub(crate) const PINK: Colors = [(0.94, 0.36, 0.56), (0.85, 0.25, 0.46)];

pub fn is_screentime_subpanel(id: &str) -> bool {
    screentime_subpanel_title(id).is_some()
}

pub fn screentime_subpanel_title(id: &str) -> Option<&'static str> {
    Some(t(match id {
        SCREENTIME_PANEL_ID | REPORT => "settings_screentime.panel_title",
        APPS => "settings_screentime.apps_title",
        ALWAYS => "settings_screentime.always_title",
        SCHEDULE => "settings_screentime.schedule_title",
        LIMITS => "settings_screentime.limits_title",
        CONTENT => "settings_screentime.content_title",
        PASSCODE => "settings_screentime.passcode_title",
        _ => return None,
    }))
}

/// Construye cada página la primera vez que se abre y vuelve a llenarla las demás.
pub fn create_screentime_pane_loader(window: &ApplicationWindow, stack: &Stack, navigate: Navigate) -> Rc<dyn Fn(&str)> {
    let (window, stack) = (window.clone(), stack.clone());
    let built: RefCell<HashMap<String, Refresh>> = RefCell::default();
    Rc::new(move |id: &str| {
        let known = built.borrow().get(id).cloned();
        let refresh = known.unwrap_or_else(|| {
            let (pane, refresh) = live_page(&window, &navigate, match id {
                REPORT => report::fill,
                APPS => apps::fill,
                ALWAYS => apps::fill_always,
                SCHEDULE => schedule::fill,
                LIMITS => schedule::fill_limits,
                CONTENT => content::fill,
                PASSCODE => fill_passcode,
                _ => fill_main,
            });
            crate::configure_right_pane_widget(pane.upcast_ref());
            stack.add_named(&pane, Some(id));
            built.borrow_mut().insert(id.to_string(), refresh.clone());
            refresh
        });
        refresh();
    })
}

/// Lo que necesita una página para trabajar.
#[derive(Clone)]
pub(crate) struct Page {
    pub window: ApplicationWindow,
    pub navigate: Navigate,
    refresh: Refresh,
}

impl Page {
    /// Vuelve a llenar la página, cuando acabe lo que se esté haciendo: suele pedirlo uno de sus controles.
    pub(crate) fn refresh(&self) {
        let refresh = self.refresh.clone();
        glib::idle_add_local_once(move || refresh());
    }

    /// Cambia la configuración a partir de la que haya ahora, sin rehacer la página.
    pub(crate) fn change(&self, edit: impl FnOnce(&mut ScreenTimeConfig)) {
        let mut config = ScreenTimeConfig::load();
        edit(&mut config);
        if let Err(err) = config.save() {
            show_mac_alert(&self.window, t("settings_screentime.save_error"), &err.to_string());
        }
    }

    /// Lo mismo, y la página se rehace con lo nuevo.
    pub(crate) fn update(&self, edit: impl FnOnce(&mut ScreenTimeConfig)) {
        self.change(edit);
        self.refresh();
    }
}

/// Una página que se vacía y se llena entera cada vez que cambia algo.
fn live_page(window: &ApplicationWindow, navigate: &Navigate, fill: fn(&Page, &GtkBox)) -> (ScrolledWindow, Refresh) {
    let (scrolled, column) = page();
    let page: Rc<OnceCell<Page>> = Rc::default();
    let own = page.clone();
    let refresh: Refresh = Rc::new(move || {
        while let Some(child) = column.first_child() {
            column.remove(&child);
        }
        if let Some(page) = own.get() {
            fill(page, &column);
        }
    });
    let _ = page.set(Page { window: window.clone(), navigate: navigate.clone(), refresh: refresh.clone() });
    (scrolled, refresh)
}

// ---- Piezas ------------------------------------------------------------------------------

/// «9:30» o «9:30 am», según el reloj de la barra. Con el de doce horas, las en punto van sin minutos.
pub(crate) fn clock(minute: u16) -> String {
    let (hour, minutes) = (minute / 60, minute % 60);
    if MenuBarConfig::load().clock_24h {
        return format!("{hour}:{minutes:02}");
    }
    let half = if hour < 12 { "am" } else { "pm" };
    match (hour + 11) % 12 + 1 {
        hour if minutes == 0 => format!("{hour} {half}"),
        hour => format!("{hour}:{minutes:02} {half}"),
    }
}

/// «23 de diciembre».
pub(crate) fn date(day: Moment) -> String {
    let at = glib::DateTime::from_unix_local(day.unix).ok();
    at.and_then(|d| d.format(t("settings_screentime.date")).ok()).unwrap_or_default().to_string()
}

pub(crate) fn weekday_name(weekday: u8) -> String {
    // El 4 de enero de 1970 fue domingo.
    let day = glib::DateTime::from_utc(1970, 1, 4 + i32::from(weekday), 12, 0, 0.0).ok();
    day.and_then(|d| d.format("%A").ok()).unwrap_or_default().to_string()
}

/// La letra de un día de la semana.
pub(crate) fn weekday_letter(weekday: u8) -> &'static str {
    let days = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
    match days[usize::from(weekday) % 7] {
        "sun" => t("config_ui.day_sun"),
        "mon" => t("config_ui.day_mon"),
        "tue" => t("config_ui.day_tue"),
        "wed" => t("config_ui.day_wed"),
        "thu" => t("config_ui.day_thu"),
        "fri" => t("config_ui.day_fri"),
        _ => t("config_ui.day_sat"),
    }
}

pub(crate) fn app_image(icon: &str, size: i32) -> Image {
    let image = if icon.starts_with('/') { Image::from_file(icon) } else { Image::from_icon_name(icon) };
    image.set_pixel_size(size);
    image
}

pub(crate) fn category_badge(category: &Category, size: i32) -> Overlay {
    let (icon, [top, bottom]) = match category.group {
        Group::All => ("screentime-all-symbolic", BLUE),
        Group::Entertainment => ("screentime-entertainment-symbolic", ORANGE),
        Group::Games => ("screentime-games-symbolic", RED),
        Group::Social => ("screentime-social-symbolic", GREEN),
        Group::Custom => ("screentime-custom-symbolic", PINK),
    };
    let badge = badge::badge(size, icon, size * 3 / 5, f64::from(size) * 0.45, top, bottom);
    badge.set_valign(Align::Center);
    badge
}

pub(crate) fn limit_text(minutes: u32) -> String {
    match minutes {
        0 => t("settings_screentime.no_limit").to_string(),
        n => tf("settings_screentime.limit_value", &[("time", &duration(n * 60))]),
    }
}

pub(crate) fn apps_text(count: usize) -> String {
    match count {
        0 => t("settings_screentime.apps_none").to_string(),
        1 => t("settings_screentime.apps_one").to_string(),
        n => tf("settings_screentime.apps_many", &[("n", &n.to_string())]),
    }
}

pub(crate) fn chevron() -> Image {
    Image::builder().icon_name("go-next-symbolic").pixel_size(13).css_classes(["wifi-chevron"]).valign(Align::Center).build()
}

/// Una fila entera que se puede pulsar.
pub(crate) fn row_button(content: &GtkBox, on_click: impl Fn() + 'static) -> Button {
    let button = Button::builder().child(content).has_frame(false).css_classes(["privacy-nav-row", "screentime-row"]).build();
    button.connect_clicked(move |_| on_click());
    button
}

/// Tarjeta con la cabecera de la página y, debajo, más filas.
pub(crate) fn header_card(icon: (&str, Colors), title: &str, about: &str, rows: &[&gtk4::Widget]) -> Overlay {
    let group = list::Grouped::section(WIFI_CARD_SQUIRCLE_RADIUS);
    group.append(&banner_row(icon, title, about, None, None).0);
    rows.iter().for_each(|row| group.append(*row));
    group.root
}

pub(crate) fn card_of(rows: &[&gtk4::Widget]) -> Overlay {
    let group = list::Grouped::section(WIFI_CARD_SQUIRCLE_RADIUS);
    rows.iter().for_each(|row| group.append(*row));
    group.root
}

/// Título de un grupo de tarjetas, con algo a la derecha si se da.
pub(crate) fn section(text: &str, end: Option<&gtk4::Widget>) -> GtkBox {
    let row = GtkBox::builder().margin_start(INSET).margin_end(INSET).margin_top(14).spacing(8).build();
    row.append(&Label::builder().label(text).css_classes(["wifi-section-title"]).xalign(0.0).hexpand(true).build());
    if let Some(end) = end {
        end.set_valign(Align::Center);
        row.append(end);
    }
    row
}

pub(crate) fn footnote(text: &str) -> Label {
    let note = crate::sharing_sheets::note(text);
    note.set_margin_start(INSET);
    note.set_margin_end(INSET);
    note
}

/// El `?` del final de una página, con botones delante si los hay.
pub(crate) fn footer(text: &str, buttons: &[&gtk4::Widget]) -> GtkBox {
    let row = GtkBox::builder().spacing(8).halign(Align::End).margin_top(6).build();
    buttons.iter().for_each(|button| row.append(*button));
    row.append(&help(text));
    row
}

pub(crate) fn switch_row(text: &str, on: bool, change: impl Fn(bool) + 'static) -> GtkBox {
    let switch = MacSwitch::new(on);
    switch.connect_state_set(move |_, on| {
        change(on);
        Propagation::Proceed
    });
    list::row(text, None, switch.widget())
}

// ---- Página principal --------------------------------------------------------------------

/// Los siete últimos días, hoy el último.
fn last_week(log: &Log) -> Data {
    let now = Moment::now();
    let days: Vec<(Moment, u32)> = (0..7).map(|n| now.plus_days(n - 6)).map(|day| (day, log.on(day).seconds())).collect();
    let bar = |(day, seconds): &(Moment, u32)| Bar {
        label: weekday_letter(day.weekday).to_string(),
        parts: vec![(Ink::Accent, *seconds)],
        name: if day.key() == now.key() { t("settings_screentime.today").to_string() } else { date(*day) },
    };
    let lived = report::lived(log, days.iter().map(|(day, _)| *day));
    let total: u32 = days.iter().map(|(_, seconds)| seconds).sum();
    Data { bars: days.iter().map(bar).collect(), average: Some(f64::from(total) / lived as f64), unit: Unit::Time, loose: true }
}

fn chart_card(page: &Page) -> Overlay {
    let data = last_week(&Log::load());
    let texts = GtkBox::builder().orientation(Orientation::Vertical).hexpand(true).build();
    texts.append(&Label::builder().label(t("settings_screentime.daily_average")).css_classes(["mui-row-title"]).xalign(0.0).build());
    let average = data.average.unwrap_or(0.0) as u32;
    texts.append(&Label::builder().label(duration(average)).css_classes(["screentime-big"]).xalign(0.0).build());
    let head = GtkBox::builder().build();
    head.append(&texts);
    let arrow = chevron();
    arrow.set_valign(Align::Start);
    arrow.set_margin_top(3);
    head.append(&arrow);
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).margin_top(9).margin_bottom(4).build();
    column.append(&head);
    let chart = Chart::new();
    chart.set(data);
    column.append(&chart.area);
    let navigate = page.navigate.clone();
    card_of(&[row_button(&column, move || navigate(REPORT)).upcast_ref()])
}

fn nav_row(page: &Page, icon: &str, [top, bottom]: Colors, title: &str, about: &str, id: &'static str) -> Button {
    let row = GtkBox::builder().spacing(12).build();
    let badge = badge::badge(28, icon, 17, 13.0, top, bottom);
    badge.set_valign(Align::Center);
    row.append(&badge);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).valign(Align::Center).build();
    texts.append(&Label::builder().label(title).css_classes(["mui-row-title"]).xalign(0.0).build());
    if !about.is_empty() {
        texts.append(&Label::builder().label(about).css_classes(["mui-row-subtitle"]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build());
    }
    row.append(&texts);
    row.append(&chevron());
    let navigate = page.navigate.clone();
    let button = row_button(&row, move || navigate(id));
    button.add_css_class("tall-row");
    button
}

fn limits_about(config: &ScreenTimeConfig) -> String {
    let limited = |c: &Category| {
        let own = config.limits_by_schedule() && config.schedules.iter().any(|s| s.limits.get(&c.id).is_some_and(|n| *n > 0));
        own || config.limit(&c.id, Moment::now().weekday) > 0
    };
    match config.all_categories().iter().filter(|c| limited(c)).count() {
        0 => t("settings_screentime.limits_about_row").to_string(),
        1 => t("settings_screentime.limits_one_row").to_string(),
        n => tf("settings_screentime.limits_some_row", &[("n", &n.to_string())]),
    }
}

fn fill_main(page: &Page, column: &GtkBox) {
    let config = ScreenTimeConfig::load();
    let parent = page.window.clone();
    let details: Box<dyn Fn()> = Box::new(move || show_mac_alert(&parent, t("settings_screentime.details_title"), t("settings_screentime.details_body")));
    let link = Some((t("settings_screentime.details"), details));
    column.append(&banner(("hourglass-symbolic", INDIGO), t("settings_screentime.panel_title"), t("settings_screentime.banner_about"), link, None).0);

    if config.activity_tracking {
        column.append(&chart_card(page));
    } else {
        let (wrap, on) = button::pill(t("settings_screentime.activity_turn_on"), surface::Pill::Soft);
        let row = list::row(t("settings_screentime.activity_off"), None, &wrap);
        let here = page.clone();
        on.connect_clicked(move |_| {
            let page = here.clone();
            code::unlocked(&here.window, move || page.update(|config| config.activity_tracking = true));
        });
        column.append(&card_of(&[row.upcast_ref()]));
    }

    let row = |icon, colors, title: &str, about: &str, id| nav_row(page, icon, colors, t(title), about, id);
    let web = crate::web_filter::Filter::load();
    let apps = row("screentime-apps-symbolic", BLUE, "settings_screentime.apps_title", &apps::summary(&config, &web), APPS);
    let always = row("screentime-always-symbolic", GREEN, "settings_screentime.always_title", &apps_text(apps::always(&config).len()), ALWAYS);
    column.append(&card_of(&[apps.upcast_ref(), always.upcast_ref()]));

    let when = if config.downtime { schedule::summary(&config) } else { t("settings_screentime.schedule_about_row").to_string() };
    let times = row("screentime-schedule-symbolic", INDIGO, "settings_screentime.schedule_title", &when, SCHEDULE);
    let limits = row("hourglass-symbolic", ORANGE, "settings_screentime.limits_title", &limits_about(&config), LIMITS);
    column.append(&card_of(&[times.upcast_ref(), limits.upcast_ref()]));

    let about = if config.restrictions.on { "settings_screentime.content_on_row" } else { "settings_screentime.content_about_row" };
    let content = row("screentime-content-symbolic", RED, "settings_screentime.content_title", t(about), CONTENT);
    column.append(&card_of(&[content.upcast_ref()]));
    let passcode = row("screentime-passcode-symbolic", BLUE, "settings_screentime.passcode_title", "", PASSCODE);
    column.append(&card_of(&[passcode.upcast_ref()]));
    column.append(&footer(t("settings_screentime.details_body"), &[]));
}

// ---- Código y administración ---------------------------------------------------------------

fn fill_passcode(page: &Page, column: &GtkBox) {
    let config = ScreenTimeConfig::load();
    let icon = ("screentime-passcode-symbolic", BLUE);
    column.append(&header_card(icon, t("settings_screentime.passcode_title"), t("settings_screentime.passcode_about"), &[]));

    let here = page.clone();
    let activity = switch_row(t("settings_screentime.activity"), config.activity_tracking, move |on| here.change(|c| c.activity_tracking = on));
    let actions = list::empty_row();
    actions.set_halign(Align::End);
    let (wrap, clear) = button::pill(t("settings_screentime.activity_clear"), surface::Pill::Soft);
    actions.append(&wrap);
    let parent = page.window.clone();
    clear.connect_clicked(move |_| {
        let (title, body) = (t("settings_screentime.activity_clear_title"), t("settings_screentime.activity_clear_body"));
        let window = parent.clone();
        show_mac_confirm(&parent, title, body, t("settings_screentime.activity_clear_ok"), surface::Pill::Destructive, move || {
            if let Err(err) = Log::clear() {
                show_mac_alert(&window, t("settings_screentime.save_error"), &err.to_string());
            }
        });
    });
    column.append(&card_of(&[activity.upcast_ref(), actions.upcast_ref()]));
    column.append(&footnote(t("settings_screentime.activity_note")));

    let row = GtkBox::builder().spacing(8).build();
    row.append(&Label::builder().label(t("settings_screentime.lock")).css_classes(["mui-row-title"]).xalign(0.0).hexpand(true).build());
    let state = t(if config.has_passcode() { "settings_screentime.state_on" } else { "settings_screentime.state_off" });
    row.append(&Label::builder().label(state).css_classes(["mui-row-value"]).build());
    row.append(&chevron());
    let here = page.clone();
    let lock = row_button(&row, move || code::show_options(&here));
    let lock = card_of(&[lock.upcast_ref()]);
    lock.set_margin_top(10);
    column.append(&lock);
    column.append(&footnote(t("settings_screentime.lock_note")));
    column.append(&footer(t("settings_screentime.passcode_help"), &[]));
}

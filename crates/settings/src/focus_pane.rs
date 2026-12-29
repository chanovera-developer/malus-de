//! Enfoque: la lista de perfiles, la página de cada uno y lo que se comparte de ellos. Sus hojas están en
//! [`crate::focus_sheets`], y las de horarios y filtros, en [`crate::focus_schedule`].

use crate::mac_dialogs::{show_mac_alert, show_mac_confirm};
use crate::privacy_pane::{page, Navigate, Refresh};
use crate::screentime_pane::{card_of, chevron, footer, footnote, row_button, section, BLUE, GREEN, INDIGO, ORANGE, PINK, RED};
use crate::sharing_sheets::INSET;
use crate::{focus_schedule as schedule, focus_sheets as sheets};
use glib::Propagation;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Label, Orientation, Overlay, Stack, Widget};
use malus_de_common::focus::{FocusConfig, FocusList, FocusModeConfig, DO_NOT_DISTURB};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::surface::Pill;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{badge, button, list};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

pub const FOCUS_PANEL_ID: &str = "focus";
pub const FOCUS_DETAIL_SUBPANEL_ID: &str = "focus-detail";
pub const FOCUS_STATUS_SUBPANEL_ID: &str = "focus-status";

pub(crate) type Colors = [(f64, f64, f64); 2];

/// Los colores que puede tener un perfil, en el orden en que se ofrecen.
pub(crate) const COLORS: [(&str, Colors); 10] = [
    ("red", RED),
    ("orange", ORANGE),
    ("yellow", [(0.98, 0.79, 0.20), (0.92, 0.68, 0.08)]),
    ("green", GREEN),
    ("mint", [(0.30, 0.80, 0.72), (0.18, 0.68, 0.61)]),
    ("teal", [(0.22, 0.70, 0.80), (0.11, 0.56, 0.68)]),
    ("blue", BLUE),
    ("indigo", INDIGO),
    ("purple", [(0.69, 0.40, 0.92), (0.58, 0.28, 0.82)]),
    ("pink", PINK),
];

pub fn is_focus_subpanel(id: &str) -> bool {
    matches!(id, FOCUS_PANEL_ID | FOCUS_DETAIL_SUBPANEL_ID | FOCUS_STATUS_SUBPANEL_ID)
}

pub(crate) fn colors(name: &str) -> Colors {
    COLORS.iter().find(|(id, _)| *id == name).map_or(INDIGO, |(_, colors)| *colors)
}

pub(crate) fn mode_badge(icon: &str, color: &str, size: i32) -> Overlay {
    let [top, bottom] = colors(color);
    let badge = badge::badge(size, icon, size * 3 / 5, f64::from(size) * 0.45, top, bottom);
    badge.set_valign(Align::Center);
    badge
}

/// Devuelve lo que abre cada página y lo que dice su título.
pub fn create_focus_pane_loader(window: &ApplicationWindow, stack: &Stack, navigate: Navigate) -> (Rc<dyn Fn(&str)>, Rc<dyn Fn(&str) -> Option<String>>) {
    let shown: Rc<RefCell<String>> = Rc::new(RefCell::new(DO_NOT_DISTURB.to_string()));
    let of = shown.clone();
    let title = move |id: &str| match id {
        FOCUS_PANEL_ID => Some(t("settings_focus.panel_title").to_string()),
        FOCUS_STATUS_SUBPANEL_ID => Some(t("settings_focus.status_title").to_string()),
        FOCUS_DETAIL_SUBPANEL_ID => FocusConfig::load().mode_by_id(&of.borrow()).map(|m| m.display_name().to_string()),
        _ => None,
    };
    let (window, stack) = (window.clone(), stack.clone());
    let built: RefCell<HashMap<String, Refresh>> = RefCell::default();
    let load = move |id: &str| {
        let known = built.borrow().get(id).cloned();
        let refresh = known.unwrap_or_else(|| {
            let fill = match id {
                FOCUS_DETAIL_SUBPANEL_ID => fill_detail,
                FOCUS_STATUS_SUBPANEL_ID => fill_status,
                _ => fill_main,
            };
            let refresh = live_page(&window, &stack, id, &navigate, &shown, fill);
            built.borrow_mut().insert(id.to_string(), refresh.clone());
            refresh
        });
        refresh();
    };
    (Rc::new(load), Rc::new(title))
}

/// Lo que necesita una página para trabajar.
#[derive(Clone)]
pub(crate) struct Page {
    pub window: ApplicationWindow,
    navigate: Navigate,
    refresh: Refresh,
    /// El perfil cuya página se ve.
    shown: Rc<RefCell<String>>,
}

impl Page {
    /// Vuelve a llenar la página, cuando acabe lo que se esté haciendo: suele pedirlo uno de sus controles.
    pub(crate) fn refresh(&self) {
        let refresh = self.refresh.clone();
        glib::idle_add_local_once(move || refresh());
    }

    pub(crate) fn open(&self, mode: &str) {
        self.shown.replace(mode.to_string());
        (self.navigate)(FOCUS_DETAIL_SUBPANEL_ID);
    }

    /// El perfil de la página, como esté guardado ahora.
    pub(crate) fn mode(&self) -> FocusModeConfig {
        FocusConfig::load().mode_by_id(&self.shown.borrow()).cloned().unwrap_or_default()
    }

    /// Cambia la configuración a partir de la que haya ahora, sin rehacer la página.
    pub(crate) fn change<T>(&self, edit: impl FnOnce(&mut FocusConfig) -> T) -> T {
        let mut config = FocusConfig::load();
        let out = edit(&mut config);
        if let Err(err) = config.save() {
            show_mac_alert(&self.window, t("settings_focus.save_error"), &err.to_string());
        }
        out
    }

    pub(crate) fn change_mode(&self, edit: impl FnOnce(&mut FocusModeConfig)) {
        self.change(|config| {
            if let Some(mode) = config.mode_by_id_mut(&self.shown.borrow()) {
                edit(mode);
            }
        });
    }

    /// Lo mismo, y la página se rehace con lo nuevo.
    pub(crate) fn update_mode(&self, edit: impl FnOnce(&mut FocusModeConfig)) {
        self.change_mode(edit);
        self.refresh();
    }
}

/// Una página que se vacía y se llena entera cada vez que cambia algo, también si el enfoque se enciende o se
/// apaga desde otro sitio.
fn live_page(window: &ApplicationWindow, stack: &Stack, id: &str, navigate: &Navigate, shown: &Rc<RefCell<String>>, fill: fn(&Page, &GtkBox)) -> Refresh {
    let (scrolled, column) = page();
    crate::configure_right_pane_widget(scrolled.upcast_ref());
    stack.add_named(&scrolled, Some(id));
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
    let _ = page.set(Page { window: window.clone(), navigate: navigate.clone(), refresh: refresh.clone(), shown: shown.clone() });
    if id == FOCUS_PANEL_ID {
        let active = || FocusConfig::load().active_mode_now().map(|m| m.id.clone());
        let (seen, again, weak) = (RefCell::new(active()), refresh.clone(), scrolled.downgrade());
        glib::timeout_add_seconds_local(1, move || {
            let Some(pane) = weak.upgrade() else { return glib::ControlFlow::Break };
            if pane.is_mapped() {
                let now = active();
                if seen.replace(now.clone()) != now {
                    again();
                }
            }
            glib::ControlFlow::Continue
        });
    }
    refresh
}

// ---- Piezas ------------------------------------------------------------------------------

pub(crate) fn title_label(text: &str) -> Label {
    Label::builder().label(text).css_classes(["mui-row-title"]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build()
}

/// Título y, debajo, un texto gris.
pub(crate) fn texts(title: &str, about: &str) -> GtkBox {
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).valign(Align::Center).build();
    texts.append(&title_label(title));
    if !about.is_empty() {
        texts.append(&Label::builder().label(about).css_classes(["mui-row-subtitle"]).xalign(0.0).wrap(true).max_width_chars(60).build());
    }
    texts
}

fn value(text: &str) -> Label {
    Label::builder().label(text).css_classes(["mui-row-value"]).build()
}

/// Fila que lleva a otro sitio, con lo que se le dé delante.
pub(crate) fn nav_row(lead: Option<&Overlay>, title: &str, about: &str, state: &str, act: impl Fn() + 'static) -> Button {
    let row = GtkBox::builder().spacing(9).build();
    if let Some(lead) = lead {
        row.append(lead);
    }
    row.append(&texts(title, about));
    if !state.is_empty() {
        row.append(&value(state));
    }
    row.append(&chevron());
    let button = row_button(&row, act);
    if !about.is_empty() {
        button.add_css_class("focus-tall");
    }
    button
}

pub(crate) fn switch_row(title: &str, about: Option<&str>, on: bool, change: impl Fn(bool) + 'static) -> GtkBox {
    let switch = MacSwitch::new(on);
    switch.connect_state_set(move |_, on| {
        change(on);
        Propagation::Proceed
    });
    list::row(title, about, switch.widget())
}

/// Lo que se ve en una tarjeta en la que todavía no hay nada.
fn nothing(text: &str) -> GtkBox {
    let row = list::empty_row();
    row.append(&Label::builder().label(text).css_classes(["mui-row-subtitle"]).hexpand(true).halign(Align::Center).build());
    row
}

fn action_row(text: &str, act: impl Fn() + 'static) -> GtkBox {
    let row = list::empty_row();
    row.set_halign(Align::End);
    let (wrap, button) = button::pill(text, Pill::Soft);
    button.connect_clicked(move |_| act());
    row.append(&wrap);
    row
}

fn with_note(column: &GtkBox, title: &str, note: &str) {
    let block = GtkBox::builder().orientation(Orientation::Vertical).spacing(3).build();
    block.append(&section(title, None));
    block.append(&footnote(note));
    column.append(&block);
}

// ---- Lista de perfiles --------------------------------------------------------------------

fn fill_main(page: &Page, column: &GtkBox) {
    let config = FocusConfig::load();
    let active = config.active_mode_now().map(|m| m.id.clone());
    let row = |mode: &FocusModeConfig| {
        let state = if active.as_ref() == Some(&mode.id) { t("settings_focus.state_on") } else { "" };
        let (here, id) = (page.clone(), mode.id.clone());
        let row = nav_row(Some(&mode_badge(&mode.icon, &mode.color, 24)), mode.display_name(), "", state, move || here.open(&id));
        row.upcast::<Widget>()
    };
    let rows: Vec<Widget> = config.modes.iter().map(row).collect();
    column.append(&card_of(&rows.iter().collect::<Vec<_>>()));
    let (wrap, add) = button::pill(t("settings_focus.add_focus"), Pill::Soft);
    wrap.set_halign(Align::End);
    let here = page.clone();
    add.connect_clicked(move |_| sheets::show_add(&here));
    column.append(&wrap);

    let here = page.clone();
    let share = switch_row(t("settings_focus.share_devices"), Some(t("settings_focus.share_devices_about")), config.share_across_devices, move |on| {
        here.change(|config| config.share_across_devices = on);
    });
    let share = card_of(&[share.upcast_ref()]);
    share.set_margin_top(10);
    column.append(&share);
    let navigate = page.navigate.clone();
    let state = t(if config.share_focus_status { "settings_focus.state_on" } else { "settings_focus.state_off" });
    let status = nav_row(None, t("settings_focus.status_title"), t("settings_focus.status_about"), state, move || navigate(FOCUS_STATUS_SUBPANEL_ID));
    let status = card_of(&[status.upcast_ref()]);
    status.set_margin_top(10);
    column.append(&status);
    column.append(&footer(t("settings_focus.help"), &[]));
}

// ---- Un perfil -----------------------------------------------------------------------------

/// «Ninguna permitida», «2 silenciadas».
fn count_text(list: &FocusList) -> String {
    let (none, one, many) = if list.silence {
        ("settings_focus.silenced_none", "settings_focus.silenced_one", "settings_focus.silenced_many")
    } else {
        ("settings_focus.allowed_none", "settings_focus.allowed_one", "settings_focus.allowed_many")
    };
    match list.active().len() {
        0 => t(none).to_string(),
        1 => t(one).to_string(),
        n => tf(many, &[("n", &n.to_string())]),
    }
}

fn fill_detail(page: &Page, column: &GtkBox) {
    let mode = page.mode();
    let name = mode.display_name().to_string();

    let head = list::empty_row();
    head.set_spacing(9);
    head.append(&mode_badge(&mode.icon, &mode.color, 24));
    let label = title_label(&name);
    label.set_hexpand(true);
    head.append(&label);
    if mode.is_custom() {
        let (wrap, edit) = button::pill(t("settings_focus.edit"), Pill::Soft);
        wrap.set_valign(Align::Center);
        let here = page.clone();
        edit.connect_clicked(move |_| sheets::show_custom(&here, Some(here.mode())));
        head.append(&wrap);
    }
    column.append(&card_of(&[head.upcast_ref()]));

    let here = page.clone();
    let about = tf("settings_focus.smart_about", &[("name", &name)]);
    let smart = switch_row(t("settings_focus.smart"), Some(&about), mode.is_smart(), move |on| here.change_mode(|mode| mode.smart = Some(on)));
    column.append(&card_of(&[smart.upcast_ref()]));

    with_note(column, t("settings_focus.allow_title"), t("settings_focus.allow_about"));
    let list_row = |list: &FocusList, allowed: &str, silenced: &str, show: fn(&Page)| {
        let here = page.clone();
        nav_row(None, t(if list.silence { silenced } else { allowed }), &count_text(list), "", move || show(&here))
    };
    let people = list_row(&mode.people, "settings_focus.people_allowed", "settings_focus.people_silenced", sheets::show_people);
    let apps = list_row(&mode.apps, "settings_focus.apps_allowed", "settings_focus.apps_silenced", sheets::show_apps);
    column.append(&card_of(&[people.upcast_ref(), apps.upcast_ref()]));

    with_note(column, t("settings_focus.schedule_title"), t("settings_focus.schedule_about"));
    let mut rows: Vec<Widget> = schedule::rows(page, &mode).into_iter().map(Cast::upcast).collect();
    if rows.is_empty() {
        rows.push(nothing(t("settings_focus.schedule_none")).upcast());
    }
    let here = page.clone();
    rows.push(action_row(t("settings_focus.schedule_add"), move || schedule::show_kinds(&here)).upcast());
    column.append(&card_of(&rows.iter().collect::<Vec<_>>()));

    with_note(column, t("settings_focus.filters_title"), t("settings_focus.filters_about"));
    let mut rows: Vec<Widget> = schedule::filter_rows(page, &mode).into_iter().map(Cast::upcast).collect();
    if rows.is_empty() {
        rows.push(nothing(t("settings_focus.filters_none")).upcast());
    }
    let here = page.clone();
    rows.push(action_row(t("settings_focus.filter_add"), move || schedule::show_filters(&here)).upcast());
    column.append(&card_of(&rows.iter().collect::<Vec<_>>()));

    let (wrap, delete) = button::pill(t("settings_focus.delete"), Pill::Soft);
    let here = page.clone();
    delete.connect_clicked(move |_| {
        let (page, title) = (here.clone(), tf("settings_focus.delete_title", &[("name", &name)]));
        show_mac_confirm(&here.window, &title, t("settings_focus.delete_body"), t("settings_focus.delete_ok"), Pill::Destructive, move || {
            let id = page.shown.borrow().clone();
            page.change(|config| config.remove(&id));
            (page.navigate)(FOCUS_PANEL_ID);
        });
    });
    let buttons: &[&Widget] = if mode.id == DO_NOT_DISTURB { &[] } else { &[wrap.upcast_ref()] };
    column.append(&footer(t("settings_focus.detail_help"), buttons));
}

// ---- Estado de enfoque -----------------------------------------------------------------------

fn fill_status(page: &Page, column: &GtkBox) {
    let config = FocusConfig::load();
    let from = GtkBox::builder().orientation(Orientation::Vertical).spacing(column.spacing()).sensitive(config.share_focus_status).build();

    let body = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).valign(Align::Center).build();
    body.append(&texts(t("settings_focus.share_status"), t("settings_focus.share_status_about")));
    let link = Button::builder().label(t("settings_focus.details")).css_classes(["screentime-link"]).halign(Align::Start).build();
    let parent = page.window.clone();
    link.connect_clicked(move |_| show_mac_alert(&parent, t("settings_focus.details_title"), t("settings_focus.details_body")));
    body.append(&link);
    let switch = MacSwitch::new(config.share_focus_status);
    let (here, dimmed) = (page.clone(), from.clone());
    switch.connect_state_set(move |_, on| {
        here.change(|config| config.share_focus_status = on);
        dimmed.set_sensitive(on);
        Propagation::Proceed
    });
    switch.widget().set_valign(Align::Start);
    let row = list::empty_row();
    row.append(&body);
    row.append(switch.widget());
    column.append(&card_of(&[row.upcast_ref()]));

    with_note(&from, t("settings_focus.share_from"), t("settings_focus.share_from_about"));
    let row = |mode: &FocusModeConfig| {
        let (here, id) = (page.clone(), mode.id.clone());
        let row = switch_row(mode.display_name(), None, mode.shares_status, move |on| {
            here.change(|config| config.mode_by_id_mut(&id).map(|mode| mode.shares_status = on));
        });
        row.upcast::<Widget>()
    };
    let rows: Vec<Widget> = config.modes.iter().map(row).collect();
    from.append(&card_of(&rows.iter().collect::<Vec<_>>()));
    column.append(&from);
    column.append(&footer(t("settings_focus.details_body"), &[]));
}

/// La línea que separa dos partes de una hoja, dentro de una tarjeta.
pub(crate) fn thin_line() -> gtk4::Separator {
    gtk4::Separator::builder().css_classes(["mui-separator"]).margin_start(INSET).margin_end(INSET).build()
}

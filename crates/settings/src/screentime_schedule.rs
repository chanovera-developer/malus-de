//! El horario de Tiempo en pantalla, por grupos de días, y los límites de las categorías.

use crate::screentime_apps::{app_stack, show_always, show_categories, show_category};
use crate::screentime_pane::{
    card_of, category_badge, chevron, clock, footer, footnote, header_card, limit_text, row_button, section, switch_row, weekday_letter, weekday_name, Page, GREEN, INDIGO, ORANGE,
};
use crate::sharing_sheets::{heading, note, title, Sheet, INSET};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, CheckButton, Entry, EventControllerFocus, Image, Label, Orientation, Overlay, Widget};
use malus_de_common::i18n::{t, tf};
use malus_de_common::screen_time::{Category, Schedule, ScreenTimeConfig, Span, ALL, LAST_MINUTE};
use malus_de_ui::surface::Pill;
use malus_de_ui::tokens::radius;
use malus_de_ui::{badge, button, list, paint, range, surface};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Lo que se espera para rehacer la página cuando la cambia un interruptor: lo que tarda en moverse.
const AFTER_SWITCH: Duration = Duration::from_millis(260);
/// De cuarto en cuarto de hora se mueve la hora de un intervalo.
const STEP: u16 = 15;

type Days = [bool; 7];

// ---- Textos ------------------------------------------------------------------------------

/// «los lunes, martes y jueves». En los dos idiomas el plural es una `s`, si no la lleva ya.
fn days_text(days: &Days) -> String {
    match days {
        [true, true, true, true, true, true, true] => return t("settings_screentime.every_day").into(),
        [false, true, true, true, true, true, false] => return t("settings_screentime.weekdays").into(),
        [true, false, false, false, false, false, true] => return t("settings_screentime.weekend").into(),
        _ => {}
    }
    let plural = |name: String| if name.ends_with('s') { name } else { name + "s" };
    tf("settings_screentime.on_days", &[("days", &names(days, plural))])
}

fn names(days: &Days, each: impl Fn(String) -> String) -> String {
    let names: Vec<String> = (0..7).filter(|d| days[usize::from(*d)]).map(|d| each(weekday_name(d))).collect();
    match names.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} {} {last}", rest.join(", "), t("settings_screentime.and")),
        None => String::new(),
    }
}

fn hours(span: &Span) -> String {
    format!("{} – {}", clock(span.start), clock(span.end))
}

fn span_name(span: &Span) -> String {
    if !span.name.is_empty() {
        return span.name.clone();
    }
    t(if span.is_all_day() { "settings_screentime.all_day" } else { "settings_screentime.interval_default" }).to_string()
}

/// «12 am – 11:59 pm (Cada día)», para la fila de la página principal.
pub(crate) fn summary(config: &ScreenTimeConfig) -> String {
    match config.schedules.as_slice() {
        [Schedule { spans, .. }] if spans.len() == 1 => format!("{} ({})", hours(&spans[0]), t("settings_screentime.every_day_short")),
        _ => t("settings_screentime.several").to_string(),
    }
}

/// La hora que se escribe: «9», «9:30», «930», «9:30 pm», «21:30».
fn parse_time(text: &str) -> Option<u16> {
    let text: String = text.to_lowercase().chars().filter(|c| !c.is_whitespace() && *c != '.').collect();
    let (digits, half) = match text.find(|c: char| c.is_alphabetic()) {
        Some(at) => (&text[..at], Some(&text[at..])),
        None => (text.as_str(), None),
    };
    let (hour, minute) = match digits.split_once(':') {
        Some(parts) => parts,
        None if digits.len() > 2 && digits.is_ascii() => digits.split_at(digits.len() - 2),
        None => (digits, "0"),
    };
    let (hour, minute): (u16, u16) = (hour.parse().ok()?, minute.parse().ok()?);
    let hour = match half {
        None => hour,
        Some("am" | "a") if (1..=12).contains(&hour) => hour % 12,
        Some("pm" | "p") if (1..=12).contains(&hour) => hour % 12 + 12,
        Some(_) => return None,
    };
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

/// La hora siguiente o la anterior al pulsar las flechas, parando también en el último minuto del día.
fn step_time(at: u16, up: bool) -> u16 {
    match (up, at) {
        (true, LAST_MINUTE) => 0,
        (true, at) => ((at / STEP + 1) * STEP).min(LAST_MINUTE),
        (false, 0) => LAST_MINUTE,
        (false, at) => (at - 1) / STEP * STEP,
    }
}

// ---- Horario -----------------------------------------------------------------------------

pub(crate) fn fill(page: &Page, column: &GtkBox) {
    let config = ScreenTimeConfig::load();
    let body = GtkBox::builder().orientation(Orientation::Vertical).spacing(column.spacing()).build();
    body.set_sensitive(config.downtime);
    let (here, dimmed) = (page.clone(), body.clone());
    let switch = switch_row(t("settings_screentime.schedule"), config.downtime, move |on| {
        here.change(|config| config.downtime = on);
        dimmed.set_sensitive(on);
    });
    let icon = ("screentime-schedule-symbolic", INDIGO);
    column.append(&header_card(icon, t("settings_screentime.schedule_title"), t("settings_screentime.schedule_about"), &[switch.upcast_ref()]));
    for (index, schedule) in config.schedules.iter().enumerate() {
        let title = tf("settings_screentime.allowed_on", &[("days", &days_text(&schedule.days))]);
        body.append(&section(&title, None));
        body.append(&schedule_card(page, &config, index));
    }
    column.append(&body);
    let (wrap, add) = button::pill(t("settings_screentime.add_schedule"), Pill::Soft);
    let here = page.clone();
    add.connect_clicked(move |_| show_days(&here, None));
    body.append(&footer(t("settings_screentime.schedule_help"), &[wrap.upcast_ref()]));
}

fn schedule_card(page: &Page, config: &ScreenTimeConfig, index: usize) -> Overlay {
    let schedule = &config.schedules[index];
    let categories = config.all_categories();
    let mut rows: Vec<Widget> = Vec::new();
    if schedule.spans.is_empty() {
        let row = list::empty_row();
        row.append(&Label::builder().label(t("settings_screentime.no_intervals")).css_classes(["mui-row-subtitle"]).xalign(0.0).build());
        rows.push(row.upcast());
    }
    for (at, span) in schedule.spans.iter().enumerate() {
        let row = GtkBox::builder().spacing(9).build();
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).valign(Align::Center).build();
        texts.append(&Label::builder().label(span_name(span)).css_classes(["mui-row-title"]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build());
        texts.append(&Label::builder().label(hours(span)).css_classes(["mui-row-subtitle"]).xalign(0.0).build());
        row.append(&texts);
        let badges = GtkBox::builder().spacing(4).valign(Align::Center).build();
        categories.iter().filter(|c| span.categories.contains(&c.id)).for_each(|c| badges.append(&category_badge(c, 20)));
        row.append(&badges);
        row.append(&chevron());
        let here = page.clone();
        let button = row_button(&row, move || show_span(&here, index, Some(at)));
        button.add_css_class("tall-row");
        rows.push(button.upcast());
    }

    let actions = list::empty_row();
    actions.set_halign(Align::End);
    let action = |key: &str, act: Box<dyn Fn(&Page)>| {
        let (wrap, button) = button::pill(t(key), Pill::Soft);
        let here = page.clone();
        button.connect_clicked(move |_| act(&here));
        actions.append(&wrap);
    };
    if config.schedules.len() > 1 {
        action("settings_screentime.remove_schedule", Box::new(move |page| page.update(|config| remove_schedule(config, index))));
    }
    action("settings_screentime.edit_days", Box::new(move |page| show_days(page, Some(index))));
    action("settings_screentime.add_interval", Box::new(move |page| show_span(page, index, None)));
    rows.push(actions.upcast());
    card_of(&rows.iter().collect::<Vec<_>>())
}

/// Sus días se los queda otro horario: cada día tiene que estar en uno.
fn remove_schedule(config: &mut ScreenTimeConfig, index: usize) {
    if index >= config.schedules.len() || config.schedules.len() < 2 {
        return;
    }
    let days = config.schedules.remove(index).days;
    let heir = &mut config.schedules[index.saturating_sub(1)].days;
    (0..7).for_each(|d| heir[d] |= days[d]);
}

/// Un campo de hora con sus dos flechas.
pub(crate) struct TimeField {
    pub root: Overlay,
    entry: Entry,
    at: Rc<Cell<u16>>,
    changed: Rc<RefCell<Option<Box<dyn Fn(u16)>>>>,
}

impl TimeField {
    pub(crate) fn new(minute: u16) -> Self {
        let at = Rc::new(Cell::new(minute));
        let changed: Rc<RefCell<Option<Box<dyn Fn(u16)>>>> = Rc::default();
        let told = {
            let (at, changed) = (at.clone(), changed.clone());
            move |to: u16| {
                if at.replace(to) != to {
                    if let Some(changed) = changed.borrow().as_ref() {
                        changed(to);
                    }
                }
            }
        };
        let entry = Entry::builder().text(clock(minute)).has_frame(false).css_classes(["flat", "users-field"]).width_chars(8).max_width_chars(8).xalign(1.0).build();
        let row = GtkBox::builder().spacing(4).margin_start(8).margin_end(3).build();
        row.append(&entry);
        let arrows = GtkBox::builder().orientation(Orientation::Vertical).valign(Align::Center).build();
        for (icon, up, tip) in [("pan-up-symbolic", true, "settings_screentime.later"), ("pan-down-symbolic", false, "settings_screentime.earlier")] {
            let image = Image::builder().icon_name(icon).pixel_size(9).build();
            let arrow = Button::builder().child(&image).has_frame(false).focusable(false).tooltip_text(t(tip)).css_classes(["screentime-arrow-button"]).build();
            let (at, entry, told) = (at.clone(), entry.clone(), told.clone());
            arrow.connect_clicked(move |_| {
                told(step_time(read(&entry, &at), up));
                entry.set_text(&clock(at.get()));
            });
            arrows.append(&arrow);
        }
        row.append(&arrows);
        let settle = {
            let at = at.clone();
            move |entry: &Entry| {
                told(read(entry, &at));
                entry.set_text(&clock(at.get()));
            }
        };
        entry.connect_activate(settle.clone());
        let focus = EventControllerFocus::new();
        let field = entry.downgrade();
        focus.connect_leave(move |_| {
            if let Some(entry) = field.upgrade() {
                settle(&entry);
            }
        });
        entry.add_controller(focus);
        let root = surface::backdrop(&row, radius::BUTTON, |area| paint::foreground(area).with_alpha(0.08)).0;
        root.set_valign(Align::Center);
        Self { root, entry, at, changed }
    }

    /// Avisa cada vez que cambia la hora.
    pub(crate) fn connect_changed(&self, f: impl Fn(u16) + 'static) {
        *self.changed.borrow_mut() = Some(Box::new(f));
    }

    pub(crate) fn minute(&self) -> u16 {
        read(&self.entry, &self.at)
    }
}

/// Lo escrito, o lo que había si no se entiende. Sin tocarlo vale lo de antes: el texto no siempre lo dice todo.
fn read(entry: &Entry, at: &Cell<u16>) -> u16 {
    let text = entry.text();
    if text == clock(at.get()) { at.get() } else { parse_time(&text).unwrap_or(at.get()) }
}

/// Un intervalo del horario `index`; sin `at`, uno nuevo.
fn show_span(page: &Page, index: usize, at: Option<usize>) {
    let config = ScreenTimeConfig::load();
    let categories = config.all_categories();
    let everything = categories.iter().map(|c| c.id.clone()).collect();
    let known = at.and_then(|at| config.schedules.get(index)?.spans.get(at).cloned());
    let span = known.unwrap_or(Span { name: String::new(), start: 9 * 60, end: 17 * 60, categories: everything });
    let sheet = Sheet::new(&page.window, t("settings_screentime.interval_title"), 550);
    sheet.body.append(&title(t("settings_screentime.interval_title")));

    let (name_row, name) = crate::users_sheets::field_row(t("settings_screentime.interval"), &span_name(&Span { name: String::new(), ..span.clone() }), &span.name, false);
    let when = GtkBox::builder().spacing(7).build();
    let (start, end) = (TimeField::new(span.start), TimeField::new(span.end));
    when.append(&start.root);
    when.append(&Label::new(Some("–")));
    when.append(&end.root);
    let hours = list::row(t("settings_screentime.hours"), None, &when);
    sheet.body.append(&card_of(&[name_row.upcast_ref(), hours.upcast_ref()]));

    let allowed = heading(t("settings_screentime.allowed_categories"));
    allowed.set_margin_top(12);
    sheet.body.append(&allowed);
    let chosen: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(span.categories.clone()));
    let rows: Vec<GtkBox> = categories.iter().map(|category| category_check(page, &config, category, &chosen)).collect();
    sheet.body.append(&card_of(&rows.iter().map(|row| row.upcast_ref()).collect::<Vec<_>>()));

    let always = GtkBox::builder().spacing(9).margin_start(INSET).margin_end(INSET).css_classes(["tall-row"]).build();
    let [top, bottom] = GREEN;
    let icon = badge::badge(28, "screentime-always-symbolic", 17, 13.0, top, bottom);
    icon.set_valign(Align::Center);
    always.append(&icon);
    always.append(&Label::builder().label(t("settings_screentime.always_title")).css_classes(["mui-row-title"]).xalign(0.0).hexpand(true).build());
    let info = button::info(t("settings_screentime.always_title"));
    let here = page.clone();
    info.connect_clicked(move |_| show_always(&here));
    always.append(&info);
    let always = card_of(&[always.upcast_ref()]);
    always.set_margin_top(10);
    sheet.body.append(&always);

    if let Some(at) = at {
        let (here, dialog) = (page.clone(), sheet.dialog.clone());
        sheet.left_button(t("settings_screentime.interval_remove")).connect_clicked(move |_| {
            here.update(|config| {
                if let Some(schedule) = config.schedules.get_mut(index).filter(|s| at < s.spans.len()) {
                    schedule.spans.remove(at);
                }
            });
            crate::close_attached_modal(&dialog);
        });
    }
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    let ok = sheet.button(t("settings_wifi.ok_short"), Pill::Accent);
    let (here, dialog) = (page.clone(), sheet.dialog.clone());
    ok.connect_clicked(move |_| {
        let span = Span { name: name.text().trim().to_string(), start: start.minute(), end: end.minute(), categories: chosen.borrow().clone() };
        here.update(|config| {
            let Some(schedule) = config.schedules.get_mut(index) else { return };
            match at.and_then(|at| schedule.spans.get_mut(at)) {
                Some(known) => *known = span,
                None => schedule.spans.push(span),
            }
            schedule.spans.sort_by_key(|span| span.start);
        });
        crate::close_attached_modal(&dialog);
    });
    sheet.present();
}

fn category_check(page: &Page, config: &ScreenTimeConfig, category: &Category, chosen: &Rc<RefCell<Vec<String>>>) -> GtkBox {
    let row = GtkBox::builder().spacing(9).margin_start(INSET).margin_end(INSET).css_classes(["tall-row"]).build();
    let check = CheckButton::builder().active(chosen.borrow().contains(&category.id)).css_classes(["menubar-check"]).valign(Align::Center).build();
    let (id, chosen) = (category.id.clone(), chosen.clone());
    check.connect_toggled(move |check| {
        let mut chosen = chosen.borrow_mut();
        chosen.retain(|c| *c != id);
        if check.is_active() {
            chosen.push(id.clone());
        }
    });
    row.append(&check);
    row.append(&category_badge(category, 28));
    row.append(&Label::builder().label(category.title()).css_classes(["mui-row-title"]).xalign(0.0).hexpand(true).build());
    row.append(&app_stack(config, &category.id));
    let info = button::info(&category.title());
    let (here, id) = (page.clone(), category.id.clone());
    info.connect_clicked(move |_| show_category(&here, &id));
    row.append(&info);
    row
}

/// Los días del horario `index`; sin él, los de uno nuevo.
fn show_days(page: &Page, index: Option<usize>) {
    let days: Days = index.and_then(|i| Some(ScreenTimeConfig::load().schedules.get(i)?.days)).unwrap_or_default();
    let texts = match index {
        Some(_) => ("settings_screentime.days_title_edit", "settings_screentime.days_about_edit", "settings_wifi.ok_short"),
        None => ("settings_screentime.days_title_add", "settings_screentime.days_about", "settings_screentime.days_add_ok"),
    };
    let sheet = Sheet::plain(&page.window, t(texts.0), 440);
    let summary = title("");
    let say = {
        let summary = summary.clone();
        move |days: &Days| {
            let names = names(days, |name| name);
            let mut letters = names.chars();
            let first = letters.next().map(|c| c.to_uppercase().to_string());
            summary.set_label(&first.map_or_else(|| t("settings_screentime.days_none").to_string(), |c| c + letters.as_str()));
        }
    };
    say(&days);
    sheet.body.append(&summary);
    sheet.body.append(&note(t(texts.1)));
    let buttons = GtkBox::builder().spacing(5).build();
    let days = Rc::new(Cell::new(days));
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    let ok = sheet.button(t(texts.2), Pill::Accent);
    ok.set_sensitive(index.is_some());
    let say = Rc::new(say);
    for d in 0..7u8 {
        let at = usize::from(d);
        let day = Button::builder().label(weekday_letter(d)).tooltip_text(weekday_name(d)).css_classes(["screentime-day"]).build();
        let mark = |button: &Button, on: bool| if on { button.add_css_class("on") } else { button.remove_css_class("on") };
        mark(&day, days.get()[at]);
        let (days, say, ok) = (days.clone(), say.clone(), ok.clone());
        day.connect_clicked(move |button| {
            let mut now = days.get();
            now[at] = !now[at];
            days.set(now);
            mark(button, now[at]);
            say(&now);
            ok.set_sensitive(now.contains(&true));
        });
        buttons.append(&day);
    }
    let row = card_of(&[list::row(t("settings_screentime.days"), None, &buttons).upcast_ref()]);
    row.set_margin_top(6);
    sheet.body.append(&row);
    let (here, dialog) = (page.clone(), sheet.dialog.clone());
    ok.connect_clicked(move |_| {
        here.update(|config| match index {
            Some(index) => config.set_days(index, days.get()),
            None => config.add_schedule(days.get()),
        });
        crate::close_attached_modal(&dialog);
    });
    sheet.present();
}

// ---- Límites -----------------------------------------------------------------------------

/// Las paradas del rango, en minutos. A la derecha del todo no hay límite.
const STOPS: [u32; 12] = [15, 30, 45, 60, 90, 120, 180, 240, 300, 360, 480, 720];
const LONGEST: u32 = STOPS[STOPS.len() - 1];

/// Dónde cae un límite en el rango, también entre dos paradas.
fn place(minutes: u32) -> f64 {
    match STOPS.iter().position(|stop| *stop >= minutes) {
        _ if minutes == 0 => STOPS.len() as f64,
        Some(0) => 0.0,
        Some(at) => {
            let (low, high) = (f64::from(STOPS[at - 1]), f64::from(STOPS[at]));
            (at - 1) as f64 + (f64::from(minutes) - low) / (high - low)
        }
        None => STOPS.len() as f64,
    }
}

fn stop_at(value: f64) -> u32 {
    STOPS.get(value.round().max(0.0) as usize).copied().unwrap_or(0)
}

/// `−` y `+`: de cinco en cinco minutos hasta las dos horas y luego de cuarto en cuarto.
fn nudge(minutes: u32, more: bool) -> u32 {
    let step = |at: u32| if at < 120 { 5 } else { 15 };
    match (minutes, more) {
        (0, true) => 0,
        (0, false) => LONGEST,
        (at, true) if at >= LONGEST => 0,
        (at, true) => at + step(at),
        (at, false) => (at - step(at - 1).min(at)).max(5),
    }
}

pub(crate) fn fill_limits(page: &Page, column: &GtkBox) {
    let config = ScreenTimeConfig::load();
    let row = GtkBox::builder().spacing(8).build();
    row.append(&Label::builder().label(t("settings_screentime.categories")).css_classes(["mui-row-title"]).xalign(0.0).hexpand(true).build());
    config.all_categories().iter().for_each(|c| row.append(&category_badge(c, 20)));
    row.append(&chevron());
    let here = page.clone();
    let categories = row_button(&row, move || show_categories(&here));
    let icon = ("hourglass-symbolic", ORANGE);
    column.append(&header_card(icon, t("settings_screentime.limits_title"), t("settings_screentime.limits_about"), &[categories.upcast_ref()]));

    if config.limits_by_schedule() {
        for (index, schedule) in config.schedules.iter().enumerate() {
            column.append(&section(&tf("settings_screentime.limits_for", &[("days", &days_text(&schedule.days))]), None));
            column.append(&limits_card(page, &config, Some(index)));
        }
    } else {
        column.append(&limits_card(page, &config, None));
    }
    column.append(&footnote(t("settings_screentime.limits_note")));

    let here = page.clone();
    let adjust = switch_row(t("settings_screentime.adjust"), config.adjust_to_schedule, move |on| {
        here.change(|config| config.adjust_to_schedule = on);
        let here = here.clone();
        glib::timeout_add_local_once(AFTER_SWITCH, move || here.refresh());
    });
    let adjust = card_of(&[adjust.upcast_ref()]);
    adjust.set_margin_top(10);
    column.append(&adjust);
    column.append(&footnote(t("settings_screentime.adjust_note")));
    column.append(&footer(t("settings_screentime.limits_help"), &[]));
}

/// El límite de una categoría en un horario, o el de siempre.
fn limit_in(config: &ScreenTimeConfig, category: &str, schedule: Option<usize>) -> u32 {
    let own = schedule.and_then(|index| config.schedules.get(index)?.limits.get(category).copied());
    own.unwrap_or_else(|| config.all_categories().iter().find(|c| c.id == category).map_or(0, |c| c.limit))
}

fn set_limit(config: &mut ScreenTimeConfig, category: &str, schedule: Option<usize>, minutes: u32) {
    match schedule {
        Some(index) => {
            if let Some(schedule) = config.schedules.get_mut(index) {
                schedule.limits.insert(category.to_string(), minutes);
            }
        }
        None if category == ALL => config.all_limit = minutes,
        None => config.categories.iter_mut().filter(|c| c.id == category).for_each(|c| c.limit = minutes),
    }
}

fn limits_card(page: &Page, config: &ScreenTimeConfig, schedule: Option<usize>) -> Overlay {
    let rows: Vec<GtkBox> = config.all_categories().iter().map(|c| limit_row(page, c, schedule, limit_in(config, &c.id, schedule))).collect();
    card_of(&rows.iter().map(|row| row.upcast_ref()).collect::<Vec<_>>())
}

fn limit_row(page: &Page, category: &Category, schedule: Option<usize>, limit: u32) -> GtkBox {
    let whole = GtkBox::builder().orientation(Orientation::Vertical).build();
    let row = GtkBox::builder().spacing(9).margin_start(INSET).margin_end(INSET).css_classes(["tall-row"]).build();
    let arrow = Image::builder().icon_name("go-next-symbolic").pixel_size(11).css_classes(["wifi-chevron"]).build();
    let disclosure = Button::builder().child(&arrow).has_frame(false).valign(Align::Center).css_classes(["screentime-arrow-button", "disclosure"]).tooltip_text(t("settings_screentime.time_limit")).build();
    row.append(&disclosure);
    row.append(&category_badge(category, 28));
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).build();
    texts.append(&Label::builder().label(category.title()).css_classes(["mui-row-title"]).xalign(0.0).build());
    let value = Label::builder().label(limit_text(limit)).css_classes(["mui-row-subtitle"]).xalign(0.0).build();
    texts.append(&value);
    row.append(&texts);

    let scale = range::new(0.0, STOPS.len() as f64, 1.0);
    scale.set_value(place(limit));
    range::snap_to(&scale, &(0..=STOPS.len()).map(|n| n as f64).collect::<Vec<_>>());
    range::add_marks(&scale, &(0..=STOPS.len()).map(|n| (n as f64, None)).collect::<Vec<_>>());
    scale.set_hexpand(true);
    let under = GtkBox::builder().margin_start(66).margin_end(INSET + 2).margin_bottom(9).visible(false).build();
    under.append(&scale);

    let (now, moving) = (Rc::new(Cell::new(limit)), Rc::new(Cell::new(false)));
    let set: Rc<dyn Fn(u32)> = {
        let (page, id, now) = (page.clone(), category.id.clone(), now.clone());
        Rc::new(move |minutes| {
            if now.replace(minutes) != minutes {
                value.set_label(&limit_text(minutes));
                page.change(|config| set_limit(config, &id, schedule, minutes));
            }
        })
    };
    let (slide, still) = (set.clone(), moving.clone());
    scale.connect_value_changed(move |scale| {
        if !still.get() {
            slide(stop_at(scale.value()));
        }
    });

    let steps = GtkBox::builder().height_request(24).valign(Align::Center).build();
    for (text, tip, more) in [("−", "settings_screentime.less", false), ("+", "settings_screentime.more", true)] {
        let sign = Label::builder().label(text).margin_start(9).margin_end(9).build();
        let button = Button::builder().child(&sign).css_classes(["mui-button", "screentime-step"]).tooltip_text(t(tip)).build();
        let (now, set, scale, moving) = (now.clone(), set.clone(), scale.clone(), moving.clone());
        button.connect_clicked(move |_| {
            set(nudge(now.get(), more));
            moving.set(true);
            scale.set_value(place(now.get()));
            moving.set(false);
        });
        if more {
            steps.append(&GtkBox::builder().css_classes(["fw-apps-tool-sep"]).valign(Align::Center).build());
        }
        steps.append(&button);
    }
    let steps = surface::backdrop(&steps, radius::BUTTON, |area| paint::foreground(area).with_alpha(0.08)).0;
    steps.set_valign(Align::Center);
    row.append(&steps);

    let opened = under.clone();
    disclosure.connect_clicked(move |_| {
        let open = !opened.is_visible();
        opened.set_visible(open);
        arrow.set_icon_name(Some(if open { "go-down-symbolic" } else { "go-next-symbolic" }));
    });
    whole.append(&row);
    whole.append(&under);
    whole
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_can_be_typed_in_several_ways() {
        let read = ["9", "9:30", "930", "9:30 pm", "21:30", "12 am", "12 p.m.", "0:05"].map(parse_time);
        assert_eq!(read, [Some(540), Some(570), Some(570), Some(1290), Some(1290), Some(0), Some(720), Some(5)]);
        assert_eq!(["", "24:00", "9:60", "13 pm", "nueve", "9:30 xm"].map(parse_time), [None; 6]);
    }

    #[test]
    fn the_arrows_go_by_quarters_and_stop_at_the_last_minute() {
        assert_eq!([(0, true), (7, true), (1425, true), (LAST_MINUTE, true)].map(|(at, up)| step_time(at, up)), [15, 15, LAST_MINUTE, 0]);
        assert_eq!([(0, false), (7, false), (15, false), (LAST_MINUTE, false)].map(|(at, up)| step_time(at, up)), [LAST_MINUTE, 0, 0, 1425]);
    }

    #[test]
    fn a_limit_has_its_place_in_the_range() {
        assert_eq!([0, 5, 15, 105, 720].map(place), [12.0, 0.0, 0.0, 4.5, 11.0]);
        assert_eq!([0.0, 4.4, 11.0, 12.0].map(stop_at), [15, 90, 720, 0]);
    }

    #[test]
    fn more_and_less_reach_both_ends() {
        assert_eq!([0, 115, 120, 720].map(|m| nudge(m, true)), [0, 120, 135, 0]);
        assert_eq!([0, 135, 120, 5].map(|m| nudge(m, false)), [720, 120, 115, 5]);
    }

    #[test]
    fn the_days_of_a_removed_schedule_go_to_another() {
        let mut config = ScreenTimeConfig::default();
        config.add_schedule([true, false, false, false, false, false, true]);
        assert_eq!(config.schedules.len(), 2);
        remove_schedule(&mut config, 0);
        assert_eq!(config.schedules.len(), 1);
        assert_eq!(config.schedules[0].days, [true; 7]);
        remove_schedule(&mut config, 0);
        assert_eq!(config.schedules.len(), 1);
    }

    #[test]
    fn a_limit_of_some_days_does_not_change_the_rest() {
        let mut config = ScreenTimeConfig::default();
        config.all_limit = 60;
        set_limit(&mut config, ALL, Some(0), 90);
        assert_eq!((limit_in(&config, ALL, Some(0)), limit_in(&config, ALL, None)), (90, 60));
    }
}

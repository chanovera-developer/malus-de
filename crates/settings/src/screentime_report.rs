//! El informe de Tiempo en pantalla: cuánto se usa el equipo, las veces que se desbloquea y los avisos que llegan,
//! por día o por semana, y la hoja de cada app.

use crate::screentime_apps as apps;
use crate::screentime_chart::{Bar, Chart, Data, Ink, Unit};
use crate::screentime_code as code;
use crate::screentime_pane::{
    app_image, card_of, category_badge, chevron, clock, date, footer, footnote, limit_text, row_button, section, weekday_letter, weekday_name, Page,
    BLUE,
};
use crate::sharing_sheets::{Sheet, INSET};
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Image, Label, Orientation, Overlay};
use malus_de_common::i18n::{t, tf};
use malus_de_common::screen_time::ScreenTimeConfig;
use malus_de_common::usage::{app, sum, App, ByApp, Day, Kind, Log, Moment};
use malus_de_ui::select::Select;
use malus_de_ui::surface::Pill;
use malus_de_ui::{badge, button, list, paint, segmented, shape, surface, tokens::radius};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Filas que se ven al principio de cada lista.
const ROWS: usize = 7;
const ICON: i32 = 26;
/// Lo que mide la barra de la más usada.
const LONGEST: f64 = 340.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Metric {
    Time,
    Pickups,
    Notifications,
}

const METRICS: [Metric; 3] = [Metric::Time, Metric::Pickups, Metric::Notifications];

impl Metric {
    fn title(self) -> &'static str {
        t(match self {
            Self::Time => "settings_screentime.panel_title",
            Self::Pickups => "settings_screentime.pickups",
            Self::Notifications => "settings_screentime.notifications",
        })
    }

    fn unit(self) -> Unit {
        if self == Self::Time { Unit::Time } else { Unit::Count }
    }

    fn ink(self) -> Ink {
        match self {
            Self::Time => Ink::Accent,
            Self::Pickups => Ink::Teal,
            Self::Notifications => Ink::Red,
        }
    }

    fn by_app(self, day: &Day) -> &ByApp {
        match self {
            Self::Time => &day.used,
            Self::Pickups => &day.first,
            Self::Notifications => &day.notified,
        }
    }

    /// Lo de cada hora, de una app o de todas.
    fn hours(self, day: &Day, key: Option<&str>) -> [u32; 24] {
        let mut hours = [0; 24];
        let mut add = |from: &BTreeMap<u8, u32>| {
            for (hour, n) in from {
                if let Some(slot) = hours.get_mut(usize::from(*hour)) {
                    *slot += n;
                }
            }
        };
        match key {
            Some(key) => self.by_app(day).get(key).into_iter().for_each(&mut add),
            // Se puede desbloquear sin llegar a usar ninguna app.
            None if self == Self::Pickups => add(&day.pickups),
            None => self.by_app(day).values().for_each(&mut add),
        }
        hours
    }

    fn total(self, day: &Day, key: Option<&str>) -> u32 {
        self.hours(day, key).iter().sum()
    }
}

/// Qué se está mirando. Se recuerda mientras Ajustes está abierto.
#[derive(Clone, Copy)]
struct View {
    weekly: bool,
    /// Cuántas semanas (o días) atrás está cada apartado.
    back: [i64; 3],
    /// Filas de cada lista.
    rows: [usize; 3],
    by_kind: bool,
}

const START: View = View { weekly: true, back: [0; 3], rows: [ROWS; 3], by_kind: false };
thread_local!(static VIEW: Cell<View> = const { Cell::new(START) });

/// Los días en que ya se apuntaba algo, hasta hoy: los que cuentan para un promedio. Uno, como poco.
pub(crate) fn lived(log: &Log, days: impl Iterator<Item = Moment>) -> usize {
    let today = Moment::now().key();
    let first = log.0.keys().next().cloned().unwrap_or_else(|| today.clone());
    days.map(Moment::key).filter(|key| *key <= today && *key >= first).count().max(1)
}

struct Period {
    days: Vec<(Moment, Day)>,
    lived: usize,
}

impl Period {
    /// La semana, de domingo a sábado, o el día de hace `back`.
    fn new(log: &Log, weekly: bool, back: i64) -> Self {
        let now = Moment::now();
        let days: Vec<Moment> = if weekly {
            let sunday = now.plus_days(-i64::from(now.weekday) - 7 * back);
            (0..7).map(|n| sunday.plus_days(n)).collect()
        } else {
            vec![now.plus_days(-back)]
        };
        Self { lived: lived(log, days.iter().copied()), days: days.into_iter().map(|day| (day, log.on(day))).collect() }
    }

    fn total(&self, metric: Metric, key: Option<&str>) -> u32 {
        self.days.iter().map(|(_, day)| metric.total(day, key)).sum()
    }

    fn average(&self, metric: Metric, key: Option<&str>) -> f64 {
        f64::from(self.total(metric, key)) / self.lived as f64
    }

    /// De la que más a la que menos.
    fn ranking(&self, metric: Metric) -> Vec<(App, u32)> {
        let mut totals: BTreeMap<&str, u32> = BTreeMap::new();
        for (key, hours) in self.days.iter().flat_map(|(_, day)| metric.by_app(day)) {
            *totals.entry(key).or_default() += sum(hours);
        }
        let mut ranking: Vec<(App, u32)> = totals.into_iter().filter(|(_, n)| *n > 0).filter_map(|(key, n)| Some((app(key)?, n))).collect();
        ranking.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.to_lowercase().cmp(&b.0.name.to_lowercase())));
        ranking
    }

    /// Las barras: un día cada una o, con un solo día, una hora. `parts` reparte cada una; sin él va de un color.
    fn bars(&self, metric: Metric, key: Option<&str>, kinds: &[(Kind, Ink)]) -> Vec<Bar> {
        let whole = |n: u32| vec![(metric.ink(), n)];
        let split = |totals: &dyn Fn(&Kind) -> u32, all: u32| {
            let mut parts: Vec<(Ink, u32)> = kinds.iter().map(|(kind, ink)| (*ink, totals(kind))).collect();
            let rest = all.saturating_sub(parts.iter().map(|(_, n)| n).sum());
            parts.push((Ink::Gray, rest));
            parts
        };
        if let [(_, day)] = self.days.as_slice() {
            let all = metric.hours(day, key);
            let by_kind: Vec<(Kind, [u32; 24])> = kinds.iter().map(|(kind, _)| (*kind, kind_hours(day, *kind))).collect();
            return (0..24u16)
                .map(|hour| {
                    let i = usize::from(hour);
                    let of = |kind: &Kind| by_kind.iter().find(|(k, _)| k == kind).map_or(0, |(_, hours)| hours[i]);
                    Bar {
                        label: if hour % 6 == 0 { clock(hour * 60) } else { String::new() },
                        parts: if kinds.is_empty() { whole(all[i]) } else { split(&of, all[i]) },
                        name: clock(hour * 60),
                    }
                })
                .collect();
        }
        let today = Moment::now().key();
        self.days
            .iter()
            .map(|(at, day)| {
                let all = metric.total(day, key);
                let of = |kind: &Kind| kind_hours(day, *kind).iter().sum();
                Bar {
                    label: weekday_letter(at.weekday).to_string(),
                    parts: if kinds.is_empty() { whole(all) } else { split(&of, all) },
                    name: if at.key() == today { t("settings_screentime.today").to_string() } else { date(*at) },
                }
            })
            .collect()
    }

    fn data(&self, metric: Metric, key: Option<&str>, kinds: &[(Kind, Ink)]) -> Data {
        let average = (self.days.len() > 1).then(|| self.average(metric, key));
        Data { bars: self.bars(metric, key, kinds), average, unit: metric.unit(), loose: false }
    }
}

fn kind_hours(day: &Day, kind: Kind) -> [u32; 24] {
    let mut hours = [0; 24];
    for (hour, seconds) in day.used.iter().filter(|(key, _)| app(key).is_some_and(|a| a.kind == kind)).flat_map(|(_, hours)| hours) {
        if let Some(slot) = hours.get_mut(usize::from(*hour)) {
            *slot += seconds;
        }
    }
    hours
}

/// Lo de cada tipo de app, de más a menos.
fn kinds(ranking: &[(App, u32)]) -> Vec<(Kind, u32)> {
    let mut totals: BTreeMap<Kind, u32> = BTreeMap::new();
    for (app, n) in ranking {
        *totals.entry(app.kind).or_default() += n;
    }
    let mut kinds: Vec<(Kind, u32)> = totals.into_iter().collect();
    kinds.sort_by(|a, b| b.1.cmp(&a.1));
    kinds
}

fn heading_of(view: View, back: i64, period: &Period) -> String {
    let first = period.days[0].0;
    if !view.weekly {
        return match back {
            0 => t("settings_screentime.today").to_string(),
            1 => t("settings_screentime.yesterday").to_string(),
            _ => date(first),
        };
    }
    let last = period.days[6].0;
    let month = |day: Moment| glib::DateTime::from_unix_local(day.unix).ok().and_then(|d| d.format("%b").ok()).unwrap_or_default().replace('.', "");
    match back {
        0 => t("settings_screentime.daily_average").to_string(),
        1 => t("settings_screentime.last_week_average").to_string(),
        _ => {
            let (from, to) = (first.day.to_string(), last.day.to_string());
            let range = if first.month == last.month {
                tf("settings_screentime.range_same_month", &[("from", &from), ("to", &to), ("month", &month(first))])
            } else {
                let months = (month(first), month(last));
                tf("settings_screentime.range_months", &[("from", &from), ("month_from", &months.0), ("to", &to), ("month_to", &months.1)])
            };
            tf("settings_screentime.range_average", &[("range", &range)])
        }
    }
}

/// «↓ -50% desde la semana pasada». Sin nada con qué comparar, no sale.
fn change_label(view: View, back: i64, now: f64, before: f64) -> Option<GtkBox> {
    if before <= 0.0 || now <= 0.0 {
        return None;
    }
    let percent = ((now / before - 1.0) * 100.0).round() as i64;
    let key = match (view.weekly, back) {
        (false, _) => "settings_screentime.since_day_before",
        (true, 0) => "settings_screentime.since_last_week",
        (true, _) => "settings_screentime.since_week_before",
    };
    let row = GtkBox::builder().spacing(5).halign(Align::End).valign(Align::End).css_classes(["screentime-change"]).build();
    let icon = if percent < 0 { "go-down-symbolic" } else { "go-up-symbolic" };
    if percent != 0 {
        row.append(&Image::builder().icon_name(icon).pixel_size(9).css_classes(["screentime-arrow"]).valign(Align::Center).build());
    }
    let sign = if percent > 0 { "+" } else { "" };
    row.append(&Label::new(Some(&tf(key, &[("change", &format!("{sign}{percent}%"))]))));
    Some(row)
}

/// `‹ Hoy ›`: hacia atrás, de vuelta a hoy y hacia delante.
fn stepper(at: i64, last: i64, go: impl Fn(i64) + 'static) -> Overlay {
    let row = GtkBox::builder().height_request(24).build();
    let go = Rc::new(go);
    let add = |child: &gtk4::Widget, tip: Option<&str>, to: i64, enabled: bool| {
        // El relleno del botón lo pone el estilo común a cero.
        child.set_margin_start(8);
        child.set_margin_end(8);
        let button = Button::builder().child(child).css_classes(["mui-button", "screentime-step"]).sensitive(enabled).build();
        button.set_tooltip_text(tip);
        let go = go.clone();
        button.connect_clicked(move |_| go(to));
        if row.first_child().is_some() {
            row.append(&GtkBox::builder().css_classes(["fw-apps-tool-sep"]).valign(Align::Center).build());
        }
        row.append(&button);
    };
    let arrow = |icon: &str| Image::builder().icon_name(icon).pixel_size(11).build();
    add(arrow("go-previous-symbolic").upcast_ref(), Some(t("settings_screentime.back")), at + 1, at < last);
    add(Label::new(Some(t("settings_screentime.today"))).upcast_ref(), None, 0, at != 0);
    add(arrow("go-next-symbolic").upcast_ref(), Some(t("settings_screentime.forward")), at - 1, at > 0);
    // «Hoy» se lee igual de bien estando ya en él.
    surface::backdrop(&row, radius::BUTTON, |area| paint::foreground(area).with_alpha(0.08)).0
}

/// La barra fina de una fila de la lista.
fn meter(share: f64, ink: Ink) -> DrawingArea {
    let area = DrawingArea::builder().content_width((LONGEST * share).max(8.0) as i32).content_height(4).valign(Align::Center).build();
    area.set_draw_func(move |area, cr, w, h| {
        let color = ink.color(area);
        shape::squircle(cr, 0.0, 0.0, f64::from(w), f64::from(h), f64::from(h) / 2.0);
        shape::fill(cr, if ink == Ink::Gray { color } else { color.with_alpha(0.5) });
    });
    paint::repaint_on_accent_change(&area);
    area
}

/// Fila de una lista: icono, nombre y su barra con lo que mide.
fn usage_row(icon: &gtk4::Widget, name: &str, share: f64, value: &str, ink: Ink, open: Option<Box<dyn Fn()>>) -> gtk4::Widget {
    let row = GtkBox::builder().spacing(11).build();
    icon.set_valign(Align::Center);
    row.append(icon);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).hexpand(true).valign(Align::Center).build();
    texts.append(&Label::builder().label(name).css_classes(["mui-row-title"]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build());
    let line = GtkBox::builder().spacing(5).build();
    line.append(&meter(share, ink));
    line.append(&Label::builder().label(value).css_classes(["mui-row-subtitle"]).build());
    texts.append(&line);
    row.append(&texts);
    match open {
        Some(open) => {
            row.append(&chevron());
            row_button(&row, open).upcast()
        }
        None => {
            row.add_css_class("screentime-plain-row");
            row.upcast()
        }
    }
}

fn kind_badge(kind: Kind) -> Overlay {
    let icon = match kind {
        Kind::Games => "screentime-games-symbolic",
        Kind::Social => "screentime-social-symbolic",
        Kind::Entertainment => "screentime-entertainment-symbolic",
        _ => "screentime-all-symbolic",
    };
    let [top, bottom] = BLUE;
    badge::badge(ICON, icon, ICON * 3 / 5, 12.0, top, bottom)
}

fn value_label(text: &str) -> Label {
    Label::builder().label(text).css_classes(["screentime-value"]).xalign(0.0).build()
}

fn gray(text: &str) -> Label {
    Label::builder().label(text).css_classes(["screentime-gray"]).xalign(0.0).build()
}

/// Un dato con su nombre encima.
fn fact(name: &Label, value: &str) -> GtkBox {
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).build();
    column.append(name);
    column.append(&Label::builder().label(value).css_classes(["screentime-fact"]).xalign(0.0).build());
    column
}

/// El día (o la hora) con más desbloqueos: «martes: 23».
fn busiest(period: &Period, weekly: bool) -> Option<String> {
    let (name, n) = if weekly {
        let days = period.days.iter().map(|(at, day)| (weekday_name(at.weekday), sum(&day.pickups)));
        days.rev().max_by_key(|(_, n)| *n)?
    } else {
        let hours = Metric::Pickups.hours(&period.days[0].1, None);
        (0..24u16).rev().map(|h| (clock(h * 60), hours[usize::from(h)])).max_by_key(|(_, n)| *n)?
    };
    (n > 0).then(|| format!("{name}: {n}"))
}

/// La lista de una tarjeta, con «Mostrar más» si no cabe.
fn ranked(page: &Page, group: &list::Grouped, metric: Metric, period: &Period, view: View) {
    let i = METRICS.iter().position(|m| *m == metric).unwrap_or(0);
    let ranking = period.ranking(metric);
    let ink = if metric == Metric::Time { Ink::Gray } else { metric.ink() };
    let (weekly, back) = (view.weekly, view.back[i]);
    let mut rows: Vec<gtk4::Widget> = Vec::new();
    if metric == Metric::Time && view.by_kind {
        let kinds = kinds(&ranking);
        let most = kinds.first().map_or(1, |k| k.1.max(1));
        rows.extend(kinds.iter().map(|(kind, n)| {
            usage_row(kind_badge(*kind).upcast_ref(), t(kind.title_key()), f64::from(*n) / f64::from(most), &metric.unit().text(*n), ink, None)
        }));
    } else {
        let most = ranking.first().map_or(1, |r| r.1.max(1));
        rows.extend(ranking.iter().take(view.rows[i]).map(|(app, n)| {
            let (page, key) = (page.clone(), app.clone());
            let open = Box::new(move || show_app(&page, &key, metric, weekly, back));
            usage_row(app_image(&app.icon, ICON).upcast_ref(), &app.name, f64::from(*n) / f64::from(most), &metric.unit().text(*n), ink, Some(open))
        }));
    }
    if rows.is_empty() && metric == Metric::Time {
        let empty = list::empty_row();
        empty.append(&gray(t("settings_screentime.nothing")));
        rows.push(empty.upcast());
    }
    let hidden = !view.by_kind || metric != Metric::Time;
    if hidden && ranking.len() > view.rows[i] {
        let (wrap, more) = button::pill(t("settings_screentime.show_more"), Pill::Soft);
        let row = list::empty_row();
        row.append(&wrap);
        let page = page.clone();
        more.connect_clicked(move |_| {
            let mut view = VIEW.get();
            view.rows[i] += 10;
            VIEW.set(view);
            page.refresh();
        });
        rows.push(row.upcast());
    }
    rows.iter().for_each(|row| group.append(row));
}

fn metric_section(page: &Page, column: &GtkBox, log: &Log, view: View, i: usize) {
    let metric = METRICS[i];
    let back = view.back[i];
    let period = Period::new(log, view.weekly, back);
    // Hasta donde haya algo apuntado.
    let first = log.0.keys().next().cloned().unwrap_or_default();
    let has = |back: i64| Period::new(log, view.weekly, back).days.last().is_some_and(|(day, _)| !first.is_empty() && day.key() >= first);
    let last = back + i64::from(has(back + 1));
    let here = page.clone();
    let steps = stepper(back, last, move |to| {
        let mut view = VIEW.get();
        view.back[i] = to;
        view.rows[i] = ROWS;
        VIEW.set(view);
        here.refresh();
    });
    column.append(&section(metric.title(), Some(steps.upcast_ref())));

    let group = list::Grouped::section(WIFI_CARD_SQUIRCLE_RADIUS);
    let top = GtkBox::builder().orientation(Orientation::Vertical).margin_start(INSET).margin_end(INSET).margin_top(9).margin_bottom(6).build();
    top.append(&gray(&heading_of(view, back, &period)));
    let average = period.average(metric, None);
    let line = GtkBox::builder().build();
    let value = GtkBox::builder().spacing(2).hexpand(true).build();
    // La media se redondea; si no llega a uno pero hay algo, se dice cuánto es.
    let shown = if view.weekly { average.round() as u32 } else { period.total(metric, None) };
    value.append(&value_label(&metric.unit().text(shown)));
    if metric == Metric::Notifications {
        value.append(&GtkBox::builder().css_classes(["screentime-dot"]).valign(Align::Start).build());
    }
    line.append(&value);
    let before = Period::new(log, view.weekly, back + 1);
    if let Some(change) = has(back + 1).then(|| change_label(view, back, average, before.average(metric, None))).flatten() {
        line.append(&change);
    }
    top.append(&line);

    let mut inks: Vec<(Kind, Ink)> = Vec::new();
    let mut legend = None;
    if metric == Metric::Time {
        let most: Vec<(Kind, u32)> = kinds(&period.ranking(metric)).into_iter().take(3).collect();
        inks = most.iter().map(|(kind, _)| *kind).zip([Ink::Accent, Ink::Teal, Ink::Orange]).collect();
        let row = GtkBox::builder().homogeneous(true).margin_top(6).margin_bottom(4).build();
        for (n, ((kind, seconds), class)) in most.iter().zip(["blue", "teal", "orange"]).enumerate() {
            let name = Label::builder().label(t(kind.title_key())).css_classes(["screentime-kind", class]).xalign(0.0).build();
            let fact = fact(&name, &Unit::Time.text(*seconds));
            fact.set_halign([Align::Start, Align::Center, Align::End][n]);
            row.append(&fact);
        }
        legend = (!most.is_empty()).then_some(row);
    }
    let chart = Chart::new();
    chart.set(period.data(metric, None, &inks));
    chart.area.set_margin_top(6);
    top.append(&chart.area);
    if let Some(legend) = legend {
        top.append(&legend);
    }
    if metric == Metric::Pickups {
        let row = GtkBox::builder().spacing(44).margin_top(6).margin_bottom(4).build();
        let name = if view.weekly { "settings_screentime.most_pickups_day" } else { "settings_screentime.most_pickups_hour" };
        if let Some(most) = busiest(&period, view.weekly) {
            row.append(&fact(&gray(t(name)), &most));
        }
        row.append(&fact(&gray(t("settings_screentime.pickups_total")), &period.total(metric, None).to_string()));
        top.append(&row);
    }
    group.append(&top);

    if metric == Metric::Time {
        group.append(&list::value_row(t("settings_screentime.total_time"), &Unit::Time.text(period.total(metric, None))).0);
        column.append(&group.root);
        let now = clock(Moment::now().minute);
        column.append(&footnote(&tf("settings_screentime.updated", &[("time", &now)])));
        let which = Select::wide(&[t("settings_screentime.show_apps"), t("settings_screentime.show_categories")], u32::from(view.by_kind));
        which.widget().set_width_request(165);
        let here = page.clone();
        which.connect_changed(move |choice| {
            VIEW.set(View { by_kind: choice == 1, ..VIEW.get() });
            here.refresh();
        });
        column.append(&section(t("settings_screentime.most_used"), Some(which.widget().upcast_ref())));
        let list = list::Grouped::section(WIFI_CARD_SQUIRCLE_RADIUS);
        ranked(page, &list, metric, &period, view);
        column.append(&list.root);
    } else {
        if metric == Metric::Pickups && !period.ranking(metric).is_empty() {
            let title = Label::builder().label(t("settings_screentime.first_used")).css_classes(["screentime-list-title"]).xalign(0.0).margin_top(8).build();
            top.append(&title);
        }
        ranked(page, &group, metric, &period, view);
        column.append(&group.root);
    }
}

pub(crate) fn fill(page: &Page, column: &GtkBox) {
    let log = Log::load();
    let view = VIEW.get();
    let here = page.clone();
    let modes = segmented::new(&[t("settings_screentime.day"), t("settings_screentime.week")], usize::from(view.weekly), move |mode| {
        VIEW.set(View { weekly: mode == 1, by_kind: VIEW.get().by_kind, ..START });
        here.refresh();
    });
    modes.set_margin_start(INSET);
    modes.set_margin_end(INSET);
    column.append(&modes);
    for i in 0..METRICS.len() {
        metric_section(page, column, &log, view, i);
    }
    column.append(&footer(t("settings_screentime.report_help"), &[]));
}

// ---- La hoja de una app --------------------------------------------------------------------

/// Desde Apps y sitios: el tiempo de esta semana.
pub(crate) fn show_app_time(page: &Page, app: &App) {
    show_app(page, app, Metric::Time, true, 0);
}

fn show_app(page: &Page, app: &App, metric: Metric, weekly: bool, back: i64) {
    let config = ScreenTimeConfig::load();
    let sheet = Sheet::new(&page.window, &app.name, 550);
    let head = GtkBox::builder().spacing(11).margin_start(INSET).margin_end(INSET).margin_top(10).margin_bottom(10).build();
    head.append(&app_image(&app.icon, 28));
    head.append(&Label::builder().label(&app.name).css_classes(["mui-row-title"]).ellipsize(gtk4::pango::EllipsizeMode::End).build());
    sheet.body.append(&card_of(&[head.upcast_ref()]));

    let period = Period::new(&Log::load(), weekly, back);
    let key = Some(app.key.as_str());
    let top = GtkBox::builder().orientation(Orientation::Vertical).margin_start(INSET).margin_end(INSET).margin_top(9).margin_bottom(6).build();
    top.append(&gray(t("settings_screentime.total_use")));
    top.append(&value_label(&metric.unit().text(period.total(metric, key))));
    let chart = Chart::new();
    chart.set(period.data(metric, key, &[]));
    top.append(&chart.area);
    let mut rows: Vec<gtk4::Widget> = vec![top.upcast()];
    if weekly {
        let average = metric.unit().text(period.average(metric, key).round() as u32);
        rows.push(list::value_row(t("settings_screentime.average"), &average).0.upcast());
    }
    sheet.body.append(&card_of(&rows.iter().collect::<Vec<_>>()));

    if app.listed && !malus_de_common::screen_time::is_exempt(&app.key) {
        let categories = config.all_categories();
        let own = config.category_of(&app.key);
        if let Some(category) = categories.iter().find(|c| c.id == own) {
            sheet.body.append(&section(t("settings_screentime.time_limit"), None));
            let row = GtkBox::builder().spacing(9).margin_start(INSET).margin_end(INSET).margin_top(8).margin_bottom(8).build();
            row.append(&category_badge(category, 28));
            let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).build();
            texts.append(&Label::builder().label(category.title()).css_classes(["mui-row-title"]).xalign(0.0).build());
            let limit = limit_text(config.limit(own, Moment::now().weekday));
            texts.append(&Label::builder().label(limit).css_classes(["mui-row-subtitle"]).xalign(0.0).build());
            row.append(&texts);
            row.append(&apps::app_stack(&config, own));
            let info = button::info(&category.title());
            let (here, id) = (page.clone(), own.to_string());
            info.connect_clicked(move |_| apps::show_category(&here, &id));
            row.append(&info);
            let actions = list::empty_row();
            actions.set_halign(Align::End);
            let (wrap, transfer) = button::pill(t("settings_screentime.transfer"), Pill::Soft);
            actions.append(&wrap);
            let (here, app_again, dialog) = (page.clone(), app.clone(), sheet.dialog.clone());
            transfer.connect_clicked(move |_| {
                let (page, app, dialog) = (here.clone(), app_again.clone(), dialog.clone());
                code::unlocked(&here.window, move || {
                    let again = page.clone();
                    let app_after = app.clone();
                    apps::show_transfer(&page, &app, move || {
                        // La hoja dice la categoría: se vuelve a abrir con la nueva.
                        crate::close_attached_modal(&dialog);
                        show_app(&again, &app_after, metric, weekly, back);
                    });
                });
            });
            sheet.body.append(&card_of(&[row.upcast_ref(), actions.upcast_ref()]));
            let words = [("app", app.name.as_str()), ("category", &category.title())];
            sheet.body.append(&footnote(&tf("settings_screentime.transfer_note", &words)));
        }
        let blocked = config.blocked.contains(&app.key);
        let toggle = sheet.left_button(t(if blocked { "settings_screentime.allow" } else { "settings_screentime.block" }));
        let (here, app, dialog) = (page.clone(), app.clone(), sheet.dialog.clone());
        toggle.connect_clicked(move |_| {
            let (page, app, dialog) = (here.clone(), app.clone(), dialog.clone());
            code::unlocked(&here.window, move || apps::set_blocked(&page, &[app], !blocked, move || crate::close_attached_modal(&dialog)));
        });
    }
    sheet.closing_button(t("settings_wifi.ok_short"), Pill::Accent);
    sheet.present();
}

/// La cabecera de la hoja de una categoría.
pub(crate) fn category_head(icon: &Overlay, name: &str, about: &str) -> GtkBox {
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).margin_start(INSET).margin_end(INSET).build();
    icon.set_halign(Align::Start);
    column.append(icon);
    column.append(&Label::builder().label(name).css_classes(["wifi-section-title"]).xalign(0.0).margin_top(4).build());
    column.append(&crate::sharing_sheets::note(about));
    column
}

/// Lo que se ha usado al día cada app en la última semana, sin contar hoy.
pub(crate) fn week_averages(log: &Log) -> BTreeMap<String, u32> {
    let now = Moment::now();
    let days: Vec<Moment> = (1..=7).map(|n| now.plus_days(-n)).collect();
    let lived = lived(log, days.iter().copied()) as u32;
    let mut totals: BTreeMap<String, u32> = BTreeMap::new();
    for (key, hours) in days.into_iter().flat_map(|day| log.on(day).used) {
        *totals.entry(key).or_default() += sum(&hours);
    }
    totals.into_iter().map(|(key, seconds)| (key, seconds / lived)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(days: &[(i64, &str, u32)]) -> Log {
        let mut log = Log::default();
        for (back, key, seconds) in days {
            let day = log.0.entry(Moment::now().plus_days(-back).key()).or_default();
            day.used.entry((*key).into()).or_default().insert(9, *seconds);
            day.pickups.insert(9, 2);
        }
        log
    }

    #[test]
    fn only_the_days_with_a_log_count_for_the_average() {
        let log = log(&[(0, "a", 600), (2, "a", 1200)]);
        let now = Moment::now();
        assert_eq!(lived(&log, (0..7).map(|n| now.plus_days(-n))), 3);
        assert_eq!(lived(&Log::default(), (0..7).map(|n| now.plus_days(-n))), 1);
        assert_eq!(lived(&log, (1..=7).map(|n| now.plus_days(n))), 1, "los que vienen no cuentan");
        assert_eq!(week_averages(&log)["a"], 600);
    }

    #[test]
    fn a_week_goes_from_sunday_to_saturday() {
        let period = Period::new(&log(&[(0, "a", 600)]), true, 0);
        assert_eq!(period.days.iter().map(|(day, _)| day.weekday).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6]);
        assert!(period.days.iter().any(|(day, _)| day.key() == Moment::now().key()));
        assert_eq!(period.total(Metric::Time, Some("a")), 600);
        assert_eq!(period.total(Metric::Pickups, None), 2);
        assert_eq!(period.total(Metric::Time, Some("b")), 0);
        assert_eq!(period.bars(Metric::Time, None, &[]).len(), 7);
        let day = Period::new(&log(&[(1, "a", 600)]), false, 1);
        let bars = day.bars(Metric::Time, None, &[(Kind::Games, Ink::Accent)]);
        assert_eq!(bars.len(), 24);
        assert_eq!(bars[9].parts.iter().map(|(_, n)| n).sum::<u32>(), 600);
    }
}

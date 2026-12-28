//! Calendario: próximos eventos, fecha, mes y lista.

use gtk4::pango::Weight;
use malus_de_common::i18n::{t, tf};
use malus_de_common::widgets::WidgetKind;
use malus_de_ui::tokens::Rgba;

use super::{twelve, Action, Scene};
use crate::data::events::{local_day, Event};
use crate::data::holidays::{civil_from_days, days_from_civil, weekday};
use crate::draw::{Type, WHITE};

const CALENDAR: Action = Action::App(&["org.gnome.Calendar", "org.kde.merkuro.calendar", "org.kde.korganizer"]);
/// Margen de los lados.
const PAD: f64 = 18.0;

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// «Domingo».
pub(super) fn day_name(day: i64) -> &'static str {
    t(&format!("widgets.weekday.d{}", weekday(day) + 1))
}

pub(super) fn day_short(day: i64) -> String {
    capital(t(&format!("clock.day_{}", ["mon", "tue", "wed", "thu", "fri", "sat", "sun"][weekday(day) as usize])))
}

fn month_short(m: i64) -> &'static str {
    const KEYS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    t(&format!("clock.month_{}", KEYS[(m - 1) as usize]))
}

/// «27 de dic».
pub(super) fn day_and_month(day: i64) -> String {
    let (_, m, d) = civil_from_days(day);
    tf("widgets.format.day_month", &[("day", &d.to_string()), ("month", month_short(m))])
}

/// Un hueco para poner eventos.
#[derive(Clone, Copy)]
struct Column {
    x: f64,
    w: f64,
}

impl Scene<'_> {
    fn today(&self) -> i64 {
        local_day(self.at.now.to_unix())
    }

    /// Encabezado de un día que no es hoy: «MAÑANA», «JUEVES 31 DE DIC».
    fn heading(&self, day: i64) -> String {
        if day == self.today() + 1 {
            return t("widgets.tomorrow").to_uppercase();
        }
        format!("{} {}", day_name(day), day_and_month(day)).to_uppercase()
    }

    /// Fondo, texto y punto de un evento.
    fn event_colors(&self, e: &Event) -> (Rgba, Rgba, Rgba) {
        let base = if e.holiday { Rgba::hex(0x6fce45) } else { self.p.accent };
        if self.p.dark {
            (base.with_alpha(0.22), base.toward_white(0.55), base)
        } else {
            (base.with_alpha(0.15), base.scaled(0.42), base)
        }
    }

    /// Una fila de evento, de 16 px de alto.
    fn event_row(&self, e: &Event, x: f64, y: f64, w: f64, with_time: bool) {
        let (back, ink, dot) = self.event_colors(e);
        self.p.fill_box(x, y, w, 16.0, 8.0, back);
        self.p.disc(x + 8.0, y + 8.0, 6.5, dot);
        if e.holiday {
            self.star(x + 8.0, y + 8.0, 4.6);
        } else {
            self.p.disc(x + 8.0, y + 8.0, 2.4, WHITE);
        }
        let mut room = w - 23.0;
        if with_time {
            let when = if e.all_day { t("widgets.all_day").to_string() } else { self.time_of(e.start) };
            let style = Type::regular(11.0, ink).right();
            room -= self.p.text_mid(&when, x + w - 8.0, y + 8.0, style).0 + 14.0;
        }
        self.p.text_mid(&e.title, x + 18.0, y + 8.0, Type::semibold(11.0, ink).within(room));
    }

    fn time_of(&self, at: i64) -> String {
        glib::DateTime::from_unix_utc(at)
            .and_then(|d| d.to_timezone(&self.at.now.timezone()))
            .map_or_else(|_| String::new(), |d| self.at.time(&d))
    }

    fn star(&self, cx: f64, cy: f64, r: f64) {
        let cr = self.p.cr;
        cr.new_path();
        for i in 0..10 {
            let a = std::f64::consts::PI * (f64::from(i) / 5.0 - 0.5);
            let r = if i % 2 == 0 { r } else { r * 0.45 };
            cr.line_to(cx + r * a.cos(), cy + r * a.sin());
        }
        cr.close_path();
        self.p.set(WHITE);
        let _ = cr.fill();
    }

    /// «DOMINGO» y el número, arriba a la izquierda.
    fn today_header(&self) {
        let today = self.today();
        self.p.text(&day_name(today).to_uppercase(), PAD, 17.0, Type::semibold(11.0, self.p.red_text()).within(136.0));
        let number = civil_from_days(today).2.to_string();
        self.p.text(&number, PAD - 1.0, 28.0, Type::regular(34.0, self.p.ink()));
    }

    /// Eventos de un día, por orden.
    fn events_of(&self, day: i64) -> impl Iterator<Item = &Event> {
        self.data.events.iter().filter(move |e| e.day == day)
    }

    pub(super) fn up_next(&self) {
        self.hit_all(CALENDAR);
        self.today_header();
        if self.large() {
            return self.timeline();
        }
        // Los de hoy, bajo el número.
        let room = if self.small() { self.w - 2.0 * PAD } else { 136.0 };
        let today: Vec<&Event> = self.events_of(self.today()).collect();
        if today.is_empty() {
            self.p.text(t("widgets.no_events_today"), PAD, 99.0, Type::regular(11.5, self.p.ink2()).within(room));
        }
        for (i, e) in today.iter().take(3).enumerate() {
            self.event_row(e, PAD, 80.0 + 21.0 * i as f64, room, false);
        }
        if !self.small() {
            self.day_groups(Column { x: 180.0, w: self.w - 180.0 - PAD }, 17.0, self.h - 14.0, self.today() + 1, false);
        }
    }

    /// Los eventos desde `from`, agrupados por día, entre dos alturas.
    fn day_groups(&self, col: Column, top: f64, bottom: f64, from: i64, with_time: bool) {
        let (mut y, mut last) = (top, None);
        let gap = if with_time { 12.0 } else { 7.0 };
        for e in self.data.events.iter().filter(|e| e.day >= from) {
            let new = last != Some(e.day);
            let need = if new { 17.0 + 17.0 } else { 17.0 };
            if y + need > bottom {
                break;
            }
            if new {
                if last.is_some() {
                    y += gap;
                }
                if y + need > bottom {
                    break;
                }
                self.p.text(&self.heading(e.day), col.x, y, Type::semibold(10.0, self.p.ink2()).within(col.w));
                y += 16.0;
                last = Some(e.day);
            }
            self.event_row(e, col.x, y, col.w, with_time);
            y += if with_time { 21.0 } else { 19.0 };
        }
        if last.is_none() {
            let style = Type::regular(11.5, self.p.ink2()).within(col.w);
            self.p.text(t("widgets.no_events"), col.x, top + 20.0, style);
        }
    }

    /// Hoy a la izquierda, desde esta hora; mañana a la derecha, desde las nueve.
    fn timeline(&self) {
        let today = self.today();
        let now = f64::from(self.at.now.hour()) + f64::from(self.at.now.minute()) / 60.0;
        let first = self.at.now.hour().min(19);
        let left = Column { x: 34.0, w: 133.0 };
        let right = Column { x: 191.0, w: 135.0 };
        let has_all_day = self.events_of(today).any(|e| e.all_day);
        let top = if has_all_day { 104.0 } else { 86.0 };
        if let Some(e) = self.events_of(today).find(|e| e.all_day) {
            self.event_row(e, PAD, 72.0, 149.0, false);
        }
        self.hours(left, top, (317.0 - top) / 4.0, first, 5, today);
        let step = (317.0 - top) / 4.0;
        let y = top + (now - f64::from(first)) * step;
        if y < 330.0 {
            self.p.segment((PAD + 2.0, y), (left.x + left.w, y), 1.6, self.p.red());
            self.p.disc(PAD + 2.0, y, 3.0, self.p.red());
        }

        self.p.text(&self.heading(today + 1), right.x, 17.0, Type::semibold(10.0, self.p.ink2()).within(right.w));
        let all_day: Vec<&Event> = self.events_of(today + 1).filter(|e| e.all_day).collect();
        for (i, e) in all_day.iter().take(2).enumerate() {
            self.event_row(e, right.x, 36.0 + 19.0 * i as f64, right.w, false);
        }
        let top = if all_day.len() > 1 { 92.0 } else { 71.0 };
        self.hours(right, top, (317.0 - top) / 7.0, 9, 8, today + 1);
    }

    /// Rayas de las horas de un día, con sus eventos encima.
    fn hours(&self, col: Column, top: f64, step: f64, first: i32, rows: i32, day: i64) {
        for i in 0..rows {
            let (hour, y) = ((first + i) % 24, top + f64::from(i) * step);
            let label = if self.at.clock_24h { hour } else { twelve(hour) }.to_string();
            self.p.text_mid(&label, col.x - 4.0, y, Type::semibold(10.0, self.p.ink2()).right().tabular());
            self.p.hline(col.x, y, col.w, self.p.line_color());
        }
        let (_, _, _) = civil_from_days(day);
        let hour_of = |at: i64| {
            glib::DateTime::from_unix_utc(at)
                .and_then(|d| d.to_timezone(&self.at.now.timezone()))
                .map_or(0.0, |d| f64::from(d.hour()) + f64::from(d.minute()) / 60.0)
        };
        let end_y = top + f64::from(rows - 1) * step;
        for e in self.events_of(day).filter(|e| !e.all_day) {
            let from = hour_of(e.start);
            let to = from + ((e.end - e.start) as f64 / 3600.0).max(0.5);
            let y0 = (top + (from - f64::from(first)) * step).max(top);
            let y1 = (top + (to - f64::from(first)) * step).min(end_y);
            if y1 - y0 < 10.0 {
                continue;
            }
            let (back, ink, dot) = self.event_colors(e);
            self.p.fill_box(col.x + 1.0, y0 + 1.0, col.w - 1.0, y1 - y0 - 2.0, 5.0, self.card());
            self.p.fill_box(col.x + 1.0, y0 + 1.0, col.w - 1.0, y1 - y0 - 2.0, 5.0, back);
            self.p.fill_box(col.x + 3.0, y0 + 3.0, 2.6, y1 - y0 - 6.0, 1.3, dot);
            let lines = (((y1 - y0 - 4.0) / 13.0) as i32).max(1);
            let style = Type::semibold(10.5, ink).within(col.w - 14.0).lines(lines);
            self.p.text(&e.title, col.x + 9.0, y0 + 2.5, style);
        }
    }

    pub(super) fn date(&self) {
        self.hit_all(CALENDAR);
        let today = self.today();
        let (_, m, d) = civil_from_days(today);
        let (day, month) = (day_short(today), capital(month_short(m)));
        let style = |c| Type::semibold(27.0, c);
        let gap = 7.0;
        let (dw, mw) = (self.p.measure(&day, style(WHITE)).0, self.p.measure(&month, style(WHITE)).0);
        let x = (self.w - dw - mw - gap) / 2.0;
        self.p.text(&day, x, 20.0, style(self.p.red_text()));
        self.p.text(&month, x + dw + gap, 20.0, style(self.p.ink2()));
        self.p.text_mid(&d.to_string(), self.w / 2.0, 102.0, Type::semibold(96.0, self.p.ink()).center());
    }

    pub(super) fn month(&self) {
        self.hit_all(CALENDAR);
        let today = self.today();
        let (y, m, _) = civil_from_days(today);
        let first = days_from_civil(y, m, 1);
        let last = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) } - 1;
        // Día de la semana (0 = lunes) con el que empieza cada fila.
        let start = [6, 0, 5][self.at.region.first_weekday.min(2)];
        let col_of = |day: i64| (weekday(day) - start).rem_euclid(7);
        let x = |col: i64| 22.0 + 20.0 * col as f64;

        let name = t(&format!("widgets.month.m{m}")).to_uppercase();
        self.p.text(&name, 17.0, 16.0, Type::semibold(10.5, self.p.red_text()).within(130.0));
        let letters: Vec<char> = t("widgets.format.week_letters").chars().collect();
        let weekend = |w: i64| w >= 5;
        for col in 0..7 {
            let w = (col + start).rem_euclid(7);
            let color = if weekend(w) { self.p.ink3() } else { self.p.ink2() };
            let letter = letters.get(w as usize).map(char::to_string).unwrap_or_default();
            self.p.text_mid(&letter, x(col), 41.0, Type::semibold(9.5, color).center());
        }
        let rows = (col_of(first) + last - first) / 7 + 1;
        let step = if rows > 5 { 17.0 } else { 20.0 };
        for day in first..=last {
            let (cx, cy) = (x(col_of(day)), 60.0 + step * ((col_of(first) + day - first) / 7) as f64);
            let color = if day == today {
                self.p.disc(cx, cy, 9.0, self.p.red());
                WHITE
            } else if weekend(weekday(day)) {
                self.p.ink2()
            } else {
                self.p.ink()
            };
            self.p.text_mid(&(day - first + 1).to_string(), cx, cy, Type::semibold(10.5, color).center());
        }
    }

    pub(super) fn agenda(&self) {
        self.hit_all(CALENDAR);
        debug_assert_eq!(self.item.kind, WidgetKind::Agenda);
        let (today, room) = (self.today(), self.w - 2.0 * PAD);
        let title = format!("{} {}", day_name(today), day_and_month(today)).to_uppercase();
        self.p.text(&title, PAD, 18.0, Type::new(11.0, Weight::Bold, self.p.red_text()).within(room));
        let mut y = 40.0;
        let mut any = false;
        for e in self.events_of(today).take(5) {
            self.event_row(e, PAD, y, room, true);
            y += 21.0;
            any = true;
        }
        if !any {
            y += self.p.text(t("widgets.no_events_today"), PAD, y + 2.0, Type::regular(11.5, self.p.ink2())).1 + 4.0;
        }
        self.day_groups(Column { x: PAD, w: room }, y + 14.0, self.h - 14.0, today + 1, true);
    }
}

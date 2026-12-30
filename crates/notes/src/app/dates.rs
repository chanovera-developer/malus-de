//! Fechas escritas.

use malus_de_common::i18n::{t, tf};
use notes_core::when::{self, Group};

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

pub fn month(number: i32) -> String {
    t(&format!("session_lock.month_{}", MONTHS[(number.clamp(1, 12) - 1) as usize])).to_string()
}

fn local(time: i64) -> Option<glib::DateTime> {
    glib::DateTime::from_unix_local(time).ok()
}

/// La hora, como la del reloj de la barra de menús.
fn hour(date: &glib::DateTime) -> String {
    thread_local! { static LONG: bool = malus_de_common::config::MenuBarConfig::load().clock_24h; }
    if LONG.with(|l| *l) {
        return format!("{:02}:{:02}", date.hour(), date.minute());
    }
    let (h, half) = (date.hour(), if date.hour() < 12 { "notes.am" } else { "notes.pm" });
    format!("{}:{:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, date.minute(), t(half))
}

pub fn day_long(time: i64) -> String {
    local(time).map_or_else(String::new, |d| {
        tf("notes.day_long", &[("day", &d.day_of_month().to_string()), ("month", &month(d.month())), ("year", &d.year().to_string())])
    })
}

/// «29 de diciembre de 2026 a las 11:53 am».
pub fn long(time: i64) -> String {
    local(time).map_or_else(String::new, |d| tf("notes.date_long", &[("day", &day_long(time)), ("time", &hour(&d))]))
}

/// La de la lista: la hora si es de hoy, el día de la semana si es reciente o la fecha.
pub fn short(time: i64, now: i64) -> String {
    let Some(d) = local(time) else { return String::new() };
    match when::group(time, now) {
        Group::Today => hour(&d),
        Group::Yesterday => t("notes.yesterday").to_string(),
        Group::Week => t(&format!("notes.weekday_{}", d.day_of_week())).to_string(),
        _ => tf(
            "notes.date_short",
            &[("d", &format!("{:02}", d.day_of_month())), ("m", &format!("{:02}", d.month())), ("y", &format!("{:02}", d.year() % 100))],
        ),
    }
}

pub fn group_name(group: Group) -> String {
    match group {
        Group::Today => t("notes.today").into(),
        Group::Yesterday => t("notes.yesterday").into(),
        Group::Week => t("notes.last_7").into(),
        Group::Month => t("notes.last_30").into(),
        Group::MonthOf(m) => {
            let name = month(m);
            let mut letters = name.chars();
            letters.next().map_or_else(String::new, |c| c.to_uppercase().chain(letters).collect())
        }
        Group::Year(y) => y.to_string(),
    }
}

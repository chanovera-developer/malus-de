//! Próximos eventos: los calendarios locales (los de Evolution/GNOME Calendar y los `.ics` que se
//! dejen en `~/.local/share/malus-de/calendars`) y los festivos del país.

use std::path::PathBuf;

use super::holidays::{between, civil_from_days, country, days_from_civil, weekday};

const DAY: i64 = 86_400;
/// Hasta cuántos días vista se buscan.
const AHEAD: i64 = 60;

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub title: String,
    /// Día local, contado desde 1970.
    pub day: i64,
    /// Unix. En los de todo el día no significan nada.
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub holiday: bool,
}

/// El día local de un instante.
pub fn local_day(at: i64) -> i64 {
    glib::DateTime::from_unix_local(at).map_or(at.div_euclid(DAY), |d| {
        days_from_civil(d.year().into(), d.month().into(), d.day_of_month().into())
    })
}

pub fn read() -> Vec<Event> {
    let now = glib::DateTime::now_local().map_or(0, |d| d.to_unix());
    let today = local_day(now);
    let mut all: Vec<Event> = calendars()
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .flat_map(|raw| parse(&raw, today, today + AHEAD))
        // Lo que ya acabó hoy no es «próximo».
        .filter(|e| e.all_day || e.end.max(e.start + 1) > now)
        .collect();
    all.extend(between(today, today + AHEAD, &country()).into_iter().map(|(day, name)| Event {
        title: name.to_string(),
        day,
        start: 0,
        end: 0,
        all_day: true,
        holiday: true,
    }));
    sort(&mut all);
    all
}

/// Por día; los de todo el día, primero.
fn sort(events: &mut Vec<Event>) {
    events.sort_by(|a, b| (a.day, !a.all_day, a.start, a.holiday).cmp(&(b.day, !b.all_day, b.start, b.holiday)));
    events.dedup_by(|a, b| a.day == b.day && a.title == b.title && a.start == b.start);
}

fn calendars() -> Vec<PathBuf> {
    let list = |dir: PathBuf| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut out: Vec<PathBuf> =
        list(glib::user_data_dir().join("evolution/calendar")).map(|d| d.join("calendar.ics")).collect();
    out.extend(list(super::data_dir().join("calendars")).filter(|p| p.extension().is_some_and(|e| e == "ics")));
    out
}

/// Una fecha de iCalendar.
#[derive(Clone, Copy, PartialEq)]
struct When {
    /// Día y segundos dentro de él, en su propia zona.
    day: i64,
    secs: i64,
    all_day: bool,
}

/// Una propiedad con su zona horaria, si la lleva.
struct Prop<'a> {
    name: &'a str,
    zone: Option<&'a str>,
    value: &'a str,
}

fn prop(line: &str) -> Option<Prop<'_>> {
    // Un valor entre comillas puede llevar dos puntos («TZID="GMT+01:00"»).
    let mut quoted = false;
    let at = line.find(|c| {
        quoted ^= c == '"';
        c == ':' && !quoted
    })?;
    let (head, value) = (&line[..at], &line[at + 1..]);
    let mut parts = head.split(';');
    let name = parts.next()?;
    let zone = parts.find_map(|p| p.strip_prefix("TZID=")).map(|z| z.trim_matches('"'));
    Some(Prop { name, zone, value: value.trim_end() })
}

fn when(value: &str) -> Option<When> {
    let number = |range: std::ops::Range<usize>| value.get(range)?.parse::<i64>().ok();
    let (y, m, d) = (number(0..4)?, number(4..6)?, number(6..8)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let day = days_from_civil(y, m, d);
    if value.as_bytes().get(8) != Some(&b'T') {
        return Some(When { day, secs: 0, all_day: true });
    }
    Some(When { day, secs: number(9..11)? * 3600 + number(11..13)? * 60 + number(13..15)?, all_day: false })
}

/// El instante de una hora de su zona.
fn instant(w: When, zone: &Option<glib::TimeZone>) -> i64 {
    let (y, m, d) = civil_from_days(w.day);
    let local;
    let zone = match zone {
        Some(z) => z,
        None => {
            local = glib::TimeZone::local();
            &local
        }
    };
    glib::DateTime::new(zone, y as i32, m as i32, d as i32, (w.secs / 3600) as i32, (w.secs % 3600 / 60) as i32, (w.secs % 60) as f64)
        .map_or(w.day * DAY + w.secs, |d| d.to_unix())
}

fn zone_of(p: &Prop) -> Option<glib::TimeZone> {
    if p.value.ends_with('Z') {
        return Some(glib::TimeZone::utc());
    }
    // Evolution las guarda como «/freedesktop.org/…/America/Mexico_City».
    let id = p.zone?;
    let parts: Vec<&str> = id.trim_start_matches('/').split('/').collect();
    let tail = |n: usize| parts[parts.len().saturating_sub(n)..].join("/");
    [id.to_string(), tail(2), tail(3), tail(1)].iter().find_map(|id| super::zone(id))
}

#[derive(Default)]
struct Raw {
    title: String,
    start: Option<When>,
    zone: Option<glib::TimeZone>,
    end: Option<(When, Option<glib::TimeZone>)>,
    duration: i64,
    rule: String,
    except: Vec<i64>,
    /// Sustituye a una repetición.
    replaces: Option<i64>,
    uid: String,
    cancelled: bool,
}

/// Los eventos de un `.ics` que caen entre dos días locales.
fn parse(raw: &str, from: i64, to: i64) -> Vec<Event> {
    // Las líneas largas van partidas, con un espacio al principio de cada continuación.
    let raw = raw.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
    let mut list: Vec<Raw> = Vec::new();
    let (mut now, mut nested) = (None::<Raw>, 0);
    for line in raw.lines() {
        let Some(p) = prop(line) else { continue };
        match (p.name, &mut now) {
            ("BEGIN", None) if p.value == "VEVENT" => now = Some(Raw::default()),
            // Alarmas y demás, dentro del evento.
            ("BEGIN", Some(_)) => nested += 1,
            ("END", Some(_)) if nested > 0 => nested -= 1,
            ("END", Some(_)) => list.extend(now.take()),
            (name, Some(e)) if nested == 0 => match name {
                "SUMMARY" => e.title = unescape(p.value),
                "UID" => e.uid = p.value.to_string(),
                "STATUS" => e.cancelled = p.value == "CANCELLED",
                "DTSTART" => (e.start, e.zone) = (when(p.value), zone_of(&p)),
                "DTEND" => e.end = when(p.value).map(|w| (w, zone_of(&p))),
                "DURATION" => e.duration = duration(p.value),
                "RRULE" => e.rule = p.value.to_string(),
                "EXDATE" => e.except.extend(p.value.split(',').filter_map(when).map(|w| w.day)),
                "RECURRENCE-ID" => e.replaces = when(p.value).map(|w| w.day),
                _ => {}
            },
            _ => {}
        }
    }
    let moved: Vec<(String, i64)> = list.iter().filter_map(|e| Some((e.uid.clone(), e.replaces?))).collect();
    let mut out = Vec::new();
    for e in list.iter().filter(|e| !e.cancelled) {
        let Some(start) = e.start else { continue };
        let first = instant(start, &e.zone);
        let length = match &e.end {
            Some((end, _)) if start.all_day => (end.day - start.day).max(1),
            Some((end, zone)) => (instant(*end, zone) - first).max(0),
            None if start.all_day => (e.duration / DAY).max(1),
            None => e.duration,
        };
        let days = if e.replaces.is_some() { vec![start.day] } else { repeats(start.day, &e.rule, to + 1) };
        for day in days {
            if e.except.contains(&day) || (e.replaces.is_none() && moved.iter().any(|(u, d)| *u == e.uid && *d == day)) {
                continue;
            }
            let event = |day, start, end| Event {
                title: e.title.clone(),
                day,
                start,
                end,
                all_day: e.start.is_some_and(|s| s.all_day),
                holiday: false,
            };
            if start.all_day {
                // Uno de varios días sale en el primero que quede por ver.
                let shown = day.max(from);
                if shown < day + length && shown <= to {
                    out.push(event(shown, 0, 0));
                }
            } else {
                let at = instant(When { day, ..start }, &e.zone);
                let shown = local_day(at).max(from);
                if shown <= to && (local_day(at) >= from || at + length > glib_midnight(from)) {
                    out.push(event(shown, at, at + length));
                }
            }
        }
    }
    sort(&mut out);
    out
}

fn glib_midnight(day: i64) -> i64 {
    instant(When { day, secs: 0, all_day: false }, &None)
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => out.push(' '),
                Some(c) => out.push(c),
                None => {}
            },
            _ => out.push(c),
        }
    }
    out.trim().to_string()
}

/// «P1DT2H30M», en segundos.
fn duration(value: &str) -> i64 {
    let (mut total, mut n) = (0, 0);
    for c in value.chars() {
        match c {
            '0'..='9' => n = n * 10 + i64::from(c as u8 - b'0'),
            'W' => total += std::mem::take(&mut n) * 7 * DAY,
            'D' => total += std::mem::take(&mut n) * DAY,
            'H' => total += std::mem::take(&mut n) * 3600,
            'M' => total += std::mem::take(&mut n) * 60,
            'S' => total += std::mem::take(&mut n),
            _ => {}
        }
    }
    total
}

/// Días en los que se repite, desde `first` hasta `limit`. Entiende diaria, semanal (con sus días),
/// mensual (por día del mes o «el segundo martes») y anual, con intervalo, número de veces y fin.
fn repeats(first: i64, rule: &str, limit: i64) -> Vec<i64> {
    let get = |key: &str| rule.split(';').find_map(|p| p.strip_prefix(key)?.strip_prefix('='));
    let Some(freq) = get("FREQ") else { return vec![first] };
    let every = get("INTERVAL").and_then(|v| v.parse::<i64>().ok()).unwrap_or(1).max(1);
    let count = get("COUNT").and_then(|v| v.parse::<usize>().ok()).unwrap_or(usize::MAX);
    let last = get("UNTIL").and_then(when).map_or(limit, |w| w.day.min(limit));
    const NAMES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    // (número dentro del mes, día de la semana)
    let by_day: Vec<(i64, i64)> = get("BYDAY")
        .into_iter()
        .flat_map(|v| v.split(','))
        .filter_map(|v| {
            let (n, name) = v.split_at(v.len().checked_sub(2)?);
            let day = NAMES.iter().position(|d| *d == name)? as i64;
            Some((n.trim_start_matches('+').parse().unwrap_or(0), day))
        })
        .collect();
    let (y, m, d) = civil_from_days(first);
    let in_month = |y: i64, m: i64| -> Vec<i64> {
        let begin = days_from_civil(y, m, 1);
        let end = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) };
        if by_day.is_empty() {
            return (begin + d - 1 < end).then_some(begin + d - 1).into_iter().collect();
        }
        let mut days: Vec<i64> = by_day
            .iter()
            .flat_map(|(n, day)| {
                let all: Vec<i64> = (begin..end).filter(|x| weekday(*x) == *day).collect();
                match n {
                    0 => all,
                    n if *n > 0 => all.get(*n as usize - 1).copied().into_iter().collect(),
                    n => all.len().checked_sub(n.unsigned_abs() as usize).map(|i| all[i]).into_iter().collect(),
                }
            })
            .collect();
        days.sort_unstable();
        days
    };
    let mut out = Vec::new();
    // Tope de vueltas por si la regla viene mal.
    for step in 0..40_000_i64 {
        let days: Vec<i64> = match freq {
            "DAILY" => {
                let day = first + step * every;
                (by_day.is_empty() || by_day.iter().any(|(_, w)| *w == weekday(day))).then_some(day).into_iter().collect()
            }
            "WEEKLY" if by_day.is_empty() => vec![first + step * every * 7],
            "WEEKLY" => {
                let monday = first - weekday(first) + step * every * 7;
                let mut days: Vec<i64> = by_day.iter().map(|(_, w)| monday + w).collect();
                days.sort_unstable();
                days
            }
            "MONTHLY" => {
                let at = m - 1 + step * every;
                in_month(y + at.div_euclid(12), at.rem_euclid(12) + 1)
            }
            "YEARLY" => in_month(y + step * every, m),
            _ => return vec![first],
        };
        // Un periodo sin ningún día (un 30 de febrero) no acaba la serie.
        let floor = match freq {
            "DAILY" => first + step * every,
            "WEEKLY" => first + step * every * 7 - 7,
            "MONTHLY" => first + step * every * 28 - 31,
            _ => first + step * every * 365 - 31,
        };
        if floor > last {
            break;
        }
        for day in days.into_iter().filter(|d| *d >= first && *d <= last) {
            out.push(day);
            if out.len() >= count {
                return out;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i64, m: i64, d: i64) -> i64 {
        days_from_civil(y, m, d)
    }

    #[test]
    fn rules_repeat_as_they_say() {
        let start = day(2026, 12, 1); // martes
        assert_eq!(repeats(start, "", start + 99), [start]);
        assert_eq!(repeats(start, "FREQ=DAILY;INTERVAL=2;COUNT=3", start + 99), [start, start + 2, start + 4]);
        assert_eq!(repeats(start, "FREQ=WEEKLY;BYDAY=TU,TH", start + 9), [start, start + 2, start + 7, start + 9]);
        assert_eq!(repeats(start, "FREQ=WEEKLY;UNTIL=20261209T000000Z", start + 99), [start, start + 7]);
        assert_eq!(repeats(start, "FREQ=MONTHLY;BYDAY=2TU", day(2027, 1, 31)), [day(2026, 12, 8), day(2027, 1, 12)]);
        assert_eq!(repeats(start, "FREQ=MONTHLY;BYDAY=-1FR", day(2027, 1, 31)), [day(2026, 12, 25), day(2027, 1, 29)]);
        // El 31 salta los meses que no lo tienen.
        let end = day(2026, 10, 31);
        assert_eq!(repeats(end, "FREQ=MONTHLY", day(2027, 1, 31)), [end, day(2026, 12, 31), day(2027, 1, 31)]);
        let leap = day(2024, 2, 29);
        assert_eq!(repeats(leap, "FREQ=YEARLY", day(2028, 12, 31)), [leap, day(2028, 2, 29)]);
        assert_eq!(repeats(start, "FREQ=RARA", start + 9), [start]);
    }

    const ICS: &str = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Reunión\\, con un tít\r\n ulo largo\r\n\
        DTSTART;TZID=America/Mexico_City:20261228T093000\r\nDTEND;TZID=America/Mexico_City:20261228T103000\r\n\
        BEGIN:VALARM\r\nSUMMARY:no\r\nEND:VALARM\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:b\r\nSUMMARY:Viaje\r\nDTSTART;VALUE=DATE:20261225\r\nDTEND;VALUE=DATE:20261230\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:c\r\nSUMMARY:Pasado\r\nDTSTART:20200101T100000Z\r\nDTEND:20200101T110000Z\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:d\r\nSUMMARY:Clase\r\nDTSTART;VALUE=DATE:20261201\r\nRRULE:FREQ=WEEKLY\r\nEXDATE;VALUE=DATE:20261229\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:d\r\nSUMMARY:Clase movida\r\nRECURRENCE-ID;VALUE=DATE:20270105\r\nDTSTART;VALUE=DATE:20270106\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:e\r\nSTATUS:CANCELLED\r\nSUMMARY:No\r\nDTSTART;VALUE=DATE:20261228\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn a_calendar_is_read() {
        let from = day(2026, 12, 27);
        let got = parse(ICS, from, from + 17);
        let titles: Vec<_> = got.iter().map(|e| (e.title.as_str(), e.day - from)).collect();
        let meeting = got.iter().find(|e| !e.all_day).unwrap();
        assert_eq!(meeting.title, "Reunión, con un título largo");
        assert_eq!((meeting.start, meeting.end - meeting.start), (1_798_471_800, 3600));
        assert!(titles.contains(&("Viaje", 0)));
        assert!(titles.contains(&("Clase movida", 10)) && titles.contains(&("Clase", 16)));
        assert_eq!(got.len(), 4, "{titles:?}");
        assert!(parse("cualquier cosa", 0, 9).is_empty());
    }

    #[test]
    fn times_and_lengths_are_understood() {
        assert_eq!(duration("PT1H30M"), 5400);
        assert_eq!(duration("P1W"), 7 * DAY);
        assert!(when("2026").is_none() && when("20261340").is_none() && when("á0261228").is_none());
        let p = prop("DTSTART;TZID=\"/x/y/Europe/Madrid\":20260101T000000").unwrap();
        assert_eq!(p.value, "20260101T000000");
        assert!(zone_of(&p).is_some());
    }
}

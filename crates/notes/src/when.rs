//! Fechas: grupos de la lista y filtros de las carpetas inteligentes, en la hora del equipo.

use serde::{Deserialize, Serialize};

const DAY: i64 = 86_400;

/// Segundos desde 1970.
pub fn now() -> i64 {
    glib::DateTime::now_utc().map_or(0, |d| d.to_unix())
}

fn local(time: i64) -> Option<glib::DateTime> {
    glib::DateTime::from_unix_local(time).ok()
}

/// Días desde el año 1 hasta el de `time`, para contar días enteros sin que estorbe el cambio de hora.
pub fn day(time: i64) -> i64 {
    let Some(date) = local(time) else { return time.div_euclid(DAY) };
    let year = i64::from(date.year()) - 1;
    year * 365 + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400) + i64::from(date.day_of_year())
}

/// Grupo de fecha en el que cae una nota.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Today,
    Yesterday,
    /// Los 7 días anteriores.
    Week,
    /// Los 30 días anteriores.
    Month,
    /// Un mes de este año (1–12).
    MonthOf(i32),
    Year(i32),
}

pub fn group(time: i64, now: i64) -> Group {
    match day(now) - day(time) {
        // Lo que venga del futuro (un reloj mal puesto) también es de hoy.
        ..=0 => Group::Today,
        1 => Group::Yesterday,
        2..=7 => Group::Week,
        8..=30 => Group::Month,
        _ => match (local(time), local(now)) {
            (Some(then), Some(today)) if then.year() == today.year() => Group::MonthOf(then.month()),
            (Some(then), _) => Group::Year(then.year()),
            _ => Group::Month,
        },
    }
}

/// Filtro por fecha. Los días sueltos se guardan como un instante cualquiera de ese día.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rule {
    #[default]
    Today,
    Yesterday,
    /// Hoy y los días anteriores, hasta sumar estos.
    Last(u32),
    On(i64),
    Before(i64),
    After(i64),
    Between(i64, i64),
}

impl Rule {
    pub fn matches(self, time: i64, now: i64) -> bool {
        let (that, today) = (day(time), day(now));
        match self {
            Self::Today => that == today,
            Self::Yesterday => that == today - 1,
            Self::Last(days) => that <= today && that > today - i64::from(days),
            Self::On(on) => that == day(on),
            Self::Before(limit) => that < day(limit),
            Self::After(limit) => that > day(limit),
            Self::Between(a, b) => (day(a.min(b))..=day(a.max(b))).contains(&that),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i32, m: i32, d: i32, h: i32) -> i64 {
        glib::DateTime::from_local(y, m, d, h, 0, 0.0).unwrap().to_unix()
    }

    #[test]
    fn groups_count_whole_days() {
        let now = at(2026, 3, 10, 1);
        assert_eq!(group(at(2026, 3, 10, 0), now), Group::Today);
        assert_eq!(group(at(2026, 3, 11, 9), now), Group::Today);
        assert_eq!(group(at(2026, 3, 9, 23), now), Group::Yesterday);
        assert_eq!(group(at(2026, 3, 3, 12), now), Group::Week);
        assert_eq!(group(at(2026, 3, 2, 12), now), Group::Month);
        assert_eq!(group(at(2026, 1, 20, 12), now), Group::MonthOf(1));
        assert_eq!(group(at(2025, 12, 31, 12), now), Group::Year(2025));
    }

    #[test]
    fn days_are_consecutive_across_years() {
        assert_eq!(day(at(2025, 1, 1, 12)) - day(at(2024, 12, 31, 12)), 1);
        assert_eq!(day(at(2024, 3, 1, 12)) - day(at(2024, 2, 28, 12)), 2);
    }

    #[test]
    fn rules() {
        let now = at(2026, 3, 10, 12);
        let on = |rule: Rule, d: i32| rule.matches(at(2026, 3, d, 8), now);
        assert!(on(Rule::Today, 10) && !on(Rule::Today, 9));
        assert!(on(Rule::Yesterday, 9));
        assert!(on(Rule::Last(7), 4) && !on(Rule::Last(7), 3));
        assert!(on(Rule::Before(now), 9) && !on(Rule::Before(now), 10));
        assert!(on(Rule::After(at(2026, 3, 5, 0)), 6) && !on(Rule::After(at(2026, 3, 5, 0)), 5));
        assert!(on(Rule::Between(at(2026, 3, 8, 0), at(2026, 3, 6, 0)), 8));
    }
}

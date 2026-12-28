//! Festivos y fechas señaladas del país de la sesión, calculados aquí (sin preguntar a nadie).

use malus_de_common::i18n::t;

/// Días desde 1970-01-01 de una fecha del calendario gregoriano.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + (yoe * 365 + yoe / 4 - yoe / 100 + doy) - 719_468
}

/// La inversa: año, mes y día.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Día de la semana de un día: `0` = lunes.
pub fn weekday(days: i64) -> i64 {
    (days + 3).rem_euclid(7)
}

/// Domingo de Pascua (algoritmo de Meeus).
fn easter(y: i64) -> i64 {
    let (a, b, c) = (y % 19, y / 100, y % 100);
    let (d, e) = (b / 4, b % 4);
    let g = (8 * b + 13) / 25;
    let h = (19 * a + b - d - g + 15) % 30;
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    days_from_civil(y, n / 31, n % 31 + 1)
}

/// El `n`-ésimo `day` (0 = lunes) del mes; `n` = 0, el último.
fn nth(y: i64, m: i64, day: i64, n: i64) -> i64 {
    if n == 0 {
        let end = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) } - 1;
        return end - (weekday(end) - day).rem_euclid(7);
    }
    let first = days_from_civil(y, m, 1);
    first + (day - weekday(first)).rem_euclid(7) + (n - 1) * 7
}

/// País de la sesión («MX»), por su configuración regional.
pub fn country() -> String {
    let locale = ["LC_ALL", "LC_TIME", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()));
    country_of(&locale.unwrap_or_default())
}

fn country_of(locale: &str) -> String {
    let name = locale.split(['.', '@']).next().unwrap_or_default();
    name.split_once('_').map(|(_, c)| c.to_uppercase()).unwrap_or_default()
}

/// Los del año `y`: día y clave de su nombre.
fn of_year(y: i64, country: &str) -> Vec<(i64, &'static str)> {
    let on = |m, d| days_from_civil(y, m, d);
    let easter = easter(y);
    let mut all = vec![(on(1, 1), "new_year"), (on(12, 24), "christmas_eve"), (on(12, 25), "christmas"), (on(12, 31), "new_year_eve")];
    match country {
        "MX" => all.extend([
            (on(1, 6), "epiphany"),
            (nth(y, 2, 0, 1), "constitution_mx"),
            (on(2, 14), "valentine"),
            (nth(y, 3, 0, 3), "juarez"),
            (easter - 3, "holy_thursday"),
            (easter - 2, "good_friday"),
            (easter, "easter"),
            (on(5, 1), "labour"),
            (on(5, 5), "puebla"),
            (on(5, 10), "mothers_mx"),
            (on(9, 16), "independence_mx"),
            (on(11, 1), "all_saints"),
            (on(11, 2), "dead"),
            (nth(y, 11, 0, 3), "revolution"),
            (on(12, 12), "guadalupe"),
            (on(12, 28), "innocents"),
        ]),
        "ES" => all.extend([
            (on(1, 6), "epiphany"),
            (easter - 3, "holy_thursday"),
            (easter - 2, "good_friday"),
            (easter, "easter"),
            (on(5, 1), "labour"),
            (on(8, 15), "assumption"),
            (on(10, 12), "hispanic"),
            (on(11, 1), "all_saints"),
            (on(12, 6), "constitution_es"),
            (on(12, 8), "immaculate"),
            (on(12, 28), "innocents"),
        ]),
        "US" => all.extend([
            (nth(y, 1, 0, 3), "mlk"),
            (on(2, 14), "valentine"),
            (nth(y, 2, 0, 3), "presidents"),
            (easter, "easter"),
            (nth(y, 5, 0, 0), "memorial"),
            (on(6, 19), "juneteenth"),
            (on(7, 4), "july4"),
            (nth(y, 9, 0, 1), "labour"),
            (nth(y, 10, 0, 2), "columbus"),
            (on(10, 31), "halloween"),
            (on(11, 11), "veterans"),
            (nth(y, 11, 3, 4), "thanksgiving"),
        ]),
        _ => {}
    }
    all.sort_unstable();
    all
}

/// Los que caen entre dos días, ambos incluidos.
pub fn between(from: i64, to: i64, country: &str) -> Vec<(i64, &'static str)> {
    let (first, last) = (civil_from_days(from).0, civil_from_days(to).0);
    (first..=last)
        .flat_map(|y| of_year(y, country))
        .filter(|(day, _)| (from..=to).contains(day))
        .map(|(day, key)| (day, t(&format!("widgets.holiday.{key}"))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_and_come_back() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(weekday(0), 3); // jueves
        for day in (-200_000..200_000).step_by(37) {
            let (y, m, d) = civil_from_days(day);
            assert_eq!(days_from_civil(y, m, d), day);
        }
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
    }

    #[test]
    fn moving_holidays_fall_on_their_day() {
        let date = |days| civil_from_days(days);
        assert_eq!(date(easter(2026)), (2026, 4, 5));
        assert_eq!(date(easter(2027)), (2027, 3, 28));
        assert_eq!(date(nth(2026, 11, 3, 4)), (2026, 11, 26));
        assert_eq!(date(nth(2026, 5, 0, 0)), (2026, 5, 25));
        assert_eq!(date(nth(2026, 12, 0, 0)), (2026, 12, 28));
    }

    #[test]
    fn each_country_has_its_own_and_they_are_all_named() {
        assert_eq!(country_of("es_MX.UTF-8"), "MX");
        assert_eq!(country_of("C.UTF-8"), "");
        for c in ["MX", "ES", "US", ""] {
            for (_, key) in of_year(2027, c) {
                let key = format!("widgets.holiday.{key}");
                assert_ne!(t(&key), key);
            }
        }
        // De un año a otro.
        let from = days_from_civil(2026, 12, 30);
        assert_eq!(between(from, from + 8, "MX").len(), 3);
    }
}

//! Cuándo sale y se pone el sol, sin preguntarle a nadie dónde está el equipo: bastan las coordenadas
//! de su zona horaria, que vienen con el sistema.

/// Altura del sol, en grados, a la que se da por puesto: medio disco y la refracción del aire.
const HORIZON: f64 = -0.833;

/// Zona horaria del equipo («America/Bogota»).
pub fn local_zone() -> Option<String> {
    let name = |text: &str| text.split_once("zoneinfo/").map_or(text, |(_, z)| z).to_string();
    if let Some(tz) = std::env::var("TZ").ok().filter(|z| z.contains('/')) {
        return Some(name(tz.trim_start_matches(':')));
    }
    let link = std::fs::read_link("/etc/localtime").ok()?;
    link.to_str().filter(|l| l.contains("zoneinfo/")).map(name)
}

/// Latitud y longitud de una zona en la tabla `zone.tab` del sistema.
pub fn zone_coordinates(zone: &str, table: &str) -> Option<(f64, f64)> {
    let place = table.lines().filter(|l| !l.starts_with('#')).find_map(|l| {
        let mut cols = l.split('\t').skip(1);
        let place = cols.next()?;
        (cols.next()? == zone).then_some(place)
    })?;
    coordinates(place)
}

/// «+1924-09909» o «+404251-0740023» (ISO 6709: grados, minutos y quizá segundos).
fn coordinates(text: &str) -> Option<(f64, f64)> {
    let at = text.char_indices().skip(1).find(|(_, c)| matches!(c, '+' | '-'))?.0;
    let part = |s: &str, degrees: usize| -> Option<f64> {
        let (sign, digits) = (if s.starts_with('-') { -1.0 } else { 1.0 }, s.get(1..)?);
        let field = |from: usize, to: usize| digits.get(from..to).map_or(Some(0.0), |d| d.parse::<f64>().ok());
        let whole: f64 = digits.get(..degrees)?.parse().ok()?;
        Some(sign * (whole + field(degrees, degrees + 2)? / 60.0 + field(degrees + 2, degrees + 4)? / 3600.0))
    };
    Some((part(&text[..at], 2)?, part(&text[at..], 3)?))
}

/// Coordenadas aproximadas del equipo, las de su zona horaria. Se leen una vez.
pub fn here() -> Option<(f64, f64)> {
    static HERE: std::sync::OnceLock<Option<(f64, f64)>> = std::sync::OnceLock::new();
    *HERE.get_or_init(|| {
        let table = std::fs::read_to_string("/usr/share/zoneinfo/zone.tab").ok()?;
        zone_coordinates(&local_zone()?, &table)
    })
}

/// Altura del sol sobre el horizonte, en grados, en el instante `unix` (segundos UTC).
fn elevation(unix: i64, (lat, lon): (f64, f64)) -> f64 {
    let days = unix as f64 / 86_400.0 - 10_957.5; // desde el 1 de enero de 2000 a mediodía
    let anomaly = (357.529 + 0.985_600_28 * days).to_radians();
    let longitude = (280.459 + 0.985_647_36 * days + 1.915 * anomaly.sin() + 0.02 * (2.0 * anomaly).sin()).to_radians();
    let tilt = (23.439 - 0.000_000_36 * days).to_radians();
    let ascension = (tilt.cos() * longitude.sin()).atan2(longitude.cos());
    let declination = (tilt.sin() * longitude.sin()).asin();
    let sidereal = (280.460_618_37 + 360.985_647_366_29 * days + lon).to_radians();
    let hour = sidereal - ascension;
    let lat = lat.to_radians();
    (lat.sin() * declination.sin() + lat.cos() * declination.cos() * hour.cos()).asin().to_degrees()
}

/// Es de noche en ese sitio.
pub fn is_night(unix: i64, place: (f64, f64)) -> bool {
    elevation(unix, place) < HORIZON
}

/// La próxima salida o puesta de sol después de `unix`. `None` si en los dos días siguientes no hay:
/// cerca de los polos.
pub fn next_change(unix: i64, place: (f64, f64)) -> Option<i64> {
    const STEP: i64 = 600;
    let now = is_night(unix, place);
    let mut low = unix;
    while is_night(low + STEP, place) == now {
        low += STEP;
        if low - unix > 2 * 86_400 {
            return None;
        }
    }
    let mut high = low + STEP;
    while high - low > 1 {
        let middle = (low + high) / 2;
        if is_night(middle, place) == now { low = middle } else { high = middle }
    }
    Some(high)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONDON: (f64, f64) = (51.5, -0.13);
    /// 21 de junio de 2026, a las 00:00 UTC.
    const JUNE: i64 = 1_782_000_000;

    #[test]
    fn known_sunrise_and_sunset() {
        // Londres, 21 de junio: sale a las 3:43 UTC y se pone a las 20:21.
        let rise = next_change(JUNE, LONDON).unwrap();
        let set = next_change(rise + 60, LONDON).unwrap();
        assert!((rise - (JUNE + 3 * 3600 + 43 * 60)).abs() < 240, "{}", (rise - JUNE) / 60);
        assert!((set - (JUNE + 20 * 3600 + 21 * 60)).abs() < 240, "{}", (set - JUNE) / 60);
        assert!(is_night(JUNE, LONDON) && !is_night(JUNE + 12 * 3600, LONDON));
    }

    #[test]
    fn the_midnight_sun_has_no_sunset() {
        assert_eq!(next_change(JUNE, (78.2, 15.6)), None);
        assert!(!is_night(JUNE, (78.2, 15.6)));
    }

    #[test]
    fn coordinates_of_a_time_zone() {
        let table = "# comentario\nCO\t+0436-07405\tAmerica/Bogota\nUS\t+404251-0740023\tAmerica/New_York\tEste\n";
        let (lat, lon) = zone_coordinates("America/New_York", table).unwrap();
        assert!((lat - 40.714).abs() < 0.001 && (lon + 74.006).abs() < 0.001);
        assert!((zone_coordinates("America/Bogota", table).unwrap().0 - 4.6).abs() < 0.001);
        assert_eq!(zone_coordinates("Marte/Olimpo", table), None);
    }
}

//! Ciudades que se pueden elegir sin conexión, y la búsqueda del resto en Open-Meteo.

use std::cell::RefCell;

use malus_de_common::is_spanish_locale;
use malus_de_common::widgets::{City, WidgetItem};

/// Nombre en español y en inglés, zona horaria, latitud y longitud.
type Row = (&'static str, &'static str, &'static str, f64, f64);

const CITIES: &[Row] = &[
    ("Ámsterdam", "Amsterdam", "Europe/Amsterdam", 52.37, 4.89),
    ("Atenas", "Athens", "Europe/Athens", 37.98, 23.73),
    ("Auckland", "Auckland", "Pacific/Auckland", -36.85, 174.76),
    ("Bangkok", "Bangkok", "Asia/Bangkok", 13.75, 100.50),
    ("Barcelona", "Barcelona", "Europe/Madrid", 41.39, 2.16),
    ("Berlín", "Berlin", "Europe/Berlin", 52.52, 13.41),
    ("Bilbao", "Bilbao", "Europe/Madrid", 43.26, -2.93),
    ("Bogotá", "Bogotá", "America/Bogota", 4.71, -74.07),
    ("Bruselas", "Brussels", "Europe/Brussels", 50.85, 4.35),
    ("Buenos Aires", "Buenos Aires", "America/Argentina/Buenos_Aires", -34.61, -58.38),
    ("Cancún", "Cancún", "America/Cancun", 21.16, -86.85),
    ("Caracas", "Caracas", "America/Caracas", 10.49, -66.88),
    ("Chicago", "Chicago", "America/Chicago", 41.88, -87.63),
    ("Ciudad de Guatemala", "Guatemala City", "America/Guatemala", 14.64, -90.51),
    ("Ciudad de México", "Mexico City", "America/Mexico_City", 19.43, -99.13),
    ("Ciudad de Panamá", "Panama City", "America/Panama", 8.98, -79.52),
    ("Copenhague", "Copenhagen", "Europe/Copenhagen", 55.68, 12.57),
    ("Denver", "Denver", "America/Denver", 39.74, -104.98),
    ("Dubái", "Dubai", "Asia/Dubai", 25.20, 55.27),
    ("Dublín", "Dublin", "Europe/Dublin", 53.35, -6.26),
    ("El Cairo", "Cairo", "Africa/Cairo", 30.04, 31.24),
    ("Estambul", "Istanbul", "Europe/Istanbul", 41.01, 28.98),
    ("Estocolmo", "Stockholm", "Europe/Stockholm", 59.33, 18.07),
    ("Guadalajara", "Guadalajara", "America/Mexico_City", 20.67, -103.35),
    ("Helsinki", "Helsinki", "Europe/Helsinki", 60.17, 24.94),
    ("Hong Kong", "Hong Kong", "Asia/Hong_Kong", 22.32, 114.17),
    ("Honolulu", "Honolulu", "Pacific/Honolulu", 21.31, -157.86),
    ("Johannesburgo", "Johannesburg", "Africa/Johannesburg", -26.20, 28.05),
    ("La Habana", "Havana", "America/Havana", 23.11, -82.37),
    ("La Paz", "La Paz", "America/La_Paz", -16.50, -68.15),
    ("Las Palmas", "Las Palmas", "Atlantic/Canary", 28.12, -15.43),
    ("Lima", "Lima", "America/Lima", -12.05, -77.04),
    ("Lisboa", "Lisbon", "Europe/Lisbon", 38.72, -9.14),
    ("Londres", "London", "Europe/London", 51.51, -0.13),
    ("Los Ángeles", "Los Angeles", "America/Los_Angeles", 34.05, -118.24),
    ("Madrid", "Madrid", "Europe/Madrid", 40.42, -3.70),
    ("Mérida", "Mérida", "America/Merida", 20.97, -89.62),
    ("Miami", "Miami", "America/New_York", 25.76, -80.19),
    ("Montevideo", "Montevideo", "America/Montevideo", -34.90, -56.16),
    ("Monterrey", "Monterrey", "America/Monterrey", 25.69, -100.32),
    ("Moscú", "Moscow", "Europe/Moscow", 55.76, 37.62),
    ("Nueva Delhi", "New Delhi", "Asia/Kolkata", 28.61, 77.21),
    ("Nueva York", "New York", "America/New_York", 40.71, -74.01),
    ("Oslo", "Oslo", "Europe/Oslo", 59.91, 10.75),
    ("París", "Paris", "Europe/Paris", 48.86, 2.35),
    ("Pekín", "Beijing", "Asia/Shanghai", 39.90, 116.41),
    ("Praga", "Prague", "Europe/Prague", 50.08, 14.44),
    ("Puebla", "Puebla", "America/Mexico_City", 19.04, -98.21),
    ("Querétaro", "Querétaro", "America/Mexico_City", 20.59, -100.39),
    ("Quito", "Quito", "America/Guayaquil", -0.18, -78.47),
    ("Roma", "Rome", "Europe/Rome", 41.90, 12.50),
    ("San Francisco", "San Francisco", "America/Los_Angeles", 37.77, -122.42),
    ("San José", "San José", "America/Costa_Rica", 9.93, -84.08),
    ("Santiago de Chile", "Santiago", "America/Santiago", -33.45, -70.67),
    ("Santo Domingo", "Santo Domingo", "America/Santo_Domingo", 18.49, -69.93),
    ("São Paulo", "São Paulo", "America/Sao_Paulo", -23.55, -46.63),
    ("Seúl", "Seoul", "Asia/Seoul", 37.57, 126.98),
    ("Sevilla", "Seville", "Europe/Madrid", 37.39, -5.98),
    ("Sídney", "Sydney", "Australia/Sydney", -33.87, 151.21),
    ("Singapur", "Singapore", "Asia/Singapore", 1.35, 103.82),
    ("Tijuana", "Tijuana", "America/Tijuana", 32.51, -117.04),
    ("Tokio", "Tokyo", "Asia/Tokyo", 35.68, 139.69),
    ("Toronto", "Toronto", "America/Toronto", 43.65, -79.38),
    ("Valencia", "Valencia", "Europe/Madrid", 39.47, -0.38),
    ("Varsovia", "Warsaw", "Europe/Warsaw", 52.23, 21.01),
    ("Viena", "Vienna", "Europe/Vienna", 48.21, 16.37),
    ("Zúrich", "Zurich", "Europe/Zurich", 47.38, 8.54),
];

/// Las del reloj mundial hasta que se elijan otras.
const WORLD: [&str; 4] = ["Los Angeles", "Tokyo", "Sydney", "Paris"];

fn city(row: &Row) -> City {
    let name = if is_spanish_locale() { row.0 } else { row.1 };
    City { name: name.into(), zone: row.2.into(), lat: row.3, lon: row.4 }
}

/// La ciudad que enseña un reloj en el puesto `slot` si no se ha elegido ninguna.
pub fn default_city(slot: usize) -> City {
    let wanted = WORLD[slot % WORLD.len()];
    city(CITIES.iter().find(|c| c.1 == wanted).unwrap_or(&CITIES[0]))
}

/// «Mi ubicación»: la ciudad de la zona horaria del equipo. No se pregunta nada a nadie.
pub fn here() -> Option<City> {
    thread_local! {
        static HERE: RefCell<Option<(String, Option<City>)>> = const { RefCell::new(None) };
    }
    let zone = local_zone()?;
    HERE.with_borrow_mut(|known| {
        if known.as_ref().is_none_or(|(z, _)| *z != zone) {
            let table = std::fs::read_to_string("/usr/share/zoneinfo/zone.tab").unwrap_or_default();
            *known = Some((zone.clone(), city_of_zone(&zone, &table)));
        }
        known.as_ref().and_then(|(_, city)| city.clone())
    })
}

/// La que enseña un widget del clima: la elegida o, si no, la de aquí.
pub fn of(item: &WidgetItem) -> Option<City> {
    item.cities.first().cloned().or_else(here)
}

fn local_zone() -> Option<String> {
    let name = |text: &str| text.split_once("zoneinfo/").map_or(text, |(_, z)| z).to_string();
    if let Some(tz) = std::env::var("TZ").ok().filter(|z| z.contains('/')) {
        return Some(name(tz.trim_start_matches(':')));
    }
    let link = std::fs::read_link("/etc/localtime").ok()?;
    link.to_str().filter(|l| l.contains("zoneinfo/")).map(name)
}

/// La ciudad que da nombre a `zone`; `table` es el `zone.tab` del sistema, con las coordenadas de todas.
fn city_of_zone(zone: &str, table: &str) -> Option<City> {
    let own = zone.rsplit('/').next()?.replace('_', " ");
    let is_own = |c: &&Row| plain(c.1).split(' ').all(|w| plain(&own).split(' ').any(|o| o == w));
    if let Some(row) = CITIES.iter().filter(|c| c.2 == zone).find(is_own) {
        return Some(city(row));
    }
    let row = table.lines().find_map(|l| {
        let mut cols = l.split('\t').skip(1);
        let place = cols.next()?;
        (cols.next()? == zone).then_some(place)
    });
    let (lat, lon) = coordinates(row?)?;
    Some(City { name: own, zone: zone.into(), lat, lon })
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

/// En minúsculas y sin tildes, para buscar y ordenar.
pub fn plain(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'ã' | 'à' | 'â' => 'a',
            'é' | 'è' | 'ê' => 'e',
            'í' => 'i',
            'ó' | 'õ' | 'ô' => 'o',
            'ú' | 'ü' => 'u',
            _ => c,
        })
        .collect()
}

/// Las de la lista que contienen `query`, por orden alfabético; primero las que empiezan por ella.
pub fn search(query: &str) -> Vec<City> {
    let query = plain(query.trim());
    let mut found: Vec<City> = CITIES
        .iter()
        .filter(|c| [c.0, c.1].iter().any(|n| plain(n).contains(&query)))
        .map(city)
        .collect();
    found.sort_by_key(|c| {
        let name = plain(&c.name);
        (!name.starts_with(&query), name)
    });
    found
}

/// Pregunta a Open-Meteo por una ciudad que no está en la lista. Bloquea: fuera del hilo principal.
/// Solo se envía lo que se ha escrito.
pub fn search_online(query: &str) -> Option<Vec<City>> {
    let query = query.trim();
    if query.chars().count() < 3 {
        return Some(Vec::new());
    }
    let language = if is_spanish_locale() { "es" } else { "en" };
    let name = glib::Uri::escape_string(query, None, true);
    let url = format!("https://geocoding-api.open-meteo.com/v1/search?name={name}&count=6&language={language}");
    parse_online(&crate::data::fetch(&url)?)
}

fn parse_online(raw: &[u8]) -> Option<Vec<City>> {
    let json: serde_json::Value = serde_json::from_slice(raw).ok()?;
    let rows = json.get("results").and_then(|r| r.as_array()).cloned().unwrap_or_default();
    let text = |row: &serde_json::Value, key: &str| row.get(key).and_then(|v| v.as_str()).map(str::to_string);
    Some(
        rows.iter()
            .filter_map(|row| {
                let mut name = text(row, "name")?;
                // Hay muchas con el mismo nombre: se distinguen por la región.
                if let Some(region) = text(row, "admin1").or_else(|| text(row, "country")) {
                    if region != name {
                        name = format!("{name}, {region}");
                    }
                }
                Some(City {
                    name,
                    zone: text(row, "timezone")?,
                    lat: row.get("latitude")?.as_f64()?,
                    lon: row.get("longitude")?.as_f64()?,
                })
            })
            .collect(),
    )
}

/// Tres letras para los relojes pequeños: «CDM», «TOK».
pub fn short_name(name: &str) -> String {
    let words: Vec<&str> = name.split([' ', ',']).filter(|w| w.chars().count() > 2).collect();
    let initials = |w: &str, n: usize| w.chars().take(n).collect::<String>().to_uppercase();
    match words.as_slice() {
        [] => initials(name, 3),
        [one] => initials(one, 3),
        [first, .., last] => format!("{}{}", initials(first, 1), initials(last, 2)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_city_has_a_known_zone_and_sane_coordinates() {
        for row in CITIES {
            assert!(crate::data::zone(row.2).is_some(), "{}", row.2);
            assert!(row.3.abs() <= 90.0 && row.4.abs() <= 180.0);
        }
        assert!(WORLD.iter().all(|w| CITIES.iter().any(|c| c.1 == *w)));
    }

    #[test]
    fn searching_ignores_accents_and_prefers_the_beginning() {
        let names = |q: &str| search(q).into_iter().map(|c| plain(&c.name)).collect::<Vec<_>>();
        assert!(names("mexico")[0].contains("mexico"));
        assert!(names("san")[0].starts_with("san"));
        assert_eq!(search("").len(), CITIES.len());
        assert!(names("qqq").is_empty());
    }

    #[test]
    fn online_answers_are_read_and_empty_ones_are_not_an_error() {
        let raw = br#"{"results":[{"name":"Lugo","latitude":43.0,"longitude":-7.55,"timezone":"Europe/Madrid","admin1":"Galicia"},{"name":"Sin zona"}]}"#;
        let found = parse_online(raw).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].name.as_str(), found[0].zone.as_str()), ("Lugo, Galicia", "Europe/Madrid"));
        assert_eq!(parse_online(b"{\"generationtime_ms\":0.1}"), Some(Vec::new()));
        assert_eq!(parse_online(b"<html>"), None);
    }

    #[test]
    fn the_time_zone_says_where_we_are() {
        let table = "# comentario\nMX\t+1924-09909\tAmerica/Mexico_City\tCentral\nCA\t+4734-05243\tAmerica/St_Johns\nIN\t+2232+08822\tAsia/Kolkata\n";
        let at = |zone: &str| city_of_zone(zone, table);
        // De las cuatro de esa zona, la que le da nombre.
        assert!(plain(&at("America/Mexico_City").unwrap().name).contains("mexico"));
        assert_eq!(at("Asia/Kolkata").unwrap().name, "Kolkata");
        let johns = at("America/St_Johns").unwrap();
        assert_eq!(johns.name, "St Johns");
        assert!((johns.lat - 47.566).abs() < 0.01 && (johns.lon + 52.716).abs() < 0.01, "{johns:?}");
        assert_eq!(at("Etc/UTC"), None);
        let (lat, lon) = coordinates("+404251-0740023").unwrap();
        assert!((lat - 40.714).abs() < 0.001 && (lon + 74.006).abs() < 0.001);
        assert_eq!(coordinates("nada"), None);
    }

    #[test]
    fn short_names_fit_a_small_clock() {
        assert_eq!(short_name("Tokio"), "TOK");
        assert_eq!(short_name("Ciudad de México"), "CMÉ");
        assert_eq!(short_name("Lima"), "LIM");
    }
}

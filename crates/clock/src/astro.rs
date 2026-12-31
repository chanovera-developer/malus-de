//! Cálculos astronómicos y de zona horaria para Reloj mundial:
//! - hora local de cada ciudad, diferencia horaria (`Hoy, +0 h`, `Mañana, +7 h`, `Ayer, -2 h`)
//! - amanecer y atardecer reales (usando `malus_de_common::sun`)
//! - posición subsolar y curva del terminador día/noche para el mapa mundial.

use crate::model::{format_hm, WorldCity};
use malus_de_common::sun;

/// Información en vivo de una ciudad del reloj mundial.
#[derive(Debug, Clone)]
pub struct CityInstant {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub subsecond: f64,
    pub is_night: bool,
    pub day_delta: i64,
    pub offset_minutes: i64,
    pub sunrise: Option<(u8, u8)>,
    pub sunset: Option<(u8, u8)>,
}

impl CityInstant {
    pub fn time_text(&self, clock_24h: bool) -> String {
        format_hm(self.hour, self.minute, clock_24h)
    }

    pub fn offset_text(&self, spanish: bool) -> String {
        let day = match self.day_delta {
            d if d < 0 => {
                if spanish { "Ayer" } else { "Yesterday" }
            }
            d if d > 0 => {
                if spanish { "Mañana" } else { "Tomorrow" }
            }
            _ => {
                if spanish { "Hoy" } else { "Today" }
            }
        };
        let sign = if self.offset_minutes < 0 { "-" } else { "+" };
        let abs = self.offset_minutes.abs();
        let h = abs / 60;
        let m = abs % 60;
        if m == 0 {
            format!("{day}, {sign}{h} h")
        } else {
            format!("{day}, {sign}{h}:{m:02} h")
        }
    }

    pub fn sun_text(&self, clock_24h: bool) -> Option<(String, String)> {
        let (rh, rm) = self.sunrise?;
        let (sh, sm) = self.sunset?;
        Some((format_hm(rh, rm, clock_24h), format_hm(sh, sm, clock_24h)))
    }
}

/// Calcula la hora actual, diferencia con el equipo y salida/puesta del sol de `city`.
pub fn city_now(city: &WorldCity, local_now: &glib::DateTime) -> CityInstant {
    let tz = Some(glib::TimeZone::new(Some(&city.zone)));
    let there = tz
        .as_ref()
        .and_then(|z| local_now.to_timezone(z).ok())
        .unwrap_or_else(|| local_now.clone());

    let naive = |d: &glib::DateTime| d.to_unix() + d.utc_offset().as_seconds();
    let day_num = |d: &glib::DateTime| naive(d).div_euclid(86_400);
    let day_delta = day_num(&there) - day_num(local_now);
    let offset_minutes = (naive(&there) - naive(local_now)) / 60;

    let unix = local_now.to_unix();
    let place = (city.lat, city.lon);
    let is_night = sun::is_night(unix, place);

    // Calcular amanecer y atardecer del día local de esa ciudad (desde sus 00:00 locales).
    let local_midnight_unix = unix - i64::from(there.hour() * 3600 + there.minute() * 60 + there.second());
    let (sunrise, sunset) = sunrise_sunset_for_day(local_midnight_unix, place, tz.as_ref());

    CityInstant {
        hour: there.hour() as u8,
        minute: there.minute() as u8,
        second: there.second() as u8,
        subsecond: f64::from(there.microsecond()) / 1_000_000.0,
        is_night,
        day_delta,
        offset_minutes,
        sunrise,
        sunset,
    }
}

fn sunrise_sunset_for_day(
    midnight_unix: i64,
    place: (f64, f64),
    tz: Option<&glib::TimeZone>,
) -> (Option<(u8, u8)>, Option<(u8, u8)>) {
    let to_hm = |u: i64| -> Option<(u8, u8)> {
        let dt = glib::DateTime::from_unix_utc(u).ok()?;
        let local = match tz {
            Some(z) => dt.to_timezone(z).ok()?,
            None => dt.to_local().ok()?,
        };
        Some((local.hour() as u8, local.minute() as u8))
    };

    let mut sunrise = None;
    let mut sunset = None;
    let mut cursor = midnight_unix;
    for _ in 0..3 {
        let was_night = sun::is_night(cursor, place);
        let Some(change) = sun::next_change(cursor, place) else {
            break;
        };
        if change > midnight_unix + 86_400 {
            break;
        }
        if was_night && sunrise.is_none() {
            sunrise = to_hm(change);
        } else if !was_night && sunset.is_none() {
            sunset = to_hm(change);
        }
        cursor = change + 60;
        if sunrise.is_some() && sunset.is_some() {
            break;
        }
    }
    (sunrise, sunset)
}

/// Declinación solar (radianes) y longitud subsolar (grados, `-180..=180`) en `unix` (UTC).
pub fn subsolar(unix: i64) -> (f64, f64) {
    let days = unix as f64 / 86_400.0 - 10_957.5;
    let anomaly = (357.529 + 0.985_600_28 * days).to_radians();
    let longitude = (280.459
        + 0.985_647_36 * days
        + 1.915 * anomaly.sin()
        + 0.02 * (2.0 * anomaly).sin())
    .to_radians();
    let tilt = (23.439 - 0.000_000_36 * days).to_radians();
    let ascension = (tilt.cos() * longitude.sin()).atan2(longitude.cos());
    let declination = (tilt.sin() * longitude.sin()).asin();
    let gmst_deg = (280.460_618_37 + 360.985_647_366_29 * days).rem_euclid(360.0);
    let mut sub_lon = (ascension.to_degrees() - gmst_deg).rem_euclid(360.0);
    if sub_lon > 180.0 {
        sub_lon -= 360.0;
    }
    (declination, sub_lon)
}

/// Latitud (en grados, `-85..=85`) donde pasa el terminador solar en la longitud `lon_deg`.
pub fn terminator_lat(lon_deg: f64, decl_rad: f64, sub_lon_deg: f64) -> f64 {
    let tan_d = decl_rad.tan();
    if tan_d.abs() < 1e-4 {
        return 0.0;
    }
    let hour_angle = (lon_deg - sub_lon_deg).to_radians();
    (-hour_angle.cos() / tan_d).atan().to_degrees().clamp(-85.0, 85.0)
}

//! Clima de Open-Meteo, sin cuenta ni clave. Solo se pide el de las ciudades que elige el usuario, con
//! sus coordenadas redondeadas a dos decimales.

use malus_de_common::widgets::City;
use serde_json::Value;

/// Estado del cielo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sky {
    Clear,
    Partly,
    Cloudy,
    Fog,
    Drizzle,
    Rain,
    Snow,
    Storm,
}

impl Sky {
    /// Código WMO.
    fn from_code(code: i64) -> Self {
        match code {
            0 | 1 => Self::Clear,
            2 => Self::Partly,
            45 | 48 => Self::Fog,
            51..=57 => Self::Drizzle,
            61..=67 | 80..=82 => Self::Rain,
            71..=77 | 85 | 86 => Self::Snow,
            95..=99 => Self::Storm,
            _ => Self::Cloudy,
        }
    }

    pub fn text_key(self, day: bool) -> &'static str {
        match self {
            Self::Clear if day => "widgets.sky_clear",
            Self::Clear => "widgets.sky_clear_night",
            Self::Partly => "widgets.sky_partly",
            Self::Cloudy => "widgets.sky_cloudy",
            Self::Fog => "widgets.sky_fog",
            Self::Drizzle => "widgets.sky_drizzle",
            Self::Rain => "widgets.sky_rain",
            Self::Snow => "widgets.sky_snow",
            Self::Storm => "widgets.sky_storm",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hour {
    pub at: i64,
    pub temp: f64,
    pub sky: Sky,
    pub day: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Day {
    pub at: i64,
    pub min: f64,
    pub max: f64,
    pub sky: Sky,
    pub rain_chance: u8,
    pub sunrise: i64,
    pub sunset: i64,
}

/// Una columna de la tira de horas: una hora, o el momento en que sale o se pone el sol (sin cielo).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    pub at: i64,
    pub temp: f64,
    pub sky: Option<Sky>,
    pub day: bool,
}

/// Temperaturas en °C y viento en km/h; se convierten al pintar.
#[derive(Debug, Clone, PartialEq)]
pub struct Weather {
    pub temp: f64,
    pub sky: Sky,
    pub day: bool,
    pub wind: f64,
    pub uv: f64,
    pub hours: Vec<Hour>,
    pub days: Vec<Day>,
}

pub fn read(city: &City) -> Option<Weather> {
    parse(&crate::data::fetch(&url(city))?)
}

fn url(city: &City) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.2}&longitude={:.2}\
         &current=temperature_2m,weather_code,is_day,wind_speed_10m,uv_index\
         &hourly=temperature_2m,weather_code,is_day\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,precipitation_probability_max\
         &timezone=auto&timeformat=unixtime&forecast_days=10",
        city.lat, city.lon
    )
}

fn parse(raw: &[u8]) -> Option<Weather> {
    let json: Value = serde_json::from_slice(raw).ok()?;
    let now = json.get("current")?;
    let number = |v: &Value, key: &str| v.get(key).and_then(Value::as_f64);
    // Una columna por magnitud: lo que falte en una fila la descarta.
    let table = |name: &str| {
        let table = json.get(name).cloned().unwrap_or_default();
        move |key: &str, i: usize| table.get(key)?.get(i)?.as_f64()
    };
    let (hourly, daily) = (table("hourly"), table("daily"));
    let hours = (0..240).filter_map(|i| {
        Some(Hour {
            at: hourly("time", i)? as i64,
            temp: hourly("temperature_2m", i)?,
            sky: Sky::from_code(hourly("weather_code", i)? as i64),
            day: hourly("is_day", i)? > 0.5,
        })
    });
    let days = (0..10).filter_map(|i| {
        Some(Day {
            at: daily("time", i)? as i64,
            min: daily("temperature_2m_min", i)?,
            max: daily("temperature_2m_max", i)?,
            sky: Sky::from_code(daily("weather_code", i)? as i64),
            rain_chance: daily("precipitation_probability_max", i).unwrap_or(0.0).clamp(0.0, 100.0) as u8,
            sunrise: daily("sunrise", i)? as i64,
            sunset: daily("sunset", i)? as i64,
        })
    });
    let out = Weather {
        temp: number(now, "temperature_2m")?,
        sky: Sky::from_code(number(now, "weather_code")? as i64),
        day: number(now, "is_day").unwrap_or(1.0) > 0.5,
        wind: number(now, "wind_speed_10m").unwrap_or(0.0),
        uv: number(now, "uv_index").unwrap_or(0.0),
        hours: hours.collect(),
        days: days.collect(),
    };
    (!out.days.is_empty()).then_some(out)
}

impl Weather {
    /// El de muestra de la galería: no se pregunta nada a internet hasta que se elige una ciudad.
    pub fn sample(now: i64) -> Self {
        let hour = now - now.rem_euclid(3600);
        let day = now - now.rem_euclid(86_400);
        let temps = [15.0, 17.0, 18.0, 19.0, 20.0, 19.0, 17.0];
        let week = [
            (8.0, 20.0, Sky::Clear),
            (6.0, 23.0, Sky::Clear),
            (8.0, 22.0, Sky::Partly),
            (7.0, 22.0, Sky::Clear),
            (7.0, 23.0, Sky::Cloudy),
            (9.0, 24.0, Sky::Clear),
            (10.0, 21.0, Sky::Rain),
        ];
        Self {
            temp: 14.0,
            sky: Sky::Clear,
            day: true,
            wind: 8.0,
            uv: 5.0,
            hours: (0..)
                .zip(temps)
                .map(|(i, temp)| Hour { at: hour + (i + 1) * 3600, temp, sky: Sky::Clear, day: true })
                .collect(),
            days: (0..)
                .zip(week)
                .map(|(i, (min, max, sky))| Day {
                    at: day + i * 86_400,
                    min,
                    max,
                    sky,
                    rain_chance: if sky == Sky::Rain { 60 } else { 0 },
                    sunrise: day + i * 86_400 + 7 * 3600 + 22 * 60,
                    sunset: day + i * 86_400 + 18 * 3600 + 23 * 60,
                })
                .collect(),
        }
    }

    /// Las `n` horas que siguen a `now`.
    pub fn next_hours(&self, now: i64, n: usize) -> impl Iterator<Item = &Hour> {
        self.hours.iter().filter(move |h| h.at > now).take(n)
    }

    /// Las `n` columnas que siguen a `now`; con `sun`, también las salidas y puestas de sol.
    pub fn next_steps(&self, now: i64, n: usize, sun: bool) -> Vec<Step> {
        let hours = self.next_hours(now, n);
        let mut out: Vec<Step> =
            hours.map(|h| Step { at: h.at, temp: h.temp, sky: Some(h.sky), day: h.day }).collect();
        let last = out.last().map_or(now, |s| s.at);
        let turns = self.days.iter().flat_map(|d| [(d.sunrise, true), (d.sunset, false)]);
        for (at, day) in turns.filter(|(at, _)| sun && *at > now && *at < last) {
            // La temperatura de la hora en la que cae.
            let temp = self.hours.iter().rfind(|h| h.at <= at).map_or(self.temp, |h| h.temp);
            out.push(Step { at, temp, sky: None, day });
        }
        out.sort_by_key(|s| s.at);
        out.truncate(n);
        out
    }

    /// Los días desde hoy: la última respuesta puede ser de ayer.
    pub fn next_days(&self, now: i64) -> &[Day] {
        let from = self.days.iter().position(|d| d.at + 86_400 > now).unwrap_or(0);
        &self.days[from..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: &str = r#"{"current":{"temperature_2m":7.1,"weather_code":2,"is_day":0,"wind_speed_10m":5.2,"uv_index":0.0},
        "hourly":{"time":[1000,4600,8200],"temperature_2m":[7.0,6.5,null],"weather_code":[0,61,0],"is_day":[0,1,1]},
        "daily":{"time":[0,86400],"weather_code":[95,3],"temperature_2m_max":[12.0,13.0],"temperature_2m_min":[1.0,2.0],
        "sunrise":[100,200],"sunset":[300,400],"precipitation_probability_max":[80,null]}}"#;

    #[test]
    fn an_answer_is_read_and_incomplete_rows_are_dropped() {
        let w = parse(RAW.as_bytes()).unwrap();
        assert_eq!((w.temp, w.sky, w.day), (7.1, Sky::Partly, false));
        assert_eq!(w.hours.len(), 2);
        assert_eq!(w.hours[1].sky, Sky::Rain);
        assert_eq!((w.days[0].sky, w.days[0].rain_chance, w.days[1].rain_chance), (Sky::Storm, 80, 0));
        assert_eq!(parse(b"{}"), None);
        assert_eq!(parse(b"{\"error\":true,\"reason\":\"x\"}"), None);
    }

    #[test]
    fn past_hours_and_days_are_left_out() {
        let w = parse(RAW.as_bytes()).unwrap();
        assert_eq!(w.next_hours(1000, 6).count(), 1);
        assert_eq!(w.next_days(90_000).len(), 1);
        assert_eq!(w.next_days(10).len(), 2);
        assert_eq!(Weather::sample(1_798_400_700).next_hours(1_798_400_700, 6).count(), 6);
    }

    #[test]
    fn the_sunset_goes_between_its_hours() {
        let mut w = Weather::sample(1_798_400_700);
        let first = w.hours[0].at;
        w.days[0].sunrise = first - 90_000;
        w.days[0].sunset = first + 2 * 3600 + 360;
        let steps = w.next_steps(1_798_400_700, 6, true);
        assert_eq!(steps.len(), 6);
        assert_eq!((steps[3].at, steps[3].sky, steps[3].temp), (w.days[0].sunset, None, w.hours[2].temp));
        assert!(steps.windows(2).all(|s| s[0].at < s[1].at));
        assert!(w.next_steps(1_798_400_700, 6, false).iter().all(|s| s.sky.is_some()));
    }

    #[test]
    fn only_rounded_coordinates_are_sent() {
        let city = City { name: "Mi pueblo".into(), zone: "Europe/Madrid".into(), lat: 43.012_34, lon: -7.555_5 };
        let url = url(&city);
        assert!(url.contains("latitude=43.01&longitude=-7.56&"), "{url}");
        assert!(!url.contains("pueblo") && !url.contains(' '));
    }
}

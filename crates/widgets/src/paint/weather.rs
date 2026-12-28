//! Clima: pronóstico, detalles, por días, y amanecer y atardecer.

use gtk4::cairo;
use gtk4::pango::Weight;
use malus_de_common::i18n::{t, tf};
use malus_de_common::widgets::{City, WidgetKind};
use malus_de_ui::shape;
use malus_de_ui::tokens::Rgba;

use super::calendar::day_short;
use super::{Action, Scene};
use crate::data::weather::{Day, Sky, Weather};
use crate::data::Job;
use crate::draw::{Type, WHITE, YELLOW};

const APP: Action = Action::App(&["org.gnome.Weather", "org.kde.kweather"]);
const PAD: f64 = 18.0;

fn bold(size: f64) -> Type {
    Type::semibold(size, WHITE)
}

fn dim(size: f64) -> Type {
    Type::semibold(size, WHITE.with_alpha(0.68))
}

/// Color de una temperatura (°C) en las barras.
fn heat(c: f64) -> Rgba {
    const STOPS: [(f64, u32); 6] =
        [(-5.0, 0x6aa8ff), (6.0, 0x62d2e6), (13.0, 0x8fd9a8), (20.0, 0xf5d04a), (28.0, 0xf6a13a), (36.0, 0xef5b3b)];
    let next = STOPS.iter().position(|s| c < s.0).unwrap_or(STOPS.len());
    if next == 0 || next == STOPS.len() {
        return Rgba::hex(STOPS[next.min(STOPS.len() - 1)].1);
    }
    let ((a, x), (b, y)) = (STOPS[next - 1], STOPS[next]);
    let (k, x, y) = ((c - a) / (b - a), Rgba::hex(x), Rgba::hex(y));
    Rgba::new(x.r + (y.r - x.r) * k, x.g + (y.g - x.g) * k, x.b + (y.b - x.b) * k, 1.0)
}

impl Scene<'_> {
    pub(super) fn weather(&self) {
        let now = self.at.now.to_unix();
        if self.sample {
            let w = Weather::sample(now);
            return self.weather_moving(&crate::cities::default_city(0), &w, now, true);
        }
        let Some(city) = crate::cities::of(self.item) else {
            self.sky_back(Sky::Clear, true);
            self.hit_all(Action::ChooseCity);
            return self.weather_message(t("widgets.choose_city"));
        };
        let key = crate::data::city_key(&city);
        let Some(w) = self.data.weather.get(&key) else {
            if self.data.offline.contains(&key) {
                self.sky_back(Sky::Cloudy, true);
                self.p.text(&city.name, PAD, 15.0, bold(13.0).within(self.w - 2.0 * PAD));
                return self.weather_message(t("widgets.weather_offline"));
            }
            return self.weather_loading();
        };
        self.hit_all(APP);
        let shown = super::arrival(self.data, &Job::Weather(key)).unwrap_or(1.0);
        if shown < 1.0 {
            self.weather_loading();
            self.p.cr.push_group();
        }
        self.weather_moving(&city, w, now, false);
        if shown < 1.0 && self.p.cr.pop_group_to_source().is_ok() {
            let _ = self.p.cr.paint_with_alpha(shown);
        }
    }

    /// El cielo en movimiento, con los datos encima.
    fn weather_moving(&self, city: &City, w: &Weather, now: i64, sample: bool) {
        self.sky_back(w.sky, w.day);
        self.scenery(w.sky, w.day, w.wind);
        self.p.layer(self.w, self.h, |p| {
            Scene { p, hits: Default::default(), ..*self }.weather_of(city, w, now, sample);
        });
        let right = self.w - PAD;
        let (x, y, size) = match self.item.kind {
            WidgetKind::Sun => return,
            WidgetKind::Forecast if self.small() => (PAD + 8.0, 104.0, 20.0),
            WidgetKind::Forecast => (right - 9.0, 27.0, 20.0),
            _ => (right - 7.0, 23.0, 18.0),
        };
        self.p.sky_moving(w.sky, w.day, x, y, size);
    }

    /// Barras donde irán los datos, mientras llegan.
    fn weather_loading(&self) {
        self.sky_back(Sky::Clear, true);
        let bar = |x: f64, y: f64, w: f64, h: f64| self.p.fill_box(x, y, w, h, 3.0, WHITE.with_alpha(0.2));
        let right = self.w - PAD;
        bar(PAD, 17.0, 72.0, 10.0);
        bar(PAD, 38.0, 52.0, 28.0);
        if self.small() || self.item.kind != WidgetKind::Forecast {
            bar(right - 16.0, 15.0, 16.0, 16.0);
            for (i, w) in [70.0, self.w - 2.0 * PAD, 88.0].into_iter().enumerate() {
                bar(PAD, 90.0 + 21.0 * i as f64, w, 9.0);
            }
            return;
        }
        bar(right - 16.0, 19.0, 16.0, 16.0);
        bar(right - 52.0, 42.0, 52.0, 8.0);
        bar(right - 84.0, 57.0, 84.0, 8.0);
        let rows = self.hour_rows();
        for i in 0..6 {
            let x = self.hour_x(i);
            bar(x - 12.0, rows.0 - 4.0, 24.0, 8.0);
            bar(x - 9.0, rows.1 - 9.0, 18.0, 18.0);
            bar(x - 10.0, rows.2 - 5.0, 20.0, 9.0);
        }
        if self.large() {
            for i in 0..5 {
                bar(PAD, 201.0 + 27.0 * f64::from(i), self.w - 2.0 * PAD, 9.0);
            }
        }
    }

    /// A qué altura van la hora, el cielo y la temperatura de la tira.
    fn hour_rows(&self) -> (f64, f64, f64) {
        if self.large() { (107.0, 136.0, 165.0) } else { (92.0, 116.0, 140.0) }
    }

    fn hour_x(&self, i: usize) -> f64 {
        34.0 + (self.w - 68.0) * i as f64 / 5.0
    }

    fn weather_message(&self, text: &str) {
        self.p.sky(Sky::Partly, true, self.w / 2.0, self.h / 2.0 - 14.0, 48.0);
        let style = bold(12.5).within(self.w - 36.0).center().lines(2);
        self.p.text(text, self.w / 2.0, self.h / 2.0 + 18.0, style);
    }

    fn sky_back(&self, sky: Sky, day: bool) {
        let (top, bottom) = match (sky, day) {
            (Sky::Clear | Sky::Partly, true) => (0x27548a, 0x5f94c9),
            (Sky::Clear | Sky::Partly, false) => (0x10183a, 0x3a4675),
            (Sky::Storm, _) => (0x23293a, 0x4d5870),
            (_, true) => (0x4c5d70, 0x8696a8),
            (_, false) => (0x1d2433, 0x465064),
        };
        self.backdrop(self.h, Rgba::hex(top), Rgba::hex(bottom));
    }

    fn degrees(&self, c: f64) -> String {
        // Sin «-0°».
        format!("{}°", self.at.region.degrees(c).round() as i64)
    }

    fn weather_of(&self, city: &City, w: &Weather, now: i64, sample: bool) {
        let name = city.name.split(',').next().unwrap_or_default();
        let days = w.next_days(now);
        let Some(today) = days.first() else { return };
        match self.item.kind {
            WidgetKind::Forecast => self.forecast(name, city, w, days, today, now, sample),
            WidgetKind::Sun => self.sun_times(city, days, now, sample),
            _ => self.weather_small(name, city, w, days, today),
        }
    }

    fn high_low(&self, day: &Day) -> String {
        let n = |c: f64| (self.at.region.degrees(c).round() as i64).to_string();
        tf("widgets.high_low", &[("max", &n(day.max)), ("min", &n(day.min))])
    }

    #[allow(clippy::too_many_arguments)]
    fn forecast(&self, name: &str, city: &City, w: &Weather, days: &[Day], today: &Day, now: i64, sample: bool) {
        let sky = t(w.sky.text_key(w.day));
        let right = self.w - PAD;
        let room = if self.small() { self.w - 2.0 * PAD } else { 190.0 };
        self.p.text(name, PAD, 14.0, bold(13.0).within(room));
        self.p.text(&self.degrees(w.temp), PAD - 1.0, 29.0, Type::new(38.0, Weight::Light, WHITE));
        if self.small() {
            self.p.text(sky, PAD, 117.0, bold(12.0).within(room));
            self.p.text(&self.high_low(today), PAD, 133.0, bold(12.0).within(room));
            return;
        }
        // La parte derecha se alinea al borde: su texto se mide sin ancho fijo.
        self.p.text(sky, right, 39.0, bold(11.5).right());
        self.p.text(&self.high_low(today), right, 54.0, bold(11.5).right());

        let (label, icon, temp) = self.hour_rows();
        // Los días de muestra no están en la hora de aquí.
        for (i, step) in w.next_steps(now, 6, !sample).iter().enumerate() {
            let x = self.hour_x(i);
            let local = if sample { None } else { self.city_time(step.at, city) };
            let local = local.or_else(|| glib::DateTime::from_unix_local(step.at).ok());
            let text = |f: &dyn Fn(&glib::DateTime) -> String| local.as_ref().map_or_else(String::new, f);
            match step.sky {
                Some(sky) => {
                    self.p.text_mid(&text(&|d| self.at.hour(d.hour())), x, label, dim(10.5).center());
                    self.p.sky(sky, step.day, x, icon, 20.0);
                }
                None => {
                    self.p.text_mid(&text(&|d| self.at.time_short(d)), x, label, dim(10.5).center());
                    self.horizon(x, icon, 17.0, YELLOW);
                }
            }
            self.p.text_mid(&self.degrees(step.temp), x + 2.0, temp, bold(12.5).center());
        }
        if !self.large() {
            return;
        }
        for y in [90.0, 185.0] {
            self.p.hline(PAD, y, self.w - 2.0 * PAD, WHITE.with_alpha(0.25));
        }
        let shown = &days[1.min(days.len() - 1)..days.len().min(6)];
        let low = shown.iter().map(|d| d.min).fold(f64::MAX, f64::min);
        let high = shown.iter().map(|d| d.max).fold(f64::MIN, f64::max);
        let (bar_x, bar_w) = (158.0, 126.0);
        let at = |c: f64| bar_x + bar_w * (c - low) / (high - low).max(1.0);
        for (i, day) in shown.iter().enumerate() {
            let y = 205.0 + 27.0 * i as f64;
            self.p.text_mid(&self.weekday_of(day.at, city), PAD, y, bold(12.5));
            self.p.sky(day.sky, true, 96.0, y, 20.0);
            self.p.text_mid(&self.degrees(day.min), 150.0, y, dim(12.5).right());
            self.p.text_mid(&self.degrees(day.max), right, y, bold(12.5).right());
            self.p.fill_box(bar_x, y - 2.0, bar_w, 4.0, 2.0, WHITE.with_alpha(0.14));
            let (x0, x1) = (at(day.min), at(day.max).max(at(day.min) + 4.0));
            let g = cairo::LinearGradient::new(x0, 0.0, x1, 0.0);
            for k in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let c = self.p.tone(heat(day.min + (day.max - day.min) * k));
                g.add_color_stop_rgb(k, c.r, c.g, c.b);
            }
            shape::squircle(self.p.cr, x0, y - 2.0, x1 - x0, 4.0, 2.0);
            if self.p.cr.set_source(&g).is_ok() {
                let _ = self.p.cr.fill();
            }
        }
    }

    /// Día de la semana de una fecha, en la ciudad.
    fn weekday_of(&self, at: i64, city: &City) -> String {
        // A mediodía, para que un cambio de hora no lo lleve al día de al lado.
        match self.city_time(at + 43_200, city) {
            // GLib cuenta desde el lunes = 1; el día 4 de 1970 fue lunes.
            Some(d) => day_short(i64::from(d.day_of_week()) + 3),
            None => day_short(self.day_of(at + 43_200)),
        }
    }

    fn weather_small(&self, name: &str, city: &City, w: &Weather, days: &[Day], today: &Day) {
        let right = self.w - PAD;
        self.p.text(name, PAD, 14.0, bold(13.0).within(100.0));
        self.p.text(&self.degrees(w.temp), PAD - 1.0, 28.0, Type::new(34.0, Weight::Light, WHITE));
        self.p.text(&format!("↑{}", self.degrees(today.max)), right, 34.0, bold(12.0).right());
        self.p.text(&format!("↓{}", self.degrees(today.min)), right, 50.0, dim(12.0).right());
        let room = self.w - 2.0 * PAD;
        if self.item.kind == WidgetKind::DailyForecast {
            for (i, day) in days.iter().skip(1).take(4).enumerate() {
                let y = 83.0 + 20.0 * i as f64;
                self.p.text_mid(&self.weekday_of(day.at, city), PAD, y, bold(12.0));
                self.p.sky(day.sky, true, 66.0, y, 17.0);
                self.p.text_mid(&self.degrees(day.min), 114.0, y, dim(12.0).right());
                self.p.text_mid(&self.degrees(day.max), right, y, bold(12.0).right());
            }
            return;
        }
        let rain = days.iter().find(|d| d.rain_chance >= 25);
        let rain = rain.map_or_else(
            || t("widgets.precipitation_none").to_string(),
            |d| tf("widgets.precipitation_day", &[("chance", &d.rain_chance.to_string()), ("day", &self.weekday_of(d.at, city))]),
        );
        let wind = if self.at.region.measurement_system == 0 {
            format!("{} km/h", w.wind.round())
        } else {
            format!("{} mph", (w.wind / 1.609_344).round())
        };
        self.p.text(t("widgets.precipitation"), PAD, 82.0, bold(11.5).within(room));
        self.p.text(&rain, PAD, 96.0, dim(11.5).within(room));
        let half = room / 2.0;
        for (i, (title, value)) in [("widgets.wind", wind), ("widgets.uv", format!("{}", w.uv.round()))].iter().enumerate() {
            let x = PAD + (half + 4.0) * i as f64;
            self.p.text(t(title), x, 117.0, bold(11.5).within(half + 6.0));
            self.p.text(value, x, 131.0, dim(11.5).within(half));
        }
    }

    fn sun_times(&self, city: &City, days: &[Day], now: i64, sample: bool) {
        // Lo que toca ahora, en grande; lo siguiente, debajo.
        let mut next: Vec<(i64, bool)> = days.iter().flat_map(|d| [(d.sunrise, true), (d.sunset, false)]).collect();
        next.retain(|(at, _)| *at > now);
        next.sort_unstable();
        let Some((first, second)) = next.first().zip(next.get(1)) else { return };
        let time = |at: i64| {
            // Los de muestra ya están en la hora de aquí.
            let there = if sample { glib::DateTime::from_unix_utc(at).ok() } else { self.city_time(at, city) };
            there.map_or_else(String::new, |d| self.at.time(&d))
        };
        self.horizon(PAD + 7.0, 22.0, 15.0, YELLOW);
        let title = t(if first.1 { "widgets.sunrise" } else { "widgets.sunset" }).to_uppercase();
        self.p.text_mid(&title, PAD + 20.0, 24.0, bold(12.0).within(self.w - 2.0 * PAD - 20.0));
        self.p.text_fit(&time(first.0), PAD, 64.0, self.w - 2.0 * PAD, Type::regular(29.0, WHITE));
        let key = if second.1 { "widgets.sunrise_at" } else { "widgets.sunset_at" };
        let style = bold(12.0).within(self.w - 2.0 * PAD);
        self.p.text(&tf(key, &[("time", &time(second.0))]), PAD, 130.0, style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::holidays::weekday;

    #[test]
    fn warmer_is_redder_and_nothing_goes_out_of_range() {
        let warmth: Vec<f64> = [-40.0, 0.0, 15.0, 25.0].iter().map(|c| heat(*c).r - heat(*c).b).collect();
        assert!(warmth.windows(2).all(|w| w[0] <= w[1]), "{warmth:?}");
    }

    #[test]
    fn the_first_monday_is_a_monday() {
        assert_eq!(weekday(1 + 3), 0);
        assert_eq!(weekday(7 + 3), 6);
    }
}

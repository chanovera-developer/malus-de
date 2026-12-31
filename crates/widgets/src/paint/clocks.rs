//! Relojes: digital, de agujas y de otras ciudades.

use std::f64::consts::{PI, TAU};

use gtk4::pango::Weight;
use malus_de_common::i18n::{t, tf};
use malus_de_common::widgets::{City, WidgetKind};
use malus_de_ui::shape;
use malus_de_ui::tokens::Rgba;

use super::{twelve, Action, Scene};
use crate::cities;
use crate::data::events::local_day;
use crate::draw::{Type, WHITE};

const CLOCKS: Action = Action::App(&["dev.malus.Clock", "org.gnome.clocks", "org.kde.kclock"]);
const ORANGE: Rgba = Rgba::hex(0xff9500);
const FACE_INK: Rgba = Rgba::hex(0x1d1d1f);

/// Rayas o números de la esfera.
#[derive(Clone, Copy, PartialEq)]
enum Marks {
    Numbers,
    Lines,
}

/// Hora de otra ciudad.
struct There {
    name: String,
    short: String,
    /// Horas, minutos y segundos.
    time: (i32, i32, i32),
    /// Días de diferencia con el de aquí.
    day: i64,
    /// Minutos de diferencia.
    apart: i64,
}

impl Scene<'_> {
    fn there(&self, slot: usize) -> There {
        let city: City = self.item.cities.get(slot).cloned().unwrap_or_else(|| cities::default_city(slot));
        let now = &self.at.now;
        let zone = crate::data::zone(&city.zone);
        let there = zone.and_then(|z| now.to_timezone(&z).ok()).unwrap_or_else(|| now.clone());
        let naive = |d: &glib::DateTime| d.to_unix() + d.utc_offset().as_seconds();
        let day = |d: &glib::DateTime| naive(d).div_euclid(86_400);
        There {
            short: cities::short_name(&city.name),
            name: city.name.split(',').next().unwrap_or_default().to_string(),
            time: (there.hour(), there.minute(), there.second()),
            day: day(&there) - day(now),
            apart: (naive(&there) - naive(now)) / 60,
        }
    }

    fn is_city(&self) -> bool {
        self.item.kind.cities() > 0
    }

    pub(super) fn digital(&self) {
        self.hit_all(CLOCKS);
        let there = self.is_city().then(|| self.there(0));
        let (h, m, s) = there.as_ref().map_or((self.at.now.hour(), self.at.now.minute(), self.at.now.second()), |c| c.time);
        self.border_ticks(s);
        let text = format!("{}:{m:02}", if self.at.clock_24h { h } else { twelve(h) });
        // Cifras altas y estrechas: se comprimen a lo ancho.
        let style = Type::new(56.0, Weight::Heavy, self.p.ink()).center().tabular();
        let natural = self.p.measure(&text, style).0;
        let squeeze = (104.0 / natural).min(0.76);
        let cr = self.p.cr;
        let _ = cr.save();
        cr.translate(self.w / 2.0, self.h / 2.0);
        cr.scale(squeeze, 1.0);
        self.p.text_mid(&text, 0.0, 0.0, style);
        let _ = cr.restore();
        if let Some(city) = there {
            let style = Type::semibold(12.5, self.p.ink2()).center();
            self.p.text_mid(&city.short, self.w / 2.0, 38.0, style);
            self.p.text_mid(&signed(city.apart), self.w / 2.0, 126.0, style);
        }
    }

    /// Sesenta rayitas por el borde; se van apagando desde la del segundo en curso hacia atrás.
    fn border_ticks(&self, second: i32) {
        let c = self.w / 2.0;
        for i in 0..60 {
            let a = f64::from(i) * TAU / 60.0;
            let (dx, dy) = (a.sin(), -a.cos());
            // Punto de una superelipse, para seguir la esquina de la tarjeta.
            let k = (dx.abs().powf(5.0) + dy.abs().powf(5.0)).powf(-0.2);
            let (out, inner) = (k * (c - 9.0), k * (c - 15.0));
            let age = (second - i).rem_euclid(60);
            let alpha = 1.0 - 0.8 * f64::from(age) / 59.0;
            let color = self.p.ink().with_alpha(alpha * if i % 5 == 0 { 1.0 } else { 0.75 });
            self.p.segment((c + dx * inner, c + dy * inner), (c + dx * out, c + dy * out), 1.5, color);
        }
    }

    pub(super) fn analog(&self) {
        use WidgetKind as K;
        self.hit_all(CLOCKS);
        let there = self.is_city().then(|| self.there(0));
        let now = &self.at.now;
        let time = there.as_ref().map_or((now.hour(), now.minute(), now.second()), |c| c.time);
        let label = there.map(|c| (c.short, signed(c.apart)));
        let c = self.w / 2.0;
        match self.item.kind {
            K::ClockThree | K::CityThree => {
                self.square_face();
                self.label(c, c, 70.0, self.p.ink(), label);
                self.hands(c, c, 64.0, time, self.p.ink(), 1.0, true);
            }
            kind => {
                if kind != K::ClockOne {
                    self.backdrop(self.h, Rgba::hex(0x2e2e30), Rgba::hex(0x161617));
                }
                let marks = if matches!(kind, K::ClockTwo | K::CityTwo) { Marks::Lines } else { Marks::Numbers };
                self.p.disc(c, c, 72.0, WHITE);
                self.face(c, c, 72.0, FACE_INK, marks);
                self.label(c, c, 72.0, FACE_INK, label);
                self.hands(c, c, 62.0, time, FACE_INK, 1.0, true);
            }
        }
    }

    /// Ciudad y diferencia, dentro de la esfera.
    fn label(&self, cx: f64, cy: f64, r: f64, ink: Rgba, label: Option<(String, String)>) {
        if let Some((name, apart)) = label {
            let style = Type::semibold(r * 0.17, ink.with_alpha(0.5)).center();
            self.p.text_mid(&name, cx, cy - r * 0.34, style);
            self.p.text_mid(&apart, cx, cy + r * 0.36, style);
        }
    }

    fn face(&self, cx: f64, cy: f64, r: f64, ink: Rgba, marks: Marks) {
        for i in 0..60 {
            let (s, c) = (f64::from(i) * TAU / 60.0).sin_cos();
            let hour = i % 5 == 0;
            let at = |k: f64| (cx + s * r * k, cy - c * r * k);
            match marks {
                Marks::Lines if hour => self.p.segment(at(0.72), at(0.90), r * 0.045, ink.with_alpha(0.5)),
                Marks::Lines => {}
                Marks::Numbers => {
                    let color = ink.with_alpha(if hour { 0.8 } else { 0.35 });
                    self.p.segment(at(0.925), at(0.965), r * 0.016, color);
                }
            }
            if marks == Marks::Numbers && hour {
                let n = if i == 0 { 12 } else { i / 5 };
                let (x, y) = at(0.77);
                self.p.text_mid(&n.to_string(), x, y, Type::semibold(r * 0.20, ink).center());
            }
        }
    }

    /// Esfera cuadrada: las rayas llegan al borde de la tarjeta.
    fn square_face(&self) {
        let c = self.w / 2.0;
        let ink = self.p.ink();
        for i in 0..60 {
            let a = f64::from(i) * TAU / 60.0;
            let (dx, dy) = (a.sin(), -a.cos());
            let k = (dx.abs().powf(6.0) + dy.abs().powf(6.0)).powf(-1.0 / 6.0);
            let hour = i % 5 == 0;
            let long = if hour { 17.0 } else { 9.0 };
            let (out, inner) = (k * (c - 8.0), k * (c - 8.0 - long));
            let (width, alpha) = if hour { (2.2, 0.9) } else { (1.1, 0.4) };
            self.p.segment((c + dx * inner, c + dy * inner), (c + dx * out, c + dy * out), width, ink.with_alpha(alpha));
        }
        for (n, dx, dy) in [("12", 0.0, -1.0), ("3", 1.0, 0.0), ("6", 0.0, 1.0), ("9", -1.0, 0.0)] {
            self.p.text_mid(n, c + dx * 44.0, c + dy * 44.0, Type::semibold(22.0, ink).center());
        }
    }

    /// Agujas para un minutero de largo `r`.
    fn hands(&self, cx: f64, cy: f64, r: f64, (h, m, s): (i32, i32, i32), ink: Rgba, bold: f64, seconds: bool) {
        let minute = f64::from(m) + f64::from(s) / 60.0;
        let hour = f64::from(h % 12) + minute / 60.0;
        let hand = |turn: f64, from: f64, to: f64, width: f64, color: Rgba| {
            let (s, c) = (turn * TAU).sin_cos();
            self.p.segment((cx + s * from, cy - c * from), (cx + s * to, cy - c * to), width, color);
        };
        let w = r * 0.075 * bold;
        for (turn, long) in [(hour / 12.0, 0.62), (minute / 60.0, 1.0)] {
            // Un cuello fino junto al centro y el resto grueso.
            hand(turn, 0.0, r * 0.2, w * 0.45, ink);
            hand(turn, r * 0.2, r * long, w, ink);
        }
        if seconds {
            hand(f64::from(s) / 60.0, -r * 0.16, r * 1.04, w * 0.26, ORANGE);
        }
        self.p.disc(cx, cy, w * 0.75, if seconds { ORANGE } else { ink });
        self.p.disc(cx, cy, w * 0.32, WHITE);
    }

    pub(super) fn world(&self) {
        self.hit_all(CLOCKS);
        self.backdrop(self.h, Rgba::hex(0x2e2e30), Rgba::hex(0x161617));
        for slot in 0..4 {
            let there = self.there(slot);
            // De día, la esfera es clara.
            let day = (6..18).contains(&there.time.0);
            let (cx, cy, r) = if self.small() {
                (46.0 + 72.0 * (slot % 2) as f64, 46.0 + 72.0 * (slot / 2) as f64, 31.0)
            } else {
                (53.0 + 79.3 * slot as f64, 60.0, 35.0)
            };
            let ink = if day { FACE_INK } else { WHITE };
            self.p.disc(cx, cy, r, if day { WHITE } else { WHITE.with_alpha(0.09) });
            self.face(cx, cy, r, ink, Marks::Numbers);
            if self.small() {
                self.p.text_mid(&there.short, cx, cy - r * 0.36, Type::semibold(6.5, ink.with_alpha(0.55)).center());
            }
            self.hands(cx, cy, r * 0.84, there.time, ink, 1.0, true);
            if !self.small() {
                let style = |c| Type::semibold(11.0, c).center().within(76.0);
                let day = match there.day {
                    0 => t("widgets.today"),
                    1.. => t("widgets.tomorrow"),
                    _ => t("widgets.yesterday"),
                };
                // Con ancho fijo, la alineación va dentro del hueco.
                self.p.text(&there.name, cx, 101.0, style(WHITE));
                self.p.text(day, cx, 116.0, style(WHITE.with_alpha(0.55)));
                self.p.text(&apart_text(there.apart), cx, 130.0, style(WHITE.with_alpha(0.55)));
            }
        }
    }

    /// Hora local de una ciudad, para los de clima.
    pub(super) fn city_time(&self, at: i64, city: &City) -> Option<glib::DateTime> {
        let zone = crate::data::zone(&city.zone)?;
        glib::DateTime::from_unix_utc(at).ok()?.to_timezone(&zone).ok()
    }

    /// El día local (de aquí) de un instante.
    pub(super) fn day_of(&self, at: i64) -> i64 {
        local_day(at)
    }

    /// Un cuadrado con esquinas, sin relleno; lo usan los iconos dibujados.
    pub(super) fn stroke_box(&self, x: f64, y: f64, w: f64, h: f64, r: f64, line: f64, color: Rgba) {
        shape::squircle(self.p.cr, x, y, w, h, r);
        self.p.set(color);
        self.p.cr.set_line_width(line);
        let _ = self.p.cr.stroke();
    }

    pub(super) fn triangle(&self, cx: f64, cy: f64, w: f64, h: f64, flip: bool, color: Rgba) {
        let k = if flip { -1.0 } else { 1.0 };
        let cr = self.p.cr;
        cr.new_path();
        cr.move_to(cx - k * w / 2.0, cy - h / 2.0);
        cr.line_to(cx + k * w / 2.0, cy);
        cr.line_to(cx - k * w / 2.0, cy + h / 2.0);
        cr.close_path();
        self.p.set(color);
        cr.set_line_join(gtk4::cairo::LineJoin::Round);
        cr.set_line_width(w * 0.12);
        let _ = cr.fill_preserve();
        let _ = cr.stroke();
    }

    /// Media luna de sol saliendo o poniéndose.
    pub(super) fn horizon(&self, cx: f64, cy: f64, size: f64, color: Rgba) {
        let u = size / 14.0;
        self.p.set(color);
        self.p.cr.new_path();
        self.p.cr.arc(cx, cy + 2.0 * u, 3.4 * u, PI, TAU);
        let _ = self.p.cr.fill();
        self.p.segment((cx - 6.5 * u, cy + 4.0 * u), (cx + 6.5 * u, cy + 4.0 * u), 1.3 * u, color);
        for a in [-0.9_f64, 0.0, 0.9] {
            let (s, c) = a.sin_cos();
            let at = |k: f64| (cx + s * k * u, cy + 2.0 * u - c * k * u);
            self.p.segment(at(5.0), at(6.6), 1.2 * u, color);
        }
    }
}

/// «+7», «-2», «+5:30».
fn signed(minutes: i64) -> String {
    let sign = if minutes < 0 { "-" } else { "+" };
    format!("{sign}{}", hours(minutes))
}

fn hours(minutes: i64) -> String {
    let (h, m) = (minutes.abs() / 60, minutes.abs() % 60);
    if m == 0 { h.to_string() } else { format!("{h}:{m:02}") }
}

fn apart_text(minutes: i64) -> String {
    if minutes == 0 {
        return t("widgets.same_time").into();
    }
    let sign = if minutes < 0 { "-" } else { "+" };
    tf("widgets.hours_apart", &[("sign", sign), ("hours", &hours(minutes))])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences_keep_their_sign_and_half_hours() {
        assert_eq!(signed(-120), "-2");
        assert_eq!(signed(330), "+5:30");
        assert_eq!(signed(-570), "-9:30");
        assert_eq!(apart_text(0), t("widgets.same_time"));
    }
}

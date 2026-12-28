//! El cielo que se mueve detrás de los datos del clima: nubes, lluvia, nieve, niebla, estrellas y
//! relámpagos. Todo sale de la hora de la animación, sin guardar nada: el mismo instante se dibuja
//! siempre igual, y al parar se queda como estaba.

use std::cell::RefCell;
use std::f64::consts::{PI, TAU};
use std::thread::LocalKey;

use gtk4::cairo;
use malus_de_ui::tokens::Rgba;

use super::Scene;
use crate::data::weather::Sky;
use crate::draw::WHITE;

/// Fotogramas por segundo de cada cielo. Lo que solo flota se ve igual de suave con menos.
pub fn frames(sky: Sky) -> f64 {
    match sky {
        Sky::Drizzle | Sky::Rain | Sky::Snow | Sky::Storm => 30.0,
        Sky::Clear | Sky::Partly | Sky::Cloudy | Sky::Fog => 15.0,
    }
}

/// Segundos entre un relámpago y el siguiente.
const STORM_EVERY: f64 = 9.0;
/// Segundos entre una estrella fugaz y la siguiente.
const METEOR_EVERY: f64 = 17.0;

/// Un número fijo entre 0 y 1 para la pieza `i`; `salt` distingue sus medidas.
fn chance(i: usize, salt: u32) -> f64 {
    let mut x = (i as u32).wrapping_mul(0x9e37_79b9) ^ salt.wrapping_mul(0x85eb_ca6b);
    x = (x ^ (x >> 15)).wrapping_mul(0x2c1b_3c6d);
    x = (x ^ (x >> 12)).wrapping_mul(0x297a_2d39);
    f64::from(x ^ (x >> 15)) / f64::from(u32::MAX)
}

/// Cuánto brilla el relámpago: sube de golpe, se apaga y repite más flojo. Nunca parpadea.
pub fn lightning(t: f64) -> f64 {
    let since = t.rem_euclid(STORM_EVERY) - 2.0;
    let pulse = |at: f64, fade: f64| {
        let s = since - at;
        if s < 0.0 { 0.0 } else { (s / 0.05).min(1.0) * (-(s - 0.05).max(0.0) / fade).exp() }
    };
    (pulse(0.0, 0.16) + 0.6 * pulse(0.55, 0.34)).min(1.0)
}

const CLOUD: (i32, i32) = (128, 64);

/// Dibujos que se hacen una vez, pequeños, y luego solo se mueven y se estiran.
struct Sprites {
    count: usize,
    make: fn(usize) -> Option<cairo::ImageSurface>,
    made: RefCell<Vec<cairo::ImageSurface>>,
}

thread_local! {
    static CLOUDS: Sprites = const { Sprites { count: 4, make: cloud, made: RefCell::new(Vec::new()) } };
    static SUNSHINE: Sprites = const { Sprites { count: 1, make: |_| sunshine(), made: RefCell::new(Vec::new()) } };
}

/// Un resplandor que se apaga hacia fuera.
fn sunshine() -> Option<cairo::ImageSurface> {
    let (side, r) = (160, 80.0);
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, side, side).ok()?;
    let cr = cairo::Context::new(&surface).ok()?;
    let g = cairo::RadialGradient::new(r, r, 0.0, r, r, r);
    let c = Rgba::hex(0xfff3d4);
    for (at, alpha) in [(0.0, 0.46), (0.12, 0.36), (0.3, 0.20), (0.55, 0.08), (0.8, 0.018), (1.0, 0.0)] {
        g.add_color_stop_rgba(at, c.r, c.g, c.b, alpha);
    }
    cr.set_source(&g).ok()?;
    cr.paint().ok()?;
    drop(cr);
    Some(surface)
}

/// Una nube de bordes suaves, hecha de bocanadas.
fn cloud(shape: usize) -> Option<cairo::ImageSurface> {
    let (w, h) = (f64::from(CLOUD.0), f64::from(CLOUD.1));
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, CLOUD.0, CLOUD.1).ok()?;
    let cr = cairo::Context::new(&surface).ok()?;
    for i in 0..11 {
        let at = |salt| chance(i, salt + 10 * shape as u32);
        let across = (i as f64 + 0.5) / 11.0;
        let tall = (across * PI).sin();
        let r = h * (0.17 + 0.20 * tall * (0.6 + 0.4 * at(1)));
        let x = r + (w - 2.0 * r) * across;
        let y = h * (0.64 - 0.26 * tall * at(2));
        let g = cairo::RadialGradient::new(x, y, 0.0, x, y, r);
        g.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.55);
        g.add_color_stop_rgba(0.5, 1.0, 1.0, 1.0, 0.30);
        g.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.0);
        cr.set_source(&g).ok()?;
        cr.arc(x, y, r, 0.0, TAU);
        cr.fill().ok()?;
    }
    drop(cr);
    Some(surface)
}

impl Scene<'_> {
    /// Lo que se mueve sobre el fondo de `sky`, y debajo de los textos. `wind`, en km/h.
    pub(super) fn scenery(&self, sky: Sky, day: bool, wind: f64) {
        let t = self.p.motion;
        let breeze = (wind / 14.0).clamp(0.6, 2.2);
        match (sky, day) {
            (Sky::Clear, true) => self.sunshine(t, 1.0),
            (Sky::Clear, false) => self.stars(t, 1.0),
            (Sky::Partly, true) => {
                self.sunshine(t, 0.7);
                self.clouds(t * breeze, 3, 0.34);
            }
            (Sky::Partly, false) => {
                self.stars(t, 0.75);
                self.clouds(t * breeze, 3, 0.20);
            }
            (Sky::Cloudy, _) => self.clouds(t * breeze, 5, if day { 0.36 } else { 0.18 }),
            (Sky::Fog, _) => self.haze(t, if day { 0.42 } else { 0.24 }),
            (Sky::Drizzle, _) => {
                self.clouds(t * breeze, 4, if day { 0.26 } else { 0.14 });
                self.rain(t, wind, 0.45);
            }
            (Sky::Rain, _) => {
                self.clouds(t * breeze, 4, if day { 0.22 } else { 0.12 });
                self.rain(t, wind, 1.0);
            }
            (Sky::Snow, _) => {
                self.clouds(t * breeze, 4, if day { 0.24 } else { 0.13 });
                self.snow(t, wind);
            }
            (Sky::Storm, _) => {
                self.flash(lightning(t));
                self.clouds(t * breeze, 5, 0.17 + 0.20 * lightning(t));
                self.rain(t, wind.max(18.0), 1.2);
            }
        }
    }

    fn tint(&self, color: Rgba, alpha: f64) -> Rgba {
        color.with_alpha(alpha * self.veil())
    }

    /// Cuánto se ve lo que se mueve. Atenuado se va el fondo de color, y esto queda sobre el cristal.
    fn veil(&self) -> f64 {
        0.6 + 0.4 * self.p.wash
    }

    /// La claridad alrededor del sol, que está arriba a la derecha.
    fn sunshine(&self, t: f64, strength: f64) {
        let breath = 0.5 + 0.5 * (t * 0.62).sin();
        let r = self.h.min(200.0) * (1.05 + 0.10 * breath);
        self.sprite(&SUNSHINE, 0, (self.w - 27.0 - r, 27.0 - r, 2.0 * r, 2.0 * r), strength * (0.74 + 0.26 * breath));
    }

    fn stars(&self, t: f64, strength: f64) {
        for i in 0..(self.w * self.h / 1500.0) as usize {
            let (x, y) = (chance(i, 1) * self.w, chance(i, 2).powf(1.4) * self.h);
            let glow = 0.55 + 0.45 * (t * (0.7 + 1.5 * chance(i, 3)) + chance(i, 4) * TAU).sin();
            let far = 1.0 - 0.6 * y / self.h;
            let r = 0.45 + 0.55 * chance(i, 5).powi(3);
            self.p.disc(x, y, r, self.tint(WHITE, 0.75 * glow * far * strength));
        }
        // Una fugaz de vez en cuando, cada vez por un sitio.
        let (turn, since) = ((t / METEOR_EVERY).floor(), t.rem_euclid(METEOR_EVERY) - 5.0);
        if !(0.0..0.8).contains(&since) {
            return;
        }
        let k = since / 0.8;
        let n = turn as usize;
        let (x, y) = (self.w * (0.35 + 0.5 * chance(n, 6)) - 95.0 * k, self.h * 0.32 * chance(n, 7) + 42.0 * k);
        let g = cairo::LinearGradient::new(x, y, x + 34.0, y - 15.0);
        let c = self.tint(WHITE, 0.85 * (k * PI).sin() * strength);
        g.add_color_stop_rgba(0.0, c.r, c.g, c.b, c.a);
        g.add_color_stop_rgba(1.0, c.r, c.g, c.b, 0.0);
        self.p.cr.new_path();
        self.p.cr.move_to(x, y);
        self.p.cr.line_to(x + 34.0, y - 15.0);
        self.p.cr.set_line_width(1.1);
        if self.p.cr.set_source(&g).is_ok() {
            let _ = self.p.cr.stroke();
        }
    }

    /// `n` nubes que cruzan de izquierda a derecha; las de delante, más grandes y más deprisa.
    fn clouds(&self, t: f64, n: usize, alpha: f64) {
        // En los anchos hacen falta más para llenar lo mismo.
        let n = n + if self.small() { 0 } else { 2 };
        for i in 0..n {
            let near = chance(i, 21);
            let (w, h) = (120.0 + 90.0 * near, 52.0 + 34.0 * near);
            let track = self.w + w;
            let start = (i as f64 + 0.6 * chance(i, 22)) / n as f64 * track;
            let x = (start + t * (2.6 + 4.2 * near)).rem_euclid(track) - w;
            let y = -0.32 * h + (self.h * 0.42) * chance(i, 23);
            self.puff(i, x, y, w, h, alpha * (0.65 + 0.35 * near));
        }
    }

    fn puff(&self, shape: usize, x: f64, y: f64, w: f64, h: f64, alpha: f64) {
        self.sprite(&CLOUDS, shape, (x, y, w, h), alpha);
    }

    fn sprite(&self, from: &'static LocalKey<Sprites>, i: usize, (x, y, w, h): (f64, f64, f64, f64), alpha: f64) {
        from.with(|s| {
            let mut made = s.made.borrow_mut();
            if made.is_empty() {
                made.extend((0..s.count).filter_map(s.make));
            }
            let Some(image) = (!made.is_empty()).then(|| &made[i % made.len()]) else { return };
            let cr = self.p.cr;
            let _ = cr.save();
            cr.translate(x, y);
            cr.scale(w / f64::from(image.width()), h / f64::from(image.height()));
            if cr.set_source_surface(image, 0.0, 0.0).is_ok() {
                cr.source().set_filter(cairo::Filter::Bilinear);
                let _ = cr.paint_with_alpha(alpha * self.veil());
            }
            let _ = cr.restore();
        });
    }

    /// Bancos de niebla, anchos y bajos, que se cruzan.
    fn haze(&self, t: f64, alpha: f64) {
        for i in 0..6 {
            let (w, h) = (self.w * (1.1 + 0.5 * chance(i, 31)), 46.0 + 26.0 * chance(i, 32));
            let swing = (t * (0.07 + 0.05 * chance(i, 33)) + chance(i, 34) * TAU).sin();
            let x = (self.w - w) / 2.0 + swing * self.w * 0.32;
            let y = self.h * (i as f64 / 6.0) - h * 0.35 + 3.0 * (t * 0.23 + i as f64).sin();
            let a = alpha * (0.75 + 0.25 * (t * 0.31 + 1.7 * i as f64).sin());
            self.puff(i, x, y, w, h, a);
        }
    }

    fn rain(&self, t: f64, wind: f64, amount: f64) {
        let lean = (wind / 90.0).clamp(0.04, 0.42);
        let cr = self.p.cr;
        // Tres distancias: cada una se traza de una vez.
        for (depth, (speed, long, width, alpha)) in
            [(170.0, 6.0, 0.7, 0.20), (235.0, 9.0, 0.9, 0.28), (310.0, 13.0, 1.1, 0.36)].into_iter().enumerate()
        {
            let long = if amount < 0.6 { long * 0.55 } else { long };
            let track = self.h + long;
            let slide = lean * track;
            cr.new_path();
            for i in 0..(self.w * self.h / 1900.0 * amount) as usize {
                let id = i * 3 + depth;
                let fall = (chance(id, 41) * track + t * speed * (0.9 + 0.2 * chance(id, 42))).rem_euclid(track);
                let x = chance(id, 43) * (self.w + slide) - fall * lean;
                cr.move_to(x, fall - long);
                cr.line_to(x - long * lean, fall);
            }
            cr.set_line_width(width);
            cr.set_line_cap(cairo::LineCap::Round);
            self.p.set(self.tint(Rgba::hex(0xcfe6ff), alpha));
            let _ = cr.stroke();
        }
    }

    fn snow(&self, t: f64, wind: f64) {
        let push = (wind * 0.35).clamp(1.0, 14.0);
        for i in 0..(self.w * self.h / 780.0) as usize {
            let near = chance(i, 51);
            let r = 0.8 + 1.2 * near * near;
            let track = (self.w + 12.0, self.h + 8.0);
            let y = (chance(i, 52) * track.1 + t * (11.0 + 20.0 * near)).rem_euclid(track.1) - 4.0;
            let sway = (3.0 + 4.0 * near) * (t * (0.5 + 0.6 * chance(i, 53)) + chance(i, 54) * TAU).sin();
            let x = (chance(i, 55) * track.0 - t * push * (0.5 + near) + sway).rem_euclid(track.0) - 6.0;
            // Más tenue hacia abajo: son blancos, como las cifras.
            let faint = 1.0 - 0.5 * (y / self.h).clamp(0.0, 1.0);
            self.p.disc(x, y, r, self.tint(WHITE, (0.30 + 0.28 * near) * faint));
        }
    }

    /// El resplandor de un relámpago, más fuerte arriba.
    fn flash(&self, strength: f64) {
        if strength > 0.01 {
            let c = Rgba::hex(0xdfe6ff);
            self.gradient(0.0, 0.0, self.w, self.h, self.tint(c, 0.42 * strength), self.tint(c, 0.06 * strength));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lightning_is_rare_and_does_not_flicker() {
        let samples: Vec<f64> = (0..1800).map(|i| lightning(f64::from(i) * 0.01)).collect();
        assert!(samples.iter().all(|v| (0.0..=1.0).contains(v)));
        let peaks = samples.windows(3).filter(|w| w[0] < w[1] && w[1] >= w[2] && w[1] > 0.2).count();
        // Dos relámpagos de dos golpes en 18 s: muy por debajo de los tres por segundo que molestan.
        assert_eq!(peaks, 4);
        assert!(samples.iter().filter(|v| **v < 0.02).count() > 1300);
    }

    #[test]
    fn chances_are_spread_out() {
        let mean = (0..500).map(|i| chance(i, 1)).sum::<f64>() / 500.0;
        assert!((mean - 0.5).abs() < 0.05, "{mean}");
        assert!((0..500).all(|i| (0.0..=1.0).contains(&chance(i, 7))));
    }
}

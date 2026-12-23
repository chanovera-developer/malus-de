//! Movimiento de Canopy: muelles y burbujas, medidos fotograma a fotograma en grabaciones de Spotlight
//! (macOS Tahoe).
//!
//! - Al pasar el cursor, la barra se encoge, se pasa de largo y vuelve. De su extremo salen cuatro
//!   burbujas pequeñas; cada una tarda un poco más que la anterior en crecer y llegar a su sitio. Se
//!   solapan con un corte limpio, sin puentes, y los iconos aparecen desenfocados cuando ya son botones.
//! - Al recogerse se funden en una sola silueta y vuelven juntas a la barra.

use std::time::{Duration, Instant};

/// Respuesta (periodo sin amortiguar, en segundos) y amortiguación de un muelle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning(pub f64, pub f64);

/// La barra al separarse: llega un 8 % más allá de su ancho final antes de volver.
const BAR_SPLIT: Tuning = Tuning(0.382, 0.62);
/// Posición de cada burbuja al salir.
const BUBBLE_MOVE: [Tuning; 4] =
    [Tuning(0.35, 0.58), Tuning(0.453, 0.61), Tuning(0.549, 0.656), Tuning(0.599, 0.697)];
/// Tamaño de cada burbuja al salir.
const BUBBLE_GROW: [Tuning; 4] =
    [Tuning(0.42, 0.595), Tuning(0.525, 0.68), Tuning(0.648, 0.687), Tuning(0.70, 0.74)];
/// La tarjeta al crecer o encogerse, y las burbujas al recogerse con ella.
pub const CARD: Tuning = Tuning(0.285, 0.834);
/// Ancho de la barra al aparecer Canopy.
pub const APPEAR: Tuning = Tuning(0.268, 0.6);

/// Los iconos esperan a que las burbujas sean botones, y se enfocan poco a poco.
const ICONS_DELAY: Duration = Duration::from_millis(200);
const ICONS_IN: Duration = Duration::from_millis(260);
const ICONS_OUT: Duration = Duration::from_millis(70);
const FUSE_IN: Duration = Duration::from_millis(40);
const FUSE_OUT: Duration = Duration::from_millis(60);

/// Muelle amortiguado. Al cambiar de destino conserva la velocidad que llevaba.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    started_at: Instant,
    from: f64,
    to: f64,
    velocity: f64,
    tuning: Tuning,
}

impl Spring {
    pub fn settled(value: f64) -> Self {
        Self { started_at: Instant::now(), from: value, to: value, velocity: 0.0, tuning: CARD }
    }

    pub fn target(&self) -> f64 {
        self.to
    }

    pub fn jump(&mut self, value: f64) {
        *self = Self::settled(value);
    }

    pub fn retarget(&mut self, to: f64, now: Instant, tuning: Tuning) {
        if (self.to - to).abs() < 1e-4 {
            return;
        }
        let (from, velocity) = self.state_at(now);
        *self = Self { started_at: now, from, to, velocity, tuning };
    }

    /// Como [`Self::retarget`], pero arranca pasado `delay`. Solo espera si estaba en reposo.
    pub fn retarget_after(&mut self, to: f64, now: Instant, delay: Duration, tuning: Tuning) {
        let resting = !self.is_animating(now);
        let changes = (self.to - to).abs() >= 1e-4;
        self.retarget(to, now, tuning);
        if resting && changes {
            self.started_at = now + delay;
        }
    }

    pub fn value_at(&self, now: Instant) -> f64 {
        self.state_at(now).0
    }

    pub fn is_animating(&self, now: Instant) -> bool {
        (self.from != self.to || self.velocity != 0.0)
            && now.saturating_duration_since(self.started_at).as_secs_f64() < self.settle_time()
    }

    fn omega(&self) -> (f64, f64) {
        let Tuning(response, damping) = self.tuning;
        (std::f64::consts::TAU / response.max(0.01), damping.clamp(0.05, 0.99))
    }

    /// Hasta que lo que falta es una milésima del recorrido.
    fn settle_time(&self) -> f64 {
        let (w, z) = self.omega();
        1000f64.ln() / (z * w)
    }

    /// Valor y velocidad.
    fn state_at(&self, now: Instant) -> (f64, f64) {
        if !self.is_animating(now) {
            return (self.to, 0.0);
        }
        let t = now.saturating_duration_since(self.started_at).as_secs_f64();
        let (w, z) = self.omega();
        let (decay, wd) = (z * w, w * (1.0 - z * z).sqrt());
        let a = self.from - self.to;
        let b = (self.velocity + decay * a) / wd;
        let (sin, cos) = (wd * t).sin_cos();
        let e = (-decay * t).exp();
        (
            self.to + e * (a * cos + b * sin),
            e * ((b * wd - decay * a) * cos - (a * wd + decay * b) * sin),
        )
    }
}

/// Paso lineal entre dos valores; `started_at` puede estar en el futuro.
#[derive(Debug, Clone, Copy)]
struct Ramp {
    started_at: Instant,
    duration: Duration,
    from: f64,
    to: f64,
}

impl Ramp {
    fn settled(value: f64) -> Self {
        Self { started_at: Instant::now(), duration: Duration::from_millis(1), from: value, to: value }
    }

    fn retarget(&mut self, to: f64, now: Instant, delay: Duration, duration: Duration) {
        if (self.to - to).abs() > 1e-4 {
            *self = Self { started_at: now + delay, duration, from: self.value_at(now), to };
        }
    }

    fn value_at(&self, now: Instant) -> f64 {
        let t = now.saturating_duration_since(self.started_at).as_secs_f64() / self.duration.as_secs_f64();
        self.from + (self.to - self.from) * t.min(1.0)
    }

    fn is_animating(&self, now: Instant) -> bool {
        self.from != self.to && now < self.started_at + self.duration
    }
}

/// Las burbujas en un instante. En la barra, la posición y el tamaño, `0` es recogido y `1` en su
/// sitio; pueden pasarse un poco.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BubblePose {
    pub bar: f64,
    pub x: [f64; 4],
    pub size: [f64; 4],
    /// Iconos: `0` invisibles y desenfocados, `1` nítidos.
    pub icons: f64,
    /// Fusión de las piezas en una sola silueta.
    pub fuse: f64,
}

impl BubblePose {
    /// En reposo: separadas o recogidas.
    pub fn rest(split: bool) -> Self {
        let v = if split { 1.0 } else { 0.0 };
        Self { bar: v, x: [v; 4], size: [v; 4], icons: v, fuse: 1.0 - v }
    }

    /// Hay burbujas que dibujar.
    pub fn visible(&self) -> bool {
        self.x.iter().chain(&self.size).any(|v| v.abs() > 1e-3)
    }
}

#[derive(Debug, Clone)]
pub struct Bubbles {
    bar: Spring,
    x: [Spring; 4],
    size: [Spring; 4],
    icons: Ramp,
    fuse: Ramp,
}

impl Default for Bubbles {
    fn default() -> Self {
        Self::settled(false)
    }
}

impl Bubbles {
    pub fn settled(split: bool) -> Self {
        let v = if split { 1.0 } else { 0.0 };
        Self {
            bar: Spring::settled(v),
            x: [Spring::settled(v); 4],
            size: [Spring::settled(v); 4],
            icons: Ramp::settled(v),
            fuse: Ramp::settled(1.0 - v),
        }
    }

    /// Separadas, o de camino.
    pub fn is_split(&self) -> bool {
        self.bar.target() > 0.5
    }

    /// Separa o recoge las burbujas. Con «Reducir movimiento» no hay recorrido: solo se funden los iconos.
    pub fn set_split(&mut self, split: bool, now: Instant, reduced_motion: bool) {
        if self.is_split() == split {
            return;
        }
        let to = if split { 1.0 } else { 0.0 };
        if reduced_motion {
            let icons = self.icons;
            *self = Self::settled(split);
            self.icons = icons;
            self.icons.retarget(to, now, Duration::ZERO, ICONS_OUT);
            return;
        }
        self.bar.retarget(to, now, if split { BAR_SPLIT } else { CARD });
        for i in 0..4 {
            self.x[i].retarget(to, now, if split { BUBBLE_MOVE[i] } else { CARD });
            self.size[i].retarget(to, now, if split { BUBBLE_GROW[i] } else { CARD });
        }
        let icons_wait = if split && self.icons.value_at(now) <= 0.0 { ICONS_DELAY } else { Duration::ZERO };
        self.icons.retarget(to, now, icons_wait, if split { ICONS_IN } else { ICONS_OUT });
        self.fuse.retarget(1.0 - to, now, Duration::ZERO, if split { FUSE_OUT } else { FUSE_IN });
    }

    pub fn pose_at(&self, now: Instant) -> BubblePose {
        BubblePose {
            bar: self.bar.value_at(now),
            x: self.x.map(|s| s.value_at(now)),
            size: self.size.map(|s| s.value_at(now)),
            icons: self.icons.value_at(now),
            fuse: self.fuse.value_at(now),
        }
    }

    pub fn is_animating(&self, now: Instant) -> bool {
        self.bar.is_animating(now)
            || self.x.iter().chain(&self.size).any(|s| s.is_animating(now))
            || self.icons.is_animating(now)
            || self.fuse.is_animating(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn splitting_follows_the_recorded_frames() {
        let now = Instant::now();
        let mut b = Bubbles::default();
        b.set_split(true, now, false);
        // Extremo de la barra, y centro y radio de las burbujas en la grabación, en puntos.
        let bar = |p: &BubblePose| 650.0 - 256.0 * p.bar;
        let x = |p: &BubblePose, i: usize| 402.0 + ([431.2, 495.0, 559.0, 623.0][i] - 402.0) * p.x[i];
        let r = |p: &BubblePose, i: usize| 3.5 + 23.5 * p.size[i];
        for (at, end, circles) in [
            (161, 404.0, [(432.5, 25.4), (481.5, 19.7), (509.3, 16.5), (535.8, 14.8)]),
            (211, 376.5, [(434.7, 28.4), (497.1, 24.2), (539.9, 21.0), (577.8, 19.0)]),
            (294, 377.5, [(432.4, 28.8), (503.1, 27.9), (565.2, 25.9), (619.0, 24.0)]),
            (461, 395.5, [(431.2, 27.2), (495.7, 28.2), (565.2, 28.2), (632.3, 27.7)]),
        ] {
            let p = b.pose_at(now + ms(at));
            assert!((bar(&p) - end).abs() < 4.0, "{at} ms: barra {} y no {end}", bar(&p));
            for (i, (cx, radius)) in circles.into_iter().enumerate() {
                assert!((x(&p, i) - cx).abs() < 3.0, "{at} ms, {i}: x {} y no {cx}", x(&p, i));
                assert!((r(&p, i) - radius).abs() < 1.5, "{at} ms, {i}: r {} y no {radius}", r(&p, i));
            }
        }
        // Los iconos, después.
        assert_eq!(b.pose_at(now + ms(190)).icons, 0.0);
        assert_eq!(b.pose_at(now + ms(1200)), BubblePose::rest(true));
        assert!(!b.is_animating(now + ms(1200)));
    }

    #[test]
    fn gathering_fuses_first_and_ends_hidden() {
        let now = Instant::now();
        let mut b = Bubbles::settled(true);
        b.set_split(false, now, false);
        let p = b.pose_at(now + ms(40));
        assert!(p.fuse > 0.99 && p.bar > 0.6 && p.visible(), "{p:?}");
        let p = b.pose_at(now + ms(800));
        assert_eq!(p, BubblePose::rest(false));
        assert!(!p.visible());
    }

    #[test]
    fn turning_back_midway_keeps_position_and_speed() {
        let now = Instant::now();
        let mut s = Spring::settled(0.0);
        s.retarget(1.0, now, BAR_SPLIT);
        let turn = now + ms(90);
        let (x, v) = s.state_at(turn);
        s.retarget(0.0, turn, CARD);
        let (x2, v2) = s.state_at(turn);
        assert!((x - x2).abs() < 1e-9 && (v - v2).abs() < 1e-6 && v > 1.0);
        // Aún sigue hacia delante un instante antes de volver.
        assert!(s.value_at(turn + ms(8)) > x);
        assert_eq!(s.value_at(turn + ms(2000)), 0.0);
    }

    #[test]
    fn reduced_motion_only_fades_the_icons() {
        let now = Instant::now();
        let mut b = Bubbles::default();
        b.set_split(true, now, true);
        let p = b.pose_at(now);
        assert_eq!((p.bar, p.x, p.size, p.icons), (1.0, [1.0; 4], [1.0; 4], 0.0));
        assert_eq!(b.pose_at(now + ms(100)).icons, 1.0);
    }
}

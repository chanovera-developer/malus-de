//! El dibujo de una huella que se va llenando de color mientras se registra un dedo: primero el
//! centro y después los bordes, como en macOS.

use gtk4::prelude::*;
use gtk4::DrawingArea;
use malus_de_ui::paint;
use malus_de_ui::tokens::Rgba;
use malus_de_ui::tween::Tween;
use std::cell::Cell;
use std::rc::Rc;

const WIDTH: f64 = 142.0;
const HEIGHT: f64 = 236.0;
/// Lo que separa una cresta de la siguiente.
const PITCH: f64 = 5.6;
const LINE: f64 = 1.7;
/// El hueco entre dos trozos de la misma cresta.
const GAP: f64 = 4.2;
/// La curva alrededor de la que se enrollan las crestas: del centro del arco al del remolino.
const SPINE: [(f64, f64); 4] = [(67.0, 79.0), (72.0, 116.0), (62.0, 130.0), (41.0, 147.0)];
/// Lo que se captura primero: centro y radios.
const CORE: (f64, f64, f64, f64) = (72.0, 117.0, 51.0, 83.0);
const FILL_SECS: f64 = 0.7;

/// Un trozo de cresta.
struct Stroke {
    points: Vec<(f64, f64)>,
    core: bool,
    /// Cuándo se colorea: los del centro antes, con algo de desorden.
    order: f64,
}

/// Un número de 0 a 1 que siempre es el mismo para la misma semilla.
fn chance(seed: u32) -> f64 {
    let mut n = seed.wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995;
    n = (n ^ (n >> 15)).wrapping_mul(0x85EB_CA6B);
    n = (n ^ (n >> 13)).wrapping_mul(0xC2B2_AE35);
    f64::from((n ^ (n >> 16)) & 0xffff) / 65535.0
}

fn spine() -> Vec<(f64, f64)> {
    let [a, b, c, d] = SPINE;
    (0..=60)
        .map(|i| {
            let t = f64::from(i) / 60.0;
            let u = 1.0 - t;
            let mix = |a: f64, b: f64, c: f64, d: f64| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d;
            (mix(a.0, b.0, c.0, d.0), mix(a.1, b.1, c.1, d.1))
        })
        .collect()
}

/// La línea a distancia `r` del eje, dando toda la vuelta.
fn ring(spine: &[(f64, f64)], r: f64) -> Vec<(f64, f64)> {
    let last = spine.len() - 1;
    let normal = |i: usize| {
        let (a, b) = (spine[i.saturating_sub(1)], spine[(i + 1).min(last)]);
        let angle = (b.1 - a.1).atan2(b.0 - a.0) - std::f64::consts::FRAC_PI_2;
        (spine[i], angle)
    };
    let at = |(center, angle): ((f64, f64), f64)| (center.0 + r * angle.cos(), center.1 + r * angle.sin());
    let cap = |i: usize, turn: f64| {
        let (center, from) = normal(i);
        let steps = (r * std::f64::consts::PI / 1.5).ceil().max(2.0);
        (1..steps as usize).map(move |k| at((center, from + turn + std::f64::consts::PI * k as f64 / steps))).collect::<Vec<_>>()
    };
    let opposite = |i: usize| {
        let (center, angle) = normal(i);
        at((center, angle + std::f64::consts::PI))
    };
    let mut points: Vec<_> = (0..=last).map(|i| at(normal(i))).collect();
    points.extend(cap(last, 0.0));
    points.extend((0..=last).rev().map(opposite));
    points.extend(cap(0, std::f64::consts::PI));
    points
}

fn inside(p: (f64, f64)) -> bool {
    let (x, y) = ((p.0 / WIDTH - 0.5) * 2.0, (p.1 / HEIGHT - 0.5) * 2.0);
    x.abs().powf(2.6) + y.abs().powf(2.6) <= 0.97
}

/// Las crestas, partidas en trozos y en el orden en que se colorean.
fn strokes() -> Vec<Stroke> {
    let spine = spine();
    let distance = |p: (f64, f64)| spine.iter().map(|s| (s.0 - p.0).hypot(s.1 - p.1)).fold(f64::MAX, f64::min);
    let mut strokes = Vec::new();
    let mut seed = 7;
    let mut keep = |points: Vec<(f64, f64)>, length: f64, seed: u32| {
        if length < 4.0 {
            return;
        }
        let middle = points[points.len() / 2];
        let away = ((middle.0 - CORE.0) / CORE.2).hypot((middle.1 - CORE.1) / CORE.3);
        let core = away < 1.0;
        let order = if core { away * 0.55 + chance(seed + 1) * 0.45 } else { 2.0 + away * 0.4 + chance(seed + 1) };
        strokes.push(Stroke { points, core, order });
    };
    for k in 0..32 {
        let r = f64::from(k) * PITCH;
        let mut line = if k == 0 { spine.clone() } else { ring(&spine, r) };
        if k > 0 {
            // Cada vuelta empieza en un sitio, o los huecos de todas quedarían en fila.
            let start = (chance(seed + 2) * line.len() as f64) as usize % line.len();
            line.rotate_left(start);
        }
        let mut piece: Vec<(f64, f64)> = Vec::new();
        // Cada vuelta termina donde empieza: se deja un hueco para que no se pisen.
        let (mut length, mut gap) = (0.0, if k == 0 { 0.0 } else { GAP });
        let mut limit = 26.0 + chance(seed) * 60.0;
        let mut before = line[0];
        for p in line {
            let step = (p.0 - before.0).hypot(p.1 - before.1);
            before = p;
            // Donde el eje se dobla, la línea se metería en la de al lado.
            if !inside(p) || distance(p) < r - 0.35 {
                keep(std::mem::take(&mut piece), length, seed);
                (length, gap) = (0.0, 0.0);
                continue;
            }
            if gap > 0.0 {
                gap -= step;
                continue;
            }
            length += if piece.is_empty() { 0.0 } else { step };
            piece.push(p);
            if length > limit {
                seed += 3;
                keep(std::mem::take(&mut piece), length, seed);
                let edge = ((p.0 - CORE.0) / CORE.2).hypot((p.1 - CORE.1) / CORE.3) > 1.0;
                (length, gap) = (0.0, GAP);
                limit = if edge { 14.0 + chance(seed) * 30.0 } else { 26.0 + chance(seed) * 60.0 };
            }
        }
        seed += 3;
        keep(piece, length, seed);
    }
    strokes.sort_by(|a, b| a.order.total_cmp(&b.order));
    strokes
}

/// El dibujo.
#[derive(Clone)]
pub struct FingerprintArt {
    pub area: DrawingArea,
    fill: Rc<Cell<Tween>>,
    /// Qué parte de las crestas es el centro.
    core: f64,
    ticking: Rc<Cell<bool>>,
}

impl FingerprintArt {
    pub fn new() -> Self {
        let strokes = strokes();
        let core = strokes.iter().filter(|stroke| stroke.core).count() as f64 / strokes.len() as f64;
        let area = DrawingArea::builder().content_width(WIDTH as i32).content_height(HEIGHT as i32).build();
        let fill = Rc::new(Cell::new(Tween::new(0.0, FILL_SECS)));
        let value = fill.clone();
        area.set_draw_func(move |area, cr, _, _| {
            let ink = paint::foreground(area);
            let light = ink.r + ink.g + ink.b > 1.5;
            let rest = ink.with_alpha(if light { 0.30 } else { 0.27 });
            let red = if light { Rgba { r: 1.0, g: 0.30, b: 0.40, a: 1.0 } } else { Rgba { r: 0.86, g: 0.16, b: 0.30, a: 1.0 } };
            draw(cr, &strokes, value.get().value(), rest, red);
        });
        Self { area, fill, core, ticking: Rc::default() }
    }

    /// Colorea hasta `share` (de 0 a 1), poco a poco.
    pub fn fill_to(&self, share: f64) {
        let mut tween = self.fill.get();
        tween.aim(share.clamp(0.0, 1.0));
        self.fill.set(tween);
        if tween.is_settled() || self.ticking.replace(true) {
            return;
        }
        let (fill, ticking, last) = (self.fill.clone(), self.ticking.clone(), Cell::new(None));
        self.area.add_tick_callback(move |area, clock| {
            let now = clock.frame_time();
            let dt = last.replace(Some(now)).map_or(0.0, |before: i64| (now - before) as f64 / 1e6);
            let mut tween = fill.get();
            tween.step(dt);
            fill.set(tween);
            area.queue_draw();
            ticking.set(!tween.is_settled());
            if tween.is_settled() { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
        });
    }

    /// Si con esa parte ya está el centro y quedan los bordes.
    pub fn is_edges(&self, share: f64) -> bool {
        share >= self.core
    }
}

fn draw(cr: &gtk4::cairo::Context, strokes: &[Stroke], fill: f64, rest: Rgba, red: Rgba) {
    /// La parte del recorrido que tarda cada trozo en colorearse.
    const SOFT: f64 = 0.08;
    cr.set_line_width(LINE);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    for (i, stroke) in strokes.iter().enumerate() {
        let from = i as f64 / strokes.len() as f64 * (1.0 - SOFT);
        let done = ((fill - from) / SOFT).clamp(0.0, 1.0);
        let mix = |a: f64, b: f64| a + (b - a) * done;
        cr.set_source_rgba(mix(rest.r, red.r), mix(rest.g, red.g), mix(rest.b, red.b), mix(rest.a, red.a));
        for (x, y) in &stroke.points {
            cr.line_to(*x, *y);
        }
        let _ = cr.stroke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_centre_goes_before_the_edges_and_nothing_sticks_out() {
        let strokes = strokes();
        let first_edge = strokes.iter().position(|stroke| !stroke.core).unwrap();
        assert!(strokes[first_edge..].iter().all(|stroke| !stroke.core));
        let share = first_edge as f64 / strokes.len() as f64;
        assert!((0.3..0.7).contains(&share), "{share}");
        for (x, y) in strokes.iter().flat_map(|stroke| &stroke.points) {
            assert!((0.0..=WIDTH).contains(x) && (0.0..=HEIGHT).contains(y));
        }
    }
}

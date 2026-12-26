//! Geometría de página: puntos, con el origen arriba a la izquierda y la «y» hacia abajo.

use serde::{Deserialize, Serialize};

pub type Point = (f64, f64);

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// Rectángulo entre dos esquinas cualesquiera.
    pub fn between(a: Point, b: Point) -> Self {
        Self::new(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn center(&self) -> Point {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    pub fn contains(&self, p: Point) -> bool {
        p.0 >= self.x && p.0 <= self.right() && p.1 >= self.y && p.1 <= self.bottom()
    }

    pub fn inflate(&self, d: f64) -> Self {
        Self::new(self.x - d, self.y - d, (self.w + 2.0 * d).max(0.0), (self.h + 2.0 * d).max(0.0))
    }

    pub fn union(&self, o: &Self) -> Self {
        Self::between(
            (self.x.min(o.x), self.y.min(o.y)),
            (self.right().max(o.right()), self.bottom().max(o.bottom())),
        )
    }

    pub fn intersect(&self, o: &Self) -> Option<Self> {
        let (x0, y0) = (self.x.max(o.x), self.y.max(o.y));
        let (x1, y1) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        (x1 > x0 && y1 > y0).then(|| Self::new(x0, y0, x1 - x0, y1 - y0))
    }

    pub fn translated(&self, dx: f64, dy: f64) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w, self.h)
    }

    /// El menor rectángulo que contiene los puntos.
    pub fn bounding(points: impl IntoIterator<Item = Point>) -> Option<Self> {
        let mut it = points.into_iter();
        let (x, y) = it.next()?;
        let (mut x0, mut y0, mut x1, mut y1) = (x, y, x, y);
        for (x, y) in it {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        Some(Self::new(x0, y0, x1 - x0, y1 - y0))
    }
}

/// Distancia de un punto al segmento `a`–`b`.
pub fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
}

/// Paso de una página sin girar (`w` × `h`) a la misma girada `turns` cuartos a la derecha.
pub fn rotate_point(p: Point, w: f64, h: f64, turns: u8) -> Point {
    match turns % 4 {
        1 => (h - p.1, p.0),
        2 => (w - p.0, h - p.1),
        3 => (p.1, w - p.0),
        _ => p,
    }
}

/// El inverso de [`rotate_point`]: `w` × `h` son siempre los de la página sin girar.
pub fn unrotate_point(p: Point, w: f64, h: f64, turns: u8) -> Point {
    match turns % 4 {
        1 => (p.1, h - p.0),
        2 => (w - p.0, h - p.1),
        3 => (w - p.1, p.0),
        _ => p,
    }
}

pub fn rotate_rect(r: Rect, w: f64, h: f64, turns: u8) -> Rect {
    Rect::between(rotate_point((r.x, r.y), w, h, turns), rotate_point((r.right(), r.bottom()), w, h, turns))
}

pub fn unrotate_rect(r: Rect, w: f64, h: f64, turns: u8) -> Rect {
    Rect::between(unrotate_point((r.x, r.y), w, h, turns), unrotate_point((r.right(), r.bottom()), w, h, turns))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_round_trips() {
        for turns in 0..4 {
            let p = rotate_point((10.0, 20.0), 100.0, 200.0, turns);
            assert_eq!(unrotate_point(p, 100.0, 200.0, turns), (10.0, 20.0));
        }
        // Un cuarto a la derecha: la esquina de arriba a la izquierda pasa arriba a la derecha.
        assert_eq!(rotate_point((0.0, 0.0), 100.0, 200.0, 1), (200.0, 0.0));
    }
}

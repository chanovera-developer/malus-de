//! Trazos, formas, cuadros de texto y firmas de un bloque de dibujo (`files/<id>.ink`, ADR 0029).
//! Sin GTK: se guarda en JSON y se prueba sin pantalla.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Brush {
    #[default]
    Pen,
    Monoline,
    Marker,
    Pencil,
    Crayon,
    Fountain,
    Calligraphy,
    Watercolor,
}

impl Brush {
    pub const ALL: [Self; 8] = [
        Self::Pen,
        Self::Monoline,
        Self::Marker,
        Self::Pencil,
        Self::Crayon,
        Self::Fountain,
        Self::Calligraphy,
        Self::Watercolor,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Pen => "notes.draw_pen",
            Self::Monoline => "notes.draw_monoline",
            Self::Marker => "notes.draw_marker",
            Self::Pencil => "notes.draw_pencil",
            Self::Crayon => "notes.draw_crayon",
            Self::Fountain => "notes.draw_fountain",
            Self::Calligraphy => "notes.draw_calligraphy",
            Self::Watercolor => "notes.draw_watercolor",
        }
    }

    pub fn base_alpha(self) -> f64 {
        match self {
            Self::Marker => 0.42,
            Self::Pencil => 0.72,
            Self::Crayon => 0.80,
            Self::Watercolor => 0.34,
            _ => 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
    /// Presión o velocidad normalizada en `[0.15, 1.5]`.
    #[serde(default = "default_pressure")]
    pub p: f64,
}

fn default_pressure() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stroke {
    pub brush: Brush,
    pub color: [u8; 4],
    pub width: f64,
    /// Ángulo en grados para el cálamo (0..180).
    pub angle: f64,
    /// Semilla fija de textura para lápiz/crayón/acuarela.
    pub seed: u32,
    pub points: Vec<Point>,
}

impl Default for Stroke {
    fn default() -> Self {
        Self { brush: Brush::Pen, color: [29, 29, 31, 255], width: 3.0, angle: 35.0, seed: 1, points: Vec::new() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShapeKind {
    Line,
    Arrow,
    #[default]
    Rect,
    RoundedRect,
    Oval,
    SpeechBubble,
    Star,
    Polygon,
}

impl ShapeKind {
    pub const ALL: [Self; 8] = [
        Self::Line,
        Self::Arrow,
        Self::Rect,
        Self::RoundedRect,
        Self::Oval,
        Self::SpeechBubble,
        Self::Star,
        Self::Polygon,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Line => "notes.shape_line",
            Self::Arrow => "notes.shape_arrow",
            Self::Rect => "notes.shape_rect",
            Self::RoundedRect => "notes.shape_rounded",
            Self::Oval => "notes.shape_oval",
            Self::SpeechBubble => "notes.shape_bubble",
            Self::Star => "notes.shape_star",
            Self::Polygon => "notes.shape_polygon",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shape {
    pub id: String,
    pub kind: ShapeKind,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub stroke: Option<[u8; 4]>,
    pub fill: Option<[u8; 4]>,
    pub line_width: f64,
    pub opacity: f64,
    /// Parámetro propio de la forma (radio de esquinas, curvatura de flecha, puntas de estrella, lados de polígono).
    pub param: f64,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            id: crate::new_id(),
            kind: ShapeKind::RoundedRect,
            x: 120.0,
            y: 60.0,
            w: 160.0,
            h: 110.0,
            stroke: Some([240, 174, 39, 255]),
            fill: Some([240, 174, 39, 46]),
            line_width: 2.5,
            opacity: 1.0,
            param: 0.22,
        }
    }
}

impl Shape {
    pub fn contains(&self, px: f64, py: f64, margin: f64) -> bool {
        let (x0, x1) = (self.x.min(self.x + self.w) - margin, self.x.max(self.x + self.w) + margin);
        let (y0, y1) = (self.y.min(self.y + self.h) - margin, self.y.max(self.y + self.h) + margin);
        if matches!(self.kind, ShapeKind::Line | ShapeKind::Arrow) {
            return dist_to_segment(px, py, self.x, self.y, self.x + self.w, self.y + self.h) <= margin.max(self.line_width + 6.0);
        }
        px >= x0 && px <= x1 && py >= y0 && py <= y1
    }

    /// Tiradores de la forma (8 azules alrededor + 1 verde especial cuando aplica).
    pub fn handles(&self) -> Vec<(f64, f64, bool)> {
        if matches!(self.kind, ShapeKind::Line | ShapeKind::Arrow) {
            let mx = self.x + self.w * 0.5;
            let my = self.y + self.h * 0.5 + self.param * 60.0;
            return vec![(self.x, self.y, false), (self.x + self.w, self.y + self.h, false), (mx, my, true)];
        }
        let (x, y, w, h) = (self.x, self.y, self.w, self.h);
        let mut out = vec![
            (x, y, false),
            (x + w * 0.5, y, false),
            (x + w, y, false),
            (x + w, y + h * 0.5, false),
            (x + w, y + h, false),
            (x + w * 0.5, y + h, false),
            (x, y + h, false),
            (x, y + h * 0.5, false),
        ];
        if matches!(self.kind, ShapeKind::RoundedRect | ShapeKind::Star | ShapeKind::Polygon | ShapeKind::SpeechBubble) {
            let gx = x + (w * self.param.clamp(0.08, 0.85));
            let gy = if self.kind == ShapeKind::SpeechBubble { y + h + 16.0 } else { y + 10.0 };
            out.push((gx, gy, true));
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextBox {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub text: String,
    pub color: [u8; 4],
    pub size: f64,
}

impl Default for TextBox {
    fn default() -> Self {
        Self { id: crate::new_id(), x: 80.0, y: 60.0, w: 200.0, text: String::new(), color: [29, 29, 31, 255], size: 16.0 }
    }
}

impl TextBox {
    pub fn contains(&self, px: f64, py: f64) -> bool {
        let lines = self.text.lines().count().max(1) as f64;
        let h = (lines * self.size * 1.45).max(32.0) + 12.0;
        px >= self.x - 6.0 && px <= self.x + self.w + 6.0 && py >= self.y - 6.0 && py <= self.y + h + 6.0
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Canvas {
    pub strokes: Vec<Stroke>,
    pub shapes: Vec<Shape>,
    pub texts: Vec<TextBox>,
}

impl Canvas {
    pub fn is_empty(&self) -> bool {
        self.strokes.is_empty() && self.shapes.is_empty() && self.texts.is_empty()
    }

    /// Borrador por objeto: quita cualquier trazo o forma que toque `(px, py)`.
    pub fn erase_object(&mut self, px: f64, py: f64, radius: f64) -> bool {
        let before = (self.strokes.len(), self.shapes.len(), self.texts.len());
        self.strokes.retain(|s| !hit_stroke(s, px, py, radius + s.width * 0.5));
        self.shapes.retain(|s| !s.contains(px, py, radius));
        self.texts.retain(|t| !t.contains(px, py));
        (self.strokes.len(), self.shapes.len(), self.texts.len()) != before
    }

    /// Borrador por píxel: parte los trazos que atraviesen el círculo `(px, py, radius)`.
    pub fn erase_pixel(&mut self, px: f64, py: f64, radius: f64) -> bool {
        let mut changed = false;
        let mut next = Vec::with_capacity(self.strokes.len());
        for stroke in std::mem::take(&mut self.strokes) {
            let r = radius + stroke.width * 0.4;
            if !hit_stroke(&stroke, px, py, r) {
                next.push(stroke);
                continue;
            }
            changed = true;
            let mut part: Vec<Point> = Vec::new();
            for &pt in &stroke.points {
                if (pt.x - px).hypot(pt.y - py) > r {
                    part.push(pt);
                } else if part.len() >= 2 {
                    next.push(Stroke { points: std::mem::take(&mut part), ..stroke.clone() });
                } else {
                    part.clear();
                }
            }
            if part.len() >= 2 {
                next.push(Stroke { points: part, ..stroke });
            }
        }
        self.strokes = next;
        changed
    }

    /// Rectángulo que engloba todo el contenido, para miniaturas.
    pub fn bounds(&self) -> Option<(f64, f64, f64, f64)> {
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        let mut touch = |x: f64, y: f64| {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        };
        for s in &self.strokes {
            let pad = s.width;
            for p in &s.points {
                touch(p.x - pad, p.y - pad);
                touch(p.x + pad, p.y + pad);
            }
        }
        for sh in &self.shapes {
            touch(sh.x.min(sh.x + sh.w) - sh.line_width, sh.y.min(sh.y + sh.h) - sh.line_width);
            touch(sh.x.max(sh.x + sh.w) + sh.line_width, sh.y.max(sh.y + sh.h) + sh.line_width);
        }
        for t in &self.texts {
            touch(t.x, t.y);
            touch(t.x + t.w, t.y + t.size * 2.0);
        }
        min_x.is_finite().then_some((min_x, min_y, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0)))
    }
}

/// Firma reutilizable guardada por el usuario.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signature {
    pub id: String,
    pub label: String,
    pub strokes: Vec<Stroke>,
}

pub fn load(path: &Path) -> io::Result<Canvas> {
    let raw = std::fs::read(path)?;
    serde_json::from_slice(&raw).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn save(path: &Path, canvas: &Canvas) -> io::Result<()> {
    let bytes = serde_json::to_vec(canvas).map_err(io::Error::other)?;
    crate::store::write_file(path, &bytes)
}

pub fn load_signatures(dir: &Path) -> Vec<Signature> {
    std::fs::read(dir.join("signatures.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_signatures(dir: &Path, list: &[Signature]) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(list).map_err(io::Error::other)?;
    crate::store::write_file(&dir.join("signatures.json"), &bytes)
}

pub fn hit_stroke(stroke: &Stroke, px: f64, py: f64, radius: f64) -> bool {
    match stroke.points.as_slice() {
        [] => false,
        [p] => (p.x - px).hypot(p.y - py) <= radius,
        pts => pts.windows(2).any(|w| dist_to_segment(px, py, w[0].x, w[0].y, w[1].x, w[1].y) <= radius),
    }
}

pub fn dist_to_segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-9 {
        return (px - ax).hypot(py - ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0);
    (px - (ax + t * dx)).hypot(py - (ay + t * dy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_eraser_splits_stroke_cleanly() {
        let mut c = Canvas::default();
        c.strokes.push(Stroke {
            points: (0..=20).map(|i| Point { x: f64::from(i) * 10.0, y: 50.0, p: 1.0 }).collect(),
            ..Stroke::default()
        });
        assert!(c.erase_pixel(100.0, 50.0, 15.0));
        assert_eq!(c.strokes.len(), 2);
        assert!(c.strokes[0].points.last().unwrap().x < 90.0);
        assert!(c.strokes[1].points.first().unwrap().x > 110.0);
    }

    #[test]
    fn object_eraser_removes_whole_stroke_and_shape() {
        let mut c = Canvas::default();
        c.strokes.push(Stroke { points: vec![Point { x: 10.0, y: 10.0, p: 1.0 }, Point { x: 80.0, y: 10.0, p: 1.0 }], ..Stroke::default() });
        c.shapes.push(Shape { x: 100.0, y: 100.0, w: 60.0, h: 40.0, ..Shape::default() });
        assert!(c.erase_object(45.0, 12.0, 8.0));
        assert!(c.strokes.is_empty());
        assert_eq!(c.shapes.len(), 1);
        assert!(c.erase_object(120.0, 120.0, 4.0));
        assert!(c.is_empty());
    }

    #[test]
    fn canvas_roundtrips_json_on_disk() {
        let dir = std::env::temp_dir().join(format!("malus-ink-{}", crate::new_id()));
        let path = dir.join("test.ink");
        let mut c = Canvas::default();
        c.strokes.push(Stroke { brush: Brush::Calligraphy, angle: 42.0, points: vec![Point { x: 1.0, y: 2.0, p: 0.8 }], ..Stroke::default() });
        c.shapes.push(Shape { kind: ShapeKind::Star, param: 5.0, ..Shape::default() });
        c.texts.push(TextBox { text: "Hola".into(), ..TextBox::default() });
        save(&path, &c).unwrap();
        assert_eq!(load(&path).unwrap(), c);
        assert!(c.bounds().is_some());
        let _ = std::fs::remove_dir_all(dir);
    }
}

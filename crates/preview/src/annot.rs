//! Anotaciones: qué son, cómo se dibujan y dónde se tocan.
//!
//! Se dibujan siempre con Cairo y con esta misma función: en pantalla, al aplanar una imagen y
//! al escribir la apariencia dentro del PDF. Así se ven igual en todas partes.

use crate::geom::{segment_distance, Point, Rect};
use serde::{Deserialize, Serialize};

pub type Color = (f64, f64, f64, f64);

pub const YELLOW: Color = (1.0, 0.84, 0.30, 1.0);
/// Resaltadores de la barra: amarillo, verde, azul, rosa y morado.
pub const HIGHLIGHTS: [(&str, Color); 5] = [
    ("yellow", YELLOW),
    ("green", (0.47, 0.83, 0.38, 1.0)),
    ("blue", (0.40, 0.66, 0.93, 1.0)),
    ("pink", (0.94, 0.25, 0.48, 1.0)),
    ("purple", (0.72, 0.43, 0.84, 1.0)),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Highlight,
    Underline,
    Strike,
    Rectangle,
    RoundedRectangle,
    Oval,
    Line,
    Arrow,
    Polygon,
    Star,
    Text,
    Bubble,
    Mask,
    Loupe,
    Note,
    Signature,
    /// Trazo a mano alzada de grosor constante.
    Sketch,
    /// Trazo cuyo grosor sigue la velocidad o la presión.
    Draw,
    /// Zona ocultada: al guardar, lo de debajo se borra de verdad.
    Redact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Dash {
    #[default]
    Solid,
    Dashed,
    /// Trazo irregular, como de lápiz.
    Rough,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Font {
    pub family: String,
    pub size: f64,
    pub color: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub align: Align,
}

impl Default for Font {
    fn default() -> Self {
        Self { family: "Inter".into(), size: 14.0, color: (0.0, 0.0, 0.0, 1.0), bold: false, italic: false, underline: false, align: Align::Left }
    }
}

/// Aspecto con el que nace una anotación nueva (el de la barra de marcado).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub stroke: Option<Color>,
    pub fill: Option<Color>,
    pub width: f64,
    pub dash: Dash,
    pub shadow: bool,
    pub font: Font,
}

impl Default for Style {
    fn default() -> Self {
        Self { stroke: Some((0.90, 0.18, 0.16, 1.0)), fill: None, width: 3.0, dash: Dash::Solid, shadow: false, font: Font::default() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Annot {
    #[serde(skip)]
    pub id: u64,
    pub kind: Kind,
    pub rect: Rect,
    pub style: Style,
    /// Línea y flecha: inicio, fin y punto por el que se curva. Globo: la punta.
    #[serde(default)]
    pub points: Vec<Point>,
    /// Dibujos y firmas: trazos con x, y (de 0 a 1 dentro de `rect`) y grosor relativo.
    #[serde(default)]
    pub strokes: Vec<Vec<(f64, f64, f64)>>,
    /// Resaltado, subrayado y tachado: un rectángulo por línea de texto.
    #[serde(default)]
    pub quads: Vec<Rect>,
    /// Texto del cuadro, de la nota o de la nota pegada a un resaltado.
    #[serde(default)]
    pub text: String,
    /// Lados del polígono o puntas de la estrella.
    #[serde(default = "default_sides")]
    pub sides: u32,
    /// Estrella: radio interior. Lupa: aumento.
    #[serde(default = "default_amount")]
    pub amount: f64,
    #[serde(default)]
    pub author: String,
    /// Segundos desde 1970.
    #[serde(default)]
    pub modified: i64,
}

fn default_sides() -> u32 {
    5
}

fn default_amount() -> f64 {
    0.45
}

pub fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub const NOTE_SIZE: f64 = 22.0;

impl Annot {
    pub fn new(kind: Kind, rect: Rect, style: &Style) -> Self {
        let mut a = Self {
            id: next_id(),
            kind,
            rect,
            style: style.clone(),
            points: Vec::new(),
            strokes: Vec::new(),
            quads: Vec::new(),
            text: String::new(),
            sides: if kind == Kind::Polygon { 6 } else { 5 },
            amount: if kind == Kind::Loupe { 2.0 } else { 0.45 },
            author: String::new(),
            modified: now(),
        };
        match kind {
            Kind::Line | Kind::Arrow => a.points = vec![(rect.x, rect.bottom()), (rect.right(), rect.y)],
            Kind::Bubble => a.points = vec![(rect.x + rect.w * 0.2, rect.bottom() + rect.h * 0.35)],
            Kind::Note => a.rect = Rect::new(rect.x, rect.y, NOTE_SIZE, NOTE_SIZE),
            _ => {}
        }
        a
    }

    pub fn markup(kind: Kind, quads: Vec<Rect>, color: Color) -> Self {
        let rect = quads.iter().skip(1).fold(quads.first().copied().unwrap_or_default(), |a, b| a.union(b));
        let mut a = Self::new(kind, rect, &Style { stroke: Some(color), fill: None, width: 1.0, ..Style::default() });
        a.quads = quads;
        a
    }

    /// Trazos en coordenadas de página: calcula su marco y los guarda relativos a él.
    pub fn from_strokes(kind: Kind, strokes: &[Vec<(f64, f64, f64)>], style: &Style) -> Option<Self> {
        let mut r = Rect::bounding(strokes.iter().flatten().map(|p| (p.0, p.1)))?;
        r.w = r.w.max(1.0);
        r.h = r.h.max(1.0);
        let mut a = Self::new(kind, r, style);
        a.strokes = strokes.iter().map(|s| s.iter().map(|p| ((p.0 - r.x) / r.w, (p.1 - r.y) / r.h, p.2)).collect()).collect();
        Some(a)
    }

    pub fn is_text_markup(&self) -> bool {
        matches!(self.kind, Kind::Highlight | Kind::Underline | Kind::Strike)
    }

    pub fn is_line(&self) -> bool {
        matches!(self.kind, Kind::Line | Kind::Arrow)
    }

    pub fn has_text(&self) -> bool {
        matches!(self.kind, Kind::Text | Kind::Bubble | Kind::Rectangle | Kind::RoundedRectangle | Kind::Oval | Kind::Polygon | Kind::Star)
    }

    pub fn is_resizable(&self) -> bool {
        !self.is_text_markup() && self.kind != Kind::Note
    }

    pub fn translate(&mut self, dx: f64, dy: f64) {
        self.rect = self.rect.translated(dx, dy);
        for p in &mut self.points {
            *p = (p.0 + dx, p.1 + dy);
        }
        for q in &mut self.quads {
            *q = q.translated(dx, dy);
        }
    }

    /// Pasa todas las coordenadas por `f` (girar la página, recortarla…). Debe llevar
    /// rectángulos a rectángulos.
    pub fn map(&mut self, f: impl Fn(Point) -> Point) {
        let rect = |r: Rect| Rect::between(f((r.x, r.y)), f((r.right(), r.bottom())));
        let old = self.rect;
        self.rect = rect(self.rect);
        let new = self.rect;
        for p in self.strokes.iter_mut().flatten() {
            let q = f((old.x + p.0 * old.w, old.y + p.1 * old.h));
            *p = ((q.0 - new.x) / new.w.max(1e-6), (q.1 - new.y) / new.h.max(1e-6), p.2);
        }
        self.points.iter_mut().for_each(|p| *p = f(*p));
        self.quads.iter_mut().for_each(|q| *q = rect(*q));
        if self.kind == Kind::Note {
            let c = self.rect.center();
            self.rect = Rect::new(c.0 - NOTE_SIZE / 2.0, c.1 - NOTE_SIZE / 2.0, NOTE_SIZE, NOTE_SIZE);
        }
    }

    /// Marco de una línea, a partir de sus puntos.
    pub fn sync_line_rect(&mut self) {
        if self.is_line() {
            if let Some(r) = Rect::bounding(self.points.iter().copied()) {
                self.rect = r;
            }
        }
    }

    /// Punto de control de la curva de una línea (cuadrática que pasa por el tercer punto).
    fn line_control(&self) -> Option<(Point, Point, Point)> {
        let (a, b) = (*self.points.first()?, *self.points.get(1)?);
        let m = self.points.get(2).copied().unwrap_or(((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0));
        Some((a, (2.0 * m.0 - (a.0 + b.0) / 2.0, 2.0 * m.1 - (a.1 + b.1) / 2.0), b))
    }

    /// Lo que ocupa dibujada, con grosores y sombras.
    pub fn bounds(&self) -> Rect {
        let mut r = self.rect;
        for p in &self.points {
            r = r.union(&Rect::new(p.0, p.1, 0.0, 0.0));
        }
        let w = self.style.width;
        let pad = match self.kind {
            Kind::Arrow => w * 5.0 + 4.0,
            Kind::Draw | Kind::Signature => w * 2.0 + 2.0,
            Kind::Highlight | Kind::Redact => 0.5,
            Kind::Text => 1.0,
            _ => w + 2.0,
        };
        r.inflate(pad + if self.style.shadow { w * 2.0 + 8.0 } else { 0.0 })
    }

    pub fn hit(&self, p: Point, tol: f64) -> bool {
        let reach = tol + self.style.width / 2.0;
        match self.kind {
            _ if self.is_text_markup() => self.quads.iter().any(|q| q.inflate(tol * 0.5).contains(p)),
            Kind::Line | Kind::Arrow => self.line_points(24).windows(2).any(|s| segment_distance(p, s[0], s[1]) <= reach),
            Kind::Sketch | Kind::Draw => self.strokes.iter().any(|s| {
                let at = |q: &(f64, f64, f64)| (self.rect.x + q.0 * self.rect.w, self.rect.y + q.1 * self.rect.h);
                s.len() == 1 && segment_distance(p, at(&s[0]), at(&s[0])) <= reach
                    || s.windows(2).any(|w| segment_distance(p, at(&w[0]), at(&w[1])) <= reach)
            }),
            Kind::Rectangle | Kind::RoundedRectangle | Kind::Oval | Kind::Polygon | Kind::Star if self.style.fill.is_none() && self.text.is_empty() => {
                // Sin relleno solo se toca el borde: lo de dentro sigue siendo de la página.
                let path = self.outline_points();
                (0..path.len()).any(|i| segment_distance(p, path[i], path[(i + 1) % path.len()]) <= reach.max(4.0))
            }
            _ => self.rect.inflate(tol).contains(p),
        }
    }

    fn line_points(&self, n: usize) -> Vec<Point> {
        let Some((a, c, b)) = self.line_control() else { return Vec::new() };
        (0..=n)
            .map(|i| {
                let t = i as f64 / n as f64;
                let u = 1.0 - t;
                (u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0, u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1)
            })
            .collect()
    }

    /// Contorno como polilínea cerrada (para tocarlo y para los polígonos).
    fn outline_points(&self) -> Vec<Point> {
        let r = self.rect;
        let (cx, cy) = r.center();
        let ring = |n: usize, f: &dyn Fn(usize) -> f64| -> Vec<Point> {
            (0..n)
                .map(|i| {
                    let t = std::f64::consts::TAU * i as f64 / n as f64 - std::f64::consts::FRAC_PI_2;
                    (cx + t.cos() * r.w / 2.0 * f(i), cy + t.sin() * r.h / 2.0 * f(i))
                })
                .collect()
        };
        match self.kind {
            Kind::Oval => ring(40, &|_| 1.0),
            Kind::Polygon => ring(self.sides.clamp(3, 24) as usize, &|_| 1.0),
            Kind::Star => ring(self.sides.clamp(3, 24) as usize * 2, &|i| if i % 2 == 0 { 1.0 } else { self.amount.clamp(0.05, 0.98) }),
            _ => vec![(r.x, r.y), (r.right(), r.y), (r.right(), r.bottom()), (r.x, r.bottom())],
        }
    }

    // ---- Dibujo ----

    fn shape_path(&self, cr: &cairo::Context) {
        let r = self.rect;
        cr.new_path();
        match self.kind {
            Kind::Oval => {
                let _ = cr.save();
                cr.translate(r.center().0, r.center().1);
                cr.scale((r.w / 2.0).max(0.1), (r.h / 2.0).max(0.1));
                cr.arc(0.0, 0.0, 1.0, 0.0, std::f64::consts::TAU);
                let _ = cr.restore();
                cr.close_path();
            }
            Kind::RoundedRectangle => rounded(cr, r, (r.w.min(r.h) * 0.22).min(24.0)),
            Kind::Bubble => bubble(cr, r, self.points.first().copied().unwrap_or(r.center())),
            Kind::Polygon | Kind::Star => {
                for (i, p) in self.outline_points().into_iter().enumerate() {
                    if i == 0 { cr.move_to(p.0, p.1) } else { cr.line_to(p.0, p.1) }
                }
                cr.close_path();
            }
            _ => cr.rectangle(r.x, r.y, r.w, r.h),
        }
    }

    fn apply_dash(&self, cr: &cairo::Context) {
        let w = self.style.width.max(0.5);
        match self.style.dash {
            Dash::Dashed => cr.set_dash(&[w * 3.0 + 1.0, w * 2.5 + 1.0], 0.0),
            _ => cr.set_dash(&[], 0.0),
        }
        cr.set_line_width(w);
        cr.set_line_join(cairo::LineJoin::Round);
        cr.set_line_cap(cairo::LineCap::Round);
    }

    /// Dibuja en coordenadas de página. `page` es su tamaño (para la máscara) y `backdrop` pinta
    /// la propia página, que la lupa amplía.
    pub fn draw(&self, cr: &cairo::Context, page: (f64, f64), backdrop: Option<&dyn Fn(&cairo::Context)>) {
        let _ = cr.save();
        if self.style.shadow && !self.is_text_markup() {
            self.draw_shadow(cr, page);
        }
        self.draw_body(cr, page, backdrop);
        let _ = cr.restore();
    }

    fn draw_shadow(&self, cr: &cairo::Context, page: (f64, f64)) {
        let mut ghost = self.clone();
        ghost.style.shadow = false;
        let black = |c: Option<Color>, a: f64| c.map(|_| (0.0, 0.0, 0.0, a));
        for (i, d) in [1.0, 2.0, 3.0, 4.0].into_iter().enumerate() {
            let a = 0.11 - i as f64 * 0.02;
            ghost.style.stroke = black(self.style.stroke, a);
            ghost.style.fill = black(self.style.fill, a);
            ghost.style.font.color = (0.0, 0.0, 0.0, a);
            ghost.style.width = self.style.width + d;
            let _ = cr.save();
            cr.translate(0.0, 2.0);
            ghost.draw_body(cr, page, None);
            let _ = cr.restore();
        }
    }

    fn draw_body(&self, cr: &cairo::Context, page: (f64, f64), backdrop: Option<&dyn Fn(&cairo::Context)>) {
        let set = |c: Color| cr.set_source_rgba(c.0, c.1, c.2, c.3);
        let r = self.rect;
        let s = &self.style;
        match self.kind {
            Kind::Highlight => {
                let c = s.stroke.unwrap_or(YELLOW);
                cr.set_operator(cairo::Operator::Multiply);
                cr.set_source_rgba(c.0, c.1, c.2, c.3 * 0.9);
                for q in &self.quads {
                    cr.rectangle(q.x, q.y, q.w, q.h);
                    let _ = cr.fill();
                }
            }
            Kind::Underline | Kind::Strike => {
                set(s.stroke.unwrap_or((0.9, 0.1, 0.1, 1.0)));
                for q in &self.quads {
                    let t = (q.h * 0.065).max(0.7);
                    let y = if self.kind == Kind::Underline { q.bottom() - q.h * 0.10 } else { q.y + q.h * 0.54 };
                    cr.rectangle(q.x, y - t / 2.0, q.w, t);
                    let _ = cr.fill();
                }
            }
            Kind::Line | Kind::Arrow => self.draw_line(cr),
            Kind::Sketch | Kind::Draw | Kind::Signature => self.draw_strokes(cr),
            Kind::Mask => {
                cr.set_fill_rule(cairo::FillRule::EvenOdd);
                cr.rectangle(0.0, 0.0, page.0, page.1);
                cr.rectangle(r.x, r.y, r.w, r.h);
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.42);
                let _ = cr.fill();
            }
            Kind::Redact => {
                cr.rectangle(r.x, r.y, r.w, r.h);
                cr.set_source_rgb(0.0, 0.0, 0.0);
                let _ = cr.fill();
            }
            Kind::Loupe => self.draw_loupe(cr, backdrop),
            Kind::Note => draw_note(cr, r, s.fill.unwrap_or(YELLOW)),
            _ => {
                if let Some(f) = s.fill {
                    self.shape_path(cr);
                    set(f);
                    let _ = cr.fill();
                }
                if let Some(c) = s.stroke.filter(|_| s.width > 0.0 && self.kind != Kind::Text) {
                    self.apply_dash(cr);
                    set(c);
                    if s.dash == Dash::Rough {
                        self.rough_outline(cr);
                    } else {
                        self.shape_path(cr);
                        let _ = cr.stroke();
                    }
                }
                self.draw_text(cr);
            }
        }
    }

    /// Dos pasadas con un temblor fijo (sale igual en cada redibujado).
    fn rough_outline(&self, cr: &cairo::Context) {
        let path = self.outline_points();
        let wobble = |k: f64| ((k * 12.9898).sin() * 43758.547).fract() - 0.5;
        let amp = 1.2 + self.style.width * 0.35;
        for pass in 0..2 {
            for (i, a) in path.iter().enumerate() {
                let b = path[(i + 1) % path.len()];
                let n = 6;
                for k in 0..=n {
                    let t = f64::from(k) / f64::from(n);
                    let seed = (i * 31 + pass * 977) as f64 + f64::from(k) * 1.7;
                    let p = (a.0 + (b.0 - a.0) * t + wobble(seed) * amp, a.1 + (b.1 - a.1) * t + wobble(seed + 0.5) * amp);
                    if k == 0 && i == 0 { cr.move_to(p.0, p.1) } else { cr.line_to(p.0, p.1) }
                }
            }
            cr.set_line_width(self.style.width * 0.75);
            let _ = cr.stroke();
        }
    }

    fn draw_line(&self, cr: &cairo::Context) {
        let Some((a, c, b)) = self.line_control() else { return };
        let col = self.style.stroke.unwrap_or((0.0, 0.0, 0.0, 1.0));
        let w = self.style.width.max(0.5);
        self.apply_dash(cr);
        cr.set_source_rgba(col.0, col.1, col.2, col.3);
        let quad = |cr: &cairo::Context, end: Point| {
            cr.move_to(a.0, a.1);
            cr.curve_to(
                a.0 + (c.0 - a.0) * 2.0 / 3.0,
                a.1 + (c.1 - a.1) * 2.0 / 3.0,
                end.0 + (c.0 - end.0) * 2.0 / 3.0,
                end.1 + (c.1 - end.1) * 2.0 / 3.0,
                end.0,
                end.1,
            );
        };
        if self.kind == Kind::Line {
            quad(cr, b);
            let _ = cr.stroke();
            return;
        }
        let (dx, dy) = (b.0 - c.0, b.1 - c.1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let (ux, uy) = (dx / len, dy / len);
        let head = (w * 3.6 + 4.0).min(len);
        let base = (b.0 - ux * head, b.1 - uy * head);
        quad(cr, (b.0 - ux * head * 0.8, b.1 - uy * head * 0.8));
        cr.set_line_cap(cairo::LineCap::Butt);
        let _ = cr.stroke();
        let half = head * 0.52;
        cr.move_to(b.0, b.1);
        cr.line_to(base.0 - uy * half, base.1 + ux * half);
        cr.line_to(base.0 + uy * half, base.1 - ux * half);
        cr.close_path();
        let _ = cr.fill();
    }

    fn draw_strokes(&self, cr: &cairo::Context) {
        let col = self.style.stroke.unwrap_or((0.0, 0.0, 0.0, 1.0));
        cr.set_source_rgba(col.0, col.1, col.2, col.3);
        self.apply_dash(cr);
        let r = self.rect;
        let at = |p: &(f64, f64, f64)| (r.x + p.0 * r.w, r.y + p.1 * r.h);
        // La firma escala su grosor con el tamaño.
        let base = if self.kind == Kind::Signature { (r.h * 0.035).max(0.6) } else { self.style.width };
        for s in &self.strokes {
            if let [p] = &s[..] {
                let c = at(p);
                cr.arc(c.0, c.1, base * p.2 / 2.0, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
                continue;
            }
            if self.kind == Kind::Sketch {
                smooth(cr, &s.iter().map(at).collect::<Vec<_>>());
                let _ = cr.stroke();
            } else {
                variable_stroke(cr, &s.iter().map(|p| (at(p), base * p.2)).collect::<Vec<_>>());
            }
        }
    }

    fn draw_loupe(&self, cr: &cairo::Context, backdrop: Option<&dyn Fn(&cairo::Context)>) {
        let r = self.rect;
        let c = r.center();
        let rad = r.w.min(r.h) / 2.0;
        cr.new_path();
        cr.arc(c.0, c.1, rad, 0.0, std::f64::consts::TAU);
        let _ = cr.save();
        cr.clip();
        match backdrop {
            Some(paint) => {
                cr.set_source_rgb(1.0, 1.0, 1.0);
                let _ = cr.paint();
                cr.translate(c.0, c.1);
                cr.scale(self.amount.max(1.0), self.amount.max(1.0));
                cr.translate(-c.0, -c.1);
                paint(cr);
            }
            None => {
                cr.set_source_rgba(0.5, 0.5, 0.5, 0.15);
                let _ = cr.paint();
            }
        }
        let _ = cr.restore();
        let col = self.style.stroke.unwrap_or((0.6, 0.6, 0.6, 1.0));
        cr.new_path();
        cr.arc(c.0, c.1, rad, 0.0, std::f64::consts::TAU);
        cr.set_line_width(self.style.width.max(1.0));
        cr.set_source_rgba(col.0, col.1, col.2, col.3);
        let _ = cr.stroke();
    }

    /// Hueco del texto dentro de la figura.
    pub fn text_rect(&self) -> Rect {
        let r = self.rect;
        match self.kind {
            Kind::Text => Rect::new(r.x + 3.0, r.y + 2.0, (r.w - 6.0).max(4.0), (r.h - 4.0).max(4.0)),
            Kind::Oval | Kind::Polygon | Kind::Star => Rect::new(r.x + r.w * 0.16, r.y + r.h * 0.16, r.w * 0.68, r.h * 0.68),
            _ => r.inflate(-(self.style.width + 4.0).min(r.w / 4.0)),
        }
    }

    pub fn layout(&self, ctx: &gtk4::pango::Context) -> gtk4::pango::Layout {
        use gtk4::pango;
        let f = &self.style.font;
        let layout = pango::Layout::new(ctx);
        let mut d = pango::FontDescription::new();
        d.set_family(&f.family);
        d.set_absolute_size(f.size * f64::from(pango::SCALE));
        d.set_weight(if f.bold { pango::Weight::Bold } else { pango::Weight::Normal });
        d.set_style(if f.italic { pango::Style::Italic } else { pango::Style::Normal });
        layout.set_font_description(Some(&d));
        layout.set_width((self.text_rect().w * f64::from(pango::SCALE)) as i32);
        layout.set_wrap(pango::WrapMode::WordChar);
        layout.set_justify(f.align == Align::Justify);
        layout.set_alignment(match f.align {
            Align::Center => pango::Alignment::Center,
            Align::Right => pango::Alignment::Right,
            _ => pango::Alignment::Left,
        });
        if f.underline {
            let l = pango::AttrList::new();
            l.insert(pango::AttrInt::new_underline(pango::Underline::Single));
            layout.set_attributes(Some(&l));
        }
        layout.set_text(&self.text);
        layout
    }

    fn draw_text(&self, cr: &cairo::Context) {
        if self.text.is_empty() || !self.has_text() {
            return;
        }
        let ctx = pangocairo::functions::create_context(cr);
        // Sin ajustar a píxeles: a cualquier zoom, las mismas líneas.
        ctx.set_round_glyph_positions(false);
        let layout = self.layout(&ctx);
        let r = self.text_rect();
        let h = f64::from(layout.pixel_size().1);
        // Arriba en los cuadros de texto; centrado en las figuras.
        let y = if self.kind == Kind::Text { r.y } else { r.y + ((r.h - h) / 2.0).max(0.0) };
        let c = self.style.font.color;
        cr.set_source_rgba(c.0, c.1, c.2, c.3);
        cr.move_to(r.x, y);
        pangocairo::functions::show_layout(cr, &layout);
    }

    /// Alto que pide el texto con el ancho actual, para que el cuadro crezca al escribir.
    pub fn text_height(&self) -> f64 {
        let Ok(s) = cairo::ImageSurface::create(cairo::Format::A8, 1, 1) else { return self.rect.h };
        let Ok(cr) = cairo::Context::new(&s) else { return self.rect.h };
        let ctx = pangocairo::functions::create_context(&cr);
        ctx.set_round_glyph_positions(false);
        f64::from(self.layout(&ctx).pixel_size().1) + 4.0
    }
}

fn rounded(cr: &cairo::Context, r: Rect, rad: f64) {
    malus_de_ui::shape::squircle(cr, r.x, r.y, r.w, r.h, rad);
}

fn bubble(cr: &cairo::Context, r: Rect, tip: Point) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let rad = (r.w.min(r.h) * 0.25).min(16.0);
    let c = r.center();
    // Lado por el que sale la punta y ancho de su base.
    let (dx, dy) = ((tip.0 - c.0) / r.w.max(1.0), (tip.1 - c.1) / r.h.max(1.0));
    let base = (r.w.min(r.h) * 0.16).clamp(4.0, 16.0);
    let inside = r.contains(tip);
    let side = if inside { 9 } else if dx.abs() > dy.abs() { if dx > 0.0 { 1 } else { 3 } } else if dy > 0.0 { 2 } else { 0 };
    let along = |lo: f64, hi: f64, v: f64| v.clamp((lo + rad + base).min((lo + hi) / 2.0), (hi - rad - base).max((lo + hi) / 2.0));
    let x = along(r.x, r.right(), c.0 + (tip.0 - c.0) * 0.6);
    let y = along(r.y, r.bottom(), c.1 + (tip.1 - c.1) * 0.6);
    cr.new_sub_path();
    cr.arc(r.x + rad, r.y + rad, rad, PI, PI + FRAC_PI_2);
    if side == 0 {
        cr.line_to(x - base, r.y);
        cr.line_to(tip.0, tip.1);
        cr.line_to(x + base, r.y);
    }
    cr.arc(r.right() - rad, r.y + rad, rad, -FRAC_PI_2, 0.0);
    if side == 1 {
        cr.line_to(r.right(), y - base);
        cr.line_to(tip.0, tip.1);
        cr.line_to(r.right(), y + base);
    }
    cr.arc(r.right() - rad, r.bottom() - rad, rad, 0.0, FRAC_PI_2);
    if side == 2 {
        cr.line_to(x + base, r.bottom());
        cr.line_to(tip.0, tip.1);
        cr.line_to(x - base, r.bottom());
    }
    cr.arc(r.x + rad, r.bottom() - rad, rad, FRAC_PI_2, PI);
    if side == 3 {
        cr.line_to(r.x, y + base);
        cr.line_to(tip.0, tip.1);
        cr.line_to(r.x, y - base);
    }
    cr.close_path();
}

fn draw_note(cr: &cairo::Context, r: Rect, c: Color) {
    rounded(cr, r, r.w * 0.26);
    cr.set_source_rgba(c.0, c.1, c.2, 1.0);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.18);
    cr.set_line_width(0.6);
    let _ = cr.stroke();
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.42);
    cr.set_line_width(1.2);
    cr.set_line_cap(cairo::LineCap::Round);
    for (i, w) in [0.56, 0.56, 0.34].into_iter().enumerate() {
        let y = r.y + r.h * (0.33 + 0.18 * i as f64);
        cr.move_to(r.x + r.w * 0.22, y);
        cr.line_to(r.x + r.w * (0.22 + w), y);
        let _ = cr.stroke();
    }
}

/// Curva suave por los puntos medios de una polilínea.
fn smooth(cr: &cairo::Context, p: &[Point]) {
    let Some(&first) = p.first() else { return };
    cr.move_to(first.0, first.1);
    for w in p.windows(2).skip(1) {
        let (a, b) = (w[0], w[1]);
        let m = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let (x, y) = cr.current_point().unwrap_or(a);
        cr.curve_to(x + (a.0 - x) * 2.0 / 3.0, y + (a.1 - y) * 2.0 / 3.0, m.0 + (a.0 - m.0) * 2.0 / 3.0, m.1 + (a.1 - m.1) * 2.0 / 3.0, m.0, m.1);
    }
    if let Some(l) = p.last() {
        cr.line_to(l.0, l.1);
    }
}

/// Trazo de grosor variable: un solo contorno relleno, sin juntas visibles.
fn variable_stroke(cr: &cairo::Context, p: &[(Point, f64)]) {
    let n = p.len();
    let normal = |i: usize| {
        let (a, b) = (p[i.saturating_sub(1)].0, p[(i + 1).min(n - 1)].0);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = (dx * dx + dy * dy).sqrt().max(1e-6);
        (-dy / l, dx / l)
    };
    let side = |i: usize, s: f64| {
        let (q, w) = p[i];
        let m = normal(i);
        (q.0 + m.0 * w / 2.0 * s, q.1 + m.1 * w / 2.0 * s)
    };
    cr.new_path();
    for i in 0..n {
        let q = side(i, 1.0);
        if i == 0 { cr.move_to(q.0, q.1) } else { cr.line_to(q.0, q.1) }
    }
    for i in (0..n).rev() {
        let q = side(i, -1.0);
        cr.line_to(q.0, q.1);
    }
    cr.close_path();
    let _ = cr.fill();
    for (q, w) in p {
        cr.arc(q.0, q.1, w / 2.0, 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_shapes_are_touched_on_the_border_only() {
        let mut a = Annot::new(Kind::Rectangle, Rect::new(10.0, 10.0, 100.0, 60.0), &Style::default());
        assert!(a.hit((10.0, 40.0), 2.0) && !a.hit((60.0, 40.0), 2.0));
        a.style.fill = Some(YELLOW);
        assert!(a.hit((60.0, 40.0), 2.0));
    }

    #[test]
    fn strokes_follow_page_rotation() {
        let mut a = Annot::from_strokes(Kind::Sketch, &[vec![(10.0, 10.0, 1.0), (30.0, 20.0, 1.0)]], &Style::default()).unwrap();
        a.map(|p| crate::geom::rotate_point(p, 100.0, 200.0, 1));
        assert_eq!(a.rect, Rect::new(180.0, 10.0, 10.0, 20.0));
        let p = a.strokes[0][0];
        assert_eq!((a.rect.x + p.0 * a.rect.w, a.rect.y + p.1 * a.rect.h), (190.0, 10.0));
    }

    #[test]
    fn json_round_trip() {
        let a = Annot::markup(Kind::Highlight, vec![Rect::new(1.0, 2.0, 3.0, 4.0)], YELLOW);
        let mut b: Annot = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        b.id = a.id;
        assert_eq!(a, b);
    }
}

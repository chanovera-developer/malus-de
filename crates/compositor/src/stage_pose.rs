//! Geometría del Organizador visual: dónde y con qué forma se ve cada ventana.
//!
//! Medido sobre una grabación de macOS a 2880×1800 (1440×900 puntos). Las miniaturas son la ventana al
//! 17 % girada sobre su borde exterior y vista en perspectiva, con el horizonte a media pantalla. Todo va
//! en puntos y relativo a la pantalla.

use smithay::utils::{Logical, Point, Size};

/// Del borde de la pantalla a las miniaturas.
pub const MARGIN: f64 = 16.0;
const THUMB_SCALE: f64 = 0.174;
/// Una ventana muy grande no se come la franja, y una muy pequeña se sigue reconociendo.
const THUMB_MAX: (f64, f64) = (220.0, 150.0);
const THUMB_MIN_HEIGHT: f64 = 56.0;
/// Entre una miniatura y la siguiente.
const GAP: f64 = 30.0;
/// Con la franja llena se juntan hasta aquí antes de encoger.
const TIGHT_GAP: f64 = 20.0;
/// Lo más que encogen para que quepan todas; más pequeñas no se reconocen.
const MIN_FIT: f64 = 0.5;

const TURN: f64 = 44.0 * std::f64::consts::PI / 180.0;
/// Del ojo a la pantalla.
const EYE: f64 = 1000.0;
/// De lado se mueve antes que crece.
const LEAD: f64 = 2.45;
/// Lo que crece la miniatura bajo el puntero.
const HOVER_GROWTH: f64 = 0.07;
/// Lo que asoma cada ventana de una pila detrás de la anterior.
const PILE_STEP: (f64, f64) = (10.0, -8.0);
/// Ventanas que se ven de una pila.
pub const PILE_SHOWN: usize = 3;

pub const ICON: f64 = 32.0;
/// El icono sobresale de la esquina de la miniatura.
const ICON_OUT: (f64, f64) = (6.0, 5.5);
/// Entre los iconos de un grupo de varias aplicaciones.
pub const ICON_PITCH: f64 = 22.0;

/// Tamaño de una ventana según lo cerca que esté el puntero del borde mientras se arrastra.
const DRAG_NEAR: [(f64, f64); 4] = [(115.0, 0.0), (185.0, 0.334), (288.0, 0.818), (357.0, 1.0)];
/// Por debajo de este tamaño, al soltarla entra en la franja.
const DROP_INTO_STRIP: f64 = 0.7;

/// Muelle con amortiguación crítica, resuelto de forma exacta: no depende de los fotogramas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub x: f64,
    v: f64,
    pub goal: f64,
    omega: f64,
}

impl Spring {
    pub fn at(x: f64, omega: f64) -> Self {
        Self { x, v: 0.0, goal: x, omega }
    }

    pub fn is_moving(&self) -> bool {
        self.x != self.goal || self.v != 0.0
    }

    pub fn snap(&mut self) {
        self.x = self.goal;
        self.v = 0.0;
    }

    /// `slack` es la diferencia que ya no se nota.
    pub fn step(&mut self, dt: f64, slack: f64) {
        if !self.is_moving() {
            return;
        }
        let a = self.x - self.goal;
        let b = self.v + self.omega * a;
        let decay = (-self.omega * dt).exp();
        self.x = self.goal + (a + b * dt) * decay;
        self.v = (b - self.omega * (a + b * dt)) * decay;
        if (self.x - self.goal).abs() < slack && self.v.abs() < slack * self.omega {
            self.snap();
        }
    }
}

/// La pantalla, para la perspectiva.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub screen: Size<f64, Logical>,
    /// La franja va a la derecha, porque el Dock ocupa la izquierda.
    pub right: bool,
}

/// Transformación de la ventana a la pantalla, por columnas, como la quiere GL.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Warp(pub [f64; 9]);

/// Forma de una ventana: el borde sobre el que gira, su centro vertical, su tamaño y su giro (de 0 a 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub hinge: f64,
    pub middle: f64,
    pub scale: f64,
    pub turn: f64,
}

impl Pose {
    /// En su sitio, sin deformar.
    pub fn flat(at: Point<f64, Logical>, size: Size<f64, Logical>, camera: &Camera) -> Self {
        let hinge = if camera.right { at.x + size.w } else { at.x };
        Self { hinge, middle: at.y + size.h * 0.5, scale: 1.0, turn: 0.0 }
    }

    /// `far` va de la miniatura (0) a la ventana en su sitio (1).
    pub fn between(thumb: Pose, window: Pose, far: f64, turn: f64) -> Self {
        let far = far.clamp(0.0, 1.0);
        let lead = 1.0 - (1.0 - far).powf(LEAD);
        let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
        Self {
            hinge: mix(thumb.hinge, window.hinge, lead),
            middle: mix(thumb.middle, window.middle, far),
            scale: mix(thumb.scale, window.scale, far),
            turn: turn.clamp(0.0, 1.0),
        }
    }

    /// Hacia dentro de la pantalla desde el borde de giro: término en `u` y término fijo.
    fn reach(&self, size: Size<f64, Logical>, camera: &Camera) -> (f64, f64) {
        if camera.right { (-self.scale, self.scale * size.w) } else { (self.scale, 0.0) }
    }

    pub fn warp(&self, size: Size<f64, Logical>, camera: &Camera) -> Warp {
        let (sin, cos) = (self.turn * TURN).sin_cos();
        let side = if camera.right { -1.0 } else { 1.0 };
        let horizon = camera.screen.h * 0.5;
        let (du, fixed) = self.reach(size, camera);
        let (wu, w1) = (du * sin / EYE, 1.0 + fixed * sin / EYE);
        Warp([
            self.hinge * wu + side * cos * du,
            horizon * wu,
            wu,
            0.0,
            self.scale,
            0.0,
            self.hinge * w1 + side * cos * fixed,
            horizon * (w1 - 1.0) + self.middle - self.scale * size.h * 0.5,
            w1,
        ])
    }

    /// La mueve, sin cambiar su tamaño ni su giro, hasta que `grab` (de 0 a 1 en la ventana) caiga en `at`.
    pub fn pinned(
        mut self,
        grab: Point<f64, Logical>,
        at: Point<f64, Logical>,
        size: Size<f64, Logical>,
        camera: &Camera,
    ) -> Self {
        let (sin, cos) = (self.turn * TURN).sin_cos();
        let side = if camera.right { -1.0 } else { 1.0 };
        let horizon = camera.screen.h * 0.5;
        let (du, fixed) = self.reach(size, camera);
        let depth = du * grab.x * size.w + fixed;
        let w = 1.0 + depth * sin / EYE;
        self.hinge = at.x - side * depth * cos / w;
        self.middle = horizon + (at.y - horizon) * w - self.scale * (grab.y - 0.5) * size.h;
        self
    }

    /// Lo que ocupa a lo ancho desde el borde de giro.
    pub fn width(&self, size: Size<f64, Logical>) -> f64 {
        let (sin, cos) = (self.turn * TURN).sin_cos();
        let depth = self.scale * size.w;
        depth * cos / (1.0 + depth * sin / EYE)
    }

    /// Esquina de un icono, el `index`-ésimo de su grupo. En vuelo se aparta del borde con la ventana.
    pub fn icon(&self, size: Size<f64, Logical>, camera: &Camera, far: f64, index: usize) -> Point<f64, Logical> {
        let inward = far.clamp(0.0, 1.0) * self.width(size) * 0.25 - ICON_OUT.0 + ICON_PITCH * index as f64;
        let x = if camera.right { self.hinge - inward - ICON } else { self.hinge + inward };
        (x, self.middle + self.scale * size.h * 0.5 + ICON_OUT.1 - ICON).into()
    }
}

impl Warp {
    #[cfg(test)]
    pub fn apply(&self, p: Point<f64, Logical>) -> Point<f64, Logical> {
        let m = &self.0;
        let at = |i: usize| m[i] * p.x + m[3 + i] * p.y + m[6 + i];
        let w = at(2);
        (at(0) / w, at(1) / w).into()
    }

    /// El punto de la ventana que cae en `p`.
    pub fn undo(&self, p: Point<f64, Logical>) -> Option<Point<f64, Logical>> {
        let m = &self.0;
        // (fila X − p.x·fila W)·(u, v, 1) = 0, y lo mismo con Y.
        let (a, b, c) = (m[0] - p.x * m[2], m[3] - p.x * m[5], m[6] - p.x * m[8]);
        let (d, e, f) = (m[1] - p.y * m[2], m[4] - p.y * m[5], m[7] - p.y * m[8]);
        let det = a * e - b * d;
        (det.abs() > 1e-9).then(|| ((b * f - c * e) / det, (c * d - a * f) / det).into())
    }
}

/// Tamaño de la miniatura respecto a la ventana.
pub fn thumb_scale(size: Size<f64, Logical>) -> f64 {
    let (w, h) = (size.w.max(1.0), size.h.max(1.0));
    let most = (THUMB_MAX.0 / w).min(THUMB_MAX.1 / h).min(1.0);
    THUMB_SCALE.max(THUMB_MIN_HEIGHT / h).min(most)
}

/// La miniatura en reposo, a `depth` puestos de la primera de su pila. `fit` es lo que encoge porque la
/// franja está llena.
pub fn thumb_pose(
    size: Size<f64, Logical>,
    camera: &Camera,
    middle: f64,
    fit: f64,
    depth: f64,
    hover: f64,
    hidden: f64,
) -> Pose {
    let scale = thumb_scale(size) * fit;
    let mut pose = Pose { hinge: 0.0, middle: middle + depth * PILE_STEP.1, scale, turn: 1.0 };
    let before = pose.width(size);
    pose.scale *= 1.0 + HOVER_GROWTH * hover;
    // Crece desde su centro.
    let inward = MARGIN + depth * PILE_STEP.0 - (pose.width(size) - before) * 0.5 - hidden;
    pose.hinge = if camera.right { camera.screen.w - inward } else { inward };
    pose
}

/// Miniaturas que caben en `room` encogidas al máximo, por altas que sean.
pub fn capacity(room: f64) -> usize {
    (((room + TIGHT_GAP) / (THUMB_MAX.1 * MIN_FIT + TIGHT_GAP)) as usize).max(1)
}

/// Lo que encogen las miniaturas y el centro vertical de cada una, de arriba abajo. `top` y `bottom`
/// limitan la zona sin barra ni Dock. Si no caben, primero se juntan y luego encogen todas por igual.
pub fn stack(heights: &[f64], screen_height: f64, top: f64, bottom: f64) -> (f64, Vec<f64>) {
    let gaps = heights.len().saturating_sub(1) as f64;
    let room = bottom - top;
    let full: f64 = heights.iter().sum();
    let fit = ((room - TIGHT_GAP * gaps) / full.max(1.0)).clamp(MIN_FIT, 1.0);
    let content = full * fit;
    let gap = if gaps > 0.0 { GAP.min((room - content) / gaps) } else { GAP };
    let total = content + gap * gaps;
    // Algo por debajo del centro, por los iconos.
    let start = (screen_height * 0.5 + 15.0 - total * 0.5).min(bottom - total).max(top);
    let mut y = start;
    let middles = heights
        .iter()
        .map(|h| {
            let middle = y + h * fit * 0.5;
            y += h * fit + gap;
            middle
        })
        .collect();
    (fit, middles)
}

/// De 0 (miniatura) a 1 (tamaño real) con el puntero a `distance` del borde de la franja.
pub fn drag_size(distance: f64) -> f64 {
    let (first, last) = (DRAG_NEAR[0], DRAG_NEAR[DRAG_NEAR.len() - 1]);
    if distance <= first.0 {
        return first.1;
    }
    DRAG_NEAR
        .windows(2)
        .find(|pair| distance <= pair[1].0)
        .map_or(last.1, |pair| {
            let t = (distance - pair[0].0) / (pair[1].0 - pair[0].0);
            pair[0].1 + (pair[1].1 - pair[0].1) * t
        })
}

pub fn drops_into_strip(distance: f64) -> bool {
    drag_size(distance) < DROP_INTO_STRIP
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(right: bool) -> Camera {
        Camera { screen: (1440.0, 900.0).into(), right }
    }

    fn near(a: f64, b: f64, slack: f64) {
        assert!((a - b).abs() <= slack, "{a} no es {b}");
    }

    #[test]
    fn in_place_a_window_is_not_deformed() {
        let size = Size::from((745.0, 757.0));
        for camera in [camera(false), camera(true)] {
            let warp = Pose::flat((288.0, 52.0).into(), size, &camera).warp(size, &camera);
            for (u, v) in [(0.0, 0.0), (745.0, 0.0), (0.0, 757.0), (745.0, 757.0)] {
                let p = warp.apply((u, v).into());
                near(p.x, 288.0 + u, 1e-9);
                near(p.y, 52.0 + v, 1e-9);
            }
        }
    }

    /// La miniatura de Ajustes del vídeo: 745×757 puntos, tercera de la franja.
    #[test]
    fn a_thumbnail_leans_towards_the_horizon() {
        let size = Size::from((745.0, 757.0));
        let warp = thumb_pose(size, &camera(false), 595.0, 1.0, 0.0, 0.0, 0.0).warp(size, &camera(false));
        let corner = |u: f64, v: f64| warp.apply((u * size.w, v * size.h).into());
        near(corner(0.0, 0.0).x, MARGIN, 1e-9);
        near(corner(0.0, 1.0).y - corner(0.0, 0.0).y, 757.0 * 0.174, 0.1);
        // El borde de dentro es más corto y se acerca a media pantalla.
        let inner = corner(1.0, 1.0).y - corner(1.0, 0.0).y;
        near(inner, 131.7 / 1.0902, 0.2);
        assert!(corner(1.0, 1.0).y < corner(0.0, 1.0).y);
        near(corner(1.0, 0.0).x, MARGIN + 85.5, 0.5);
    }

    #[test]
    fn the_right_strip_mirrors_the_left_one() {
        let size = Size::from((800.0, 500.0));
        let left = thumb_pose(size, &camera(false), 300.0, 1.0, 1.0, 0.5, 0.0).warp(size, &camera(false));
        let right = thumb_pose(size, &camera(true), 300.0, 1.0, 1.0, 0.5, 0.0).warp(size, &camera(true));
        for (u, v) in [(0.0, 0.0), (800.0, 0.0), (300.0, 200.0), (800.0, 500.0)] {
            let a = left.apply((u, v).into());
            let b = right.apply((800.0 - u, v).into());
            near(a.x, 1440.0 - b.x, 1e-9);
            near(a.y, b.y, 1e-9);
        }
    }

    #[test]
    fn a_point_of_the_screen_leads_back_to_the_window() {
        let size = Size::from((800.0, 500.0));
        for camera in [camera(false), camera(true)] {
            let pose = Pose { hinge: 420.0, middle: 300.0, scale: 0.6, turn: 0.4 };
            let warp = pose.warp(size, &camera);
            let p = Point::from((130.0, 420.0));
            let back = warp.undo(warp.apply(p)).unwrap();
            near(back.x, p.x, 1e-6);
            near(back.y, p.y, 1e-6);

            let grab = Point::from((0.3, 0.1));
            let pinned = pose.pinned(grab, (500.0, 640.0).into(), size, &camera);
            let at = pinned.warp(size, &camera).apply((240.0, 50.0).into());
            near(at.x, 500.0, 1e-6);
            near(at.y, 640.0, 1e-6);
        }
    }

    #[test]
    fn the_strip_holds_many_windows() {
        // Alto libre de un portátil de 900 puntos y de una pantalla 4K al 175 %.
        assert_eq!(capacity(780.0), 8);
        assert_eq!(capacity(1086.0), 11);
        assert_eq!(capacity(10.0), 1);
    }

    #[test]
    fn a_full_strip_shrinks_to_fit() {
        for room in [400.0, 780.0, 1086.0, 2000.0] {
            let (top, bottom) = (42.0, 42.0 + room);
            let mut last = 1.0;
            for count in 1..=capacity(room) {
                let (fit, middles) = stack(&vec![THUMB_MAX.1; count], room + 119.0, top, bottom);
                let half = THUMB_MAX.1 * fit * 0.5;
                assert!((MIN_FIT..=last).contains(&fit), "{room}, {count}: {fit}");
                assert!(middles[0] - half >= top - 1e-6 && middles[count - 1] + half <= bottom + 1e-6);
                assert!(middles.windows(2).all(|p| p[1] - p[0] >= 2.0 * half + TIGHT_GAP - 1e-6));
                last = fit;
            }
        }
        // Cinco caben enteras en un 4K al 175 %; seis, solo más juntas.
        assert_eq!(stack(&[150.0; 5], 1234.0, 42.0, 1128.0).0, 1.0);
        assert_eq!(stack(&[150.0; 6], 1234.0, 42.0, 1128.0).0, 1.0);
        assert!(stack(&[150.0; 7], 1234.0, 42.0, 1128.0).0 < 1.0);
        // Una sola queda casi en el centro.
        assert_eq!(stack(&[100.0], 900.0, 30.0, 830.0), (1.0, vec![465.0]));
    }

    #[test]
    fn thumbnails_stay_within_bounds() {
        assert_eq!(thumb_scale((745.0, 757.0).into()), THUMB_SCALE);
        let big = thumb_scale((2194.0, 1200.0).into());
        near(big * 1200.0, 120.3, 0.1);
        let small = thumb_scale((300.0, 200.0).into());
        near(small * 200.0, THUMB_MIN_HEIGHT, 1e-9);
        assert_eq!(thumb_scale((60.0, 30.0).into()), 1.0);
    }

    #[test]
    fn a_window_shrinks_as_it_nears_the_edge() {
        assert_eq!(drag_size(20.0), 0.0);
        assert_eq!(drag_size(600.0), 1.0);
        let sizes: Vec<f64> = (0..400).map(|d| drag_size(d as f64)).collect();
        assert!(sizes.windows(2).all(|p| p[0] <= p[1]));
        assert!(drops_into_strip(150.0) && !drops_into_strip(330.0));
    }

    #[test]
    fn springs_settle_whatever_the_frame_rate() {
        let run = |dt: f64| {
            let mut s = Spring::at(0.0, 20.0);
            s.goal = 1.0;
            for _ in 0..(0.1 / dt).round() as usize {
                s.step(dt, 1e-6);
            }
            s.x
        };
        near(run(1.0 / 60.0), run(1.0 / 240.0), 1e-6);
        // Como en el vídeo: a 0,1 s lleva el 60 %.
        near(run(0.01), 0.59, 0.01);
        let mut s = Spring::at(0.0, 20.0);
        s.goal = 1.0;
        s.step(2.0, 1e-3);
        assert!(!s.is_moving() && s.x == 1.0);
    }
}

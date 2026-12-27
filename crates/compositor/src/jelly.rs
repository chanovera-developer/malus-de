//! Ventanas de gelatina: al arrastrar una, el punto agarrado va con el puntero y el resto llega con retraso;
//! al soltarla vibra y vuelve a su forma.
//!
//! La forma es una superficie de Bézier de 4 × 4 puntos. De cada uno se guarda cuánto se aparta de su sitio
//! y un muelle lo devuelve. Aquí se calcula y se fotografía la ventana; la dibuja [`crate::stage_draw`].

use std::time::Instant;

use smithay::backend::renderer::element::Id;
use smithay::backend::renderer::gles::{GlesFrame, GlesRenderer};
use smithay::backend::renderer::Texture;
use smithay::desktop::Window;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Physical, Point, Rectangle, Size};
use smithay::wayland::seat::WaylandFocus;

use crate::blur::GaussianBlur;
use crate::ssd::SsdButton;
use crate::stage_draw::{Canvas, Quad};
use crate::stage_manager::Shot;
use crate::state::MalusState;
use crate::window_corners::WindowSquircleShader;

/// Puntos por lado de la malla.
pub(crate) const SIDE: usize = 4;
pub(crate) const POINTS: usize = SIDE * SIDE;

/// Pulsación de los muelles (rad/s) con la intensidad al mínimo y al máximo.
const STIFFNESS: (f64, f64) = (19.5, 9.0);
/// Amortiguación: 1 no rebota. Con 0,6 hay un solo rebote que se note.
const DAMPING: (f64, f64) = (0.76, 0.28);
/// Lo que se exagera la deformación al dibujarla.
const GAIN: (f64, f64) = (0.8, 1.5);
/// Hasta dónde llega un punto, respecto al lado corto de la ventana: más, y se plegaría sobre sí misma.
const REACH: (f64, f64) = (0.12, 0.30);
/// Los puntos lejanos vuelven algo más despacio que los cercanos: la vibración recorre la ventana.
const SLACK: f64 = 0.3;
/// Al soltar, lo que tarda el punto agarrado en vibrar con los demás.
const UNPIN: f64 = 0.10;
const STEP: f64 = 1.0 / 480.0;
/// Un fotograma más largo cuenta como si durara esto.
const LONGEST_FRAME: f64 = 1.0 / 20.0;
/// Por debajo de esto (px y px/s) está quieta.
const STILL: (f64, f64) = (0.2, 6.0);

type Vec2 = (f64, f64);

fn between((soft, wild): (f64, f64), strength: f64) -> f64 {
    soft + (wild - soft) * strength.clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy, Default)]
struct Node {
    /// Cuánto se aparta de su sitio.
    off: Vec2,
    speed: Vec2,
}

/// La forma y los muelles de una ventana. En píxeles lógicos.
#[derive(Debug, Clone)]
struct Mesh {
    nodes: [Node; POINTS],
    /// Lo lejos que está cada punto del agarrado: de 0 a 1.
    far: [f64; POINTS],
    /// Punto agarrado, de 0 a 1 en cada eje.
    grab: Vec2,
    /// 1 con el punto agarrado bajo el puntero; al soltar baja a 0.
    pin: f64,
}

impl Mesh {
    fn new(grab: Vec2, size: Size<f64, Logical>) -> Self {
        let mut mesh = Self { nodes: Default::default(), far: [0.0; POINTS], grab, pin: 1.0 };
        mesh.hold(grab, size);
        mesh
    }

    /// Agarra la ventana por `grab`, aunque todavía esté vibrando.
    fn hold(&mut self, grab: Vec2, size: Size<f64, Logical>) {
        self.grab = (grab.0.clamp(0.0, 1.0), grab.1.clamp(0.0, 1.0));
        let away = |u: f64, v: f64| ((u - self.grab.0) * size.w).hypot((v - self.grab.1) * size.h);
        let farthest =
            [away(0.0, 0.0), away(1.0, 0.0), away(0.0, 1.0), away(1.0, 1.0)].into_iter().fold(1.0, f64::max);
        for (i, far) in self.far.iter_mut().enumerate() {
            let (u, v) = place(i);
            *far = away(u, v) / farthest;
        }
    }

    /// La ventana se ha movido: cada punto se queda atrás según lo lejos que esté del agarrado.
    fn follow(&mut self, step: Vec2) {
        for (node, far) in self.nodes.iter_mut().zip(self.far) {
            node.off.0 -= step.0 * far;
            node.off.1 -= step.1 * far;
        }
    }

    fn advance(&mut self, dt: f64, held: bool, strength: f64) {
        let (stiffness, damping) = (between(STIFFNESS, strength), between(DAMPING, strength));
        let dt = dt.clamp(0.0, LONGEST_FRAME);
        self.pin = if held { 1.0 } else { self.pin * (-dt / UNPIN).exp() };
        let steps = (dt / STEP).ceil().max(1.0);
        let h = dt / steps;
        for (node, far) in self.nodes.iter_mut().zip(self.far) {
            let w = stiffness * (1.0 + SLACK * (0.5 - far));
            for _ in 0..steps as usize {
                node.speed.0 -= (w * w * node.off.0 + 2.0 * damping * w * node.speed.0) * h;
                node.speed.1 -= (w * w * node.off.1 + 2.0 * damping * w * node.speed.1) * h;
                node.off.0 += node.speed.0 * h;
                node.off.1 += node.speed.1 * h;
            }
        }
    }

    fn is_still(&self) -> bool {
        self.nodes
            .iter()
            .all(|n| n.off.0.hypot(n.off.1) < STILL.0 && n.speed.0.hypot(n.speed.1) < STILL.1)
    }

    fn rest(&mut self) {
        self.nodes = Default::default();
    }

    /// Cuánto se aparta cada punto al dibujar la ventana, con el agarrado bajo el puntero.
    fn shape(&self, size: Size<f64, Logical>, strength: f64) -> [Vec2; POINTS] {
        let reach = (between(REACH, strength) * size.w.min(size.h)).max(1.0);
        let gain = between(GAIN, strength);
        let mut points = self.nodes.map(|node| {
            let length = node.off.0.hypot(node.off.1) * gain;
            if length < 1e-6 {
                return (0.0, 0.0);
            }
            // Tope suave: cuanto más tira, menos cede.
            let k = reach * (length / reach).tanh() / length * gain;
            (node.off.0 * k, node.off.1 * k)
        });
        let slip = bend(&points, self.grab);
        for point in &mut points {
            point.0 -= slip.0 * self.pin;
            point.1 -= slip.1 * self.pin;
        }
        points
    }
}

/// Dónde está el punto `i` en la ventana, de 0 a 1 en cada eje.
fn place(i: usize) -> Vec2 {
    let last = (SIDE - 1) as f64;
    ((i % SIDE) as f64 / last, (i / SIDE) as f64 / last)
}

/// Cuánto se aparta el punto (u, v) de la ventana. Es la misma cuenta que hace el sombreador.
fn bend(points: &[Vec2; POINTS], (u, v): Vec2) -> Vec2 {
    let weights = |t: f64| {
        let s = 1.0 - t;
        [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t]
    };
    let (across, down) = (weights(u), weights(v));
    points.iter().enumerate().fold((0.0, 0.0), |sum, (i, p)| {
        let k = across[i % SIDE] * down[i / SIDE];
        (sum.0 + p.0 * k, sum.1 + p.1 * k)
    })
}

/// Lo que cambia el aspecto de la ventana: mientras sea lo mismo, vale la fotografía anterior.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    commits: usize,
    size: Size<i32, Logical>,
    scale: f64,
    radius: Option<i32>,
    dark: bool,
    hover: Option<(WlSurface, Option<SsdButton>)>,
}

#[derive(Debug)]
struct Jelly {
    window: Window,
    surface: WlSurface,
    mesh: Mesh,
    held: bool,
    last_tick: Option<Instant>,
    shot: Option<(Look, Shot)>,
}

/// Las ventanas que se están moviendo o todavía vibran.
#[derive(Debug, Default)]
pub struct JellyWindows {
    windows: Vec<Jelly>,
}

impl JellyWindows {
    pub fn is_animating(&self) -> bool {
        self.windows.iter().any(|j| !j.mesh.is_still())
    }

    pub fn clear(&mut self) {
        self.windows.clear();
    }

    /// Lo que la forma de la ventana se sale de su rectángulo por cada lado, en píxeles lógicos.
    pub fn overflow(&self, surface: &WlSurface, strength: f64) -> i32 {
        self.windows.iter().find(|j| j.surface == *surface && !j.mesh.is_still()).map_or(0, |j| {
            let size = j.window.geometry().size.to_f64();
            let points = j.mesh.shape(size, strength);
            points.iter().fold(0.0_f64, |most, p| most.max(p.0.abs()).max(p.1.abs())).ceil() as i32
        })
    }
}

/// Las ventanas deformadas de un fotograma, listas para pintarse en su sitio entre las demás.
#[derive(Default)]
pub struct JellyFrame {
    quads: Vec<(Id, Quad)>,
}

impl JellyFrame {
    pub fn holds(&self, id: &Id) -> bool {
        self.quads.iter().any(|(own, _)| own == id)
    }

    /// Pinta la ventana `id`, con su sombra y su cristal. `false` si no es de gelatina.
    pub fn draw(
        &self,
        id: &Id,
        painter: &crate::stage_draw::Painter,
        frame: &mut GlesFrame<'_, '_>,
        projection: &[f32; 9],
        screen: Size<i32, Physical>,
        blur: Option<&mut GaussianBlur>,
    ) -> bool {
        let Some((_, quad)) = self.quads.iter().find(|(own, _)| own == id) else { return false };
        painter.paint(frame, projection, screen, blur, quad);
        true
    }
}

impl MalusState {
    /// La ventana que se arrastra ha dado un paso; `cursor` es dónde está el puntero.
    pub fn jelly_follow(&mut self, window: &Window, step: Point<i32, Logical>, cursor: Point<f64, Logical>) {
        if !self.desktop_dock_cfg.jelly_windows || step == Point::default() {
            return;
        }
        let Some(surface) = window.wl_surface().map(|s| s.into_owned()) else { return };
        let (Some(loc), size) = (self.space.element_location(window), window.geometry().size.to_f64()) else {
            return;
        };
        if size.w < 1.0 || size.h < 1.0 {
            return;
        }
        let known = self.jelly.windows.iter().position(|j| j.surface == surface);
        if known.is_none() && (crate::state::is_reduced_motion() || self.moves_with_a_sheet(window, &surface)) {
            return;
        }
        let at = cursor - loc.to_f64();
        let grab = (at.x / size.w, at.y / size.h);
        let i = known.unwrap_or_else(|| {
            self.jelly.windows.push(Jelly {
                window: window.clone(),
                surface,
                mesh: Mesh::new(grab, size),
                held: true,
                last_tick: None,
                shot: None,
            });
            self.jelly.windows.len() - 1
        });
        let jelly = &mut self.jelly.windows[i];
        if !jelly.held {
            jelly.held = true;
            jelly.mesh.hold(grab, size);
        }
        jelly.mesh.follow((f64::from(step.x), f64::from(step.y)));
    }

    /// Una hoja va pegada a su ventana: si una se doblara y la otra no, se despegarían.
    fn moves_with_a_sheet(&self, window: &Window, surface: &WlSurface) -> bool {
        window.toplevel().is_some_and(|t| t.parent().is_some())
            || self.sheet_parents.iter().any(|(sheet, parent)| sheet == surface || parent == surface)
            || self
                .space
                .elements()
                .any(|w| w.toplevel().and_then(|t| t.parent()).is_some_and(|parent| parent == *surface))
    }

    /// Avanza los muelles. `true` si hay que redibujar.
    pub fn tick_jelly(&mut self, now: Instant) -> bool {
        if self.jelly.windows.is_empty() {
            return false;
        }
        let was_moving = self.jelly.is_animating();
        let grabbed = self.seat.get_pointer().is_some_and(|p| p.is_grabbed());
        let strength = self.desktop_dock_cfg.jelly_strength();
        let enabled = self.desktop_dock_cfg.jelly_windows && !self.expose.active;
        let mut windows = std::mem::take(&mut self.jelly.windows);
        windows.retain_mut(|jelly| {
            let id = self.window_ids.get(&jelly.surface).copied();
            let in_place = enabled
                && self.space.element_location(&jelly.window).is_some()
                && !self.snap_transitions.contains_key(&jelly.surface)
                && !self.stage.draws(id);
            if !in_place {
                return false;
            }
            jelly.held &= grabbed;
            // Tras estar quieta, el tiempo empieza a contar en este fotograma.
            let dt = jelly.last_tick.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f64());
            jelly.last_tick = Some(now);
            jelly.mesh.advance(dt, jelly.held, strength);
            if jelly.mesh.is_still() {
                jelly.mesh.rest();
                jelly.last_tick = None;
                jelly.shot = None;
                return jelly.held;
            }
            true
        });
        self.jelly.windows = windows;
        was_moving || self.jelly.is_animating()
    }
}

/// Fotografía las ventanas que se están deformando. `places` son las de esta pantalla: su superficie, el
/// rectángulo que ocupan y si están activas.
pub fn prepare(
    state: &mut MalusState,
    renderer: &mut GlesRenderer,
    squircle: Option<&WindowSquircleShader>,
    mut blur: Option<&mut GaussianBlur>,
    canvas: Canvas<'_>,
    places: &[(Id, Rectangle<i32, Physical>, bool)],
) -> JellyFrame {
    let mut painted = JellyFrame::default();
    if !state.jelly.is_animating() || !state.stage.painter.is_ready(renderer) {
        return painted;
    }
    let strength = state.desktop_dock_cfg.jelly_strength();
    let mut windows = std::mem::take(&mut state.jelly.windows);
    for jelly in windows.iter_mut().filter(|j| !j.mesh.is_still()) {
        let id = Id::from_wayland_resource(&jelly.surface);
        let Some((_, rect, active)) = places.iter().find(|(own, ..)| *own == id) else { continue };
        let Some(loc) = state.space.element_location(&jelly.window) else { continue };
        let size = jelly.window.geometry().size;
        let look = Look {
            commits: state.surface_commit_counter,
            size,
            scale: canvas.scale,
            radius: canvas.radius,
            dark: canvas.dark,
            hover: state.ssd.visible_hover(),
        };
        if jelly.shot.as_ref().is_none_or(|(old, _)| *old != look) {
            let captured = crate::capture::capture_window_offscreen(
                renderer,
                &mut state.ssd,
                squircle,
                blur.as_deref_mut(),
                &jelly.window,
                loc,
                canvas.geo.loc,
                canvas.screen,
                canvas.scale,
                canvas.radius,
                canvas.dark,
                None,
            );
            match captured {
                Ok(captured) => {
                    let of = captured.texture.size();
                    let glass = captured.glass.map(|g| (g, (of.w, of.h).into()));
                    jelly.shot = Some((look, Shot { texture: captured.texture, full: true, glass }));
                }
                Err(error) => tracing::debug!("Gelatina: sin imagen de la ventana: {error:#}"),
            }
        }
        // Sin imagen se dibuja la ventana normal.
        let Some((_, shot)) = &jelly.shot else { continue };
        let points = jelly
            .mesh
            .shape(size.to_f64(), strength)
            .map(|(x, y)| [(x * canvas.scale) as f32, (y * canvas.scale) as f32]);
        painted.quads.push((id, Quad::bent(shot, *rect, points, *active, canvas.scale, canvas.radius)));
    }
    state.jelly.windows = windows;
    painted
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f64 = 1.0 / 60.0;
    const TITLE: Vec2 = (0.5, 0.03);
    const SOFT: f64 = 0.3;

    fn size() -> Size<f64, Logical> {
        (900.0, 600.0).into()
    }

    /// Arrastra a `speed` px/s durante `seconds`.
    fn drag(mesh: &mut Mesh, speed: Vec2, seconds: f64, strength: f64) {
        for _ in 0..(seconds / FRAME) as usize {
            mesh.follow((speed.0 * FRAME, speed.1 * FRAME));
            mesh.advance(FRAME, true, strength);
        }
    }

    #[test]
    fn the_grabbed_point_stays_under_the_pointer_and_the_far_side_lags() {
        for grab in [TITLE, (0.1, 0.02), (0.7, 0.5)] {
            let mut mesh = Mesh::new(grab, size());
            drag(&mut mesh, (1200.0, 300.0), 0.4, SOFT);
            let shape = mesh.shape(size(), SOFT);
            let under = bend(&shape, grab);
            assert!(under.0.hypot(under.1) < 1e-6, "{grab:?}: {under:?}");
            let foot = bend(&shape, (0.5, 1.0));
            assert!(foot.0 < -8.0, "{grab:?}: el pie no se queda atrás: {foot:?}");
        }
    }

    #[test]
    fn a_soft_window_bounces_once_and_settles_quickly() {
        let mut mesh = Mesh::new(TITLE, size());
        drag(&mut mesh, (1000.0, 0.0), 0.5, SOFT);
        let foot = |mesh: &Mesh| bend(&mesh.shape(size(), SOFT), (0.5, 1.0)).0;
        let pulled = foot(&mesh);
        let (mut most, mut back, mut time) = (0.0_f64, 0.0_f64, 0.0);
        while !mesh.is_still() {
            mesh.advance(FRAME, false, SOFT);
            time += FRAME;
            let x = foot(&mesh);
            if x > 0.0 {
                most = most.max(x);
            } else if most > 0.0 {
                back = back.min(x);
            }
            assert!(time < 2.0, "no se para");
        }
        println!("retraso {pulled:.1}, rebote {most:.1}, vuelta {back:.1}, {time:.2} s");
        assert!(most > 0.05 * -pulled && most < 0.5 * -pulled, "rebote de {most} para {pulled}");
        assert!(-back < 0.12 * -pulled, "vuelve a rebotar: {back}");
        assert!(time < 1.0, "tarda {time} s");
    }

    #[test]
    fn it_never_folds_over_itself() {
        for strength in [0.0, SOFT, 1.0] {
            for speed in [(9000.0, 0.0), (0.0, 9000.0), (0.0, -9000.0), (-7000.0, 7000.0)] {
                let mut mesh = Mesh::new(TITLE, size());
                drag(&mut mesh, speed, 0.5, strength);
                let shape = mesh.shape(size(), strength);
                let at = |u: f64, v: f64| {
                    let off = bend(&shape, (u, v));
                    (u * size().w + off.0, v * size().h + off.1)
                };
                for i in 0..20 {
                    for j in 0..20 {
                        let (u, v) = (f64::from(i) / 20.0, f64::from(j) / 20.0);
                        assert!(at(u + 0.05, v).0 > at(u, v).0, "{strength} {speed:?}");
                        assert!(at(u, v + 0.05).1 > at(u, v).1, "{strength} {speed:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_long_frame_does_not_blow_it_up_and_more_strength_wobbles_longer() {
        let settle = |strength: f64| {
            let mut mesh = Mesh::new(TITLE, size());
            drag(&mut mesh, (1000.0, 200.0), 0.4, strength);
            mesh.advance(3.0, false, strength);
            let mut frames = 0;
            while !mesh.is_still() {
                mesh.advance(FRAME, false, strength);
                frames += 1;
                assert!(frames < 600);
            }
            frames
        };
        assert!(settle(0.0) < settle(1.0));
    }

    #[test]
    fn releasing_does_not_make_the_window_jump() {
        let mut mesh = Mesh::new((0.3, 0.02), size());
        drag(&mut mesh, (1500.0, 500.0), 0.3, SOFT);
        let before = mesh.shape(size(), SOFT);
        mesh.advance(1.0 / 240.0, false, SOFT);
        let after = mesh.shape(size(), SOFT);
        for (a, b) in before.iter().zip(after) {
            assert!((a.0 - b.0).hypot(a.1 - b.1) < 10.0, "{a:?} → {b:?}");
        }
    }
}

//! Ventanas de gelatina: al arrastrar una, el punto agarrado va con el puntero y el resto llega con retraso;
//! al soltarla vibra y vuelve a su forma.
//!
//! La forma es una superficie de Bézier de 4 × 4 puntos. De cada uno se guarda cuánto se aparta de su sitio
//! y un muelle lo devuelve. Aquí se calcula y se fotografía la ventana; la dibuja [`crate::stage_draw`].

pub mod overlay;
pub mod tiles;

use std::time::Instant;

use smithay::backend::renderer::element::Id;
use smithay::backend::renderer::utils::{CommitCounter, RendererSurfaceStateUserData};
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
/// Desplazamiento de un encaje, respecto al lado corto, con el que tira de lleno del borde de delante.
const LEAD: f64 = 0.25;
const STEP: f64 = 1.0 / 480.0;
/// Un fotograma más largo cuenta como si durara esto.
const LONGEST_FRAME: f64 = 1.0 / 20.0;
/// Por debajo de esto (px y px/s) está quieta.
const STILL: (f64, f64) = (0.2, 6.0);

type Vec2 = (f64, f64);

/// Cómo se mueven los muelles, respecto a los de arrastrar.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Feel {
    pace: f64,
    damping: f64,
    /// Lo que se adelanta el ancho y se atrasa el alto: mientras uno encoge, el otro estira.
    squash: f64,
    /// Lo que se atrasan los puntos lejanos respecto a los cercanos: los bordes ondulan.
    ripple: f64,
}

impl Feel {
    const PLAIN: Self = Self { pace: 1.0, damping: 1.0, squash: 0.0, ripple: SLACK };
    /// Maximizar: se pasa de largo y vuelve.
    const STRETCH: Self = Self { pace: 1.1, damping: 0.55, squash: 0.0, ripple: 0.5 };
    /// Restaurar: tiembla varias veces.
    const TREMBLE: Self = Self { pace: 1.7, damping: 0.3, squash: 0.16, ripple: 0.9 };
    /// La vibración no dura más que esto, por poca amortiguación que haya (1/s).
    const FADE: f64 = 4.0;
}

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
    /// Lados que acaban contra un borde de la pantalla: izquierdo, derecho, superior e inferior.
    walls: [bool; 4],
    /// Lo sujeto que está cada lado, de 0 a 1: el sujeto no se separa de su sitio.
    grip: [f64; 4],
    /// Lo maximizada que está, de 0 a 1. Entonces no se sujeta ningún lado: rebotan los cuatro.
    filled: f64,
    fills: bool,
    feel: Feel,
}

impl Mesh {
    fn new(grab: Vec2, size: Size<f64, Logical>) -> Self {
        let mut mesh = Self {
            nodes: Default::default(),
            far: [0.0; POINTS],
            grab,
            pin: 1.0,
            walls: [false; 4],
            grip: [0.0; 4],
            filled: 0.0,
            fills: false,
            feel: Feel::PLAIN,
        };
        mesh.hold(grab, size);
        mesh
    }

    /// Agarra la ventana por `grab`, aunque todavía esté vibrando.
    fn hold(&mut self, grab: Vec2, size: Size<f64, Logical>) {
        self.grab = (grab.0.clamp(0.0, 1.0), grab.1.clamp(0.0, 1.0));
        self.walls = [false; 4];
        self.fills = false;
        self.feel = Feel::PLAIN;
        self.pull(self.grab, size);
    }

    /// Lo que mueve la ventana tira de `from`: ese punto va por delante y los lejanos llegan tarde.
    fn pull(&mut self, from: Vec2, size: Size<f64, Logical>) {
        let away = |u: f64, v: f64| ((u - from.0) * size.w).hypot((v - from.1) * size.h);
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

    /// Lo mismo cuando además cambia de tamaño: cada punto da su propio paso.
    fn reshape(&mut self, old: Rectangle<f64, Logical>, new: Rectangle<f64, Logical>) {
        for (i, (node, far)) in self.nodes.iter_mut().zip(self.far).enumerate() {
            let (u, v) = place(i);
            let at = |r: Rectangle<f64, Logical>| (r.loc.x + r.size.w * u, r.loc.y + r.size.h * v);
            let (from, to) = (at(old), at(new));
            node.off.0 -= (to.0 - from.0) * far;
            node.off.1 -= (to.1 - from.1) * far;
        }
    }

    /// Sale hacia un sitio en el que toca los bordes `to`, desde otro en el que tocaba `from`.
    fn take_off(&mut self, from: [bool; 4], to: [bool; 4]) {
        let sides = |walls: [bool; 4]| walls.into_iter().filter(|wall| *wall).count();
        self.fills = sides(to) == 4;
        self.walls = if self.fills { [false; 4] } else { to };
        self.feel = if self.fills {
            Feel::STRETCH
        } else if sides(from) >= 2 && sides(to) < 2 {
            Feel::TREMBLE
        } else {
            Feel::PLAIN
        };
    }

    /// Los lados con un borde detrás se van sujetando: quedan fijos cuando `progress` llega a 1.
    fn land(&mut self, progress: f64) {
        let p = progress.clamp(0.0, 1.0);
        let p = p * p * (3.0 - 2.0 * p);
        for (grip, wall) in self.grip.iter_mut().zip(self.walls) {
            if wall {
                *grip = grip.max(p);
            }
        }
        if self.fills {
            self.filled = self.filled.max(p);
        }
    }

    fn advance(&mut self, dt: f64, held: bool, strength: f64) {
        let (stiffness, damping) = (between(STIFFNESS, strength), between(DAMPING, strength));
        let dt = dt.clamp(0.0, LONGEST_FRAME);
        self.pin = if held { 1.0 } else { self.pin * (-dt / UNPIN).exp() };
        for (grip, wall) in self.grip.iter_mut().zip(self.walls) {
            if !wall {
                *grip *= (-dt / UNPIN).exp();
            }
        }
        if !self.fills {
            self.filled *= (-dt / UNPIN).exp();
        }
        let steps = (dt / STEP).ceil().max(1.0);
        let h = dt / steps;
        for (node, far) in self.nodes.iter_mut().zip(self.far) {
            let w = stiffness * self.feel.pace * (1.0 + self.feel.ripple * (0.5 - far));
            let (wx, wy) = (w * (1.0 + self.feel.squash), w * (1.0 - self.feel.squash));
            let fade = if self.feel == Feel::PLAIN { 0.0 } else { Feel::FADE };
            let drag = 2.0 * (damping * self.feel.damping * w).max(fade);
            for _ in 0..steps as usize {
                node.speed.0 -= (wx * wx * node.off.0 + drag * node.speed.0) * h;
                node.speed.1 -= (wy * wy * node.off.1 + drag * node.speed.1) * h;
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
        let [left, right, up, down] = self.grip.map(|grip| 1.0 - grip);
        for (i, point) in points.iter_mut().enumerate() {
            match i % SIDE {
                0 => point.0 *= left,
                c if c == SIDE - 1 => point.0 *= right,
                _ => {}
            }
            match i / SIDE {
                0 => point.1 *= up,
                r if r == SIDE - 1 => point.1 *= down,
                _ => {}
            }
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
    /// Lo último que ha dibujado cada superficie de la ventana.
    commits: Vec<CommitCounter>,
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
    flight: Option<Flight>,
}

/// Una ventana que va a encajar, maximizarse o volver a su tamaño.
#[derive(Debug, Clone, Copy)]
struct Flight {
    target: Rectangle<i32, Logical>,
    /// Dónde está, sin su barra de título si la pone el escritorio.
    rect: Rectangle<f64, Logical>,
}

impl Jelly {
    fn size(&self) -> Size<f64, Logical> {
        self.flight.map_or_else(|| self.window.geometry().size.to_f64(), |f| f.rect.size)
    }

    fn is_moving(&self) -> bool {
        self.flight.is_some() || !self.mesh.is_still()
    }
}

/// Qué punto va por delante al pasar de un rectángulo a otro: el lado hacia el que viaja, o el centro si
/// solo crece o encoge.
fn lead(from: Rectangle<f64, Logical>, to: Rectangle<f64, Logical>) -> Vec2 {
    let middle = |r: Rectangle<f64, Logical>| (r.loc.x + r.size.w / 2.0, r.loc.y + r.size.h / 2.0);
    let (a, b) = (middle(from), middle(to));
    let full = (LEAD * to.size.w.min(to.size.h)).max(1.0);
    let toward = |d: f64| 0.5 + 0.5 * (d / full).clamp(-1.0, 1.0);
    (toward(b.0 - a.0), toward(b.1 - a.1))
}

/// Qué lados de `rect` tocan los de `zone`, en el orden de [`Mesh::walls`].
fn walls(rect: Rectangle<i32, Logical>, zone: Rectangle<i32, Logical>) -> [bool; 4] {
    let ends = |r: Rectangle<i32, Logical>| [r.loc.x, r.loc.x + r.size.w, r.loc.y, r.loc.y + r.size.h];
    let (own, edge) = (ends(rect), ends(zone));
    std::array::from_fn(|i| (own[i] - edge[i]).abs() <= 1)
}

/// Las ventanas que se están moviendo o todavía vibran.
#[derive(Debug, Default)]
pub struct JellyWindows {
    windows: Vec<Jelly>,
    /// Cada pantalla y su espacio libre. Se guarda porque al dibujar no se puede preguntar: el mapa de
    /// capas ya está cogido y el compositor se quedaría bloqueado.
    zones: Vec<(Rectangle<i32, Logical>, Rectangle<i32, Logical>)>,
    /// Los widgets del escritorio.
    tiles: Vec<tiles::JellyTile>,
    /// Capas flotantes arrastrables (teclado en pantalla).
    overlays: Vec<overlay::JellyOverlay>,
}

impl JellyWindows {
    pub fn is_animating(&self) -> bool {
        self.windows.iter().any(Jelly::is_moving)
            || self.tiles.iter().any(tiles::JellyTile::is_moving)
            || self.overlays.iter().any(overlay::JellyOverlay::is_moving)
    }

    pub fn clear(&mut self) {
        self.windows.clear();
        self.tiles.clear();
        self.overlays.clear();
    }

    /// Lo que la forma de la ventana se sale de su rectángulo por cada lado, en píxeles lógicos.
    pub fn overflow(&self, surface: &WlSurface, strength: f64) -> i32 {
        self.windows.iter().find(|j| j.surface == *surface && j.is_moving()).map_or(0, |j| {
            let points = j.mesh.shape(j.size(), strength);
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
        // Mientras se restaura manda la transición, que ya va con el puntero.
        if self.snap_transitions.get(&surface).is_some_and(|t| t.carried) {
            return;
        }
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
                flight: None,
            });
            self.jelly.windows.len() - 1
        });
        let jelly = &mut self.jelly.windows[i];
        if let Some(flight) = jelly.flight.take().filter(|_| jelly.held) {
            // Acaba de restaurarse: lo que le faltaba por moverse.
            jelly.mesh.reshape(flight.rect, Rectangle::new((loc - step).to_f64(), size));
        }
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

    /// Las ventanas que empiezan a encajar, maximizarse o restaurarse también son de gelatina. Se llama
    /// también al dibujar, así que no puede tocar los mapas de capas (ver [`JellyWindows::zones`]).
    fn jelly_take_off(&mut self) {
        if !self.desktop_dock_cfg.jelly_windows || self.snap_transitions.is_empty() {
            return;
        }
        let reduced = crate::state::is_reduced_motion();
        for (surface, transition) in &self.snap_transitions {
            let target = Rectangle::new(transition.target_loc, transition.target_size);
            let known = self.jelly.windows.iter().position(|j| j.surface == *surface);
            let flying = known.and_then(|i| self.jelly.windows[i].flight);
            if transition.centered_reveal || flying.is_some_and(|f| f.target == target) {
                continue;
            }
            if let Some(i) = known.filter(|_| transition.carried && flying.is_some_and(|f| f.target.size == target.size)) {
                // El puntero se lleva el destino: el viaje es el mismo.
                if let Some(flight) = &mut self.jelly.windows[i].flight {
                    flight.target = target;
                }
                continue;
            }
            let from = flying.map_or_else(
                || Rectangle::new(transition.start_loc, transition.start_size).to_f64(),
                |f| f.rect,
            );
            let i = match known {
                Some(i) => i,
                None => {
                    let window = self.space.elements().find(|w| w.wl_surface().as_deref() == Some(surface));
                    let Some(window) = window.filter(|w| !reduced && !self.moves_with_a_sheet(w, surface)) else {
                        continue;
                    };
                    let mut mesh = Mesh::new((0.5, 0.5), from.size);
                    mesh.pin = 0.0;
                    self.jelly.windows.push(Jelly {
                        window: window.clone(),
                        surface: surface.clone(),
                        mesh,
                        held: false,
                        last_tick: None,
                        shot: None,
                        flight: None,
                    });
                    self.jelly.windows.len() - 1
                }
            };
            let top = if crate::state::window_uses_ssd(&self.jelly.windows[i].window) {
                crate::ssd::SSD_TITLEBAR_HEIGHT
            } else {
                0
            };
            let whole = Rectangle::new(
                target.loc - Point::from((0, top)),
                target.size + Size::from((0, top)),
            );
            let middle = whole.loc + Point::from((whole.size.w / 2, whole.size.h / 2));
            let zone = self.jelly.zones.iter().find(|(screen, _)| screen.contains(middle)).map(|(_, zone)| *zone);
            let jelly = &mut self.jelly.windows[i];
            let left = Rectangle::new(
                transition.start_loc - Point::from((0, top)),
                transition.start_size + Size::from((0, top)),
            );
            let touching = |rect| zone.map_or([false; 4], |zone| walls(rect, zone));
            let (leaving, reaching) = (touching(left), touching(whole));
            if known.is_none() {
                // Al salir de un borde se suelta poco a poco.
                if leaving == [true; 4] {
                    jelly.mesh.filled = 1.0;
                } else {
                    jelly.mesh.grip = leaving.map(|wall| f64::from(u8::from(wall)));
                }
            }
            if let Some(cursor) = self.last_pointer_location.filter(|_| transition.carried) {
                jelly.held = true;
                jelly.mesh.pin = 1.0;
                jelly.mesh.hold(
                    ((cursor.x - from.loc.x) / from.size.w.max(1.0), (cursor.y - from.loc.y) / from.size.h.max(1.0)),
                    from.size,
                );
            } else {
                jelly.mesh.take_off(leaving, reaching);
                jelly.mesh.pull(lead(from, target.to_f64()), target.size.to_f64());
            }
            jelly.flight = Some(Flight { target, rect: from });
        }
    }

    /// Avanza los muelles. `true` si hay que redibujar.
    pub fn tick_jelly(&mut self, now: Instant) -> bool {
        if self.desktop_dock_cfg.jelly_windows {
            self.jelly.zones = self
                .space
                .outputs()
                .filter_map(|o| Some((self.space.output_geometry(o)?, self.usable_zone_for_output(o))))
                .collect();
        }
        self.jelly_take_off();
        let was_moving = self.jelly.is_animating();
        self.tick_jelly_tiles(now);
        self.tick_jelly_overlays(now);
        if self.jelly.windows.is_empty() {
            return was_moving || self.jelly.is_animating();
        }
        let grabbed = self.seat.get_pointer().is_some_and(|p| p.is_grabbed());
        let strength = self.desktop_dock_cfg.jelly_strength();
        let enabled = self.desktop_dock_cfg.jelly_windows && !self.expose.active;
        let mut windows = std::mem::take(&mut self.jelly.windows);
        windows.retain_mut(|jelly| {
            let id = self.window_ids.get(&jelly.surface).copied();
            let loc = self.space.element_location(&jelly.window);
            let Some(loc) = loc.filter(|_| enabled && !self.stage.draws(id)) else { return false };
            let transition = self.snap_transitions.get(&jelly.surface);
            if transition.is_some_and(|t| t.centered_reveal) {
                return false;
            }
            jelly.held &= grabbed;
            // Tras estar quieta, el tiempo empieza a contar en este fotograma.
            let dt = jelly.last_tick.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f64());
            jelly.last_tick = Some(now);
            if let Some(flight) = &mut jelly.flight {
                // Al terminar, lo que falte hasta donde la ha dejado el cliente también lo dan los muelles.
                let rect = transition.map_or_else(
                    || Rectangle::new(loc, jelly.window.geometry().size).to_f64(),
                    |t| t.exact_geometry(now),
                );
                jelly.mesh.reshape(flight.rect, rect);
                jelly.mesh.land(transition.map_or(1.0, |t| t.progress(now)));
                flight.rect = rect;
            }
            if transition.is_none() {
                jelly.flight = None;
            }
            jelly.mesh.advance(dt, jelly.held, strength);
            if jelly.mesh.is_still() {
                jelly.mesh.rest();
                if jelly.flight.is_some() {
                    return true;
                }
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

/// Lo que lleva dibujado una ventana: cambia con cada búfer nuevo.
fn drawn(window: &Window) -> Vec<CommitCounter> {
    let mut commits = Vec::new();
    window.with_surfaces(|_, states| {
        if let Some(surface) = states.data_map.get::<RendererSurfaceStateUserData>() {
            if let Ok(surface) = surface.lock() {
                commits.push(surface.current_commit());
            }
        }
    });
    commits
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
    // La orden de encajar puede haber llegado después de avanzar los muelles de este fotograma.
    state.jelly_take_off();
    if !state.jelly.windows.iter().any(Jelly::is_moving) || !state.stage.painter.is_ready(renderer) {
        return painted;
    }
    let strength = state.desktop_dock_cfg.jelly_strength();
    let mut windows = std::mem::take(&mut state.jelly.windows);
    for jelly in windows.iter_mut().filter(|j| j.is_moving()) {
        let id = Id::from_wayland_resource(&jelly.surface);
        let Some((_, rect, active)) = places.iter().find(|(own, ..)| *own == id) else { continue };
        let Some(loc) = state.space.element_location(&jelly.window) else { continue };
        let size = jelly.window.geometry().size;
        let look = Look {
            commits: drawn(&jelly.window),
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
            .shape(jelly.size(), strength)
            .map(|(x, y)| [(x * canvas.scale) as f32, (y * canvas.scale) as f32]);
        // En vuelo, el rectángulo es el del instante en que se calcularon los muelles: si no, temblaría.
        let rect = match jelly.flight {
            Some(flight) => {
                let top = f64::from(if crate::state::window_uses_ssd(&jelly.window) {
                    crate::ssd::SSD_TITLEBAR_HEIGHT
                } else {
                    0
                });
                let whole = Rectangle::new(
                    flight.rect.loc - canvas.geo.loc.to_f64() - Point::from((0.0, top)),
                    flight.rect.size + Size::from((0.0, top)),
                );
                whole.to_physical(canvas.scale)
            }
            None => rect.to_f64(),
        };
        let quad = Quad::bent(shot, rect, points, *active, canvas.scale, canvas.radius);
        let quad = if jelly.flight.is_some() { quad.framed(shot, canvas.dark) } else { quad };
        // Una ventana maximizada no tiene sombra: se apaga al llegar y vuelve al salir.
        painted.quads.push((id, quad.shadowed(1.0 - jelly.mesh.filled as f32)));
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

    type Rect = Rectangle<i32, Logical>;

    const SCREEN: (i32, i32, i32, i32) = (0, 26, 1536, 760);

    fn rect((x, y, w, h): (i32, i32, i32, i32)) -> Rect {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    /// Vuela de `from` a `to` como en el escritorio y llama a `each` en cada fotograma, hasta que se para.
    fn fly(from: Rect, to: Rect, strength: f64, mut each: impl FnMut(f64, &Mesh, Rectangle<f64, Logical>)) {
        let start = Instant::now();
        let trip = crate::state::SnapTransition::new(
            from.loc,
            from.size,
            to.loc,
            to.size,
            crate::state::SNAP_TRANSITION_DURATION,
        );
        let start = start.max(trip.start_time);
        let mut mesh = Mesh::new((0.5, 0.5), from.size.to_f64());
        mesh.pin = 0.0;
        mesh.take_off(walls(from, rect(SCREEN)), walls(to, rect(SCREEN)));
        mesh.pull(lead(from.to_f64(), to.to_f64()), to.size.to_f64());
        let mut last = from.to_f64();
        for i in 1..600 {
            let time = f64::from(i) * FRAME;
            let now = start + std::time::Duration::from_secs_f64(time);
            let next = trip.exact_geometry(now);
            mesh.reshape(last, next);
            mesh.land(trip.progress(now));
            mesh.advance(FRAME, false, strength);
            last = next;
            if trip.progress(now) >= 1.0 && mesh.is_still() {
                return;
            }
            each(time, &mesh, next);
        }
        panic!("no se para");
    }

    const FLOATING: (i32, i32, i32, i32) = (286, 50, 940, 680);
    const LEFT_HALF: (i32, i32, i32, i32) = (0, 26, 768, 760);

    #[test]
    fn a_landed_window_stays_against_the_screen_and_bounces_on_its_free_side() {
        let landing = crate::state::SNAP_TRANSITION_DURATION.as_secs_f64() + FRAME;
        for strength in [0.0, SOFT, 1.0] {
            let (mut inside, mut outside) = (0.0_f64, 0.0_f64);
            fly(rect(FLOATING), rect(LEFT_HALF), strength, |time, mesh, now| {
                let shape = mesh.shape(now.size, strength);
                if time > landing {
                    for t in [0.0, 0.3, 0.7, 1.0] {
                        assert!(bend(&shape, (0.0, t)).0.abs() < 1e-6, "izquierda");
                        assert!(bend(&shape, (t, 0.0)).1.abs() < 1e-6, "arriba");
                        assert!(bend(&shape, (t, 1.0)).1.abs() < 1e-6, "abajo");
                    }
                }
                let side = bend(&shape, (1.0, 0.5)).0;
                inside = inside.min(side);
                outside = outside.max(side);
            });
            println!("intensidad {strength}: el lado libre va de {inside:.1} a {outside:.1}");
            assert!(outside > 5.0 && inside < -1.0, "{strength}: {inside} … {outside}");
        }
    }

    #[test]
    fn it_never_folds_while_snapping() {
        let trips = [
            (FLOATING, SCREEN),
            (SCREEN, FLOATING),
            (FLOATING, LEFT_HALF),
            (LEFT_HALF, FLOATING),
            ((-600, 380, 940, 680), LEFT_HALF),
            (LEFT_HALF, (768, 26, 768, 380)),
        ];
        for strength in [0.0, SOFT, 1.0] {
            for (from, to) in trips {
                fly(rect(from), rect(to), strength, |time, mesh, now| {
                    let shape = mesh.shape(now.size, strength);
                    let at = |u: f64, v: f64| {
                        let off = bend(&shape, (u, v));
                        (u * now.size.w + off.0, v * now.size.h + off.1)
                    };
                    for i in 0..10 {
                        for j in 0..=10 {
                            let (a, b) = (f64::from(i) / 10.0, f64::from(j) / 10.0);
                            assert!(at(a + 0.1, b).0 > at(a, b).0, "{strength} {from:?} → {to:?} en {time:.2}");
                            assert!(at(b, a + 0.1).1 > at(b, a).1, "{strength} {from:?} → {to:?} en {time:.2}");
                        }
                    }
                });
            }
        }
    }

    /// Cuánto se aparta el lado derecho en cada vaivén, después de llegar.
    fn swings(from: (i32, i32, i32, i32), to: (i32, i32, i32, i32), strength: f64) -> (Vec<f64>, f64) {
        let (mut peaks, mut end) = (Vec::<f64>::new(), 0.0);
        fly(rect(from), rect(to), strength, |time, mesh, now| {
            end = time;
            if time < 0.15 {
                return;
            }
            let x = bend(&mesh.shape(now.size, strength), (1.0, 0.5)).0;
            match peaks.last_mut() {
                Some(peak) if *peak * x > 0.0 => {
                    if x.abs() > peak.abs() {
                        *peak = x;
                    }
                }
                _ => peaks.push(x),
            }
        });
        peaks.retain(|x| x.abs() > 2.0);
        println!("{from:?} → {to:?} al {strength}: {peaks:.0?}, {end:.2} s");
        (peaks, end)
    }

    #[test]
    fn maximizing_stretches_and_bounces_and_restoring_trembles() {
        for strength in [0.0, SOFT, 1.0] {
            let (bounces, time) = swings(FLOATING, SCREEN, strength);
            assert!(bounces.len() >= 2 && time < 2.0, "maximizar: {bounces:?}, {time}");
            let (trembles, time) = swings(SCREEN, FLOATING, strength);
            assert!(trembles.len() >= 4 && time < 2.0, "restaurar: {trembles:?}, {time}");
        }
    }

    #[test]
    fn the_side_it_travels_to_goes_first() {
        let to_left = lead(rect(FLOATING).to_f64(), rect((0, 50, 940, 680)).to_f64());
        assert_eq!(to_left, (0.0, 0.5));
        let grow = lead(rect((100, 100, 400, 400)).to_f64(), rect((50, 50, 500, 500)).to_f64());
        assert_eq!(grow, (0.5, 0.5));
        assert_eq!(walls(rect(LEFT_HALF), rect(SCREEN)), [true, false, true, true]);
    }
}

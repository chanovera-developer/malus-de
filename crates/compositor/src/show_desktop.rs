//! Mostrar el escritorio como macOS: las ventanas no se minimizan, se apartan.
//!
//! Cada una sale por el borde que tiene más cerca, a su tamaño real, y deja asomar una tira. Un
//! marco oscuro recorre el borde de la pantalla. Todo está medido sobre una grabación de macOS
//! a 2880×1800.
//!
//! Las ventanas siguen en su sitio en `Space`: solo cambia dónde se dibujan, así que nada de lo que
//! depende de su posición (pantalla, espacio, mosaico, lo que se guarda al salir) se entera.

use std::collections::HashMap;
use std::time::Instant;

use smithay::backend::renderer::gles::{GlesError, GlesFrame, GlesTexture};
use smithay::backend::renderer::{Color32F, Texture};
use smithay::input::pointer::MotionEvent;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::{Logical, Physical, Point, Rectangle, Size, Transform, SERIAL_COUNTER};
use smithay::wayland::seat::WaylandFocus;

use crate::state::MalusState;

/// Lo que asoma de cada ventana.
const PEEK: i32 = 12;
/// Grosor del marco. Arriba ocupa el alto de la barra de menús.
const FRAME: i32 = 16;
const FRAME_ALPHA: f32 = 0.24;
/// Duración del fundido del marco, en segundos.
const FRAME_FADE: f32 = 0.10;
/// Recorrido a partir del cual aparece el marco.
const FRAME_FROM: f64 = 0.72;
/// Frecuencia del muelle, sin rebote (rad/s): el 95 % del recorrido en 0,19 s.
const OMEGA: f64 = 25.0;
/// Diferencia de márgenes que se considera un empate al elegir el borde.
const TIE: i32 = 8;

/// Cuánto hay que separar o juntar los dedos para el recorrido completo.
const SPREAD_SPAN: f64 = 0.6;
const PINCH_SPAN: f64 = 0.45;
/// Parte del recorrido que confirma el gesto al soltar.
const GESTURE_COMMIT: f64 = 0.3;

#[derive(Debug, Clone, PartialEq)]
struct Slide {
    output: String,
    vector: Point<i32, Logical>,
}

/// Dónde se dibuja una ventana en una pantalla.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Placement {
    /// Desplazada esto desde su sitio (cero si no participa).
    At(Point<f64, Logical>),
    /// Apartada en otra pantalla: aquí no asoma, aunque la vecina empiece donde acaba la suya.
    Elsewhere,
}

/// El marco oscuro de una pantalla, en píxeles físicos.
pub struct EdgeFrame {
    /// Las cuatro franjas, sin solaparse.
    bands: [Rectangle<i32, Physical>; 4],
    /// El hueco que dejan.
    inner: Rectangle<i32, Physical>,
    alpha: f32,
}

impl EdgeFrame {
    /// Las cuatro esquinas del hueco, en el orden de `create_squircle_corner_textures`.
    fn corners(&self, radius: i32) -> [Rectangle<i32, Physical>; 4] {
        let (x, y) = (self.inner.loc.x, self.inner.loc.y);
        let right = x + self.inner.size.w - radius;
        let bottom = y + self.inner.size.h - radius;
        [(x, y), (right, y), (x, bottom), (right, bottom)]
            .map(|loc| Rectangle::new(loc.into(), (radius, radius).into()))
    }

    /// `corners` son las esquinas squircle de la pantalla: el hueco lleva siempre su mismo radio, y sin
    /// ellas queda recto.
    pub fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        corners: Option<&[GlesTexture; 4]>,
    ) -> Result<(), GlesError> {
        let color = Color32F::new(0.0, 0.0, 0.0, self.alpha);
        for band in self.bands {
            frame.draw_solid(band, &[Rectangle::from_size(band.size)], color)?;
        }
        let Some(textures) = corners else { return Ok(()) };
        for (texture, rect) in textures.iter().zip(self.corners(textures[0].size().w)) {
            frame.render_texture_from_to(
                texture,
                Rectangle::from_size(texture.size()).to_f64(),
                rect,
                &[Rectangle::from_size(rect.size)],
                &[],
                Transform::Normal,
                self.alpha,
                None,
                &[],
            )?;
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct ShowDesktop {
    slides: HashMap<u64, Slide>,
    /// Alto de la barra de menús de cada pantalla. Se guarda al empezar: al dibujar no se puede pedir la
    /// zona útil, porque el mapa de capas está tomado.
    bars: HashMap<String, i32>,
    open: bool,
    /// Los dedos mueven las ventanas: el muelle espera.
    scrubbing: bool,
    /// 0, en su sitio; 1, apartadas.
    position: f64,
    velocity: f64,
    frame: f32,
    last_tick: Option<Instant>,
    /// Ventana que tenía el teclado al apartarlas con el gesto o un atajo.
    restore_focus: Option<WlSurface>,
}

impl ShowDesktop {
    /// El escritorio está a la vista, o de camino.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Alguna ventana se dibuja fuera de su sitio.
    pub fn is_active(&self) -> bool {
        !self.slides.is_empty()
    }

    pub fn is_animating(&self) -> bool {
        let target = if self.open { 1.0 } else { 0.0 };
        self.is_active() && (self.scrubbing || self.position != target || self.frame != self.frame_goal())
    }

    pub fn moves(&self, window_id: u64) -> bool {
        self.slides.contains_key(&window_id)
    }

    pub fn placement(&self, window_id: Option<u64>, output: &str) -> Placement {
        match window_id.and_then(|id| self.slides.get(&id)) {
            None => Placement::At(Point::default()),
            Some(slide) if slide.output == output => {
                Placement::At(slide.vector.to_f64().upscale(self.position))
            }
            Some(_) => Placement::Elsewhere,
        }
    }

    fn frame_goal(&self) -> f32 {
        if (self.open || self.scrubbing) && self.position > FRAME_FROM { 1.0 } else { 0.0 }
    }

    /// El marco de una pantalla, si se ve.
    pub fn edge_frame(
        &self,
        output: &str,
        screen: Size<i32, Physical>,
        scale: f64,
    ) -> Option<EdgeFrame> {
        if self.frame <= 0.0 {
            return None;
        }
        let bar = self.bars.get(output).copied().unwrap_or(0);
        let px = |v: i32| (v as f64 * scale).round() as i32;
        let (side, top) = (px(FRAME), px(if bar > 0 { bar } else { FRAME }));
        let middle = (screen.h - top - side).max(0);
        let bands = [
            Rectangle::new((0, 0).into(), (screen.w, top).into()),
            Rectangle::new((0, screen.h - side).into(), (screen.w, side).into()),
            Rectangle::new((0, top).into(), (side, middle).into()),
            Rectangle::new((screen.w - side, top).into(), (side, middle).into()),
        ];
        let inner = Rectangle::new((side, top).into(), ((screen.w - 2 * side).max(0), middle).into());
        Some(EdgeFrame { bands, inner, alpha: FRAME_ALPHA * self.frame })
    }

    fn start(&mut self, slides: HashMap<u64, Slide>, bars: HashMap<String, i32>) {
        self.slides = slides;
        self.bars = bars;
        self.last_tick = None;
    }

    fn scrub(&mut self, position: f64, now: Instant) {
        let position = position.clamp(0.0, 1.0);
        if let Some(last) = self.last_tick {
            let dt = now.saturating_duration_since(last).as_secs_f64();
            if dt > 0.0005 {
                self.velocity = ((position - self.position) / dt).clamp(-12.0, 12.0);
            }
        }
        self.scrubbing = true;
        self.position = position;
    }

    fn settle(&mut self, open: bool) {
        self.open = open;
        self.scrubbing = false;
    }

    /// Devuelve las ventanas a su sitio sin animación.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Avanza hasta `now`. `true` si hay que repintar.
    fn advance(&mut self, now: Instant) -> bool {
        if !self.is_animating() {
            self.last_tick = None;
            return false;
        }
        let dt = self.last_tick.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f64());
        self.last_tick = Some(now);

        let target = if self.open { 1.0 } else { 0.0 };
        if !self.scrubbing && crate::state::is_reduced_motion() {
            self.position = target;
            self.velocity = 0.0;
            self.frame = self.frame_goal();
            if !self.open {
                self.clear();
            }
            return true;
        }
        if !self.scrubbing {
            // Muelle con amortiguación crítica, resuelto de forma exacta: no depende de los fotogramas.
            let a = self.position - target;
            let b = self.velocity + OMEGA * a;
            let decay = (-OMEGA * dt).exp();
            self.position = target + (a + b * dt) * decay;
            self.velocity = (b - OMEGA * (a + b * dt)) * decay;
            if (self.position - target).abs() < 0.0003 && self.velocity.abs() < 0.02 {
                self.position = target;
                self.velocity = 0.0;
            }
        }
        let step = dt as f32 / FRAME_FADE;
        self.frame = if self.frame_goal() > self.frame {
            (self.frame + step).min(1.0)
        } else {
            (self.frame - step).max(self.frame_goal())
        };
        if !self.open && !self.scrubbing && self.position == 0.0 && self.frame == 0.0 {
            self.clear();
        }
        true
    }
}

/// Desplazamiento que saca `window` por el borde que tiene más cerca, salvo el de arriba, que es el de
/// la barra de menús. `zone` es la pantalla sin la barra ni el Dock.
fn exit_vector(
    window: Rectangle<i32, Logical>,
    zone: Rectangle<i32, Logical>,
    output: Rectangle<i32, Logical>,
) -> Point<i32, Logical> {
    let right_of = |r: Rectangle<i32, Logical>| r.loc.x + r.size.w;
    let bottom_of = |r: Rectangle<i32, Logical>| r.loc.y + r.size.h;
    let left_gap = window.loc.x - zone.loc.x;
    let right_gap = right_of(zone) - right_of(window);
    let bottom_gap = bottom_of(zone) - bottom_of(window);

    // Una ventana centrada o maximizada, con los lados empatados, sale por abajo.
    let down = bottom_gap < left_gap.min(right_gap) - TIE || (left_gap - right_gap).abs() <= TIE;
    if down {
        (0, bottom_of(output) - PEEK - window.loc.y).into()
    } else if left_gap < right_gap {
        (output.loc.x + PEEK - right_of(window), 0).into()
    } else {
        (right_of(output) - PEEK - window.loc.x, 0).into()
    }
}

impl MalusState {
    /// Aparta las ventanas para ver el escritorio, o las devuelve a su sitio.
    pub fn toggle_show_desktop(&mut self) {
        if self.show_desktop.is_open() {
            self.hide_desktop();
        } else if self.prepare_show_desktop() {
            self.settle_show_desktop(true);
        }
    }

    /// Devuelve las ventanas a su sitio.
    pub fn hide_desktop(&mut self) {
        if self.show_desktop.is_open() {
            self.settle_show_desktop(false);
        }
    }

    /// Calcula por dónde sale cada ventana. `false` si no hay ninguna o no es el momento.
    fn prepare_show_desktop(&mut self) -> bool {
        if self.is_session_locked()
            || self.expose.active
            || self.app_switcher.is_active
            || self.pending_workspace_switch.is_some()
            || self.workspace_transition.is_some()
            || self.ssd.grab_active
        {
            return false;
        }
        // Volviendo todavía: se retoma con las mismas salidas.
        if self.show_desktop.is_active() {
            return true;
        }
        let windows: Vec<_> = self.space.elements().cloned().collect();
        let mut own = HashMap::new();
        for window in &windows {
            let Some(surface) = window.wl_surface().map(|s| s.into_owned()) else { continue };
            let Some(output) = self.origin_output_for_window(window) else { continue };
            let Some(geo) = self.space.output_geometry(&output) else { continue };
            let Some(rect) = self.window_frame_rect(window) else { continue };
            let zone = self.usable_zone_for_output(&output);
            let slide = Slide { output: output.name(), vector: exit_vector(rect, zone, geo) };
            own.insert(surface, slide);
        }
        // Los diálogos y las hojas acompañan a su ventana.
        let mut slides = HashMap::new();
        for window in &windows {
            let Some(surface) = window.wl_surface().map(|s| s.into_owned()) else { continue };
            let mut root = surface.clone();
            for _ in 0..8 {
                let parent = self
                    .sheet_parents
                    .get(&root)
                    .cloned()
                    .or_else(|| self.window_for_surface(&root)?.toplevel()?.parent());
                match parent {
                    Some(p) if own.contains_key(&p) => root = p,
                    _ => break,
                }
            }
            if let Some(slide) = own.get(&root).cloned() {
                slides.insert(self.get_or_assign_window_id(&surface), slide);
            }
        }
        if slides.is_empty() {
            return false;
        }
        let bars = self
            .space
            .outputs()
            .filter_map(|o| {
                let top = self.space.output_geometry(o)?.loc.y;
                Some((o.name(), self.usable_zone_for_output(o).loc.y - top))
            })
            .collect();
        self.show_desktop.start(slides, bars);
        true
    }

    fn settle_show_desktop(&mut self, open: bool) {
        let was_open = self.show_desktop.is_open();
        self.show_desktop.settle(open);
        let focused = self.seat.get_keyboard().and_then(|k| k.current_focus());
        if open && !was_open {
            // Con el escritorio a la vista ninguna ventana tiene el teclado. Así, además, activar una
            // es siempre un cambio de foco y las trae de vuelta.
            if let Some(surface) = focused.filter(|s| self.surface_is_moved_aside(s)) {
                let desktop = self.desktop_icons_focus_surface();
                self.set_keyboard_focus_with_sync(desktop, SERIAL_COUNTER.next_serial());
                self.notify_active_app(None);
                self.show_desktop.restore_focus = Some(surface);
            }
        } else if !open {
            let on_window = focused.is_some_and(|s| self.window_for_surface(&s).is_some());
            if let Some(surface) = self.show_desktop.restore_focus.take() {
                if !on_window && surface.is_alive() && self.window_for_surface(&surface).is_some() {
                    self.set_keyboard_focus_with_sync(Some(surface.clone()), SERIAL_COUNTER.next_serial());
                    self.notify_active_app(Some(&surface));
                }
            }
        }
        self.retarget_still_pointer();
        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
    }

    /// Con el puntero quieto nadie le diría que ya no tiene una ventana debajo, o que vuelve a tenerla.
    pub(crate) fn retarget_still_pointer(&mut self) {
        let Some(pointer) = self.seat.get_pointer().filter(|p| !p.is_grabbed()) else {
            return;
        };
        let location = pointer.current_location();
        let (under, ..) = crate::backend::drm::resolve_target_under(self, location);
        let event = MotionEvent {
            location,
            serial: SERIAL_COUNTER.next_serial(),
            time: crate::desktop_on_demand::monotonic_msec(),
        };
        pointer.motion(self, under, &event);
        pointer.frame(self);
    }

    fn surface_is_moved_aside(&self, surface: &WlSurface) -> bool {
        self.window_for_surface(surface)
            .and_then(|w| w.wl_surface().and_then(|s| self.window_ids.get(s.as_ref()).copied()))
            .is_some_and(|id| self.show_desktop.moves(id))
    }

    /// Rectángulo de una ventana en su sitio, con la barra de título si la dibuja el compositor.
    pub(crate) fn window_frame_rect(&self, window: &smithay::desktop::Window) -> Option<Rectangle<i32, Logical>> {
        let loc = self.space.element_location(window)?;
        let size = window.geometry().size;
        let bar = if crate::state::window_uses_ssd(window) { crate::ssd::SSD_TITLEBAR_HEIGHT } else { 0 };
        Some(Rectangle::new((loc.x, loc.y - bar).into(), (size.w, size.h + bar).into()))
    }

    /// Avanza la animación y devuelve las ventanas si se activa o se abre una. `true` si hay que repintar.
    pub fn tick_show_desktop(&mut self, now: Instant) -> bool {
        if !self.show_desktop.is_active() {
            return false;
        }
        let lost_output = {
            let names: Vec<String> = self.space.outputs().map(|o| o.name()).collect();
            self.show_desktop.slides.values().any(|s| !names.contains(&s.output))
        };
        if lost_output || self.is_session_locked() {
            self.show_desktop.clear();
            return true;
        }
        if self.show_desktop.is_open() && !self.show_desktop.scrubbing {
            let focused = self.seat.get_keyboard().and_then(|k| k.current_focus());
            let activated = focused.is_some_and(|s| self.surface_is_moved_aside(&s));
            // Quick Look se abre desde los iconos del escritorio: no lo tapa.
            let opened = self.space.elements().any(|w| {
                !crate::state::is_quicklook_window(w)
                    && w.wl_surface().is_some_and(|s| {
                        !self.window_ids.get(s.as_ref()).is_some_and(|&id| self.show_desktop.moves(id))
                    })
            });
            if activated || opened {
                self.hide_desktop();
            }
        }
        self.show_desktop.advance(now)
    }

    /// En este punto se ve el escritorio, aunque en `Space` haya una ventana.
    pub fn desktop_shown_at(&self, point: Point<f64, Logical>) -> bool {
        (self.show_desktop.is_open() || self.gallery_windows.is_hidden())
            && !self.space.elements().any(|w| {
                let away = w.wl_surface().is_some_and(|s| {
                    self.gallery_windows.hides(s.as_ref())
                        || self
                            .window_ids
                            .get(s.as_ref())
                            .is_some_and(|&id| self.show_desktop.is_open() && self.show_desktop.moves(id))
                });
                !away
                    && self.window_frame_rect(w).is_some_and(|mut r| {
                        // Incluye la franja exterior desde la que se redimensiona.
                        r.loc -= (8, 8).into();
                        r.size += (16, 16).into();
                        r.to_f64().contains(point)
                    })
            })
    }

    /// `Space::element_under`, salvo donde las ventanas están apartadas.
    pub fn window_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(&smithay::desktop::Window, Point<i32, Logical>)> {
        if self.desktop_shown_at(point) {
            return None;
        }
        self.space.element_under(point)
    }

    /// Borde de ventana bajo el puntero desde el que se redimensiona.
    pub fn window_resize_edge_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(
        smithay::desktop::Window,
        smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge,
        Point<i32, Logical>,
    )> {
        if self.desktop_shown_at(point) {
            return None;
        }
        crate::grabs::find_window_resize_edge_under(&self.space, point, 8.0, self.ssd.buttons_right)
    }

    /// Un clic en la tira de una ventana apartada las trae de vuelta.
    pub fn handle_show_desktop_press(&mut self, point: Point<f64, Logical>) -> bool {
        if !self.show_desktop.is_open() || self.is_session_locked() {
            return false;
        }
        let Some(output) = self
            .space
            .outputs()
            .find(|o| self.space.output_geometry(o).is_some_and(|g| g.to_f64().contains(point)))
            .map(|o| o.name())
        else {
            return false;
        };
        let on_strip = self.space.elements().any(|w| {
            let Some(id) = w.wl_surface().and_then(|s| self.window_ids.get(s.as_ref()).copied()) else {
                return false;
            };
            let Placement::At(offset) = self.show_desktop.placement(Some(id), &output) else {
                return false;
            };
            self.show_desktop.moves(id)
                && self.window_frame_rect(w).is_some_and(|r| r.to_f64().contains(point - offset))
        });
        if on_strip {
            self.hide_desktop();
        }
        on_strip
    }

    /// Las ventanas siguen a los dedos: separarlos las aparta y juntarlos las devuelve. `true` si el
    /// gesto es de mostrar el escritorio.
    pub(crate) fn scrub_show_desktop(&mut self, was_open: bool, scale: f64) -> bool {
        if was_open {
            if !self.show_desktop.scrubbing && (scale > 0.96 || !self.show_desktop.is_open()) {
                return false;
            }
            self.show_desktop.scrub(1.0 - (1.0 - scale) / PINCH_SPAN, Instant::now());
        } else {
            if !self.show_desktop.scrubbing && (scale < 1.04 || !self.prepare_show_desktop()) {
                return false;
            }
            self.show_desktop.scrub((scale - 1.0) / SPREAD_SPAN, Instant::now());
        }
        true
    }

    /// Al soltar, termina el recorrido o vuelve atrás.
    pub(crate) fn finish_show_desktop_scrub(&mut self, was_open: bool, cancelled: bool) {
        if !self.show_desktop.scrubbing {
            return;
        }
        let position = self.show_desktop.position;
        let open = if cancelled {
            was_open
        } else if was_open {
            position > 1.0 - GESTURE_COMMIT
        } else {
            position >= GESTURE_COMMIT
        };
        self.settle_show_desktop(open);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    fn one_window() -> ShowDesktop {
        let mut desk = ShowDesktop::default();
        desk.start(
            HashMap::from([(7, Slide { output: "DP-1".into(), vector: (-1000, 0).into() })]),
            HashMap::from([("DP-1".into(), 32)]),
        );
        desk
    }

    /// Las tres ventanas de la grabación: Finder, WhatsApp y Ajustes, en una pantalla de 1440×900.
    #[test]
    fn windows_leave_by_the_edge_macos_picks() {
        let (output, zone) = (rect(0, 0, 1440, 900), rect(0, 33, 1440, 792));
        let finder = rect(68, 88, 920, 627);
        assert_eq!(exit_vector(finder, zone, output), (12 - 988, 0).into());
        let whatsapp = rect(365, 88, 1000, 627);
        assert_eq!(exit_vector(whatsapp, zone, output), (1428 - 365, 0).into());
        let settings = rect(287, 30, 862, 780);
        assert_eq!(exit_vector(settings, zone, output), (0, 888 - 30).into());
    }

    #[test]
    fn maximized_goes_down_and_tiled_goes_to_its_side() {
        let (output, zone) = (rect(2510, 0, 2194, 1234), rect(2510, 36, 2194, 1198));
        assert_eq!(exit_vector(zone, zone, output), (0, 1234 - PEEK - 36).into());
        let left = rect(2510, 36, 1097, 1198);
        assert_eq!(exit_vector(left, zone, output), (PEEK - 1097, 0).into());
        let right = rect(2510 + 1097, 36, 1097, 1198);
        assert_eq!(exit_vector(right, zone, output), (1097 - PEEK, 0).into());
    }

    #[test]
    fn spring_follows_the_recording_and_comes_back() {
        let t0 = Instant::now();
        let mut desk = one_window();
        assert!(!desk.is_animating());
        desk.settle(true);
        assert!(desk.advance(t0));
        let mut previous = 0.0;
        // Borde del Finder en la grabación (px desde el final, de 2064), a partir de los 87 ms.
        for (ms, left) in [(87, 744.0), (120, 409.0), (153, 214.0), (187, 109.0), (220, 54.0), (253, 26.0)] {
            desk.advance(t0 + Duration::from_millis(ms));
            assert!((desk.position - (1.0 - left / 2064.0)).abs() < 0.012, "{ms} ms: {}", desk.position);
            assert!(desk.position > previous, "sin rebote");
            previous = desk.position;
        }
        assert_eq!(desk.frame, 1.0);
        desk.advance(t0 + Duration::from_secs(2));
        assert!(!desk.is_animating() && desk.is_open());
        assert_eq!(desk.placement(Some(7), "DP-1"), Placement::At((-1000.0, 0.0).into()));
        assert!(!desk.advance(t0 + Duration::from_secs(3)), "quieto no repinta");

        desk.settle(false);
        let t1 = t0 + Duration::from_secs(4);
        assert!(desk.advance(t1) && desk.advance(t1 + Duration::from_millis(100)));
        assert!(desk.position < 0.35 && desk.position > 0.2);
        assert!(desk.advance(t1 + Duration::from_secs(2)));
        assert!(!desk.is_active() && !desk.is_animating());
    }

    #[test]
    fn moved_windows_only_show_on_their_own_screen() {
        let mut desk = one_window();
        desk.position = 0.5;
        assert_eq!(desk.placement(Some(7), "DP-1"), Placement::At((-500.0, 0.0).into()));
        assert_eq!(desk.placement(Some(7), "HDMI-A-1"), Placement::Elsewhere);
        assert_eq!(desk.placement(Some(8), "HDMI-A-1"), Placement::At((0.0, 0.0).into()));
        assert_eq!(desk.placement(None, "DP-1"), Placement::At((0.0, 0.0).into()));
    }

    #[test]
    fn fingers_drive_the_windows_and_the_spring_finishes() {
        let t0 = Instant::now();
        let mut desk = one_window();
        desk.scrub(0.2, t0);
        desk.advance(t0);
        desk.scrub(0.4, t0 + Duration::from_millis(40));
        assert_eq!(desk.position, 0.4);
        assert!((desk.velocity - 5.0).abs() < 0.01);
        desk.advance(t0 + Duration::from_millis(50));
        assert_eq!(desk.position, 0.4, "el muelle espera a los dedos");
        desk.settle(true);
        desk.advance(t0 + Duration::from_millis(66));
        assert!(desk.position > 0.45, "sigue con la velocidad de los dedos");
    }

    #[test]
    fn frame_covers_the_edges_without_overlapping() {
        let mut desk = one_window();
        assert!(desk.edge_frame("DP-1", (2880, 1800).into(), 2.0).is_none());
        desk.frame = 1.0;
        let edge = desk.edge_frame("DP-1", (2880, 1800).into(), 2.0).unwrap();
        let bands = edge.bands;
        assert_eq!(edge.alpha, FRAME_ALPHA);
        assert_eq!(bands[2], Rectangle::new((0, 64).into(), (32, 1704).into()));
        // Sin barra de menús, el mismo grosor en los cuatro lados.
        let plain = desk.edge_frame("HDMI-A-1", (1920, 1080).into(), 1.0).unwrap().bands;
        assert_eq!((plain[0].size.h, plain[1].size.h), (FRAME, FRAME));
        for (i, a) in bands.iter().enumerate() {
            assert!(bands[i + 1..].iter().all(|b| !a.overlaps(*b)));
        }
        // Las esquinas van pegadas a las franjas por dentro: si se pisaran, se oscurecerían dos veces.
        let corners = edge.corners(64);
        assert_eq!(corners[0].loc, (32, 64).into());
        assert_eq!(corners[3].loc + corners[3].size, (2848, 1768).into());
        assert!(corners.iter().all(|c| bands.iter().all(|b| !c.overlaps(*b))));
    }

    /// Dibujado de verdad: el hueco lleva el radio de la pantalla, con un solo tono en todo el marco.
    #[test]
    #[ignore = "necesita una gráfica"]
    fn frame_follows_the_screen_radius() {
        use smithay::backend::allocator::{gbm::GbmDevice, Fourcc};
        use smithay::backend::egl::{EGLContext, EGLDisplay};
        use smithay::backend::renderer::gles::GlesRenderer;
        use smithay::backend::renderer::{Bind, ExportMem, Frame, Offscreen, Renderer};

        let node = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128").unwrap();
        let display = unsafe { EGLDisplay::new(GbmDevice::new(node).unwrap()) }.unwrap();
        let mut renderer = unsafe { GlesRenderer::new(EGLContext::new(&display).unwrap()) }.unwrap();
        let screen: Size<i32, Physical> = (800, 600).into();
        let mut desk = one_window();
        desk.frame = 1.0;
        let edge = desk.edge_frame("DP-1", screen, 2.0).unwrap();
        let (inner, dark) = (edge.inner, 1.0 - FRAME_ALPHA);
        for radius in [0, 24, 64, 96] {
            let corners = (radius > 0)
                .then(|| crate::backend::drm::create_squircle_corner_textures(&mut renderer, radius).unwrap());
            let mut target: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, (800, 600).into()).unwrap();
            let mut bound = renderer.bind(&mut target).unwrap();
            let mut frame = renderer.render(&mut bound, screen, Transform::Normal).unwrap();
            frame.clear(Color32F::new(1.0, 1.0, 1.0, 1.0), &[Rectangle::from_size(screen)]).unwrap();
            edge.draw(&mut frame, corners.as_ref()).unwrap();
            let _ = frame.finish().unwrap();
            let copy = renderer
                .copy_framebuffer(&bound, Rectangle::from_size((800, 600).into()), Fourcc::Abgr8888)
                .unwrap();
            let px = renderer.map_texture(&copy).unwrap();
            let r = f64::from(radius);
            for y in 0..600 {
                for x in 0..800 {
                    let got = f32::from(px[(y * 800 + x) as usize * 4]) / 255.0;
                    let (cx, cy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                    // Cuánto se sale del hueco, medido desde el centro de la esquina.
                    let (left, top) = (f64::from(inner.loc.x), f64::from(inner.loc.y));
                    let dx = (left + r - cx).max(cx - left - f64::from(inner.size.w) + r).max(0.0);
                    let dy = (top + r - cy).max(cy - top - f64::from(inner.size.h) + r).max(0.0);
                    let out = if dx.max(dy) == 0.0 { -1.0 } else { (dx.powf(4.2) + dy.powf(4.2)).powf(1.0 / 4.2) - r };
                    let want = 1.0 - (out + 0.5).clamp(0.0, 1.0) as f32 * (1.0 - dark);
                    assert!((got - want).abs() < 0.01, "radio {radius}, ({x}, {y}): {got} y no {want}");
                }
            }
        }
    }
}

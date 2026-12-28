//! «Editar controles» deja el escritorio despejado, como en macOS: las ventanas de su pantalla se
//! desvanecen al abrirse la galería y vuelven al cerrarse. Las de las demás pantallas no se tocan.
//!
//! Siguen en su sitio en `Space`: solo dejan de dibujarse y de recibir el puntero. Si se activa una de
//! ellas, o se abre otra, la galería se cierra y vuelven todas.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::seat::WaylandFocus;

use crate::state::MalusState;

const FADE_OUT: Duration = Duration::from_millis(180);
const FADE_IN: Duration = Duration::from_millis(200);
/// Lo que esperan a que la galería se encoja: si volvieran a la vez, taparían su cierre.
const AFTER_GALLERY: Duration = Duration::from_millis(malus_de_common::ipc::GALLERY_CLOSE_MS * 7 / 10);

#[derive(Debug)]
struct Fade {
    from: f32,
    /// Puede estar por llegar: hasta entonces, la opacidad de partida.
    start: Instant,
}

#[derive(Debug, Default)]
pub struct GalleryWindows {
    hidden: bool,
    fade: Option<Fade>,
    /// La pantalla de la galería y sus ventanas, hasta que terminan de volver.
    output: String,
    windows: HashSet<WlSurface>,
    /// Las que había al ocultarlas: una nueva las trae de vuelta.
    known: HashSet<WlSurface>,
    /// Quién tenía el teclado en el último fotograma.
    focus: Option<WlSurface>,
}

impl GalleryWindows {
    /// Las ventanas están ocultas, o de camino.
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// `window` está oculta, o de camino.
    pub fn hides(&self, window: &WlSurface) -> bool {
        self.hidden && self.windows.contains(window)
    }

    /// Las de la pantalla `output` están ocultas, o de camino.
    pub fn hides_output(&self, output: &str) -> bool {
        self.hidden && self.output == output
    }

    /// Opacidad de una ventana.
    pub fn window_alpha(&self, window: &WlSurface, now: Instant) -> f32 {
        if self.windows.contains(window) { self.alpha(now) } else { 1.0 }
    }

    /// Opacidad de la franja del Organizador visual de la pantalla `output`.
    pub fn output_alpha(&self, output: &str, now: Instant) -> f32 {
        if self.output == output { self.alpha(now) } else { 1.0 }
    }

    /// Alguna ventana no se ve del todo.
    pub fn is_active(&self) -> bool {
        self.hidden || self.fade.is_some()
    }

    pub fn is_animating(&self) -> bool {
        self.fade.is_some()
    }

    /// Opacidad de las que se esconden.
    fn alpha(&self, now: Instant) -> f32 {
        let (goal, length) = if self.hidden { (0.0, FADE_OUT) } else { (1.0, FADE_IN) };
        let Some(fade) = &self.fade else { return goal };
        let t = crate::quicklook_zoom::progress(fade.start, now, length) as f32;
        fade.from + (goal - fade.from) * t * t * (3.0 - 2.0 * t)
    }

    fn turn(&mut self, hidden: bool, now: Instant, wait: Duration) {
        if self.hidden != hidden {
            self.fade = Some(Fade { from: self.alpha(now), start: now + wait });
            self.hidden = hidden;
        }
    }

    /// Termina el fundido si ya toca. `true` si hay que repintar.
    fn advance(&mut self, now: Instant) -> bool {
        let Some(fade) = &self.fade else { return false };
        let length = if self.hidden { FADE_OUT } else { FADE_IN };
        if now.saturating_duration_since(fade.start) >= length {
            self.fade = None;
            if !self.hidden {
                self.windows.clear();
                self.output.clear();
            }
        }
        true
    }
}

impl MalusState {
    fn keyboard_surface(&self) -> Option<WlSurface> {
        self.seat.get_keyboard().and_then(|k| k.current_focus())
    }

    /// Desvanece las ventanas de la pantalla `output`: la galería empieza a verse en ella.
    pub fn hide_windows_for_gallery(&mut self, output: &str, now: Instant) {
        self.gallery_windows.windows = self
            .space
            .elements()
            .filter(|w| self.origin_output_for_window(w).is_some_and(|o| o.name() == output))
            .filter_map(|w| w.wl_surface().map(|s| s.into_owned()))
            .collect();
        self.gallery_windows.output = output.to_string();
        self.gallery_windows.known =
            self.space.elements().filter_map(|w| w.wl_surface().map(|s| s.into_owned())).collect();
        self.gallery_windows.focus = self.keyboard_surface();
        self.gallery_windows.turn(true, now, Duration::ZERO);
    }

    /// Devuelve las ventanas a la vista cuando la galería, que empieza a cerrarse, casi ha salido.
    pub fn show_windows_after_gallery(&mut self, now: Instant) {
        self.bring_windows_back(now, AFTER_GALLERY);
    }

    /// Se activa una app con la galería a la vista: la barra la cierra y las ventanas vuelven.
    pub fn end_control_gallery(&mut self, now: Instant) {
        if self.gallery_windows.is_hidden() {
            self.ipc_broadcaster.broadcast(&malus_de_common::ipc::IpcMessage::EndControlCenterEditing);
            // Mission Control las necesita ya.
            let wait = if self.expose.active { Duration::ZERO } else { AFTER_GALLERY };
            self.bring_windows_back(now, wait);
        }
    }

    /// Clic en el fondo. Con una galería a la vista, o mientras se va, el clic solo la cierra: no aparta las ventanas.
    pub fn click_desktop(&mut self) {
        if !self.gallery_windows.is_active() {
            self.toggle_show_desktop();
        }
    }

    fn bring_windows_back(&mut self, now: Instant, wait: Duration) {
        self.gallery_windows.turn(false, now, wait);
        self.gallery_windows.known.clear();
        self.gallery_windows.focus = None;
    }

    /// Avanza el fundido y cierra la galería si se activa una de sus ventanas o se abre otra. `true` si hay que repintar.
    pub fn tick_gallery_windows(&mut self, now: Instant) -> bool {
        if !self.gallery_windows.is_active() {
            return false;
        }
        if self.gallery_windows.is_hidden() {
            let opened = self
                .space
                .elements()
                .any(|w| w.wl_surface().is_some_and(|s| !self.gallery_windows.known.contains(s.as_ref())));
            let focus = self.keyboard_surface();
            let activated = focus != self.gallery_windows.focus
                && focus
                    .as_ref()
                    .and_then(|s| self.window_for_surface(s)?.wl_surface().map(|s| s.into_owned()))
                    .is_some_and(|s| self.gallery_windows.hides(&s));
            self.gallery_windows.focus = focus;
            if opened || activated || self.expose.active || self.is_session_locked() {
                self.end_control_gallery(now);
            }
        }
        self.gallery_windows.advance(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_fade_out_and_come_back() {
        let t0 = Instant::now();
        let mut w = GalleryWindows::default();
        assert_eq!(w.alpha(t0), 1.0);
        assert!(!w.is_active());

        w.turn(true, t0, Duration::ZERO);
        assert_eq!(w.alpha(t0), 1.0);
        assert!((w.alpha(t0 + FADE_OUT / 2) - 0.5).abs() < 1e-3);
        assert!(w.advance(t0 + FADE_OUT));
        assert_eq!(w.alpha(t0 + FADE_OUT), 0.0);
        assert!(w.is_active() && !w.is_animating());
        // Ocultas y quietas no piden fotogramas.
        assert!(!w.advance(t0 + FADE_OUT * 2));

        let t1 = t0 + FADE_OUT * 3;
        w.turn(false, t1, AFTER_GALLERY);
        let back = t1 + AFTER_GALLERY;
        assert!(w.advance(back));
        assert_eq!(w.alpha(back), 0.0);
        w.advance(back + FADE_IN);
        assert_eq!(w.alpha(back + FADE_IN), 1.0);
        assert!(!w.is_active());
    }

    #[test]
    fn closing_halfway_starts_from_what_is_seen() {
        let t0 = Instant::now();
        let mut w = GalleryWindows::default();
        w.turn(true, t0, Duration::ZERO);
        let mid = t0 + FADE_OUT / 3;
        let seen = w.alpha(mid);
        w.turn(false, mid, Duration::ZERO);
        assert_eq!(w.alpha(mid), seen);
        // Pedirlo dos veces no reinicia el fundido.
        let later = mid + FADE_IN / 2;
        let before = w.alpha(later);
        w.turn(false, later, Duration::ZERO);
        assert_eq!(w.alpha(later), before);
    }
}

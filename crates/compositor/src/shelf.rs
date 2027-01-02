//! La bandeja de paso, vista desde el compositor: avisa al shell de los arrastres, y de si se agitan,
//! para que saque el estante; le dice dónde está el puntero mientras se mueve; y dibuja su cristal.

use std::time::Instant;

use malus_de_common::ipc::{IpcMessage, NotificationBannerGlass, ShelfDragPhase};
use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
use smithay::utils::{Logical, Point};
use smithay::wayland::selection::data_device::with_source_metadata;

use crate::state::{MalusState, ShakeCursorState};

/// La capa del estante.
pub const NAMESPACE: &str = "malus-shelf";

#[derive(Default)]
pub struct ShelfState {
    pub glass: Option<NotificationBannerGlass>,
    drag: Option<Drag>,
    /// El shell mueve el estante: última posición que se le ha mandado.
    following: Option<Option<Point<f64, Logical>>>,
}

impl ShelfState {
    pub fn is_following(&self) -> bool {
        self.following.is_some()
    }
}

#[derive(Default)]
struct Drag {
    last: Option<Point<f64, Logical>>,
    shake: ShakeCursorState,
    shaken: bool,
}

/// Lo que se arrastra puede quedarse en la bandeja.
fn fits(mime_types: &[String]) -> bool {
    let has = |wanted: &str| mime_types.iter().any(|m| m.split(';').next().is_some_and(|m| m.eq_ignore_ascii_case(wanted)));
    // Lo que sale de la propia bandeja no vuelve a entrar.
    !has(malus_de_common::shelf::DRAG_MIME)
        && (has("text/uri-list")
            || has("text/plain")
            || ["UTF8_STRING", "STRING", "TEXT"].iter().any(|m| has(m))
            || mime_types.iter().any(|m| m.starts_with("image/")))
}

impl MalusState {
    /// Empieza un arrastre. Smithay lo avisa con el puntero bloqueado: aquí no se toca.
    pub fn shelf_drag_started(&mut self, source: Option<&WlDataSource>) {
        // Sin fuente, el arrastre es interno de una app: no se puede soltar en otra.
        let fits = source.is_some_and(|s| with_source_metadata(s, |m| fits(&m.mime_types)).unwrap_or(false));
        self.shelf.drag = fits.then(Drag::default);
        if fits {
            let at = self.last_pointer_location.unwrap_or_default();
            self.announce_shelf_drag(ShelfDragPhase::Started, at);
        }
    }

    pub fn shelf_drag_ended(&mut self) {
        if self.shelf.drag.take().is_some() {
            let at = self.last_pointer_location.unwrap_or_default();
            self.announce_shelf_drag(ShelfDragPhase::Ended, at);
        }
    }

    /// El shell empieza a mover el estante, o lo suelta.
    pub fn follow_pointer_for_shelf(&mut self, on: bool) {
        self.shelf.following = on.then_some(None);
    }

    fn announce_shelf_drag(&self, phase: ShelfDragPhase, at: Point<f64, Logical>) {
        if let Some((output, x, y)) = self.on_output(at) {
            self.ipc_broadcaster.broadcast(&IpcMessage::ShelfDrag { phase, output, x, y });
        }
    }

    /// En qué pantalla está `at`, y dónde dentro de ella.
    fn on_output(&self, at: Point<f64, Logical>) -> Option<(String, f64, f64)> {
        let outputs = || self.space.outputs().filter_map(|o| Some((o, self.space.output_geometry(o)?)));
        let (output, geo) = outputs().find(|(_, geo)| geo.to_f64().contains(at)).or_else(|| outputs().next())?;
        Some((output.name(), at.x - f64::from(geo.loc.x), at.y - f64::from(geo.loc.y)))
    }

    /// Mira por dónde va el puntero. Se llama en cada vuelta del bucle.
    pub fn tick_shelf(&mut self) {
        if self.shelf.drag.is_none() && self.shelf.following.is_none() {
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else { return };
        let at = pointer.current_location();
        if let Some(sent) = self.shelf.following {
            if !pointer.is_grabbed() {
                // Se soltó el botón y el aviso del shell no ha llegado aún.
                self.shelf.following = None;
            } else if sent != Some(at) {
                self.shelf.following = Some(Some(at));
                if let Some((output, x, y)) = self.on_output(at) {
                    self.ipc_broadcaster.broadcast(&IpcMessage::ShelfPointer { output, x, y });
                }
            }
        }
        let Some(drag) = self.shelf.drag.as_mut().filter(|d| !d.shaken) else { return };
        let last = drag.last.replace(at).unwrap_or(at);
        if drag.shake.record_motion(at.x - last.x, at.y - last.y, Instant::now(), true) {
            drag.shaken = true;
            self.announce_shelf_drag(ShelfDragPhase::Shaken, at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fits;

    #[test]
    fn only_things_that_can_be_kept_bring_the_shelf_out() {
        let fits = |types: &[&str]| fits(&types.iter().map(|t| t.to_string()).collect::<Vec<_>>());
        assert!(fits(&["text/uri-list"]) && fits(&["text/plain;charset=utf-8"]) && fits(&["UTF8_STRING"]));
        assert!(fits(&["text/html", "image/png"]));
        // Una pestaña de un navegador, o lo que sale de la propia bandeja.
        assert!(!fits(&["application/x-moz-tabbrowser-tab"]) && !fits(&[]));
        assert!(!fits(&["text/uri-list", malus_de_common::shelf::DRAG_MIME]));
    }
}

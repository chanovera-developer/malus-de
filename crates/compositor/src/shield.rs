//! Pantalla de Tiempo en pantalla: una ventana del shell que tapa la de una app que no toca usar.
//!
//! Es una ventana aparte porque la app no sabe nada de esto. Aquí se la mantiene pegada: mismo rectángulo, mismo
//! estado y justo encima en la pila. Para el resto del escritorio no existe: la activa es la app tapada, y no sale
//! en Mission Control, en `Super + Tab` ni en el Dock.

use std::time::Instant;

use malus_de_common::ipc::SHIELD_APP_ID;
use smithay::desktop::Window;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::{IsAlive, SERIAL_COUNTER};
use smithay::wayland::seat::WaylandFocus;

use crate::state::{app_id_for_surface, MalusState};

/// Los estados de la ventana tapada que cambian su forma o su sitio en la pila.
const SHAPE: [XdgState; 6] = [
    XdgState::Maximized,
    XdgState::Fullscreen,
    XdgState::TiledLeft,
    XdgState::TiledRight,
    XdgState::TiledTop,
    XdgState::TiledBottom,
];

/// La ventana que tapa la de ese `app_id`.
pub fn target(app_id: &str) -> Option<u64> {
    let (start, id) = app_id.split_at_checked(SHIELD_APP_ID.len())?;
    start.eq_ignore_ascii_case(SHIELD_APP_ID).then(|| id.parse().ok())?
}

pub fn is_shield_window(window: &Window) -> bool {
    window.wl_surface().and_then(|s| app_id_for_surface(&s)).is_some_and(|id| target(&id).is_some())
}

impl MalusState {
    /// La ventana que tapa `surface`, si es una pantalla de Tiempo en pantalla.
    pub fn covered_by(&self, surface: &WlSurface) -> Option<WlSurface> {
        self.shields.contains_key(surface).then(|| self.sheet_parents.get(surface).cloned()).flatten()
    }

    /// Lo que se ve de una ventana: su pantalla, si la tapa una.
    pub fn face_of(&self, window: &Window) -> Window {
        let own = window.wl_surface();
        let covers = |shield: &WlSurface| own.is_some() && self.sheet_parents.get(shield) == own.as_deref();
        self.shields.iter().find(|(shield, _)| shield.alive() && covers(shield)).map_or(window, |(_, shield)| shield).clone()
    }

    /// Si `surface` acaba de decir que es una de estas pantallas, la pega a la que tapa. Solo se cree al shell:
    /// cualquier otro programa podría tapar así una ventana ajena.
    pub(crate) fn adopt_shield(&mut self, surface: &WlSurface) -> bool {
        if self.shields.contains_key(surface) {
            return true;
        }
        let Some(id) = app_id_for_surface(surface).as_deref().and_then(target) else { return false };
        let ours = surface.client().is_some_and(|c| crate::client_trust::malus_component(&self.display_handle, &c).is_some());
        let parent = self.window_ids.iter().find(|(s, known)| **known == id && s.alive() && *s != surface).map(|(s, _)| s.clone());
        let (Some(parent), Some(window), true) = (parent, self.window_for_surface(surface), ours) else {
            return false;
        };
        self.shields.insert(surface.clone(), window);
        self.sheet_parents.insert(surface.clone(), parent.clone());
        self.sync_shields(Instant::now());
        // Al nacer se llevó el foco; solo le toca si lo tenía la que tapa.
        let before = self.focus_before_toplevel.take().filter(|(new, _)| new == surface).and_then(|(_, old)| old);
        if let Some(before) = before.filter(|old| *old != parent && old.alive() && self.covered_by(old).is_none()) {
            self.set_keyboard_focus_with_sync(Some(before), SERIAL_COUNTER.next_serial());
        } else {
            self.sync_window_activation(Some(surface));
            // Al abrirse se anunció con su propio nombre: hasta ahora no se sabía qué era.
            if self.seat.get_keyboard().and_then(|kb| kb.current_focus()).as_ref() == Some(surface) {
                self.notify_active_app(Some(surface));
            }
        }
        self.notify_running_apps();
        true
    }

    /// Deja cada pantalla donde está la ventana que tapa. Va en cada fotograma.
    pub fn sync_shields(&mut self, now: Instant) {
        if self.shields.is_empty() {
            return;
        }
        let shields: Vec<(WlSurface, Window)> = self.shields.iter().map(|(s, w)| (s.clone(), w.clone())).collect();
        for (surface, window) in shields {
            let parent = self.sheet_parents.get(&surface).filter(|p| p.alive()).cloned();
            let place = parent.as_ref().and_then(|parent| {
                let owner = self.space.elements().find(|w| w.wl_surface().as_deref() == Some(parent))?.clone();
                Some((parent.clone(), self.space.element_location(&owner)?, owner))
            });
            let Some((parent, location, owner)) = place else {
                // La tapada está minimizada, en otro espacio o cerrada.
                if self.space.element_location(&window).is_some() {
                    self.space.unmap_elem(&window);
                }
                continue;
            };
            if self.space.element_location(&window) != Some(location) {
                self.space.map_element(window.clone(), location, false);
            }
            self.stack_right_above(&owner, &window);
            match self.snap_transitions.get(&parent).filter(|t| !t.is_finished(now)).cloned() {
                Some(transition) => {
                    self.snap_transitions.insert(surface.clone(), transition);
                }
                None => {
                    self.snap_transitions.remove(&surface);
                }
            }
            let Some(toplevel) = window.toplevel() else { continue };
            let size = owner.geometry().size;
            let states = owner.toplevel().map(|t| t.current_state().states.clone());
            let x11 = owner.x11_surface();
            toplevel.with_pending_state(|state| {
                state.size = Some(size);
                state.bounds = None;
                for shape in SHAPE {
                    let on = match (&states, x11) {
                        (Some(states), _) => states.contains(shape),
                        (None, Some(x11)) => match shape {
                            XdgState::Fullscreen => x11.is_fullscreen(),
                            XdgState::Maximized => x11.is_maximized(),
                            _ => false,
                        },
                        _ => false,
                    };
                    if on {
                        state.states.set(shape);
                    } else {
                        state.states.unset(shape);
                    }
                }
            });
            if toplevel.is_initial_configure_sent() {
                toplevel.send_pending_configure();
            }
        }
    }

    /// Pone `window` justo encima de `owner` sin cambiar el orden de las demás.
    fn stack_right_above(&mut self, owner: &Window, window: &Window) {
        let above: Vec<Window> = self.space.elements().skip_while(|w| *w != owner).skip(1).cloned().collect();
        if above.first() == Some(window) {
            return;
        }
        self.space.raise_element(window, false);
        for other in above.iter().filter(|w| *w != window) {
            self.space.raise_element(other, false);
        }
    }

    /// Cierra el paso normal de una ventana que se va: esta no deja animación ni cambia el foco de las demás.
    pub(crate) fn shield_destroyed(&mut self, surface: &WlSurface) -> bool {
        let parent = self.covered_by(surface);
        let Some(window) = self.shields.remove(surface) else { return false };
        self.sheet_parents.remove(surface);
        self.snap_transitions.remove(surface);
        self.toplevel_return_layer_focus.remove(surface);
        self.window_ids.remove(surface);
        self.workspaces.remove_surface(surface);
        self.space.unmap_elem(&window);
        let focused = self.seat.get_keyboard().and_then(|kb| kb.current_focus());
        if focused.is_none_or(|f| f == *surface || !f.alive()) {
            // La que tapaba, si sigue abierta y a la vista; si no, la que quede encima.
            let on_screen = |s: &WlSurface| self.space.elements().any(|w| w.wl_surface().as_deref() == Some(s));
            let next = parent
                .filter(on_screen)
                .or_else(|| self.space.elements().last().and_then(|w| w.wl_surface().map(|s| s.into_owned())));
            self.set_keyboard_focus_with_sync(next.clone(), SERIAL_COUNTER.next_serial());
            self.notify_active_app(next.as_ref());
        }
        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_covered_window_is_in_the_app_id() {
        assert_eq!(target(&format!("{SHIELD_APP_ID}42")), Some(42));
        assert_eq!(target(&format!("{SHIELD_APP_ID}42").to_lowercase()), Some(42));
        assert_eq!(target(SHIELD_APP_ID), None);
        assert_eq!(target("dev.malus.ScreenTime"), None);
        assert_eq!(target("ñandú ñandú ñandú ñandú ñandú"), None);
    }
}

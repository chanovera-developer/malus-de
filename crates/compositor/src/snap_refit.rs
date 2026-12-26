//! Las ventanas maximizadas o acopladas siguen al espacio libre de su pantalla.
//!
//! `snap_window` usa el que hay en ese momento, y puede cambiar después: al iniciar sesión las
//! apps restauradas se maximizan antes de que la barra y el Dock reserven su sitio, y quedaban
//! debajo de ellos.

use std::time::{Duration, Instant};

use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Rectangle};
use smithay::wayland::seat::WaylandFocus;

use crate::state::{is_window_snapped, snap_target_geometry, window_uses_ssd, MalusState, SnapMode};

/// La barra y el Dock se rehacen al cambiar los monitores: se espera a que el espacio se asiente.
const SETTLE: Duration = Duration::from_millis(200);

type Zone = Rectangle<i32, Logical>;

/// Cómo se acopló una ventana.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapPlacement {
    pub mode: SnapMode,
    pub usable: Zone,
    pub margin: i32,
}

/// Cambio de espacio que aún puede moverse.
#[derive(Debug, Default)]
pub struct SnapRefit {
    pending: Option<(Instant, Vec<(Output, Zone)>)>,
}

/// Espacio libre menos el margen de las ventanas en mosaico.
pub fn zone_with_margin(usable: Zone, margin: i32) -> Zone {
    if margin == 0 {
        return usable;
    }
    Rectangle::new(
        (usable.loc.x + margin, usable.loc.y + margin).into(),
        (
            (usable.size.w - margin * 2).max(200),
            (usable.size.h - margin * 2).max(200),
        )
            .into(),
    )
}

impl MalusState {
    /// Hay un cambio esperando a asentarse: el bucle no debe dormirse.
    pub fn snap_refit_pending(&self) -> bool {
        self.snap_refit.pending.is_some()
    }

    /// Recoloca las ventanas acopladas cuyo espacio cambió. Va en cada vuelta del bucle.
    pub fn tick_snap_refit(&mut self, now: Instant) {
        // El mosaico automático recoloca las suyas.
        if self.snap_placements.is_empty() || self.auto_tiling_enabled {
            self.snap_refit.pending = None;
            return;
        }
        let zones: Vec<(Output, Zone)> = self
            .space
            .outputs()
            .map(|o| (o.clone(), self.usable_zone_for_output(o)))
            .collect();
        let stale: Vec<_> = self
            .space
            .elements()
            .filter_map(|window| {
                let surface = window.wl_surface()?;
                let placed = *self.snap_placements.get(surface.as_ref())?;
                if zones.iter().any(|(_, zone)| *zone == placed.usable)
                    || !self.is_still_placed(window, surface.as_ref(), &placed)
                {
                    return None;
                }
                let output = self.origin_output_for_window(window)?;
                let (_, usable) = zones.iter().find(|(o, _)| *o == output)?;
                Some((window.clone(), SnapPlacement { usable: *usable, ..placed }))
            })
            .collect();
        if stale.is_empty() {
            self.snap_refit.pending = None;
            return;
        }
        match &self.snap_refit.pending {
            Some((since, seen)) if *seen == zones => {
                if now.saturating_duration_since(*since) < SETTLE {
                    return;
                }
            }
            _ => {
                self.snap_refit.pending = Some((now, zones));
                return;
            }
        }
        self.snap_refit.pending = None;
        let order: Vec<_> = self.space.elements().cloned().collect();
        for (window, placement) in stale {
            crate::state::place_snapped(self, &window, placement, false);
        }
        // Mover una ventana la levanta: se devuelve cada una a su sitio en la pila.
        for window in &order {
            self.space.raise_element(window, false);
        }
        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
    }

    /// Sigue donde se acopló: no la movió nadie, no está a pantalla completa ni a medio camino.
    fn is_still_placed(
        &self,
        window: &smithay::desktop::Window,
        surface: &WlSurface,
        placed: &SnapPlacement,
    ) -> bool {
        if !is_window_snapped(window) || self.snap_transitions.contains_key(surface) {
            return false;
        }
        let ssd_top = if window_uses_ssd(window) {
            crate::ssd::SSD_TITLEBAR_HEIGHT
        } else {
            0
        };
        let zone = zone_with_margin(placed.usable, placed.margin);
        let (mut loc, size, _) = snap_target_geometry(placed.mode, zone, ssd_top);
        loc.y = loc.y.max(zone.loc.y + ssd_top);
        let current = match window.toplevel() {
            Some(toplevel) => toplevel.with_pending_state(|s| s.size),
            None => Some(window.geometry().size),
        };
        self.space.element_location(window) == Some(loc) && current == size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn margin_shrinks_every_side() {
        let zone = Rectangle::new((0, 454).into(), (2194, 1121).into());
        assert_eq!(zone_with_margin(zone, 0), zone);
        assert_eq!(
            zone_with_margin(zone, 8),
            Rectangle::new((8, 462).into(), (2178, 1105).into())
        );
    }
}

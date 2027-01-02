//! Adaptive Sync se solicita junto con el siguiente fotograma de cada salida.
use super::DrmOutputSurface;
use malus_de_common::config::{DisplaysConfig, VrrCapability, VrrMode};
use smithay::backend::drm::VrrSupport;
use smithay::wayland::presentation::Refresh;
use std::time::Duration;
use tracing::{info, warn};

/// wp_presentation espera el intervalo mínimo cuando el refresco es variable.
pub(super) fn presentation_refresh(millihertz: Option<i32>, variable: bool) -> Refresh {
    let Some(rate) = millihertz.filter(|hz| *hz > 0) else {
        return Refresh::Unknown;
    };
    let interval = Duration::from_nanos(1_000_000_000_000 / rate as u64);
    if variable {
        Refresh::variable(interval)
    } else {
        Refresh::fixed(interval)
    }
}

#[derive(Default)]
pub(super) struct Vrr {
    capability: VrrCapability,
    mode: VrrMode,
    // No volver a probar en cada fotograma si el controlador rechaza el cambio.
    rejected: bool,
}

impl Vrr {
    fn configure(&mut self, requested: VrrMode) -> bool {
        let mode = self.capability.effective(requested);
        if self.mode == mode {
            return false;
        }
        self.mode = mode;
        self.rejected = false;
        true
    }

    fn target(&self, fullscreen: bool) -> bool {
        !self.rejected && match self.mode {
            VrrMode::Off => false,
            VrrMode::Always => true,
            VrrMode::Fullscreen => fullscreen,
        }
    }
}

/// Solo después de asignar los CRTC conocemos la capacidad de cada combinación.
/// No fiarse de la capacidad que haya quedado en monitors.toml de otra sesión.
pub(super) fn publish(surfaces: &mut [DrmOutputSurface], cfg: &mut DisplaysConfig) {
    for s in surfaces {
        let name = s.output.name();
        let capability = match s.surface.vrr_supported(s.connector) {
            Ok(VrrSupport::Supported) => VrrCapability::Supported,
            Ok(VrrSupport::RequiresModeset) => VrrCapability::RequiresModeset,
            Ok(VrrSupport::NotSupported) => VrrCapability::None,
            Err(err) => {
                warn!("No se pudo consultar VRR en {name}: {err:?}");
                VrrCapability::None
            }
        };
        if let Some(out) = cfg.outputs.iter_mut().find(|o| o.connector == name) {
            out.vrr_capability = capability;
            out.hdr_capable = s.hdr.is_some();
        }
        s.vrr = Vrr { capability, ..Default::default() };
        s.configure_vrr(cfg);
    }
    if let Err(err) = cfg.save() {
        warn!("No se pudo guardar la detección de pantallas: {err}");
    }
}

impl DrmOutputSurface {
    pub(super) fn configure_vrr(&mut self, cfg: &DisplaysConfig) {
        let requested = cfg.find_for_connector(&self.output.name())
            .filter(|out| !out.is_mirror())
            .map_or(VrrMode::Off, |out| out.vrr);
        if self.vrr.configure(requested) {
            self.pending_damage_buffers = self.pending_damage_buffers.max(1);
        }
    }

    pub(super) fn apply_vrr(&mut self, fullscreen: bool) {
        let enable = self.vrr.target(fullscreen);
        if self.vrr.rejected || self.surface.vrr_enabled() == enable {
            return;
        }
        match self.surface.use_vrr(enable) {
            Ok(()) => info!("VRR en {}: {enable}", self.output.name()),
            Err(err) => {
                self.vrr.rejected = true;
                warn!("No se pudo cambiar VRR en {} a {enable}: {err:?}", self.output.name());
            }
        }
    }

    pub(super) fn fallback_vrr(&mut self) {
        if self.surface.vrr_enabled() && !self.vrr.rejected {
            warn!("Falló la presentación con VRR en {}. Reintentando a frecuencia fija.", self.output.name());
            if let Err(err) = self.surface.use_vrr(false) {
                warn!("No se pudo restablecer la frecuencia fija en {}: {err:?}", self.output.name());
            }
            self.vrr.rejected = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vrr_feedback_reports_the_shortest_interval() {
        let interval = Duration::from_nanos(8_333_333);
        assert_eq!(presentation_refresh(Some(120_000), true), Refresh::Variable(interval));
        assert_eq!(presentation_refresh(Some(120_000), false), Refresh::Fixed(interval));
        assert_eq!(presentation_refresh(Some(0), true), Refresh::Unknown);
    }

    #[test]
    fn vrr_follows_fullscreen_per_output() {
        let mut dp = Vrr { capability: VrrCapability::Supported, ..Default::default() };
        let mut hdmi = Vrr { capability: VrrCapability::RequiresModeset, ..Default::default() };
        assert!(dp.configure(VrrMode::Fullscreen));
        assert!(!hdmi.configure(VrrMode::Fullscreen));
        assert!(!dp.target(false));
        assert!(dp.target(true));
        assert!(!hdmi.target(true));
        assert!(hdmi.configure(VrrMode::Always));
        assert!(hdmi.target(false));
        assert!(!dp.target(false));
        assert!(dp.configure(VrrMode::Off));
        assert!(!dp.target(true));
    }

    #[test]
    fn vrr_rejection_waits_for_a_new_choice() {
        let mut vrr = Vrr { capability: VrrCapability::Supported, ..Default::default() };
        vrr.configure(VrrMode::Always);
        vrr.rejected = true;
        assert!(!vrr.configure(VrrMode::Always));
        assert!(!vrr.target(true));
        assert!(vrr.configure(VrrMode::Fullscreen));
        assert!(vrr.target(true));
    }
}

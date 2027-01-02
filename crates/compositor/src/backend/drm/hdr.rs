//! HDR10 en conectores con metadatos estáticos, RGB BT.2020 y salida de 10 bits.
use super::{apply_drm_crtc_brightness_to_surface, DrmOutputSurface};
use malus_de_common::{config::DisplaysConfig, edid::Edid};
use smithay::{
    backend::{
        allocator::Fourcc,
        drm::{DrmDevice, DrmDeviceFd},
        renderer::gles::{GlesRenderer, GlesTexProgram},
    },
    reexports::drm::control::{
        atomic::AtomicModeReq, connector, crtc, property::{Handle, ValueType}, AtomicCommitFlags, Device,
    },
};
use tracing::{info, warn};
use crate::window_corners::WindowSquircleShader;

pub(super) const TEN_BIT: [Fourcc; 4] = [
    Fourcc::Xrgb2101010, Fourcc::Argb2101010, Fourcc::Xbgr2101010, Fourcc::Abgr2101010,
];

// hdr_output_metadata de DRM, con el relleno final explícito e inicializado.
// Tipo 1, PQ, primarias BT.2020 y blanco D65 en unidades de 0,00002.
// 0 en los campos de luminancia indica que el contenido no los especifica.
fn metadata() -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes[4] = 2;
    for (dst, value) in bytes[6..22].chunks_exact_mut(2).zip([
        35400u16, 14600, 8500, 39850, 6550, 2300, 15635, 16450,
    ]) {
        dst.copy_from_slice(&value.to_ne_bytes());
    }
    bytes
}

pub(super) struct Hdr {
    device: DrmDeviceFd,
    connector: connector::Handle,
    metadata: Handle,
    colorspace: Handle,
    bt2020: u64,
    default_rgb: u64,
    depth: Handle,
    previous_depth: u64,
    program: GlesTexProgram,
    pub(super) inputs: (WindowSquircleShader, WindowSquircleShader),
    active: bool,
    failed: bool,
}

impl Hdr {
    pub(super) fn probe(
        device: &DrmDevice, connector: connector::Handle, name: &str, renderer: &mut GlesRenderer,
    ) -> Option<Self> {
        if !device.is_atomic() || !Edid::of_connector(name).is_some_and(|e| e.hdr) {
            return None;
        }
        let mut metadata = None;
        let mut rgb = None;
        let mut depth = None;
        for (handle, value) in device.get_properties(connector).ok()? {
            let prop = device.get_property(handle).ok()?;
            match (prop.name().to_bytes(), prop.value_type()) {
                (b"HDR_OUTPUT_METADATA", ValueType::Blob) => metadata = Some(handle),
                (b"Colorspace", ValueType::Enum(values)) => {
                    let find = |name: &[u8]| values.values().1.iter()
                        .find(|v| v.name().to_bytes() == name).map(|v| v.value());
                    rgb = Some((handle, find(b"BT2020_RGB")?, find(b"Default")?));
                }
                (b"max bpc", ValueType::UnsignedRange(min, max)) if min <= 10 && max >= 10 => {
                    depth = Some((handle, value));
                }
                _ => {}
            }
        }
        let (colorspace, bt2020, default_rgb) = rgb?;
        let (depth, previous_depth) = depth?;
        let mut probe = crate::output_view::OutputView::new((4, 4).into(), None);
        if !probe.prepare_hdr(renderer) { return None; }
        Some(Self {
            device: device.device_fd().clone(), connector, metadata: metadata?,
            colorspace, bt2020, default_rgb, depth, previous_depth,
            program: crate::output_view::hdr_program(renderer).ok()?,
            inputs: (WindowSquircleShader::pq(renderer, false)?, WindowSquircleShader::pq(renderer, true)?),
            active: false, failed: false,
        })
    }

    fn switch(&mut self, enable: bool, crtc: Option<crtc::Handle>) -> std::io::Result<()> {
        let mut req = AtomicModeReq::new();
        let blob = if enable { u64::from(self.device.create_property_blob(&metadata())?) } else { 0 };
        req.add_raw_property(self.connector.into(), self.metadata, blob);
        req.add_raw_property(self.connector.into(), self.colorspace, if enable { self.bt2020 } else { self.default_rgb });
        req.add_raw_property(self.connector.into(), self.depth, if enable { 10 } else { self.previous_depth });
        // Las curvas SDR y la matriz ICC no deben aplicarse después de codificar PQ.
        let result = (|| {
            if let Some(crtc) = crtc.filter(|_| enable) {
                for (handle, _) in self.device.get_properties(crtc)? {
                    let prop = self.device.get_property(handle)?;
                    if matches!(prop.name().to_bytes(), b"DEGAMMA_LUT" | b"CTM" | b"GAMMA_LUT") {
                        req.add_raw_property(crtc.into(), handle, 0);
                    }
                }
            }
            let flags = AtomicCommitFlags::ALLOW_MODESET;
            self.device.atomic_commit(flags | AtomicCommitFlags::TEST_ONLY, req.clone())?;
            self.device.atomic_commit(flags, req)
        })();
        if blob != 0 {
            let _ = self.device.destroy_property_blob(blob);
        }
        result?;
        self.active = enable;
        Ok(())
    }

    fn reject(&mut self, name: &str) {
        self.failed = true;
        // Volver a leer antes de guardar: pudo cambiar el brillo u otra salida.
        let mut cfg = DisplaysConfig::load();
        if let Some(output) = cfg.outputs.iter_mut().find(|o| o.connector == name && o.hdr) {
            output.hdr = false;
            if let Err(err) = cfg.save() {
                warn!("No se pudo desmarcar HDR en {name}: {err}");
            }
        }
    }

    pub(super) fn pause(&mut self) {
        if self.active {
            if let Err(e) = self.switch(false, None) {
                warn!("No se pudo restaurar SDR en {:?}: {e}", self.connector);
            }
        }
        self.failed = false;
    }
}

impl Drop for Hdr {
    fn drop(&mut self) {
        self.pause();
    }
}

fn wants_hdr(cfg: &DisplaysConfig, name: &str, prefer_sdr: bool) -> bool {
    !prefer_sdr && cfg.find_for_connector(name).is_some_and(|o| o.hdr && !o.is_mirror())
}

impl DrmOutputSurface {
    pub(super) fn sync_hdr(
        &mut self, device: &DrmDevice, renderer: &mut GlesRenderer,
        cfg: &DisplaysConfig, prefer_sdr: bool,
    ) {
        let Some(hdr) = &mut self.hdr else { return };
        let name = self.output.name();
        let enable = wants_hdr(cfg, &name, prefer_sdr);
        if !enable {
            hdr.failed = false;
        }
        if self.flip_pending.is_some() || (enable && hdr.failed) {
            return;
        }
        if enable == hdr.active && enable == self.view.hdr.is_some() {
            return;
        }
        if enable && self.surface.surface().commit_pending() {
            // El primer fotograma establece el modo y conecta el CRTC.
            self.pending_damage_buffers = self.pending_damage_buffers.max(2);
            return;
        }
        if enable && !self.view.prepare_hdr(renderer) {
            hdr.reject(&name);
            warn!("No se pudo crear la escena HDR de {name}");
            return;
        }
        if let Err(err) = hdr.switch(enable, Some(self.crtc)) {
            if enable { hdr.reject(&name); }
            warn!("El controlador rechazó HDR={enable} en {name}: {err}");
            return;
        }
        self.view.hdr = enable.then(|| hdr.program.clone());
        info!("HDR10 en {name}: {enable}");
        apply_drm_crtc_brightness_to_surface(device, self, cfg);
        self.pending_damage_buffers = self.pending_damage_buffers.max(1);
    }

    pub(super) fn fallback_hdr(&mut self, device: &DrmDevice, cfg: &DisplaysConfig) {
        let Some(hdr) = &mut self.hdr else { return };
        if !hdr.active { return; }
        hdr.pause();
        hdr.reject(&self.output.name());
        if !hdr.active {
            self.view.hdr = None;
            apply_drm_crtc_brightness_to_surface(device, self, cfg);
        }
        self.pending_damage_buffers = self.pending_damage_buffers.max(1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hdr_is_per_output_and_remembered_while_suspended() {
        use malus_de_common::config::{DisplayOutputConfig, DisplaysConfig};
        let mut cfg = DisplaysConfig::default();
        cfg.outputs.push(DisplayOutputConfig {
            connector: "DP-1".into(), hdr: true, hdr_capable: true, ..Default::default()
        });
        cfg.snapshot_current_profile();
        assert!(cfg.remembered_outputs[0].hdr);
        assert!(!cfg.remembered_outputs[0].hdr_capable);
        assert!(!super::wants_hdr(&cfg, "DP-2", false));
        assert!(!super::wants_hdr(&cfg, "DP-1", true));
        assert!(super::wants_hdr(&cfg, "DP-1", false));
        cfg.outputs[0].mirror_of = Some("DP-2".into());
        assert!(!super::wants_hdr(&cfg, "DP-1", false));
    }

    #[test]
    fn hdr10_blob_matches_drm_layout() {
        let data = super::metadata();
        assert_eq!(&data[..6], &[0, 0, 0, 0, 2, 0]);
        assert_eq!(&data[6..8], &35400u16.to_ne_bytes());
        assert_eq!(&data[20..22], &16450u16.to_ne_bytes());
        assert_eq!(&data[22..], &[0; 10]);
    }
}

//! Cursor en el plano de cursor de la gráfica (ADR 0027, fase 2): moverlo no dibuja nada.
//!
//! Smithay solo gestiona el plano principal, así que el de cursor se maneja con las llamadas
//! clásicas de KMS (`set_cursor2` y `move_cursor`). Cuando no se puede usar, el backend dibuja el
//! cursor dentro del fotograma, como siempre. `hardware_cursor = false` en `input.toml` lo
//! desactiva sin reiniciar la sesión.

use smithay::backend::allocator::Fourcc;
use smithay::backend::drm::DrmDeviceFd;
use smithay::backend::renderer::utils::{with_renderer_surface_state, CommitCounter};
use smithay::input::pointer::CursorIcon;
use smithay::reexports::drm::control::{crtc, dumbbuffer::DumbBuffer, Device as ControlDevice};
use smithay::reexports::wayland_server::protocol::{
    wl_buffer::WlBuffer, wl_shm, wl_surface::WlSurface,
};
use smithay::utils::{Buffer, Logical, Rectangle, Size, Transform};
use std::io;
use tracing::{info, warn};

/// Fallos seguidos tras los que se deja de intentar en esa pantalla.
const MAX_FAILURES: u8 = 3;

/// Imagen ARGB8888 premultiplicada y sin relleno entre filas.
pub struct Pixels {
    pub size: (i32, i32),
    pub argb: Vec<u8>,
}

/// Identifica una imagen de cursor, para no volver a copiarla si no cambia.
#[derive(Debug, Clone, PartialEq)]
pub enum ImageId {
    /// Del tema. `generation` cambia al recargarlo.
    Theme { icon: CursorIcon, generation: u64 },
    /// De una app.
    Surface {
        buffer: WlBuffer,
        commit: CommitCounter,
    },
}

/// Cursor listo para una pantalla: tamaño y punto activo en píxeles físicos.
#[derive(Debug, Clone, PartialEq)]
pub struct Sprite {
    pub id: ImageId,
    pub size: (i32, i32),
    pub hotspot: (i32, i32),
}

/// Lo que se le pide al plano de cursor de una pantalla.
pub trait Plane {
    /// Tamaño fijo de la imagen que admite.
    fn size(&self) -> (i32, i32);
    /// Muestra una imagen de [`Self::size`], sin relleno entre filas.
    fn set_image(&mut self, argb: &[u8], hotspot: (i32, i32)) -> io::Result<()>;
    fn move_to(&mut self, position: (i32, i32)) -> io::Result<()>;
    fn hide(&mut self) -> io::Result<()>;
}

/// Plano de cursor de un CRTC. Alterna dos búferes para no escribir en el que se está mostrando.
pub struct KmsPlane {
    fd: DrmDeviceFd,
    crtc: crtc::Handle,
    size: (u32, u32),
    buffers: Vec<DumbBuffer>,
    next: usize,
}

impl KmsPlane {
    fn new(fd: DrmDeviceFd, crtc: crtc::Handle, size: (u32, u32)) -> io::Result<Self> {
        let mut plane = Self {
            fd,
            crtc,
            size,
            buffers: Vec::with_capacity(2),
            next: 0,
        };
        for _ in 0..2 {
            let buffer = plane.fd.create_dumb_buffer(size, Fourcc::Argb8888, 32)?;
            plane.buffers.push(buffer);
        }
        Ok(plane)
    }
}

#[allow(deprecated)] // La alternativa que propone `drm` es justo el plano que Smithay no gestiona.
impl Plane for KmsPlane {
    fn size(&self) -> (i32, i32) {
        (self.size.0 as i32, self.size.1 as i32)
    }

    fn set_image(&mut self, argb: &[u8], hotspot: (i32, i32)) -> io::Result<()> {
        use smithay::reexports::drm::buffer::Buffer as _;
        let buffer = &mut self.buffers[self.next];
        let pitch = buffer.pitch() as usize;
        let row = self.size.0 as usize * 4;
        {
            let mut map = self.fd.map_dumb_buffer(buffer)?;
            for (dst, src) in map.chunks_mut(pitch).zip(argb.chunks(row)) {
                dst[..row].copy_from_slice(src);
            }
        }
        self.fd.set_cursor2(self.crtc, Some(&*buffer), hotspot)?;
        self.next = (self.next + 1) % self.buffers.len();
        Ok(())
    }

    fn move_to(&mut self, position: (i32, i32)) -> io::Result<()> {
        self.fd.move_cursor(self.crtc, position)
    }

    fn hide(&mut self) -> io::Result<()> {
        self.fd.set_cursor::<DumbBuffer>(self.crtc, None)
    }
}

impl Drop for KmsPlane {
    fn drop(&mut self) {
        // Antes de que se apague el CRTC: con el plano activo, apagarlo puede fallar.
        let _ = self.hide();
        for buffer in self.buffers.drain(..) {
            let _ = self.fd.destroy_dumb_buffer(buffer);
        }
    }
}

/// Cursor por hardware de una pantalla. Solo hace llamadas cuando algo cambia.
pub struct HwCursor<P: Plane = KmsPlane> {
    plane: P,
    output: String,
    /// Imagen puesta en el plano.
    shown: Option<Sprite>,
    position: Option<(i32, i32)>,
    /// La pantalla está encendida y con un fotograma nuestro. Antes, KMS rechaza el cursor.
    ready: bool,
    failures: u8,
    announced: bool,
}

impl HwCursor {
    /// `None` si la gráfica no lo permite.
    pub fn new(
        fd: DrmDeviceFd,
        crtc: crtc::Handle,
        size: Size<u32, Buffer>,
        output: &str,
    ) -> Option<Self> {
        match KmsPlane::new(fd, crtc, (size.w, size.h)) {
            Ok(plane) => Some(Self::with_plane(plane, output)),
            Err(err) => {
                warn!("🖱️ Sin cursor por hardware en {output}: {err}");
                None
            }
        }
    }
}

impl<P: Plane> HwCursor<P> {
    fn with_plane(plane: P, output: &str) -> Self {
        Self {
            plane,
            output: output.to_string(),
            shown: None,
            position: None,
            ready: false,
            failures: 0,
            announced: false,
        }
    }

    /// Llegó a la pantalla un fotograma nuestro.
    pub fn output_presented(&mut self) {
        self.ready = true;
    }

    /// Otro programa va a usar la pantalla, o la ha usado (cambio de TTY): se retira y no se da
    /// nada por puesto. Sin permiso sobre la pantalla la llamada falla, y no importa.
    pub fn invalidate(&mut self) {
        let _ = self.plane.hide();
        self.shown = None;
        self.position = None;
        self.ready = false;
        self.failures = 0;
    }

    pub fn is_visible(&self) -> bool {
        self.shown.is_some()
    }

    /// Muestra `sprite` con el punto activo en `pointer`. `pixels` solo se llama si la imagen
    /// cambió. Devuelve `false` si hay que dibujar el cursor en el fotograma.
    pub fn show(
        &mut self,
        sprite: Sprite,
        pointer: (i32, i32),
        pixels: impl FnOnce() -> Option<Pixels>,
    ) -> bool {
        let (plane_w, plane_h) = self.plane.size();
        let (w, h) = sprite.size;
        if !self.ready
            || self.failures >= MAX_FAILURES
            || w < 1
            || h < 1
            || w > plane_w
            || h > plane_h
        {
            return false;
        }
        let image_changed = self.shown.as_ref() != Some(&sprite);
        let mut result = Ok(());
        if image_changed {
            let Some(pixels) = pixels() else {
                return false;
            };
            let mut argb = vec![0u8; (plane_w * plane_h * 4) as usize];
            scale_into(&pixels, sprite.size, &mut argb, plane_w as usize * 4);
            result = self.plane.set_image(&argb, sprite.hotspot);
        }
        let position = (pointer.0 - sprite.hotspot.0, pointer.1 - sprite.hotspot.1);
        if result.is_ok() && self.position != Some(position) {
            result = self.plane.move_to(position);
        }
        match result {
            Ok(()) => {
                if image_changed {
                    self.shown = Some(sprite);
                }
                self.position = Some(position);
                self.failures = 0;
                if !self.announced {
                    self.announced = true;
                    info!(
                        "🖱️ Cursor por hardware activo en {} (plano de {plane_w}x{plane_h})",
                        self.output
                    );
                }
                true
            }
            Err(err) => {
                self.fail("mostrar", &err);
                false
            }
        }
    }

    /// Sigue al puntero con la imagen que ya estaba puesta.
    pub fn follow(&mut self, pointer: (i32, i32)) {
        let Some(hotspot) = self.shown.as_ref().map(|s| s.hotspot) else {
            return;
        };
        let position = (pointer.0 - hotspot.0, pointer.1 - hotspot.1);
        if self.position != Some(position) && self.plane.move_to(position).is_ok() {
            self.position = Some(position);
        }
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_some() {
            if let Err(err) = self.plane.hide() {
                self.fail("ocultar", &err);
            }
        }
    }

    /// Tras un fallo se retira y espera al siguiente fotograma para volver a intentarlo.
    fn fail(&mut self, action: &str, err: &io::Error) {
        self.failures = self.failures.saturating_add(1);
        let _ = self.plane.hide();
        self.shown = None;
        self.position = None;
        self.ready = false;
        warn!(
            "🖱️ No se pudo {action} el cursor por hardware en {} ({}/{MAX_FAILURES}): {err}",
            self.output, self.failures
        );
    }
}

/// Imagen de la superficie de cursor de una app, si se puede copiar: memoria compartida, sin
/// recorte, giro ni subsuperficies. Los píxeles se leen aparte, con [`surface_pixels`].
pub struct SurfaceImage {
    pub id: ImageId,
    /// Tamaño lógico con el que la app la muestra.
    pub logical_size: Size<i32, Logical>,
    buffer: WlBuffer,
}

pub enum SurfaceCursor {
    /// Sin imagen todavía: se usa la flecha del tema, igual que al dibujarla.
    Empty,
    Image(SurfaceImage),
    /// Hay que dibujarla con la GPU.
    Unsupported,
}

pub fn surface_cursor(surface: &WlSurface) -> SurfaceCursor {
    let image = with_renderer_surface_state(surface, |state| {
        let (buffer, view, size) = (state.buffer()?, state.view()?, state.buffer_size()?);
        if view.dst.w <= 0 || view.dst.h <= 0 {
            return None;
        }
        let whole = state.buffer_transform() == Transform::Normal
            && view.src == Rectangle::from_size(size.to_f64());
        Some(whole.then(|| {
            let buffer: WlBuffer = (**buffer).clone();
            SurfaceImage {
                id: ImageId::Surface {
                    buffer: buffer.clone(),
                    commit: state.current_commit(),
                },
                logical_size: view.dst,
                buffer,
            }
        }))
    });
    match image.flatten() {
        None => SurfaceCursor::Empty,
        Some(Some(image))
            if is_readable(&image.buffer)
                && smithay::wayland::compositor::get_children(surface)
                    .iter()
                    .all(|child| child == surface) =>
        {
            SurfaceCursor::Image(image)
        }
        Some(_) => SurfaceCursor::Unsupported,
    }
}

fn is_readable(buffer: &WlBuffer) -> bool {
    smithay::wayland::shm::with_buffer_contents(buffer, |_, _, data| {
        matches!(data.format, wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888)
    })
    .unwrap_or(false)
}

pub fn surface_pixels(image: &SurfaceImage) -> Option<Pixels> {
    smithay::wayland::shm::with_buffer_contents(&image.buffer, |ptr, len, data| {
        let (w, h) = (usize::try_from(data.width).ok()?, usize::try_from(data.height).ok()?);
        let (offset, stride) =
            (usize::try_from(data.offset).ok()?, usize::try_from(data.stride).ok()?);
        let row = w.checked_mul(4)?;
        if w == 0 || h == 0 || stride < row {
            return None;
        }
        let end = stride.checked_mul(h - 1)?.checked_add(row)?.checked_add(offset)?;
        if end > len {
            return None;
        }
        let mut argb = vec![0u8; row.checked_mul(h)?];
        for (y, dst) in argb.chunks_exact_mut(row).enumerate() {
            // SAFETY: `end <= len` cubre todas las filas y `dst` es memoria propia.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    ptr.add(offset + y * stride),
                    dst.as_mut_ptr(),
                    row,
                );
            }
        }
        if data.format == wl_shm::Format::Xrgb8888 {
            argb.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
        }
        Some(Pixels {
            size: (data.width, data.height),
            argb,
        })
    })
    .ok()
    .flatten()
}

/// Escala `src` a `size` en la esquina de `out`, con el mismo filtro bilineal que usa la GPU al
/// dibujar el cursor, para que se vea igual de las dos formas.
fn scale_into(src: &Pixels, size: (i32, i32), out: &mut [u8], out_stride: usize) {
    let (sw, sh) = src.size;
    let texel = |x: i32, y: i32| {
        let i = ((y.clamp(0, sh - 1) * sw + x.clamp(0, sw - 1)) * 4) as usize;
        &src.argb[i..i + 4]
    };
    // Posición en el origen de cada columna o fila: primer texel y peso del siguiente.
    let axis = |dst: i32, from: i32| -> Vec<(i32, f32)> {
        (0..dst)
            .map(|i| {
                let p = (i as f32 + 0.5) * from as f32 / dst as f32 - 0.5;
                (p.floor() as i32, p - p.floor())
            })
            .collect()
    };
    let (columns, rows) = (axis(size.0, sw), axis(size.1, sh));
    for (line, &(y, fy)) in out.chunks_mut(out_stride).zip(&rows) {
        for (pixel, &(x, fx)) in line.chunks_exact_mut(4).zip(&columns) {
            let corners = [texel(x, y), texel(x + 1, y), texel(x, y + 1), texel(x + 1, y + 1)];
            for (c, value) in pixel.iter_mut().enumerate() {
                let [a, b, d, e] = corners.map(|t| f32::from(t[c]));
                let (top, bottom) = (a + (b - a) * fx, d + (e - d) * fx);
                *value = (top + (bottom - top) * fy).round() as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakePlane {
        calls: Vec<String>,
        broken: bool,
    }

    impl Plane for FakePlane {
        fn size(&self) -> (i32, i32) {
            (64, 64)
        }
        fn set_image(&mut self, argb: &[u8], hotspot: (i32, i32)) -> io::Result<()> {
            assert_eq!(argb.len(), 64 * 64 * 4);
            self.calls.push(format!("imagen {hotspot:?}"));
            if self.broken {
                return Err(io::Error::from_raw_os_error(22));
            }
            Ok(())
        }
        fn move_to(&mut self, position: (i32, i32)) -> io::Result<()> {
            self.calls.push(format!("mover {position:?}"));
            Ok(())
        }
        fn hide(&mut self) -> io::Result<()> {
            self.calls.push("ocultar".into());
            Ok(())
        }
    }

    fn arrow(size: i32) -> Sprite {
        Sprite {
            id: ImageId::Theme {
                icon: CursorIcon::Default,
                generation: 0,
            },
            size: (size, size),
            hotspot: (4, 2),
        }
    }

    fn pixels() -> Option<Pixels> {
        Some(Pixels {
            size: (2, 2),
            argb: vec![255; 16],
        })
    }

    fn cursor() -> HwCursor<FakePlane> {
        let mut cursor = HwCursor::with_plane(FakePlane::default(), "DP-1");
        cursor.output_presented();
        cursor
    }

    fn calls(cursor: &mut HwCursor<FakePlane>) -> Vec<String> {
        std::mem::take(&mut cursor.plane.calls)
    }

    #[test]
    fn moving_only_moves_and_staying_still_does_nothing() {
        let mut cursor = cursor();
        assert!(cursor.show(arrow(32), (100, 100), pixels));
        assert_eq!(calls(&mut cursor), ["imagen (4, 2)", "mover (96, 98)"]);
        assert!(cursor.show(arrow(32), (101, 100), || panic!("no debe copiarla otra vez")));
        assert_eq!(calls(&mut cursor), ["mover (97, 98)"]);
        assert!(cursor.show(arrow(32), (101, 100), || panic!("no debe copiarla otra vez")));
        assert!(calls(&mut cursor).is_empty());
        cursor.hide();
        cursor.hide();
        assert_eq!(calls(&mut cursor), ["ocultar"]);
    }

    #[test]
    fn falls_back_when_the_image_does_not_fit_or_cannot_be_read() {
        let mut cursor = cursor();
        assert!(!cursor.show(arrow(65), (10, 10), pixels));
        assert!(!cursor.show(arrow(32), (10, 10), || None));
        assert!(calls(&mut cursor).is_empty());
        assert!(cursor.show(arrow(64), (10, 10), pixels));
    }

    #[test]
    fn waits_for_a_frame_and_puts_the_image_back_after_a_tty_switch() {
        let mut cursor = HwCursor::with_plane(FakePlane::default(), "DP-1");
        assert!(!cursor.show(arrow(32), (10, 10), pixels));
        cursor.output_presented();
        assert!(cursor.show(arrow(32), (10, 10), pixels));
        calls(&mut cursor);

        cursor.invalidate();
        assert!(!cursor.show(arrow(32), (10, 10), pixels));
        cursor.output_presented();
        assert!(cursor.show(arrow(32), (10, 10), pixels));
        assert_eq!(calls(&mut cursor), ["ocultar", "imagen (4, 2)", "mover (6, 8)"]);
    }

    #[test]
    fn gives_up_after_repeated_failures() {
        let mut cursor = cursor();
        cursor.plane.broken = true;
        for _ in 0..MAX_FAILURES {
            cursor.output_presented();
            assert!(!cursor.show(arrow(32), (10, 10), pixels));
            // No insiste hasta el siguiente fotograma.
            calls(&mut cursor);
            assert!(!cursor.show(arrow(32), (10, 10), pixels));
            assert!(calls(&mut cursor).is_empty());
        }
        cursor.plane.broken = false;
        cursor.output_presented();
        assert!(!cursor.show(arrow(32), (10, 10), pixels));
    }

    #[test]
    fn scaling_matches_bilinear_filtering_and_leaves_the_rest_clear() {
        // Dos columnas, transparente y blanca, ampliadas al doble.
        let src = Pixels {
            size: (2, 1),
            argb: [[0u8; 4], [255u8; 4]].concat(),
        };
        let mut out = vec![0u8; 8 * 2 * 4];
        scale_into(&src, (4, 1), &mut out, 8 * 4);
        let alpha: Vec<u8> = out.iter().skip(3).step_by(4).copied().collect();
        assert_eq!(alpha[..8], [0, 64, 191, 255, 0, 0, 0, 0]);
        assert!(alpha[8..].iter().all(|&a| a == 0));

        // A tamaño real no cambia ni un byte.
        let src = Pixels {
            size: (3, 2),
            argb: (0..24).collect(),
        };
        let mut out = vec![0u8; 24];
        scale_into(&src, (3, 2), &mut out, 12);
        assert_eq!(out, src.argb);
    }
}

//! Pantallas giradas o duplicadas: el fotograma se dibuja aparte, tal como se ve, y luego se copia a
//! la pantalla girado y, si es una duplicada, a su medida. Así el resto del compositor no tiene que
//! saber nada: para él la pantalla mide lo que se ve.

use std::sync::atomic::{AtomicU16, Ordering};

use smithay::backend::allocator::{dmabuf::Dmabuf, Fourcc};
use smithay::backend::renderer::gles::{GlesError, GlesRenderer, GlesTexture, GlesTexProgram, Uniform, UniformName, UniformType};
use smithay::backend::renderer::{Bind, Color32F, Frame, Offscreen, Renderer, Texture};
use smithay::output::Output;
use smithay::utils::{Logical, Physical, Point, Rectangle, Size, Transform};

use malus_de_common::config::{DisplayOutputConfig, DisplaysConfig};

pub fn hdr_program(renderer: &mut GlesRenderer) -> Result<GlesTexProgram, GlesError> {
    renderer.compile_custom_texture_shader(include_str!("hdr_output.frag"), &[
        UniformName::new("gains", UniformType::_3f),
        UniformName::new("invert", UniformType::_1f),
    ])
}

#[derive(Default)]
pub struct OutputView {
    pub hdr: Option<GlesTexProgram>,
    pub hdr_gains: [f32; 3],
    pub hdr_invert: bool,
    /// Lo que mide el panel, sin girar.
    pub panel: Size<i32, Physical>,
    /// Grados que se gira la imagen en el sentido de las agujas del reloj.
    pub rotation: u16,
    /// Conector de la pantalla que duplica.
    pub mirror_of: Option<String>,
    /// El último fotograma, si hubo que dibujarlo aparte.
    scene: Option<GlesTexture>,
    /// Cuántos fotogramas se han dibujado aparte.
    serial: u64,
    /// El fotograma de la otra pantalla que muestra esta duplicada.
    shown: Option<u64>,
}

/// Lo que hace falta de una pantalla para duplicarla.
#[derive(Clone)]
pub struct Source {
    pub connector: String,
    texture: GlesTexture,
    serial: u64,
    /// El fotograma enseña el escritorio, no el bloqueo ni negro.
    pub shows_desktop: bool,
}

impl OutputView {
    pub fn new(panel: Size<i32, Physical>, output: Option<&DisplayOutputConfig>) -> Self {
        let mut view = Self { panel, ..Self::default() };
        view.set(output);
        view
    }

    pub fn set(&mut self, output: Option<&DisplayOutputConfig>) {
        self.rotation = output.map_or(0, |o| o.rotation);
        self.mirror_of = output
            .and_then(|o| o.mirror_of.as_deref())
            .map(|of| DisplaysConfig::normalize_connector_name(of).to_string());
        self.shown = None;
    }

    /// Lo que mide la imagen que se ve.
    pub fn shown_size(&self) -> Size<i32, Physical> {
        if matches!(self.rotation, 90 | 270) { (self.panel.h, self.panel.w).into() } else { self.panel }
    }

    fn transform(&self) -> Transform {
        match self.rotation {
            90 => Transform::_90,
            180 => Transform::_180,
            270 => Transform::_270,
            _ => Transform::Normal,
        }
    }

    /// El cursor tiene que ir en el fotograma y no en el plano de la gráfica, que no gira ni se duplica.
    pub fn is_turned(&self) -> bool {
        self.rotation != 0
    }

    /// Comprobar que la GPU puede renderizar en coma flotante antes de cambiar el monitor.
    pub fn prepare_hdr(&mut self, renderer: &mut GlesRenderer) -> bool {
        let size = self.shown_size();
        let Ok(mut texture): Result<GlesTexture, _> =
            renderer.create_buffer(Fourcc::Abgr16161616f, (size.w, size.h).into()) else { return false };
        if renderer.bind(&mut texture).is_err() { return false; }
        self.scene = Some(texture);
        true
    }

    /// Dónde dibujar el fotograma si no puede ir directo a la pantalla. `None`, y se olvida lo que
    /// hubiera, si puede.
    pub fn begin(&mut self, renderer: &mut GlesRenderer, mirrored: bool) -> Option<GlesTexture> {
        if self.hdr.is_none() && !mirrored && !self.is_turned() {
            self.scene = None;
            return None;
        }
        let size = self.shown_size();
        let format = if self.hdr.is_some() { Fourcc::Abgr16161616f } else { Fourcc::Abgr8888 };
        let same = |t: &GlesTexture| t.format() == Some(format) && (t.width() as i32, t.height() as i32) == (size.w, size.h);
        if !self.scene.as_ref().is_some_and(same) {
            self.scene = renderer
                .create_buffer(format, (size.w, size.h).into())
                .inspect_err(|err| tracing::warn!("Sin memoria para girar o duplicar la pantalla: {err:?}"))
                .ok();
        }
        self.scene.clone()
    }

    /// Lleva a la pantalla lo dibujado desde [`Self::begin`].
    pub fn finish(&mut self, renderer: &mut GlesRenderer, target: &mut Dmabuf, wait: bool) -> Result<(), GlesError> {
        let Some(scene) = self.scene.clone() else { return Ok(()) };
        self.serial += 1;
        self.draw(renderer, &scene, target, wait)
    }

    pub fn source(&self, connector: String, shows_desktop: bool) -> Option<Source> {
        (self.serial > 0).then_some(())?;
        Some(Source { connector, texture: self.scene.clone()?, serial: self.serial, shows_desktop })
    }

    /// La pantalla de `sources` que duplica esta.
    pub fn mirrored<'a>(&self, sources: &'a [Source]) -> Option<&'a Source> {
        let of = self.mirror_of.as_deref()?;
        sources.iter().find(|s| s.connector == of)
    }

    /// La otra pantalla ha dibujado algo que aquí no se ha visto.
    pub fn is_behind(&self, source: &Source) -> bool {
        self.shown != Some(source.serial)
    }

    /// Copia la otra pantalla, entera y centrada; lo que sobra queda en negro.
    pub fn copy(&self, renderer: &mut GlesRenderer, source: &Source, target: &mut Dmabuf, wait: bool) -> Result<(), GlesError> {
        self.draw(renderer, &source.texture, target, wait)
    }

    pub fn seen(&mut self, source: &Source) {
        self.shown = Some(source.serial);
    }

    fn draw<T>(&self, renderer: &mut GlesRenderer, scene: &GlesTexture, target: &mut T, wait: bool) -> Result<(), GlesError>
    where
        GlesRenderer: Bind<T>,
    {
        let from: Size<i32, Physical> = (scene.width() as i32, scene.height() as i32).into();
        let to = fit(from, self.shown_size());
        let mut bound = renderer.bind(target)?;
        let mut frame = renderer.render(&mut bound, self.panel, self.transform())?;
        let screen = Rectangle::from_size(self.shown_size());
        frame.clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[screen])?;
        let whole = [Rectangle::from_size(to.size)];
        let source = Rectangle::from_size((f64::from(from.w), f64::from(from.h)).into());
        if let Some(program) = &self.hdr {
            let uniforms = [
                Uniform::new("gains", self.hdr_gains),
                Uniform::new("invert", if self.hdr_invert { 1.0f32 } else { 0.0 }),
            ];
            frame.render_texture_from_to(scene, source, to, &whole, &whole, Transform::Normal, 1.0, Some(program), &uniforms)?;
        } else {
            frame.render_texture_from_to(scene, source, to, &whole, &whole, Transform::Normal, 1.0, None, &[])?;
        }
        let sync = frame.finish()?;
        if wait {
            let _ = sync.wait();
        }
        Ok(())
    }
}

/// Lo que está girada una pantalla, para quien solo tiene su salida.
struct Turn(AtomicU16);

pub fn remember_rotation(output: &Output, degrees: u16) {
    output.user_data().insert_if_missing_threadsafe(|| Turn(AtomicU16::new(0)));
    if let Some(turn) = output.user_data().get::<Turn>() {
        turn.0.store(degrees, Ordering::Relaxed);
    }
}

pub fn rotation_of(output: &Output) -> u16 {
    output.user_data().get::<Turn>().map_or(0, |turn| turn.0.load(Ordering::Relaxed))
}

/// `image` lo más grande posible y centrada en `screen`, sin deformarla.
fn fit(image: Size<i32, Physical>, screen: Size<i32, Physical>) -> Rectangle<i32, Physical> {
    let part = (f64::from(screen.w) / f64::from(image.w.max(1))).min(f64::from(screen.h) / f64::from(image.h.max(1)));
    let size: Size<i32, Physical> =
        ((f64::from(image.w) * part).round() as i32, (f64::from(image.h) * part).round() as i32).into();
    Rectangle::new(((screen.w - size.w) / 2, (screen.h - size.h) / 2).into(), size)
}

/// Un punto del panel táctil (de 0 a 1), en la imagen girada que se ve en él.
pub fn turn_touch(at: Point<f64, Logical>, rotation: u16) -> Point<f64, Logical> {
    match rotation {
        90 => (at.y, 1.0 - at.x),
        180 => (1.0 - at.x, 1.0 - at.y),
        270 => (1.0 - at.y, at.x),
        _ => (at.x, at.y),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_centred_without_stretching() {
        assert_eq!(fit((3840, 2160).into(), (1920, 1080).into()), Rectangle::from_size((1920, 1080).into()));
        assert_eq!(fit((1920, 1080).into(), (1920, 1200).into()), Rectangle::new((0, 60).into(), (1920, 1080).into()));
        assert_eq!(fit((1080, 1920).into(), (1920, 1080).into()), Rectangle::new((656, 0).into(), (608, 1080).into()));
    }

    #[test]
    fn a_turned_screen_shows_its_sides_swapped() {
        let output = DisplayOutputConfig { rotation: 90, ..Default::default() };
        let view = OutputView::new((3840, 2160).into(), Some(&output));
        assert_eq!(view.shown_size(), (2160, 3840).into());
        assert_eq!(OutputView::new((3840, 2160).into(), None).shown_size(), (3840, 2160).into());
    }

    #[test]
    #[ignore = "necesita un nodo de renderizado EGL"]
    fn hdr_mixed_scene_keeps_highlights_above_sdr_white() {
        use crate::window_corners::WindowSquircleShader;
        use smithay::backend::allocator::gbm::GbmDevice;
        use smithay::backend::egl::{EGLContext, EGLDisplay};
        use smithay::backend::renderer::{ExportMem, ImportMem};

        let node = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128").unwrap();
        let display = unsafe { EGLDisplay::new(GbmDevice::new(node).unwrap()) }.unwrap();
        let mut renderer = unsafe { GlesRenderer::new(EGLContext::new(&display).unwrap()) }.unwrap();
        let mut view = OutputView::new((12, 4).into(), None);
        view.hdr = Some(hdr_program(&mut renderer).unwrap());
        view.hdr_gains = [1.0; 3];
        assert!(view.prepare_hdr(&mut renderer));
        let mut scene = view.begin(&mut renderer, false).unwrap();
        let pq = WindowSquircleShader::pq(&mut renderer, true).unwrap();
        WindowSquircleShader::pq(&mut renderer, false).unwrap();
        // 192/255 PQ equivale a unos 1010 cd/m².
        let input = renderer.import_memory(&[192, 192, 192, 255], Fourcc::Abgr8888, (1, 1).into(), false).unwrap();
        {
            let mut bound = renderer.bind(&mut scene).unwrap();
            let mut frame = renderer.render(&mut bound, view.panel, Transform::Normal).unwrap();
            let black = Rectangle::from_size((4,4).into());
            let bright = Rectangle::new((8,0).into(), black.size);
            frame.clear(Color32F::new(1.0, 1.0, 1.0, 1.0), &[Rectangle::from_size(view.panel)]).unwrap();
            frame.clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[black]).unwrap();
            pq.apply_to_frame(&mut frame, bright.size, (0,0).into(), bright.size, 0);
            frame.render_texture_from_to(&input, Rectangle::from_size((1.0,1.0).into()), bright,
                &[black], &[black], Transform::Normal, 1.0, None, &[]).unwrap();
            frame.clear_tex_program_override();
            let _ = frame.finish().unwrap();
        }
        let mut panel: GlesTexture = renderer.create_buffer(Fourcc::Abgr2101010, (12,4).into()).unwrap();
        view.draw(&mut renderer, &scene, &mut panel, true).unwrap();
        let bound = renderer.bind(&mut panel).unwrap();
        let copy = renderer.copy_framebuffer(&bound, Rectangle::from_size((12,4).into()), Fourcc::Abgr2101010).unwrap();
        let pixels = renderer.map_texture(&copy).unwrap();
        for (x, expected) in [(2, 0), (6, 594), (10, 770)] {
            let pixel = u32::from_ne_bytes(pixels[4*x..4*x+4].try_into().unwrap());
            for shift in [0,10,20] {
                let value = ((pixel >> shift) & 1023u32) as i32;
                assert!((value - expected).abs() <= 4, "x={x}, canal {shift}: {value} vs {expected}");
            }
        }
    }

    /// Dibujado de verdad: la esquina roja de arriba a la izquierda acaba donde toca, y tocar ahí
    /// lleva de vuelta a ella.
    #[test]
    #[ignore = "necesita una gráfica"]
    fn the_image_turns_clockwise() {
        use smithay::backend::allocator::gbm::GbmDevice;
        use smithay::backend::egl::{EGLContext, EGLDisplay};
        use smithay::backend::renderer::ExportMem;

        let node = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128").unwrap();
        let display = unsafe { EGLDisplay::new(GbmDevice::new(node).unwrap()) }.unwrap();
        let mut renderer = unsafe { GlesRenderer::new(EGLContext::new(&display).unwrap()) }.unwrap();
        // Con la imagen girada 90° a la derecha, su esquina de arriba a la izquierda queda arriba a la derecha.
        for (rotation, corner) in [(0, (0.0, 0.0)), (90, (1.0, 0.0)), (180, (1.0, 1.0)), (270, (0.0, 1.0))] {
            let output = DisplayOutputConfig { rotation, ..Default::default() };
            let mut view = OutputView::new((400, 200).into(), Some(&output));
            let mut scene = view.begin(&mut renderer, true).unwrap();
            let shown = view.shown_size();
            {
                let mut bound = renderer.bind(&mut scene).unwrap();
                let mut frame = renderer.render(&mut bound, shown, Transform::Normal).unwrap();
                frame.clear(Color32F::new(0.0, 0.0, 1.0, 1.0), &[Rectangle::from_size(shown)]).unwrap();
                frame.clear(Color32F::new(1.0, 0.0, 0.0, 1.0), &[Rectangle::from_size((60, 40).into())]).unwrap();
                let _ = frame.finish().unwrap();
            }
            let mut panel: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, (400, 200).into()).unwrap();
            view.draw(&mut renderer, &scene, &mut panel, true).unwrap();
            let bound = renderer.bind(&mut panel).unwrap();
            let copy = renderer.copy_framebuffer(&bound, Rectangle::from_size((400, 200).into()), Fourcc::Abgr8888).unwrap();
            let px = renderer.map_texture(&copy).unwrap();
            for at in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                let (x, y) = ((at.0 * 379.0) as usize + 10, (at.1 * 179.0) as usize + 10);
                assert_eq!(px[(y * 400 + x) * 4] > 128, at == corner, "{rotation}° en {at:?}");
            }
            assert_eq!(turn_touch(corner.into(), rotation), (0.0, 0.0).into(), "{rotation}°");
        }
    }
}

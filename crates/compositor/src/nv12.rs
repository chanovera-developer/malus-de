//! Fotogramas de una grabación en NV12, el formato que comen los codificadores, convertidos en la gráfica.
//!
//! En RGBA, uno de 4K son 33 MB: solo leerlos, pasarlos a `ffmpeg` y devolverlos a la gráfica para que
//! los convierta no llega a 30 por segundo. En NV12 son 12 MB y no hay nada que convertir después.

use anyhow::{anyhow, Result};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::gles::{
    ffi, GlesMapping, GlesRenderer, GlesTarget, GlesTexProgram, GlesTexture, Uniform, UniformName, UniformType,
};
use smithay::backend::renderer::{
    Bind, Blit, Color32F, ExportMem, Frame, Offscreen, Renderer, TextureFilter,
};
use smithay::utils::{Buffer as BufferCoord, Physical, Rectangle, Size, Transform};

/// Cada píxel de la salida lleva cuatro bytes seguidos del fotograma: primero, las filas de luz (Y), y
/// debajo, las de color (U y V alternados, a la mitad de resolución). BT.709 de rango limitado.
const PACK_FRAG_SRC: &str = r#"#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif

#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif

uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

uniform vec2 u_size;

vec3 at(vec2 point) {
    // La textura se repite: sin tope, el borde izquierdo tomaría el color del derecho.
    return texture2D(tex, max(point, 0.5) / u_size).rgb;
}

float light(vec2 point) {
    return (16.0 + 219.0 * dot(at(point), vec3(0.2126, 0.7152, 0.0722))) / 255.0;
}

// El color de cada bloque de 2x2 va centrado en su columna izquierda, como lo espera H.264.
vec2 tone(vec2 corner) {
    vec3 color = 0.5 * (at(corner + vec2(0.0, 1.0)) + at(corner + vec2(1.0, 1.0)));
    float y = dot(color, vec3(0.2126, 0.7152, 0.0722));
    return (128.0 + 224.0 * vec2((color.b - y) / 1.8556, (color.r - y) / 1.5748)) / 255.0;
}

void main() {
    vec2 cell = floor(gl_FragCoord.xy);
    float x = cell.x * 4.0;
    if (cell.y < u_size.y) {
        float y = cell.y + 0.5;
        gl_FragColor = vec4(light(vec2(x + 0.5, y)), light(vec2(x + 1.5, y)), light(vec2(x + 2.5, y)), light(vec2(x + 3.5, y)));
    } else {
        float y = (cell.y - u_size.y) * 2.0;
        gl_FragColor = vec4(tone(vec2(x, y)), tone(vec2(x + 2.0, y)));
    }
}
"#;

/// Bytes de un fotograma. El ancho y el alto son pares.
pub fn frame_len(w: usize, h: usize) -> usize {
    w * h * 3 / 2
}

/// Lo que ocupa cada fila en la textura, de cuatro en cuatro bytes.
fn stride(w: usize) -> usize {
    w.next_multiple_of(4)
}

/// Añade a `out` el fotograma leído de la textura, sin el relleno de las filas. Falso si no cuadra.
pub fn copy_packed(pixels: &[u8], w: usize, h: usize, out: &mut Vec<u8>) -> bool {
    if w == 0 || pixels.len() != frame_len(stride(w), h) {
        return false;
    }
    if stride(w) == w {
        out.extend_from_slice(pixels);
    } else {
        pixels.chunks_exact(stride(w)).for_each(|row| out.extend_from_slice(&row[..w]));
    }
    true
}

/// La misma conversión sin la gráfica, por si no puede.
pub fn from_rgba(pixels: &[u8], w: usize, h: usize, out: &mut Vec<u8>) -> bool {
    if w == 0 || pixels.len() != w * h * 4 {
        return false;
    }
    let luma = |p: &[f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let at = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]].map(|v| f32::from(v) / 255.0)
    };
    let byte = |v: f32| (v + 0.5) as u8;
    out.reserve(frame_len(w, h));
    out.extend((0..w * h).map(|i| byte(16.0 + 219.0 * luma(&at(i % w, i / w)))));
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let mut color = [0.0; 3];
            for (dx, weight) in [(x.saturating_sub(1), 0.125), (x, 0.25), (x + 1, 0.125)] {
                for row in [y, y + 1] {
                    let p = at(dx, row);
                    (0..3).for_each(|c| color[c] += p[c] * weight);
                }
            }
            let y = luma(&color);
            out.push(byte(128.0 + 224.0 * (color[2] - y) / 1.8556));
            out.push(byte(128.0 + 224.0 * (color[0] - y) / 1.5748));
        }
    }
    true
}

pub struct Nv12Packer {
    program: GlesTexProgram,
    /// Copia de lo que se graba: de la pantalla no se puede leer mientras se dibuja.
    source: GlesTexture,
    packed: GlesTexture,
    size: Size<i32, Physical>,
    packed_size: Size<i32, Physical>,
}

impl Nv12Packer {
    pub fn new(renderer: &mut GlesRenderer, w: u32, h: u32) -> Result<Self> {
        let size = Size::from((w as i32, h as i32));
        let packed_size = Size::from((stride(w as usize) as i32 / 4, h as i32 * 3 / 2));
        let program = renderer
            .compile_custom_texture_shader(PACK_FRAG_SRC, &[UniformName::new("u_size", UniformType::_2f)])
            .map_err(|error| anyhow!("No se pudo compilar la conversión a NV12: {error:?}"))?;
        let mut texture = |size: Size<i32, Physical>| {
            renderer
                .create_buffer(Fourcc::Abgr8888, Size::<i32, BufferCoord>::from((size.w, size.h)))
                .map_err(|error| anyhow!("No se pudo crear la textura de la grabación: {error:?}"))
        };
        Ok(Self { program, source: texture(size)?, packed: texture(packed_size)?, size, packed_size })
    }

    /// Convierte ese trozo y empieza a leerlo. Las filas salen en el orden en que están en memoria.
    pub fn pack(
        &mut self,
        renderer: &mut GlesRenderer,
        target: &GlesTarget<'_>,
        region: Rectangle<i32, BufferCoord>,
    ) -> Result<GlesMapping> {
        {
            // Smithay deja sin búfer de lectura lo que ya se haya capturado, y de ahí saldría todo negro.
            // Copiar un píxel solo sirve para enlazar los dos; la copia buena va después.
            let mut source = renderer.bind(&mut self.source)?;
            let pixel = Rectangle::from_size((1, 1).into());
            renderer.blit(target, &mut source, pixel, pixel, TextureFilter::Nearest)?;
            let (x, y, w, h) = (region.loc.x, region.loc.y, self.size.w, self.size.h);
            let copied = renderer.with_context(|gl| unsafe {
                let mut from = 0;
                gl.GetIntegerv(ffi::READ_FRAMEBUFFER_BINDING, &mut from);
                if from == 0 {
                    return false; // La ventana del compositor anidado: solo se lee enlazando su superficie.
                }
                gl.ReadBuffer(ffi::COLOR_ATTACHMENT0);
                gl.Disable(ffi::SCISSOR_TEST);
                gl.BlitFramebuffer(x, y, x + w, y + h, 0, 0, w, h, ffi::COLOR_BUFFER_BIT, ffi::NEAREST);
                gl.GetError() == ffi::NO_ERROR
            })?;
            if !copied {
                return Err(anyhow!("No se pudo copiar la imagen"));
            }
        }
        let mut packed = renderer.bind(&mut self.packed)?;
        let area = Rectangle::from_size(self.packed_size);
        let mut frame = renderer.render(&mut packed, self.packed_size, Transform::Normal)?;
        // Los cuatro canales son datos: sobre cero, mezclar es lo mismo que escribir.
        frame.clear(Color32F::TRANSPARENT, &[area])?;
        frame.render_texture_from_to(
            &self.source,
            Rectangle::<i32, BufferCoord>::from_size((self.size.w, self.size.h).into()).to_f64(),
            area,
            &[area],
            &[area],
            Transform::Normal,
            1.0,
            Some(&self.program),
            &[Uniform::new("u_size", (self.size.w as f32, self.size.h as f32))],
        )?;
        let _ = frame.finish()?;
        let all = Rectangle::from_size((self.packed_size.w, self.packed_size.h).into());
        Ok(renderer.copy_framebuffer(&packed, all, Fourcc::Abgr8888)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grey_has_no_tone_and_colors_land_where_they_should() {
        let mut out = Vec::new();
        assert!(from_rgba(&[255; 4 * 4 * 2], 4, 2, &mut out));
        assert_eq!(out, [235, 235, 235, 235, 235, 235, 235, 235, 128, 128, 128, 128]);

        out.clear();
        let red: Vec<u8> = [255, 0, 0, 255].repeat(4);
        assert!(from_rgba(&red, 2, 2, &mut out));
        assert_eq!(out, [63, 63, 63, 63, 102, 240]);

        assert!(!from_rgba(&red, 4, 2, &mut out), "le faltan datos");
    }

    #[test]
    fn row_padding_does_not_reach_the_video() {
        // 6×2: cada fila ocupa 8 bytes en la textura.
        let pixels: Vec<u8> = (0..24).collect();
        let mut out = Vec::new();
        assert!(copy_packed(&pixels, 6, 2, &mut out));
        assert_eq!(out, [0, 1, 2, 3, 4, 5, 8, 9, 10, 11, 12, 13, 16, 17, 18, 19, 20, 21]);
        assert_eq!(out.len(), frame_len(6, 2));
        assert!(!copy_packed(&pixels[1..], 6, 2, &mut out));
    }

    /// La gráfica da lo mismo que la cuenta hecha a mano, también con un trozo que no empieza en la
    /// esquina y con un ancho que no es múltiplo de cuatro.
    #[test]
    #[ignore = "necesita una gráfica"]
    fn the_gpu_converts_like_the_cpu() {
        use smithay::backend::allocator::gbm::GbmDevice;
        use smithay::backend::egl::{EGLContext, EGLDisplay};
        use smithay::backend::renderer::ImportMem;

        let node = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128").unwrap();
        let display = unsafe { EGLDisplay::new(GbmDevice::new(node).unwrap()) }.unwrap();
        let mut renderer = unsafe { GlesRenderer::new(EGLContext::new(&display).unwrap()) }.unwrap();
        let (sw, sh) = (320usize, 200usize);
        let screen: Vec<u8> = (0..sw * sh)
            .flat_map(|i| {
                let (x, y) = (i % sw, i / sw);
                [(x * 7 + y) as u8, (y * 5) as u8, if (x / 3 + y / 2) % 2 == 0 { 230 } else { 20 }, 255]
            })
            .collect();
        let mut texture =
            renderer.import_memory(&screen, Fourcc::Abgr8888, (sw as i32, sh as i32).into(), false).unwrap();

        for (x, y, w, h) in [(0, 0, 320, 200), (13, 21, 150, 90), (1, 0, 64, 64)] {
            let part: Vec<u8> =
                (y..y + h).flat_map(|row| screen[(row * sw + x) * 4..(row * sw + x + w) * 4].to_vec()).collect();
            let mut expected = Vec::new();
            assert!(from_rgba(&part, w, h, &mut expected));

            let mut packer = Nv12Packer::new(&mut renderer, w as u32, h as u32).unwrap();
            let target = renderer.bind(&mut texture).unwrap();
            let region = Rectangle::new((x as i32, y as i32).into(), (w as i32, h as i32).into());
            // Como si se hubiera hecho una captura de pantalla justo antes.
            renderer.copy_framebuffer(&target, region, Fourcc::Abgr8888).unwrap();
            let mapping = packer.pack(&mut renderer, &target, region).unwrap();
            let mut got = Vec::new();
            assert!(copy_packed(renderer.map_texture(&mapping).unwrap(), w, h, &mut got));
            assert_eq!(got.len(), expected.len());
            let worst = got.iter().zip(&expected).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            let off = got.iter().zip(&expected).filter(|(a, b)| a.abs_diff(**b) > 1).count();
            assert_eq!(off, 0, "{w}×{h}: se aparta hasta {worst}");
        }
    }
}

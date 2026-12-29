//! El zoom de accesibilidad: agranda la pantalla donde está el puntero, a su alrededor.
//!
//! El punto que señala el puntero no se mueve de sitio, así que lo que se toca es lo que se ve y la entrada no
//! cambia. Se dibuja con el fotograma terminado y después de copiarlo: las capturas y las grabaciones salen
//! sin zoom.

use std::time::Instant;

use malus_de_common::accessibility::{InputAids, ZoomModifier};
use smithay::backend::renderer::gles::ffi;
use smithay::input::keyboard::{xkb::keysyms, Keysym, ModifiersState};
use smithay::utils::{Logical, Physical, Point, Size};

use crate::state::MalusState;
use crate::theme_transition::{compile_shader, link_program};

/// Lo que agranda cada pulsación, y lo que agranda activarlo la primera vez.
const STEP: f64 = 1.35;
const START: f64 = 2.0;
const MOST: f64 = 16.0;
/// Lo que tarda en llegar, en segundos: el tiempo en que recorre dos tercios de lo que falta.
const EASE: f64 = 0.07;
/// Cuánto agranda cada unidad de la rueda (una muesca son 15).
const WHEEL: f64 = 0.012;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ZoomKey {
    Toggle,
    In,
    Out,
}

/// ⌥⌘8, ⌥⌘= y ⌥⌘−, con el `+` y el `−` que tenga cada teclado.
pub fn shortcut(modifiers: &ModifiersState, sym: Keysym, raw: &[Keysym]) -> Option<ZoomKey> {
    if !modifiers.logo || !modifiers.alt || modifiers.ctrl {
        return None;
    }
    raw.iter().chain([&sym]).find_map(|sym| match sym.raw() {
        keysyms::KEY_8 | keysyms::KEY_KP_8 => Some(ZoomKey::Toggle),
        keysyms::KEY_equal | keysyms::KEY_plus | keysyms::KEY_KP_Add => Some(ZoomKey::In),
        keysyms::KEY_minus | keysyms::KEY_KP_Subtract => Some(ZoomKey::Out),
        _ => None,
    })
}

pub struct Zoom {
    keys: bool,
    wheel: Option<ZoomModifier>,
    factor: f64,
    target: f64,
    /// El último aumento con el que se vio algo, para volver a él.
    last: f64,
    ticked: Option<Instant>,
    /// Dónde estaba el puntero en el último fotograma.
    seen: Option<Point<f64, Logical>>,
}

impl Default for Zoom {
    fn default() -> Self {
        Self { keys: false, wheel: None, factor: 1.0, target: 1.0, last: START, ticked: None, seen: None }
    }
}

impl Zoom {
    pub fn configure(&mut self, aids: &InputAids) {
        self.keys = aids.zoom_keys;
        self.wheel = aids.zoom_wheel;
        if !self.keys && self.wheel.is_none() {
            self.target = 1.0;
        }
    }

    pub fn uses_keys(&self) -> bool {
        self.keys
    }

    /// Si la rueda agranda con estos modificadores.
    pub fn takes_wheel(&self, modifiers: &ModifiersState) -> bool {
        match self.wheel {
            Some(ZoomModifier::Control) => modifiers.ctrl,
            Some(ZoomModifier::Option) => modifiers.alt,
            Some(ZoomModifier::Command) => modifiers.logo,
            None => false,
        }
    }

    pub fn press(&mut self, key: ZoomKey) {
        match key {
            ZoomKey::Toggle => self.show(self.target <= 1.0),
            ZoomKey::In => self.aim(self.target * STEP),
            ZoomKey::Out => self.aim(self.target / STEP),
        }
    }

    pub fn show(&mut self, on: bool) {
        self.aim(if on { self.last } else { 1.0 });
    }

    pub fn turn_wheel(&mut self, amount: f64) {
        self.aim(self.target * (-amount * WHEEL).exp());
    }

    fn aim(&mut self, target: f64) {
        let target = if target < 1.02 { 1.0 } else { target.min(MOST) };
        if target > 1.0 {
            self.last = target;
        }
        self.target = target;
    }

    pub fn is_animating(&self) -> bool {
        self.factor != self.target
    }

    /// Cuánto se agranda ahora, si se agranda algo.
    pub fn factor(&self) -> Option<f64> {
        (self.factor > 1.0).then_some(self.factor)
    }

    /// Avanza hasta `now`. `true` si hay que volver a dibujar.
    fn tick(&mut self, now: Instant, pointer: Option<Point<f64, Logical>>) -> bool {
        let passed = self.ticked.replace(now).map_or(0.016, |t| now.duration_since(t).as_secs_f64().min(0.05));
        let moving = self.is_animating();
        if moving {
            // En proporción: de 1 a 2 se tarda lo mismo que de 2 a 4.
            let left = (self.target / self.factor).ln() * (-passed / EASE).exp();
            self.factor = if left.abs() < 0.002 { self.target } else { self.target * (-left).exp() };
        }
        let moved = std::mem::replace(&mut self.seen, pointer) != pointer;
        moving || (moved && self.factor > 1.0)
    }
}

impl MalusState {
    pub fn tick_zoom(&mut self, now: Instant) -> bool {
        if self.zoom.factor == 1.0 && self.zoom.target == 1.0 {
            self.zoom.ticked = None;
            return false;
        }
        let pointer = self.seat.get_pointer().map(|p| p.current_location());
        self.zoom.tick(now, pointer)
    }
}

const VERTEX: &str = r#"#version 300 es
precision highp float;
out vec2 v_at;
void main() {
    v_at = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    gl_Position = vec4(v_at * 2.0 - 1.0, 0.0, 1.0);
}
"#;

const FRAGMENT: &str = r#"#version 300 es
precision highp float;
in vec2 v_at;
out vec4 color;
uniform sampler2D u_frame;
uniform vec2 u_center;
uniform float u_factor;
void main() {
    color = vec4(texture(u_frame, u_center + (v_at - u_center) / u_factor).rgb, 1.0);
}
"#;

pub struct ZoomPass {
    program: ffi::types::GLuint,
    center: ffi::types::GLint,
    factor: ffi::types::GLint,
    copy: ffi::types::GLuint,
    size: (i32, i32),
}

impl ZoomPass {
    pub fn new(gl: &ffi::Gles2) -> Option<Self> {
        unsafe {
            let vertex = compile_shader(gl, ffi::VERTEX_SHADER, VERTEX)?;
            let fragment = compile_shader(gl, ffi::FRAGMENT_SHADER, FRAGMENT)?;
            let program = link_program(gl, vertex, fragment)?;
            gl.DeleteShader(vertex);
            gl.DeleteShader(fragment);
            let mut copy = 0;
            gl.GenTextures(1, &mut copy);
            Some(Self {
                program,
                center: gl.GetUniformLocation(program, c"u_center".as_ptr()),
                factor: gl.GetUniformLocation(program, c"u_factor".as_ptr()),
                copy,
                size: (0, 0),
            })
        }
    }

    /// Agranda lo que hay en el búfer en el que se está dibujando. Va sola en su pase: no guarda el estado de GL
    /// que Smithay vuelve a poner al empezar cada uno, solo el que no toca.
    pub fn draw(&mut self, gl: &ffi::Gles2, size: Size<i32, Physical>, center: (i32, i32), factor: f64) {
        if size.w <= 0 || size.h <= 0 {
            return;
        }
        let at = (center.0 as f32 / size.w as f32, center.1 as f32 / size.h as f32);
        unsafe {
            let mut program = 0;
            gl.GetIntegerv(ffi::CURRENT_PROGRAM, &mut program);
            let blend = gl.IsEnabled(ffi::BLEND);
            let scissor = gl.IsEnabled(ffi::SCISSOR_TEST);
            gl.ActiveTexture(ffi::TEXTURE0);
            gl.BindTexture(ffi::TEXTURE_2D, self.copy);
            if self.size != (size.w, size.h) {
                gl.TexImage2D(
                    ffi::TEXTURE_2D,
                    0,
                    ffi::RGBA as i32,
                    size.w,
                    size.h,
                    0,
                    ffi::RGBA,
                    ffi::UNSIGNED_BYTE,
                    std::ptr::null(),
                );
                for (name, value) in [
                    (ffi::TEXTURE_MIN_FILTER, ffi::LINEAR),
                    (ffi::TEXTURE_MAG_FILTER, ffi::LINEAR),
                    (ffi::TEXTURE_WRAP_S, ffi::CLAMP_TO_EDGE),
                    (ffi::TEXTURE_WRAP_T, ffi::CLAMP_TO_EDGE),
                ] {
                    gl.TexParameteri(ffi::TEXTURE_2D, name, value as i32);
                }
                self.size = (size.w, size.h);
            }
            gl.CopyTexSubImage2D(ffi::TEXTURE_2D, 0, 0, 0, 0, 0, size.w, size.h);
            gl.Viewport(0, 0, size.w, size.h);
            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::BLEND);
            gl.UseProgram(self.program);
            gl.Uniform2f(self.center, at.0, at.1);
            gl.Uniform1f(self.factor, factor as f32);
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
            gl.BindTexture(ffi::TEXTURE_2D, 0);
            gl.UseProgram(program as u32);
            if blend != ffi::FALSE {
                gl.Enable(ffi::BLEND);
            }
            if scissor != ffi::FALSE {
                gl.Enable(ffi::SCISSOR_TEST);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn on() -> Zoom {
        let mut zoom = Zoom::default();
        zoom.configure(&InputAids { zoom_keys: true, ..Default::default() });
        zoom
    }

    fn settle(zoom: &mut Zoom, mut now: Instant) -> usize {
        let mut frames = 0;
        while zoom.tick(now, None) {
            now += Duration::from_millis(16);
            frames += 1;
            assert!(frames < 120, "no llega a {}", zoom.target);
        }
        frames
    }

    #[test]
    fn goes_in_and_out_and_remembers_how_much() {
        let mut zoom = on();
        let now = Instant::now();
        zoom.press(ZoomKey::Toggle);
        assert!(settle(&mut zoom, now) > 5);
        assert_eq!(zoom.factor(), Some(START));
        zoom.press(ZoomKey::In);
        settle(&mut zoom, now);
        assert_eq!(zoom.factor(), Some(START * STEP));
        zoom.press(ZoomKey::Toggle);
        settle(&mut zoom, now);
        assert_eq!(zoom.factor(), None);
        zoom.press(ZoomKey::Toggle);
        settle(&mut zoom, now);
        assert_eq!(zoom.factor(), Some(START * STEP));
    }

    #[test]
    fn never_shrinks_nor_grows_without_end_and_turning_it_off_goes_back() {
        let mut zoom = on();
        zoom.press(ZoomKey::Out);
        assert_eq!(zoom.target, 1.0);
        zoom.turn_wheel(-10_000.0);
        assert_eq!(zoom.target, MOST);
        zoom.configure(&InputAids::default());
        settle(&mut zoom, Instant::now());
        assert_eq!(zoom.factor(), None);
    }

    #[test]
    fn redraws_when_the_pointer_moves_only_while_zoomed() {
        let mut zoom = on();
        let now = Instant::now();
        assert!(!zoom.tick(now, Some((5.0, 5.0).into())));
        zoom.press(ZoomKey::Toggle);
        settle(&mut zoom, now);
        assert!(zoom.tick(now, Some((9.0, 5.0).into())));
        assert!(!zoom.tick(now, Some((9.0, 5.0).into())));
    }
}

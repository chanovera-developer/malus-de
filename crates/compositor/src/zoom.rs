//! El zoom de accesibilidad: agranda la pantalla donde está el puntero en modo pantalla
//! completa, pantalla dividida o imagen dentro de otra (lupa flotante).
//!
//! Se activa con `⌥⌘8`/`⌥⌘=`/`⌥⌘−`, rueda + modificador, o gesto de trackpad (doble toque
//! con tres dedos para alternar y pellizco con tres dedos para ajustar el aumento).
//! Se dibuja con el fotograma terminado y después de copiarlo: las capturas y las grabaciones
//! salen sin zoom.

use std::time::{Duration, Instant};

use malus_de_common::accessibility::{InputAids, ZoomModifier, ZoomStyle};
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
/// Duración máxima de un toque de tres dedos y ventana entre los dos toques del gesto.
const THREE_TAP_MAX_HOLD: Duration = Duration::from_millis(320);
const THREE_DOUBLE_TAP_WINDOW: Duration = Duration::from_millis(450);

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
    trackpad: bool,
    style: ZoomStyle,
    style_dirty: bool,
    factor: f64,
    target: f64,
    /// El último aumento con el que se vio algo, para volver a él.
    last: f64,
    ticked: Option<Instant>,
    /// Dónde estaba el puntero en el último fotograma.
    seen: Option<Point<f64, Logical>>,
    /// Estado del gesto de trackpad (doble toque con tres dedos y pellizco con tres dedos).
    hold_begin: Option<Instant>,
    last_three_tap: Option<Instant>,
    pinch_active: bool,
    pinch_base: f64,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            keys: false,
            wheel: None,
            trackpad: false,
            style: ZoomStyle::FullScreen,
            style_dirty: false,
            factor: 1.0,
            target: 1.0,
            last: START,
            ticked: None,
            seen: None,
            hold_begin: None,
            last_three_tap: None,
            pinch_active: false,
            pinch_base: 1.0,
        }
    }
}

impl Zoom {
    pub fn configure(&mut self, aids: &InputAids) {
        self.keys = aids.zoom_keys;
        self.wheel = aids.zoom_wheel;
        self.trackpad = aids.zoom_trackpad;
        if self.style != aids.zoom_style {
            self.style = aids.zoom_style;
            if self.factor > 1.0 || self.target > 1.0 {
                self.style_dirty = true;
            }
        }
        if !self.trackpad {
            self.hold_begin = None;
            self.last_three_tap = None;
            self.pinch_active = false;
        }
        if !self.keys && self.wheel.is_none() && !self.trackpad {
            self.target = 1.0;
        }
    }

    pub fn uses_keys(&self) -> bool {
        self.keys
    }

    pub fn style(&self) -> ZoomStyle {
        self.style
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

    /// Inicio de gesto hold con tres dedos (libinput con tap-to-click desactivado).
    pub fn on_trackpad_hold_begin(&mut self, fingers: u32, now: Instant) -> bool {
        if !self.trackpad || fingers != 3 {
            return false;
        }
        self.hold_begin = Some(now);
        true
    }

    /// Fin de gesto hold con tres dedos: dos toques breves seguidos alternan el zoom.
    pub fn on_trackpad_hold_end(&mut self, cancelled: bool, now: Instant) -> bool {
        let Some(started) = self.hold_begin.take() else {
            return false;
        };
        if !cancelled && now.saturating_duration_since(started) <= THREE_TAP_MAX_HOLD {
            self.register_three_finger_tap(now);
        }
        true
    }

    /// Toque con tres dedos cuando tap-to-click está activado en libinput (`BTN_MIDDLE` sin dedos apoyados).
    pub fn on_trackpad_middle_tap(&mut self, now: Instant) -> bool {
        if !self.trackpad {
            return false;
        }
        self.register_three_finger_tap(now);
        true
    }

    fn register_three_finger_tap(&mut self, now: Instant) {
        if self
            .last_three_tap
            .take()
            .is_some_and(|prev| now.saturating_duration_since(prev) <= THREE_DOUBLE_TAP_WINDOW)
        {
            self.press(ZoomKey::Toggle);
        } else {
            self.last_three_tap = Some(now);
        }
    }

    /// Pellizco con tres dedos en trackpad para ajustar el nivel de zoom de forma continua.
    pub fn on_trackpad_pinch_begin(&mut self, fingers: u32) -> bool {
        if !self.trackpad || fingers != 3 {
            return false;
        }
        self.hold_begin = None;
        self.pinch_active = true;
        self.pinch_base = self.target;
        true
    }

    pub fn on_trackpad_pinch_update(&mut self, scale: f64) -> bool {
        if !self.pinch_active {
            return false;
        }
        self.aim(self.pinch_base * scale.max(0.05));
        true
    }

    pub fn on_trackpad_pinch_end(&mut self, cancelled: bool) -> bool {
        if !self.pinch_active {
            return false;
        }
        if cancelled {
            self.aim(self.pinch_base);
        }
        self.pinch_active = false;
        true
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
    fn tick_with_reduced(
        &mut self,
        now: Instant,
        pointer: Option<Point<f64, Logical>>,
        reduced_motion: bool,
    ) -> bool {
        let passed = self
            .ticked
            .replace(now)
            .map_or(0.016, |t| now.duration_since(t).as_secs_f64().min(0.05));
        let moving = self.is_animating();
        if moving {
            if reduced_motion {
                self.factor = self.target;
            } else {
                // En proporción: de 1 a 2 se tarda lo mismo que de 2 a 4.
                let left = (self.target / self.factor).ln() * (-passed / EASE).exp();
                self.factor =
                    if left.abs() < 0.002 { self.target } else { self.target * (-left).exp() };
            }
        }
        let style_changed = std::mem::take(&mut self.style_dirty);
        let moved = std::mem::replace(&mut self.seen, pointer) != pointer;
        moving || style_changed || (moved && self.factor > 1.0)
    }
}

impl MalusState {
    pub fn tick_zoom(&mut self, now: Instant) -> bool {
        if self.zoom.factor == 1.0 && self.zoom.target == 1.0 && !self.zoom.style_dirty {
            self.zoom.ticked = None;
            return false;
        }
        let pointer = self.seat.get_pointer().map(|p| p.current_location());
        let reduced = crate::state::is_reduced_motion();
        self.zoom.tick_with_reduced(now, pointer, reduced)
    }
}

/// Geometría de la lupa flotante (Imagen dentro de otra) en píxeles físicos:
/// `(cx, cy, half_w, half_h, radius)`.
pub fn compute_pip_lens(
    size: Size<i32, Physical>,
    center: (i32, i32),
    scale: f64,
) -> (f32, f32, f32, f32, f32) {
    let w = size.w as f32;
    let h = size.h as f32;
    let s = scale.max(1.0) as f32;
    let lens_w = (w * 0.36).min(520.0 * s).max((220.0 * s).min(w * 0.8));
    let lens_h = (h * 0.32).min(340.0 * s).max((150.0 * s).min(h * 0.8));
    let hw = lens_w * 0.5;
    let hh = lens_h * 0.5;
    let margin = 12.0 * s;
    let cx = (center.0 as f32).clamp(hw + margin, (w - hw - margin).max(hw + margin));
    let cy = (center.1 as f32).clamp(hh + margin, (h - hh - margin).max(hh + margin));
    let radius = (18.0 * s).min(hw.min(hh) * 0.45);
    (cx, cy, hw, hh, radius)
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
uniform vec2 u_size;
uniform vec2 u_center;
uniform float u_factor;
uniform int u_style;
uniform float u_scale;
uniform vec4 u_lens;
uniform float u_radius;

float sd_rounded_box(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

void main() {
    if (u_style == 1) {
        float reveal = clamp((u_factor - 1.0) / 0.15, 0.0, 1.0);
        float split_h = 0.32 * reveal;
        float px_y = v_at.y * u_size.y;
        float split_px = split_h * u_size.y;
        float border_px = max(1.0, 1.5 * u_scale);
        if (px_y < split_px - border_px * 0.5) {
            vec2 pane_center = vec2(0.5, split_h * 0.5);
            vec2 uv = clamp(u_center + (v_at - pane_center) / u_factor, vec2(0.0), vec2(1.0));
            color = vec4(texture(u_frame, uv).rgb, 1.0);
        } else if (px_y < split_px + border_px * 0.5) {
            vec3 base = texture(u_frame, v_at).rgb;
            color = vec4(mix(base, vec3(0.85, 0.88, 0.94), 0.65 * reveal), 1.0);
        } else {
            vec3 base = texture(u_frame, v_at).rgb;
            float below = px_y - (split_px + border_px * 0.5);
            float shadow = exp(-below / max(1.0, 6.0 * u_scale)) * 0.28 * reveal;
            color = vec4(base * (1.0 - shadow), 1.0);
        }
        return;
    }

    if (u_style == 2) {
        float reveal = clamp((u_factor - 1.0) / 0.12, 0.0, 1.0);
        vec3 base = texture(u_frame, v_at).rgb;
        vec2 frag_px = v_at * u_size;
        vec2 lens_center = u_lens.xy;
        vec2 lens_half = u_lens.zw;
        float d = sd_rounded_box(frag_px - lens_center, lens_half, u_radius);

        float shadow = exp(-max(d, 0.0) / max(1.0, 10.0 * u_scale)) * 0.34 * reveal;
        vec3 out_rgb = base * (1.0 - shadow);

        float inside = 1.0 - smoothstep(-0.75, 0.75, d);
        if (inside > 0.001) {
            vec2 center_px = u_center * u_size;
            vec2 uv = clamp((center_px + (frag_px - lens_center) / u_factor) / u_size, vec2(0.0), vec2(1.0));
            vec3 mag = texture(u_frame, uv).rgb;
            float rim_px = max(1.0, 1.5 * u_scale);
            float inner_ring = smoothstep(-rim_px * 2.0, -rim_px, d) * (1.0 - smoothstep(-rim_px * 0.3, 0.4, d));
            float outer_ring = smoothstep(-rim_px * 0.5, 0.0, d) * (1.0 - smoothstep(0.0, rim_px * 0.8, d));
            mag = mix(mag, vec3(1.0), inner_ring * 0.48);
            mag = mix(mag, vec3(0.0), outer_ring * 0.45);
            out_rgb = mix(out_rgb, mag, inside * reveal);
        }
        color = vec4(out_rgb, 1.0);
        return;
    }

    color = vec4(texture(u_frame, u_center + (v_at - u_center) / u_factor).rgb, 1.0);
}
"#;

pub struct ZoomPass {
    program: ffi::types::GLuint,
    u_size: ffi::types::GLint,
    center: ffi::types::GLint,
    factor: ffi::types::GLint,
    style: ffi::types::GLint,
    scale: ffi::types::GLint,
    lens: ffi::types::GLint,
    radius: ffi::types::GLint,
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
                u_size: gl.GetUniformLocation(program, c"u_size".as_ptr()),
                center: gl.GetUniformLocation(program, c"u_center".as_ptr()),
                factor: gl.GetUniformLocation(program, c"u_factor".as_ptr()),
                style: gl.GetUniformLocation(program, c"u_style".as_ptr()),
                scale: gl.GetUniformLocation(program, c"u_scale".as_ptr()),
                lens: gl.GetUniformLocation(program, c"u_lens".as_ptr()),
                radius: gl.GetUniformLocation(program, c"u_radius".as_ptr()),
                copy,
                size: (0, 0),
            })
        }
    }

    /// Agranda lo que hay en el búfer en el que se está dibujando según el `style` elegido.
    /// Va sola en su pase: no guarda el estado de GL que Smithay vuelve a poner al empezar cada uno.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        gl: &ffi::Gles2,
        size: Size<i32, Physical>,
        center: (i32, i32),
        factor: f64,
        style: ZoomStyle,
        scale: f64,
    ) {
        if size.w <= 0 || size.h <= 0 {
            return;
        }
        let at = (center.0 as f32 / size.w as f32, center.1 as f32 / size.h as f32);
        let style_id = match style {
            ZoomStyle::FullScreen => 0,
            ZoomStyle::SplitScreen => 1,
            ZoomStyle::PictureInPicture => 2,
        };
        let (lx, ly, lhw, lhh, lrad) = compute_pip_lens(size, center, scale);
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
            gl.Uniform2f(self.u_size, size.w as f32, size.h as f32);
            gl.Uniform2f(self.center, at.0, at.1);
            gl.Uniform1f(self.factor, factor as f32);
            gl.Uniform1i(self.style, style_id);
            gl.Uniform1f(self.scale, scale.max(1.0) as f32);
            gl.Uniform4f(self.lens, lx, ly, lhw, lhh);
            gl.Uniform1f(self.radius, lrad);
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

    fn on() -> Zoom {
        let mut zoom = Zoom::default();
        zoom.configure(&InputAids { zoom_keys: true, ..Default::default() });
        zoom
    }

    fn settle(zoom: &mut Zoom, mut now: Instant) -> usize {
        let mut frames = 0;
        while zoom.tick_with_reduced(now, None, false) {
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
        assert!(!zoom.tick_with_reduced(now, Some((5.0, 5.0).into()), false));
        zoom.press(ZoomKey::Toggle);
        settle(&mut zoom, now);
        assert!(zoom.tick_with_reduced(now, Some((9.0, 5.0).into()), false));
        assert!(!zoom.tick_with_reduced(now, Some((9.0, 5.0).into()), false));
    }

    #[test]
    fn trackpad_three_finger_double_tap_and_pinch_control_zoom() {
        let mut zoom = Zoom::default();
        zoom.configure(&InputAids {
            zoom_trackpad: true,
            zoom_style: ZoomStyle::PictureInPicture,
            ..Default::default()
        });
        assert_eq!(zoom.style(), ZoomStyle::PictureInPicture);

        let t0 = Instant::now();
        // Primer toque con tres dedos (hold corto) no activa todavía.
        assert!(zoom.on_trackpad_hold_begin(3, t0));
        assert!(zoom.on_trackpad_hold_end(false, t0 + Duration::from_millis(80)));
        assert_eq!(zoom.target, 1.0);

        // Segundo toque dentro de la ventana activa el zoom.
        let t1 = t0 + Duration::from_millis(220);
        assert!(zoom.on_trackpad_hold_begin(3, t1));
        assert!(zoom.on_trackpad_hold_end(false, t1 + Duration::from_millis(70)));
        assert_eq!(zoom.target, START);

        // Pellizco con tres dedos ajusta el nivel y respeta el límite.
        assert!(zoom.on_trackpad_pinch_begin(3));
        assert!(zoom.on_trackpad_pinch_update(1.5));
        assert!((zoom.target - START * 1.5).abs() < 1e-6);
        assert!(zoom.on_trackpad_pinch_end(false));

        // Doble toque por middle-tap (tap-to-click activado) vuelve a desactivar.
        let t2 = t1 + Duration::from_secs(1);
        assert!(zoom.on_trackpad_middle_tap(t2));
        assert!(zoom.on_trackpad_middle_tap(t2 + Duration::from_millis(180)));
        assert_eq!(zoom.target, 1.0);
    }

    #[test]
    fn pip_lens_clamps_inside_screen_edges() {
        let size = Size::from((2560, 1600));
        let (cx, cy, hw, hh, radius) = compute_pip_lens(size, (10, 10), 2.0);
        assert!(cx - hw >= 23.0);
        assert!(cy - hh >= 23.0);
        assert!(radius > 10.0);

        let (cx2, cy2, hw2, hh2, _) = compute_pip_lens(size, (2550, 1590), 2.0);
        assert!(cx2 + hw2 <= 2560.0 - 23.0);
        assert!(cy2 + hh2 <= 1600.0 - 23.0);
    }
}

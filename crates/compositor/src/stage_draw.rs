//! Dibujo del Organizador visual: cada ventana es una fotografía deformada en perspectiva, con su sombra
//! y la penumbra que la franja tiene en reposo.
//!
//! Se fotografía a tamaño real para volar y, al llegar a la franja, se queda en una copia reducida: ocupa
//! poco y no hay que leer la ventana entera en cada fotograma.

use std::ffi::CString;

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement;
use smithay::backend::renderer::gles::{ffi, GlesFrame, GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::draw_render_elements;
use smithay::backend::renderer::{Bind, Color32F, Frame, Offscreen, Renderer, Texture};
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Size, Transform};

use crate::app_switcher_bar::AppSwitcherBar;
use crate::blur::GaussianBlur;
use crate::cc_glass::WindowFrost;
use crate::jelly::POINTS;
use crate::shadow::{window_shadow_reach, window_shadow_style};
use crate::stage_manager::Shot;
use crate::stage_pose::{Camera, Pose, ICON};
use crate::state::MalusState;
use crate::window_corners::WindowSquircleShader;

/// Penumbra de una miniatura en su borde de fuera y en el de dentro. En macOS es 0,16 y 0,315; a petición
/// del usuario es un tercio, porque dejaba grises las ventanas claras.
const SHADE: (f64, f64) = (0.05, 0.11);
/// Radio de las esquinas de una miniatura, en puntos: encogido, el de la ventana casi no se vería.
const THUMB_RADIUS: f64 = 5.0;
/// Sombra de una miniatura, respecto a la de una ventana.
const THUMB_SHADOW: f64 = 0.4;
/// Lo que se nota esa sombra, respecto a la de una ventana.
const THUMB_DIM: f64 = 0.45;
/// La copia reducida lleva el doble de píxeles de los que ocupa, para que quede nítida al inclinarla.
const SHARPNESS: f64 = 2.0;
/// Celdas por lado con las que se dibuja una ventana de gelatina, contando las del margen de la sombra.
const CELLS: i32 = 26;
/// Recorrido en el que el icono se funde al salir de la franja.
const ICON_FADE: f64 = 0.6;

const VERT: &str = r#"#version 300 es
precision highp float;
uniform mat3 u_matrix;
uniform mat3 u_warp;
uniform vec2 u_size;
uniform float u_pad;
uniform highp int u_mesh;     // celdas por lado de una ventana de gelatina; 0 si va plana
uniform vec2 u_points[16];    // cuánto se aparta cada punto de su malla (`jelly`)
out vec2 v_at;
out vec2 v_screen;

vec4 weights(float t) {
    float s = 1.0 - t;
    return vec4(s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t);
}

vec2 bend(vec2 uv) {
    vec4 across = weights(uv.x);
    vec4 down = weights(uv.y);
    vec2 sum = vec2(0.0);
    for (int i = 0; i < 16; i++) {
        sum += u_points[i] * across[i % 4] * down[i / 4];
    }
    return sum;
}

// La primera celda y la última son el margen de la sombra; las demás se reparten la ventana.
float grid(int i, float size) {
    if (i == 0) {
        return -u_pad;
    }
    return i == u_mesh ? size + u_pad : size * float(i - 1) / float(u_mesh - 2);
}

void main() {
    if (u_mesh > 0) {
        int k = gl_VertexID % 6;
        int cell = gl_VertexID / 6;
        ivec2 at = ivec2(cell % u_mesh, cell / u_mesh)
            + ivec2(k == 1 || k == 3 || k == 4 ? 1 : 0, k == 2 || k == 4 || k == 5 ? 1 : 0);
        v_at = vec2(grid(at.x, u_size.x), grid(at.y, u_size.y));
        v_screen = (u_warp * vec3(v_at, 1.0)).xy + bend(clamp(v_at / u_size, 0.0, 1.0));
        gl_Position = vec4((u_matrix * vec3(v_screen, 1.0)).xy, 0.0, 1.0);
        return;
    }
    vec2 corner = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    v_at = mix(vec2(-u_pad), u_size + u_pad, corner);
    v_screen = vec2(0.0);
    vec3 p = u_matrix * (u_warp * vec3(v_at, 1.0));
    gl_Position = vec4(p.xy, 0.0, p.z);
}
"#;

const FRAG: &str = concat!(
    r#"#version 300 es
precision highp float;
in vec2 v_at;
in vec2 v_screen;
out vec4 color;

uniform sampler2D u_tex;
uniform vec2 u_size;       // ventana, en píxeles a su tamaño real
uniform vec2 u_tex_size;
uniform vec2 u_photo;      // lo que ocupa la imagen, desde la esquina de arriba a la izquierda
uniform float u_radius;
uniform float u_round;     // esquinas que se recortan aquí, además de las que ya trae la imagen
uniform vec2 u_shade;      // penumbra a la izquierda y a la derecha
uniform float u_alpha;
uniform vec4 u_shadow;     // difusión, caída, opacidad y contacto; como la sombra de las ventanas

// Cristal: el mismo de una ventana en su sitio (`WINDOW_FRAG_SRC` en `cc_glass`), pero se recorta y se
// dobla en el plano de la ventana, y el fondo se lee donde cae cada punto en la pantalla.
uniform int u_glass_on;
uniform mat3 u_warp;
uniform highp int u_mesh;
uniform sampler2D u_near;
uniform sampler2D u_wide;
uniform vec4 u_region;
uniform float u_top_down;
uniform vec4 u_tile;
uniform float u_glass_radius;
uniform float u_scale;
uniform vec4 u_paper;

// Mientras una ventana encaja, su imagen puede ser menor que ella: lo que falta se rellena.
uniform int u_fill_on;     // 0, nada; 1, color liso; 2, esmerilado
uniform vec4 u_fill;
uniform float u_fill_left; // dónde empieza

uniform vec4 u_crop;       // el trozo de la imagen que se enseña, tal cual; todo ceros, la imagen entera
"#,
    crate::cc_glass::squircle_glsl!(),
    r#"
vec4 glass() {
    vec2 b = u_tile.zw * 0.5;
    vec2 p = v_at - u_tile.xy - b;
    vec3 s = body(p, b, clamp(u_glass_radius, 0.0, min(b.x, b.y)));
    float cover = clamp(0.5 - s.x / max(fwidth(s.x), 1e-4), 0.0, 1.0);
    vec2 bent = v_at - s.yz * 22.0 * exp(-max(-s.x / u_scale, 0.0) / 7.0) * u_scale;
    vec3 at = u_mesh > 0 ? vec3(v_screen + bent - v_at, 1.0) : u_warp * vec3(bent, 1.0);
    vec2 t = (at.xy / at.z - u_region.xy) / u_region.zw;
    if (u_top_down < 0.5) {
        t.y = 1.0 - t.y;
    }
    vec3 c = mix(texture(u_wide, t).rgb, texture(u_near, t).rgb, 0.36);
    float luma = dot(c, LUMA);
    c = clamp(vec3(luma) + (c - vec3(luma)) * 1.7, 0.0, 1.0);
    c = mix(c, u_paper.rgb, u_paper.a);
    float noise = fract(52.9829189 * fract(dot(floor(gl_FragCoord.xy), vec2(0.06711056, 0.00583715))));
    c += vec3((noise - 0.5) * 1.5 / 255.0);
    return vec4(clamp(c, 0.0, 1.0) * cover, cover);
}

vec4 filler() {
    vec3 c = u_fill.rgb;
    if (u_fill_on == 2) {
        vec2 t = (v_screen - u_region.xy) / u_region.zw;
        if (u_top_down < 0.5) {
            t.y = 1.0 - t.y;
        }
        c = mix(texture(u_near, clamp(t, 0.0, 1.0)).rgb, c, u_fill.a);
    }
    return vec4(c, 1.0) * step(u_fill_left, v_at.x);
}

float box(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}

float squircle(vec2 p, vec2 b, float r) {
    vec2 d = abs(p) - b + vec2(r);
    if (d.x <= 0.0 || d.y <= 0.0) {
        return max(d.x, d.y) - r;
    }
    return pow(pow(d.x, 4.2) + pow(d.y, 4.2), 1.0 / 4.2) - r;
}

vec4 shot(vec2 uv, vec2 dx, vec2 dy) {
    float footprint = max(length(dx * u_tex_size), length(dy * u_tex_size));
    if (footprint < 1.25) {
        return texture(u_tex, uv);
    }
    // Reducir tomando un solo punto dejaría los textos hechos arena.
    vec4 sum = vec4(0.0);
    for (int i = 0; i < 4; i++) {
        for (int j = 0; j < 4; j++) {
            vec2 k = (vec2(float(i), float(j)) - 1.5) * 0.25;
            sum += textureLod(u_tex, uv + dx * k.x + dy * k.y, 0.0);
        }
    }
    return sum / 16.0;
}

void main() {
    if (u_crop.z > 0.0) {
        float edge = squircle(v_at - u_size * 0.5, u_size * 0.5, u_round);
        float cover = u_round > 0.0 ? clamp(0.5 - edge / max(fwidth(edge), 1e-4), 0.0, 1.0) : 1.0;
        color = texture(u_tex, u_crop.xy + v_at * u_crop.zw) * u_alpha * cover;
        return;
    }
    vec2 uv = v_at / u_photo;
    vec2 dx = dFdx(uv);
    vec2 dy = dFdy(uv);
    vec2 b = u_size * 0.5;
    vec2 p = v_at - b;

    float edge = squircle(p, b, min(u_round, min(b.x, b.y)));
    float cover = clamp(0.5 - edge / max(fwidth(edge), 1e-4), 0.0, 1.0);
    vec4 window = shot(clamp(uv, 0.0, 1.0), dx, dy);
    if (u_fill_on > 0) {
        window *= step(uv.x, 1.0) * step(uv.y, 1.0);
    }
    if (u_glass_on == 1) {
        window += glass() * (1.0 - window.a);
    }
    if (u_fill_on > 0) {
        window += filler() * (1.0 - window.a);
    }
    window *= cover;
    window.rgb *= 1.0 - mix(u_shade.x, u_shade.y, clamp(v_at.x / u_size.x, 0.0, 1.0));

    float shadow = 0.0;
    if (u_shadow.z > 0.0) {
        float r = min(max(u_radius, u_round), min(b.x, b.y));
        float contact = max(box(p - vec2(0.0, u_shadow.y * 0.2), b, r), 0.0) / max(u_shadow.x * 0.22, 2.0);
        float ambient = max(box(p - vec2(0.0, u_shadow.y), b, r), 0.0) / max(u_shadow.x * 0.85, 6.0);
        shadow = (exp(-contact * contact) * u_shadow.w + exp(-ambient * ambient) * 0.72) * u_shadow.z;
        // Solo por fuera: bajo una ventana translúcida no hay sombra.
        shadow *= smoothstep(-1.5, 0.0, box(p, b, r));
    }
    color = (window + vec4(0.0, 0.0, 0.0, shadow * (1.0 - window.a))) * u_alpha;
}
"#
);

#[derive(Debug)]
struct Program {
    id: ffi::types::GLuint,
    matrix: ffi::types::GLint,
    warp: ffi::types::GLint,
    size: ffi::types::GLint,
    pad: ffi::types::GLint,
    mesh: ffi::types::GLint,
    points: ffi::types::GLint,
    tex: ffi::types::GLint,
    tex_size: ffi::types::GLint,
    photo: ffi::types::GLint,
    radius: ffi::types::GLint,
    round: ffi::types::GLint,
    shade: ffi::types::GLint,
    alpha: ffi::types::GLint,
    shadow: ffi::types::GLint,
    glass_on: ffi::types::GLint,
    near: ffi::types::GLint,
    wide: ffi::types::GLint,
    region: ffi::types::GLint,
    top_down: ffi::types::GLint,
    tile: ffi::types::GLint,
    glass_radius: ffi::types::GLint,
    scale: ffi::types::GLint,
    paper: ffi::types::GLint,
    fill_on: ffi::types::GLint,
    fill: ffi::types::GLint,
    fill_left: ffi::types::GLint,
    crop: ffi::types::GLint,
}

/// Una ventana lista para pintarse. Todo en píxeles físicos.
pub(crate) struct Quad {
    texture: GlesTexture,
    /// De la ventana a la pantalla.
    warp: [f32; 9],
    size: (f32, f32),
    pad: f32,
    radius: f32,
    round: f32,
    shade: (f32, f32),
    alpha: f32,
    shadow: [f32; 4],
    glass: Option<GlassTile>,
    scale: f32,
    /// Cuánto se aparta cada punto de su malla, si es de gelatina (ver [`crate::jelly`]).
    bend: Option<[[f32; 2]; POINTS]>,
    /// Lo que ocupa la imagen, si no es la ventana entera (ver [`Quad::framed`]).
    photo: Option<(f32, f32)>,
    fill: Option<Fill>,
    /// Trozo de la imagen que se enseña, sin sombra ni cristal: dónde empieza y lo que avanza por píxel.
    crop: [f32; 4],
}

/// Con qué se rellena lo que la imagen no cubre.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fill {
    color: [f32; 4],
    left: f32,
}

impl Quad {
    /// Una ventana en su sitio, doblada según `points`.
    pub(crate) fn bent(
        shot: &Shot,
        rect: Rectangle<f64, Physical>,
        points: [[f32; 2]; POINTS],
        active: bool,
        scale: f64,
        radius: Option<i32>,
    ) -> Self {
        let size = (rect.size.w as f32, rect.size.h as f32);
        let (spread, drop, dim) = window_shadow_style(active, scale);
        Self {
            texture: shot.texture.clone(),
            warp: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, rect.loc.x as f32, rect.loc.y as f32, 1.0],
            size,
            pad: window_shadow_reach(scale) as f32,
            radius: radius.unwrap_or(0) as f32,
            round: 0.0,
            shade: (0.0, 0.0),
            alpha: 1.0,
            // Sin esquinas redondeadas (a pantalla completa) tampoco hay sombra.
            shadow: if radius.is_some() { [spread, drop, dim, 0.28] } else { [0.0; 4] },
            glass: glass_tile(shot, size, scale),
            scale: scale as f32,
            bend: Some(points),
            photo: None,
            fill: None,
            crop: [0.0; 4],
        }
    }

    /// Una imagen sin sombra ni cristal, doblada según `points` y con las esquinas recortadas.
    pub(crate) fn cut_out(
        texture: GlesTexture,
        rect: Rectangle<i32, Physical>,
        points: [[f32; 2]; POINTS],
        radius: f32,
    ) -> Self {
        Self {
            texture,
            warp: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, rect.loc.x as f32, rect.loc.y as f32, 1.0],
            size: (rect.size.w as f32, rect.size.h as f32),
            // Sitio para el borde suavizado.
            pad: 2.0,
            radius: 0.0,
            round: radius,
            shade: (0.0, 0.0),
            alpha: 1.0,
            shadow: [0.0; 4],
            glass: None,
            scale: 1.0,
            bend: Some(points),
            photo: None,
            fill: None,
            crop: [0.0; 4],
        }
    }

    /// Un trozo de una imagen mayor. `crop` dice de dónde sale; con `badge`, se enseña también lo que
    /// sobresale hasta ahí, y entonces no se recortan las esquinas.
    pub(crate) fn cropped(
        texture: GlesTexture,
        rect: Rectangle<i32, Physical>,
        points: [[f32; 2]; POINTS],
        crop: [f32; 4],
        radius: f32,
        badge: f32,
        alpha: f32,
    ) -> Self {
        let (pad, round) = if badge > 0.0 { (badge, 0.0) } else { (2.0, radius) };
        Self { crop, pad, alpha, ..Self::cut_out(texture, rect, points, round) }
    }

    /// Con la sombra a esa parte de su fuerza.
    pub(crate) fn shadowed(mut self, amount: f32) -> Self {
        self.shadow[2] *= amount;
        self
    }

    /// La imagen se queda a su tamaño, arriba a la izquierda, aunque la ventana mida otra cosa: lo que
    /// sobra se recorta y lo que falta se rellena.
    pub(crate) fn framed(mut self, shot: &Shot, dark: bool) -> Self {
        let of = shot.texture.size();
        let photo = (of.w as f32, of.h as f32);
        if (photo.0 - self.size.0).abs() < 1.0 && (photo.1 - self.size.1).abs() < 1.0 {
            return self;
        }
        self.photo = Some(photo);
        // Las esquinas de la imagen quedan fuera o a medio camino.
        self.round = self.radius;
        if let Some(((glass, _), tile)) = shot.glass.zip(self.glass.as_mut()) {
            let r = glass.rect;
            tile.tile = framed_tile(
                [r.loc.x as f32, r.loc.y as f32, r.size.w as f32, r.size.h as f32],
                photo,
                self.size,
            );
        }
        let left = self.glass.map_or(0.0, |g| g.tile[0] + g.tile[2]);
        let short = photo.0 + 1.0 <= self.size.0 || photo.1 + 1.0 <= self.size.1;
        if short && left < self.size.0 - 1.0 {
            let color = if dark { [0.11, 0.11, 0.13, 0.72] } else { [0.95, 0.95, 0.97, 0.78] };
            self.fill = Some(Fill { color, left });
        }
        self
    }

    /// Lo que ocupa en la pantalla lo que enseña el fondo esmerilado.
    fn frost_bounds(&self) -> Option<Rectangle<i32, Physical>> {
        if self.fill.is_none() {
            return self.glass_bounds();
        }
        let whole = GlassTile { tile: [0.0, 0.0, self.size.0, self.size.1], radius: 0.0, scale: 1.0, paper: [0.0; 4] };
        Some(self.stretched(whole.bounds(&self.warp)))
    }

    /// Lo que ocupa en la pantalla su parte de cristal.
    fn glass_bounds(&self) -> Option<Rectangle<i32, Physical>> {
        Some(self.stretched(self.glass?.bounds(&self.warp)))
    }

    fn stretched(&self, mut bounds: Rectangle<i32, Physical>) -> Rectangle<i32, Physical> {
        if let Some(points) = &self.bend {
            // La superficie nunca se aparta más que el punto que más se aparta.
            let span = |axis: usize| {
                points.iter().fold((0.0_f32, 0.0_f32), |(min, max), p| (min.min(p[axis]), max.max(p[axis])))
            };
            let ((left, right), (up, down)) = (span(0), span(1));
            bounds.loc += Point::from((left.floor() as i32, up.floor() as i32));
            bounds.size += Size::from(((right.ceil() - left.floor()) as i32, (down.ceil() - up.floor()) as i32));
        }
        bounds
    }
}

/// La parte de cristal de una imagen de `photo` cuando la ventana mide `size`: el borde que llegaba al
/// final de la imagen llega al de la ventana, y los demás no se mueven.
fn framed_tile([x, y, w, h]: [f32; 4], photo: (f32, f32), size: (f32, f32)) -> [f32; 4] {
    let reach = |start: f32, length: f32, photo: f32, size: f32| {
        let end = start + length;
        let end = if end > photo - 1.5 { size } else { end.min(size) };
        (end - start).max(1.0)
    };
    [x, y, reach(x, w, photo.0, size.0), reach(y, h, photo.1, size.1)]
}

/// La parte de cristal de una fotografía dibujada a `full` píxeles.
fn glass_tile(shot: &Shot, full: (f32, f32), scale: f64) -> Option<GlassTile> {
    let (glass, of) = shot.glass?;
    let (kx, ky) = (full.0 / of.w.max(1) as f32, full.1 / of.h.max(1) as f32);
    let r = glass.rect;
    Some(GlassTile {
        tile: [r.loc.x as f32 * kx, r.loc.y as f32 * ky, r.size.w as f32 * kx, r.size.h as f32 * ky],
        radius: glass.corner_radius,
        scale: scale as f32,
        paper: glass.tone?.paper(),
    })
}

/// La parte de cristal de una ventana, en sus píxeles.
#[derive(Clone, Copy)]
struct GlassTile {
    /// x, y, ancho y alto.
    tile: [f32; 4],
    radius: f32,
    scale: f32,
    paper: [f32; 4],
}

impl GlassTile {
    /// Lo que ocupa en la pantalla.
    fn bounds(&self, warp: &[f32; 9]) -> Rectangle<i32, Physical> {
        let [x, y, w, h] = self.tile;
        let (mut min, mut max) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for (u, v) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
            let at = |row: usize| warp[row] * u + warp[3 + row] * v + warp[6 + row];
            let (px, py) = (at(0) / at(2), at(1) / at(2));
            min = (min.0.min(px), min.1.min(py));
            max = (max.0.max(px), max.1.max(py));
        }
        let (left, top) = (min.0.round() as i32, min.1.round() as i32);
        Rectangle::new((left, top).into(), (max.0.round() as i32 - left, max.1.round() as i32 - top).into())
    }
}

impl Program {
    fn new(gl: &ffi::Gles2) -> Option<Self> {
        unsafe {
            let id = crate::black_hole::link_program(gl, VERT, FRAG, "Organizador visual")?;
            let at = |name: &str| {
                let name = CString::new(name).unwrap();
                gl.GetUniformLocation(id, name.as_ptr())
            };
            Some(Self {
                id,
                matrix: at("u_matrix"),
                warp: at("u_warp"),
                size: at("u_size"),
                pad: at("u_pad"),
                mesh: at("u_mesh"),
                points: at("u_points"),
                tex: at("u_tex"),
                tex_size: at("u_tex_size"),
                photo: at("u_photo"),
                radius: at("u_radius"),
                round: at("u_round"),
                shade: at("u_shade"),
                alpha: at("u_alpha"),
                shadow: at("u_shadow"),
                glass_on: at("u_glass_on"),
                near: at("u_near"),
                wide: at("u_wide"),
                region: at("u_region"),
                top_down: at("u_top_down"),
                tile: at("u_tile"),
                glass_radius: at("u_glass_radius"),
                scale: at("u_scale"),
                paper: at("u_paper"),
                fill_on: at("u_fill_on"),
                fill: at("u_fill"),
                fill_left: at("u_fill_left"),
                crop: at("u_crop"),
            })
        }
    }

    /// `frost` es el fondo de su parte de cristal, ya esmerilado.
    fn draw(&self, gl: &ffi::Gles2, projection: &[f32; 9], quad: &Quad, frost: Option<WindowFrost>) {
        let tex_size = quad.texture.size();
        unsafe {
            let mut scissor = 0;
            let mut cull = 0;
            let mut blend = 0;
            gl.GetIntegerv(ffi::SCISSOR_TEST, &mut scissor);
            gl.GetIntegerv(ffi::CULL_FACE, &mut cull);
            gl.GetIntegerv(ffi::BLEND, &mut blend);
            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::CULL_FACE);
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(ffi::ONE, ffi::ONE_MINUS_SRC_ALPHA, ffi::ONE, ffi::ONE_MINUS_SRC_ALPHA);
            if gl.VertexAttribDivisor.is_loaded() {
                gl.VertexAttribDivisor(0, 0);
                gl.VertexAttribDivisor(1, 0);
            }
            gl.DisableVertexAttribArray(0);
            gl.DisableVertexAttribArray(1);
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);

            gl.UseProgram(self.id);
            gl.ActiveTexture(ffi::TEXTURE0);
            gl.BindTexture(ffi::TEXTURE_2D, quad.texture.tex_id());
            for (key, value) in [
                (ffi::TEXTURE_MIN_FILTER, ffi::LINEAR),
                (ffi::TEXTURE_MAG_FILTER, ffi::LINEAR),
                (ffi::TEXTURE_WRAP_S, ffi::CLAMP_TO_EDGE),
                (ffi::TEXTURE_WRAP_T, ffi::CLAMP_TO_EDGE),
            ] {
                gl.TexParameteri(ffi::TEXTURE_2D, key, value as i32);
            }
            gl.UniformMatrix3fv(self.matrix, 1, ffi::FALSE, projection.as_ptr());
            gl.UniformMatrix3fv(self.warp, 1, ffi::FALSE, quad.warp.as_ptr());
            gl.Uniform2f(self.size, quad.size.0, quad.size.1);
            gl.Uniform1f(self.pad, quad.pad);
            gl.Uniform1i(self.tex, 0);
            gl.Uniform2f(self.tex_size, tex_size.w as f32, tex_size.h as f32);
            gl.Uniform1f(self.radius, quad.radius);
            gl.Uniform1f(self.round, quad.round);
            gl.Uniform2f(self.shade, quad.shade.0, quad.shade.1);
            gl.Uniform1f(self.alpha, quad.alpha);
            gl.Uniform4fv(self.shadow, 1, quad.shadow.as_ptr());
            gl.Uniform1i(self.near, 1);
            gl.Uniform1i(self.wide, 2);
            let photo = quad.photo.unwrap_or(quad.size);
            gl.Uniform2f(self.photo, photo.0, photo.1);
            gl.Uniform1i(self.fill_on, quad.fill.map_or(0, |_| if frost.is_some() { 2 } else { 1 }));
            if let Some(fill) = quad.fill {
                gl.Uniform4fv(self.fill, 1, fill.color.as_ptr());
                gl.Uniform1f(self.fill_left, fill.left);
            }
            gl.Uniform1i(self.glass_on, i32::from(quad.glass.is_some() && frost.is_some()));
            if let Some(frost) = &frost {
                gl.ActiveTexture(ffi::TEXTURE1);
                gl.BindTexture(ffi::TEXTURE_2D, frost.near);
                gl.ActiveTexture(ffi::TEXTURE2);
                gl.BindTexture(ffi::TEXTURE_2D, frost.wide);
                let r = frost.region.to_f64();
                gl.Uniform4f(self.region, r.loc.x as f32, r.loc.y as f32, r.size.w as f32, r.size.h as f32);
                gl.Uniform1f(self.top_down, f32::from(u8::from(frost.top_down)));
            }
            if let Some(glass) = &quad.glass {
                gl.Uniform4fv(self.tile, 1, glass.tile.as_ptr());
                gl.Uniform1f(self.glass_radius, glass.radius);
                gl.Uniform1f(self.scale, glass.scale);
                gl.Uniform4fv(self.paper, 1, glass.paper.as_ptr());
            }
            gl.Uniform4fv(self.crop, 1, quad.crop.as_ptr());
            gl.Uniform1i(self.mesh, if quad.bend.is_some() { CELLS } else { 0 });
            if let Some(points) = &quad.bend {
                gl.Uniform2fv(self.points, POINTS as i32, points.as_ptr().cast());
                gl.DrawArrays(ffi::TRIANGLES, 0, CELLS * CELLS * 6);
            } else {
                gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
            }

            if frost.is_some() {
                for unit in [ffi::TEXTURE2, ffi::TEXTURE1] {
                    gl.ActiveTexture(unit);
                    gl.BindTexture(ffi::TEXTURE_2D, 0);
                }
                gl.ActiveTexture(ffi::TEXTURE0);
            }
            gl.BindTexture(ffi::TEXTURE_2D, 0);
            gl.UseProgram(0);
            if blend == 0 {
                gl.Disable(ffi::BLEND);
            }
            if scissor != 0 {
                gl.Enable(ffi::SCISSOR_TEST);
            }
            if cull != 0 {
                gl.Enable(ffi::CULL_FACE);
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct Painter {
    /// `Some(None)`: el programa no compila aquí.
    program: Option<Option<Program>>,
    icons: AppSwitcherBar,
}

impl Painter {
    /// Los iconos del Dock han cambiado: se vuelven a buscar.
    pub fn forget_apps(&mut self) {
        self.icons.forget_apps();
    }

    /// Compila el programa si hace falta. `false` si aquí no compila.
    pub(crate) fn is_ready(&mut self, renderer: &mut GlesRenderer) -> bool {
        self.program.get_or_insert_with(|| renderer.with_context(Program::new).ok().flatten()).is_some()
    }

    /// Pinta una ventana con su cristal, que enseña lo que ya está dibujado debajo.
    pub(crate) fn paint(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        projection: &[f32; 9],
        screen: Size<i32, Physical>,
        blur: Option<&mut GaussianBlur>,
        quad: &Quad,
    ) {
        let Some(Some(program)) = &self.program else { return };
        let _ = frame.with_context(|gl| {
            let frost = quad.frost_bounds().zip(blur).and_then(|(bounds, blur)| {
                blur.window_frost(gl, projection, screen, bounds, quad.scale)
            });
            program.draw(gl, projection, quad, frost);
        });
    }
}

/// La franja y lo que vuela, para un fotograma de una pantalla.
#[derive(Default)]
pub struct StageFrame {
    cards: Vec<(Quad, Vec<MemoryRenderBufferRenderElement<GlesRenderer>>)>,
}

impl StageFrame {
    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }
}

/// Lo que hay que saber de la pantalla para dibujar en ella.
#[derive(Clone, Copy)]
pub struct Canvas<'a> {
    pub output: &'a str,
    pub geo: Rectangle<i32, Logical>,
    pub screen: Size<i32, Physical>,
    pub scale: f64,
    /// Radio de las esquinas de las ventanas.
    pub radius: Option<i32>,
    pub dark: bool,
    /// Opacidad de todas las ventanas.
    pub alpha: f32,
}

/// Fotografía lo que haga falta y calcula dónde va cada ventana.
pub fn prepare(
    state: &mut MalusState,
    renderer: &mut GlesRenderer,
    squircle: Option<&WindowSquircleShader>,
    mut blur: Option<&mut GaussianBlur>,
    canvas: Canvas<'_>,
) -> StageFrame {
    let mut painted = StageFrame::default();
    let order = state.stage.draw_order(canvas.output);
    if order.is_empty() || canvas.alpha <= 0.001 {
        return painted;
    }
    state.stage.painter.is_ready(renderer);
    for id in order {
        take_shot(state, renderer, squircle, blur.as_deref_mut(), canvas, id);
        let Some((camera, hidden)) = state.stage.strip(canvas.output).map(|s| (*s.camera(), s.hidden())) else {
            continue;
        };
        let Some(sprite) = state.stage.sprite(id) else { continue };
        let Some(shot) = sprite.shot.clone() else { continue };
        let (pose, size, far) = (sprite.pose(&camera, hidden), sprite.size, sprite.far.x);
        let scale = canvas.scale;
        let alpha = sprite.show.x.clamp(0.0, 1.0) * f64::from(canvas.alpha);
        let lit = Light { far, shade: sprite.turn.x.clamp(0.0, 1.0) * (1.0 - sprite.hover.x), alpha };
        let quad = card(&shot, &pose, size, &camera, lit, scale, canvas.radius);
        let fade = (1.0 - far / ICON_FADE).clamp(0.0, 1.0) * alpha;
        let icons = if fade > 0.0 { sprite.icons.clone() } else { Vec::new() };
        let places: Vec<(Point<f64, Physical>, f32)> = (0..icons.len())
            .map(|i| (pose.icon(size, &camera, far, i).to_physical(scale), fade as f32))
            .collect();
        let side = (ICON * scale).round() as i32;
        let icons = if icons.is_empty() {
            Vec::new()
        } else {
            state.stage.painter.icons.icons_at(renderer, &icons, &state.dock_cfg.apps, side, canvas.dark, &places)
        };
        painted.cards.push((quad, icons));
    }
    painted
}

/// Cómo se ve una ventana: lo lejos que está de la franja, cuánta penumbra lleva y su opacidad.
#[derive(Clone, Copy)]
struct Light {
    far: f64,
    shade: f64,
    alpha: f64,
}

fn card(
    shot: &Shot,
    pose: &Pose,
    size: Size<f64, Logical>,
    camera: &Camera,
    light: Light,
    scale: f64,
    radius: Option<i32>,
) -> Quad {
    let warp = pose.warp(size, camera).0;
    // El programa trabaja en píxeles de la ventana a tamaño real: (u, v) y el resultado se escalan.
    let mut m = [0.0; 9];
    for (i, v) in m.iter_mut().enumerate() {
        let (column, row) = (i / 3, i % 3);
        let from = if column < 2 { 1.0 / scale } else { 1.0 };
        let to = if row < 2 { scale } else { 1.0 };
        *v = (warp[i] * from * to) as f32;
    }
    let near = 1.0 - light.far.clamp(0.0, 1.0);
    let (outer, inner) = ((SHADE.0 * light.shade) as f32, (SHADE.1 * light.shade) as f32);
    // La sombra va con la ventana: para que a su tamaño mida lo justo, se agranda al encogerla.
    let (spread, drop, dim) = window_shadow_style(true, scale);
    let grow = ((1.0 - near * (1.0 - THUMB_SHADOW)) / pose.scale.max(0.01)) as f32;
    let dim = dim * (1.0 - near * (1.0 - THUMB_DIM)) as f32;
    let full = ((size.w * scale) as f32, (size.h * scale) as f32);
    Quad {
        texture: shot.texture.clone(),
        warp: m,
        size: full,
        pad: window_shadow_reach(scale) as f32 * grow,
        radius: radius.unwrap_or(0) as f32,
        round: if radius.is_some() { (THUMB_RADIUS * scale * near / pose.scale.max(0.01)) as f32 } else { 0.0 },
        shade: if camera.right { (inner, outer) } else { (outer, inner) },
        alpha: light.alpha as f32,
        shadow: [spread * grow, drop * grow, dim, 0.28],
        glass: glass_tile(shot, full, scale),
        scale: scale as f32,
        bend: None,
        photo: None,
        fill: None,
        crop: [0.0; 4],
    }
}

fn take_shot(
    state: &mut MalusState,
    renderer: &mut GlesRenderer,
    squircle: Option<&WindowSquircleShader>,
    blur: Option<&mut GaussianBlur>,
    canvas: Canvas<'_>,
    id: u64,
) {
    let Some(sprite) = state.stage.sprite(id) else { return };
    let (window, place, size, large) = (sprite.window.clone(), sprite.place, sprite.size, sprite.is_large());
    let mut shot = sprite.shot.clone();
    let mut tries = sprite.tries;
    if shot.is_none() {
        let bar = if crate::state::window_uses_ssd(&window) { crate::ssd::SSD_TITLEBAR_HEIGHT } else { 0 };
        let loc = canvas.geo.loc + place.to_i32_round() + Point::from((0, bar));
        match crate::capture::capture_window_offscreen(
            renderer,
            &mut state.ssd,
            squircle,
            blur,
            &window,
            loc,
            canvas.geo.loc,
            canvas.screen,
            canvas.scale,
            canvas.radius,
            canvas.dark,
            None,
        ) {
            Ok(captured) => {
                let of = captured.texture.size();
                let glass = captured.glass.map(|g| (g, (of.w, of.h).into()));
                shot = Some(Shot { texture: captured.texture, full: true, glass });
                tries = 0;
            }
            Err(error) => {
                tries = tries.saturating_add(1);
                tracing::debug!("Organizador visual: sin imagen de la ventana {id}: {error:#}");
            }
        }
    }
    if !large {
        if let Some(full) = shot.as_ref().filter(|s| s.full) {
            let fit = crate::stage_pose::thumb_scale(size) * canvas.scale * SHARPNESS;
            let program = state.stage.painter.program.as_ref().and_then(Option::as_ref);
            if let Some(small) = program.and_then(|p| reduce(p, renderer, &full.texture, size, fit)) {
                shot = Some(Shot { texture: small, full: false, glass: full.glass });
            }
        }
    }
    if let Some(sprite) = state.stage.sprite_mut(id) {
        sprite.shot = shot;
        sprite.tries = tries;
    }
}

/// Copia más pequeña, a `fit` píxeles por punto. `None` si no merece la pena.
fn reduce(
    program: &Program,
    renderer: &mut GlesRenderer,
    texture: &GlesTexture,
    size: Size<f64, Logical>,
    fit: f64,
) -> Option<GlesTexture> {
    let old = texture.size();
    let (w, h) = ((size.w * fit).ceil().max(1.0) as i32, (size.h * fit).ceil().max(1.0) as i32);
    if w >= old.w || h >= old.h {
        return None;
    }
    let mut small: GlesTexture =
        renderer.create_buffer(Fourcc::Abgr8888, Size::<i32, Buffer>::from((w, h))).ok()?;
    {
        let mut target = renderer.bind(&mut small).ok()?;
        let mut frame = renderer.render(&mut target, (w, h).into(), Transform::Normal).ok()?;
        frame.clear(Color32F::TRANSPARENT, &[Rectangle::from_size((w, h).into())]).ok()?;
        let projection = *frame.projection();
        let quad = Quad {
            texture: texture.clone(),
            warp: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            size: (w as f32, h as f32),
            pad: 0.0,
            radius: 0.0,
            round: 0.0,
            shade: (0.0, 0.0),
            alpha: 1.0,
            shadow: [0.0; 4],
            glass: None,
            scale: 1.0,
            bend: None,
            photo: None,
            fill: None,
            crop: [0.0; 4],
        };
        frame.with_context(|gl| program.draw(gl, &projection, &quad, None)).ok()?;
        let _ = frame.finish().ok()?;
    }
    Some(small)
}

/// Pinta lo preparado, de atrás adelante.
pub fn draw(
    painter: &Painter,
    frame: &mut GlesFrame<'_, '_>,
    projection: &[f32; 9],
    screen: Size<i32, Physical>,
    damage: &[Rectangle<i32, Physical>],
    mut blur: Option<&mut GaussianBlur>,
    stage: &StageFrame,
) {
    for (quad, icons) in &stage.cards {
        // De una en una: el cristal enseña también las que ya están debajo.
        painter.paint(frame, projection, screen, blur.as_deref_mut(), quad);
        if !icons.is_empty() {
            let _ = draw_render_elements(frame, 1.0, icons, damage);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sidebar_keeps_its_width_and_reaches_the_new_foot() {
        let photo = (1500.0, 1600.0);
        assert_eq!(framed_tile([0.0, 0.0, 440.0, 1600.0], photo, (1880.0, 1360.0)), [0.0, 0.0, 440.0, 1360.0]);
        // La ventana entera sigue siendo entera.
        assert_eq!(framed_tile([0.0, 0.0, 1500.0, 1600.0], photo, (1880.0, 1700.0)), [0.0, 0.0, 1880.0, 1700.0]);
    }
    use crate::cc_glass::{WindowGlass, WindowTone};
    use crate::magic_lamp::GenieGlass;
    use smithay::backend::renderer::{ExportMem, ImportMem};

    const SCREEN: (i32, i32) = (1000, 600);

    /// Sobre un fondo rojo a la izquierda y azul a la derecha, con rayas, dibuja y lee la pantalla.
    fn on_stripes(
        renderer: &mut GlesRenderer,
        way: Transform,
        paint: impl FnOnce(&mut GlesFrame<'_, '_>, &[f32; 9]),
    ) -> Vec<u8> {
        let screen = Size::<i32, Physical>::from(SCREEN);
        let mut target: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, SCREEN.into()).unwrap();
        let mut bound = renderer.bind(&mut target).unwrap();
        let mut frame = renderer.render(&mut bound, screen, way).unwrap();
        frame.clear(Color32F::new(0.7, 0.1, 0.1, 1.0), &[Rectangle::from_size(screen)]).unwrap();
        let mut fill = |x: i32, y: i32, w: i32, h: i32, color| {
            let r = Rectangle::new((x, y).into(), (w, h).into());
            frame.draw_solid(r, &[Rectangle::from_size(r.size)], color).unwrap();
        };
        fill(500, 0, 500, 600, Color32F::new(0.1, 0.1, 0.7, 1.0));
        for y in (300..600).step_by(40) {
            fill(200, y, 800, 20, Color32F::new(0.9, 0.9, 0.9, 1.0));
        }
        let projection = *frame.projection();
        paint(&mut frame, &projection);
        let _ = frame.finish().unwrap();
        let copy =
            renderer.copy_framebuffer(&bound, Rectangle::from_size(SCREEN.into()), Fourcc::Abgr8888).unwrap();
        renderer.map_texture(&copy).unwrap().to_vec()
    }

    /// El cristal de una ventana en vuelo es, en su sitio, el mismo que el de la ventana de verdad: no
    /// salta al despegar ni al llegar. En la franja tiene el color de lo que hay detrás de ella.
    #[test]
    #[ignore = "necesita una gráfica"]
    fn glass_in_flight_is_the_glass_of_the_window() {
        use smithay::backend::allocator::gbm::GbmDevice;
        use smithay::backend::egl::{EGLContext, EGLDisplay};

        let node = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128").unwrap();
        let display = unsafe { EGLDisplay::new(GbmDevice::new(node).unwrap()) }.unwrap();
        let mut renderer = unsafe { GlesRenderer::new(EGLContext::new(&display).unwrap()) }.unwrap();
        let program = renderer.with_context(Program::new).unwrap().unwrap();
        let mut blur = renderer.with_context(GaussianBlur::new).unwrap().unwrap();
        let screen = Size::<i32, Physical>::from(SCREEN);
        let camera = Camera { screen: Size::from(SCREEN).to_f64(), right: false };

        // Una ventana de 500×400 con barra lateral transparente de 200.
        let (w, h, side) = (500, 400, 200);
        let pixels: Vec<u8> =
            (0..w * h).flat_map(|i| if i % w < side { [0; 4] } else { [120, 120, 120, 255] }).collect();
        let texture = renderer.import_memory(&pixels, Fourcc::Abgr8888, (w, h).into(), false).unwrap();
        let tone = WindowTone::Dark;
        let glass = GenieGlass {
            rect: Rectangle::from_size((side + 24, h).into()),
            corner_radius: 20.0,
            tone: Some(tone),
        };
        let shot = Shot { texture, full: true, glass: Some((glass, (w, h).into())) };
        let size = Size::<f64, Logical>::from((f64::from(w), f64::from(h)));
        let draw_card = |renderer: &mut GlesRenderer, way, blur: &mut GaussianBlur, pose: &Pose, light| {
            let quad = card(&shot, pose, size, &camera, light, 1.0, Some(20));
            on_stripes(renderer, way, |frame, projection| {
                frame
                    .with_context(|gl| {
                        let tile = quad.glass.unwrap();
                        let frost = blur.window_frost(gl, projection, screen, tile.bounds(&quad.warp), 1.0);
                        assert!(frost.is_some());
                        program.draw(gl, projection, &quad, frost);
                    })
                    .unwrap();
            })
        };
        let landed = Light { far: 1.0, shade: 0.0, alpha: 1.0 };
        for way in [Transform::Normal, Transform::Flipped180] {
            for x in [40, 250, 480, -60] {
                let y = 120;
                let rect = Rectangle::new((x, y).into(), glass.rect.size);
                let real = on_stripes(&mut renderer, way, |frame, projection| {
                    let real = WindowGlass { src: rect, dst: rect, radius: 20.0, scale: 1.0, tone, alpha: 1.0 };
                    frame
                        .with_context(|gl| {
                            blur.capture_background_region(gl, projection, screen, rect);
                            blur.render_window_glass(gl, projection, screen, &real);
                        })
                        .unwrap();
                });
                let pose = Pose::flat((f64::from(x), f64::from(y)).into(), size, &camera);
                let flying = draw_card(&mut renderer, way, &mut blur, &pose, landed);
                let mut worst = 0;
                for py in 0..h {
                    for px in 0..side {
                        // Fuera de la esquina hay sombra en vez de cristal.
                        let corner = px < 22 && !(22..h - 22).contains(&py);
                        if corner || px + x < 0 {
                            continue;
                        }
                        let row = if way == Transform::Normal { py + y } else { SCREEN.1 - 1 - py - y };
                        let at = ((row * SCREEN.0 + px + x) * 4) as usize;
                        worst = (0..3).map(|c| real[at + c].abs_diff(flying[at + c])).max().unwrap().max(worst);
                    }
                }
                println!("{way:?}, x = {x}: diferencia máxima {worst}/255");
                assert!(worst <= 2, "{way:?}, x = {x}: {worst}");
            }
        }

        let thumb = crate::stage_pose::thumb_pose(size, &camera, 150.0, 1.0, 0.0, 0.0, 0.0);
        let px = draw_card(&mut renderer, Transform::Normal, &mut blur, &thumb, Light { far: 0.0, ..landed });
        let at = (150 * SCREEN.0 as usize + 30) * 4;
        println!("miniatura: {:?}", &px[at..at + 4]);
        // El rojo del fondo, apagado por el papel oscuro, y nada del azul.
        assert!(px[at] > 90 && px[at + 2] < 40 && px[at + 3] == 255);
    }
}

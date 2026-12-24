//! Pipeline de desenfoque gaussiano de fondo acelerado por GPU
//!
//! Usa una reducción a media resolución y un filtro gaussiano separable para limitar
//! el coste de renderizado, con soporte para recorte squircle y anclaje proyectado.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

static REDUCE_TRANSPARENCY: AtomicBool = AtomicBool::new(false);

/// Activa/desactiva el modo «Reducir transparencia»: omite por completo capturas y pases de blur.
pub fn set_reduce_transparency(active: bool) {
    REDUCE_TRANSPARENCY.store(active, Ordering::Relaxed);
}

#[inline]
pub fn reduce_transparency_active() -> bool {
    REDUCE_TRANSPARENCY.load(Ordering::Relaxed)
}

use smithay::{
    backend::renderer::{
        element::{Element, Id, Kind, RenderElement},
        gles::{ffi, GlesError, GlesFrame, GlesRenderer},
        utils::{CommitCounter, DamageSet, OpaqueRegions},
        Color32F,
    },
    utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size},
};
use tracing::{error, info, warn};

const QUAD_VERT_SRC: &str = r#"#version 300 es
precision highp float;

out vec2 v_tex_coords;

void main() {
    float u = (gl_VertexID == 1 || gl_VertexID == 3) ? 1.0 : 0.0;
    float v = (gl_VertexID == 2 || gl_VertexID == 3) ? 1.0 : 0.0;
    v_tex_coords = vec2(u, v);
    gl_Position = vec4(u * 2.0 - 1.0, v * 2.0 - 1.0, 0.0, 1.0);
}
"#;

const DOWNSAMPLE_SRC: &str = r#"#version 300 es
precision highp float;

in vec2 v_tex_coords;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform vec2 u_halfpixel;
uniform float u_offset;
uniform vec4 u_source_rect;

void main() {
    vec2 source_coords = u_source_rect.xy + v_tex_coords * u_source_rect.zw;
    vec4 sum = texture(u_texture, source_coords) * 4.0;
    sum += texture(u_texture, source_coords - u_halfpixel.xy * u_offset);
    sum += texture(u_texture, source_coords + u_halfpixel.xy * u_offset);
    sum += texture(u_texture, source_coords + vec2(u_halfpixel.x, -u_halfpixel.y) * u_offset);
    sum += texture(u_texture, source_coords - vec2(u_halfpixel.x, -u_halfpixel.y) * u_offset);
    frag_color = sum / 8.0;
}
"#;

const GAUSSIAN_BLUR_SRC: &str = r#"#version 300 es
precision highp float;

in vec2 v_tex_coords;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform vec2 u_texel_size;
uniform vec2 u_direction;

void main() {
    const float BLUR_RADIUS_SCALE = 1.75;
    vec2 offset = u_texel_size * u_direction;
    vec4 sum = texture(u_texture, v_tex_coords) * 0.227027;
    sum += texture(u_texture, v_tex_coords + offset * (1.384615 * BLUR_RADIUS_SCALE)) * 0.316216;
    sum += texture(u_texture, v_tex_coords - offset * (1.384615 * BLUR_RADIUS_SCALE)) * 0.316216;
    sum += texture(u_texture, v_tex_coords + offset * (3.230769 * BLUR_RADIUS_SCALE)) * 0.070270;
    sum += texture(u_texture, v_tex_coords - offset * (3.230769 * BLUR_RADIUS_SCALE)) * 0.070270;
    frag_color = sum;
}
"#;

const BLIT_VERT_SRC: &str = r#"#version 300 es
precision highp float;

uniform mat3 u_matrix;
uniform vec4 u_blit_rect; // (loc.x, loc.y, size.w, size.h) visible en coordenadas físicas de pantalla
uniform vec4 u_win_rect;  // (loc.x, loc.y, size.w, size.h) ventana completa
uniform int u_is_drm;

out vec2 v_tex_coords;
out vec2 v_win_px;

void main() {
    float u = (gl_VertexID == 1 || gl_VertexID == 3) ? 1.0 : 0.0;
    float v = (gl_VertexID == 2 || gl_VertexID == 3) ? 1.0 : 0.0;

    vec2 screen_pos = u_blit_rect.xy + vec2(u * u_blit_rect.z, v * u_blit_rect.w);
    v_win_px = screen_pos - u_win_rect.xy;

    float tex_v = (u_is_drm == 1) ? v : (1.0 - v);
    v_tex_coords = vec2(u, tex_v);

    vec3 ndc = u_matrix * vec3(screen_pos, 1.0);
    gl_Position = vec4(ndc.xy, 0.0, 1.0);
}
"#;

const BLIT_FRAG_SRC: &str = concat!(
    r#"#version 300 es
precision highp float;

in vec2 v_tex_coords;
in vec2 v_win_px;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform sampler2D u_mask_texture;
uniform int u_use_mask;
uniform float u_opacity;
uniform float u_solid_mode;
uniform vec4 u_solid_color;
uniform vec2 u_win_size;
uniform float u_corner_radius;
uniform float u_bottom_corner_radius;
uniform float u_corner_exponent;
uniform float u_border_width;
uniform vec4 u_border_color;

float rounded_shape_sdf(vec2 p, vec2 b, float r) {
    vec2 d = abs(p) - b + vec2(r);
    if (d.x <= 0.0 || d.y <= 0.0) {
        return max(d.x, d.y) - r;
    }
    return pow(pow(d.x, u_corner_exponent) + pow(d.y, u_corner_exponent), 1.0 / u_corner_exponent) - r;
}

"#,
    crate::cc_glass::glass_rim_glsl!(),
    r#"
// Distancia (negativa dentro) y normal del contorno, con la distancia real también en las esquinas.
vec3 rounded_shape_edge(vec2 p, vec2 b, float r) {
    vec2 side = vec2(p.x < 0.0 ? -1.0 : 1.0, p.y < 0.0 ? -1.0 : 1.0);
    vec2 q = abs(p) - b + vec2(r);
    vec2 c = max(q, vec2(0.0));
    if (c.x > 0.0 && c.y > 0.0) {
        float l = pow(pow(c.x, u_corner_exponent) + pow(c.y, u_corner_exponent), 1.0 / u_corner_exponent);
        vec2 g = pow(c / l, vec2(u_corner_exponent - 1.0));
        float len = max(length(g), 1e-4);
        return vec3((l - r) / len, side * g / len);
    }
    return vec3(max(q.x, q.y) - r, (q.x > q.y) ? vec2(side.x, 0.0) : vec2(0.0, side.y));
}

void main() {
    if (u_use_mask == 1) {
        vec2 mask_uv = clamp(v_win_px / max(u_win_size, vec2(1.0)), vec2(0.0), vec2(1.0));
        float mask_alpha = texture(u_mask_texture, mask_uv).a * u_opacity;
        if (mask_alpha <= 0.001) {
            discard;
        }
        vec4 col = texture(u_texture, v_tex_coords);
        frag_color = vec4(col.rgb, mask_alpha);
        return;
    }

    // Filo fino: luz que se suma al fondo (x: ganancia) y contorno que lo oscurece (y: opacidad).
    if (u_solid_mode > 2.5) {
        vec2 half_size = u_win_size * 0.5;
        float r = min(u_corner_radius, min(half_size.x, half_size.y));
        vec3 edge = rounded_shape_edge(v_win_px - half_size, half_size, r);
        float d_pt = -edge.x / u_border_width;
        float half_px = 0.5 / u_border_width;
        float cover = clamp(0.5 - edge.x, 0.0, 1.0) * u_opacity;
        float light = menu_rim(edge.yz, d_pt, half_px) * u_solid_color.x * cover;
        float shade = band(d_pt, half_px, 0.0, 0.75) * u_solid_color.y * cover;
        if (light + shade <= 0.001) {
            discard;
        }
        frag_color = vec4(vec3(light), shade);
        return;
    }

    if (u_solid_mode > 1.5) {
        vec2 half_size = u_win_size * 0.5;
        vec2 p = v_win_px - half_size;
        float effective_r = (u_corner_radius > 1.0)
            ? min(u_corner_radius, min(half_size.x, half_size.y))
            : 0.0;
        float dist = (effective_r > 0.5)
            ? rounded_shape_sdf(p, half_size, effective_r)
            : max(abs(p.x) - half_size.x, abs(p.y) - half_size.y);
        float edge_aa = max(fwidth(dist), 1.0);
        float clip_mask = 1.0 - smoothstep(-edge_aa, 0.0, dist);
        if (clip_mask <= 0.001) {
            discard;
        }

        float scale = max(u_border_width, 1.0);
        float d_in = max(-dist, 0.0) / scale;

        // Zona de curva vertical: se extiende a lo largo de la curva de las esquinas y desaparece
        // a 0.0 antes de los laterales izquierdo y derecho sin importar la altura del menú o ventana.
        float curve_span = clamp(max(effective_r * 0.92, 16.0 * scale), 1.0, u_win_size.y * 0.44);
        float ft = 1.0 - clamp(v_win_px.y / curve_span, 0.0, 1.0);
        float fb = 1.0 - clamp((u_win_size.y - v_win_px.y) / curve_span, 0.0, 1.0);
        float top_fade = pow(ft, 1.65);
        float bot_fade = pow(fb, 1.65);

        float sheen_top = u_solid_color.b * pow(1.0 - clamp(v_win_px.y / (curve_span * 1.15), 0.0, 1.0), 2.1);
        float sheen_bot = u_solid_color.a * pow(1.0 - clamp((u_win_size.y - v_win_px.y) / (curve_span * 0.90), 0.0, 1.0), 2.1);

        float aa_l = 0.5 / scale;
        float r1 = 1.0 - smoothstep(2.60 - aa_l, 2.60 + aa_l, abs(d_in - 1.80));
        float r2 = 1.0 - smoothstep(1.50 - aa_l, 1.50 + aa_l, abs(d_in - 1.20));
        float r3 = 1.0 - smoothstep(0.65 - aa_l, 0.65 + aa_l, abs(d_in - 0.75));
        float r4 = 1.0 - smoothstep(0.45 - aa_l, 0.45 + aa_l, abs(d_in - 0.55));

        float peak = u_solid_color.r * top_fade + u_solid_color.g * bot_fade;
        float a = clamp(sheen_top + sheen_bot, 0.0, 1.0);
        float a1 = clamp(r1 * peak * 0.22, 0.0, 1.0); a = a1 + a * (1.0 - a1);
        float a2 = clamp(r2 * peak * 0.34, 0.0, 1.0); a = a2 + a * (1.0 - a2);
        float a3 = clamp(r3 * peak * 0.52, 0.0, 1.0); a = a3 + a * (1.0 - a3);
        float a4 = clamp(r4 * peak * 0.78, 0.0, 1.0); a = a4 + a * (1.0 - a4);

        float total_a = clamp(a, 0.0, 1.0) * clip_mask * u_opacity;
        if (total_a <= 0.001) {
            discard;
        }
        frag_color = vec4(1.0, 1.0, 1.0, total_a);
        return;
    }

    if (u_solid_mode > 0.5) {
        float alpha = 1.0;
        vec2 half_size = u_win_size * 0.5;
        vec2 p = v_win_px - half_size;
        float effective_r = (u_corner_radius > 1.0) ? min(u_corner_radius, min(half_size.x, half_size.y)) : 0.0;
        float dist = rounded_shape_sdf(p, half_size, effective_r);
        float edge_aa = max(fwidth(dist), 1.0);
        alpha = 1.0 - smoothstep(-edge_aa, 0.0, dist);

        if (u_border_width > 0.0) {
            float outer_mask = alpha;
            float inner_mask = 1.0 - smoothstep(-edge_aa, 0.0, dist + u_border_width);
            float border_mask = clamp(outer_mask - inner_mask, 0.0, 1.0);
            vec3 rgb = mix(u_solid_color.rgb, u_border_color.rgb, border_mask);
            float a = clamp(u_solid_color.a * inner_mask + u_border_color.a * border_mask, 0.0, 1.0);
            frag_color = vec4(rgb, a);
            return;
        }

        frag_color = vec4(u_solid_color.rgb, u_solid_color.a * alpha);
        return;
    }

    vec4 col = texture(u_texture, v_tex_coords);
    if (u_corner_radius > 1.0) {
        vec2 half_size = u_win_size * 0.5;
        vec2 p = v_win_px - half_size;
        float effective_r = min(u_corner_radius, min(half_size.x, half_size.y));
        float dist = rounded_shape_sdf(p, half_size, effective_r);
        float edge_aa = max(fwidth(dist), 1.0);
        float alpha = 1.0 - smoothstep(-edge_aa, 0.0, dist);
        frag_color = vec4(col.rgb, alpha * u_opacity);
    } else {
        frag_color = vec4(col.rgb, u_opacity);
    }
}
"#
);

/// Filo de la Terminal y de las barras laterales: ganancia de la luz de los menús y opacidad del contorno. En oscuro es solo luz;
/// en claro, un marco luminoso la recortaría del fondo, así que la perfila una sombra translúcida.
pub fn thin_rim_style(is_dark: bool) -> (f32, f32) {
    if is_dark { (1.0, 0.0) } else { (0.5, 0.16) }
}

/// Tarjetas del Centro de Control: radio del desenfoque esmerilado del cuerpo (px lógicos).
pub const CC_TILE_BODY_BLUR_PT: f32 = 9.0;
/// Tarjetas del Centro de Control: ganancia del ancho y el desplazamiento de la lente del borde.
pub const CC_TILE_LENS_GAIN: f32 = 1.35;
/// Telón del Centro de Control: cuánto se extiende más allá de su borde izquierdo (px lógicos).
pub const CC_BACKDROP_PAD_LEFT_PT: f64 = 56.0;
/// Telón del Centro de Control: cuánto se extiende más allá de su borde inferior (px lógicos).
pub const CC_BACKDROP_PAD_BOTTOM_PT: f64 = 80.0;

/// Opacidad del cristal de una tarjeta del Centro de Control según su progreso `t`: aparece casi
/// de golpe y ya con su tamaño final; el cristal se dibuja sobre el telón, no se funde.
pub fn cc_tile_glass_alpha(t: f32) -> f32 {
    (t.clamp(0.0, 1.0) * 6.0).min(1.0)
}

/// Morph de cristal líquido de la lente de una tarjeta según su progreso `t` (`0` = fondo nítido
/// y sin deformar, `1` = en reposo): la refracción del fondo crece, se pasa ~13 % y se asienta
/// con una ondulación amortiguada, como líquido que se posa sobre el fondo.
pub fn cc_tile_lens_morph(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t >= 1.0 {
        return 1.0;
    }
    1.0 - (-6.0 * t).exp() * (3.0 * std::f32::consts::PI * t).cos()
}
const BLUR_SLOT_COUNT: usize = 12;
const BLUR_DOWNSAMPLE_DIVISOR: i32 = 3;
const BLUR_GAUSSIAN_PASSES: usize = 3;
const LOCKSCREEN_BLUR_GAUSSIAN_PASSES: usize = 6;
pub(crate) const CAPTURE_PAD_PX: i32 = 32;

const REFRACT_VERT_SRC: &str = r#"#version 300 es
precision highp float;

uniform mat3 u_matrix;
uniform vec4 u_blit_rect;
uniform vec4 u_win_rect;
uniform float u_is_drm;

out vec2 v_tex_coords;
out vec2 v_win_px;

void main() {
    float u = (gl_VertexID == 1 || gl_VertexID == 3) ? 1.0 : 0.0;
    float v = (gl_VertexID == 2 || gl_VertexID == 3) ? 1.0 : 0.0;

    vec2 screen_pos = u_blit_rect.xy + vec2(u * u_blit_rect.z, v * u_blit_rect.w);
    v_win_px = screen_pos - u_win_rect.xy;

    float tex_v = (u_is_drm > 0.5) ? v : (1.0 - v);
    v_tex_coords = vec2(u, tex_v);

    vec3 ndc = u_matrix * vec3(screen_pos, 1.0);
    gl_Position = vec4(ndc.xy, 0.0, 1.0);
}
"#;

const REFRACT_FRAG_SRC: &str = r#"#version 300 es
precision highp float;

in vec2 v_tex_coords;
in vec2 v_win_px;
out vec4 frag_color;

uniform sampler2D u_source_texture;
uniform vec4 u_blit_rect;
uniform vec4 u_source_rect;
uniform vec4 u_source_bounds;
uniform vec2 u_source_tex_size;
uniform vec2 u_win_size;
uniform float u_is_drm;
uniform float u_corner_radius;
uniform float u_bottom_corner_radius;
uniform float u_corner_exponent;
uniform float u_refract_strength;
uniform float u_refract_scale;
uniform float u_opacity;
// Centro de Control: radio (px lógicos) del desenfoque esmerilado del cuerpo; 0 = cristal nítido del Dock.
uniform float u_body_blur_px;
// Centro de Control: ganancia del ancho y el desplazamiento de la lente del borde; 1 = Dock.
uniform float u_lens_gain;
// Dock: borde reflejado de macOS Tahoe (1) en lugar de la lente que amplía hacia dentro (0).
uniform float u_dock_mirror;

float rounded_shape_sdf(vec2 p, vec2 b, float r) {
    vec2 d = abs(p) - b + vec2(r);
    if (d.x <= 0.0 || d.y <= 0.0) {
        return max(d.x, d.y) - r;
    }
    return pow(pow(d.x, u_corner_exponent) + pow(d.y, u_corner_exponent), 1.0 / u_corner_exponent) - r;
}

vec2 rounded_shape_grad(vec2 p, vec2 b, float r) {
    vec2 sp = vec2(p.x < 0.0 ? -1.0 : 1.0, p.y < 0.0 ? -1.0 : 1.0);
    vec2 d = abs(p) - b + vec2(r);
    if (d.x > 0.0 && d.y > 0.0) {
        // Normal óptica radial continua (curvatura circular C1 en esquinas redondeadas)
        // para que los extremos curvos de la cápsula envuelvan y doblen bordes horizontales
        // y verticales como cristal soplado real (estilo macOS Tahoe), manteniendo el recorte
        // exacto superelíptico en rounded_shape_sdf.
        float len = length(d);
        return (len > 1e-6) ? (sp * (d / len)) : (sp * 0.70710678);
    }
    if (d.x > d.y) {
        return vec2(sp.x, 0.0);
    }
    return vec2(0.0, sp.y);
}

vec3 sample_tahoe_glass(vec2 uv, vec2 texel, float radius_px) {
    vec2 clamped = clamp(uv, u_source_bounds.xy, u_source_bounds.zw);
    if (radius_px <= 0.35) {
        return texture(u_source_texture, clamped).rgb;
    }
    vec2 r = texel * radius_px;
    vec2 d = r * 0.70710678;
    vec3 c = texture(u_source_texture, clamped).rgb * 0.24;
    c += texture(u_source_texture, clamp(uv + vec2( r.x,  0.0), u_source_bounds.xy, u_source_bounds.zw)).rgb * 0.11;
    c += texture(u_source_texture, clamp(uv + vec2(-r.x,  0.0), u_source_bounds.xy, u_source_bounds.zw)).rgb * 0.11;
    c += texture(u_source_texture, clamp(uv + vec2( 0.0,  r.y), u_source_bounds.xy, u_source_bounds.zw)).rgb * 0.11;
    c += texture(u_source_texture, clamp(uv + vec2( 0.0, -r.y), u_source_bounds.xy, u_source_bounds.zw)).rgb * 0.11;
    c += texture(u_source_texture, clamp(uv + vec2( d.x,  d.y), u_source_bounds.xy, u_source_bounds.zw)).rgb * 0.08;
    c += texture(u_source_texture, clamp(uv + vec2(-d.x,  d.y), u_source_bounds.xy, u_source_bounds.zw)).rgb * 0.08;
    c += texture(u_source_texture, clamp(uv + vec2( d.x, -d.y), u_source_bounds.xy, u_source_bounds.zw)).rgb * 0.08;
    c += texture(u_source_texture, clamp(uv + vec2(-d.x, -d.y), u_source_bounds.xy, u_source_bounds.zw)).rgb * 0.08;
    return c;
}

// Desenfoque esmerilado amplio: disco de Vogel de 24 muestras con peso gaussiano y giro por píxel
// (ruido de gradiente entrelazado) para que no aparezcan copias fantasma de los bordes.
vec3 sample_frosted_glass(vec2 uv, vec2 texel, float radius_px) {
    float rot = 6.2831853 * fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))));
    vec3 acc = vec3(0.0);
    float wsum = 0.0;
    for (int i = 0; i < 24; i++) {
        float fi = float(i);
        float rn = sqrt((fi + 0.5) / 24.0);
        float th = fi * 2.39996323 + rot;
        vec2 o = vec2(cos(th), sin(th)) * rn * radius_px * texel;
        float w = exp(-2.0 * rn * rn);
        acc += texture(u_source_texture, clamp(uv + o, u_source_bounds.xy, u_source_bounds.zw)).rgb * w;
        wsum += w;
    }
    return acc / wsum;
}

// Esmerilado del Dock: espiral de Vogel de 48 muestras repartidas según una gaussiana, todas con el
// mismo peso. Sin giro por píxel (dejaría grano) ni rejilla (dejaría escalones en bordes rectos).
vec3 sample_dock_glass(vec2 uv, vec2 texel, float sigma_px) {
    vec3 acc = vec3(0.0);
    for (int i = 0; i < 48; i++) {
        float fi = float(i) + 0.5;
        float r = min(sqrt(-2.0 * log(1.0 - fi / 48.0)), 2.6) * sigma_px;
        float th = fi * 2.39996323;
        vec2 o = vec2(cos(th), sin(th)) * r * texel;
        acc += texture(u_source_texture, clamp(uv + o, u_source_bounds.xy, u_source_bounds.zw)).rgb;
    }
    return acc / 48.0;
}

vec3 sample_glass(vec2 uv, vec2 texel, float radius_px) {
    return (radius_px > 3.0)
        ? sample_frosted_glass(uv, texel, radius_px)
        : sample_tahoe_glass(uv, texel, radius_px);
}

void main() {
    vec2 half_size = u_win_size * 0.5;
    vec2 p = v_win_px - half_size;
    float r_raw = (p.y < 0.0) ? u_corner_radius : u_bottom_corner_radius;
    float effective_r = (r_raw > 1.0)
        ? min(r_raw, min(half_size.x, half_size.y))
        : 0.0;
    float dist = (effective_r > 0.5)
        ? rounded_shape_sdf(p, half_size, effective_r)
        : max(abs(p.x) - half_size.x, abs(p.y) - half_size.y);
    float edge_aa = max(fwidth(dist), 1.0);
    float alpha = 1.0 - smoothstep(-edge_aa, 0.0, dist);
    if (alpha <= 0.001) {
        discard;
    }

    float d_in = max(-dist, 0.0);
    float scale = max(u_refract_scale, 1.0);
    float strength = clamp(u_refract_strength, 0.0, 2.0);

    // Bisel óptico estilo macOS Tahoe Liquid Glass:
    // - Placa central casi plana con desenfoque cristalino muy sutil (~2px)
    // - Hombro perimetral convexo (~15-24px escalados) que magnifica ~1.8x el texto/bordes en el bisel
    // - Labio exterior pronunciado que envuelve bordes de ventanas alrededor de las puntas curvas
    float min_half = max(min(half_size.x, half_size.y), 1.0);
    float lens_gain = max(u_lens_gain, 0.1);
    float bezel_w = clamp(min_half * 0.46 * lens_gain, 15.0 * scale * lens_gain, 24.0 * scale * lens_gain);
    bezel_w = (lens_gain > 1.0) ? min(bezel_w, min_half) : bezel_w;
    float u = clamp(1.0 - d_in / bezel_w, 0.0, 1.0);
    float rim_mask = u * u * (3.0 - 2.0 * u);

    float y_sign = (u_is_drm > 0.5) ? 1.0 : -1.0;
    vec2 inv_src = vec2(1.0 / max(u_source_tex_size.x, 1.0), y_sign / max(u_source_tex_size.y, 1.0));
    vec2 base_src_uv = u_source_rect.xy + v_tex_coords * u_source_rect.zw;
    vec2 src_texel = 1.0 / max(u_source_tex_size, vec2(1.0));

    // Cristal nítido con veladura mínima en el centro y máxima claridad en el bisel refractado
    float frosted = step(0.01, u_body_blur_px);
    float glass_blur_px = mix(
        mix(1.95, 0.55, rim_mask),
        mix(u_body_blur_px, u_body_blur_px * 0.6, rim_mask),
        frosted) * scale;

    vec2 grad = rounded_shape_grad(p, half_size, effective_r);
    float corner_curve = abs(grad.x * grad.y) * 2.0;

    // Perfil físico en dos etapas: hombro convexo suave + labio rasante en el filo
    float shoulder_slope = (0.42 * u + 0.58 * u * u) * (1.28 * strength);
    float lip_u = smoothstep(0.45, 1.0, u);
    float lip_slope = (lip_u * lip_u / sqrt(max(1.0 - 0.85 * lip_u * lip_u, 0.15))) * (0.58 * strength);
    float inner_t = clamp(1.0 - d_in / min_half, 0.0, 1.0);
    float dome_slope = inner_t * 0.035 * strength;
    float total_slope = (shoulder_slope + lip_slope) * (1.0 + 0.22 * corner_curve) + dome_slope;

    vec3 N = normalize(vec3(grad * total_slope, 1.0));
    vec3 I = vec3(0.0, 0.0, -1.0);

    // Dispersión óptica sutil de cristal crown real (sin aberración arcoíris artificial sobre texto)
    float disp_ior = 0.012 * min(strength, 1.4) * (rim_mask * rim_mask);
    vec3 r_r = refract(I, N, 1.0 / (1.51 - disp_ior));
    vec3 r_g = refract(I, N, 1.0 / 1.51);
    vec3 r_b = refract(I, N, 1.0 / (1.51 + disp_ior));

    // Espesor óptico calibrado con bezel_w para replicar el estiramiento en el bisel superior
    // y el envolvimiento curvo de bordes de ventanas sobre las esquinas del Dock
    float thickness = bezel_w * (0.98 + 0.92 * strength) * lens_gain;
    float max_disp = bezel_w * (0.88 + 0.65 * strength) * lens_gain;
    vec2 off_r = clamp((r_r.xy / max(-r_r.z, 0.25)) * thickness, vec2(-max_disp), vec2(max_disp));
    vec2 off_g = clamp((r_g.xy / max(-r_g.z, 0.25)) * thickness, vec2(-max_disp), vec2(max_disp));
    vec2 off_b = clamp((r_b.xy / max(-r_b.z, 0.25)) * thickness, vec2(-max_disp), vec2(max_disp));

    vec3 glass_rgb;
    if (u_dock_mirror > 0.5) {
        // Cristal del Dock de macOS Tahoe. Constantes ajustadas por mínimos cuadrados sobre 11
        // capturas de una ventana bajando por detrás del Dock (error medio ~1,6/255), en px lógicos:
        // - Lente: s(d) = d + 18·(1 - d/12,5)². Junto al filo se ve, invertido, lo que hay a 18 px
        //   hacia dentro; en d ≈ 8 el fondo se pliega y a partir de 12,5 queda a escala 1:1.
        //   Nunca muestrea fuera de la forma.
        // - Dirección: la normal de una cápsula, no la de la esquina real. Por eso el borde de una
        //   ventana que cruza el Dock se curva al llegar a los extremos.
        // - Esmerilado ligero (σ ≈ 1,8): el texto de detrás aún se adivina.
        // - Tinte neutro: 25 % de gris 0,594 (blanco 255→229, negro 0→38).
        float band = min(12.5 * scale, min_half * 0.45);
        float tt = clamp(1.0 - d_in / band, 0.0, 1.0);
        float disp = 1.44 * band * clamp(strength / 0.65, 0.0, 2.0) * tt * tt;
        disp = min(disp, min_half);
        vec2 cap_d = max(abs(p) - half_size + vec2(min_half), vec2(0.0));
        float cap_len = length(cap_d);
        vec2 lens_n = (cap_len > 1e-4)
            ? vec2(p.x < 0.0 ? -1.0 : 1.0, p.y < 0.0 ? -1.0 : 1.0) * cap_d / cap_len
            : grad;
        // Paso de textura por píxel de pantalla, derivado del propio mapeo 1:1: así «hacia dentro»
        // lo es también en vertical, tanto en DRM como en Winit.
        vec2 uv_per_px = u_source_rect.zw / max(u_blit_rect.zw, vec2(1.0)) * vec2(1.0, y_sign);
        vec3 dock_rgb = sample_dock_glass(base_src_uv - lens_n * disp * uv_per_px, src_texel, 1.8 * scale);
        dock_rgb = mix(dock_rgb, vec3(0.594), 0.251);
        // Halo del filo y línea de luz en los bordes superior e inferior.
        float long_edge = grad.y * grad.y;
        dock_rgb += vec3(0.06 * exp(-d_in / (1.6 * scale)));
        dock_rgb += vec3(0.22 * long_edge * (1.0 - smoothstep(0.35 * scale, 0.9 * scale, d_in)));
        frag_color = vec4(clamp(dock_rgb, vec3(0.0), vec3(1.0)), alpha * u_opacity);
        return;
    } else if (frosted > 0.5) {
        // El desenfoque amplio ya difumina la dispersión cromática: una sola lectura basta.
        glass_rgb = sample_glass(base_src_uv + off_g * inv_src, src_texel, glass_blur_px);
    } else if (rim_mask > 0.01 && strength > 0.001) {
        vec2 src_uv_r = base_src_uv + off_r * inv_src;
        vec2 src_uv_g = base_src_uv + off_g * inv_src;
        vec2 src_uv_b = base_src_uv + off_b * inv_src;
        glass_rgb = vec3(
            sample_tahoe_glass(src_uv_r, src_texel, glass_blur_px).r,
            sample_tahoe_glass(src_uv_g, src_texel, glass_blur_px).g,
            sample_tahoe_glass(src_uv_b, src_texel, glass_blur_px).b
        );
    } else {
        vec2 src_uv_g = base_src_uv + off_g * inv_src;
        glass_rgb = sample_tahoe_glass(src_uv_g, src_texel, glass_blur_px);
    }

    // Transmisión óptica adaptativa a la luminancia:
    // - Sobre ventanas blancas puras (#fff): atenúa sutilmente hacia cristal neutro (~0.90) para no fundirse
    // - Sobre fondos oscuros: realza levemente claridad y saturación óptica sin velo lechoso
    float luma = dot(glass_rgb, vec3(0.2126, 0.7152, 0.0722));
    glass_rgb = clamp(mix(vec3(luma), glass_rgb, 1.06 + 0.06 * rim_mask), vec3(0.0), vec3(1.0));

    float bright_w = smoothstep(0.55, 0.96, luma);
    float body_tint = 1.0 - 0.10 * bright_w;
    float dark_lift = (1.0 - bright_w) * 0.032;
    glass_rgb = clamp(glass_rgb * body_tint + vec3(dark_lift), vec3(0.0), vec3(1.0));

    // Sombreado volumétrico muy sutil del bisel sobre superficies blancas para acusar el relieve 3D
    float bevel_shade = smoothstep(0.15, 0.95, u) * (1.0 - smoothstep(0.88, 1.0, u));
    glass_rgb *= (1.0 - 0.022 * bevel_shade * bright_w);

    // Reflexión Fresnel rasante + cáustica inferior y filo especular direccional
    float fresnel = pow(clamp(1.0 - max(N.z, 0.0), 0.0, 1.0), 2.4);
    float top_rim = max(-grad.y, 0.0);
    float bot_rim = max(grad.y, 0.0);
    float rim_inner = smoothstep(0.6 * scale, 1.8 * scale, d_in)
        * (1.0 - smoothstep(1.8 * scale, 4.2 * scale, d_in));
    float rim_outer = 1.0 - smoothstep(0.5 * scale, 2.0 * scale, d_in);

    float dir_spec = 0.42 * top_rim + 0.56 * bot_rim + 0.50 * corner_curve;
    float caustic_band = pow(u, 3.0) * (0.042 + 0.055 * bot_rim + 0.03 * corner_curve)
        * min(strength, 1.3);
    float spec_gain = 1.0 - 0.55 * bright_w;
    float edge_spec = (rim_outer * 0.17 + rim_inner * 0.11) * dir_spec * spec_gain;
    float fresnel_glint = fresnel * (0.06 + 0.06 * dir_spec) * spec_gain;
    glass_rgb = clamp(
        glass_rgb + vec3(caustic_band * spec_gain + edge_spec + fresnel_glint),
        vec3(0.0),
        vec3(1.0)
    );

    // Filo exterior refractivo oscuro ultradelgado sobre fondos claros (perfil nítido sobre Finder blanco)
    float outer_hairline = 1.0 - smoothstep(0.2 * scale, 1.7 * scale, d_in);
    float dark_rim_strength = outer_hairline * bright_w * (0.055 + 0.095 * abs(grad.x));
    glass_rgb *= (1.0 - dark_rim_strength);

    frag_color = vec4(glass_rgb, alpha * u_opacity);
}
"#;

const FEATHERED_BLUR_FRAG_SRC: &str = r#"#version 300 es
precision highp float;

in vec2 v_tex_coords;
in vec2 v_win_px;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform vec2 u_win_size;
uniform vec4 u_feather_edges;
uniform float u_opacity;
uniform float u_shadow_strength;

void main() {
    float dl = (u_feather_edges.x > 0.5) ? clamp(1.0 - v_win_px.x / u_feather_edges.x, 0.0, 1.0) : 0.0;
    float dt = (u_feather_edges.y > 0.5) ? clamp(1.0 - v_win_px.y / u_feather_edges.y, 0.0, 1.0) : 0.0;
    float dr = (u_feather_edges.z > 0.5) ? clamp(1.0 - (u_win_size.x - v_win_px.x) / u_feather_edges.z, 0.0, 1.0) : 0.0;
    float db = (u_feather_edges.w > 0.5) ? clamp(1.0 - (u_win_size.y - v_win_px.y) / u_feather_edges.w, 0.0, 1.0) : 0.0;

    // Envolvente elíptica radial en las esquinas emplumadas para evitar cortes rectangulares
    float edge_d = clamp(length(vec2(max(dl, dr), max(dt, db))), 0.0, 1.0);
    float radial_mask = 1.0 - smoothstep(0.0, 1.0, edge_d);
    radial_mask = radial_mask * radial_mask * (3.0 - 2.0 * radial_mask);

    float blur_a = radial_mask * u_opacity;

    // Sombra radial más pequeña y concentrada en el centro real del panel (Control Center / Notificaciones)
    vec2 panel_min = vec2(u_feather_edges.x * 0.90, 0.0);
    vec2 panel_max = vec2(u_win_size.x, max(u_win_size.y - u_feather_edges.w * 0.92, 1.0));
    vec2 panel_center = 0.5 * (panel_min + panel_max);
    vec2 panel_half = max(0.5 * (panel_max - panel_min), vec2(40.0));
    vec2 c_delta = (v_win_px - panel_center) / (panel_half * 1.08);
    float center_r = length(c_delta);
    float core_falloff = exp(-dot(c_delta, c_delta) * 2.25) * smoothstep(1.38, 0.12, center_r);
    float shadow_env = core_falloff * radial_mask;
    float shadow_a = clamp(u_shadow_strength, 0.0, 0.85) * shadow_env * u_opacity;

    // Composición Porter-Duff exacta de sombra (0,0,0,shadow_a) sobre blur (col,blur_a) en un solo pase
    float out_a = blur_a + shadow_a * (1.0 - blur_a);
    if (out_a <= 0.002) {
        discard;
    }
    vec3 col = texture(u_texture, v_tex_coords).rgb;
    float col_weight = (blur_a * (1.0 - shadow_a)) / max(out_a, 0.0001);
    frag_color = vec4(col * col_weight, out_a);
}
"#;

const SPLIT_RADIUS_BLUR_FRAG_SRC: &str = r#"#version 300 es
precision highp float;

in vec2 v_tex_coords;
in vec2 v_win_px;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform vec2 u_win_size;
uniform float u_corner_radius;
uniform float u_bottom_corner_radius;
uniform float u_corner_exponent;
uniform float u_opacity;

float rounded_shape_sdf(vec2 p, vec2 b, float r) {
    vec2 d = abs(p) - b + vec2(r);
    if (d.x <= 0.0 || d.y <= 0.0) {
        return max(d.x, d.y) - r;
    }
    return pow(pow(d.x, u_corner_exponent) + pow(d.y, u_corner_exponent), 1.0 / u_corner_exponent) - r;
}

void main() {
    vec4 col = texture(u_texture, v_tex_coords);
    vec2 half_size = u_win_size * 0.5;
    vec2 p = v_win_px - half_size;
    float r_raw = (p.y < 0.0) ? u_corner_radius : u_bottom_corner_radius;
    float effective_r = (r_raw > 1.0) ? min(r_raw, min(half_size.x, half_size.y)) : 0.0;
    float dist = (effective_r > 0.5)
        ? rounded_shape_sdf(p, half_size, effective_r)
        : max(abs(p.x) - half_size.x, abs(p.y) - half_size.y);
    float edge_aa = max(fwidth(dist), 1.0);
    float alpha = 1.0 - smoothstep(-edge_aa, 0.0, dist);
    if (alpha <= 0.001) {
        discard;
    }
    frag_color = vec4(col.rgb, alpha * u_opacity);
}
"#;

#[inline]
fn downsampled_size(w: i32, h: i32) -> (i32, i32) {
    (
        (w / BLUR_DOWNSAMPLE_DIVISOR).max(2),
        (h / BLUR_DOWNSAMPLE_DIVISOR).max(2),
    )
}

#[derive(Debug, Clone, Copy)]
struct BlurSlot {
    source_tex: ffi::types::GLuint,
    source_tex_size: (i32, i32),
    fbo_textures: [ffi::types::GLuint; 2],
    fbos: [ffi::types::GLuint; 2],
    fbo_size: (i32, i32),
    last_used: u64,
}

impl BlurSlot {
    /// Reserva `(w, h)` en la textura enlazada, con filtrado lineal y bordes fijados.
    unsafe fn allocate_bound_texture(gl: &ffi::Gles2, w: i32, h: i32) {
        gl.TexImage2D(
            ffi::TEXTURE_2D,
            0,
            ffi::RGBA as i32,
            w,
            h,
            0,
            ffi::RGBA,
            ffi::UNSIGNED_BYTE,
            std::ptr::null(),
        );
        gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MIN_FILTER, ffi::LINEAR as i32);
        gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MAG_FILTER, ffi::LINEAR as i32);
        gl.TexParameteri(
            ffi::TEXTURE_2D,
            ffi::TEXTURE_WRAP_S,
            ffi::CLAMP_TO_EDGE as i32,
        );
        gl.TexParameteri(
            ffi::TEXTURE_2D,
            ffi::TEXTURE_WRAP_T,
            ffi::CLAMP_TO_EDGE as i32,
        );
    }

    unsafe fn ensure_source_size(&mut self, gl: &ffi::Gles2, w: i32, h: i32) {
        if self.source_tex_size != (w, h) {
            gl.BindTexture(ffi::TEXTURE_2D, self.source_tex);
            Self::allocate_bound_texture(gl, w, h);
            self.source_tex_size = (w, h);
        }
    }

    unsafe fn ensure_fbo_size(&mut self, gl: &ffi::Gles2, w0: i32, h0: i32) {
        if self.fbo_size == (w0, h0) {
            return;
        }
        for i in 0..2 {
            gl.BindTexture(ffi::TEXTURE_2D, self.fbo_textures[i]);
            Self::allocate_bound_texture(gl, w0, h0);
            gl.BindFramebuffer(ffi::FRAMEBUFFER, self.fbos[i]);
            gl.FramebufferTexture2D(
                ffi::FRAMEBUFFER,
                ffi::COLOR_ATTACHMENT0,
                ffi::TEXTURE_2D,
                self.fbo_textures[i],
                0,
            );
        }
        self.fbo_size = (w0, h0);
    }

    /// Copia en `source_tex` una región (en coordenadas GL) del framebuffer enlazado.
    unsafe fn copy_framebuffer_region(
        &self,
        gl: &ffi::Gles2,
        is_drm: bool,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) {
        gl.BindTexture(ffi::TEXTURE_2D, self.source_tex);
        let mut prev_read_buffer = 0;
        gl.GetIntegerv(ffi::READ_BUFFER, &mut prev_read_buffer);
        gl.ReadBuffer(if is_drm {
            ffi::COLOR_ATTACHMENT0
        } else {
            ffi::BACK
        });
        gl.CopyTexSubImage2D(ffi::TEXTURE_2D, 0, 0, 0, x, y, w, h);
        gl.ReadBuffer(prev_read_buffer as u32);
    }
}

/// Fondo desenfocado en vivo de una región de pantalla, para componerlo dentro de otro shader
/// (la malla del Genie). Vale hasta el siguiente desenfoque del mismo [`GaussianBlur`].
#[derive(Debug, Clone, Copy)]
pub struct LiveBackdrop {
    pub tex: ffi::types::GLuint,
    /// Región de pantalla que cubre la textura, en píxeles físicos.
    pub rect: Rectangle<i32, Physical>,
    /// `true` si la fila 0 de la textura es la superior (DRM); en Winit es la inferior.
    pub top_down: bool,
}

#[derive(Debug, Clone, Copy)]
struct DockRefractProgram {
    program: ffi::types::GLuint,
    u_matrix: ffi::types::GLint,
    u_blit_rect: ffi::types::GLint,
    u_win_rect: ffi::types::GLint,
    u_win_size: ffi::types::GLint,
    u_is_drm: ffi::types::GLint,
    u_source_texture: ffi::types::GLint,
    u_source_rect: ffi::types::GLint,
    u_source_bounds: ffi::types::GLint,
    u_source_tex_size: ffi::types::GLint,
    u_corner_radius: ffi::types::GLint,
    u_bottom_corner_radius: ffi::types::GLint,
    u_corner_exponent: ffi::types::GLint,
    u_refract_strength: ffi::types::GLint,
    u_refract_scale: ffi::types::GLint,
    u_opacity: ffi::types::GLint,
    u_body_blur_px: ffi::types::GLint,
    u_lens_gain: ffi::types::GLint,
    u_dock_mirror: ffi::types::GLint,
}

#[derive(Debug, Clone, Copy)]
struct FeatheredBlurProgram {
    program: ffi::types::GLuint,
    u_matrix: ffi::types::GLint,
    u_blit_rect: ffi::types::GLint,
    u_win_rect: ffi::types::GLint,
    u_win_size: ffi::types::GLint,
    u_is_drm: ffi::types::GLint,
    u_texture: ffi::types::GLint,
    u_feather_edges: ffi::types::GLint,
    u_opacity: ffi::types::GLint,
    u_shadow_strength: ffi::types::GLint,
}

#[derive(Debug, Clone, Copy)]
struct SplitRadiusBlurProgram {
    program: ffi::types::GLuint,
    u_matrix: ffi::types::GLint,
    u_blit_rect: ffi::types::GLint,
    u_win_rect: ffi::types::GLint,
    u_win_size: ffi::types::GLint,
    u_is_drm: ffi::types::GLint,
    u_texture: ffi::types::GLint,
    u_corner_radius: ffi::types::GLint,
    u_bottom_corner_radius: ffi::types::GLint,
    u_corner_exponent: ffi::types::GLint,
    u_opacity: ffi::types::GLint,
}

#[derive(Debug)]
pub struct GaussianBlur {
    down_program: ffi::types::GLuint,
    gaussian_program: ffi::types::GLuint,
    blit_program: ffi::types::GLuint,
    refract_program: Option<DockRefractProgram>,
    /// Desenfoque del cuerpo (px lógicos) y ganancia de lente para las siguientes refracciones
    /// (ver `set_refract_frost`): `(0, 1)` es el cristal nítido del Dock.
    refract_frost: (f32, f32),
    /// La refracción en curso es la del Dock: borde reflejado de macOS (`u_dock_mirror`).
    dock_mirror: bool,
    /// Escala del radio del desenfoque gaussiano (`1` = normal, `0` = nítido) para las siguientes
    /// pasadas: permite que el desenfoque crezca de forma gradual (ver `set_blur_spread`).
    blur_spread: f32,
    feathered_program: Option<FeatheredBlurProgram>,
    split_radius_program: Option<SplitRadiusBlurProgram>,

    down_u_texture: ffi::types::GLint,
    down_u_halfpixel: ffi::types::GLint,
    down_u_offset: ffi::types::GLint,
    down_u_source_rect: ffi::types::GLint,

    gaussian_u_texture: ffi::types::GLint,
    gaussian_u_texel_size: ffi::types::GLint,
    gaussian_u_direction: ffi::types::GLint,

    blit_u_matrix: ffi::types::GLint,
    blit_u_blit_rect: ffi::types::GLint,
    blit_u_win_rect: ffi::types::GLint,
    blit_u_win_size: ffi::types::GLint,
    blit_u_is_drm: ffi::types::GLint,
    blit_u_texture: ffi::types::GLint,
    blit_u_mask_texture: ffi::types::GLint,
    blit_u_use_mask: ffi::types::GLint,
    blit_u_opacity: ffi::types::GLint,
    blit_u_corner_radius: ffi::types::GLint,
    blit_u_corner_exponent: ffi::types::GLint,
    blit_u_solid_mode: ffi::types::GLint,
    blit_u_solid_color: ffi::types::GLint,
    blit_u_border_width: ffi::types::GLint,
    blit_u_border_color: ffi::types::GLint,

    snapshot_tex: ffi::types::GLuint,
    snapshot_size: (i32, i32),
    snapshot_is_drm: bool,
    snapshot_valid_uv: [f32; 4],

    canopy_mask_tex: ffi::types::GLuint,
    canopy_mask_size: (i32, i32),

    slots: [BlurSlot; BLUR_SLOT_COUNT],
    use_counter: u64,

    /// Cristal del Centro de Control (telón, tarjetas y paneles).
    cc_glass: Option<crate::cc_glass::ControlCenterGlass>,

    /// FBO y textura de `LUMA_PROBE_SIZE`² donde se reduce el fondo para medir su brillo.
    luma_probe: Option<(ffi::types::GLuint, ffi::types::GLuint)>,
}

/// Lado de la miniatura del fondo que se lee para medir su brillo (16×16 = 1 KiB).
const LUMA_PROBE_SIZE: i32 = 16;

impl GaussianBlur {
    pub fn new(gl: &ffi::Gles2) -> Option<Self> {
        unsafe {
            let quad_vert = compile_shader(gl, ffi::VERTEX_SHADER, QUAD_VERT_SRC)?;
            let Some(down_frag) = compile_shader(gl, ffi::FRAGMENT_SHADER, DOWNSAMPLE_SRC) else {
                gl.DeleteShader(quad_vert);
                return None;
            };
            let Some(gaussian_frag) = compile_shader(gl, ffi::FRAGMENT_SHADER, GAUSSIAN_BLUR_SRC)
            else {
                gl.DeleteShader(quad_vert);
                gl.DeleteShader(down_frag);
                return None;
            };
            let Some(blit_vert) = compile_shader(gl, ffi::VERTEX_SHADER, BLIT_VERT_SRC) else {
                gl.DeleteShader(quad_vert);
                gl.DeleteShader(down_frag);
                gl.DeleteShader(gaussian_frag);
                return None;
            };
            let Some(blit_frag) = compile_shader(gl, ffi::FRAGMENT_SHADER, BLIT_FRAG_SRC) else {
                gl.DeleteShader(quad_vert);
                gl.DeleteShader(down_frag);
                gl.DeleteShader(gaussian_frag);
                gl.DeleteShader(blit_vert);
                return None;
            };
            let down_program = link_program(gl, quad_vert, down_frag);
            let gaussian_program = link_program(gl, quad_vert, gaussian_frag);
            let blit_program = link_program(gl, blit_vert, blit_frag);

            gl.DeleteShader(quad_vert);
            gl.DeleteShader(down_frag);
            gl.DeleteShader(gaussian_frag);
            gl.DeleteShader(blit_vert);
            gl.DeleteShader(blit_frag);

            let (Some(down_program), Some(gaussian_program), Some(blit_program)) =
                (down_program, gaussian_program, blit_program)
            else {
                if let Some(p) = down_program {
                    gl.DeleteProgram(p);
                }
                if let Some(p) = gaussian_program {
                    gl.DeleteProgram(p);
                }
                if let Some(p) = blit_program {
                    gl.DeleteProgram(p);
                }
                return None;
            };

            let down_u_texture = gl.GetUniformLocation(down_program, c"u_texture".as_ptr());
            let down_u_halfpixel = gl.GetUniformLocation(down_program, c"u_halfpixel".as_ptr());
            let down_u_offset = gl.GetUniformLocation(down_program, c"u_offset".as_ptr());
            let down_u_source_rect = gl.GetUniformLocation(down_program, c"u_source_rect".as_ptr());

            let gaussian_u_texture = gl.GetUniformLocation(gaussian_program, c"u_texture".as_ptr());
            let gaussian_u_texel_size =
                gl.GetUniformLocation(gaussian_program, c"u_texel_size".as_ptr());
            let gaussian_u_direction =
                gl.GetUniformLocation(gaussian_program, c"u_direction".as_ptr());

            let blit_u_matrix = gl.GetUniformLocation(blit_program, c"u_matrix".as_ptr());
            let blit_u_blit_rect = gl.GetUniformLocation(blit_program, c"u_blit_rect".as_ptr());
            let blit_u_win_rect = gl.GetUniformLocation(blit_program, c"u_win_rect".as_ptr());
            let blit_u_win_size = gl.GetUniformLocation(blit_program, c"u_win_size".as_ptr());
            let blit_u_is_drm = gl.GetUniformLocation(blit_program, c"u_is_drm".as_ptr());
            let blit_u_texture = gl.GetUniformLocation(blit_program, c"u_texture".as_ptr());
            let blit_u_mask_texture =
                gl.GetUniformLocation(blit_program, c"u_mask_texture".as_ptr());
            let blit_u_use_mask = gl.GetUniformLocation(blit_program, c"u_use_mask".as_ptr());
            let blit_u_opacity = gl.GetUniformLocation(blit_program, c"u_opacity".as_ptr());
            let blit_u_corner_radius =
                gl.GetUniformLocation(blit_program, c"u_corner_radius".as_ptr());
            let blit_u_corner_exponent =
                gl.GetUniformLocation(blit_program, c"u_corner_exponent".as_ptr());
            let blit_u_solid_mode = gl.GetUniformLocation(blit_program, c"u_solid_mode".as_ptr());
            let blit_u_solid_color = gl.GetUniformLocation(blit_program, c"u_solid_color".as_ptr());
            let blit_u_border_width =
                gl.GetUniformLocation(blit_program, c"u_border_width".as_ptr());
            let blit_u_border_color =
                gl.GetUniformLocation(blit_program, c"u_border_color".as_ptr());

            let refract_program = (|| {
                let r_vert = compile_shader(gl, ffi::VERTEX_SHADER, REFRACT_VERT_SRC)?;
                let Some(r_frag) = compile_shader(gl, ffi::FRAGMENT_SHADER, REFRACT_FRAG_SRC) else {
                    gl.DeleteShader(r_vert);
                    return None;
                };
                let program = link_program(gl, r_vert, r_frag);
                gl.DeleteShader(r_vert);
                gl.DeleteShader(r_frag);
                let program = program?;
                Some(DockRefractProgram {
                    program,
                    u_matrix: gl.GetUniformLocation(program, c"u_matrix".as_ptr()),
                    u_blit_rect: gl.GetUniformLocation(program, c"u_blit_rect".as_ptr()),
                    u_win_rect: gl.GetUniformLocation(program, c"u_win_rect".as_ptr()),
                    u_win_size: gl.GetUniformLocation(program, c"u_win_size".as_ptr()),
                    u_is_drm: gl.GetUniformLocation(program, c"u_is_drm".as_ptr()),
                    u_source_texture: gl.GetUniformLocation(program, c"u_source_texture".as_ptr()),
                    u_source_rect: gl.GetUniformLocation(program, c"u_source_rect".as_ptr()),
                    u_source_bounds: gl.GetUniformLocation(program, c"u_source_bounds".as_ptr()),
                    u_source_tex_size: gl.GetUniformLocation(program, c"u_source_tex_size".as_ptr()),
                    u_corner_radius: gl.GetUniformLocation(program, c"u_corner_radius".as_ptr()),
                    u_bottom_corner_radius: gl
                        .GetUniformLocation(program, c"u_bottom_corner_radius".as_ptr()),
                    u_corner_exponent: gl.GetUniformLocation(program, c"u_corner_exponent".as_ptr()),
                    u_refract_strength: gl.GetUniformLocation(program, c"u_refract_strength".as_ptr()),
                    u_refract_scale: gl.GetUniformLocation(program, c"u_refract_scale".as_ptr()),
                    u_opacity: gl.GetUniformLocation(program, c"u_opacity".as_ptr()),
                    u_body_blur_px: gl.GetUniformLocation(program, c"u_body_blur_px".as_ptr()),
                    u_lens_gain: gl.GetUniformLocation(program, c"u_lens_gain".as_ptr()),
                    u_dock_mirror: gl.GetUniformLocation(program, c"u_dock_mirror".as_ptr()),
                })
            })();
            if refract_program.is_some() {
                info!("✨ [GaussianBlur] Shader de refracción Liquid Glass del Dock listo en GPU.");
            } else {
                warn!("⚠️ [GaussianBlur] Shader de refracción del Dock no disponible; usando blur estándar.");
            }

            let feathered_program = (|| {
                let f_vert = compile_shader(gl, ffi::VERTEX_SHADER, REFRACT_VERT_SRC)?;
                let Some(f_frag) =
                    compile_shader(gl, ffi::FRAGMENT_SHADER, FEATHERED_BLUR_FRAG_SRC)
                else {
                    gl.DeleteShader(f_vert);
                    return None;
                };
                let program = link_program(gl, f_vert, f_frag);
                gl.DeleteShader(f_vert);
                gl.DeleteShader(f_frag);
                let program = program?;
                Some(FeatheredBlurProgram {
                    program,
                    u_matrix: gl.GetUniformLocation(program, c"u_matrix".as_ptr()),
                    u_blit_rect: gl.GetUniformLocation(program, c"u_blit_rect".as_ptr()),
                    u_win_rect: gl.GetUniformLocation(program, c"u_win_rect".as_ptr()),
                    u_win_size: gl.GetUniformLocation(program, c"u_win_size".as_ptr()),
                    u_is_drm: gl.GetUniformLocation(program, c"u_is_drm".as_ptr()),
                    u_texture: gl.GetUniformLocation(program, c"u_texture".as_ptr()),
                    u_feather_edges: gl.GetUniformLocation(program, c"u_feather_edges".as_ptr()),
                    u_opacity: gl.GetUniformLocation(program, c"u_opacity".as_ptr()),
                    u_shadow_strength: gl.GetUniformLocation(program, c"u_shadow_strength".as_ptr()),
                })
            })();
            if feathered_program.is_some() {
                info!("✨ [GaussianBlur] Shader de desenfoque emplumado del Centro de Notificaciones listo en GPU.");
            } else {
                warn!("⚠️ [GaussianBlur] Shader de desenfoque emplumado no disponible; se omitirá el halo de fondo.");
            }

            let split_radius_program = (|| {
                let s_vert = compile_shader(gl, ffi::VERTEX_SHADER, REFRACT_VERT_SRC)?;
                let Some(s_frag) =
                    compile_shader(gl, ffi::FRAGMENT_SHADER, SPLIT_RADIUS_BLUR_FRAG_SRC)
                else {
                    gl.DeleteShader(s_vert);
                    return None;
                };
                let program = link_program(gl, s_vert, s_frag);
                gl.DeleteShader(s_vert);
                gl.DeleteShader(s_frag);
                let program = program?;
                Some(SplitRadiusBlurProgram {
                    program,
                    u_matrix: gl.GetUniformLocation(program, c"u_matrix".as_ptr()),
                    u_blit_rect: gl.GetUniformLocation(program, c"u_blit_rect".as_ptr()),
                    u_win_rect: gl.GetUniformLocation(program, c"u_win_rect".as_ptr()),
                    u_win_size: gl.GetUniformLocation(program, c"u_win_size".as_ptr()),
                    u_is_drm: gl.GetUniformLocation(program, c"u_is_drm".as_ptr()),
                    u_texture: gl.GetUniformLocation(program, c"u_texture".as_ptr()),
                    u_corner_radius: gl.GetUniformLocation(program, c"u_corner_radius".as_ptr()),
                    u_bottom_corner_radius: gl
                        .GetUniformLocation(program, c"u_bottom_corner_radius".as_ptr()),
                    u_corner_exponent: gl
                        .GetUniformLocation(program, c"u_corner_exponent".as_ptr()),
                    u_opacity: gl.GetUniformLocation(program, c"u_opacity".as_ptr()),
                })
            })();

            let mut snapshot_tex = 0;
            gl.GenTextures(1, &mut snapshot_tex);

            let mut canopy_mask_tex = 0;
            gl.GenTextures(1, &mut canopy_mask_tex);

            let mut slots = [BlurSlot {
                source_tex: 0,
                source_tex_size: (0, 0),
                fbo_textures: [0; 2],
                fbos: [0; 2],
                fbo_size: (0, 0),
                last_used: 0,
            }; BLUR_SLOT_COUNT];

            for slot in &mut slots {
                gl.GenTextures(1, &mut slot.source_tex);
                gl.GenFramebuffers(2, slot.fbos.as_mut_ptr());
                gl.GenTextures(2, slot.fbo_textures.as_mut_ptr());
            }

            info!("✨ [GaussianBlur] Pipeline gaussiano por GPU inicializado con éxito.");
            set_reduce_transparency(malus_de_common::config::load_reduce_transparency());

            Some(Self {
                down_program,
                gaussian_program,
                blit_program,
                refract_program,
                refract_frost: (0.0, 1.0),
                dock_mirror: false,
                blur_spread: 1.0,
                feathered_program,
                split_radius_program,
                down_u_texture,
                down_u_halfpixel,
                down_u_offset,
                down_u_source_rect,
                gaussian_u_texture,
                gaussian_u_texel_size,
                gaussian_u_direction,
                blit_u_matrix,
                blit_u_blit_rect,
                blit_u_win_rect,
                blit_u_win_size,
                blit_u_is_drm,
                blit_u_texture,
                blit_u_mask_texture,
                blit_u_use_mask,
                blit_u_opacity,
                blit_u_corner_radius,
                blit_u_corner_exponent,
                blit_u_solid_mode,
                blit_u_solid_color,
                blit_u_border_width,
                blit_u_border_color,
                snapshot_tex,
                snapshot_size: (0, 0),
                snapshot_is_drm: false,
                snapshot_valid_uv: [0.0, 0.0, 1.0, 1.0],
                canopy_mask_tex,
                canopy_mask_size: (0, 0),
                slots,
                use_counter: 0,
                cc_glass: crate::cc_glass::ControlCenterGlass::new(gl),
                luma_probe: None,
            })
        }
    }

    fn acquire_slot(&mut self, w: i32, h: i32, w0: i32, h0: i32, from_capture: bool) -> usize {
        self.use_counter = self.use_counter.wrapping_add(1);
        let exact_idx = self.slots.iter().position(|slot| {
            slot.fbo_size == (w0, h0) && (from_capture || slot.source_tex_size == (w, h))
        });
        let idx = exact_idx
            .or_else(|| self.slots.iter().position(|slot| slot.fbo_size == (w0, h0)))
            .unwrap_or_else(|| {
                self.slots
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, slot)| slot.last_used)
                    .map(|(idx, _)| idx)
                    .unwrap_or(0)
            });
        self.slots[idx].last_used = self.use_counter;
        idx
    }

    /// Ejecuta el downsample inicial y `BLUR_GAUSSIAN_PASSES` pasadas ping-pong H+V
    /// dejando el resultado final en `slot.fbo_textures[0]` con tamaño `(w0, h0)`.
    #[allow(clippy::too_many_arguments)]
    unsafe fn run_blur_passes(
        &self,
        gl: &ffi::Gles2,
        slot: &BlurSlot,
        source_tex: ffi::types::GLuint,
        source_size: (i32, i32),
        source_rect: [f32; 4],
        w0: i32,
        h0: i32,
        gaussian_passes: usize,
    ) {
        // PASO 1: Downsample inicial hacia FBO 0
        gl.BindFramebuffer(ffi::FRAMEBUFFER, slot.fbos[0]);
        gl.Viewport(0, 0, w0, h0);
        gl.UseProgram(self.down_program);
        gl.ActiveTexture(ffi::TEXTURE0);
        gl.BindTexture(ffi::TEXTURE_2D, source_tex);
        gl.Uniform1i(self.down_u_texture, 0);
        gl.Uniform2f(
            self.down_u_halfpixel,
            0.5 / source_size.0 as f32,
            0.5 / source_size.1 as f32,
        );
        let spread = self.blur_spread.clamp(0.0, 1.0);
        gl.Uniform1f(self.down_u_offset, 5.0 * spread);
        gl.Uniform4f(
            self.down_u_source_rect,
            source_rect[0],
            source_rect[1],
            source_rect[2],
            source_rect[3],
        );
        gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

        // PASOS 2..N: Múltiples pasadas gaussianas separables H+V en baja resolución
        // para lograr un vidrio esmerilado denso y suave sin banding ni costuras.
        gl.UseProgram(self.gaussian_program);
        gl.Uniform1i(self.gaussian_u_texture, 0);
        gl.Uniform2f(self.gaussian_u_texel_size, 1.0 / w0 as f32, 1.0 / h0 as f32);
        for _ in 0..gaussian_passes {
            gl.BindFramebuffer(ffi::FRAMEBUFFER, slot.fbos[1]);
            gl.Viewport(0, 0, w0, h0);
            gl.BindTexture(ffi::TEXTURE_2D, slot.fbo_textures[0]);
            gl.Uniform2f(self.gaussian_u_direction, spread, 0.0);
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

            gl.BindFramebuffer(ffi::FRAMEBUFFER, slot.fbos[0]);
            gl.Viewport(0, 0, w0, h0);
            gl.BindTexture(ffi::TEXTURE_2D, slot.fbo_textures[1]);
            gl.Uniform2f(self.gaussian_u_direction, 0.0, spread);
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
        }
    }

    /// Desenfoca lo que hay dibujado ahora en `region` y devuelve la textura, sin pintar nada.
    /// Usa la captura propia del slot, así que no invalida el snapshot compartido del fondo.
    pub fn prepare_live_backdrop(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        region: Rectangle<i32, Physical>,
    ) -> Option<LiveBackdrop> {
        if reduce_transparency_active() {
            return None;
        }
        let rect = region
            .intersection(Rectangle::from_size(screen_size))
            .filter(|r| r.size.w >= 4 && r.size.h >= 4)?;
        let (w, h) = (rect.size.w, rect.size.h);
        let (w0, h0) = downsampled_size(w, h);
        let top_down = projection[4] > 0.0;
        let copy_y = if top_down {
            rect.loc.y
        } else {
            screen_size.h - (rect.loc.y + h)
        };
        let slot_idx = self.acquire_slot(w, h, w0, h0, false);
        let mut slot = self.slots[slot_idx];

        unsafe {
            let mut prev_fbo = 0;
            let mut prev_viewport = [0; 4];
            let mut prev_active_tex = 0;
            let mut prev_program = 0;
            let prev_blend = gl.IsEnabled(ffi::BLEND);
            let prev_scissor = gl.IsEnabled(ffi::SCISSOR_TEST);
            let prev_cull = gl.IsEnabled(ffi::CULL_FACE);
            gl.GetIntegerv(ffi::FRAMEBUFFER_BINDING, &mut prev_fbo);
            gl.GetIntegerv(ffi::VIEWPORT, prev_viewport.as_mut_ptr());
            gl.GetIntegerv(ffi::ACTIVE_TEXTURE, &mut prev_active_tex);
            gl.GetIntegerv(ffi::CURRENT_PROGRAM, &mut prev_program);

            gl.ActiveTexture(ffi::TEXTURE0);
            slot.ensure_source_size(gl, w, h);
            slot.copy_framebuffer_region(gl, top_down, rect.loc.x, copy_y, w, h);
            slot.ensure_fbo_size(gl, w0, h0);
            self.slots[slot_idx] = slot;

            if gl.VertexAttribDivisor.is_loaded() {
                gl.VertexAttribDivisor(0, 0);
                gl.VertexAttribDivisor(1, 0);
            }
            gl.DisableVertexAttribArray(0);
            gl.DisableVertexAttribArray(1);
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::CULL_FACE);
            gl.Disable(ffi::BLEND);
            self.run_blur_passes(
                gl,
                &slot,
                slot.source_tex,
                (w, h),
                [0.0, 0.0, 1.0, 1.0],
                w0,
                h0,
                BLUR_GAUSSIAN_PASSES,
            );

            gl.BindTexture(ffi::TEXTURE_2D, 0);
            gl.BindFramebuffer(ffi::FRAMEBUFFER, prev_fbo as u32);
            gl.Viewport(
                prev_viewport[0],
                prev_viewport[1],
                prev_viewport[2],
                prev_viewport[3],
            );
            gl.ActiveTexture(prev_active_tex as u32);
            gl.UseProgram(prev_program as u32);
            if prev_blend != ffi::FALSE {
                gl.Enable(ffi::BLEND);
            }
            if prev_scissor != ffi::FALSE {
                gl.Enable(ffi::SCISSOR_TEST);
            }
            if prev_cull != ffi::FALSE {
                gl.Enable(ffi::CULL_FACE);
            }
        }
        Some(LiveBackdrop {
            tex: slot.fbo_textures[0],
            rect,
            top_down,
        })
    }

    /// Aplica desenfoque gaussiano a la región de pantalla de la ventana dada
    pub fn render_blur(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
    ) {
        self.render_blur_with_exponent(
            gl,
            projection,
            screen_size,
            win_rect,
            corner_radius,
            4.2,
            false,
        );
    }

    pub fn render_captured_blur_strong(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
    ) {
        self.render_blur_internal(
            gl,
            projection,
            screen_size,
            win_rect,
            win_rect,
            corner_radius,
            None,
            4.2,
            true,
            1.0,
            false,
            LOCKSCREEN_BLUR_GAUSSIAN_PASSES,
            None,
            None,
        );
    }

    /// Aplica desenfoque gaussiano suave y sombra radial atmosférica sobre `snapshot_tex`
    /// con bordes emplumados (`[left, top, right, bottom]` en px) para el halo de fondo del
    /// Centro de Control y del Centro de Notificaciones sin cajas ni bordes duros.
    #[allow(clippy::too_many_arguments)]
    pub fn render_feathered_captured_blur(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        feather_edges: [f32; 4],
        opacity: f32,
        shadow_strength: f32,
    ) {
        if self.feathered_program.is_none() || opacity <= 0.001 || reduce_transparency_active() {
            return;
        }
        self.render_blur_internal(
            gl,
            projection,
            screen_size,
            win_rect,
            win_rect,
            0.0,
            None,
            2.0,
            true,
            opacity,
            false,
            2,
            None,
            Some((feather_edges, shadow_strength)),
        );
    }

    /// Aplica desenfoque gaussiano sobre el fondo limpio capturado (`snapshot_tex`) con opacidad configurable.
    pub fn render_captured_blur_alpha(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        alpha: f32,
    ) {
        self.render_blur_with_exponent_alpha(
            gl,
            projection,
            screen_size,
            win_rect,
            corner_radius,
            4.2,
            true,
            alpha,
        );
    }

    /// Aplica desenfoque gaussiano a la región de pantalla con opacidad configurable (`0.0..=1.0`).
    pub fn render_blur_alpha(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        alpha: f32,
    ) {
        self.render_blur_with_exponent_alpha(
            gl,
            projection,
            screen_size,
            win_rect,
            corner_radius,
            4.2,
            false,
            alpha,
        );
    }

    /// Aplica desenfoque con esquinas circulares a la región de pantalla indicada.
    pub fn render_blur_round(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
    ) {
        self.render_blur_with_exponent(
            gl,
            projection,
            screen_size,
            win_rect,
            corner_radius,
            2.0,
            false,
        );
    }

    /// Captura el fondo sin blur para que las capas translúcidas no se contaminen entre sí.
    pub fn capture_background(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
    ) {
        self.capture_background_region(
            gl,
            projection,
            screen_size,
            Rectangle::from_size(screen_size),
        );
    }

    /// Captura únicamente la subregión del fondo requerida por las capas translúcidas activas.
    pub fn capture_background_region(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        region: Rectangle<i32, Physical>,
    ) {
        if screen_size.w < 1 || screen_size.h < 1 || reduce_transparency_active() {
            return;
        }
        let expanded = Rectangle::new(
            (region.loc.x - CAPTURE_PAD_PX, region.loc.y - CAPTURE_PAD_PX).into(),
            (
                region.size.w + CAPTURE_PAD_PX * 2,
                region.size.h + CAPTURE_PAD_PX * 2,
            )
                .into(),
        );
        let screen_rect = Rectangle::from_size(screen_size);
        let Some(visible) = expanded.intersection(screen_rect) else {
            return;
        };
        if visible.size.w < 1 || visible.size.h < 1 {
            return;
        }

        let is_drm = projection[4] > 0.0;
        let copy_x = visible.loc.x;
        let copy_y = if is_drm {
            visible.loc.y
        } else {
            screen_size.h - (visible.loc.y + visible.size.h)
        };

        unsafe {
            let mut prev_active_texture = 0;
            gl.GetIntegerv(ffi::ACTIVE_TEXTURE, &mut prev_active_texture);
            gl.ActiveTexture(ffi::TEXTURE0);
            let mut prev_texture = 0;
            gl.GetIntegerv(ffi::TEXTURE_BINDING_2D, &mut prev_texture);

            let mut prev_read_buffer = 0;
            gl.GetIntegerv(ffi::READ_BUFFER, &mut prev_read_buffer);
            gl.ReadBuffer(if is_drm {
                ffi::COLOR_ATTACHMENT0
            } else {
                ffi::BACK
            });

            gl.BindTexture(ffi::TEXTURE_2D, self.snapshot_tex);
            if self.snapshot_size != (screen_size.w, screen_size.h) {
                gl.TexImage2D(
                    ffi::TEXTURE_2D,
                    0,
                    ffi::RGBA as i32,
                    screen_size.w,
                    screen_size.h,
                    0,
                    ffi::RGBA,
                    ffi::UNSIGNED_BYTE,
                    std::ptr::null(),
                );
                gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MIN_FILTER, ffi::LINEAR as i32);
                gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MAG_FILTER, ffi::LINEAR as i32);
                gl.TexParameteri(
                    ffi::TEXTURE_2D,
                    ffi::TEXTURE_WRAP_S,
                    ffi::CLAMP_TO_EDGE as i32,
                );
                gl.TexParameteri(
                    ffi::TEXTURE_2D,
                    ffi::TEXTURE_WRAP_T,
                    ffi::CLAMP_TO_EDGE as i32,
                );
                self.snapshot_size = (screen_size.w, screen_size.h);
            }
            self.snapshot_is_drm = is_drm;
            let half_u = 0.5 / screen_size.w as f32;
            let half_v = 0.5 / screen_size.h as f32;
            let min_u = (copy_x as f32 / screen_size.w as f32 + half_u).clamp(0.0, 1.0);
            let min_v = (copy_y as f32 / screen_size.h as f32 + half_v).clamp(0.0, 1.0);
            let max_u = ((copy_x + visible.size.w) as f32 / screen_size.w as f32 - half_u)
                .clamp(min_u, 1.0);
            let max_v = ((copy_y + visible.size.h) as f32 / screen_size.h as f32 - half_v)
                .clamp(min_v, 1.0);
            self.snapshot_valid_uv = [min_u, min_v, max_u, max_v];
            gl.CopyTexSubImage2D(
                ffi::TEXTURE_2D,
                0,
                copy_x,
                copy_y,
                copy_x,
                copy_y,
                visible.size.w,
                visible.size.h,
            );
            gl.ReadBuffer(prev_read_buffer as u32);
            gl.BindTexture(ffi::TEXTURE_2D, prev_texture as u32);
            gl.ActiveTexture(prev_active_texture as u32);
        }
    }

    /// Brillo medio (`0` negro … `1` blanco) de `region` en el framebuffer que se está
    /// componiendo: la reduce a 16×16 con `glBlitFramebuffer` y lee esos píxeles. Se llama justo
    /// después de `capture_background_region`, así mide el mismo fondo que desenfoca el cristal.
    /// La lectura sincroniza la GPU, así que el llamador la limita (ver `backdrop_luma::due`).
    pub fn sample_luma(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        region: Rectangle<i32, Physical>,
    ) -> Option<f32> {
        let screen_rect = Rectangle::from_size(screen_size);
        let visible = region.intersection(screen_rect)?;
        if visible.size.w < 2 || visible.size.h < 2 {
            return None;
        }
        let is_drm = projection[4] > 0.0;
        let src_y = if is_drm {
            visible.loc.y
        } else {
            screen_size.h - (visible.loc.y + visible.size.h)
        };
        let n = LUMA_PROBE_SIZE;
        unsafe {
            let (probe_fbo, probe_tex) = match self.luma_probe {
                Some(p) => p,
                None => {
                    let mut tex = 0;
                    gl.GenTextures(1, &mut tex);
                    let mut prev_tex = 0;
                    gl.GetIntegerv(ffi::TEXTURE_BINDING_2D, &mut prev_tex);
                    gl.BindTexture(ffi::TEXTURE_2D, tex);
                    gl.TexImage2D(
                        ffi::TEXTURE_2D,
                        0,
                        ffi::RGBA as i32,
                        n,
                        n,
                        0,
                        ffi::RGBA,
                        ffi::UNSIGNED_BYTE,
                        std::ptr::null(),
                    );
                    gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MIN_FILTER, ffi::LINEAR as i32);
                    gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MAG_FILTER, ffi::LINEAR as i32);
                    gl.BindTexture(ffi::TEXTURE_2D, prev_tex as u32);
                    let mut fbo = 0;
                    gl.GenFramebuffers(1, &mut fbo);
                    let mut prev_draw = 0;
                    gl.GetIntegerv(ffi::DRAW_FRAMEBUFFER_BINDING, &mut prev_draw);
                    gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, fbo);
                    gl.FramebufferTexture2D(
                        ffi::DRAW_FRAMEBUFFER,
                        ffi::COLOR_ATTACHMENT0,
                        ffi::TEXTURE_2D,
                        tex,
                        0,
                    );
                    let complete = gl.CheckFramebufferStatus(ffi::DRAW_FRAMEBUFFER)
                        == ffi::FRAMEBUFFER_COMPLETE;
                    gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, prev_draw as u32);
                    if !complete {
                        gl.DeleteFramebuffers(1, &fbo);
                        gl.DeleteTextures(1, &tex);
                        return None;
                    }
                    self.luma_probe = Some((fbo, tex));
                    (fbo, tex)
                }
            };
            let _ = probe_tex;

            let mut prev_read = 0;
            let mut prev_draw = 0;
            let mut prev_read_buffer = 0;
            gl.GetIntegerv(ffi::READ_FRAMEBUFFER_BINDING, &mut prev_read);
            gl.GetIntegerv(ffi::DRAW_FRAMEBUFFER_BINDING, &mut prev_draw);
            gl.GetIntegerv(ffi::READ_BUFFER, &mut prev_read_buffer);
            let prev_scissor = gl.IsEnabled(ffi::SCISSOR_TEST) == ffi::TRUE;
            if prev_scissor {
                gl.Disable(ffi::SCISSOR_TEST);
            }

            gl.ReadBuffer(if is_drm { ffi::COLOR_ATTACHMENT0 } else { ffi::BACK });
            gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, probe_fbo);
            gl.BlitFramebuffer(
                visible.loc.x,
                src_y,
                visible.loc.x + visible.size.w,
                src_y + visible.size.h,
                0,
                0,
                n,
                n,
                ffi::COLOR_BUFFER_BIT,
                ffi::LINEAR,
            );

            let mut pixels = vec![0u8; (n * n * 4) as usize];
            gl.BindFramebuffer(ffi::READ_FRAMEBUFFER, probe_fbo);
            gl.ReadBuffer(ffi::COLOR_ATTACHMENT0);
            let mut prev_pack = 0;
            gl.GetIntegerv(ffi::PACK_ALIGNMENT, &mut prev_pack);
            gl.PixelStorei(ffi::PACK_ALIGNMENT, 4);
            gl.ReadPixels(
                0,
                0,
                n,
                n,
                ffi::RGBA,
                ffi::UNSIGNED_BYTE,
                pixels.as_mut_ptr() as *mut _,
            );
            gl.PixelStorei(ffi::PACK_ALIGNMENT, prev_pack);

            gl.BindFramebuffer(ffi::READ_FRAMEBUFFER, prev_read as u32);
            gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, prev_draw as u32);
            gl.ReadBuffer(prev_read_buffer as u32);
            if prev_scissor {
                gl.Enable(ffi::SCISSOR_TEST);
            }
            if gl.GetError() != ffi::NO_ERROR {
                return None;
            }
            crate::backdrop_luma::average_luma(&pixels)
        }
    }

    pub fn render_captured_blur(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
    ) {
        self.render_blur_with_exponent(
            gl,
            projection,
            screen_size,
            win_rect,
            corner_radius,
            4.2,
            true,
        );
    }

    pub fn render_captured_blur_round(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
    ) {
        self.render_blur_with_exponent(
            gl,
            projection,
            screen_size,
            win_rect,
            corner_radius,
            2.0,
            true,
        );
    }

    pub fn render_blur_with_exponent(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        corner_exponent: f32,
        from_capture: bool,
    ) {
        self.render_blur_with_exponent_alpha(
            gl,
            projection,
            screen_size,
            win_rect,
            corner_radius,
            corner_exponent,
            from_capture,
            1.0,
        );
    }

    /// Aplica desenfoque gaussiano con radios superior e inferior independientes (p. ej. Dock
    /// estilo Mac OS X clásico pegado al borde con esquinas inferiores rectas y superiores curvas).
    #[allow(clippy::too_many_arguments)]
    pub fn render_blur_with_radii(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        radius_top: f32,
        radius_bottom: f32,
        corner_exponent: f32,
        from_capture: bool,
    ) {
        self.render_blur_internal(
            gl,
            projection,
            screen_size,
            win_rect,
            win_rect,
            radius_top,
            Some(radius_bottom),
            corner_exponent,
            from_capture,
            1.0,
            false,
            BLUR_GAUSSIAN_PASSES,
            None,
            None,
        );
    }

    /// Aplica desenfoque gaussiano + refracción óptica Liquid Glass (Ley de Snell + dispersión cromática)
    /// para el Dock con radios superior e inferior independientes.
    #[allow(clippy::too_many_arguments)]
    pub fn render_dock_refraction_blur_with_radii(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        radius_top: f32,
        radius_bottom: f32,
        corner_exponent: f32,
        scale: f32,
        intensity: f32,
        from_capture: bool,
    ) {
        if self.refract_program.is_none() || intensity <= 0.001 {
            self.render_blur_with_radii(
                gl,
                projection,
                screen_size,
                win_rect,
                radius_top,
                radius_bottom,
                corner_exponent,
                from_capture,
            );
            return;
        }
        self.dock_mirror = true;
        self.render_blur_internal(
            gl,
            projection,
            screen_size,
            win_rect,
            win_rect,
            radius_top,
            Some(radius_bottom),
            corner_exponent,
            from_capture,
            1.0,
            false,
            BLUR_GAUSSIAN_PASSES,
            Some((intensity, scale.max(1.0))),
            None,
        );
        self.dock_mirror = false;
    }

    /// Aplica desenfoque gaussiano + refracción óptica Liquid Glass (Ley de Snell + dispersión cromática)
    /// para el Dock mediante un programa GLSL independiente con fallback automático a blur estándar.
    #[allow(clippy::too_many_arguments)]
    pub fn render_dock_refraction_blur(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        corner_exponent: f32,
        scale: f32,
        intensity: f32,
        from_capture: bool,
    ) {
        self.render_dock_refraction_blur_with_radii(
            gl,
            projection,
            screen_size,
            win_rect,
            corner_radius,
            corner_radius,
            corner_exponent,
            scale,
            intensity,
            from_capture,
        );
    }

    /// Escala el radio del desenfoque de las siguientes pasadas (`1` = normal, `0` = nítido).
    /// Restablecer con `set_blur_spread(1.0)` al terminar.
    pub fn set_blur_spread(&mut self, spread: f32) {
        self.blur_spread = spread.clamp(0.0, 1.0);
    }

    /// Hay shaders para dibujar el Centro de Control al estilo de macOS.
    pub fn has_control_center_glass(&self) -> bool {
        self.cc_glass.is_some() && !reduce_transparency_active()
    }

    /// Dibuja el telón y las tarjetas del Centro de Control sobre el fondo recién capturado con
    /// `capture_background_region` (que debe cubrir `scene.region()`).
    pub fn render_control_center(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        scene: &crate::cc_glass::Scene,
    ) {
        if reduce_transparency_active() {
            return;
        }
        let backdrop = crate::cc_glass::Backdrop {
            tex: self.snapshot_tex,
            size: self.snapshot_size,
            top_down: self.snapshot_is_drm,
            valid_uv: self.snapshot_valid_uv,
        };
        if let Some(glass) = self.cc_glass.as_mut() {
            glass.render(gl, projection, screen_size, backdrop, scene);
        }
    }

    /// Dibuja el cristal de un menú o globo de Malus, que llega sin relleno. Devuelve si ha puesto
    /// también su sombra; sin shaders o con «Reducir transparencia» solo desenfoca y tiñe el cuerpo.
    pub fn render_menu_glass(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        menu: &crate::cc_glass::MenuGlass,
    ) -> bool {
        let full = self.has_control_center_glass();
        let region = if full { menu.region(screen_size) } else { menu.rect };
        self.capture_background_region(gl, projection, screen_size, region);
        if full {
            let backdrop = crate::cc_glass::Backdrop {
                tex: self.snapshot_tex,
                size: self.snapshot_size,
                top_down: self.snapshot_is_drm,
                valid_uv: self.snapshot_valid_uv,
            };
            if let Some(glass) = self.cc_glass.as_mut() {
                glass.render_menu(gl, projection, screen_size, backdrop, menu);
            }
            return true;
        }
        self.render_captured_blur(gl, projection, screen_size, menu.rect, menu.radius);
        let ([r, g, b], base) = if menu.dark {
            ([34.0, 34.0, 38.0], 0.78)
        } else {
            ([250.0, 250.0, 251.0], 0.76)
        };
        let alpha = if reduce_transparency_active() {
            1.0
        } else {
            (base * menu.opacity).clamp(0.14, 0.96)
        };
        self.render_squircle_tint(
            gl,
            projection,
            screen_size,
            menu.rect,
            menu.radius,
            [r / 255.0, g / 255.0, b / 255.0, alpha],
            0.0,
            [0.0; 4],
        );
        false
    }

    /// Dibuja la barra de iconos de Alt+Tab, con el hueco del icono elegido.
    pub fn render_switcher_glass(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        glass: &crate::cc_glass::SwitcherGlass,
    ) {
        self.capture_background_region(gl, projection, screen_size, glass.region(screen_size));
        if self.has_control_center_glass() {
            let backdrop = crate::cc_glass::Backdrop {
                tex: self.snapshot_tex,
                size: self.snapshot_size,
                top_down: self.snapshot_is_drm,
                valid_uv: self.snapshot_valid_uv,
            };
            if let Some(cc) = self.cc_glass.as_mut() {
                cc.render_switcher(gl, projection, screen_size, backdrop, glass);
            }
            return;
        }
        // Sin el cristal, o con «Reducir transparencia»: papel liso con la misma forma aproximada.
        let (paper, pick) = if glass.dark { (0.16, 1.0) } else { (0.94, 0.0) };
        let mut tint = |rect, radius, [v, a]: [f32; 2]| {
            let fill = [v, v, v, a * glass.alpha];
            self.render_squircle_tint(gl, projection, screen_size, rect, radius, fill, 0.0, [0.0; 4]);
        };
        tint(glass.panel, glass.radius, [paper, 1.0]);
        if let Some(rect) = glass.selected {
            tint(rect, glass.select_radius, [pick, 0.16]);
        }
    }

    /// Dibuja el cristal de Canopy, con su sombra. Solo con [`Self::has_control_center_glass`].
    pub fn render_canopy_glass(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        canopy: &crate::cc_glass::CanopyGlass,
    ) {
        self.capture_background_region(gl, projection, screen_size, canopy.region(screen_size));
        let backdrop = crate::cc_glass::Backdrop {
            tex: self.snapshot_tex,
            size: self.snapshot_size,
            top_down: self.snapshot_is_drm,
            valid_uv: self.snapshot_valid_uv,
        };
        if let Some(glass) = self.cc_glass.as_mut() {
            glass.render_canopy(gl, projection, screen_size, backdrop, canopy);
        }
    }

    /// Esmerila lo que hay dibujado ahora en `src`, como el cristal de una ventana, para componerlo en otro
    /// shader. `None` con «Reducir transparencia».
    pub fn window_frost(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        src: Rectangle<i32, Physical>,
        scale: f32,
    ) -> Option<crate::cc_glass::WindowFrost> {
        if reduce_transparency_active() {
            return None;
        }
        if self.cc_glass.is_none() {
            let live = self.prepare_live_backdrop(gl, projection, screen_size, src)?;
            return Some(crate::cc_glass::WindowFrost {
                near: live.tex,
                wide: live.tex,
                region: live.rect,
                top_down: live.top_down,
            });
        }
        self.capture_background_region(gl, projection, screen_size, src);
        let backdrop = crate::cc_glass::Backdrop {
            tex: self.snapshot_tex,
            size: self.snapshot_size,
            top_down: self.snapshot_is_drm,
            valid_uv: self.snapshot_valid_uv,
        };
        self.cc_glass.as_mut()?.window_frost(gl, screen_size, backdrop, src, scale)
    }

    /// Dibuja el cristal de una ventana (su barra lateral o entera) sobre el fondo recién capturado con
    /// `capture_background_region`. `projection` es la del destino, que puede no ser la pantalla. Sin
    /// los shaders, desenfoca como antes y le mezcla el mismo papel.
    pub fn render_window_glass(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        glass: &crate::cc_glass::WindowGlass,
    ) {
        if reduce_transparency_active() {
            return;
        }
        let backdrop = crate::cc_glass::Backdrop {
            tex: self.snapshot_tex,
            size: self.snapshot_size,
            top_down: self.snapshot_is_drm,
            valid_uv: self.snapshot_valid_uv,
        };
        if let Some(pipeline) = self.cc_glass.as_mut() {
            pipeline.render_window(gl, projection, screen_size, backdrop, glass);
            return;
        }
        if glass.src == glass.dst {
            self.render_captured_blur_alpha(gl, projection, screen_size, glass.dst, glass.radius, glass.alpha);
        } else {
            self.render_captured_blur_to_offscreen(gl, projection, screen_size, glass.src, glass.dst, glass.radius);
        }
        let [r, g, b, a] = glass.tone.paper();
        self.render_squircle_tint(
            gl,
            projection,
            screen_size,
            glass.dst,
            glass.radius,
            [r, g, b, a * glass.alpha],
            0.0,
            [0.0; 4],
        );
    }

    /// Atenúa la pantalla mientras se editan los controles; antes de capturar el fondo.
    pub fn render_control_center_edit_dim(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        editing: f32,
    ) {
        if let Some(glass) = self.cc_glass.as_ref() {
            glass.render_edit_dim(gl, projection, screen_size, editing);
        }
    }

    /// Atenúa la barra superior ya dibujada, a juego con el telón.
    pub fn render_control_center_menu_bar_dim(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        scene: &crate::cc_glass::Scene,
    ) {
        if let Some(glass) = self.cc_glass.as_ref() {
            glass.render_menu_bar_dim(gl, projection, screen_size, scene);
        }
    }

    /// Fija el desenfoque esmerilado del cuerpo (radio en px lógicos; `0` = cristal nítido) y la
    /// ganancia de la lente del borde (`1` = Dock) para las siguientes refracciones.
    /// Restablecer con `set_refract_frost(0.0, 1.0)` al terminar.
    pub fn set_refract_frost(&mut self, body_blur_px: f32, lens_gain: f32) {
        self.refract_frost = (body_blur_px.max(0.0), lens_gain.max(0.1));
    }

    /// Aplica refracción óptica Liquid Glass (Ley de Snell + dispersión cromática) con exponente
    /// superelíptico y opacidad configurables (tarjetas del Centro de Control).
    #[allow(clippy::too_many_arguments)]
    pub fn render_refraction_blur_with_exponent_alpha(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        corner_exponent: f32,
        scale: f32,
        intensity: f32,
        from_capture: bool,
        alpha: f32,
    ) {
        if self.refract_program.is_none() || intensity <= 0.001 {
            self.render_blur_with_exponent_alpha(
                gl,
                projection,
                screen_size,
                win_rect,
                corner_radius,
                corner_exponent,
                from_capture,
                alpha,
            );
            return;
        }
        self.render_blur_internal(
            gl,
            projection,
            screen_size,
            win_rect,
            win_rect,
            corner_radius,
            None,
            corner_exponent,
            from_capture,
            alpha,
            false,
            BLUR_GAUSSIAN_PASSES,
            Some((intensity, scale.max(1.0))),
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_blur_with_exponent_alpha(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        corner_exponent: f32,
        from_capture: bool,
        alpha: f32,
    ) {
        self.render_blur_internal(
            gl,
            projection,
            screen_size,
            win_rect,
            win_rect,
            corner_radius,
            None,
            corner_exponent,
            from_capture,
            alpha,
            false,
            BLUR_GAUSSIAN_PASSES,
            None,
            None,
        );
    }

    /// Dibuja el blur capturado del fondo (`snapshot_tex`) dentro de un FBO offscreen premultiplicado,
    /// mapeando coordenadas de pantalla `src_win_rect` hacia coordenadas del FBO `dst_win_rect`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_captured_blur_to_offscreen(
        &mut self,
        gl: &ffi::Gles2,
        target_projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        src_win_rect: Rectangle<i32, Physical>,
        dst_win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
    ) {
        self.render_blur_internal(
            gl,
            target_projection,
            screen_size,
            src_win_rect,
            dst_win_rect,
            corner_radius,
            None,
            4.2,
            true,
            1.0,
            true,
            BLUR_GAUSSIAN_PASSES,
            None,
            None,
        );
    }

    /// Aplica el blur de una ventana translúcida (barra lateral o completa) sobre el frame offscreen de una ventana antes de
    /// componer sus superficies (miniatura del Dock y Black Hole).
    #[allow(clippy::too_many_arguments)]
    pub fn render_translucent_offscreen_blur(
        &mut self,
        frame: &mut GlesFrame<'_, '_>,
        screen_size: Size<i32, Physical>,
        screen_win_rect: Rectangle<i32, Physical>,
        offscreen_win_rect: Rectangle<i32, Physical>,
        is_branches: bool,
        is_full_translucent: bool,
        scale: f64,
        win_phys_r: Option<i32>,
        should_round: bool,
        tone: Option<crate::cc_glass::WindowTone>,
    ) {
        let Some(tone) = tone else { return };
        let blur_rect = |rect| {
            crate::backend::translucent_window_blur_rect(
                rect,
                is_branches,
                true,
                is_full_translucent,
                win_phys_r,
                scale,
            )
        };
        let src_blur_rect = blur_rect(screen_win_rect);
        let dst_blur_rect = blur_rect(offscreen_win_rect);
        let corner_radius = if should_round {
            win_phys_r.unwrap_or(0) as f32
        } else {
            0.0
        };
        let glass = crate::cc_glass::WindowGlass {
            src: src_blur_rect,
            dst: dst_blur_rect,
            radius: corner_radius,
            scale: scale as f32,
            tone,
            alpha: 1.0,
        };
        let offscreen_proj = *frame.projection();
        let _ = frame.with_context(|gl| self.render_window_glass(gl, &offscreen_proj, screen_size, &glass));
    }

    #[allow(clippy::too_many_arguments)]
    fn render_blur_internal(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        src_win_rect: Rectangle<i32, Physical>,
        dst_win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        bottom_corner_radius: Option<f32>,
        corner_exponent: f32,
        from_capture: bool,
        alpha: f32,
        offscreen_premul: bool,
        gaussian_passes: usize,
        refract_params: Option<(f32, f32)>,
        feather_edges: Option<([f32; 4], f32)>,
    ) {
        if reduce_transparency_active() {
            return;
        }
        let screen_rect = Rectangle::from_size(screen_size);
        let visible_src = match src_win_rect.intersection(screen_rect) {
            Some(r) if r.size.w >= 4 && r.size.h >= 4 => r,
            _ => return,
        };
        let visible_rect = Rectangle::new(
            dst_win_rect.loc + (visible_src.loc - src_win_rect.loc),
            visible_src.size,
        );

        let w = visible_src.size.w;
        let h = visible_src.size.h;
        let (w0, h0) = downsampled_size(w, h);

        // En DRM (Transform::Normal), la matriz de proyección mapea Y positivo hacia abajo en NDC
        // y el framebuffer tiene origen superior (y = 0 en la parte superior de pantalla).
        // En Winit (Transform::Flipped180), la coordenada GL está invertida respecto al origen Wayland.
        let src_is_drm = if from_capture {
            self.snapshot_is_drm
        } else {
            projection[4] > 0.0
        };
        let copy_x = visible_src.loc.x;
        let copy_y = if src_is_drm {
            visible_src.loc.y
        } else {
            screen_size.h - (visible_src.loc.y + h)
        };
        if from_capture && self.snapshot_size != (screen_size.w, screen_size.h) {
            return;
        }
        let (source_size, source_rect) = if from_capture {
            (
                (screen_size.w, screen_size.h),
                [
                    copy_x as f32 / screen_size.w as f32,
                    copy_y as f32 / screen_size.h as f32,
                    w as f32 / screen_size.w as f32,
                    h as f32 / screen_size.h as f32,
                ],
            )
        } else {
            ((w, h), [0.0, 0.0, 1.0, 1.0])
        };

        let slot_idx = self.acquire_slot(w, h, w0, h0, from_capture);
        let mut slot = self.slots[slot_idx];

        unsafe {
            // 1. Guardar estado GL previo
            let mut prev_fbo = 0;
            let mut prev_viewport = [0; 4];
            let mut prev_active_tex = 0;
            let mut prev_program = 0;
            let prev_blend = gl.IsEnabled(ffi::BLEND);
            let prev_scissor = gl.IsEnabled(ffi::SCISSOR_TEST);
            let prev_cull = gl.IsEnabled(ffi::CULL_FACE);

            let mut prev_src_rgb = 0;
            let mut prev_dst_rgb = 0;
            let mut prev_src_alpha = 0;
            let mut prev_dst_alpha = 0;
            gl.GetIntegerv(ffi::ACTIVE_TEXTURE, &mut prev_active_tex);
            gl.GetIntegerv(ffi::CURRENT_PROGRAM, &mut prev_program);
            gl.GetIntegerv(ffi::BLEND_SRC_RGB, &mut prev_src_rgb);
            gl.GetIntegerv(ffi::BLEND_DST_RGB, &mut prev_dst_rgb);
            gl.GetIntegerv(ffi::BLEND_SRC_ALPHA, &mut prev_src_alpha);
            gl.GetIntegerv(ffi::BLEND_DST_ALPHA, &mut prev_dst_alpha);

            gl.GetIntegerv(ffi::FRAMEBUFFER_BINDING, &mut prev_fbo);
            gl.GetIntegerv(ffi::VIEWPORT, prev_viewport.as_mut_ptr());

            // 2. Asegurar tamaño exacto de textura origen del slot (solo cuando no viene de snapshot)
            if !from_capture {
                slot.ensure_source_size(gl, w, h);
            }

            // 3. Copiar región del framebuffer de pantalla actual a source_tex
            if !from_capture {
                slot.copy_framebuffer_region(gl, src_is_drm, copy_x, copy_y, w, h);
            }

            // 4. Asegurar tamaños exactos de texturas FBO intermedias del slot
            slot.ensure_fbo_size(gl, w0, h0);
            self.slots[slot_idx] = slot;

            if gl.VertexAttribDivisor.is_loaded() {
                gl.VertexAttribDivisor(0, 0);
                gl.VertexAttribDivisor(1, 0);
            }
            gl.DisableVertexAttribArray(0);
            gl.DisableVertexAttribArray(1);
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::CULL_FACE);
            gl.Disable(ffi::BLEND);

            let source_tex = if from_capture {
                self.snapshot_tex
            } else {
                slot.source_tex
            };
            let use_refract = refract_params.is_some() && self.refract_program.is_some();
            if !use_refract {
                self.run_blur_passes(
                    gl,
                    &slot,
                    source_tex,
                    source_size,
                    source_rect,
                    w0,
                    h0,
                    gaussian_passes,
                );
            }

            // PASO 4: Blit final desde FBO 0 hacia la pantalla con soporte squircle y anclaje proyectado
            gl.BindFramebuffer(ffi::FRAMEBUFFER, prev_fbo as u32);
            gl.Viewport(
                prev_viewport[0],
                prev_viewport[1],
                prev_viewport[2],
                prev_viewport[3],
            );
            gl.Enable(ffi::BLEND);
            if offscreen_premul {
                gl.BlendFuncSeparate(
                    ffi::SRC_ALPHA,
                    ffi::ONE_MINUS_SRC_ALPHA,
                    ffi::ONE,
                    ffi::ONE_MINUS_SRC_ALPHA,
                );
            } else {
                gl.BlendFuncSeparate(
                    ffi::SRC_ALPHA,
                    ffi::ONE_MINUS_SRC_ALPHA,
                    ffi::ZERO,
                    ffi::ONE,
                );
            }

            if let (Some((refract_strength, refract_scale)), Some(rp)) =
                (refract_params, self.refract_program)
            {
                gl.UseProgram(rp.program);
                gl.ActiveTexture(ffi::TEXTURE0);
                gl.BindTexture(ffi::TEXTURE_2D, source_tex);
                gl.Uniform1i(rp.u_source_texture, 0);

                gl.UniformMatrix3fv(rp.u_matrix, 1, ffi::FALSE, projection.as_ptr());
                gl.Uniform4f(
                    rp.u_blit_rect,
                    visible_rect.loc.x as f32,
                    visible_rect.loc.y as f32,
                    visible_rect.size.w as f32,
                    visible_rect.size.h as f32,
                );
                gl.Uniform4f(
                    rp.u_win_rect,
                    dst_win_rect.loc.x as f32,
                    dst_win_rect.loc.y as f32,
                    dst_win_rect.size.w as f32,
                    dst_win_rect.size.h as f32,
                );
                gl.Uniform2f(
                    rp.u_win_size,
                    dst_win_rect.size.w as f32,
                    dst_win_rect.size.h as f32,
                );
                gl.Uniform1f(rp.u_is_drm, if src_is_drm { 1.0 } else { 0.0 });
                gl.Uniform4f(
                    rp.u_source_rect,
                    source_rect[0],
                    source_rect[1],
                    source_rect[2],
                    source_rect[3],
                );
                let src_bounds = if from_capture {
                    self.snapshot_valid_uv
                } else {
                    let hu = 0.5 / source_size.0.max(1) as f32;
                    let hv = 0.5 / source_size.1.max(1) as f32;
                    [hu, hv, (1.0 - hu).max(hu), (1.0 - hv).max(hv)]
                };
                gl.Uniform4f(
                    rp.u_source_bounds,
                    src_bounds[0],
                    src_bounds[1],
                    src_bounds[2],
                    src_bounds[3],
                );
                gl.Uniform2f(
                    rp.u_source_tex_size,
                    source_size.0.max(1) as f32,
                    source_size.1.max(1) as f32,
                );
                let resolved_bottom_r = bottom_corner_radius.unwrap_or(corner_radius);
                gl.Uniform1f(rp.u_corner_radius, corner_radius);
                gl.Uniform1f(rp.u_bottom_corner_radius, resolved_bottom_r);
                gl.Uniform1f(rp.u_corner_exponent, corner_exponent);
                gl.Uniform1f(rp.u_refract_strength, refract_strength);
                gl.Uniform1f(rp.u_refract_scale, refract_scale.max(1.0));
                gl.Uniform1f(rp.u_opacity, alpha.clamp(0.0, 1.0));
                gl.Uniform1f(rp.u_body_blur_px, self.refract_frost.0);
                gl.Uniform1f(rp.u_lens_gain, self.refract_frost.1);
                gl.Uniform1f(rp.u_dock_mirror, if self.dock_mirror { 1.0 } else { 0.0 });

                gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

                gl.BindTexture(ffi::TEXTURE_2D, 0);
            } else if let (Some((edges, shadow_strength)), Some(fp)) =
                (feather_edges, self.feathered_program)
            {
                gl.UseProgram(fp.program);
                gl.ActiveTexture(ffi::TEXTURE0);
                gl.BindTexture(ffi::TEXTURE_2D, slot.fbo_textures[0]);
                gl.Uniform1i(fp.u_texture, 0);

                gl.UniformMatrix3fv(fp.u_matrix, 1, ffi::FALSE, projection.as_ptr());
                gl.Uniform4f(
                    fp.u_blit_rect,
                    visible_rect.loc.x as f32,
                    visible_rect.loc.y as f32,
                    visible_rect.size.w as f32,
                    visible_rect.size.h as f32,
                );
                gl.Uniform4f(
                    fp.u_win_rect,
                    dst_win_rect.loc.x as f32,
                    dst_win_rect.loc.y as f32,
                    dst_win_rect.size.w as f32,
                    dst_win_rect.size.h as f32,
                );
                gl.Uniform2f(
                    fp.u_win_size,
                    dst_win_rect.size.w as f32,
                    dst_win_rect.size.h as f32,
                );
                gl.Uniform1f(fp.u_is_drm, if src_is_drm { 1.0 } else { 0.0 });
                gl.Uniform4f(fp.u_feather_edges, edges[0], edges[1], edges[2], edges[3]);
                gl.Uniform1f(fp.u_opacity, alpha.clamp(0.0, 1.0));
                gl.Uniform1f(fp.u_shadow_strength, shadow_strength.clamp(0.0, 0.85));

                gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

                gl.BindTexture(ffi::TEXTURE_2D, 0);
            } else if let (Some(bot_r), Some(sp)) = (
                bottom_corner_radius.filter(|b| (*b - corner_radius).abs() > 0.25),
                self.split_radius_program,
            ) {
                gl.UseProgram(sp.program);
                gl.ActiveTexture(ffi::TEXTURE0);
                gl.BindTexture(ffi::TEXTURE_2D, slot.fbo_textures[0]);
                gl.Uniform1i(sp.u_texture, 0);

                gl.UniformMatrix3fv(sp.u_matrix, 1, ffi::FALSE, projection.as_ptr());
                gl.Uniform4f(
                    sp.u_blit_rect,
                    visible_rect.loc.x as f32,
                    visible_rect.loc.y as f32,
                    visible_rect.size.w as f32,
                    visible_rect.size.h as f32,
                );
                gl.Uniform4f(
                    sp.u_win_rect,
                    dst_win_rect.loc.x as f32,
                    dst_win_rect.loc.y as f32,
                    dst_win_rect.size.w as f32,
                    dst_win_rect.size.h as f32,
                );
                gl.Uniform2f(
                    sp.u_win_size,
                    dst_win_rect.size.w as f32,
                    dst_win_rect.size.h as f32,
                );
                gl.Uniform1f(sp.u_is_drm, if src_is_drm { 1.0 } else { 0.0 });
                gl.Uniform1f(sp.u_corner_radius, corner_radius);
                gl.Uniform1f(sp.u_bottom_corner_radius, bot_r);
                gl.Uniform1f(sp.u_corner_exponent, corner_exponent);
                gl.Uniform1f(sp.u_opacity, alpha.clamp(0.0, 1.0));

                gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

                gl.BindTexture(ffi::TEXTURE_2D, 0);
            } else {
                gl.UseProgram(self.blit_program);
                gl.ActiveTexture(ffi::TEXTURE0);
                gl.BindTexture(ffi::TEXTURE_2D, slot.fbo_textures[0]);
                gl.Uniform1i(self.blit_u_texture, 0);

                gl.UniformMatrix3fv(self.blit_u_matrix, 1, ffi::FALSE, projection.as_ptr());
                gl.Uniform4f(
                    self.blit_u_blit_rect,
                    visible_rect.loc.x as f32,
                    visible_rect.loc.y as f32,
                    visible_rect.size.w as f32,
                    visible_rect.size.h as f32,
                );
                gl.Uniform4f(
                    self.blit_u_win_rect,
                    dst_win_rect.loc.x as f32,
                    dst_win_rect.loc.y as f32,
                    dst_win_rect.size.w as f32,
                    dst_win_rect.size.h as f32,
                );
                gl.Uniform2f(
                    self.blit_u_win_size,
                    dst_win_rect.size.w as f32,
                    dst_win_rect.size.h as f32,
                );
                gl.Uniform1i(self.blit_u_is_drm, if src_is_drm { 1 } else { 0 });
                gl.Uniform1f(self.blit_u_corner_radius, corner_radius);
                gl.Uniform1f(self.blit_u_corner_exponent, corner_exponent);
                gl.Uniform1f(self.blit_u_solid_mode, 0.0);
                gl.Uniform1i(self.blit_u_use_mask, 0);
                gl.Uniform1f(self.blit_u_opacity, alpha.clamp(0.0, 1.0));

                gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

                // 5. Restaurar estado GL previo
                gl.BindTexture(ffi::TEXTURE_2D, 0);
            }
            gl.ActiveTexture(prev_active_tex as u32);
            gl.UseProgram(prev_program as u32);

            if prev_blend == ffi::FALSE {
                gl.Disable(ffi::BLEND);
            } else {
                gl.BlendFuncSeparate(
                    prev_src_rgb as u32,
                    prev_dst_rgb as u32,
                    prev_src_alpha as u32,
                    prev_dst_alpha as u32,
                );
            }
            if prev_scissor != ffi::FALSE {
                gl.Enable(ffi::SCISSOR_TEST);
            }
            if prev_cull != ffi::FALSE {
                gl.Enable(ffi::CULL_FACE);
            }
        }
    }

    /// Aplica desenfoque gaussiano en una única pasada unificada recortada exactamente
    /// por la máscara de silueta `mask_argb` (cápsula + puentes líquidos + botones circulares o tarjeta expandida).
    /// Garantiza cero costuras ("parches") y cero desenfoque fuera de la silueta exacta de Canopy.
    #[allow(clippy::too_many_arguments)]
    pub fn render_blur_masked(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        mask_argb: Option<&[u8]>,
        mask_w: i32,
        mask_h: i32,
        opacity: f32,
    ) {
        if mask_w < 2 || mask_h < 2 || opacity <= 0.001 || reduce_transparency_active() {
            return;
        }
        let screen_rect = Rectangle::from_size(screen_size);
        let visible_rect = match win_rect.intersection(screen_rect) {
            Some(r) if r.size.w >= 4 && r.size.h >= 4 => r,
            _ => return,
        };

        let w = visible_rect.size.w;
        let h = visible_rect.size.h;
        let (w0, h0) = downsampled_size(w, h);

        let is_drm = projection[4] > 0.0;
        let copy_x = visible_rect.loc.x;
        let copy_y = if is_drm {
            visible_rect.loc.y
        } else {
            screen_size.h - (visible_rect.loc.y + h)
        };

        let slot_idx = self.acquire_slot(w, h, w0, h0, false);
        let mut slot = self.slots[slot_idx];

        unsafe {
            let mut prev_fbo = 0;
            let mut prev_viewport = [0; 4];
            let mut prev_active_tex = 0;
            let prev_blend = gl.IsEnabled(ffi::BLEND);
            let prev_scissor = gl.IsEnabled(ffi::SCISSOR_TEST);
            let prev_cull = gl.IsEnabled(ffi::CULL_FACE);

            let mut prev_src_rgb = 0;
            let mut prev_dst_rgb = 0;
            let mut prev_src_alpha = 0;
            let mut prev_dst_alpha = 0;
            gl.GetIntegerv(ffi::BLEND_SRC_RGB, &mut prev_src_rgb);
            gl.GetIntegerv(ffi::BLEND_DST_RGB, &mut prev_dst_rgb);
            gl.GetIntegerv(ffi::BLEND_SRC_ALPHA, &mut prev_src_alpha);
            gl.GetIntegerv(ffi::BLEND_DST_ALPHA, &mut prev_dst_alpha);
            gl.GetIntegerv(ffi::ACTIVE_TEXTURE, &mut prev_active_tex);
            gl.GetIntegerv(ffi::FRAMEBUFFER_BINDING, &mut prev_fbo);
            gl.GetIntegerv(ffi::VIEWPORT, prev_viewport.as_mut_ptr());

            // Actualizar textura de máscara si cambió la silueta o las dimensiones
            if let Some(pixels) = mask_argb {
                if pixels.len() >= (mask_w as usize * mask_h as usize * 4) {
                    gl.ActiveTexture(ffi::TEXTURE1);
                    gl.BindTexture(ffi::TEXTURE_2D, self.canopy_mask_tex);
                    if self.canopy_mask_size != (mask_w, mask_h) {
                        gl.TexImage2D(
                            ffi::TEXTURE_2D,
                            0,
                            ffi::RGBA as i32,
                            mask_w,
                            mask_h,
                            0,
                            ffi::RGBA,
                            ffi::UNSIGNED_BYTE,
                            pixels.as_ptr() as *const _,
                        );
                        gl.TexParameteri(
                            ffi::TEXTURE_2D,
                            ffi::TEXTURE_MIN_FILTER,
                            ffi::LINEAR as i32,
                        );
                        gl.TexParameteri(
                            ffi::TEXTURE_2D,
                            ffi::TEXTURE_MAG_FILTER,
                            ffi::LINEAR as i32,
                        );
                        gl.TexParameteri(
                            ffi::TEXTURE_2D,
                            ffi::TEXTURE_WRAP_S,
                            ffi::CLAMP_TO_EDGE as i32,
                        );
                        gl.TexParameteri(
                            ffi::TEXTURE_2D,
                            ffi::TEXTURE_WRAP_T,
                            ffi::CLAMP_TO_EDGE as i32,
                        );
                        self.canopy_mask_size = (mask_w, mask_h);
                    } else {
                        gl.TexSubImage2D(
                            ffi::TEXTURE_2D,
                            0,
                            0,
                            0,
                            mask_w,
                            mask_h,
                            ffi::RGBA,
                            ffi::UNSIGNED_BYTE,
                            pixels.as_ptr() as *const _,
                        );
                    }
                }
            }

            if self.canopy_mask_size != (mask_w, mask_h) {
                gl.ActiveTexture(prev_active_tex as u32);
                return;
            }

            gl.ActiveTexture(ffi::TEXTURE0);
            if slot.source_tex_size != (w, h) {
                gl.BindTexture(ffi::TEXTURE_2D, slot.source_tex);
                gl.TexImage2D(
                    ffi::TEXTURE_2D,
                    0,
                    ffi::RGBA as i32,
                    w,
                    h,
                    0,
                    ffi::RGBA,
                    ffi::UNSIGNED_BYTE,
                    std::ptr::null(),
                );
                gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MIN_FILTER, ffi::LINEAR as i32);
                gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MAG_FILTER, ffi::LINEAR as i32);
                gl.TexParameteri(
                    ffi::TEXTURE_2D,
                    ffi::TEXTURE_WRAP_S,
                    ffi::CLAMP_TO_EDGE as i32,
                );
                gl.TexParameteri(
                    ffi::TEXTURE_2D,
                    ffi::TEXTURE_WRAP_T,
                    ffi::CLAMP_TO_EDGE as i32,
                );
                slot.source_tex_size = (w, h);
            }

            gl.BindTexture(ffi::TEXTURE_2D, slot.source_tex);
            let mut prev_read_buffer = 0;
            gl.GetIntegerv(ffi::READ_BUFFER, &mut prev_read_buffer);
            gl.ReadBuffer(if is_drm {
                ffi::COLOR_ATTACHMENT0
            } else {
                ffi::BACK
            });
            gl.CopyTexSubImage2D(ffi::TEXTURE_2D, 0, 0, 0, copy_x, copy_y, w, h);
            gl.ReadBuffer(prev_read_buffer as u32);

            if slot.fbo_size != (w0, h0) {
                for i in 0..2 {
                    gl.BindTexture(ffi::TEXTURE_2D, slot.fbo_textures[i]);
                    gl.TexImage2D(
                        ffi::TEXTURE_2D,
                        0,
                        ffi::RGBA as i32,
                        w0,
                        h0,
                        0,
                        ffi::RGBA,
                        ffi::UNSIGNED_BYTE,
                        std::ptr::null(),
                    );
                    gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MIN_FILTER, ffi::LINEAR as i32);
                    gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MAG_FILTER, ffi::LINEAR as i32);
                    gl.TexParameteri(
                        ffi::TEXTURE_2D,
                        ffi::TEXTURE_WRAP_S,
                        ffi::CLAMP_TO_EDGE as i32,
                    );
                    gl.TexParameteri(
                        ffi::TEXTURE_2D,
                        ffi::TEXTURE_WRAP_T,
                        ffi::CLAMP_TO_EDGE as i32,
                    );

                    gl.BindFramebuffer(ffi::FRAMEBUFFER, slot.fbos[i]);
                    gl.FramebufferTexture2D(
                        ffi::FRAMEBUFFER,
                        ffi::COLOR_ATTACHMENT0,
                        ffi::TEXTURE_2D,
                        slot.fbo_textures[i],
                        0,
                    );
                }
                slot.fbo_size = (w0, h0);
            }
            self.slots[slot_idx] = slot;

            if gl.VertexAttribDivisor.is_loaded() {
                gl.VertexAttribDivisor(0, 0);
                gl.VertexAttribDivisor(1, 0);
            }
            gl.DisableVertexAttribArray(0);
            gl.DisableVertexAttribArray(1);
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::CULL_FACE);
            gl.Disable(ffi::BLEND);

            self.run_blur_passes(
                gl,
                &slot,
                slot.source_tex,
                (w, h),
                [0.0, 0.0, 1.0, 1.0],
                w0,
                h0,
                BLUR_GAUSSIAN_PASSES,
            );

            // PASO 4: Blit enmascarado por silueta exacta
            gl.BindFramebuffer(ffi::FRAMEBUFFER, prev_fbo as u32);
            gl.Viewport(
                prev_viewport[0],
                prev_viewport[1],
                prev_viewport[2],
                prev_viewport[3],
            );
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(
                ffi::SRC_ALPHA,
                ffi::ONE_MINUS_SRC_ALPHA,
                ffi::ZERO,
                ffi::ONE,
            );

            gl.UseProgram(self.blit_program);
            gl.ActiveTexture(ffi::TEXTURE0);
            gl.BindTexture(ffi::TEXTURE_2D, slot.fbo_textures[0]);
            gl.Uniform1i(self.blit_u_texture, 0);

            gl.ActiveTexture(ffi::TEXTURE1);
            gl.BindTexture(ffi::TEXTURE_2D, self.canopy_mask_tex);
            gl.Uniform1i(self.blit_u_mask_texture, 1);
            gl.Uniform1i(self.blit_u_use_mask, 1);
            gl.Uniform1f(self.blit_u_opacity, opacity.clamp(0.0, 1.0));
            gl.Uniform1f(self.blit_u_solid_mode, 0.0);

            gl.UniformMatrix3fv(self.blit_u_matrix, 1, ffi::FALSE, projection.as_ptr());
            gl.Uniform4f(
                self.blit_u_blit_rect,
                visible_rect.loc.x as f32,
                visible_rect.loc.y as f32,
                visible_rect.size.w as f32,
                visible_rect.size.h as f32,
            );
            gl.Uniform4f(
                self.blit_u_win_rect,
                win_rect.loc.x as f32,
                win_rect.loc.y as f32,
                win_rect.size.w as f32,
                win_rect.size.h as f32,
            );
            gl.Uniform2f(
                self.blit_u_win_size,
                win_rect.size.w as f32,
                win_rect.size.h as f32,
            );
            gl.Uniform1i(self.blit_u_is_drm, if is_drm { 1 } else { 0 });
            gl.Uniform1f(self.blit_u_corner_radius, 0.0);
            gl.Uniform1f(self.blit_u_corner_exponent, 4.2);

            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

            gl.BindTexture(ffi::TEXTURE_2D, 0);
            gl.ActiveTexture(ffi::TEXTURE0);
            gl.BindTexture(ffi::TEXTURE_2D, 0);
            gl.ActiveTexture(prev_active_tex as u32);
            gl.UseProgram(0);

            if prev_blend == ffi::FALSE {
                gl.Disable(ffi::BLEND);
            } else {
                gl.BlendFuncSeparate(
                    prev_src_rgb as u32,
                    prev_dst_rgb as u32,
                    prev_src_alpha as u32,
                    prev_dst_alpha as u32,
                );
            }
            if prev_scissor != ffi::FALSE {
                gl.Enable(ffi::SCISSOR_TEST);
            }
            if prev_cull != ffi::FALSE {
                gl.Enable(ffi::CULL_FACE);
            }
        }
    }

    /// Dibuja un fondo opaco de tema bajo una ventana, conservando el recorte squircle.
    pub fn render_solid(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        color: [f32; 3],
    ) {
        let screen_rect = Rectangle::from_size(screen_size);
        let Some(visible_rect) = win_rect.intersection(screen_rect) else {
            return;
        };
        if visible_rect.size.w < 1 || visible_rect.size.h < 1 {
            return;
        };

        let is_drm = projection[4] > 0.0;

        unsafe {
            let prev_blend = gl.IsEnabled(ffi::BLEND);
            let prev_scissor = gl.IsEnabled(ffi::SCISSOR_TEST);
            let prev_cull = gl.IsEnabled(ffi::CULL_FACE);
            let mut prev_program = 0;
            let mut prev_src_rgb = 0;
            let mut prev_dst_rgb = 0;
            let mut prev_src_alpha = 0;
            let mut prev_dst_alpha = 0;
            gl.GetIntegerv(ffi::CURRENT_PROGRAM, &mut prev_program);
            gl.GetIntegerv(ffi::BLEND_SRC_RGB, &mut prev_src_rgb);
            gl.GetIntegerv(ffi::BLEND_DST_RGB, &mut prev_dst_rgb);
            gl.GetIntegerv(ffi::BLEND_SRC_ALPHA, &mut prev_src_alpha);
            gl.GetIntegerv(ffi::BLEND_DST_ALPHA, &mut prev_dst_alpha);

            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::CULL_FACE);
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(
                ffi::SRC_ALPHA,
                ffi::ONE_MINUS_SRC_ALPHA,
                ffi::ZERO,
                ffi::ONE,
            );
            if gl.VertexAttribDivisor.is_loaded() {
                gl.VertexAttribDivisor(0, 0);
                gl.VertexAttribDivisor(1, 0);
            }
            gl.DisableVertexAttribArray(0);
            gl.DisableVertexAttribArray(1);
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
            gl.UseProgram(self.blit_program);
            gl.Uniform1i(self.blit_u_texture, 0);
            gl.Uniform1i(self.blit_u_use_mask, 0);
            gl.Uniform1f(self.blit_u_opacity, 1.0);
            gl.Uniform1f(self.blit_u_solid_mode, 1.0);
            gl.Uniform4f(self.blit_u_solid_color, color[0], color[1], color[2], 1.0);
            gl.Uniform1f(self.blit_u_border_width, 0.0);
            gl.Uniform1f(self.blit_u_corner_exponent, 4.2);
            gl.UniformMatrix3fv(self.blit_u_matrix, 1, ffi::FALSE, projection.as_ptr());
            gl.Uniform4f(
                self.blit_u_blit_rect,
                visible_rect.loc.x as f32,
                visible_rect.loc.y as f32,
                visible_rect.size.w as f32,
                visible_rect.size.h as f32,
            );
            gl.Uniform4f(
                self.blit_u_win_rect,
                win_rect.loc.x as f32,
                win_rect.loc.y as f32,
                win_rect.size.w as f32,
                win_rect.size.h as f32,
            );
            gl.Uniform2f(
                self.blit_u_win_size,
                win_rect.size.w as f32,
                win_rect.size.h as f32,
            );
            gl.Uniform1i(self.blit_u_is_drm, if is_drm { 1 } else { 0 });
            gl.Uniform1f(self.blit_u_corner_radius, corner_radius);
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
            gl.UseProgram(prev_program as u32);

            gl.BlendFuncSeparate(
                prev_src_rgb as u32,
                prev_dst_rgb as u32,
                prev_src_alpha as u32,
                prev_dst_alpha as u32,
            );
            if prev_blend == ffi::FALSE {
                gl.Disable(ffi::BLEND);
            }
            if prev_scissor != ffi::FALSE {
                gl.Enable(ffi::SCISSOR_TEST);
            }
            if prev_cull != ffi::FALSE {
                gl.Enable(ffi::CULL_FACE);
            }
        }
    }

    /// Dibuja el reflejo de cristal curvo difuminado de 4 capas (3 capas emplumadas + 1 línea exterior fina)
    /// siguiendo la curvatura superior e inferior y desvaneciéndose a 0 en los laterales izquierdo y derecho.
    #[allow(clippy::too_many_arguments)]
    pub fn render_glass_highlight(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        exponent: f32,
        scale: f64,
        is_dark: bool,
    ) {
        self.render_glass_highlight_clipped(
            gl,
            projection,
            screen_size,
            win_rect,
            None,
            corner_radius,
            exponent,
            scale,
            is_dark,
            false,
        );
    }

    /// Igual que [`Self::render_glass_highlight`], pero solo pinta dentro de `clip`: el reflejo
    /// sigue el contorno completo de `win_rect` y se recorta (p. ej. a la barra lateral). Con `thin`
    /// es el filo fino de la Terminal y las barras laterales ([`thin_rim_style`]).
    #[allow(clippy::too_many_arguments)]
    pub fn render_glass_highlight_clipped(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        clip: Option<Rectangle<i32, Physical>>,
        corner_radius: f32,
        exponent: f32,
        scale: f64,
        is_dark: bool,
        thin: bool,
    ) {
        let screen_rect = Rectangle::from_size(screen_size);
        let Some(mut visible_rect) = win_rect.intersection(screen_rect) else {
            return;
        };
        if let Some(clip) = clip {
            let Some(clipped) = visible_rect.intersection(clip) else {
                return;
            };
            visible_rect = clipped;
        }
        if visible_rect.size.w < 4 || visible_rect.size.h < 4 {
            return;
        }

        let is_drm = projection[4] > 0.0;
        let reduce_transparency = reduce_transparency_active();
        let (top_peak, bot_peak, top_sheen, bot_sheen) = if thin {
            let (light, shade) = thin_rim_style(is_dark);
            (light, shade, 0.0, 0.0)
        } else if reduce_transparency {
            if is_dark {
                (0.14f32, 0.08f32, 0.0f32, 0.0f32)
            } else {
                (0.22f32, 0.14f32, 0.0f32, 0.0f32)
            }
        } else if is_dark {
            (0.24f32, 0.15f32, 0.055f32, 0.03f32)
        } else {
            (0.34f32, 0.22f32, 0.12f32, 0.06f32)
        };

        unsafe {
            let prev_blend = gl.IsEnabled(ffi::BLEND);
            let prev_scissor = gl.IsEnabled(ffi::SCISSOR_TEST);
            let prev_cull = gl.IsEnabled(ffi::CULL_FACE);
            let mut prev_program = 0;
            let mut prev_src_rgb = 0;
            let mut prev_dst_rgb = 0;
            let mut prev_src_alpha = 0;
            let mut prev_dst_alpha = 0;
            gl.GetIntegerv(ffi::CURRENT_PROGRAM, &mut prev_program);
            gl.GetIntegerv(ffi::BLEND_SRC_RGB, &mut prev_src_rgb);
            gl.GetIntegerv(ffi::BLEND_DST_RGB, &mut prev_dst_rgb);
            gl.GetIntegerv(ffi::BLEND_SRC_ALPHA, &mut prev_src_alpha);
            gl.GetIntegerv(ffi::BLEND_DST_ALPHA, &mut prev_dst_alpha);

            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::CULL_FACE);
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(
                if thin { ffi::ONE } else { ffi::SRC_ALPHA },
                ffi::ONE_MINUS_SRC_ALPHA,
                ffi::ONE,
                ffi::ONE_MINUS_SRC_ALPHA,
            );
            if gl.VertexAttribDivisor.is_loaded() {
                gl.VertexAttribDivisor(0, 0);
                gl.VertexAttribDivisor(1, 0);
            }
            gl.DisableVertexAttribArray(0);
            gl.DisableVertexAttribArray(1);
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
            gl.UseProgram(self.blit_program);
            gl.Uniform1i(self.blit_u_texture, 0);
            gl.Uniform1i(self.blit_u_use_mask, 0);
            gl.Uniform1f(self.blit_u_opacity, 1.0);
            gl.Uniform1f(self.blit_u_solid_mode, if thin { 3.0 } else { 2.0 });
            gl.Uniform4f(
                self.blit_u_solid_color,
                top_peak,
                bot_peak,
                top_sheen,
                bot_sheen,
            );
            gl.Uniform1f(self.blit_u_border_width, scale.max(1.0) as f32);
            gl.Uniform1f(self.blit_u_corner_exponent, exponent);
            gl.UniformMatrix3fv(self.blit_u_matrix, 1, ffi::FALSE, projection.as_ptr());
            gl.Uniform4f(
                self.blit_u_blit_rect,
                visible_rect.loc.x as f32,
                visible_rect.loc.y as f32,
                visible_rect.size.w as f32,
                visible_rect.size.h as f32,
            );
            gl.Uniform4f(
                self.blit_u_win_rect,
                win_rect.loc.x as f32,
                win_rect.loc.y as f32,
                win_rect.size.w as f32,
                win_rect.size.h as f32,
            );
            gl.Uniform2f(
                self.blit_u_win_size,
                win_rect.size.w as f32,
                win_rect.size.h as f32,
            );
            gl.Uniform1i(self.blit_u_is_drm, if is_drm { 1 } else { 0 });
            gl.Uniform1f(self.blit_u_corner_radius, corner_radius);
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
            gl.UseProgram(prev_program as u32);

            gl.BlendFuncSeparate(
                prev_src_rgb as u32,
                prev_dst_rgb as u32,
                prev_src_alpha as u32,
                prev_dst_alpha as u32,
            );
            if prev_blend == ffi::FALSE {
                gl.Disable(ffi::BLEND);
            }
            if prev_scissor != ffi::FALSE {
                gl.Enable(ffi::SCISSOR_TEST);
            }
            if prev_cull != ffi::FALSE {
                gl.Enable(ffi::CULL_FACE);
            }
        }
    }

    /// Dibuja la previsualización translúcida de ajuste de ventana (macOS Snap Preview)
    /// con esquinas squircle que respetan el radio de la ventana activa y borde sutil, sin desenfoque.
    pub fn render_snap_preview(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        scale: f64,
    ) {
        let border_w = (1.5 * scale as f32).max(1.0);
        self.render_squircle_tint(
            gl,
            projection,
            screen_size,
            win_rect,
            corner_radius,
            [0.0, 0.48, 1.0, 0.14],
            border_w,
            [0.28, 0.65, 1.0, 0.55],
        );
    }
}

/// Dibuja la previsualización lógica de ajuste de ventana (Snap Preview) en el monitor indicado.
pub fn render_snap_preview_overlay(
    frame: &mut GlesFrame<'_, '_>,
    blur: Option<&mut GaussianBlur>,
    projection: &[f32; 9],
    screen_size: Size<i32, Physical>,
    preview_logical: Rectangle<i32, Logical>,
    output_origin: Point<i32, Logical>,
    scale: f64,
    win_phys_r: Option<i32>,
) {
    let local_preview = Rectangle::new(preview_logical.loc - output_origin, preview_logical.size);
    let preview_phys = local_preview.to_physical_precise_round(scale);
    let target_r = win_phys_r.unwrap_or((22.0 * scale).round() as i32) as f32;

    if let Some(blur) = blur {
        let _ = frame.with_context(|gl| {
            blur.render_snap_preview(gl, projection, screen_size, preview_phys, target_r, scale);
        });
    } else {
        let _ = frame.draw_solid(
            preview_phys,
            &[Rectangle::from_size(preview_phys.size)],
            Color32F::new(0.0, 0.48, 1.0, 0.14),
        );
    }
}

/// Dibuja un respaldo esmerilado con esquinas squircle detrás de una ventana en `SnapTransition`
/// cuando su buffer 1:1 aún es menor que el rectángulo animado, evitando ampliar el semáforo CSD.
/// Con `sidebar_w` > 0 (px físicos) empieza a la derecha de la barra lateral, que ya tiene su cristal.
#[allow(clippy::too_many_arguments)]
pub fn render_snap_transition_backdrop(
    frame: &mut GlesFrame<'_, '_>,
    blur: Option<&mut GaussianBlur>,
    projection: &[f32; 9],
    screen_size: Size<i32, Physical>,
    win_rect: Rectangle<i32, Physical>,
    corner_radius: f32,
    capture_below: bool,
    is_translucent: bool,
    sidebar_w: i32,
    is_dark_theme: bool,
) {
    let win_rect = Rectangle::new(
        win_rect.loc + Point::from((sidebar_w, 0)),
        Size::from((win_rect.size.w - sidebar_w, win_rect.size.h)),
    );
    if win_rect.size.w <= 0 || win_rect.size.h <= 0 {
        return;
    }
    // Junto a una barra lateral, el contenido es opaco.
    let see_through = is_translucent && sidebar_w == 0;
    let needs_blur_capture = !see_through;
    let fill_rgba = match (see_through, is_dark_theme) {
        (true, true) => [0.09, 0.09, 0.11, 0.24],
        (true, false) => [0.96, 0.96, 0.98, 0.26],
        (false, true) => [0.11, 0.11, 0.13, 0.72],
        (false, false) => [0.95, 0.95, 0.97, 0.78],
    };
    let border_rgba = if is_dark_theme {
        [1.0, 1.0, 1.0, 0.14]
    } else {
        [0.0, 0.0, 0.0, 0.08]
    };

    if let Some(blur) = blur {
        let _ = frame.with_context(|gl| {
            if needs_blur_capture {
                if capture_below {
                    blur.capture_background_region(gl, projection, screen_size, win_rect);
                }
                blur.render_captured_blur(gl, projection, screen_size, win_rect, corner_radius);
            }
            blur.render_squircle_tint(
                gl,
                projection,
                screen_size,
                win_rect,
                corner_radius,
                fill_rgba,
                1.0,
                border_rgba,
            );
        });
    } else {
        let _ = frame.draw_solid(
            win_rect,
            &[Rectangle::from_size(win_rect.size)],
            Color32F::new(fill_rgba[0], fill_rgba[1], fill_rgba[2], fill_rgba[3]),
        );
    }
}

impl GaussianBlur {
    /// Dibuja un tinte/borde squircle sólido con alfa configurable en coordenadas físicas.
    pub fn render_squircle_tint(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen_size: Size<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        fill_rgba: [f32; 4],
        border_width: f32,
        border_rgba: [f32; 4],
    ) {
        let screen_rect = Rectangle::from_size(screen_size);
        let Some(visible_rect) = win_rect.intersection(screen_rect) else {
            return;
        };
        if visible_rect.size.w < 1 || visible_rect.size.h < 1 {
            return;
        }
        let is_drm = projection[4] > 0.0;

        unsafe {
            let prev_blend = gl.IsEnabled(ffi::BLEND);
            let prev_scissor = gl.IsEnabled(ffi::SCISSOR_TEST);
            let prev_cull = gl.IsEnabled(ffi::CULL_FACE);
            let mut prev_program = 0;
            let mut prev_src_rgb = 0;
            let mut prev_dst_rgb = 0;
            let mut prev_src_alpha = 0;
            let mut prev_dst_alpha = 0;
            gl.GetIntegerv(ffi::CURRENT_PROGRAM, &mut prev_program);
            gl.GetIntegerv(ffi::BLEND_SRC_RGB, &mut prev_src_rgb);
            gl.GetIntegerv(ffi::BLEND_DST_RGB, &mut prev_dst_rgb);
            gl.GetIntegerv(ffi::BLEND_SRC_ALPHA, &mut prev_src_alpha);
            gl.GetIntegerv(ffi::BLEND_DST_ALPHA, &mut prev_dst_alpha);

            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::CULL_FACE);
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(
                ffi::SRC_ALPHA,
                ffi::ONE_MINUS_SRC_ALPHA,
                ffi::ZERO,
                ffi::ONE,
            );
            if gl.VertexAttribDivisor.is_loaded() {
                gl.VertexAttribDivisor(0, 0);
                gl.VertexAttribDivisor(1, 0);
            }
            gl.DisableVertexAttribArray(0);
            gl.DisableVertexAttribArray(1);
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
            gl.UseProgram(self.blit_program);
            gl.Uniform1i(self.blit_u_texture, 0);
            gl.Uniform1i(self.blit_u_use_mask, 0);
            gl.Uniform1f(self.blit_u_opacity, 1.0);
            gl.Uniform1f(self.blit_u_solid_mode, 1.0);
            gl.Uniform4f(
                self.blit_u_solid_color,
                fill_rgba[0],
                fill_rgba[1],
                fill_rgba[2],
                fill_rgba[3],
            );
            gl.Uniform1f(self.blit_u_border_width, border_width);
            gl.Uniform4f(
                self.blit_u_border_color,
                border_rgba[0],
                border_rgba[1],
                border_rgba[2],
                border_rgba[3],
            );
            gl.Uniform1f(self.blit_u_corner_exponent, 4.2);
            gl.UniformMatrix3fv(self.blit_u_matrix, 1, ffi::FALSE, projection.as_ptr());
            gl.Uniform4f(
                self.blit_u_blit_rect,
                visible_rect.loc.x as f32,
                visible_rect.loc.y as f32,
                visible_rect.size.w as f32,
                visible_rect.size.h as f32,
            );
            gl.Uniform4f(
                self.blit_u_win_rect,
                win_rect.loc.x as f32,
                win_rect.loc.y as f32,
                win_rect.size.w as f32,
                win_rect.size.h as f32,
            );
            gl.Uniform2f(
                self.blit_u_win_size,
                win_rect.size.w as f32,
                win_rect.size.h as f32,
            );
            gl.Uniform1i(self.blit_u_is_drm, if is_drm { 1 } else { 0 });
            gl.Uniform1f(self.blit_u_corner_radius, corner_radius);
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
            gl.UseProgram(prev_program as u32);

            gl.BlendFuncSeparate(
                prev_src_rgb as u32,
                prev_dst_rgb as u32,
                prev_src_alpha as u32,
                prev_dst_alpha as u32,
            );
            if prev_blend == ffi::FALSE {
                gl.Disable(ffi::BLEND);
            }
            if prev_scissor != ffi::FALSE {
                gl.Enable(ffi::SCISSOR_TEST);
            }
            if prev_cull != ffi::FALSE {
                gl.Enable(ffi::CULL_FACE);
            }
        }
    }
}

impl Drop for GaussianBlur {
    fn drop(&mut self) {
        // En Rust/Smithay la limpieza de recursos GL debe hacerse con el contexto EGL activo
    }
}

pub(crate) unsafe fn compile_shader(
    gl: &ffi::Gles2,
    shader_type: ffi::types::GLenum,
    src: &str,
) -> Option<ffi::types::GLuint> {
    let shader = gl.CreateShader(shader_type);
    if shader == 0 {
        return None;
    }
    let length = src.len() as ffi::types::GLint;
    gl.ShaderSource(
        shader,
        1,
        &(src.as_ptr() as *const ffi::types::GLchar),
        &length,
    );
    gl.CompileShader(shader);

    let mut success = 0;
    gl.GetShaderiv(shader, ffi::COMPILE_STATUS, &mut success);
    if success == 0 {
        let mut len = 0;
        gl.GetShaderiv(shader, ffi::INFO_LOG_LENGTH, &mut len);
        let mut buffer: Vec<u8> = vec![0; len as usize];
        gl.GetShaderInfoLog(
            shader,
            len,
            std::ptr::null_mut(),
            buffer.as_mut_ptr() as *mut ffi::types::GLchar,
        );
        error!(
            "❌ [GaussianBlur] Error al compilar shader GLSL: {}",
            String::from_utf8_lossy(&buffer)
                .trim_end_matches('\0')
                .trim()
        );
        gl.DeleteShader(shader);
        return None;
    }
    Some(shader)
}

pub(crate) unsafe fn link_program(
    gl: &ffi::Gles2,
    vert: ffi::types::GLuint,
    frag: ffi::types::GLuint,
) -> Option<ffi::types::GLuint> {
    let program = gl.CreateProgram();
    gl.AttachShader(program, vert);
    gl.AttachShader(program, frag);
    gl.LinkProgram(program);

    let mut success = 0;
    gl.GetProgramiv(program, ffi::LINK_STATUS, &mut success);
    if success == 0 {
        let mut len = 0;
        gl.GetProgramiv(program, ffi::INFO_LOG_LENGTH, &mut len);
        let mut buffer: Vec<u8> = vec![0; len as usize];
        gl.GetProgramInfoLog(
            program,
            len,
            std::ptr::null_mut(),
            buffer.as_mut_ptr() as *mut ffi::types::GLchar,
        );
        error!(
            "❌ [GaussianBlur] Error al enlazar programa GLSL: {}",
            String::from_utf8_lossy(&buffer)
                .trim_end_matches('\0')
                .trim()
        );
        gl.DeleteProgram(program);
        return None;
    }
    Some(program)
}

/// RenderElement declarativo para desenfoque de fondo Dual Kawase en Smithay.
///
/// Permite que `OutputDamageTracker` gestione automáticamente el ciclo de vida,
/// las regiones dañadas y la captura progresiva de fondo antes de renderizar
/// superficies translúcidas (ventanas con acrílico, dock y popups).
#[derive(Debug, Clone)]
pub struct BlurRenderElement {
    id: Id,
    commit: CommitCounter,
    pipeline: Arc<Mutex<GaussianBlur>>,
    rect: Rectangle<i32, Physical>,
    corner_radius: f32,
    corner_exponent: f32,
    screen_size: Size<i32, Physical>,
    geometry: Rectangle<i32, Physical>,
    src: Rectangle<f64, Buffer>,
    refraction_intensity: f32,
}

impl BlurRenderElement {
    pub fn new(
        id: impl Into<Id>,
        commit: CommitCounter,
        pipeline: Arc<Mutex<GaussianBlur>>,
        rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        corner_exponent: f32,
        screen_size: Size<i32, Physical>,
    ) -> Self {
        let geometry = rect;
        let src = Rectangle::from_size((rect.size.w as f64, rect.size.h as f64).into());
        Self {
            id: id.into(),
            commit,
            pipeline,
            rect,
            corner_radius,
            corner_exponent,
            screen_size,
            geometry,
            src,
            refraction_intensity: 0.0,
        }
    }

    /// Blur acrílico con squircle (n=4.2) para ventanas translúcidas (Nautilus, Branches, etc.).
    pub fn for_window(
        id: impl Into<Id>,
        commit: CommitCounter,
        pipeline: Arc<Mutex<GaussianBlur>>,
        rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        screen_size: Size<i32, Physical>,
    ) -> Self {
        Self::new(id, commit, pipeline, rect, corner_radius, 4.2, screen_size)
    }

    /// Blur para menús emergentes y popups con squircle (n=4.2) alineado con WindowSquircleShader.
    pub fn for_popup(
        id: impl Into<Id>,
        commit: CommitCounter,
        pipeline: Arc<Mutex<GaussianBlur>>,
        rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        screen_size: Size<i32, Physical>,
    ) -> Self {
        Self::new(id, commit, pipeline, rect, corner_radius, 4.2, screen_size)
    }

    /// Blur para la barra de tareas / Dock.
    pub fn for_dock(
        id: impl Into<Id>,
        commit: CommitCounter,
        pipeline: Arc<Mutex<GaussianBlur>>,
        rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        screen_size: Size<i32, Physical>,
    ) -> Self {
        Self::for_dock_with_refraction(id, commit, pipeline, rect, corner_radius, screen_size, 0.0)
    }

    /// Blur + refracción Liquid Glass calibrable para la barra de tareas / Dock.
    pub fn for_dock_with_refraction(
        id: impl Into<Id>,
        commit: CommitCounter,
        pipeline: Arc<Mutex<GaussianBlur>>,
        rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        screen_size: Size<i32, Physical>,
        refraction_intensity: f32,
    ) -> Self {
        let exponent = if refraction_intensity > 0.001 {
            malus_de_common::config::DOCK_SQUIRCLE_EXPONENT
        } else {
            2.0
        };
        let mut elem = Self::new(
            id,
            commit,
            pipeline,
            rect,
            corner_radius,
            exponent,
            screen_size,
        );
        elem.refraction_intensity = refraction_intensity.max(0.0);
        elem
    }
}

impl Element for BlurRenderElement {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.commit
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.src
    }

    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.geometry
    }

    fn opaque_regions(&self, _scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        // El blur es translúcido, por lo que nunca ocluye capas subyacentes
        OpaqueRegions::default()
    }

    fn alpha(&self) -> f32 {
        1.0
    }

    fn kind(&self) -> Kind {
        Kind::Unspecified
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        if commit != Some(self.current_commit()) {
            DamageSet::from_slice(&[Rectangle::from_size(self.geometry(scale).size)])
        } else {
            DamageSet::default()
        }
    }
}

impl RenderElement<GlesRenderer> for BlurRenderElement {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        _src: Rectangle<f64, Buffer>,
        _dst: Rectangle<i32, Physical>,
        _damage: &[Rectangle<i32, Physical>],
        _opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        let projection = *frame.projection();
        frame.with_context(|gl| {
            if let Ok(mut blur) = self.pipeline.lock() {
                blur.capture_background_region(gl, &projection, self.screen_size, self.rect);
                if self.refraction_intensity > 0.001 {
                    blur.render_dock_refraction_blur(
                        gl,
                        &projection,
                        self.screen_size,
                        self.rect,
                        self.corner_radius,
                        self.corner_exponent,
                        (self.corner_radius / 24.0).max(1.0),
                        self.refraction_intensity,
                        true,
                    );
                } else {
                    blur.render_blur_with_exponent(
                        gl,
                        &projection,
                        self.screen_size,
                        self.rect,
                        self.corner_radius,
                        self.corner_exponent,
                        true,
                    );
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        downsampled_size, BLUR_DOWNSAMPLE_DIVISOR, BLUR_GAUSSIAN_PASSES, CAPTURE_PAD_PX,
        FEATHERED_BLUR_FRAG_SRC, GAUSSIAN_BLUR_SRC, LOCKSCREEN_BLUR_GAUSSIAN_PASSES,
        REFRACT_FRAG_SRC, REFRACT_VERT_SRC, SPLIT_RADIUS_BLUR_FRAG_SRC,
    };

    #[test]
    fn downsampled_size_clamps_minimum_to_two() {
        assert_eq!(downsampled_size(4, 4), (2, 2));
        assert_eq!(downsampled_size(5, 8), (2, 2));
        assert_eq!(
            downsampled_size(1920, 32),
            (1920 / BLUR_DOWNSAMPLE_DIVISOR, 10)
        );
        assert_eq!(downsampled_size(900, 600), (300, 200));
    }

    #[test]
    fn blur_configuration_uses_multipass_frosted_strength() {
        assert!(BLUR_GAUSSIAN_PASSES >= 2);
        assert!(LOCKSCREEN_BLUR_GAUSSIAN_PASSES > BLUR_GAUSSIAN_PASSES);
        assert!(BLUR_DOWNSAMPLE_DIVISOR >= 2);
        assert!(CAPTURE_PAD_PX >= 24);
        assert!(GAUSSIAN_BLUR_SRC.contains("BLUR_RADIUS_SCALE = 1.75"));
    }

    #[test]
    fn refract_shader_is_isolated_and_has_no_int_uniforms() {
        assert!(REFRACT_VERT_SRC.contains("precision highp float;"));
        assert!(REFRACT_FRAG_SRC.contains("precision highp float;"));
        assert!(!REFRACT_VERT_SRC.contains("uniform int"));
        assert!(!REFRACT_FRAG_SRC.contains("uniform int"));
        assert!(REFRACT_FRAG_SRC.contains("rounded_shape_grad"));
        assert!(REFRACT_FRAG_SRC.contains("refract("));
        assert!(REFRACT_FRAG_SRC.contains("u_refract_strength"));
        assert!(REFRACT_FRAG_SRC.contains("u_source_bounds"));
    }

    #[test]
    fn feathered_blur_shader_is_isolated_and_has_no_int_uniforms() {
        assert!(FEATHERED_BLUR_FRAG_SRC.contains("precision highp float;"));
        assert!(!FEATHERED_BLUR_FRAG_SRC.contains("uniform int"));
        assert!(FEATHERED_BLUR_FRAG_SRC.contains("u_feather_edges"));
        assert!(FEATHERED_BLUR_FRAG_SRC.contains("u_shadow_strength"));
        assert!(FEATHERED_BLUR_FRAG_SRC.contains("radial_mask"));
        assert!(FEATHERED_BLUR_FRAG_SRC.contains("panel_center"));
        assert!(FEATHERED_BLUR_FRAG_SRC.contains("core_falloff"));
        assert!(FEATHERED_BLUR_FRAG_SRC.contains("smoothstep("));
    }

    #[test]
    fn split_radius_blur_shader_is_isolated_and_supports_top_bottom_radii() {
        assert!(SPLIT_RADIUS_BLUR_FRAG_SRC.contains("precision highp float;"));
        assert!(!SPLIT_RADIUS_BLUR_FRAG_SRC.contains("uniform int"));
        assert!(SPLIT_RADIUS_BLUR_FRAG_SRC.contains("u_corner_radius"));
        assert!(SPLIT_RADIUS_BLUR_FRAG_SRC.contains("u_bottom_corner_radius"));
        assert!(REFRACT_FRAG_SRC.contains("u_bottom_corner_radius"));
    }

    #[test]
    fn refract_shader_implements_tahoe_optical_bevel_and_adaptive_rim() {
        assert!(REFRACT_FRAG_SRC.contains("shoulder_slope"));
        assert!(REFRACT_FRAG_SRC.contains("lip_slope"));
        assert!(REFRACT_FRAG_SRC.contains("corner_curve"));
        assert!(REFRACT_FRAG_SRC.contains("bright_w"));
        assert!(REFRACT_FRAG_SRC.contains("fresnel"));
        assert!(REFRACT_FRAG_SRC.contains("outer_hairline"));
        assert!(REFRACT_FRAG_SRC.contains("disp_ior = 0.012"));
    }
}

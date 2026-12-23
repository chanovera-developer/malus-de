//! Pipeline de sombras proyectadas de ventanas (Window Drop Shadows) aceleradas por GPU.
//!
//! Genera sombras volumétricas ultra suaves estilo macOS con modelo analítico SDF
//! siguiendo exactamente la superelipse continua (Squircle n=4.2) de cada ventana.
//!
//! Características:
//! - Modelo de doble lóbulo (Dual-Lobe): sombra de contacto nítida + penumbra difusa ambiental.
//! - Recorte analítico interno (Inner Cutout) para preservar transparencia y acrílico.
//! - Diferenciación dinámica entre ventana activa (enfocada) e inactivas.
//! - Cero asignación de texturas intermedias y renderizado a 60/120 FPS constante.

use std::sync::Arc;

use smithay::{
    backend::renderer::{
        element::{Element, Id, Kind, RenderElement},
        gles::{ffi, GlesError, GlesFrame, GlesRenderer},
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    utils::{Buffer, Physical, Rectangle, Scale},
};
use tracing::{error, info};

/// Puntos de contorno de pico que admite el shader (`MAX_ARROW_POINTS` en GLSL).
const MAX_ARROW_POINTS: usize = 32;

const SHADOW_VERT_SRC: &str = r#"#version 300 es
precision highp float;

uniform mat3 u_matrix;
uniform vec4 u_quad_rect; // (loc.x, loc.y, size.w, size.h) en coordenadas físicas de pantalla
uniform vec4 u_cut_rect;  // Región interior totalmente opaca/descartada (local x, y, w, h)

out vec2 v_local_px; // Coordenadas locales en píxeles dentro del quad de sombra (0..w, 0..h)

void main() {
    float x0 = 0.0;
    float y0 = 0.0;
    float x1 = u_quad_rect.z;
    float y1 = u_quad_rect.w;

    int quad_idx = gl_VertexID / 6;
    int tri_v = gl_VertexID % 6;

    if (u_cut_rect.z > 0.0 && u_cut_rect.w > 0.0) {
        if (quad_idx == 0) {
            // Banda superior
            y1 = u_cut_rect.y;
        } else if (quad_idx == 1) {
            // Banda inferior
            y0 = u_cut_rect.y + u_cut_rect.w;
        } else if (quad_idx == 2) {
            // Banda izquierda
            x1 = u_cut_rect.x;
            y0 = u_cut_rect.y;
            y1 = u_cut_rect.y + u_cut_rect.w;
        } else {
            // Banda derecha
            x0 = u_cut_rect.x + u_cut_rect.z;
            y0 = u_cut_rect.y;
            y1 = u_cut_rect.y + u_cut_rect.w;
        }
    }

    float u = (tri_v == 1 || tri_v == 4 || tri_v == 5) ? 1.0 : 0.0;
    float v = (tri_v == 2 || tri_v == 3 || tri_v == 5) ? 1.0 : 0.0;

    vec2 local_px = vec2(mix(x0, x1, u), mix(y0, y1, v));
    vec2 screen_pos = u_quad_rect.xy + local_px;
    v_local_px = local_px;

    vec3 ndc = u_matrix * vec3(screen_pos, 1.0);
    gl_Position = vec4(ndc.xy, 0.0, 1.0);
}
"#;

const SHADOW_FRAG_SRC: &str = r#"#version 300 es
precision highp float;

in vec2 v_local_px;
out vec4 frag_color;

uniform vec2 u_win_size;        // Dimensiones físicas de la ventana visible
uniform vec2 u_pad;             // Margen de expansión (pad_x, pad_y_top)
uniform float u_corner_radius;  // Radio squircle superior de la ventana (ej. 32.0 px)
uniform float u_bottom_corner_radius; // Radio squircle inferior (igual al superior salvo bordes asimétricos)
uniform float u_exponent;       // Exponente superelíptico (4.2 continuo)
uniform float u_blur_radius;    // Radio de dispersión gaussiana
uniform float u_spread;         // Expansión sólida de la sombra
uniform float u_offset_y;       // Desplazamiento de luz cenital (luz hacia abajo, u_offset_y > 0)
uniform float u_opacity;        // Opacidad pico de la sombra
uniform float u_contact_strength;
// Pico de los globos (contorno abierto de base a base, en px relativos a la esquina superior
// izquierda de la ventana; la punta en y < 0). Con u_arrow_count == 0 no hay pico.
const int MAX_ARROW_POINTS = 32;
uniform int u_arrow_count;
uniform vec2 u_arrow_pts[MAX_ARROW_POINTS];

// Distancia con signo a un polígono (cerrado por su base), de Inigo Quilez.
float arrow_sdf(vec2 p) {
    float d = dot(p - u_arrow_pts[0], p - u_arrow_pts[0]);
    float s = 1.0;
    for (int i = 0; i < MAX_ARROW_POINTS; i++) {
        if (i >= u_arrow_count) {
            break;
        }
        int j = (i == 0) ? u_arrow_count - 1 : i - 1;
        vec2 vi = u_arrow_pts[i];
        vec2 vj = u_arrow_pts[j];
        vec2 e = vj - vi;
        vec2 w = p - vi;
        vec2 b = w - e * clamp(dot(w, e) / max(dot(e, e), 1e-6), 0.0, 1.0);
        d = min(d, dot(b, b));
        bvec3 c = bvec3(p.y >= vi.y, p.y < vj.y, e.x * w.y > e.y * w.x);
        if (all(c) || all(not(c))) {
            s = -s;
        }
    }
    return s * sqrt(d);
}

// Une el pico (si lo hay) a la distancia `d` del cuerpo; `p` es relativo a la esquina superior
// izquierda de la ventana y `grow` ensancha el pico como `u_spread` al cuerpo.
float with_arrow(float d, vec2 p, float grow) {
    if (u_arrow_count < 3) {
        return d;
    }
    return min(d, arrow_sdf(p) - grow);
}

// Distancia con signo analítica a un rectángulo con esquinas circulares perfectas (Euclidiana L2)
float rounded_box_sdf(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}

// Distancia con signo analítica a un squircle superelíptico (n=4.2) para el recorte interior
float squircle_sdf(vec2 p, vec2 b, float r, float exp_val) {
    if (r <= 0.5) {
        return max(abs(p.x) - b.x, abs(p.y) - b.y);
    }
    vec2 d = abs(p) - b + vec2(r);
    if (d.x <= 0.0 || d.y <= 0.0) {
        return max(d.x, d.y) - r;
    }
    return pow(pow(d.x, exp_val) + pow(d.y, exp_val), 1.0 / exp_val) - r;
}

void main() {
    // Centro físico y semiejes de la ventana dentro del quad de sombra
    vec2 win_center = u_pad + u_win_size * 0.5;
    vec2 win_half = u_win_size * 0.5;
    float max_r = min(win_half.x, win_half.y);
    float r_top = (u_corner_radius > 0.5) ? min(u_corner_radius, max_r) : 0.0;
    float r_bot = (u_bottom_corner_radius > 0.5) ? min(u_bottom_corner_radius, max_r) : 0.0;

    // 1. Recorte interior (Inner Cutout): la sombra sólo existe FUERA del contorno visible de la ventana.
    // Transición suave [-1.5, 0.0] que desliza la sombra justo bajo el borde anti-aliased
    // de la ventana para garantizar cero desfases ni líneas blancas visibles.
    vec2 p_win = v_local_px - win_center;
    float r_win = (p_win.y < 0.0) ? r_top : r_bot;
    float d_win = with_arrow(
        squircle_sdf(p_win, win_half, r_win, u_exponent),
        v_local_px - u_pad,
        0.0
    );
    float inner_mask = smoothstep(-1.5, 0.0, d_win);

    if (inner_mask <= 0.001) {
        discard;
    }

    // 2. Modelo de doble lóbulo estilo macOS (Sequoia / Sonoma):
    // Usamos distancia euclidiana L2 pura (rounded_box_sdf) para la difusión de la sombra,
    // garantizando que las esquinas de la penumbra se abran en abanico circular perfecto
    // y sin aristas ni picos diagonales.
    //
    // - Sombra de contacto: sutil y cercana al contorno
    vec2 contact_center = win_center + vec2(0.0, u_offset_y * 0.2);
    vec2 p_contact = v_local_px - contact_center;
    float r_contact = (p_contact.y < 0.0) ? r_top : r_bot;
    float d_contact = max(with_arrow(
        rounded_box_sdf(p_contact, win_half, r_contact),
        p_contact + win_half,
        0.0
    ), 0.0);
    float contact_sigma = max(u_blur_radius * 0.22, 2.0);
    float contact = exp(-pow(d_contact / contact_sigma, 2.0)) * u_contact_strength;

    // - Sombra ambiental: amplia y etérea penumbra difusa que cae suavemente hacia abajo
    vec2 ambient_center = win_center + vec2(0.0, u_offset_y);
    vec2 p_ambient = v_local_px - ambient_center;
    vec2 ambient_half = win_half + vec2(u_spread);
    float r_ambient = (p_ambient.y < 0.0) ? r_top : r_bot;
    float d_ambient = max(with_arrow(
        rounded_box_sdf(p_ambient, ambient_half, r_ambient + u_spread),
        p_ambient + win_half,
        u_spread
    ), 0.0);
    float ambient_sigma = max(u_blur_radius * 0.85, 6.0);
    float ambient = exp(-pow(d_ambient / ambient_sigma, 2.0)) * 0.72;

    float shadow_intensity = contact + ambient;
    float final_alpha = shadow_intensity * u_opacity * inner_mask;

    if (final_alpha <= 0.001) {
        discard;
    }

    frag_color = vec4(0.0, 0.0, 0.0, final_alpha);
}
"#;

/// Sombra de ventana: `(blur_radius, offset_y, opacidad)` en píxeles físicos. La inactiva
/// usa la penumbra amplia que antes tenía la activa, y la activa es algo más intensa y
/// profunda, para que ambas se lean como ventanas flotantes y la activa destaque.
/// La usan el dibujo y el tamaño del área de la sombra: cambiarla aquí mantiene los dos al día.
pub(crate) fn window_shadow_style(is_active: bool, scale: f64) -> (f32, f32, f32) {
    let s = scale as f32;
    if is_active {
        (44.0 * s, 14.0 * s, 0.17)
    } else {
        (36.0 * s, 10.0 * s, 0.12)
    }
}

/// Hasta dónde llega la sombra de una ventana desde su borde, por el lado que más.
pub(crate) fn window_shadow_reach(scale: f64) -> i32 {
    let (blur_radius, offset_y, _) = window_shadow_style(true, scale);
    (blur_radius * 2.8 + offset_y).ceil() as i32
}

#[derive(Debug)]
pub struct WindowShadowPipeline {
    program: ffi::types::GLuint,
    u_matrix: ffi::types::GLint,
    u_quad_rect: ffi::types::GLint,
    u_cut_rect: ffi::types::GLint,
    u_win_size: ffi::types::GLint,
    u_pad: ffi::types::GLint,
    u_corner_radius: ffi::types::GLint,
    u_bottom_corner_radius: ffi::types::GLint,
    u_exponent: ffi::types::GLint,
    u_blur_radius: ffi::types::GLint,
    u_spread: ffi::types::GLint,
    u_offset_y: ffi::types::GLint,
    u_opacity: ffi::types::GLint,
    u_contact_strength: ffi::types::GLint,
    u_arrow_count: ffi::types::GLint,
    u_arrow_pts: ffi::types::GLint,
}

impl WindowShadowPipeline {
    pub fn new(gl: &ffi::Gles2) -> Option<Self> {
        unsafe {
            let vert = compile_shader(gl, ffi::VERTEX_SHADER, SHADOW_VERT_SRC)?;
            let Some(frag) = compile_shader(gl, ffi::FRAGMENT_SHADER, SHADOW_FRAG_SRC) else {
                gl.DeleteShader(vert);
                return None;
            };

            let program = gl.CreateProgram();
            gl.AttachShader(program, vert);
            gl.AttachShader(program, frag);
            gl.LinkProgram(program);

            gl.DeleteShader(vert);
            gl.DeleteShader(frag);

            let mut status = 0;
            gl.GetProgramiv(program, ffi::LINK_STATUS, &mut status);
            if status == 0 {
                let mut len = 0;
                gl.GetProgramiv(program, ffi::INFO_LOG_LENGTH, &mut len);
                let mut buffer = vec![0u8; len as usize];
                gl.GetProgramInfoLog(
                    program,
                    len,
                    std::ptr::null_mut(),
                    buffer.as_mut_ptr() as *mut ffi::types::GLchar,
                );
                error!(
                    "❌ [WindowShadowPipeline] Error en enlace de shaders: {}",
                    String::from_utf8_lossy(&buffer)
                        .trim_end_matches('\0')
                        .trim()
                );
                gl.DeleteProgram(program);
                return None;
            }

            let u_matrix =
                gl.GetUniformLocation(program, c"u_matrix".as_ptr() as *const ffi::types::GLchar);
            let u_quad_rect = gl.GetUniformLocation(
                program,
                c"u_quad_rect".as_ptr() as *const ffi::types::GLchar,
            );
            let u_cut_rect =
                gl.GetUniformLocation(program, c"u_cut_rect".as_ptr() as *const ffi::types::GLchar);
            let u_win_size =
                gl.GetUniformLocation(program, c"u_win_size".as_ptr() as *const ffi::types::GLchar);
            let u_pad =
                gl.GetUniformLocation(program, c"u_pad".as_ptr() as *const ffi::types::GLchar);
            let u_corner_radius = gl.GetUniformLocation(
                program,
                c"u_corner_radius".as_ptr() as *const ffi::types::GLchar,
            );
            let u_bottom_corner_radius = gl.GetUniformLocation(
                program,
                c"u_bottom_corner_radius".as_ptr() as *const ffi::types::GLchar,
            );
            let u_exponent =
                gl.GetUniformLocation(program, c"u_exponent".as_ptr() as *const ffi::types::GLchar);
            let u_blur_radius = gl.GetUniformLocation(
                program,
                c"u_blur_radius".as_ptr() as *const ffi::types::GLchar,
            );
            let u_spread =
                gl.GetUniformLocation(program, c"u_spread".as_ptr() as *const ffi::types::GLchar);
            let u_offset_y =
                gl.GetUniformLocation(program, c"u_offset_y".as_ptr() as *const ffi::types::GLchar);
            let u_opacity =
                gl.GetUniformLocation(program, c"u_opacity".as_ptr() as *const ffi::types::GLchar);
            let u_contact_strength = gl.GetUniformLocation(
                program,
                c"u_contact_strength".as_ptr() as *const ffi::types::GLchar,
            );

            let u_arrow_count = gl.GetUniformLocation(
                program,
                c"u_arrow_count".as_ptr() as *const ffi::types::GLchar,
            );
            let u_arrow_pts = gl.GetUniformLocation(
                program,
                c"u_arrow_pts".as_ptr() as *const ffi::types::GLchar,
            );

            info!("✨ [WindowShadowPipeline] Pipeline de sombras squircle superelípticas (n=4.2) inicializado en GPU");

            Some(Self {
                program,
                u_matrix,
                u_quad_rect,
                u_cut_rect,
                u_win_size,
                u_pad,
                u_corner_radius,
                u_bottom_corner_radius,
                u_exponent,
                u_blur_radius,
                u_spread,
                u_offset_y,
                u_opacity,
                u_contact_strength,
                u_arrow_count,
                u_arrow_pts,
            })
        }
    }

    /// Renderiza la sombra proyectada de una ventana
    pub fn render_shadow(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        is_active: bool,
        scale: f64,
    ) {
        self.render_shadow_alpha(
            gl,
            projection,
            win_rect,
            corner_radius,
            is_active,
            scale,
            1.0,
        );
    }

    /// Renderiza la sombra proyectada de una ventana multiplicada por un factor de opacidad `alpha` [0..1]
    #[allow(clippy::too_many_arguments)]
    pub fn render_shadow_alpha(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        is_active: bool,
        scale: f64,
        alpha: f32,
    ) {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.001 {
            return;
        }

        // Luz cenital: la sombra cae hacia abajo (offset_y) con una penumbra amplia y circular.
        let (blur_radius, offset_y, opacity) = window_shadow_style(is_active, scale);
        let spread = 0.0f32;

        self.render_shadow_with_style(
            gl,
            projection,
            win_rect,
            corner_radius,
            blur_radius,
            spread,
            offset_y,
            opacity * a,
            0.28 * a,
        );
    }

    /// Renderiza el desvanecimiento de la sombra durante la transición inicial/final del Genie
    #[allow(clippy::too_many_arguments)]
    pub fn render_genie_shadow(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        win_rect: crate::genie::GenieRect,
        corner_radius: f32,
        scale: f64,
        k: f32,
        j: f32,
        is_fullscreen_or_max: bool,
    ) {
        if is_fullscreen_or_max || j > 0.0 || k >= 0.45 {
            return;
        }
        let shadow_alpha = (1.0 - k / 0.45).clamp(0.0, 1.0);
        let shadow_win_rect = Rectangle::new(
            (win_rect.x.round() as i32, win_rect.y.round() as i32).into(),
            (
                win_rect.width.round() as i32,
                win_rect.height.round() as i32,
            )
                .into(),
        );
        self.render_shadow_alpha(
            gl,
            projection,
            shadow_win_rect,
            corner_radius,
            true,
            scale,
            shadow_alpha,
        );
    }

    pub fn render_dock_shadow_radii(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        dock_rect: Rectangle<i32, Physical>,
        radius_top: f32,
        radius_bottom: f32,
        scale: f64,
    ) {
        self.render_shadow_with_style_and_radii(
            gl,
            projection,
            dock_rect,
            radius_top,
            radius_bottom,
            malus_de_common::config::DOCK_SQUIRCLE_EXPONENT,
            36.0 * scale as f32,
            0.0,
            10.0 * scale as f32,
            0.12,
            0.28,
            &[],
        );
    }

    pub fn render_dock_shadow(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        dock_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        scale: f64,
    ) {
        self.render_shadow_with_style_and_exponent(
            gl,
            projection,
            dock_rect,
            corner_radius,
            malus_de_common::config::DOCK_SQUIRCLE_EXPONENT,
            36.0 * scale as f32,
            0.0,
            10.0 * scale as f32,
            0.12,
            0.28,
        );
    }

    pub fn render_menu_shadow(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        menu_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        scale: f64,
    ) {
        self.render_menu_shadow_alpha(gl, projection, menu_rect, corner_radius, scale, 1.0);
    }

    pub fn render_menu_shadow_alpha(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        menu_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        scale: f64,
        alpha: f32,
    ) {
        self.render_menu_shadow_alpha_with_exponent(
            gl,
            projection,
            menu_rect,
            corner_radius,
            4.2,
            scale,
            alpha,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_menu_shadow_alpha_with_exponent(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        menu_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        exponent: f32,
        scale: f64,
        alpha: f32,
    ) {
        self.render_menu_shadow_with_arrow(
            gl,
            projection,
            menu_rect,
            corner_radius,
            exponent,
            scale,
            alpha,
            &[],
        );
    }

    /// Sombra de un globo: la del menú, siguiendo también el contorno del pico (`arrow`, en px
    /// físicos relativos a la esquina superior izquierda de `menu_rect`; vacío si no hay pico).
    #[allow(clippy::too_many_arguments)]
    pub fn render_menu_shadow_with_arrow(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        menu_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        exponent: f32,
        scale: f64,
        alpha: f32,
        arrow: &[[f32; 2]],
    ) {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.001 {
            return;
        }
        let blur_radius = 28.0 * scale as f32;
        let spread = 0.0f32;
        let offset_y = 6.0 * scale as f32;
        let opacity = 0.15f32 * a;
        self.render_shadow_with_style_and_radii(
            gl,
            projection,
            menu_rect,
            corner_radius,
            corner_radius,
            exponent,
            blur_radius,
            spread,
            offset_y,
            opacity,
            0.18 * a,
            arrow,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shadow_with_style(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        blur_radius: f32,
        spread: f32,
        offset_y: f32,
        opacity: f32,
        contact_strength: f32,
    ) {
        self.render_shadow_with_style_and_exponent(
            gl,
            projection,
            win_rect,
            corner_radius,
            4.2,
            blur_radius,
            spread,
            offset_y,
            opacity,
            contact_strength,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shadow_with_style_and_exponent(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        exponent: f32,
        blur_radius: f32,
        spread: f32,
        offset_y: f32,
        opacity: f32,
        contact_strength: f32,
    ) {
        self.render_shadow_with_style_and_radii(
            gl,
            projection,
            win_rect,
            corner_radius,
            corner_radius,
            exponent,
            blur_radius,
            spread,
            offset_y,
            opacity,
            contact_strength,
            &[],
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shadow_with_style_and_radii(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        win_rect: Rectangle<i32, Physical>,
        radius_top: f32,
        radius_bottom: f32,
        exponent: f32,
        blur_radius: f32,
        spread: f32,
        offset_y: f32,
        opacity: f32,
        contact_strength: f32,
        arrow: &[[f32; 2]],
    ) {
        if win_rect.size.w <= 0 || win_rect.size.h <= 0 {
            return;
        }
        // Más puntos de los que admite el shader: se sombrea solo el cuerpo.
        let arrow = if arrow.len() <= MAX_ARROW_POINTS { arrow } else { &[] };

        // Expansión del quad de sombra para dar margen completo a la penumbra difusa:
        // Puesto que la luz viene de arriba, la sombra cae hacia abajo (+Y):
        let pad_x = (blur_radius * 2.5).round() as i32;
        let pad_y_top = (blur_radius * 1.8).round() as i32;
        let pad_y_bottom = (blur_radius * 2.8 + offset_y).round() as i32;

        let quad_x = win_rect.loc.x - pad_x;
        let quad_y = win_rect.loc.y - pad_y_top;
        let quad_w = win_rect.size.w + pad_x * 2;
        let quad_h = win_rect.size.h + pad_y_top + pad_y_bottom;

        // Omitir el rectángulo interior 100% descartado por `inner_mask` para evitar sobre-dibujo en ventanas grandes (ej. 4K)
        let effective_r = radius_top
            .max(radius_bottom)
            .min(win_rect.size.w as f32 * 0.5)
            .min(win_rect.size.h as f32 * 0.5);
        let inset = (effective_r + 2.5).ceil() as i32;
        let cut_w = win_rect.size.w - inset * 2;
        let cut_h = win_rect.size.h - inset * 2;
        let cut_x = pad_x + inset;
        let cut_y = pad_y_top + inset;
        let use_ring = cut_w > 0 && cut_h > 0;

        unsafe {
            // Guardar estado GL previo sin consultas síncronas costosas al hardware de la GPU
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

            // Desactivar scissor previo para que la penumbra no sea recortada
            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::CULL_FACE);

            // Blending que oscurece el fondo suavemente según alpha sin degradar el canal alfa del framebuffer (mantiene 1.0)
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(
                ffi::SRC_ALPHA,
                ffi::ONE_MINUS_SRC_ALPHA,
                ffi::ZERO,
                ffi::ONE,
            );

            gl.UseProgram(self.program);

            gl.UniformMatrix3fv(self.u_matrix, 1, ffi::FALSE, projection.as_ptr());
            gl.Uniform4f(
                self.u_quad_rect,
                quad_x as f32,
                quad_y as f32,
                quad_w as f32,
                quad_h as f32,
            );
            if use_ring {
                gl.Uniform4f(
                    self.u_cut_rect,
                    cut_x as f32,
                    cut_y as f32,
                    cut_w as f32,
                    cut_h as f32,
                );
            } else {
                gl.Uniform4f(self.u_cut_rect, 0.0, 0.0, 0.0, 0.0);
            }
            gl.Uniform2f(
                self.u_win_size,
                win_rect.size.w as f32,
                win_rect.size.h as f32,
            );
            gl.Uniform2f(self.u_pad, pad_x as f32, pad_y_top as f32);
            gl.Uniform1f(self.u_corner_radius, radius_top);
            gl.Uniform1f(self.u_bottom_corner_radius, radius_bottom);
            gl.Uniform1f(self.u_exponent, exponent);
            gl.Uniform1f(self.u_blur_radius, blur_radius);
            gl.Uniform1f(self.u_spread, spread);
            gl.Uniform1f(self.u_offset_y, offset_y);
            gl.Uniform1f(self.u_opacity, opacity);
            gl.Uniform1f(self.u_contact_strength, contact_strength);
            // Los uniformes persisten en el programa: hay que poner el pico a cero cuando no lo hay.
            gl.Uniform1i(self.u_arrow_count, arrow.len() as i32);
            if !arrow.is_empty() {
                gl.Uniform2fv(self.u_arrow_pts, arrow.len() as i32, arrow.as_ptr() as *const f32);
            }

            // Desactivar atributos previos para renderizar directamente vía gl_VertexID procedural
            // e impedir cualquier interferencia de VertexAttribDivisor previo de Smithay
            if gl.VertexAttribDivisor.is_loaded() {
                gl.VertexAttribDivisor(0, 0);
                gl.VertexAttribDivisor(1, 0);
            }
            gl.DisableVertexAttribArray(0);
            gl.DisableVertexAttribArray(1);
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);

            gl.DrawArrays(ffi::TRIANGLES, 0, if use_ring { 24 } else { 6 });

            // Restaurar estado GL previo exacto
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

unsafe fn compile_shader(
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
            "❌ [WindowShadowPipeline] Error compilando shader: {}",
            String::from_utf8_lossy(&buffer)
                .trim_end_matches('\0')
                .trim()
        );
        gl.DeleteShader(shader);
        return None;
    }

    Some(shader)
}

/// RenderElement declarativo para sombras de ventana en Smithay.
///
/// Permite que `OutputDamageTracker` rastree los cambios de posición, tamaño,
/// foco y commits de la ventana, calculando el daño exacto y omitiendo el
/// redibujado de la sombra cuando la ventana está estática.
#[derive(Debug, Clone)]
pub struct WindowShadowRenderElement {
    id: Id,
    commit: CommitCounter,
    pipeline: Arc<WindowShadowPipeline>,
    win_rect: Rectangle<i32, Physical>,
    corner_radius: f32,
    is_active: bool,
    scale: f64,
    geometry: Rectangle<i32, Physical>,
    src: Rectangle<f64, Buffer>,
}

impl WindowShadowRenderElement {
    pub fn new(
        id: impl Into<Id>,
        commit: CommitCounter,
        pipeline: Arc<WindowShadowPipeline>,
        win_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        is_active: bool,
        scale: f64,
    ) -> Self {
        let (blur_radius, offset_y, _) = window_shadow_style(is_active, scale);

        let pad_x = (blur_radius * 2.5).round() as i32;
        let pad_y_top = (blur_radius * 1.8).round() as i32;
        let pad_y_bottom = (blur_radius * 2.8 + offset_y).round() as i32;

        let quad_x = win_rect.loc.x - pad_x;
        let quad_y = win_rect.loc.y - pad_y_top;
        let quad_w = win_rect.size.w + pad_x * 2;
        let quad_h = win_rect.size.h + pad_y_top + pad_y_bottom;

        let geometry: Rectangle<i32, Physical> =
            Rectangle::new((quad_x, quad_y).into(), (quad_w, quad_h).into());
        let src: Rectangle<f64, Buffer> =
            Rectangle::from_size((quad_w as f64, quad_h as f64).into());

        Self {
            id: id.into(),
            commit,
            pipeline,
            win_rect,
            corner_radius,
            is_active,
            scale,
            geometry,
            src,
        }
    }
}

impl Element for WindowShadowRenderElement {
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
        // La sombra proyectada es translúcida en su totalidad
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

impl RenderElement<GlesRenderer> for WindowShadowRenderElement {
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
            self.pipeline.render_shadow(
                gl,
                &projection,
                self.win_rect,
                self.corner_radius,
                self.is_active,
                self.scale,
            );
        })
    }
}

/// RenderElement declarativo para la sombra proyectada del Dock.
#[derive(Debug, Clone)]
pub struct DockShadowRenderElement {
    id: Id,
    commit: CommitCounter,
    pipeline: Arc<WindowShadowPipeline>,
    dock_rect: Rectangle<i32, Physical>,
    corner_radius: f32,
    scale: f64,
    geometry: Rectangle<i32, Physical>,
    src: Rectangle<f64, Buffer>,
}

impl DockShadowRenderElement {
    pub fn new(
        id: impl Into<Id>,
        commit: CommitCounter,
        pipeline: Arc<WindowShadowPipeline>,
        dock_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        scale: f64,
    ) -> Self {
        let dock_shadow_pad = (80.0 * scale).round() as i32;
        let quad_x = dock_rect.loc.x - dock_shadow_pad;
        let quad_y = dock_rect.loc.y - dock_shadow_pad;
        let quad_w = dock_rect.size.w + dock_shadow_pad * 2;
        let quad_h = dock_rect.size.h + dock_shadow_pad * 2;

        let geometry: Rectangle<i32, Physical> =
            Rectangle::new((quad_x, quad_y).into(), (quad_w, quad_h).into());
        let src: Rectangle<f64, Buffer> =
            Rectangle::from_size((quad_w as f64, quad_h as f64).into());

        Self {
            id: id.into(),
            commit,
            pipeline,
            dock_rect,
            corner_radius,
            scale,
            geometry,
            src,
        }
    }
}

impl Element for DockShadowRenderElement {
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

impl RenderElement<GlesRenderer> for DockShadowRenderElement {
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
            self.pipeline.render_dock_shadow(
                gl,
                &projection,
                self.dock_rect,
                self.corner_radius,
                self.scale,
            );
        })
    }
}

/// RenderElement declarativo para sombras de menús contextuales y popups.
#[derive(Debug, Clone)]
pub struct MenuShadowRenderElement {
    id: Id,
    commit: CommitCounter,
    pipeline: Arc<WindowShadowPipeline>,
    menu_rect: Rectangle<i32, Physical>,
    corner_radius: f32,
    scale: f64,
    /// Contorno del pico del globo, si lo tiene (ver [`crate::state::ArrowOutline`]).
    arrow: Option<crate::state::ArrowOutline>,
    geometry: Rectangle<i32, Physical>,
    src: Rectangle<f64, Buffer>,
}

const _: () = assert!(crate::state::ARROW_OUTLINE_POINTS <= MAX_ARROW_POINTS);

impl MenuShadowRenderElement {
    /// Sombra de un globo cuyo pico sombrea también, si `arrow` lo trae.
    pub fn with_arrow(
        id: impl Into<Id>,
        commit: CommitCounter,
        pipeline: Arc<WindowShadowPipeline>,
        menu_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        scale: f64,
        arrow: Option<crate::state::ArrowOutline>,
    ) -> Self {
        Self {
            arrow,
            ..Self::new(id, commit, pipeline, menu_rect, corner_radius, scale)
        }
    }

    pub fn new(
        id: impl Into<Id>,
        commit: CommitCounter,
        pipeline: Arc<WindowShadowPipeline>,
        menu_rect: Rectangle<i32, Physical>,
        corner_radius: f32,
        scale: f64,
    ) -> Self {
        let blur_radius = 28.0 * scale as f32;
        let pad_x = (blur_radius * 2.5).round() as i32;
        let pad_y = (blur_radius * 2.5).round() as i32;

        let quad_x = menu_rect.loc.x - pad_x;
        let quad_y = menu_rect.loc.y - pad_y;
        let quad_w = menu_rect.size.w + pad_x * 2;
        let quad_h = menu_rect.size.h + pad_y * 2;

        let geometry: Rectangle<i32, Physical> =
            Rectangle::new((quad_x, quad_y).into(), (quad_w, quad_h).into());
        let src: Rectangle<f64, Buffer> =
            Rectangle::from_size((quad_w as f64, quad_h as f64).into());

        Self {
            id: id.into(),
            commit,
            pipeline,
            menu_rect,
            corner_radius,
            scale,
            arrow: None,
            geometry,
            src,
        }
    }
}

impl Element for MenuShadowRenderElement {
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

impl RenderElement<GlesRenderer> for MenuShadowRenderElement {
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
            self.pipeline.render_menu_shadow_with_arrow(
                gl,
                &projection,
                self.menu_rect,
                self.corner_radius,
                4.2,
                self.scale,
                1.0,
                self.arrow.as_ref().map_or(&[][..], |a| &a[..]),
            );
        })
    }
}

//! Cristal del Centro de Control, calcado de macOS Tahoe.
//!
//! Cuatro piezas, ajustadas por mínimos cuadrados sobre una grabación del Centro de Control de macOS
//! (error medio: telón 1,1/255, tarjetas 1,3/255, paneles 1,4/255):
//!
//! 1. **Telón**: el fondo se desenfoca con un radio que varía por zonas (σ = 3 pt bajo las tarjetas,
//!    0 al salir de ellas) y se atenúa un 12 %. No es un fundido entre nítido y borroso: el radio
//!    crece poco a poco, y por eso no se nota dónde empieza.
//! 2. **Tarjetas y paneles**: lente que dobla el fondo hacia dentro siguiendo la normal de una
//!    cápsula, esmerilado ligero, saturación realzada y un filo de luz arriba y abajo.
//! 3. **Huecos de «Editar controles»**: discos mates (el fondo muy desenfocado, con la mitad de
//!    contraste) en las celdas libres, y una silueta apenas más clara donde va a caer el control que
//!    se arrastra. Mientras se edita, toda la pantalla se atenúa un poco más.
//! 4. **Texto vibrante**: GTK no puede sumar luz (sus colores son siempre alfa premultiplicado
//!    válido), así que pinta los textos secundarios en un color clave y aquí se convierten en luz
//!    aditiva sobre el cristal (ver `VIBRANT_FRAG_SRC`).

use smithay::{
    backend::renderer::gles::{ffi, GlesFrame, GlesRenderer, GlesTexProgram, UniformName},
    utils::{Physical, Point, Rectangle, Size},
};
use malus_de_common::{
    config::TOP_BAR_HEIGHT,
    ipc::{GlassMaterial, GlassRegion},
};
use tracing::{error, info, warn};

use crate::blur::{compile_shader, link_program};

/// Cuánto se extiende el telón más allá de las tarjetas: izquierda y abajo (px lógicos).
const VEIL_PAD_LEFT_PT: f64 = 142.0;
const VEIL_PAD_BOTTOM_PT: f64 = 138.0;
/// Margen que se lee alrededor de una tarjeta suelta: lo que alcanzan el esmerilado y el telón. La
/// lente siempre mira hacia dentro.
const BALLOON_READ_PAD_PT: f64 = 16.0;
/// Negro que cubre toda la pantalla en «Editar controles».
pub const EDIT_DIM: f32 = 0.115;
/// Margen del trazo exterior del filo (px lógicos).
const RIM_OUTSET_PT: f32 = 1.5;

/// Una tarjeta o panel de cristal, en píxeles físicos de la salida.
#[derive(Debug, Clone, Copy)]
pub struct Tile {
    pub rect: Rectangle<i32, Physical>,
    pub radius: f32,
    /// Exponente de la superelipse de las esquinas (2 = circular).
    pub exponent: f32,
    pub alpha: f32,
    /// `0` = tarjeta, `1` = panel de submenú; entre medias, el morph de una a otro.
    pub panel: f32,
    /// Ratón encima (`0`–`1`): suma un poco de luz.
    pub hover: f32,
    /// Pulsada (`0`–`1`): multiplica la luz del fondo.
    pub press: f32,
    /// Relleno blanco (`0`–`1`) de los botones de una celda cuando están activos.
    pub fill: f32,
    pub material: GlassMaterial,
}

/// Todo lo que hace falta para dibujar un fotograma del Centro de Control.
#[derive(Debug, Clone)]
pub struct Scene {
    /// Rectángulo que ocupan las tarjetas (rejilla y botón de editar), en px físicos.
    pub anchor: Rectangle<i32, Physical>,
    /// Alto de la barra superior: ahí el telón no atenúa (lo hace `render_menu_bar_dim`, encima).
    pub menu_bar_h: i32,
    /// Presencia del telón (`0` = fondo intacto).
    pub veil: f32,
    pub tiles: Vec<Tile>,
    pub scale: f32,
    /// Fuerza de la lente del borde (`1` = macOS).
    pub lens: f32,
    /// Tarjeta suelta (globos de volumen y brillo): solo se lee esta zona, y el telón se ve a través
    /// del cristal pero no se pinta alrededor.
    pub zone: Option<Rectangle<i32, Physical>>,
}

impl Scene {
    /// Traduce lo que anuncia la barra superior (regiones en px lógicos de su capa, `base`) a la
    /// salida. `visible` es la parte de la capa que está dentro de la pantalla.
    pub fn build(
        base: Rectangle<i32, Physical>,
        regions: &[GlassRegion],
        (veil, tiles, _): (f32, f32, f32),
        visible: f32,
        scale: f64,
        lens: f32,
    ) -> Option<Self> {
        let to_px = |v: i32| (v as f64 * scale).round() as i32;
        let tiles: Vec<(f32, Tile)> = regions
            .iter()
            .filter(|r| r.width >= 4 && r.height >= 4)
            .map(|r| {
                let size = Size::from((to_px(r.width), to_px(r.height)));
                let max_r = size.w.min(size.h) as f32 * 0.5;
                let tile = Tile {
                    rect: Rectangle::new(base.loc + Point::from((to_px(r.x), to_px(r.y))), size),
                    radius: (r.radius * scale as f32).min(max_r),
                    exponent: r
                        .exponent
                        .unwrap_or(if r.is_capsule { 2.0 } else { 4.2 }),
                    alpha: tiles * visible * (1.0 - r.fade.clamp(0.0, 1.0)),
                    panel: r.panel,
                    hover: r.hover,
                    press: r.press,
                    fill: r.fill,
                    material: r.material,
                };
                (r.panel, tile)
            })
            .collect();
        // El telón sigue a la rejilla, no al panel que crece sobre ella ni a los huecos (en modo
        // edición la barra superior manda una región invisible que lo estira poco a poco).
        let anchor = tiles
            .iter()
            .filter(|(panel, t)| *panel <= 0.0 && t.material == GlassMaterial::Glass)
            .map(|(_, t)| t.rect)
            .reduce(|a, b| a.merge(b))
            .unwrap_or(base);
        let tiles: Vec<Tile> = tiles.into_iter().map(|(_, t)| t).collect();
        let veil = veil * visible;
        (veil > 0.002 || tiles.iter().any(|t| t.alpha > 0.002)).then(|| Self {
            anchor,
            menu_bar_h: to_px(TOP_BAR_HEIGHT),
            veil,
            tiles,
            scale: scale as f32,
            lens,
            zone: None,
        })
    }

    /// Una tarjeta sola, sin el Centro de Control abierto. Se ve como la primera de la rejilla: con
    /// el fondo un poco atenuado y desenfocado por el telón, que es lo que hace legible el texto.
    pub fn balloon(
        rect: Rectangle<i32, Physical>,
        radius: f32,
        exponent: f32,
        alpha: f32,
        scale: f64,
        lens: f32,
    ) -> Self {
        let pt = |v: f64| (v * scale).ceil() as i32;
        let pad = pt(BALLOON_READ_PAD_PT);
        Self {
            // Rejilla imaginaria del alto habitual: así el telón no se desvanece bajo la tarjeta.
            anchor: Rectangle::new(rect.loc, rect.size + Size::from((0, pt(420.0)))),
            menu_bar_h: 0,
            veil: 1.0,
            tiles: vec![Tile {
                rect,
                radius,
                exponent,
                alpha,
                panel: 0.0,
                hover: 0.0,
                press: 0.0,
                fill: 0.0,
                material: GlassMaterial::Glass,
            }],
            scale: scale as f32,
            lens,
            zone: Some(Rectangle::new(
                rect.loc - Point::from((pad, pad)),
                rect.size + Size::from((pad * 2, pad * 2)),
            )),
        }
    }

    /// El control que se arrastra: `region` relativa a la esquina del icono (`origin`, en px físicos).
    /// Su cristal deforma lo que tiene debajo tal como está en pantalla, con las demás tarjetas y sus
    /// textos ya dibujados, y por eso va sin telón.
    pub fn dragged(
        origin: Point<i32, Physical>,
        region: GlassRegion,
        scale: f64,
        lens: f32,
    ) -> Option<Self> {
        let at_icon = Rectangle::new(origin, Size::from((1, 1)));
        let mut scene = Self::build(at_icon, &[region], (0.0, 1.0, 1.0), 1.0, scale, lens)?;
        let pad = (BALLOON_READ_PAD_PT * scale).ceil() as i32;
        let rect = scene.tiles[0].rect;
        scene.menu_bar_h = 0;
        scene.zone = Some(Rectangle::new(
            rect.loc - Point::from((pad, pad)),
            rect.size + Size::from((pad * 2, pad * 2)),
        ));
        Some(scene)
    }

    /// Zona de pantalla que lee y repinta el telón.
    pub fn region(&self, screen: Size<i32, Physical>) -> Rectangle<i32, Physical> {
        if let Some(zone) = self.zone {
            return zone.intersection(Rectangle::from_size(screen)).unwrap_or_default();
        }
        let s = self.scale as f64;
        let x0 = (self.anchor.loc.x - (VEIL_PAD_LEFT_PT * s).round() as i32).clamp(0, screen.w);
        let y1 = (self.anchor.loc.y
            + self.anchor.size.h
            + (VEIL_PAD_BOTTOM_PT * s).round() as i32)
            .clamp(0, screen.h);
        Rectangle::new(
            Point::from((x0, 0)),
            Size::from(((screen.w - x0).max(0), y1)),
        )
    }
}

/// Fondo capturado por [`crate::blur::GaussianBlur::capture_background_region`].
#[derive(Debug, Clone, Copy)]
pub struct Backdrop {
    pub tex: ffi::types::GLuint,
    pub size: (i32, i32),
    /// `true` si la fila 0 de la textura es la superior (DRM).
    pub top_down: bool,
    /// Zona válida de la textura `[u0, v0, u1, v1]`.
    pub valid_uv: [f32; 4],
}

/// Rectángulo `u_rect` (px de pantalla). Con `u_ndc` = 1 se rasteriza sobre el FBO del telón.
const VERT_SRC: &str = r#"#version 300 es
precision highp float;

uniform mat3 u_matrix;
uniform vec4 u_rect;
uniform float u_ndc;
uniform float u_top_down;

out vec2 v_px;

void main() {
    float u = (gl_VertexID == 1 || gl_VertexID == 3) ? 1.0 : 0.0;
    float v = (gl_VertexID == 2 || gl_VertexID == 3) ? 1.0 : 0.0;
    v_px = u_rect.xy + vec2(u, v) * u_rect.zw;
    if (u_ndc > 0.5) {
        // El FBO guarda las filas en el mismo orden que la captura.
        float row = (u_top_down > 0.5) ? v : (1.0 - v);
        gl_Position = vec4(u * 2.0 - 1.0, row * 2.0 - 1.0, 0.0, 1.0);
    } else {
        gl_Position = vec4((u_matrix * vec3(v_px, 1.0)).xy, 0.0, 1.0);
    }
}
"#;

/// Rampas del telón, comunes a las dos pasadas y a la atenuación de la barra superior.
/// `u_anchor` = (izquierda, derecha de las tarjetas, abajo, ancho de pantalla) en px.
macro_rules! veil_glsl {
    () => {
        r#"
uniform vec4 u_anchor;
uniform float u_scale;
uniform float u_veil;

float veil_sigma_px(vec2 px) {
    float x = (px.x - u_anchor.x) / u_scale;
    float y = (px.y - u_anchor.z) / u_scale;
    float r = (px.x - u_anchor.y) / u_scale;
    float s = 2.96 * smoothstep(-53.0, 45.7, x)
        * (1.0 - smoothstep(-44.7, 53.0, y))
        * (1.0 - 0.61 * smoothstep(-34.8, 13.5, r));
    return s * u_scale * u_veil;
}

float veil_dim(vec2 px) {
    float x = (px.x - u_anchor.x) / u_scale;
    float y = (px.y - u_anchor.z) / u_scale;
    return 0.12 * u_veil * smoothstep(-140.7, 49.0, x) * (1.0 - smoothstep(-46.2, 136.0, y));
}
"#
    };
}

/// Una de las dos pasadas del desenfoque separable de radio variable. La segunda atenúa.
const VEIL_FRAG_SRC: &str = concat!(
    r#"#version 300 es
precision highp float;

in vec2 v_px;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform vec4 u_src_region;
uniform vec4 u_src_bounds;
uniform float u_top_down;
uniform vec2 u_dir;
uniform float u_menu_bar_h;
"#,
    veil_glsl!(),
    r#"
vec2 src_uv(vec2 px) {
    vec2 t = (px - u_src_region.xy) / u_src_region.zw;
    if (u_top_down < 0.5) {
        t.y = 1.0 - t.y;
    }
    return clamp(t, u_src_bounds.xy, u_src_bounds.zw);
}

void main() {
    float sigma = veil_sigma_px(v_px);
    vec3 acc = texture(u_texture, src_uv(v_px)).rgb;
    if (sigma > 0.05) {
        // 17 muestras hasta 2,6 σ; en el centro, con radios pequeños, caen dentro del mismo píxel.
        float wsum = 1.0;
        for (int i = 1; i <= 8; i++) {
            float t = float(i) * 0.325;
            float w = exp(-0.5 * t * t);
            vec2 o = u_dir * t * sigma;
            acc += w * (texture(u_texture, src_uv(v_px + o)).rgb + texture(u_texture, src_uv(v_px - o)).rgb);
            wsum += 2.0 * w;
        }
        acc /= wsum;
    }
    if (u_dir.y > 0.5) {
        float dim = veil_dim(v_px);
        // Sobre la franja de la barra superior la atenuación se aplica después, junto con sus iconos.
        dim *= step(u_menu_bar_h, v_px.y);
        acc = acc * (1.0 - dim) + vec3(0.0373 * dim);
    }
    frag_color = vec4(acc, 1.0);
}
"#
);

/// Atenuación de la barra superior, ya dibujada: negro con el alfa del telón.
const DIM_FRAG_SRC: &str = concat!(
    r#"#version 300 es
precision highp float;

in vec2 v_px;
out vec4 frag_color;
"#,
    veil_glsl!(),
    r#"
void main() {
    frag_color = vec4(0.0, 0.0, 0.0, veil_dim(v_px));
}
"#
);

/// Negro uniforme con alfa `u_alpha`.
const FLAT_FRAG_SRC: &str = r#"#version 300 es
precision highp float;

out vec4 frag_color;

uniform float u_alpha;

void main() {
    frag_color = vec4(0.0, 0.0, 0.0, u_alpha);
}
"#;

/// Copia el telón ya procesado a la pantalla.
const COPY_FRAG_SRC: &str = r#"#version 300 es
precision highp float;

in vec2 v_px;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform vec4 u_region;
uniform float u_top_down;

void main() {
    vec2 t = (v_px - u_region.xy) / u_region.zw;
    if (u_top_down < 0.5) {
        t.y = 1.0 - t.y;
    }
    frag_color = vec4(texture(u_texture, t).rgb, 1.0);
}
"#;

const TILE_FRAG_SRC: &str = r#"#version 300 es
precision highp float;

in vec2 v_px;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform vec4 u_region;
uniform float u_top_down;
uniform vec4 u_tile;
uniform float u_radius;
uniform float u_exponent;
uniform float u_scale;
uniform float u_alpha;
uniform float u_panel;
uniform float u_hover;
uniform float u_press;
uniform float u_fill;
uniform float u_lens;
uniform float u_material;

vec3 backdrop(vec2 px) {
    vec2 t = (px - u_region.xy) / u_region.zw;
    if (u_top_down < 0.5) {
        t.y = 1.0 - t.y;
    }
    return texture(u_texture, t).rgb;
}

// Espiral de Vogel de 48 muestras repartidas según una gaussiana, todas con el mismo peso.
vec3 frosted(vec2 px, float sigma) {
    vec3 acc = vec3(0.0);
    for (int i = 0; i < 48; i++) {
        float fi = float(i) + 0.5;
        float r = min(sqrt(-2.0 * log(1.0 - fi / 48.0)), 2.6) * sigma;
        float th = fi * 2.39996323;
        acc += backdrop(px + vec2(cos(th), sin(th)) * r);
    }
    return acc / 48.0;
}

// Luz acumulada del filo desde el borde hasta la profundidad `d` (pt): blanca, 0,37 en el primer
// medio punto y 0,21 en el segundo (x), más un punto entero teñido del color de detrás (y).
// Restar dos valores da la media exacta de un píxel a cualquier escala.
vec2 rim_light(float d) {
    return vec2(0.37 * clamp(d, 0.0, 0.5) + 0.21 * clamp(d - 0.5, 0.0, 0.5), clamp(d, 0.0, 1.0));
}

void main() {
    vec2 half_size = u_tile.zw * 0.5;
    vec2 p = v_px - (u_tile.xy + half_size);
    vec2 sp = vec2(p.x < 0.0 ? -1.0 : 1.0, p.y < 0.0 ? -1.0 : 1.0);
    float min_half = min(half_size.x, half_size.y);
    float r = clamp(u_radius, 1.0, min_half);

    // Distancia y normal de la silueta real (superelipse en las esquinas).
    vec2 q = abs(p) - half_size + vec2(r);
    vec2 c = max(q, vec2(0.0));
    float dist;
    vec2 n;
    if (c.x > 0.0 && c.y > 0.0) {
        float l = pow(pow(c.x, u_exponent) + pow(c.y, u_exponent), 1.0 / u_exponent);
        vec2 g = pow(c / l, vec2(u_exponent - 1.0));
        float gl = max(length(g), 1e-4);
        // Dividir entre el gradiente mantiene el filo con el mismo grosor en toda la esquina.
        dist = (l - r) / gl;
        n = sp * g / gl;
    } else {
        dist = max(q.x, q.y) - r;
        n = (q.x > q.y) ? vec2(sp.x, 0.0) : vec2(0.0, sp.y);
    }
    if (u_exponent < 2.05) {
        // Curva continua de Apple: en las píldoras el borde recto empieza a doblarse a 1,5 radios del
        // extremo, no a 1. La diferencia con el semicírculo es una joroba suave de ~2 % del radio.
        float t = (half_size.x - abs(p.x)) / r - 0.9;
        dist += 0.0187 * r * exp(-t * t / 0.078) * abs(n.y)
            * clamp((half_size.x / half_size.y - 1.0) * 2.0, 0.0, 1.0);
    }
    float cover = clamp(0.5 - dist, 0.0, 1.0);
    if (u_material > 0.5) {
        float a = cover * u_alpha;
        if (a <= 0.002) {
            discard;
        }
        if (u_material > 1.5) {
            // Hueco del control arrastrado: el mismo fondo con un poco de luz.
            frag_color = vec4(vec3(0.087 * a), 0.0);
        } else {
            vec3 bg = frosted(v_px, 16.0 * u_scale);
            float l = dot(bg, vec3(0.2126, 0.7152, 0.0722));
            frag_color = vec4(clamp(bg - vec3(0.54 * l) + vec3(0.297), 0.0, 1.0) * a, a);
        }
        return;
    }
    float d_pt = -dist / u_scale;
    float half_px = 0.5 / u_scale;

    // Trazo oscuro de medio punto por fuera, solo en los lados.
    float outside = clamp(min(-d_pt + half_px, 0.5) - max(-d_pt - half_px, 0.0), 0.0, 1.0) / (2.0 * half_px);
    float dark = 0.67 * n.x * n.x * n.x * n.x * outside * (1.0 - cover);

    if (cover <= 0.0) {
        float a = dark * u_alpha;
        if (a <= 0.002) {
            discard;
        }
        frag_color = vec4(0.0, 0.0, 0.0, a);
        return;
    }

    // Lente: s(d) = d + D·(1 - d/W)^k hacia dentro, siguiendo la normal de una cápsula. En las
    // píldoras pequeñas se encoge con ellas.
    float fit = clamp(min_half / (32.0 * u_scale), 0.3, 1.0);
    float lens_d = mix(56.7, 59.0, u_panel) * fit;
    float lens_w = mix(17.5, 35.0, u_panel) * fit;
    float lens_k = mix(3.12, 3.96, u_panel);
    float d_in = max(d_pt, 0.0);
    float disp = lens_d * pow(clamp(1.0 - d_in / lens_w, 0.0, 1.0), lens_k) * u_scale * u_lens;
    vec2 cap = max(abs(p) - half_size + vec2(min_half), vec2(0.0));
    float cap_len = length(cap);
    vec2 lens_n = (cap_len > 1e-3) ? sp * cap / cap_len : n;
    vec3 col = frosted(v_px - lens_n * disp, mix(2.3, 3.9, u_panel) * u_scale);

    float luma = dot(col, vec3(0.2126, 0.7152, 0.0722));
    col = mix(0.69, 0.63, u_panel) * mix(vec3(luma), col, mix(1.79, 1.70, u_panel))
        + vec3(mix(0.1055, 0.1008, u_panel));

    // Halo y filo de luz: fuertes arriba y abajo, nulos en los lados.
    float ny = pow(abs(n.y), 2.2);
    float glow = exp(-max(d_in - 1.0, 0.0) / 1.5) * step(1.0, d_in);
    vec2 rim = (rim_light(d_pt + half_px) - rim_light(d_pt - half_px)) / (2.0 * half_px);
    col = clamp(col, vec3(0.0), vec3(1.0));
    vec3 tinted = max(col - vec3(0.58 * dot(col, vec3(0.2126, 0.7152, 0.0722))), vec3(0.0));
    vec3 edge = (vec3(rim.x) + 0.43 * rim.y * tinted) * ny;
    col *= 1.0 + 0.38 * u_press;
    col += vec3(0.027 * u_hover) + (vec3(0.075) + 0.12 * tinted) * glow * ny;
    col = mix(clamp(col, vec3(0.0), vec3(1.0)), vec3(1.0), u_fill);

    float a = cover * u_alpha;
    vec3 premul = min(col * a + edge * u_alpha * (1.0 - u_fill), vec3(1.0));
    frag_color = vec4(premul, a + dark * u_alpha * (1.0 - a));
}
"#;

/// Convierte el color clave de los textos vibrantes en luz aditiva.
///
/// GTK los pinta con `rgb(255, 0, s)`: tras premultiplicar, un píxel con cobertura `c` vale
/// `(c, 0, s·c, c)`. Aquí sale como `(s·c, s·c, s·c, 0)`, que al componer suma luz al cristal. Si
/// debajo hay un blanco translúcido `w` (la fila resaltada de una lista), queda en el canal verde y
/// se conserva. Solo cuentan los píxeles con rojo = alfa y verde de fondo translúcido, algo que no
/// ocurre en iconos, interruptores ni carátulas.
pub const VIBRANT_FRAG_SRC: &str = r#"#version 100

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

vec4 vibrant(vec4 c) {
    float add = c.b - c.g;
    float white = c.g / max(1.0 - c.a + c.g, 1e-3);
    // En los fundidos (alfa < 1) el texto puede cruzarse con un icono blanco casi opaco.
    float max_white = c.a < 0.97 ? 0.75 : 0.25;
    bool key = abs(c.a - c.r) < 0.006 && add > 0.002 && (c.g < 0.01 || white < max_white);
    return key ? vec4(vec3(c.g + add), c.g) : c;
}

void main() {
    vec4 color = texture2D(tex, v_coords);
#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0);
#endif
    gl_FragColor = vibrant(color) * alpha;
}
"#;

/// Programa GL con sus uniforms resueltos bajo demanda por nombre.
#[derive(Debug, Clone, Copy)]
struct Program(ffi::types::GLuint);

impl Program {
    unsafe fn new(gl: &ffi::Gles2, frag: &str) -> Option<Self> {
        let v = compile_shader(gl, ffi::VERTEX_SHADER, VERT_SRC)?;
        let Some(f) = compile_shader(gl, ffi::FRAGMENT_SHADER, frag) else {
            gl.DeleteShader(v);
            return None;
        };
        let program = link_program(gl, v, f);
        gl.DeleteShader(v);
        gl.DeleteShader(f);
        program.map(Self)
    }

    unsafe fn loc(&self, gl: &ffi::Gles2, name: &std::ffi::CStr) -> ffi::types::GLint {
        gl.GetUniformLocation(self.0, name.as_ptr())
    }
    unsafe fn f1(&self, gl: &ffi::Gles2, name: &std::ffi::CStr, v: f32) {
        gl.Uniform1f(self.loc(gl, name), v);
    }
    unsafe fn f2(&self, gl: &ffi::Gles2, name: &std::ffi::CStr, v: [f32; 2]) {
        gl.Uniform2f(self.loc(gl, name), v[0], v[1]);
    }
    unsafe fn f4(&self, gl: &ffi::Gles2, name: &std::ffi::CStr, v: [f32; 4]) {
        gl.Uniform4f(self.loc(gl, name), v[0], v[1], v[2], v[3]);
    }
}

fn rect_f(r: Rectangle<i32, Physical>) -> [f32; 4] {
    [
        r.loc.x as f32,
        r.loc.y as f32,
        r.size.w as f32,
        r.size.h as f32,
    ]
}

#[derive(Debug)]
pub struct ControlCenterGlass {
    veil: Program,
    dim: Program,
    flat: Program,
    copy: Program,
    tile: Program,
    /// Destinos de las dos pasadas del telón: los del Centro de Control y los de las tarjetas
    /// sueltas. Se usan a la vez al arrastrar un control, y así no se recrean en cada fotograma.
    targets: [VeilTargets; 2],
}

#[derive(Debug, Clone, Copy, Default)]
struct VeilTargets {
    fbos: [ffi::types::GLuint; 2],
    textures: [ffi::types::GLuint; 2],
    size: (i32, i32),
}

impl VeilTargets {
    unsafe fn ensure_size(&mut self, gl: &ffi::Gles2, w: i32, h: i32) {
        if self.size == (w, h) {
            return;
        }
        for i in 0..2 {
            gl.BindTexture(ffi::TEXTURE_2D, self.textures[i]);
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
            for (name, value) in [
                (ffi::TEXTURE_MIN_FILTER, ffi::LINEAR),
                (ffi::TEXTURE_MAG_FILTER, ffi::LINEAR),
                (ffi::TEXTURE_WRAP_S, ffi::CLAMP_TO_EDGE),
                (ffi::TEXTURE_WRAP_T, ffi::CLAMP_TO_EDGE),
            ] {
                gl.TexParameteri(ffi::TEXTURE_2D, name, value as i32);
            }
            gl.BindFramebuffer(ffi::FRAMEBUFFER, self.fbos[i]);
            gl.FramebufferTexture2D(
                ffi::FRAMEBUFFER,
                ffi::COLOR_ATTACHMENT0,
                ffi::TEXTURE_2D,
                self.textures[i],
                0,
            );
        }
        self.size = (w, h);
    }
}

impl ControlCenterGlass {
    pub fn new(gl: &ffi::Gles2) -> Option<Self> {
        unsafe {
            let sources =
                [VEIL_FRAG_SRC, DIM_FRAG_SRC, FLAT_FRAG_SRC, COPY_FRAG_SRC, TILE_FRAG_SRC];
            let programs: Vec<Program> = sources
                .iter()
                .map_while(|src| Program::new(gl, src))
                .collect();
            let [veil, dim, flat, copy, tile] = programs[..] else {
                for p in programs {
                    gl.DeleteProgram(p.0);
                }
                warn!("⚠️ [CcGlass] Shaders del Centro de Control no disponibles; se dibujará sin cristal.");
                return None;
            };
            let mut targets = [VeilTargets::default(); 2];
            for t in &mut targets {
                gl.GenFramebuffers(2, t.fbos.as_mut_ptr());
                gl.GenTextures(2, t.textures.as_mut_ptr());
            }
            info!("✨ [CcGlass] Cristal del Centro de Control listo en GPU.");
            Some(Self {
                veil,
                dim,
                flat,
                copy,
                tile,
                targets,
            })
        }
    }

    unsafe fn set_veil(&self, gl: &ffi::Gles2, p: Program, scene: &Scene, screen_w: i32) {
        let a = scene.anchor;
        p.f4(
            gl,
            c"u_anchor",
            [
                a.loc.x as f32,
                (a.loc.x + a.size.w) as f32,
                (a.loc.y + a.size.h) as f32,
                screen_w as f32,
            ],
        );
        p.f1(gl, c"u_scale", scene.scale.max(0.1));
        p.f1(gl, c"u_veil", scene.veil.clamp(0.0, 1.0));
    }

    /// Dibuja el telón y las tarjetas sobre el framebuffer enlazado.
    pub fn render(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen: Size<i32, Physical>,
        backdrop: Backdrop,
        scene: &Scene,
    ) {
        let region = scene.region(screen);
        if region.size.w < 8 || region.size.h < 8 || backdrop.size != (screen.w, screen.h) {
            return;
        }
        let has_veil = scene.veil > 0.002 && scene.zone.is_none();
        let has_tiles = scene.tiles.iter().any(|t| t.alpha > 0.002);
        if !has_veil && !has_tiles {
            return;
        }
        let top_down = if backdrop.top_down { 1.0 } else { 0.0 };
        let region_f = rect_f(region);

        unsafe {
            let state = GlState::save(gl);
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
            gl.ActiveTexture(ffi::TEXTURE0);
            let targets = &mut self.targets[usize::from(scene.zone.is_some())];
            targets.ensure_size(gl, region.size.w, region.size.h);
            let VeilTargets { fbos, textures, .. } = *targets;

            // 1. Telón: dos pasadas (horizontal y vertical) sobre los FBO propios.
            let p = self.veil;
            gl.UseProgram(p.0);
            gl.Viewport(0, 0, region.size.w, region.size.h);
            gl.Uniform1i(p.loc(gl, c"u_texture"), 0);
            p.f4(gl, c"u_rect", region_f);
            p.f1(gl, c"u_ndc", 1.0);
            p.f1(gl, c"u_top_down", top_down);
            p.f1(gl, c"u_menu_bar_h", scene.menu_bar_h as f32);
            self.set_veil(gl, p, scene, screen.w);

            gl.BindFramebuffer(ffi::FRAMEBUFFER, fbos[0]);
            gl.BindTexture(ffi::TEXTURE_2D, backdrop.tex);
            p.f4(
                gl,
                c"u_src_region",
                [0.0, 0.0, screen.w as f32, screen.h as f32],
            );
            p.f4(gl, c"u_src_bounds", backdrop.valid_uv);
            p.f2(gl, c"u_dir", [1.0, 0.0]);
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

            gl.BindFramebuffer(ffi::FRAMEBUFFER, fbos[1]);
            gl.BindTexture(ffi::TEXTURE_2D, textures[0]);
            p.f4(gl, c"u_src_region", region_f);
            p.f4(gl, c"u_src_bounds", [0.0, 0.0, 1.0, 1.0]);
            p.f2(gl, c"u_dir", [0.0, 1.0]);
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

            // 2. A la pantalla. Fuera de las rampas el telón es idéntico al fondo: no hay costura.
            state.bind_target(gl);
            gl.BindTexture(ffi::TEXTURE_2D, textures[1]);
            if has_veil {
                let p = self.copy;
                gl.UseProgram(p.0);
                gl.Uniform1i(p.loc(gl, c"u_texture"), 0);
                gl.UniformMatrix3fv(
                    p.loc(gl, c"u_matrix"),
                    1,
                    ffi::FALSE,
                    projection.as_ptr(),
                );
                p.f4(gl, c"u_rect", region_f);
                p.f4(gl, c"u_region", region_f);
                p.f1(gl, c"u_ndc", 0.0);
                p.f1(gl, c"u_top_down", top_down);
                gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
            }

            // 3. Tarjetas, en orden: la última queda encima.
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(
                ffi::ONE,
                ffi::ONE_MINUS_SRC_ALPHA,
                ffi::ZERO,
                ffi::ONE,
            );
            let p = self.tile;
            gl.UseProgram(p.0);
            gl.Uniform1i(p.loc(gl, c"u_texture"), 0);
            gl.UniformMatrix3fv(p.loc(gl, c"u_matrix"), 1, ffi::FALSE, projection.as_ptr());
            p.f4(gl, c"u_region", region_f);
            p.f1(gl, c"u_ndc", 0.0);
            p.f1(gl, c"u_top_down", top_down);
            p.f1(gl, c"u_scale", scene.scale.max(0.1));
            p.f1(gl, c"u_lens", scene.lens.clamp(0.0, 1.5));
            let pad = (RIM_OUTSET_PT * scene.scale).ceil().max(1.0);
            for t in scene.tiles.iter().filter(|t| t.alpha > 0.002) {
                let r = rect_f(t.rect);
                p.f4(
                    gl,
                    c"u_rect",
                    [r[0] - pad, r[1] - pad, r[2] + pad * 2.0, r[3] + pad * 2.0],
                );
                p.f4(gl, c"u_tile", r);
                p.f1(gl, c"u_radius", t.radius);
                p.f1(gl, c"u_exponent", t.exponent.clamp(1.5, 8.0));
                p.f1(gl, c"u_alpha", t.alpha.clamp(0.0, 1.0));
                p.f1(gl, c"u_panel", t.panel.clamp(0.0, 1.0));
                p.f1(gl, c"u_hover", t.hover.clamp(0.0, 1.0));
                p.f1(gl, c"u_press", t.press.clamp(0.0, 1.0));
                p.f1(gl, c"u_fill", t.fill.clamp(0.0, 1.0));
                p.f1(
                    gl,
                    c"u_material",
                    match t.material {
                        GlassMaterial::Glass => 0.0,
                        GlassMaterial::Slot => 1.0,
                        GlassMaterial::Vacancy => 2.0,
                    },
                );
                gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
            }
            gl.BindTexture(ffi::TEXTURE_2D, 0);
            state.restore(gl);
        }
    }

    /// Atenúa la barra superior, con sus iconos ya dibujados, igual que el resto del telón.
    pub fn render_menu_bar_dim(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen: Size<i32, Physical>,
        scene: &Scene,
    ) {
        let region = scene.region(screen);
        if scene.veil <= 0.002 || scene.menu_bar_h <= 0 || region.size.w < 8 {
            return;
        }
        let strip = Rectangle::new(
            region.loc,
            Size::from((region.size.w, scene.menu_bar_h.min(screen.h))),
        );
        self.draw_black(gl, projection, strip, self.dim, |p| unsafe {
            self.set_veil(gl, p, scene, screen.w)
        });
    }

    /// Atenúa toda la pantalla en «Editar controles» (`editing`: `0`–`1`). Va antes de capturar el
    /// fondo, para que el telón y los cristales lo recojan ya atenuado.
    pub fn render_edit_dim(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen: Size<i32, Physical>,
        editing: f32,
    ) {
        if editing > 0.002 {
            self.draw_black(gl, projection, Rectangle::from_size(screen), self.flat, |p| unsafe {
                p.f1(gl, c"u_alpha", EDIT_DIM * editing.min(1.0))
            });
        }
    }

    /// Rellena `rect` con `program`, que devuelve negro translúcido.
    fn draw_black(
        &self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        rect: Rectangle<i32, Physical>,
        program: Program,
        set_uniforms: impl FnOnce(Program),
    ) {
        unsafe {
            let state = GlState::save(gl);
            if gl.VertexAttribDivisor.is_loaded() {
                gl.VertexAttribDivisor(0, 0);
                gl.VertexAttribDivisor(1, 0);
            }
            gl.DisableVertexAttribArray(0);
            gl.DisableVertexAttribArray(1);
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::CULL_FACE);
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(
                ffi::ONE,
                ffi::ONE_MINUS_SRC_ALPHA,
                ffi::ZERO,
                ffi::ONE,
            );
            let p = program;
            gl.UseProgram(p.0);
            gl.UniformMatrix3fv(p.loc(gl, c"u_matrix"), 1, ffi::FALSE, projection.as_ptr());
            p.f4(gl, c"u_rect", rect_f(rect));
            p.f1(gl, c"u_ndc", 0.0);
            p.f1(gl, c"u_top_down", 1.0);
            set_uniforms(p);
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
            state.restore(gl);
        }
    }
}

/// Estado GL que Smithay espera encontrar intacto tras el pase propio.
struct GlState {
    fbo: i32,
    viewport: [i32; 4],
    active_tex: i32,
    program: i32,
    blend_func: [i32; 4],
    blend: bool,
    scissor: bool,
    cull: bool,
}

impl GlState {
    unsafe fn save(gl: &ffi::Gles2) -> Self {
        let get = |name| {
            let mut v = 0;
            gl.GetIntegerv(name, &mut v);
            v
        };
        let mut viewport = [0; 4];
        gl.GetIntegerv(ffi::VIEWPORT, viewport.as_mut_ptr());
        Self {
            fbo: get(ffi::FRAMEBUFFER_BINDING),
            viewport,
            active_tex: get(ffi::ACTIVE_TEXTURE),
            program: get(ffi::CURRENT_PROGRAM),
            blend_func: [
                get(ffi::BLEND_SRC_RGB),
                get(ffi::BLEND_DST_RGB),
                get(ffi::BLEND_SRC_ALPHA),
                get(ffi::BLEND_DST_ALPHA),
            ],
            blend: gl.IsEnabled(ffi::BLEND) != ffi::FALSE,
            scissor: gl.IsEnabled(ffi::SCISSOR_TEST) != ffi::FALSE,
            cull: gl.IsEnabled(ffi::CULL_FACE) != ffi::FALSE,
        }
    }

    unsafe fn bind_target(&self, gl: &ffi::Gles2) {
        gl.BindFramebuffer(ffi::FRAMEBUFFER, self.fbo as u32);
        let v = self.viewport;
        gl.Viewport(v[0], v[1], v[2], v[3]);
    }

    unsafe fn restore(&self, gl: &ffi::Gles2) {
        self.bind_target(gl);
        gl.ActiveTexture(self.active_tex as u32);
        gl.UseProgram(self.program as u32);
        let f = self.blend_func.map(|v| v as u32);
        gl.BlendFuncSeparate(f[0], f[1], f[2], f[3]);
        for (on, cap) in [
            (self.blend, ffi::BLEND),
            (self.scissor, ffi::SCISSOR_TEST),
            (self.cull, ffi::CULL_FACE),
        ] {
            if on {
                gl.Enable(cap);
            } else {
                gl.Disable(cap);
            }
        }
    }
}

/// Shader de textura que decodifica los textos vibrantes al dibujar la capa del Centro de Control.
#[derive(Debug, Clone)]
pub struct VibrantTextShader {
    program: GlesTexProgram,
}

impl VibrantTextShader {
    pub fn new(renderer: &mut GlesRenderer) -> Option<Self> {
        let uniforms: [UniformName<'_>; 0] = [];
        match renderer.compile_custom_texture_shader(VIBRANT_FRAG_SRC, &uniforms) {
            Ok(program) => Some(Self { program }),
            Err(e) => {
                error!("❌ [CcGlass] Error al compilar el shader de texto vibrante: {e:?}");
                None
            }
        }
    }

    /// Lo aplica a lo siguiente que se dibuje; deshacer con `clear_tex_program_override`.
    pub fn apply(&self, frame: &mut GlesFrame<'_, '_>) {
        frame.override_default_tex_program(self.program.clone(), Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(veil: f32) -> Scene {
        Scene {
            anchor: Rectangle::new(Point::from((1000, 70)), Size::from((292, 484))),
            menu_bar_h: 32,
            veil,
            tiles: Vec::new(),
            scale: 1.0,
            lens: 1.0,
            zone: None,
        }
    }

    #[test]
    fn balloon_reads_only_around_itself_and_stays_inside_the_screen() {
        let rect = Rectangle::new(Point::from((3228, 76)), Size::from((584, 128)));
        let s = Scene::balloon(rect, 64.0, 2.8, 0.5, 2.0, 1.0);
        let region = s.region(Size::from((3840, 2160)));
        assert_eq!(region.loc, Point::from((3196, 44)));
        assert_eq!(region.size, Size::from((612 + 32, 192)));
        assert!(region.contains_rect(s.tiles[0].rect));
        assert_eq!(s.tiles[0].alpha, 0.5);
    }

    #[test]
    fn scene_scales_regions_and_anchors_the_veil_to_the_grid() {
        let base = Rectangle::new(Point::from((100, 20)), Size::from((640, 1200)));
        let tile = GlassRegion {
            x: 10,
            y: 20,
            width: 140,
            height: 64,
            radius: 32.0,
            is_capsule: true,
            ..Default::default()
        };
        let panel = GlassRegion {
            x: 0,
            y: 0,
            width: 308,
            height: 152,
            radius: 30.0,
            panel: 0.5,
            ..Default::default()
        };
        let hidden = GlassRegion { y: 400, fade: 1.0, ..tile };
        let s = Scene::build(base, &[tile, hidden, panel], (1.0, 1.0, 1.0), 1.0, 2.0, 1.0).unwrap();
        assert_eq!(s.tiles[0].rect.loc, Point::from((120, 60)));
        assert_eq!(s.tiles[0].radius, 64.0);
        assert_eq!(s.tiles[0].exponent, 2.0);
        assert_eq!(s.tiles[1].alpha, 0.0);
        assert_eq!(s.tiles[2].exponent, 4.2);
        // La tarjeta oculta sigue contando para el telón; el panel no.
        assert_eq!(s.anchor.size, Size::from((280, 888)));
        assert!(Scene::build(base, &[tile], (0.0, 0.0, 1.0), 1.0, 2.0, 1.0).is_none());
    }

    #[test]
    fn slots_do_not_stretch_the_veil_and_the_dragged_tile_follows_its_icon() {
        let base = Rectangle::new(Point::from((0, 0)), Size::from((308, 600)));
        let tile = GlassRegion { width: 64, height: 64, radius: 32.0, ..Default::default() };
        let slot = GlassRegion { y: 532, material: GlassMaterial::Slot, ..tile };
        let s = Scene::build(base, &[slot, tile], (1.0, 1.0, 1.0), 1.0, 1.0, 1.0).unwrap();
        assert_eq!(s.anchor.size, Size::from((64, 64)));
        assert_eq!(s.tiles[0].material, GlassMaterial::Slot);

        let d = Scene::dragged(Point::from((500, -20)), tile, 2.0, 1.0).unwrap();
        assert_eq!(d.tiles[0].rect.loc, Point::from((500, -20)));
        assert_eq!((d.tiles[0].alpha, d.veil), (1.0, 0.0));
        let region = d.region(Size::from((3840, 2160)));
        assert_eq!((region.loc, region.size), (Point::from((468, 0)), Size::from((192, 140))));
    }

    #[test]
    fn veil_region_reaches_the_screen_edges_and_clamps() {
        let r = scene(1.0).region(Size::from((1306, 900)));
        assert_eq!((r.loc.x, r.loc.y), (858, 0));
        assert_eq!((r.size.w, r.size.h), (448, 692));
        let small = scene(1.0).region(Size::from((1306, 600)));
        assert_eq!(small.size.h, 600);
    }

    #[test]
    fn shaders_share_the_same_veil_ramps() {
        for src in [VEIL_FRAG_SRC, DIM_FRAG_SRC] {
            assert!(src.starts_with("#version 300 es"));
            assert!(src.contains("float veil_dim(vec2 px)"));
        }
        assert!(TILE_FRAG_SRC.starts_with("#version 300 es"));
        // Smithay añade sus propias variantes tras esta marca.
        assert!(VIBRANT_FRAG_SRC.contains("//_DEFINES_"));
    }
}

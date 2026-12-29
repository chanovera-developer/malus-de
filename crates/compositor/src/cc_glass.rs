//! Cristal del Centro de Control y del Centro de Notificaciones, calcado de macOS Tahoe.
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
//!
//! El **Centro de Notificaciones** comparte el telón (con sus propias rampas, [`NOTIFICATIONS_VEIL`])
//! pero sus tarjetas son de otro material: esmerilado denso (σ = 15 pt, precalculado a un cuarto de
//! resolución) y claro, con la lente apretada contra el borde y texto oscuro encima (error medio
//! sobre otra grabación: telón 1,4/255, tarjetas 2,6/255). Los globos de notificación
//! ([`Scene::banners`]) son esas mismas tarjetas, sueltas.
//!
//! Los **menús y globos** ([`MenuGlass`]) no llevan telón: mezclan dos esmerilados del fondo, uno
//! corto que deja intuir lo que hay detrás y otro largo que reparte su color, y se aclaran mucho
//! (error medio sobre una tercera grabación: 1,8/255). El pico forma parte del cristal.
//!
//! Las **ventanas** ([`WindowGlass`]: barras laterales, Terminal, Quick Look y avisos) son diseño
//! propio: macOS no tiene ya barras translúcidas de las que medir. Parten de los menús, con esmerilados más largos (son superficies
//! grandes y fijas, con texto encima) y sin sombra ni filo, que ya pone la ventana. El tinte es de la
//! app: aquí solo se acota el brillo del fondo para que su texto se lea siempre.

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
use crate::state::{ArrowOutline, ARROW_OUTLINE_POINTS};

/// Una magnitud del telón: `peak` bajo las tarjetas, y rampas `smoothstep` (px lógicos) medidas desde
/// su borde izquierdo (`x`), inferior (`y`) y derecho (`right`, que resta una fracción `right_cut`).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ramp {
    peak: f32,
    x: [f32; 2],
    y: [f32; 2],
    right: [f32; 2],
    right_cut: f32,
    /// Desde el borde de arriba de la pantalla (no desde la lista); `ALWAYS` si no hay rampa.
    top: [f32; 2],
}

/// Rampa superior ya terminada en toda la pantalla.
const ALWAYS: [f32; 2] = [-2.0, -1.0];

/// Aspecto del telón de cada panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VeilLook {
    /// Cuánto se extiende más allá de las tarjetas: izquierda y abajo (px lógicos).
    pad_left: f64,
    pad_bottom: f64,
    /// Radio del desenfoque (σ, en px lógicos).
    sigma: Ramp,
    /// Atenuación (`0`–`1`) y gris hacia el que tiende.
    dim: Ramp,
    dim_tone: f32,
    /// Parte de la atenuación que llega a la barra superior.
    menu_bar: f32,
}

const CONTROL_CENTER_VEIL: VeilLook = VeilLook {
    pad_left: 142.0,
    pad_bottom: 138.0,
    sigma: Ramp {
        peak: 2.96,
        x: [-53.0, 45.7],
        y: [-44.7, 53.0],
        right: [-34.8, 13.5],
        right_cut: 0.61,
        top: ALWAYS,
    },
    dim: Ramp {
        peak: 0.12,
        x: [-140.7, 49.0],
        y: [-46.2, 136.0],
        right: [0.0, 1.0],
        right_cut: 0.0,
        top: ALWAYS,
    },
    dim_tone: 0.0373,
    menu_bar: 1.0,
};

/// Tinte de los globos respecto a las tarjetas de la lista.
const BANNER_TINT: f32 = 1.02;

const NOTIFICATIONS_VEIL: VeilLook = VeilLook {
    pad_left: 80.0,
    pad_bottom: 106.0,
    sigma: Ramp {
        peak: 2.92,
        x: [-42.3, 49.1],
        y: [-27.0, 72.0],
        right: [-38.7, 19.8],
        right_cut: 0.8,
        top: [-10.0, 90.0],
    },
    dim: Ramp {
        peak: 0.24,
        x: [-77.8, 45.4],
        y: [-14.0, 104.0],
        right: [-50.0, 48.0],
        right_cut: 0.55,
        top: [-20.0, 80.0],
    },
    dim_tone: 0.033,
    menu_bar: 1.0,
};

/// Esmerilado de las tarjetas de notificación (σ, px lógicos) y a qué fracción de la resolución se
/// calcula.
const FROST_SIGMA_PT: f32 = 14.74;
const FROST_DOWNSCALE: i32 = 4;
/// σ (px de la textura reducida) a partir del cual el esmerilado corto necesita una pasada previa.
const FROST_PREFILTER_OVER: f32 = 4.0;
/// Alcance de la sombra de las tarjetas de notificación (px lógicos).
const CARD_SHADOW_PT: f32 = 22.0;
/// Parte de la lista que hace falta ver para que el telón esté entero mientras se desliza.
const VEIL_FULL_AT: f64 = 0.75;
/// Margen que se lee alrededor de una tarjeta suelta: lo que alcanzan el esmerilado y el telón. La
/// lente siempre mira hacia dentro.
const BALLOON_READ_PAD_PT: f64 = 16.0;
/// Lo mismo alrededor de los globos de notificación, cuyo esmerilado es más largo.
const BANNER_READ_PAD_PT: f64 = 44.0;
/// Alto de la lista imaginaria de la que un globo suelto sería la primera tarjeta (px lógicos): así
/// el telón no se desvanece debajo.
const LOOSE_LIST_PT: f64 = 420.0;
/// Los dos esmerilados de los menús (σ, px lógicos).
const MENU_FROST_PT: [f32; 2] = [8.0, 24.0];
/// Margen que se lee alrededor de un menú, para que el esmerilado de los bordes no se quede corto.
const MENU_READ_PAD_PT: f64 = 48.0;
/// Alcance de la sombra de un menú (px lógicos): por arriba y a los lados, y además hacia abajo.
const MENU_SHADOW_PT: [f32; 2] = [40.0, 16.0];
/// Menús de distinto tamaño que conservan sus texturas a la vez (menú, submenús, globo).
const MENU_TARGETS: usize = 4;
/// Los dos esmerilados de las ventanas (σ, px lógicos).
const WINDOW_FROST_PT: [f32; 2] = [14.0, 44.0];
/// Lo que se recorta al fondo leído de una ventana (px físicos): justo fuera de su borde la captura
/// puede ser de otro fotograma.
const WINDOW_READ_INSET: i32 = 2;
/// Ventanas de distinto tamaño que conservan sus texturas a la vez.
const WINDOW_TARGETS: usize = 4;
/// Negro que cubre toda la pantalla en «Editar controles».
pub const EDIT_DIM: f32 = 0.115;
/// Margen del trazo exterior del filo (px lógicos).
const RIM_OUTSET_PT: f32 = 1.5;
/// Alcance de la lectura de la barra de Alt+Tab fuera del panel: 2,6 σ de su desenfoque.
const SWITCHER_READ_PAD_PT: f32 = 14.0;

/// Una tarjeta o panel de cristal, en píxeles físicos de la salida.
#[derive(Debug, Clone, Copy)]
pub struct Tile {
    pub rect: Rectangle<i32, Physical>,
    /// Donde se dibuja (x, y, ancho, alto): `rect` con lo que crece al pulsarla y la escala del panel.
    pub frame: [f32; 4],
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

/// Las tarjetas de la galería de «Editar controles», la parte de su lista que se ve y lo que se desvanecen
/// junto a sus bordes de arriba y de abajo; en píxeles lógicos, relativos a la ventana.
pub type GalleryGlass = (Vec<GlassRegion>, [i32; 4], [f32; 2]);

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
    pub look: VeilLook,
    /// Tono oscuro de las tarjetas de notificación.
    pub dark: bool,
    /// Opacidad de las tarjetas de notificación (`1` = macOS; menos, más transparentes).
    pub opacity: f32,
    /// Galería de «Editar controles»: la parte de la lista que se ve. Sus tarjetas van sobre papel
    /// claro, así que además acotan su brillo para que se lea el texto blanco.
    pub gallery: Option<Rectangle<i32, Physical>>,
    /// En cuántos píxeles se desvanecen sus tarjetas junto al borde de arriba y al de abajo.
    pub gallery_fade: [f32; 2],
    /// Cristal que conserva la luz de lo que tiene detrás (`0`–`1`): los widgets atenuados.
    pub clear: f32,
}

fn build_tile(
    base: Point<i32, Physical>,
    r: &GlassRegion,
    alpha: f32,
    scale: f64,
) -> Tile {
    let to_px = |v: i32| (v as f64 * scale).round() as i32;
    let size = Size::from((to_px(r.width), to_px(r.height)));
    let max_r = size.w.min(size.h) as f32 * 0.5;
    let rect = Rectangle::new(base + Point::from((to_px(r.x), to_px(r.y))), size);
    let (gx, gy) = (r.grow[0] * scale as f32, r.grow[1] * scale as f32);
    let [x, y, w, h] = rect_f(rect);
    Tile {
        rect,
        frame: [x - gx, y - gy, w + 2.0 * gx, h + 2.0 * gy],
        radius: (r.radius * scale as f32).min(max_r) + gx.min(gy),
        exponent: r.exponent.unwrap_or(if r.is_capsule { 2.0 } else { 4.2 }),
        alpha: alpha * (1.0 - r.fade.clamp(0.0, 1.0)),
        panel: r.panel,
        hover: r.hover,
        press: r.press,
        fill: r.fill,
        material: r.material,
    }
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
            .map(|r| (r.panel, build_tile(base.loc, r, tiles * visible, scale)))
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
            look: CONTROL_CENTER_VEIL,
            dark: false,
            opacity: 1.0,
            gallery: None,
            gallery_fade: [0.0; 2],
            clear: 0.0,
        })
    }

    /// Agranda las tarjetas `k` veces desde `center`; el telón no se mueve.
    pub fn zoomed(mut self, center: Point<i32, Physical>, k: f64) -> Self {
        let (cx, cy, k) = (center.x as f32, center.y as f32, k as f32);
        for t in &mut self.tiles {
            let [x, y, w, h] = t.frame;
            t.frame = [cx + (x - cx) * k, cy + (y - cy) * k, w * k, h * k];
            t.radius *= k;
        }
        self
    }

    /// Borde inferior del telón sin shaders: el de la capa o, si es más corta porque hay un panel
    /// abierto, el de la rejilla.
    pub fn plain_veil_bottom(
        base: Rectangle<i32, Physical>,
        regions: &[GlassRegion],
        scale: f64,
    ) -> i32 {
        regions
            .iter()
            .filter(|r| r.panel <= 0.0 && r.material == GlassMaterial::Glass)
            .map(|r| base.loc.y + ((r.y + r.height) as f64 * scale).round() as i32)
            .fold(base.loc.y + base.size.h, i32::max)
    }

    /// Rectángulo de la lista del Centro de Notificaciones en px de la salida (vacío sin regiones).
    pub fn notification_list_rect(
        base: Rectangle<i32, Physical>,
        regions: &[GlassRegion],
        scale: f64,
    ) -> Rectangle<i32, Physical> {
        regions
            .first()
            .map(|list| build_tile(base.loc, list, 0.0, scale).rect)
            .unwrap_or(Rectangle::new(base.loc, Size::default()))
    }

    /// Traduce lo que anuncia el Centro de Notificaciones. La primera región no se dibuja: es el
    /// rectángulo que ocupa la lista con su pie, y a él se agarra el telón (así no salta cuando
    /// asoma la ✕ de una tarjeta ni cuando una se descarta).
    pub fn notifications(
        base: Rectangle<i32, Physical>,
        regions: &[GlassRegion],
        scale: f64,
        dark: bool,
    ) -> Option<Self> {
        let (_, cards) = regions.split_first()?;
        let anchor = Self::notification_list_rect(base, regions, scale);
        // Al deslizarse, el telón se desvanece antes de que la lista acabe de salir; si no, lo que
        // asoma a su izquierda se cortaría de golpe al cerrarse la capa.
        let full = (regions[0].width as f64 * scale).max(1.0);
        let shown = ((base.loc.x + base.size.w - anchor.loc.x) as f64 / full).clamp(0.0, 1.0);
        let t = (shown / VEIL_FULL_AT).min(1.0) as f32;
        Some(Self {
            anchor,
            menu_bar_h: (TOP_BAR_HEIGHT as f64 * scale).round() as i32,
            veil: t * t * (3.0 - 2.0 * t),
            tiles: cards
                .iter()
                .filter(|r| r.width >= 4 && r.height >= 4)
                .map(|r| build_tile(base.loc, r, 1.0, scale))
                .collect(),
            scale: scale as f32,
            lens: 1.0,
            zone: None,
            look: NOTIFICATIONS_VEIL,
            dark,
            opacity: 1.0,
            gallery: None,
            gallery_fade: [0.0; 2],
            clear: 0.0,
        })
    }

    /// Globos de notificación a la vista: cada uno con el rectángulo de su capa y sus tarjetas. Se ven
    /// como las primeras de la lista, con el telón a través del cristal pero sin pintarlo alrededor.
    pub fn banners(
        banners: &[(Rectangle<i32, Physical>, &[GlassRegion])],
        screen: Size<i32, Physical>,
        scale: f64,
        dark: bool,
    ) -> Option<Self> {
        let output = Rectangle::from_size(screen);
        let tiles: Vec<Tile> = banners
            .iter()
            .flat_map(|(base, regions)| regions.iter().map(move |r| (base, r)))
            .filter(|(_, r)| r.width >= 4 && r.height >= 4)
            .map(|(base, r)| build_tile(base.loc, r, 1.0, scale))
            .filter(|t| t.alpha > 0.002 && t.rect.overlaps(output))
            .collect();
        let bounds = tiles.iter().map(|t| t.rect).reduce(|a, b| a.merge(b))?;
        let pt = |v: f64| (v * scale).ceil() as i32;
        let pad = pt(BANNER_READ_PAD_PT);
        Some(Self {
            anchor: Rectangle::new(bounds.loc, bounds.size + Size::from((0, pt(LOOSE_LIST_PT)))),
            menu_bar_h: 0,
            veil: 1.0,
            tiles,
            scale: scale as f32,
            lens: 1.0,
            zone: Some(Rectangle::new(
                bounds.loc - Point::from((pad, pad)),
                bounds.size + Size::from((pad * 2, pad * 2)),
            )),
            look: NOTIFICATIONS_VEIL,
            dark,
            opacity: BANNER_TINT,
            gallery: None,
            gallery_fade: [0.0; 2],
            clear: 0.0,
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
            anchor: Rectangle::new(rect.loc, rect.size + Size::from((0, pt(LOOSE_LIST_PT)))),
            menu_bar_h: 0,
            veil: 1.0,
            tiles: vec![Tile {
                rect,
                frame: rect_f(rect),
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
            look: CONTROL_CENTER_VEIL,
            dark: false,
            opacity: 1.0,
            gallery: None,
            gallery_fade: [0.0; 2],
            clear: 0.0,
        }
    }

    /// El mismo cristal, que en la medida `clear` ya no baja la luz de lo que tiene detrás.
    pub fn cleared(mut self, clear: f32) -> Self {
        self.clear = clear.clamp(0.0, 1.0);
        self.look.dim.peak *= 1.0 - self.clear;
        self
    }

    /// Las tarjetas de la galería sobre el cristal de su ventana (`panel`), ya dibujado y capturado.
    pub fn gallery(
        panel: Rectangle<i32, Physical>,
        (regions, clip, fade): &GalleryGlass,
        alpha: f32,
        scale: f64,
        lens: f32,
    ) -> Option<Self> {
        let to_px = |v: i32| (v as f64 * scale).round() as i32;
        let [x, y, w, h] = clip.map(to_px);
        let shown = Rectangle::new(panel.loc + Point::from((x, y)), Size::from((w, h)))
            .intersection(panel)?;
        let mut scene = Self::build(panel, regions, (0.0, 1.0, 1.0), alpha, scale, lens)?;
        scene.tiles.retain(|t| t.alpha > 0.002 && t.rect.overlaps(shown));
        if scene.tiles.is_empty() {
            return None;
        }
        scene.menu_bar_h = 0;
        scene.zone = Some(panel);
        scene.gallery = Some(shown);
        scene.gallery_fade = fade.map(|v| v * scale as f32);
        Some(scene)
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
        let x0 = (self.anchor.loc.x - (self.look.pad_left * s).round() as i32).clamp(0, screen.w);
        let y1 = (self.anchor.loc.y
            + self.anchor.size.h
            + (self.look.pad_bottom * s).round() as i32)
            .clamp(0, screen.h);
        Rectangle::new(
            Point::from((x0, 0)),
            Size::from(((screen.w - x0).max(0), y1)),
        )
    }
}

/// Cristal de un menú, submenú o globo, en píxeles físicos de la salida.
#[derive(Debug, Clone, Copy)]
pub struct MenuGlass {
    /// Cuerpo, sin el pico.
    pub rect: Rectangle<i32, Physical>,
    pub radius: f32,
    /// Contorno del pico, relativo a la esquina superior izquierda del cuerpo. Puede salir de
    /// cualquiera de los cuatro lados (ver [`tip_facing_up`]).
    pub tip: Option<ArrowOutline>,
    pub scale: f32,
    pub dark: bool,
    /// Factor de opacidad de Liquid Glass (`1` = macOS; menos, más transparente).
    pub opacity: f32,
    /// Intensidad de la sombra caída: baja de `1` mientras una carpeta del Dock se abre o se cierra.
    pub shadow: f32,
    /// Opacidad del conjunto, para los que aparecen con un fundido (solo con los shaders).
    pub alpha: f32,
}

/// Gira el contorno de un pico para que apunte hacia arriba, que es como lo entiende el shader.
///
/// Devuelve la matriz (por columnas) que lleva el lado del pico arriba, tomando el centro del cuerpo
/// (`w` × `h`) como origen, y el contorno ya girado, relativo a la esquina superior izquierda del
/// cuerpo girado y con la `x` creciente.
fn tip_facing_up(outline: &ArrowOutline, w: f32, h: f32) -> ([f32; 4], ArrowOutline) {
    let apex = outline[ARROW_OUTLINE_POINTS / 2];
    let m = if apex[1] < 0.0 {
        [1.0, 0.0, 0.0, 1.0]
    } else if apex[1] > h {
        [1.0, 0.0, 0.0, -1.0]
    } else if apex[0] < 0.0 {
        [0.0, 1.0, 1.0, 0.0]
    } else {
        [0.0, -1.0, 1.0, 0.0]
    };
    let turn = |x: f32, y: f32| [m[0] * x + m[2] * y, m[1] * x + m[3] * y];
    let half = turn(w * 0.5, h * 0.5).map(f32::abs);
    let mut up = outline.map(|[x, y]| {
        let [x, y] = turn(x - w * 0.5, y - h * 0.5);
        [x + half[0], y + half[1]]
    });
    if up[0][0] > up[ARROW_OUTLINE_POINTS - 1][0] {
        up.reverse();
    }
    (m, up)
}

impl MenuGlass {
    /// Zona de pantalla que lee el esmerilado.
    pub fn region(&self, screen: Size<i32, Physical>) -> Rectangle<i32, Physical> {
        let pad = (MENU_READ_PAD_PT * self.scale as f64).ceil() as i32;
        Rectangle::new(
            self.rect.loc - Point::from((pad, pad)),
            self.rect.size + Size::from((pad * 2, pad * 2)),
        )
        .intersection(Rectangle::from_size(screen))
        .unwrap_or_default()
    }
}

/// Forma de Canopy en un instante, en px lógicos desde la esquina de su lienzo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanopyShape {
    /// Barra de búsqueda o tarjeta de resultados: `x`, `y`, ancho y alto.
    pub card: [f32; 4],
    pub radius: f32,
    /// Exponente de sus esquinas: `2` como cápsula, `4.2` ya desplegada.
    pub exponent: f32,
    /// Radio de las esquinas con que dobla la lente.
    pub lens_radius: f32,
    /// Centro y radio de cada botón de modo, si asoman.
    pub buttons: Option<[[f32; 3]; 4]>,
    /// Alcance de la fusión de los botones con la barra y entre sí, en radios (`0`: corte limpio).
    pub blend: f32,
}

impl CanopyShape {
    /// Un rectángulo squircle, sin botones.
    pub fn squircle(card: [f32; 4], radius: f32) -> Self {
        Self {
            card,
            radius,
            exponent: 4.2,
            lens_radius: radius,
            buttons: None,
            blend: 0.0,
        }
    }
}

/// Aspecto del cristal de Canopy y de las piezas que comparten su shader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanopyLook {
    /// Canopy: material, lente y filo de los menús.
    Menu,
    /// Captura: lente nítida del Dock, más papel y trazo oscuro.
    Dock,
    /// «Editar controles»: como el del Dock, pero sin lente. Una ventana grande va esmerilada hasta el filo.
    Window,
}

/// Cristal de Canopy, en una salida.
#[derive(Debug, Clone, Copy)]
pub struct CanopyGlass {
    pub shape: CanopyShape,
    /// Esquina del lienzo, en píxeles físicos de la salida.
    pub origin: Point<i32, Physical>,
    pub scale: f32,
    pub dark: bool,
    pub look: CanopyLook,
    /// Factor de opacidad de Liquid Glass (`1` = macOS; menos, más transparente).
    pub opacity: f32,
    pub alpha: f32,
}

impl CanopyGlass {
    /// Rectángulo que ocupan todas las piezas: `x`, `y`, ancho y alto, en píxeles físicos.
    fn bounds(&self) -> [f32; 4] {
        let [x, y, w, h] = self.shape.card;
        let (mut x1, mut y1) = (x + w, y + h);
        for [cx, cy, r] in self.shape.buttons.into_iter().flatten() {
            x1 = x1.max(cx + r);
            y1 = y1.max(cy + r);
        }
        let s = self.scale;
        [self.origin.x as f32 + x * s, self.origin.y as f32 + y * s, (x1 - x) * s, (y1 - y) * s]
    }

    /// Zona de pantalla que lee el esmerilado. El alto va de 128 en 128: así no se recrean las texturas
    /// en cada fotograma mientras la tarjeta crece.
    pub fn region(&self, screen: Size<i32, Physical>) -> Rectangle<i32, Physical> {
        let [x, y, w, h] = self.bounds();
        let pad = MENU_READ_PAD_PT as f32 * self.scale;
        let tall = ((h + pad * 2.0) / 128.0).ceil() as i32 * 128;
        Rectangle::new(
            Point::from(((x - pad).floor() as i32, (y - pad).floor() as i32)),
            Size::from(((w + pad * 2.0).ceil() as i32 + 1, tall)),
        )
        .intersection(Rectangle::from_size(screen))
        .unwrap_or_default()
    }
}

/// Pieza de cristal de un componente que dibuja el propio compositor.
#[derive(Debug, Clone, Copy)]
pub enum Glass {
    /// Barra o tarjeta con lente en el borde.
    Canopy(CanopyGlass),
    /// Menú o globo, con pico o sin él.
    Menu(MenuGlass),
}

/// Hacia dónde se acota el fondo de una ventana de cristal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowTone {
    /// Modo claro: levanta las sombras, para el texto oscuro.
    Light,
    /// Modo oscuro: baja las luces, para el texto claro.
    Dark,
    /// Terminal: su paleta no depende del modo del sistema, así que se acota por los dos lados.
    Neutral,
}

impl WindowTone {
    /// Papel que se mezcla con el fondo: color y proporción.
    pub fn paper(self) -> [f32; 4] {
        match self {
            Self::Light => [1.0, 1.0, 1.0, 0.44],
            Self::Dark => [0.05, 0.05, 0.06, 0.44],
            Self::Neutral => [0.42, 0.42, 0.44, 0.44],
        }
    }
}

/// Cristal de una ventana, entera o solo su barra lateral, en píxeles físicos.
#[derive(Debug, Clone, Copy)]
pub struct WindowGlass {
    /// Lo que hay detrás, en la pantalla capturada.
    pub src: Rectangle<i32, Physical>,
    /// Dónde se dibuja: lo mismo, salvo al capturar la ventana en una textura aparte.
    pub dst: Rectangle<i32, Physical>,
    pub radius: f32,
    pub scale: f32,
    pub tone: WindowTone,
    pub alpha: f32,
}

impl WindowGlass {
    /// Zona de pantalla que lee el esmerilado: nunca sale de la ventana, porque fuera están su propia
    /// sombra y lo que no se ha capturado.
    pub fn region(&self, screen: Size<i32, Physical>) -> Rectangle<i32, Physical> {
        window_region(self.src, screen)
    }
}

/// Los dos esmerilados del fondo de una ventana, para componer su cristal en otro shader. Valen hasta el
/// siguiente cristal de ventana.
#[derive(Debug, Clone, Copy)]
pub struct WindowFrost {
    pub near: ffi::types::GLuint,
    pub wide: ffi::types::GLuint,
    /// Zona de pantalla que cubren.
    pub region: Rectangle<i32, Physical>,
    pub top_down: bool,
}

/// Zona de pantalla que lee el cristal de una ventana en `src`.
fn window_region(src: Rectangle<i32, Physical>, screen: Size<i32, Physical>) -> Rectangle<i32, Physical> {
    let i = WINDOW_READ_INSET;
    Rectangle::new(
        src.loc + Point::from((i, i)),
        Size::from(((src.size.w - i * 2).max(0), (src.size.h - i * 2).max(0))),
    )
    .intersection(Rectangle::from_size(screen))
    .unwrap_or_default()
}

/// Curva continua de las esquinas de Apple: puntos desde el vértice, en radios. Va del borde horizontal
/// al vertical, ambos a [`APPLE_CORNER_REACH`] del vértice.
pub const APPLE_CORNER: [[[f64; 2]; 4]; 3] = [
    [[1.52866483, 0.0], [1.08849323, 0.0], [0.86840689, 0.0], [0.66993427, 0.065496]],
    [[0.63149399, 0.074911], [0.37282392, 0.16905899], [0.16906013, 0.37282401], [0.074911, 0.63149399]],
    [[0.074911, 0.63149399], [0.0, 0.86840701], [0.0, 1.08849299], [0.0, 1.52866483]],
];
/// Donde la esquina deja de ser recta, en radios.
pub const APPLE_CORNER_REACH: f64 = APPLE_CORNER[0][0][0];
/// Puntos con que la recorre el shader (`CURVE`).
const APPLE_CORNER_POINTS: usize = 36;

fn apple_corner_points() -> [[f32; 2]; APPLE_CORNER_POINTS] {
    let mut out = [[0.0; 2]; APPLE_CORNER_POINTS];
    for (i, p) in out.iter_mut().enumerate() {
        // Entre los puntos 10 y 11 va la recta que une las dos primeras curvas; la última empieza donde
        // acaba la segunda.
        let (curve, step, steps) = match i {
            0..=10 => (0, i, 10),
            11..=25 => (1, i - 11, 14),
            _ => (2, i - 25, 10),
        };
        let t = step as f64 / steps as f64;
        let u = 1.0 - t;
        let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
        for (axis, v) in p.iter_mut().enumerate() {
            *v = (0..4).map(|k| w[k] * APPLE_CORNER[curve][k][axis]).sum::<f64>() as f32;
        }
    }
    out
}

/// Barra de iconos de Alt+Tab. Rectángulos en píxeles físicos.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwitcherGlass {
    pub panel: Rectangle<i32, Physical>,
    pub radius: f32,
    /// Hueco del icono elegido.
    pub selected: Option<Rectangle<i32, Physical>>,
    pub select_radius: f32,
    pub scale: f32,
    pub dark: bool,
    /// Preferencia de opacidad; 1 es el cristal de macOS.
    pub opacity: f32,
    pub alpha: f32,
}

impl SwitcherGlass {
    /// Lo que lee de la pantalla: el panel y lo que alcanza el desenfoque desde su borde.
    pub fn region(&self, screen: Size<i32, Physical>) -> Rectangle<i32, Physical> {
        let pad = (SWITCHER_READ_PAD_PT * self.scale).ceil() as i32;
        let grown = Rectangle::new(
            (self.panel.loc.x - pad, self.panel.loc.y - pad).into(),
            (self.panel.size.w + pad * 2, self.panel.size.h + pad * 2).into(),
        );
        grown.intersection(Rectangle::from_size(screen)).unwrap_or_default()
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
// Rampas en pt: (inicio y fin en x, inicio y fin en y) y (inicio y fin a la derecha, cuánto resta
// ahí, máximo).
uniform vec4 u_sigma_xy;
uniform vec4 u_sigma_rp;
uniform vec4 u_dim_xy;
uniform vec4 u_dim_rp;
// Inicio y fin desde el borde de arriba de la pantalla: (desenfoque, atenuación).
uniform vec4 u_top;

float veil_ramp(vec2 px, vec4 xy, vec4 rp, vec2 top) {
    float x = (px.x - u_anchor.x) / u_scale;
    float y = (px.y - u_anchor.z) / u_scale;
    float r = (px.x - u_anchor.y) / u_scale;
    return rp.w * u_veil * smoothstep(xy.x, xy.y, x)
        * (1.0 - smoothstep(xy.z, xy.w, y))
        * (1.0 - rp.z * smoothstep(rp.x, rp.y, r))
        * smoothstep(top.x, top.y, px.y / u_scale);
}

float veil_sigma_px(vec2 px) {
    return veil_ramp(px, u_sigma_xy, u_sigma_rp, u_top.xy) * u_scale;
}

float veil_dim(vec2 px) {
    return veil_ramp(px, u_dim_xy, u_dim_rp, u_top.zw);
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
uniform float u_dim_tone;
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
        acc = acc * (1.0 - dim) + vec3(u_dim_tone * dim);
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

/// Esmerilado de las tarjetas de notificación. Con `u_sigma` = 0 reduce (media de 4 × 4 px de la
/// entrada); si no, una de las dos pasadas gaussianas. `u_step` = un píxel de la entrada, en uv.
const FROST_FRAG_SRC: &str = r#"#version 300 es
precision highp float;

in vec2 v_px;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform vec4 u_region;
uniform float u_top_down;
uniform vec2 u_step;
uniform float u_sigma;

void main() {
    vec2 t = (v_px - u_region.xy) / u_region.zw;
    if (u_top_down < 0.5) {
        t.y = 1.0 - t.y;
    }
    vec3 acc = vec3(0.0);
    if (u_sigma <= 0.0) {
        for (int i = 0; i < 4; i++) {
            vec2 o = vec2((i & 1) == 0 ? -1.0 : 1.0, i < 2 ? -1.0 : 1.0);
            acc += texture(u_texture, t + o * u_step).rgb;
        }
        frag_color = vec4(acc * 0.25, 1.0);
        return;
    }
    acc = texture(u_texture, t).rgb;
    float wsum = 1.0;
    for (int i = 1; i <= 8; i++) {
        float k = float(i) * 0.35;
        float w = exp(-0.5 * k * k);
        vec2 o = u_step * k * u_sigma;
        acc += w * (texture(u_texture, t + o).rgb + texture(u_texture, t - o).rgb);
        wsum += 2.0 * w;
    }
    frag_color = vec4(acc / wsum, 1.0);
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
uniform float u_panel;
uniform float u_hover;
uniform float u_press;
uniform float u_fill;
uniform float u_lens;
uniform float u_material;
uniform float u_dark;
uniform float u_opacity;
// Zona visible (x0, y0, x1, y1) y si hay que acotar el brillo para el texto blanco (galería).
uniform vec4 u_clip;
uniform float u_tame;
uniform float u_clear;
// Opacidad pedida, y en cuántos píxeles se desvanece la galería por arriba y por abajo.
uniform float u_opaque;
uniform vec2 u_fade;
float u_alpha;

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
    if (any(lessThan(v_px, u_clip.xy)) || any(greaterThan(v_px, u_clip.zw))) {
        discard;
    }
    // Las mismas rampas que lo que va dibujado encima (`FrostedHeaderOverlay`).
    float top = clamp((v_px.y - u_clip.y) / max(u_fade.x, 1e-3), 0.0, 1.0);
    float low = clamp((u_clip.w - v_px.y) / max(u_fade.y, 1e-3), 0.0, 1.0);
    u_alpha = u_opaque * top * (low < 0.5 ? low * 0.5 : low * 1.5 - 0.5);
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
    if (u_material > 2.5) {
        // Tarjeta de notificación. `u_texture` es aquí el telón ya esmerilado.
        float d_pt = -dist / u_scale;
        float half_px = 0.5 / u_scale;
        // Sombra ambiental y trazo oscuro de medio punto por fuera.
        float outside = clamp(min(-d_pt + half_px, 0.5) - max(-d_pt - half_px, 0.0), 0.0, 1.0) / (2.0 * half_px);
        float shade = (0.06 * exp(-d_pt * d_pt / 128.0) + 0.17 * outside) * (1.0 - cover);
        if (cover <= 0.0) {
            float a = shade * u_alpha;
            if (a <= 0.002) {
                discard;
            }
            frag_color = vec4(0.0, 0.0, 0.0, a);
            return;
        }
        float cap_r = min(24.0 * u_scale, min_half);
        vec2 cap = max(abs(p) - half_size + vec2(cap_r), vec2(0.0));
        float cap_len = length(cap);
        vec2 lens_n = (cap_len > 1e-3) ? sp * cap / cap_len : n;
        float d_in = max(d_pt, 0.0);
        vec3 col = backdrop(v_px - lens_n * 26.2 * exp(-d_in / 4.5) * u_scale * u_lens);
        float luma = dot(col, vec3(0.2126, 0.7152, 0.0722));
        vec3 light = 1.136 * col - vec3(0.487 * luma) + vec3(0.487);
        vec3 night = 0.80 * col - vec3(0.42 * luma) + vec3(0.085);
        vec3 glass = mix(light, night, u_dark);
        // Preferencia de opacidad, como en los menús: por debajo de 1 asoma el fondo; por encima, el
        // tono liso del papel.
        col = mix(col, glass, clamp(u_opacity, 0.0, 1.0));
        col = mix(col, mix(vec3(0.98), vec3(0.14), u_dark), clamp(u_opacity - 1.0, 0.0, 0.9) * 0.8);
        // Filo: medio punto en todo el contorno y otro medio, más tenue, arriba y abajo.
        float e0 = clamp(min(d_pt + half_px, 0.5) - max(d_pt - half_px, 0.0), 0.0, 1.0);
        float e1 = clamp(min(d_pt + half_px, 1.0) - max(d_pt - half_px, 0.5), 0.0, 1.0);
        col += vec3((0.09 * e0 + 0.055 * abs(n.y) * e1) / (2.0 * half_px));
        col += vec3(0.05 * u_hover);
        col *= 1.0 - 0.12 * u_press;
        float a = cover * u_alpha;
        frag_color = vec4(clamp(col, 0.0, 1.0) * a, a + shade * u_alpha * (1.0 - a));
        return;
    }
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
    // Conserva la luz del fondo; solo modera lo muy claro, para que se lea el texto blanco.
    vec3 clear = vec3(0.06 + 0.92 * (min(luma, 0.5) + 0.45 * max(luma - 0.5, 0.0))) + 1.2 * (col - vec3(luma));
    col = mix(0.69, 0.63, u_panel) * mix(vec3(luma), col, mix(1.79, 1.70, u_panel))
        + vec3(mix(0.1055, 0.1008, u_panel));
    float bright = dot(col, vec3(0.2126, 0.7152, 0.0722));
    vec3 calm = vec3(min(bright, 0.16 + 0.5 * bright)) + (col - vec3(bright)) * 1.25;
    col = mix(col, calm, u_tame * smoothstep(0.32, 0.45, bright));
    col = mix(col, clear, u_clear);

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

/// Distancia a un squircle y realce de color, comunes a los menús y a las ventanas.
macro_rules! squircle_glsl {
    () => {
        r#"
const float EXPONENT = 4.2;
const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);

// Distancia (negativa dentro) y normal del cuerpo, un squircle.
vec3 body(vec2 p, vec2 half_size, float r) {
    vec2 sp = vec2(p.x < 0.0 ? -1.0 : 1.0, p.y < 0.0 ? -1.0 : 1.0);
    vec2 q = abs(p) - half_size + vec2(r);
    vec2 c = max(q, vec2(0.0));
    if (c.x > 0.0 && c.y > 0.0) {
        float l = pow(pow(c.x, EXPONENT) + pow(c.y, EXPONENT), 1.0 / EXPONENT);
        vec2 g = pow(c / l, vec2(EXPONENT - 1.0));
        float gl = max(length(g), 1e-4);
        return vec3((l - r) / gl, sp * g / gl);
    }
    return vec3(max(q.x, q.y) - r, (q.x > q.y) ? vec2(sp.x, 0.0) : vec2(0.0, sp.y));
}
"#
    };
}

pub(crate) use squircle_glsl;

/// Filo de luz del cristal: el de los menús, Canopy y la Terminal.
macro_rules! glass_rim_glsl {
    () => {
        r#"
// Parte del tramo [a, b] de profundidad (pt) que cae dentro de este píxel.
float band(float d, float half_px, float a, float b) {
    return max(min(d + half_px, b) - max(d - half_px, a), 0.0) / (2.0 * half_px);
}

// Filo: tres medios puntos de luz, más viva arriba que abajo y casi nula a los lados.
float menu_rim(vec2 n, float d_pt, float half_px) {
    vec3 edge = mix(vec3(0.018, 0.008, 0.0), (n.y < 0.0) ? vec3(0.137, 0.071, 0.020) : vec3(0.098, 0.043, 0.010), n.y * n.y);
    return dot(edge, vec3(band(d_pt, half_px, 0.0, 0.5), band(d_pt, half_px, 0.5, 1.0), band(d_pt, half_px, 1.0, 1.5)));
}
"#
    };
}
pub(crate) use glass_rim_glsl;

/// Material de los menús, que comparte Canopy: color del cristal y sombra.
macro_rules! menu_look_glsl {
    () => {
        r#"
// Integral de la gaussiana, aproximada por una logística.
float phi(float x) {
    return 1.0 / (1.0 + exp(-1.702 * x));
}

// Los dos esmerilados del fondo en un punto: el corto, y su mezcla con el largo.
void menu_frosted(vec2 px, out vec3 near, out vec3 c) {
    vec2 t = (px - u_region.xy) / u_region.zw;
    if (u_top_down < 0.5) {
        t.y = 1.0 - t.y;
    }
    near = texture(u_texture, t).rgb;
    c = mix(texture(u_wide, t).rgb, near, 0.484);
}

// Color del cristal sobre ese fondo.
vec3 menu_color(vec3 near, vec3 c) {
    float luma = dot(c, LUMA);
    vec3 light = 1.104 * c - vec3(0.507 * luma) + vec3(0.495);
    vec3 night = 0.80 * c - vec3(0.42 * luma) + vec3(0.085);
    vec3 col = mix(light, night, u_dark);
    // Preferencia de opacidad: por debajo de 1 asoma el fondo; por encima, el tono liso del papel.
    col = mix(near, col, clamp(u_opacity, 0.0, 1.0));
    return mix(col, mix(vec3(0.98), vec3(0.14), u_dark), clamp(u_opacity - 1.0, 0.0, 0.9) * 0.8);
}

// Sombra caída: se apaga antes del borde del rectángulo dibujado (`sd`: distancia al cuerpo desplazado).
float menu_shade(float sd, float shadow) {
    return 0.20 * shadow * phi(-sd / 19.0) * (1.0 - smoothstep(26.0, 40.0, sd));
}
"#
    };
}

/// Menús y globos. `u_texture` es el esmerilado corto y `u_wide` el largo; `u_tip`, el contorno del
/// pico (px, relativo a la esquina del cuerpo), que solo cuenta si `u_has_tip` es 1.
const MENU_FRAG_SRC: &str = concat!(
    r#"#version 300 es
precision highp float;

in vec2 v_px;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform sampler2D u_wide;
uniform vec4 u_region;
uniform float u_top_down;
uniform vec4 u_tile;
uniform float u_radius;
uniform float u_scale;
uniform float u_dark;
uniform float u_opacity;
uniform float u_shadow;
uniform float u_alpha;
uniform float u_has_tip;
uniform mat2 u_tip_up;
uniform vec2 u_tip[19];

"#,
    squircle_glsl!(),
    r#"
// Cuerpo y pico, este hacia arriba, como una sola silueta: bajo la base del pico el lado de arriba no
// cuenta como borde.
vec3 bubble_up(vec2 p, vec2 half_size, float r) {
    vec3 b = body(p, half_size, r);
    vec2 t = p + half_size;
    float reach = 40.0 * u_scale;
    if (t.y > reach || t.x < u_tip[0].x - reach || t.x > u_tip[18].x + reach) {
        return b;
    }
    float best = 1e9;
    vec2 near = vec2(0.0);
    bool in_tip = false;
    for (int i = 0; i < 18; i++) {
        vec2 a = u_tip[i];
        vec2 e = u_tip[i + 1] - a;
        vec2 w = t - a;
        vec2 v = w - e * clamp(dot(w, e) / max(dot(e, e), 1e-6), 0.0, 1.0);
        float d = dot(v, v);
        if (d < best) {
            best = d;
            near = v;
        }
        // El pico es una función de x: basta con saber si el punto queda bajo su perfil.
        if (t.x >= a.x && t.x < a.x + e.x && t.y <= 0.0 && t.y > a.y + e.y * (t.x - a.x) / e.x) {
            in_tip = true;
        }
    }
    float d_tip = sqrt(best);
    vec2 n_tip = near / max(d_tip, 1e-4);
    if (in_tip) {
        return vec3(-d_tip, -n_tip);
    }
    if (b.x > 0.0) {
        return (d_tip < b.x) ? vec3(d_tip, n_tip) : b;
    }
    if (t.x > u_tip[0].x && t.x < u_tip[18].x) {
        vec2 s = vec2(abs(p.x) - half_size.x, p.y - half_size.y);
        b = (s.x > s.y) ? vec3(s.x, sign(p.x), 0.0) : vec3(s.y, 0.0, 1.0);
    }
    return (-d_tip > b.x) ? vec3(-d_tip, (d_tip > 0.5) ? -n_tip : vec2(0.0, -1.0)) : b;
}

// Lo mismo con el pico en su lado: se gira para que apunte arriba y se deshace el giro en la normal.
vec3 bubble(vec2 p, vec2 half_size, float r) {
    if (u_has_tip < 0.5) {
        return body(p, half_size, r);
    }
    vec3 s = bubble_up(u_tip_up * p, abs(u_tip_up * half_size), r);
    return vec3(s.x, s.yz * u_tip_up);
}
"#,
    glass_rim_glsl!(),
    menu_look_glsl!(),
    r#"
void main() {
    vec2 half_size = u_tile.zw * 0.5;
    vec2 p = v_px - (u_tile.xy + half_size);
    float min_half = min(half_size.x, half_size.y);
    float r = clamp(u_radius, 1.0, min_half);
    vec3 s = bubble(p, half_size, r);
    vec2 n = s.yz;
    float cover = clamp(0.5 - s.x, 0.0, 1.0);
    float d_pt = -s.x / u_scale;
    float half_px = 0.5 / u_scale;

    float sd = body(p - vec2(0.0, 14.0 * u_scale), half_size, r).x / u_scale;
    float shade = menu_shade(sd, u_shadow);
    if (cover <= 0.0) {
        if (shade <= 0.002) {
            discard;
        }
        frag_color = vec4(0.0, 0.0, 0.0, shade * u_alpha);
        return;
    }

    // Lente: dobla el fondo hacia dentro solo junto al borde, siguiendo una cápsula.
    float cap_r = min(24.0 * u_scale, min_half);
    vec2 cap = max(abs(p) - half_size + vec2(cap_r), vec2(0.0));
    float cap_len = length(cap);
    vec2 lens_n = (cap_len > 1e-3) ? sign(p) * cap / cap_len : n;
    vec2 px = v_px - lens_n * 26.2 * exp(-max(d_pt, 0.0) / 4.5) * u_scale;
    vec3 near, c;
    menu_frosted(px, near, c);
    vec3 col = menu_color(near, c) + vec3(menu_rim(n, d_pt, half_px));

    frag_color = vec4(clamp(col, 0.0, 1.0) * cover, cover + shade * (1.0 - cover)) * u_alpha;
}
"#
);

/// Canopy: la barra (o la tarjeta de resultados) y sus cuatro botones como un solo cristal, el de los
/// menús: en las grabaciones de Spotlight, su material y su lente aciertan el color con menos de un 1 %
/// de error. La captura y «Editar controles» (`u_menu` a 0) llevan algo más de papel. La captura, además,
/// la lente del Dock (`u_lens`, `REFRACT_FRAG_SRC`), que deja ver el fondo doblado y casi nítido. `u_sharp`
/// es la pantalla capturada entera.
const CANOPY_FRAG_SRC: &str = concat!(
    r#"#version 300 es
precision highp float;

in vec2 v_px;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform sampler2D u_wide;
uniform sampler2D u_sharp;
uniform vec2 u_screen;
uniform vec4 u_region;
uniform float u_top_down;
uniform float u_scale;
uniform float u_dark;
uniform float u_opacity;
uniform float u_alpha;
// Centro y medio tamaño de la barra; radio y exponente de sus esquinas, y radio con que dobla la lente.
uniform vec4 u_card;
uniform vec3 u_corner;
// Centro y radio de cada botón, y alcance de su fusión, en radios.
uniform vec3 u_button[4];
uniform float u_blend;
uniform float u_buttons;
uniform float u_menu;
uniform float u_lens;

// Ancho de la lente del borde (px lógicos) y papel que se añade al material de los menús.
const float LENS_PT = 12.5;
const float PAPER = 0.25;
const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);
"#,
    glass_rim_glsl!(),
    menu_look_glsl!(),
    r#"
// Unión de dos piezas, fundida en un tramo `k`.
float join(float a, float b, float k) {
    float h = max(k - abs(a - b), 0.0) / max(k, 1e-3);
    return min(a, b) - h * h * k * 0.25;
}

// Distancia al contorno, negativa dentro.
float shape(vec2 px, float r, float e) {
    vec2 q = abs(px - u_card.xy) - u_card.zw + vec2(r);
    float d = max(q.x, q.y) - r;
    if (q.x > 0.0 && q.y > 0.0) {
        float l = pow(pow(q.x, e) + pow(q.y, e), 1.0 / e);
        d = (l - r) / max(length(pow(q / l, vec2(e - 1.0))), 1e-4);
    }
    if (u_buttons < 0.5) {
        return d;
    }
    float all = d;
    for (int i = 0; i < 4; i++) {
        vec3 b = u_button[i];
        all = join(all, length(px - b.xy) - b.z, u_blend * b.z);
    }
    // La fusión no abomba la barra: no sale de su franja.
    return min(d, max(all, abs(px.y - u_card.y) - u_card.w));
}

// Fondo casi nítido, para la lente.
vec3 sharp(vec2 px, float sigma) {
    vec3 acc = vec3(0.0);
    for (int i = 0; i < 32; i++) {
        float f = float(i) + 0.5;
        float a = f * 2.39996323;
        vec2 t = (px + vec2(cos(a), sin(a)) * min(sqrt(-2.0 * log(1.0 - f / 32.0)), 2.6) * sigma) / u_screen;
        acc += texture(u_sharp, vec2(t.x, (u_top_down < 0.5) ? 1.0 - t.y : t.y)).rgb;
    }
    return acc / 32.0;
}

vec2 normal(vec2 px, float r, float e) {
    vec2 h = vec2(0.75, 0.0);
    vec2 g = vec2(
        shape(px + h.xy, r, e) - shape(px - h.xy, r, e),
        shape(px + h.yx, r, e) - shape(px - h.yx, r, e)
    );
    return g / max(length(g), 1e-4);
}

void main() {
    float d = shape(v_px, u_corner.x, u_corner.y);
    float d_pt = -d / u_scale;
    float half_px = 0.5 / u_scale;
    float cover = clamp(0.5 - d, 0.0, 1.0);
    // Más adentro ni la lente ni el filo se notan.
    bool rim = abs(d_pt) < 30.0;
    vec2 n = rim ? normal(v_px, u_corner.x, u_corner.y) : vec2(0.0);
    float shade = 0.0;
    if (cover < 1.0) {
        float sd = shape(v_px - vec2(0.0, 14.0 * u_scale), u_corner.x, u_corner.y) / u_scale;
        // Trazo oscuro de medio punto, marcado a los lados y tenue arriba y abajo. Ni los menús ni Canopy
        // lo llevan.
        float line = band(-d_pt, half_px, 0.0, 0.5) * mix(0.22, 0.62, n.x * n.x) * (1.0 - u_menu);
        shade = 1.0 - (1.0 - menu_shade(sd, 1.0)) * (1.0 - line);
    }
    if (cover <= 0.0) {
        if (shade <= 0.002) {
            discard;
        }
        frag_color = vec4(0.0, 0.0, 0.0, shade * u_alpha);
        return;
    }
    vec3 near, c;
    if (u_menu > 0.5) {
        vec2 px = v_px;
        if (rim) {
            px -= normal(v_px, u_corner.z, 2.0) * 26.2 * exp(-max(d_pt, 0.0) / 4.5) * u_scale;
        }
        menu_frosted(px, near, c);
        vec3 col = menu_color(near, c) + vec3(menu_rim(n, d_pt, half_px));
        frag_color = vec4(clamp(col, 0.0, 1.0) * cover, cover + shade * (1.0 - cover)) * u_alpha;
        return;
    }
    menu_frosted(v_px, near, c);
    float bend = clamp(1.0 - max(d_pt, 0.0) / LENS_PT, 0.0, 1.0) * u_lens;
    if (bend > 0.0) {
        vec2 px = v_px - normal(v_px, u_corner.z, 2.0) * 1.44 * LENS_PT * bend * bend * u_scale;
        vec3 seen = sharp(px, 1.8 * u_scale);
        float w = smoothstep(0.0, 0.8, bend);
        near = mix(near, seen, w);
        c = mix(c, seen, w);
    }
    vec3 col = menu_color(near, c);
    col = mix(col, mix(vec3(0.98), vec3(0.14), u_dark), PAPER * (1.0 - 0.7 * bend) * clamp(u_opacity, 0.0, 1.0));
    col += vec3(menu_rim(n, d_pt, half_px));
    frag_color = vec4(clamp(col, 0.0, 1.0) * cover, cover + shade * (1.0 - cover)) * u_alpha;
}
"#
);

/// Barras laterales y Terminal. `u_texture` es el esmerilado corto y `u_wide` el largo; `u_shift` lleva
/// de donde se dibuja a donde se leyó el fondo.
const WINDOW_FRAG_SRC: &str = concat!(
    r#"#version 300 es
precision highp float;

in vec2 v_px;
out vec4 frag_color;

uniform sampler2D u_texture;
uniform sampler2D u_wide;
uniform vec4 u_region;
uniform float u_top_down;
uniform vec4 u_tile;
uniform vec2 u_shift;
uniform float u_radius;
uniform float u_scale;
uniform vec4 u_paper;
uniform float u_alpha;
"#,
    squircle_glsl!(),
    r#"
void main() {
    vec2 half_size = u_tile.zw * 0.5;
    vec2 p = v_px - (u_tile.xy + half_size);
    float r = clamp(u_radius, 0.0, min(half_size.x, half_size.y));
    vec3 s = body(p, half_size, r);
    float cover = clamp(0.5 - s.x, 0.0, 1.0) * u_alpha;
    if (cover <= 0.0) {
        discard;
    }

    // Lente: junto al borde el fondo se dobla hacia dentro.
    float d_pt = max(-s.x / u_scale, 0.0);
    vec2 px = v_px + u_shift - s.yz * 22.0 * exp(-d_pt / 7.0) * u_scale;
    vec2 t = (px - u_region.xy) / u_region.zw;
    if (u_top_down < 0.5) {
        t.y = 1.0 - t.y;
    }
    vec3 c = mix(texture(u_wide, t).rgb, texture(u_texture, t).rgb, 0.36);
    // El papel apaga el color: se realza antes para que al final quede como el del fondo.
    float luma = dot(c, LUMA);
    c = clamp(vec3(luma) + (c - vec3(luma)) * 1.7, 0.0, 1.0);
    vec3 col = mix(c, u_paper.rgb, u_paper.a);
    // Ruido de menos de un nivel: en una superficie tan grande el degradado se vería a bandas.
    float noise = fract(52.9829189 * fract(dot(floor(v_px), vec2(0.06711056, 0.00583715))));
    col += vec3((noise - 0.5) * 1.5 / 255.0);
    frag_color = vec4(clamp(col, 0.0, 1.0) * cover, cover);
}
"#
);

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

/// Barra de iconos de Alt+Tab, medida sobre dos grabaciones de macOS Tahoe a 3360×2100. Todo en puntos.
const SWITCHER_FRAG_SRC: &str = r#"#version 300 es
precision highp float;

in vec2 v_px;
out vec4 frag_color;

const int CURVE = 36;

uniform sampler2D u_texture;
uniform vec4 u_region;
uniform vec2 u_screen;
uniform float u_top_down;
uniform float u_scale;
uniform float u_alpha;
uniform float u_dark;
uniform float u_opacity;
// Panel y hueco del icono elegido: x, y, ancho y alto en píxeles de pantalla.
uniform vec4 u_panel;
uniform vec4 u_select;
uniform float u_panel_radius;
uniform float u_select_radius;
// Esquina continua de Apple, medida desde el vértice en radios.
uniform vec2 u_curve[CURVE];

const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);

// Distancia al contorno (negativa dentro) y normal hacia fuera.
vec3 outline(vec2 px, vec4 box, float r) {
    vec2 half_size = box.zw * 0.5;
    vec2 p = px - box.xy - half_size;
    vec2 sp = vec2(p.x < 0.0 ? -1.0 : 1.0, p.y < 0.0 ? -1.0 : 1.0);
    vec2 v = half_size - abs(p);
    vec2 c = v / r;
    if (max(c.x, c.y) >= u_curve[0].x) {
        return (v.x < v.y) ? vec3(-v.x, sp.x, 0.0) : vec3(-v.y, 0.0, sp.y);
    }
    float best = 1e9;
    vec2 n = vec2(0.0);
    float side = 1.0;
    for (int i = 0; i + 1 < CURVE; i++) {
        vec2 e = u_curve[i + 1] - u_curve[i];
        vec2 w = c - u_curve[i];
        w -= e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);
        float d = dot(w, w);
        if (d < best) {
            best = d;
            n = vec2(-e.y, e.x);
            side = dot(n, w);
        }
    }
    float d = sqrt(best) * r;
    return vec3(side > 0.0 ? d : -d, sp * abs(n) / max(length(n), 1e-6));
}

vec3 backdrop(vec2 px) {
    px = clamp(px, u_region.xy + 0.5, u_region.xy + u_region.zw - 0.5);
    vec2 t = px / u_screen;
    return texture(u_texture, vec2(t.x, (u_top_down < 0.5) ? 1.0 - t.y : t.y)).rgb;
}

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

// Luz del filo y trazo oscuro exterior según la normal: a los lados, 22,5°, 45°, 67,5° y arriba o abajo.
vec2 lighting(vec2 n) {
    vec2 k[5] = vec2[5](vec2(0.06, 0.54), vec2(0.18, 0.245), vec2(0.365, 0.26), vec2(0.25, 0.12), vec2(1.0, 0.03));
    float a = atan(abs(n.y), abs(n.x)) / 1.5707963 * 4.0;
    int i = min(int(a), 3);
    return mix(k[i], k[i + 1], a - float(i));
}

// Parte del píxel, de medio ancho `h`, que cae entre las profundidades `from` y `to`.
float band(float d, float h, float from, float to) {
    return clamp(min(d + h, to) - max(d - h, from), 0.0, 1.0) / (2.0 * h);
}

void main() {
    vec3 shape = outline(v_px, u_panel, u_panel_radius);
    vec2 n = shape.yz;
    float cover = clamp(0.5 - shape.x, 0.0, 1.0);
    float d_pt = -shape.x / u_scale;
    float half_px = 0.5 / u_scale;
    vec2 light = lighting(n);
    float dark = light.y * band(-d_pt, half_px, 0.0, 0.5) * (1.0 - cover);
    if (cover <= 0.0) {
        if (dark <= 0.002) {
            discard;
        }
        frag_color = vec4(0.0, 0.0, 0.0, dark * u_alpha);
        return;
    }

    // Lente hacia dentro, según la normal de una cápsula de la altura del panel.
    float d_in = max(d_pt, 0.0);
    vec2 p = v_px - u_panel.xy - u_panel.zw * 0.5;
    vec2 cap = max(abs(p) - u_panel.zw * 0.5 + vec2(u_panel.w * 0.5), vec2(0.0));
    float cap_len = length(cap);
    vec2 lens_n = (cap_len > 1e-3) ? sign(p) * cap / cap_len : n;
    float bend = 24.36 * pow(clamp(1.0 - d_in / 33.5, 0.0, 1.0), 8.4);
    vec3 seen = frosted(v_px - lens_n * bend * u_scale, mix(2.25, 4.95, smoothstep(0.0, 143.0, d_in)) * u_scale);

    float luma = dot(seen, LUMA);
    vec3 day = 0.769 * mix(vec3(luma), seen, 1.664) + 0.1264;
    vec3 night = 0.52 * mix(vec3(luma), seen, 1.664) + 0.035;
    vec3 col = clamp(mix(day, night, u_dark), 0.0, 1.0);
    // Preferencia de opacidad, como en los menús: por debajo de 1 asoma el fondo; por encima, el papel.
    col = mix(seen, col, clamp(u_opacity, 0.0, 1.0));
    col = mix(col, mix(vec3(0.98), vec3(0.14), u_dark), clamp(u_opacity - 1.0, 0.0, 0.9) * 0.8);

    vec3 tinted = max(col - 0.58 * dot(col, LUMA), vec3(0.0));
    float rim = 0.25 * band(d_pt, half_px, 0.0, 0.5) + 0.1215 * band(d_pt, half_px, 0.5, 1.0);
    vec3 edge = (vec3(rim) + 0.35 * band(d_pt, half_px, 0.0, 1.0) * tinted) * light.x;
    vec3 glow = (0.052 + 0.077 * tinted) * exp(-(d_in - 1.0) / 1.98) * step(1.0, d_in) * light.x;

    if (u_select.z > 0.0) {
        vec3 pick = outline(v_px, u_select, u_select_radius);
        float inside = clamp(0.5 - pick.x, 0.0, 1.0);
        if (inside > 0.0) {
            vec3 chosen = mix(0.9 * col - 0.169, 0.9 * col + 0.16, u_dark);
            chosen += mix(0.02, 0.067, pick.z * pick.z) * band(-pick.x / u_scale, half_px, 0.0, 0.5);
            col = mix(col, max(chosen, vec3(0.0)), inside);
        }
    }
    col = clamp(col + glow, 0.0, 1.0);
    vec3 premul = min(col * cover + edge, vec3(1.0));
    frag_color = vec4(premul, cover + dark * (1.0 - cover)) * u_alpha;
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
    frost: Program,
    /// Destinos de las dos pasadas del telón: los del Centro de Control, los de las tarjetas sueltas,
    /// los del Centro de Notificaciones y los de la galería. Al arrastrar un control se usan varios a la
    /// vez, y así no se recrean en cada fotograma.
    targets: [VeilTargets; 4],
    /// Telón de las notificaciones reducido y esmerilado.
    frost_targets: VeilTargets,
    menu: Program,
    /// Esmerilados corto y largo de los últimos menús, uno por tamaño: así un menú y su submenú,
    /// abiertos a la vez, no recrean las texturas en cada fotograma.
    menu_targets: [[VeilTargets; 2]; MENU_TARGETS],
    /// El siguiente de `menu_targets` que se recicla.
    menu_next: usize,
    window: Program,
    /// Lo mismo para las ventanas de cristal.
    window_targets: [[VeilTargets; 2]; WINDOW_TARGETS],
    canopy: Program,
    switcher: Program,
    window_next: usize,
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
                [VEIL_FRAG_SRC, DIM_FRAG_SRC, FLAT_FRAG_SRC, COPY_FRAG_SRC, TILE_FRAG_SRC, FROST_FRAG_SRC, MENU_FRAG_SRC, WINDOW_FRAG_SRC, CANOPY_FRAG_SRC, SWITCHER_FRAG_SRC];
            let programs: Vec<Program> = sources
                .iter()
                .map_while(|src| Program::new(gl, src))
                .collect();
            let [veil, dim, flat, copy, tile, frost, menu, window, canopy, switcher] = programs[..] else {
                for p in programs {
                    gl.DeleteProgram(p.0);
                }
                warn!("⚠️ [CcGlass] Shaders del Centro de Control no disponibles; se dibujará sin cristal.");
                return None;
            };
            let mut targets = [VeilTargets::default(); 4];
            let mut frost_targets = VeilTargets::default();
            let mut menu_targets = [[VeilTargets::default(); 2]; MENU_TARGETS];
            let mut window_targets = [[VeilTargets::default(); 2]; WINDOW_TARGETS];
            let pairs = menu_targets.iter_mut().chain(&mut window_targets).flatten();
            for t in targets.iter_mut().chain([&mut frost_targets]).chain(pairs) {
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
                frost,
                targets,
                frost_targets,
                menu,
                menu_targets,
                menu_next: 0,
                window,
                window_targets,
                window_next: 0,
                canopy,
                switcher,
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
        for (xy, rp, r) in [
            (c"u_sigma_xy", c"u_sigma_rp", scene.look.sigma),
            (c"u_dim_xy", c"u_dim_rp", scene.look.dim),
        ] {
            p.f4(gl, xy, [r.x[0], r.x[1], r.y[0], r.y[1]]);
            p.f4(gl, rp, [r.right[0], r.right[1], r.right_cut, r.peak]);
        }
        let (s, d) = (scene.look.sigma.top, scene.look.dim.top);
        p.f4(gl, c"u_top", [s[0], s[1], d[0], d[1]]);
    }

    /// Esmerila el telón de las notificaciones a un cuarto de resolución. Devuelve la textura.
    unsafe fn render_frost(
        &mut self,
        gl: &ffi::Gles2,
        veil_tex: ffi::types::GLuint,
        region: Rectangle<i32, Physical>,
        top_down: f32,
        scale: f32,
    ) -> ffi::types::GLuint {
        let (w, h) = (
            (region.size.w / FROST_DOWNSCALE).max(1),
            (region.size.h / FROST_DOWNSCALE).max(1),
        );
        self.frost_targets.ensure_size(gl, w, h);
        let VeilTargets { fbos, textures, .. } = self.frost_targets;
        let p = self.frost;
        gl.UseProgram(p.0);
        gl.Viewport(0, 0, w, h);
        gl.Uniform1i(p.loc(gl, c"u_texture"), 0);
        p.f4(gl, c"u_rect", rect_f(region));
        p.f4(gl, c"u_region", rect_f(region));
        p.f1(gl, c"u_ndc", 1.0);
        p.f1(gl, c"u_top_down", top_down);
        let sigma = FROST_SIGMA_PT * scale / FROST_DOWNSCALE as f32;
        let (sx, sy) = (1.0 / w as f32, 1.0 / h as f32);
        let full = [1.0 / region.size.w as f32, 1.0 / region.size.h as f32];
        for (src, dst, step, sigma) in [
            (veil_tex, 0, full, 0.0),
            (textures[0], 1, [sx, 0.0], sigma),
            (textures[1], 0, [0.0, sy], sigma),
        ] {
            gl.BindFramebuffer(ffi::FRAMEBUFFER, fbos[dst]);
            gl.BindTexture(ffi::TEXTURE_2D, src);
            p.f2(gl, c"u_step", step);
            p.f1(gl, c"u_sigma", sigma);
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
        }
        textures[0]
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
            let slot = match (scene.zone, scene.look == NOTIFICATIONS_VEIL) {
                _ if scene.gallery.is_some() => 3,
                (Some(_), _) => 1,
                (None, true) => 2,
                (None, false) => 0,
            };
            let targets = &mut self.targets[slot];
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
            p.f1(gl, c"u_dim_tone", scene.look.dim_tone);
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

            let is_card = |t: &Tile| t.material == GlassMaterial::Card;
            let frost_tex = if scene.tiles.iter().any(is_card) {
                self.render_frost(gl, textures[1], region, top_down, scene.scale.max(0.1))
            } else {
                textures[1]
            };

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
            p.f1(gl, c"u_dark", if scene.dark { 1.0 } else { 0.0 });
            p.f1(gl, c"u_opacity", scene.opacity);
            let everywhere = Rectangle::from_size(screen);
            let [x, y, w, h] = rect_f(scene.gallery.unwrap_or(everywhere));
            p.f4(gl, c"u_clip", [x, y, x + w, y + h]);
            p.f1(gl, c"u_tame", if scene.gallery.is_some() { 1.0 } else { 0.0 });
            p.f1(gl, c"u_clear", scene.clear);
            gl.Uniform2f(p.loc(gl, c"u_fade"), scene.gallery_fade[0], scene.gallery_fade[1]);
            for t in scene.tiles.iter().filter(|t| t.alpha > 0.002) {
                gl.BindTexture(
                    ffi::TEXTURE_2D,
                    if is_card(t) { frost_tex } else { textures[1] },
                );
                let outset = if is_card(t) { CARD_SHADOW_PT } else { RIM_OUTSET_PT };
                let pad = (outset * scene.scale).ceil().max(1.0);
                let r = t.frame;
                p.f4(
                    gl,
                    c"u_rect",
                    [r[0] - pad, r[1] - pad, r[2] + pad * 2.0, r[3] + pad * 2.0],
                );
                p.f4(gl, c"u_tile", r);
                p.f1(gl, c"u_radius", t.radius);
                p.f1(gl, c"u_exponent", t.exponent.clamp(1.5, 8.0));
                p.f1(gl, c"u_opaque", t.alpha.clamp(0.0, 1.0));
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
                        GlassMaterial::Card => 3.0,
                    },
                );
                gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
            }
            gl.BindTexture(ffi::TEXTURE_2D, 0);
            state.restore(gl);
        }
    }

    /// Reduce `region` del fondo a un cuarto de resolución y la esmerila con los dos σ de `frost` (px
    /// lógicos), uno en cada destino: el largo parte del corto, que ya trae su parte del desenfoque.
    /// Deja enlazado el último FBO.
    #[allow(clippy::too_many_arguments)]
    unsafe fn render_frost_pair(
        &self,
        gl: &ffi::Gles2,
        screen: Size<i32, Physical>,
        backdrop: Backdrop,
        region: Rectangle<i32, Physical>,
        [near, wide]: [VeilTargets; 2],
        frost: [f32; 2],
        scale: f32,
    ) {
        let (w, h) = near.size;
        let p = self.frost;
        gl.UseProgram(p.0);
        gl.Viewport(0, 0, w, h);
        gl.Uniform1i(p.loc(gl, c"u_texture"), 0);
        p.f4(gl, c"u_rect", rect_f(region));
        p.f1(gl, c"u_ndc", 1.0);
        p.f1(gl, c"u_top_down", if backdrop.top_down { 1.0 } else { 0.0 });
        let px = scale / FROST_DOWNSCALE as f32;
        let [s0, s1] = frost;
        let (short, long) = (s0 * px, (s1 * s1 - s0 * s0).sqrt() * px);
        let (sx, sy) = (1.0 / w as f32, 1.0 / h as f32);
        let full = [1.0 / screen.w as f32, 1.0 / screen.h as f32];
        let whole = rect_f(Rectangle::from_size(screen));
        let part = rect_f(region);
        // Con un σ largo las muestras se separan más de un píxel y el texto nítido de detrás dejaría
        // rayas: una pasada corta previa las quita. Los menús, de σ corto, no la necesitan.
        let pre = if short > FROST_PREFILTER_OVER { short * 0.35 } else { 0.0 };
        let rest = (short * short - pre * pre).sqrt();
        for (src, area, dst, step, sigma) in [
            (backdrop.tex, whole, near.fbos[0], full, 0.0),
            (near.textures[0], part, near.fbos[1], [sx, 0.0], pre),
            (near.textures[1], part, near.fbos[0], [0.0, sy], pre),
            (near.textures[0], part, near.fbos[1], [sx, 0.0], rest),
            (near.textures[1], part, near.fbos[0], [0.0, sy], rest),
            (near.textures[0], part, wide.fbos[1], [sx, 0.0], long),
            (wide.textures[1], part, wide.fbos[0], [0.0, sy], long),
        ]
        .into_iter()
        .enumerate()
        .filter(|(i, _)| pre > 0.0 || !matches!(i, 1 | 2))
        .map(|(_, pass)| pass)
        {
            gl.BindFramebuffer(ffi::FRAMEBUFFER, dst);
            gl.BindTexture(ffi::TEXTURE_2D, src);
            p.f4(gl, c"u_region", area);
            p.f2(gl, c"u_step", step);
            p.f1(gl, c"u_sigma", sigma);
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
        }
    }

    /// Esmerila `region` para el cristal de una ventana. Deja enlazado otro FBO y la mezcla apagada.
    unsafe fn frost_window_region(
        &mut self,
        gl: &ffi::Gles2,
        screen: Size<i32, Physical>,
        backdrop: Backdrop,
        region: Rectangle<i32, Physical>,
        scale: f32,
    ) -> [VeilTargets; 2] {
        // Tamaños de 16 en 16: al redimensionar la ventana no se recrean las texturas en cada paso.
        let side = |v: i32| (v / FROST_DOWNSCALE + 15) / 16 * 16;
        let (w, h) = (side(region.size.w), side(region.size.h));
        let slot = self
            .window_targets
            .iter()
            .position(|t| t[0].size == (w, h))
            .unwrap_or_else(|| {
                let next = self.window_next;
                self.window_next = (next + 1) % WINDOW_TARGETS;
                next
            });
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
        for t in &mut self.window_targets[slot] {
            t.ensure_size(gl, w, h);
        }
        let targets = self.window_targets[slot];
        self.render_frost_pair(gl, screen, backdrop, region, targets, WINDOW_FROST_PT, scale);
        targets
    }

    /// Esmerila lo que hay tras una ventana en `src` sin dibujar nada.
    pub fn window_frost(
        &mut self,
        gl: &ffi::Gles2,
        screen: Size<i32, Physical>,
        backdrop: Backdrop,
        src: Rectangle<i32, Physical>,
        scale: f32,
    ) -> Option<WindowFrost> {
        let region = window_region(src, screen);
        if region.size.w < 8 || region.size.h < 8 || backdrop.size != (screen.w, screen.h) {
            return None;
        }
        let [near, wide] = unsafe {
            let state = GlState::save(gl);
            let targets = self.frost_window_region(gl, screen, backdrop, region, scale.max(0.1));
            gl.BindTexture(ffi::TEXTURE_2D, 0);
            state.restore(gl);
            targets
        };
        Some(WindowFrost { near: near.textures[0], wide: wide.textures[0], region, top_down: backdrop.top_down })
    }

    /// Dibuja el cristal de una ventana sobre el framebuffer enlazado, que puede no ser la pantalla
    /// (`projection` es la suya; `screen`, el tamaño de la capturada).
    pub fn render_window(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen: Size<i32, Physical>,
        backdrop: Backdrop,
        glass: &WindowGlass,
    ) {
        let region = glass.region(screen);
        if region.size.w < 8 || region.size.h < 8 || backdrop.size != (screen.w, screen.h) || glass.alpha <= 0.002 {
            return;
        }
        let scale = glass.scale.max(0.1);
        unsafe {
            let state = GlState::save(gl);
            let [near, wide] = self.frost_window_region(gl, screen, backdrop, region, scale);

            state.bind_target(gl);
            gl.Enable(ffi::BLEND);
            // El alfa también se escribe: la captura de una ventana parte de una textura vacía.
            gl.BlendFuncSeparate(ffi::ONE, ffi::ONE_MINUS_SRC_ALPHA, ffi::ONE, ffi::ONE_MINUS_SRC_ALPHA);
            let p = self.window;
            gl.UseProgram(p.0);
            gl.ActiveTexture(ffi::TEXTURE1);
            let mut prev_tex1 = 0;
            gl.GetIntegerv(ffi::TEXTURE_BINDING_2D, &mut prev_tex1);
            gl.BindTexture(ffi::TEXTURE_2D, wide.textures[0]);
            gl.ActiveTexture(ffi::TEXTURE0);
            gl.BindTexture(ffi::TEXTURE_2D, near.textures[0]);
            gl.Uniform1i(p.loc(gl, c"u_texture"), 0);
            gl.Uniform1i(p.loc(gl, c"u_wide"), 1);
            gl.UniformMatrix3fv(p.loc(gl, c"u_matrix"), 1, ffi::FALSE, projection.as_ptr());
            let shift = glass.src.loc - glass.dst.loc;
            p.f4(gl, c"u_rect", rect_f(glass.dst));
            p.f1(gl, c"u_ndc", 0.0);
            p.f1(gl, c"u_top_down", if backdrop.top_down { 1.0 } else { 0.0 });
            p.f4(gl, c"u_region", rect_f(region));
            p.f4(gl, c"u_tile", rect_f(glass.dst));
            p.f2(gl, c"u_shift", [shift.x as f32, shift.y as f32]);
            p.f1(gl, c"u_radius", glass.radius);
            p.f1(gl, c"u_scale", scale);
            p.f4(gl, c"u_paper", glass.tone.paper());
            p.f1(gl, c"u_alpha", glass.alpha.clamp(0.0, 1.0));
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

            gl.BindTexture(ffi::TEXTURE_2D, 0);
            gl.ActiveTexture(ffi::TEXTURE1);
            gl.BindTexture(ffi::TEXTURE_2D, prev_tex1 as u32);
            state.restore(gl);
        }
    }

    /// Dibuja la sombra y el cristal de un menú sobre el framebuffer enlazado.
    pub fn render_menu(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen: Size<i32, Physical>,
        backdrop: Backdrop,
        menu: &MenuGlass,
    ) {
        let region = menu.region(screen);
        if region.size.w < 8 || region.size.h < 8 || backdrop.size != (screen.w, screen.h) || menu.alpha <= 0.002 {
            return;
        }
        let top_down = if backdrop.top_down { 1.0 } else { 0.0 };
        let scale = menu.scale.max(0.1);

        unsafe {
            let state = GlState::save(gl);
            // 1. Los dos esmerilados del fondo.
            let [near, wide] = self.menu_frost(gl, screen, backdrop, region, scale);
            let part = rect_f(region);

            // 2. Sombra y cristal, con el pico si lo hay.
            state.bind_target(gl);
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(ffi::ONE, ffi::ONE_MINUS_SRC_ALPHA, ffi::ZERO, ffi::ONE);
            let p = self.menu;
            gl.UseProgram(p.0);
            gl.ActiveTexture(ffi::TEXTURE1);
            let mut prev_tex1 = 0;
            gl.GetIntegerv(ffi::TEXTURE_BINDING_2D, &mut prev_tex1);
            gl.BindTexture(ffi::TEXTURE_2D, wide.textures[0]);
            gl.ActiveTexture(ffi::TEXTURE0);
            gl.BindTexture(ffi::TEXTURE_2D, near.textures[0]);
            gl.Uniform1i(p.loc(gl, c"u_texture"), 0);
            gl.Uniform1i(p.loc(gl, c"u_wide"), 1);
            gl.UniformMatrix3fv(p.loc(gl, c"u_matrix"), 1, ffi::FALSE, projection.as_ptr());
            let r = rect_f(menu.rect);
            let [reach, below] = MENU_SHADOW_PT.map(|v| (v * scale).ceil());
            p.f4(
                gl,
                c"u_rect",
                [r[0] - reach, r[1] - reach, r[2] + reach * 2.0, r[3] + reach * 2.0 + below],
            );
            p.f1(gl, c"u_ndc", 0.0);
            p.f1(gl, c"u_top_down", top_down);
            p.f4(gl, c"u_region", part);
            p.f4(gl, c"u_tile", r);
            p.f1(gl, c"u_radius", menu.radius);
            p.f1(gl, c"u_scale", scale);
            p.f1(gl, c"u_dark", if menu.dark { 1.0 } else { 0.0 });
            p.f1(gl, c"u_opacity", menu.opacity);
            p.f1(gl, c"u_has_tip", if menu.tip.is_some() { 1.0 } else { 0.0 });
            p.f1(gl, c"u_shadow", menu.shadow.clamp(0.0, 1.0));
            p.f1(gl, c"u_alpha", menu.alpha.min(1.0));
            if let Some(tip) = menu.tip.as_ref() {
                let (up, tip) = tip_facing_up(tip, r[2], r[3]);
                gl.UniformMatrix2fv(p.loc(gl, c"u_tip_up"), 1, ffi::FALSE, up.as_ptr());
                gl.Uniform2fv(p.loc(gl, c"u_tip"), ARROW_OUTLINE_POINTS as i32, tip.as_ptr().cast());
            }
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

            gl.BindTexture(ffi::TEXTURE_2D, 0);
            gl.ActiveTexture(ffi::TEXTURE1);
            gl.BindTexture(ffi::TEXTURE_2D, prev_tex1 as u32);
            state.restore(gl);
        }
    }

    /// Prepara el estado GL y esmerila `region` para un menú o para Canopy: corto y largo.
    unsafe fn menu_frost(
        &mut self,
        gl: &ffi::Gles2,
        screen: Size<i32, Physical>,
        backdrop: Backdrop,
        region: Rectangle<i32, Physical>,
        scale: f32,
    ) -> [VeilTargets; 2] {
        let (w, h) = (
            (region.size.w / FROST_DOWNSCALE).max(1),
            (region.size.h / FROST_DOWNSCALE).max(1),
        );
        let slot = self
            .menu_targets
            .iter()
            .position(|t| t[0].size == (w, h))
            .unwrap_or_else(|| {
                let next = self.menu_next;
                self.menu_next = (next + 1) % MENU_TARGETS;
                next
            });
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
        for t in &mut self.menu_targets[slot] {
            t.ensure_size(gl, w, h);
        }
        let pair = self.menu_targets[slot];
        self.render_frost_pair(gl, screen, backdrop, region, pair, MENU_FROST_PT, scale);
        pair
    }

    /// Dibuja la sombra y el cristal de Canopy sobre el framebuffer enlazado.
    pub fn render_canopy(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen: Size<i32, Physical>,
        backdrop: Backdrop,
        glass: &CanopyGlass,
    ) {
        let region = glass.region(screen);
        if region.size.w < 8 || region.size.h < 8 || backdrop.size != (screen.w, screen.h) || glass.alpha <= 0.002 {
            return;
        }
        let scale = glass.scale.max(0.1);
        let at = |x: f32, y: f32| [glass.origin.x as f32 + x * scale, glass.origin.y as f32 + y * scale];
        unsafe {
            let state = GlState::save(gl);
            let [near, wide] = self.menu_frost(gl, screen, backdrop, region, scale);
            state.bind_target(gl);
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(ffi::ONE, ffi::ONE_MINUS_SRC_ALPHA, ffi::ZERO, ffi::ONE);
            let p = self.canopy;
            gl.UseProgram(p.0);
            let mut prev = [0; 2];
            for (i, (unit, tex)) in [(ffi::TEXTURE1, wide.textures[0]), (ffi::TEXTURE2, backdrop.tex)]
                .into_iter()
                .enumerate()
            {
                gl.ActiveTexture(unit);
                gl.GetIntegerv(ffi::TEXTURE_BINDING_2D, &mut prev[i]);
                gl.BindTexture(ffi::TEXTURE_2D, tex);
            }
            gl.ActiveTexture(ffi::TEXTURE0);
            gl.BindTexture(ffi::TEXTURE_2D, near.textures[0]);
            gl.Uniform1i(p.loc(gl, c"u_texture"), 0);
            gl.Uniform1i(p.loc(gl, c"u_wide"), 1);
            gl.Uniform1i(p.loc(gl, c"u_sharp"), 2);
            p.f2(gl, c"u_screen", [screen.w as f32, screen.h as f32]);
            gl.UniformMatrix3fv(p.loc(gl, c"u_matrix"), 1, ffi::FALSE, projection.as_ptr());
            let r = glass.bounds();
            let [reach, below] = MENU_SHADOW_PT.map(|v| (v * scale).ceil());
            p.f4(
                gl,
                c"u_rect",
                [r[0] - reach, r[1] - reach, r[2] + reach * 2.0, r[3] + reach * 2.0 + below],
            );
            p.f1(gl, c"u_ndc", 0.0);
            p.f1(gl, c"u_top_down", if backdrop.top_down { 1.0 } else { 0.0 });
            p.f4(gl, c"u_region", rect_f(region));
            p.f1(gl, c"u_scale", scale);
            p.f1(gl, c"u_dark", if glass.dark { 1.0 } else { 0.0 });
            p.f1(gl, c"u_opacity", glass.opacity);
            p.f1(gl, c"u_alpha", glass.alpha.min(1.0));
            let s = &glass.shape;
            let half = [s.card[2] * 0.5, s.card[3] * 0.5];
            let [cx, cy] = at(s.card[0] + half[0], s.card[1] + half[1]);
            p.f4(gl, c"u_card", [cx, cy, half[0] * scale, half[1] * scale]);
            gl.Uniform3f(p.loc(gl, c"u_corner"), s.radius * scale, s.exponent, s.lens_radius * scale);
            p.f1(gl, c"u_menu", if glass.look == CanopyLook::Menu { 1.0 } else { 0.0 });
            p.f1(gl, c"u_lens", if glass.look == CanopyLook::Dock { 1.0 } else { 0.0 });
            p.f1(gl, c"u_buttons", if s.buttons.is_some() { 1.0 } else { 0.0 });
            if let Some(buttons) = s.buttons {
                let px = buttons.map(|[x, y, r]| {
                    let [x, y] = at(x, y);
                    [x, y, r * scale]
                });
                gl.Uniform3fv(p.loc(gl, c"u_button"), px.len() as i32, px.as_ptr().cast());
                p.f1(gl, c"u_blend", s.blend);
            }
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);

            gl.BindTexture(ffi::TEXTURE_2D, 0);
            for (unit, tex) in [ffi::TEXTURE1, ffi::TEXTURE2].into_iter().zip(prev) {
                gl.ActiveTexture(unit);
                gl.BindTexture(ffi::TEXTURE_2D, tex as u32);
            }
            state.restore(gl);
        }
    }

    /// Dibuja la barra de iconos de Alt+Tab. La captura debe cubrir [`SwitcherGlass::region`].
    pub fn render_switcher(
        &mut self,
        gl: &ffi::Gles2,
        projection: &[f32; 9],
        screen: Size<i32, Physical>,
        backdrop: Backdrop,
        glass: &SwitcherGlass,
    ) {
        let region = glass.region(screen);
        if region.size.w < 8 || region.size.h < 8 || backdrop.size != (screen.w, screen.h) || glass.alpha <= 0.002 {
            return;
        }
        let curve = apple_corner_points();
        unsafe {
            let state = GlState::save(gl);
            for i in 0..2 {
                if gl.VertexAttribDivisor.is_loaded() {
                    gl.VertexAttribDivisor(i, 0);
                }
                gl.DisableVertexAttribArray(i);
            }
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
            gl.Disable(ffi::SCISSOR_TEST);
            gl.Disable(ffi::CULL_FACE);
            gl.Enable(ffi::BLEND);
            gl.BlendFuncSeparate(ffi::ONE, ffi::ONE_MINUS_SRC_ALPHA, ffi::ZERO, ffi::ONE);
            let p = self.switcher;
            gl.UseProgram(p.0);
            gl.ActiveTexture(ffi::TEXTURE0);
            gl.BindTexture(ffi::TEXTURE_2D, backdrop.tex);
            gl.Uniform1i(p.loc(gl, c"u_texture"), 0);
            gl.UniformMatrix3fv(p.loc(gl, c"u_matrix"), 1, ffi::FALSE, projection.as_ptr());
            // Un punto más por lado para el trazo exterior.
            let [x, y, w, h] = rect_f(glass.panel);
            let out = (RIM_OUTSET_PT * glass.scale).ceil();
            p.f4(gl, c"u_rect", [x - out, y - out, w + out * 2.0, h + out * 2.0]);
            p.f1(gl, c"u_ndc", 0.0);
            p.f1(gl, c"u_top_down", if backdrop.top_down { 1.0 } else { 0.0 });
            p.f2(gl, c"u_screen", [screen.w as f32, screen.h as f32]);
            p.f4(gl, c"u_region", rect_f(region));
            p.f4(gl, c"u_panel", [x, y, w, h]);
            p.f1(gl, c"u_panel_radius", glass.radius);
            p.f4(gl, c"u_select", glass.selected.map_or([0.0; 4], rect_f));
            p.f1(gl, c"u_select_radius", glass.select_radius);
            p.f1(gl, c"u_scale", glass.scale.max(0.1));
            p.f1(gl, c"u_dark", if glass.dark { 1.0 } else { 0.0 });
            p.f1(gl, c"u_opacity", glass.opacity);
            p.f1(gl, c"u_alpha", glass.alpha.min(1.0));
            gl.Uniform2fv(p.loc(gl, c"u_curve"), curve.len() as i32, curve.as_ptr().cast());
            gl.DrawArrays(ffi::TRIANGLE_STRIP, 0, 4);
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
        let mut scene = scene.clone();
        scene.veil *= scene.look.menu_bar;
        let strip = Rectangle::new(
            region.loc,
            Size::from((region.size.w, scene.menu_bar_h.min(screen.h))),
        );
        self.draw_black(gl, projection, strip, self.dim, |p| unsafe {
            self.set_veil(gl, p, &scene, screen.w)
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
            look: CONTROL_CENTER_VEIL,
            dark: false,
            opacity: 1.0,
            gallery: None,
            gallery_fade: [0.0; 2],
            clear: 0.0,
        }
    }

    #[test]
    fn banners_share_one_scene_and_skip_what_is_off_screen() {
        let screen = Size::from((3840, 2160));
        let card = GlassRegion {
            x: 8,
            y: 8,
            width: 372,
            height: 88,
            radius: 44.0,
            exponent: Some(4.2),
            material: GlassMaterial::Card,
            ..Default::default()
        };
        let behind = GlassRegion { x: 16, y: 13, width: 356, ..card };
        let at = |x: i32, y: i32| Rectangle::new(Point::from((x, y)), Size::from((760, 202)));
        let two = [behind, card];
        let one = [card];
        let list = [(at(3052, 128), &two[..]), (at(3052, 340), &one[..])];
        let s = Scene::banners(&list, screen, 2.0, false).unwrap();
        // La de delante se dibuja después que la que asoma por detrás.
        assert_eq!(s.tiles.len(), 3);
        assert_eq!(s.tiles[1].rect, Rectangle::new(Point::from((3068, 144)), Size::from((744, 176))));
        assert_eq!(s.tiles[1].radius, 88.0);
        // Sin telón alrededor: solo se lee lo que alcanza el esmerilado.
        let region = s.region(screen);
        assert_eq!(region.loc, Point::from((3068 - 88, 144 - 88)));
        assert_eq!(region.loc.y + region.size.h, 340 + 16 + 176 + 88);
        // El que aún no ha entrado no cuenta, y sin ninguno no hay escena.
        let out = [(at(3052, 128), &one[..]), (at(3900, 340), &one[..])];
        assert_eq!(Scene::banners(&out, screen, 2.0, false).unwrap().tiles.len(), 1);
        assert!(Scene::banners(&out[1..], screen, 2.0, false).is_none());
    }

    #[test]
    fn notification_scene_hangs_the_veil_from_the_list_not_from_what_sticks_out() {
        let base = Rectangle::new(Point::from((1000, 32)), Size::from((420, 800)));
        let list = GlassRegion { x: 60, y: 50, width: 344, height: 300, fade: 1.0, ..Default::default() };
        let card = GlassRegion {
            height: 58,
            radius: 28.0,
            exponent: Some(3.0),
            material: GlassMaterial::Card,
            fade: 0.0,
            ..list
        };
        let close = GlassRegion { x: 54, y: 46, width: 20, height: 20, radius: 10.0, is_capsule: true, ..card };
        let s = Scene::notifications(base, &[list, card, close], 1.0, false).unwrap();
        assert_eq!(s.anchor, Rectangle::new(Point::from((1060, 82)), Size::from((344, 300))));
        assert_eq!(s.tiles.len(), 2);
        assert_eq!(s.tiles[0].alpha, 1.0);
        let region = s.region(Size::from((1420, 900)));
        assert_eq!((region.loc.x, region.size.h), (980, 382 + 106));
        assert!(Scene::notifications(base, &[], 1.0, false).is_none());
        // Deslizada fuera de la pantalla no queda telón que cortar; a la vista, está entero.
        assert_eq!(s.veil, 1.0);
        let out = GlassRegion { x: list.x + 376, ..list };
        assert_eq!(Scene::notifications(base, &[out, card], 1.0, false).unwrap().veil, 0.0);
        let half = Scene::notifications(base, &[GlassRegion { x: list.x + 270, ..list }], 1.0, false);
        assert!((0.05..0.5).contains(&half.unwrap().veil));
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

        // Con el panel abierto la capa se encoge, pero el telón no se mueve.
        let short = Rectangle::new(base.loc, Size::from((616, 304)));
        let area = GlassRegion { x: 10, y: 20, width: 140, height: 444, fade: 1.0, ..Default::default() };
        let open = GlassRegion { panel: 1.0, ..panel };
        let o = Scene::build(short, &[area, open], (1.0, 1.0, 1.0), 1.0, 2.0, 1.0).unwrap();
        assert_eq!((o.anchor, o.veil), (s.anchor, s.veil));
        assert_eq!(Scene::plain_veil_bottom(short, &[area, open], 2.0), 20 + 928);
        assert_eq!(Scene::plain_veil_bottom(base, &[area, open], 2.0), 20 + 1200);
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
    fn menu_reads_around_itself_without_leaving_the_screen() {
        let mut menu = MenuGlass {
            rect: Rectangle::new(Point::from((10, 60)), Size::from((400, 300))),
            radius: 35.0,
            tip: None,
            scale: 1.5,
            dark: false,
            opacity: 1.0,
            shadow: 1.0,
            alpha: 1.0,
        };
        let screen = Size::from((3840, 2160));
        let r = menu.region(screen);
        assert_eq!((r.loc, r.size), (Point::from((0, 0)), Size::from((482, 432))));
        // Fuera de la pantalla no hay nada que leer.
        menu.rect.loc.x = 5000;
        assert_eq!(menu.region(screen).size, Size::default());
    }

    #[test]
    fn tips_on_every_side_are_turned_to_face_up() {
        use malus_de_common::popup_arrow::{outline_on_side, Side};
        let (w, h) = (300.0, 200.0);
        for (side, along) in [(Side::Top, w), (Side::Bottom, w), (Side::Left, h), (Side::Right, h)] {
            let mut tip = [[0.0; 2]; ARROW_OUTLINE_POINTS];
            for (dst, (x, y)) in tip.iter_mut().zip(outline_on_side(side, 60.0, 14.0, 11.0, (w, h), 6)) {
                *dst = [x as f32, y as f32];
            }
            let (_, up) = tip_facing_up(&tip, w as f32, h as f32);
            assert!(up.windows(2).all(|p| p[0][0] < p[1][0]), "{side:?}: la x no crece");
            assert!(up.iter().all(|p| p[1] < 1e-3), "{side:?}: el pico no sale hacia arriba");
            let apex = up[ARROW_OUTLINE_POINTS / 2];
            assert!(apex[1] < -10.5 && (apex[0] - 60.0).abs() < 1e-3, "{side:?}: {apex:?} de {along}");
        }
    }

    #[test]
    fn window_glass_only_reads_what_is_behind_the_window() {
        let rect = |x, y, w, h| Rectangle::new(Point::from((x, y)), Size::from((w, h)));
        let mut glass = WindowGlass {
            src: rect(100, 50, 358, 900),
            dst: rect(0, 0, 358, 900),
            radius: 33.0,
            scale: 1.5,
            tone: WindowTone::Light,
            alpha: 1.0,
        };
        let screen = Size::from((1920, 1080));
        assert_eq!(glass.region(screen), rect(102, 52, 354, 896));
        // A medias fuera de la pantalla, y fuera del todo.
        glass.src = rect(-200, 700, 358, 900);
        assert_eq!(glass.region(screen), rect(0, 702, 156, 378));
        glass.src = rect(3000, 0, 358, 900);
        assert_eq!(glass.region(screen).size, Size::from((0, 0)));
    }

    #[test]
    fn gallery_cards_stay_inside_the_visible_list() {
        let panel = Rectangle::new(Point::from((800, 80)), Size::from((1472, 1500)));
        let card = |y: i32| GlassRegion { x: 260, y, width: 64, height: 64, radius: 32.0, ..Default::default() };
        let clip = [246, 0, 490, 677];
        let scene = |cards: Vec<GlassRegion>| Scene::gallery(panel, &(cards, clip, [10.0, 16.0]), 1.0, 2.0, 1.0);
        // La primera ya salió por arriba y la última aún no ha entrado por abajo.
        let shown = scene([-80, -30, 200, 660, 690].map(card).into()).expect("hay tarjetas a la vista");
        assert_eq!(shown.tiles.len(), 3);
        assert_eq!(shown.tiles[1].rect.loc, Point::from((800 + 520, 80 + 400)));
        assert_eq!(shown.gallery, Some(Rectangle::new(Point::from((1292, 80)), Size::from((980, 1354)))));
        assert_eq!((shown.zone, shown.veil), (Some(panel), 0.0));
        assert_eq!(shown.gallery_fade, [20.0, 32.0]);
        assert!(scene(vec![card(-80)]).is_none() && scene(Vec::new()).is_none());
    }

    #[test]
    fn canopy_reads_around_every_piece_and_keeps_its_textures_while_growing() {
        let screen = Size::from((3840, 2160));
        let mut glass = CanopyGlass {
            shape: CanopyShape {
                card: [28.0, 28.0, 426.0, 54.0],
                radius: 27.0,
                exponent: 2.0,
                lens_radius: 27.0,
                buttons: Some([486.0, 542.0, 598.0, 654.0].map(|x| [x, 55.0, 24.0])),
                blend: 0.0,
            },
            origin: Point::from((1000, 300)),
            scale: 2.0,
            dark: false,
            look: CanopyLook::Menu,
            opacity: 1.0,
            alpha: 1.0,
        };
        // Hasta el borde del último botón, y el margen del esmerilado.
        assert_eq!(glass.bounds(), [1056.0, 356.0, 1300.0, 108.0]);
        let region = glass.region(screen);
        assert_eq!(region.loc, Point::from((1056 - 96, 356 - 96)));
        assert!(region.size.w >= 1300 + 192 && region.size.h >= 108 + 192);

        glass.shape.buttons = None;
        let mut heights: Vec<i32> = (54..=456)
            .map(|h| {
                glass.shape.card[3] = h as f32;
                glass.region(screen).size.h
            })
            .collect();
        heights.dedup();
        assert!(heights.len() <= 8, "{heights:?}");
    }

    #[test]
    fn menu_shader_takes_the_whole_tip_outline() {
        assert!(MENU_FRAG_SRC.starts_with("#version 300 es"));
        assert!(MENU_FRAG_SRC.contains(&format!("uniform vec2 u_tip[{ARROW_OUTLINE_POINTS}];")));
        let last = ARROW_OUTLINE_POINTS - 1;
        assert!(MENU_FRAG_SRC.contains(&format!("i < {last};")));
        assert!(MENU_FRAG_SRC.contains(&format!("u_tip[{last}].x")));
    }

    #[test]
    fn switcher_shader_takes_the_whole_corner() {
        assert!(SWITCHER_FRAG_SRC.contains(&format!("const int CURVE = {APPLE_CORNER_POINTS};")));
        let points = apple_corner_points();
        let reach = APPLE_CORNER_REACH as f32;
        assert_eq!((points[0], points[APPLE_CORNER_POINTS - 1]), ([reach, 0.0], [0.0, reach]));
        // Sin puntos repetidos: el shader divide entre los tramos.
        assert!(points.windows(2).all(|w| (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1]) > 1e-3));
    }

    #[test]
    fn shaders_share_the_same_veil_ramps() {
        for src in [VEIL_FRAG_SRC, DIM_FRAG_SRC] {
            assert!(src.starts_with("#version 300 es"));
            assert!(src.contains("float veil_dim(vec2 px)"));
            assert!(src.contains("float veil_ramp("));
        }
        assert!(TILE_FRAG_SRC.starts_with("#version 300 es"));
        // Smithay añade sus propias variantes tras esta marca.
        assert!(VIBRANT_FRAG_SRC.contains("//_DEFINES_"));
    }
}

//! Contenedor GTK4 reutilizable estilo macOS Tahoe que aplica un **desenfoque lineal progresivo**
//! (de menor a mayor radio de blur: nítido → suave → medio → profundo) junto con un **velo lineal
//! de transparencia a opacidad en el color activo del tema** (`@window_bg_color` en sidebars y
//! `@view_bg_color` en áreas de contenido) sobre los elementos desplazables que pasan por debajo
//! de la cabecera flotante.

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::toolbar_glass::GlassSlot;

/// Tipo de superficie para adaptar el degradado lineal al color exacto del tema GTK/Adwaita.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrostedHeaderKind {
    /// Barra lateral translúcida (`@window_bg_color`, degradado transparente → opaco hacia el borde superior).
    Sidebar,
    /// Barra de herramientas sobre área de contenido (`@view_bg_color`, degradado transparente → opaco hacia arriba).
    Content,
    /// Como `Sidebar`, sobre cristal: además, el contenido se desvanece antes del borde inferior
    /// para no pisar el filo que dibuja el compositor.
    GlassSidebar,
}

/// Opacidad del velo parejo de las barras de herramientas. Sus cápsulas de cristal llevan el mismo.
const HEADER_VEIL_ALPHA: f32 = 0.50;

const FROSTED_HEADER_CSS: &str = r#"
.malus-frosted-header-veil {
    background-color: transparent;
    border: none;
    box-shadow: none;
    margin: 0;
    padding: 0;
}

.malus-frosted-header-veil-sidebar {
    background-image: linear-gradient(
        to bottom,
        alpha(@window_bg_color, 0.78) 0%,
        alpha(@window_bg_color, 0.52) 44%,
        alpha(@window_bg_color, 0.20) 76%,
        alpha(@window_bg_color, 0.0) 100%
    );
}

.malus-frosted-header-veil.malus-frosted-veil-uniform {
    background-image: none;
    background-color: alpha(@view_bg_color, HEADER_VEIL);
}

.malus-frosted-footer-veil-content.malus-frosted-veil-uniform {
    background-color: alpha(@view_bg_color, 0.74);
}

.malus-frosted-footer-veil-content {
    background-image: linear-gradient(
        to top,
        alpha(@view_bg_color, 0.94) 0%,
        alpha(@view_bg_color, 0.76) 40%,
        alpha(@view_bg_color, 0.34) 74%,
        alpha(@view_bg_color, 0.0) 100%
    );
}

.malus-frosted-header-veil-content {
    background-image: linear-gradient(
        to bottom,
        alpha(@view_bg_color, 0.96) 0%,
        alpha(@view_bg_color, 0.78) 38%,
        alpha(@view_bg_color, 0.38) 72%,
        alpha(@view_bg_color, 0.0) 100%
    );
}
"#;

thread_local! {
    static FROSTED_HEADER_CSS_INSTALLED: Cell<bool> = const { Cell::new(false) };
}

fn ensure_frosted_header_css() {
    FROSTED_HEADER_CSS_INSTALLED.with(|installed| {
        if installed.get() {
            return;
        }
        if let Some(display) = gdk::Display::default() {
            let provider = gtk4::CssProvider::new();
            provider.load_from_string(&FROSTED_HEADER_CSS.replace("HEADER_VEIL", &HEADER_VEIL_ALPHA.to_string()));
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            installed.set(true);
        }
    });
}

/// Parámetros de la franja de desenfoque lineal progresivo en `[0..band_h]`.
///
/// La progresión va de menor a mayor desenfoque conforme el contenido sube hacia `y = 0`:
/// - `y >= band_h`: nítido (`0 px`)
/// - `[s2 .. 1.0]`: transición `0 px → suave (22%)`
/// - `[s1 .. s2]`: transición `suave (22%) → medio (54%)`
/// - `[s0 .. s1]`: transición `medio (54%) → profundo (100%)`
/// - `[0.0 .. s0]`: desenfoque máximo (`100%`)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProgressiveBlurBand {
    pub band_h: f32,
    pub s0: f32,
    pub s1: f32,
    pub s2: f32,
}

/// Calcula los límites normalizados `[s0, s1, s2]` dentro de `[0..band_h]` para una cabecera de
/// altura `header_h`, concentrando la rampa lineal progresiva a lo largo de la cabecera + un pequeño
/// desvanecido `feather_below` para que los elementos en reposo (`scroll = 0`) queden 100% nítidos.
pub fn compute_progressive_blur_band(
    header_h: f32,
    feather_below: f32,
    total_h: f32,
) -> Option<ProgressiveBlurBand> {
    if header_h <= 1.0 || total_h <= 2.0 {
        return None;
    }
    let band_h = (header_h + feather_below.max(0.0)).min(total_h);
    if band_h <= 2.0 {
        return None;
    }
    Some(ProgressiveBlurBand {
        band_h,
        s0: 0.14,
        s1: 0.44,
        s2: 0.74,
    })
}

/// Calcula los tres radios crecientes `(suave, medio, profundo)` a partir de `max_blur_radius`.
pub fn progressive_blur_radii(max_blur_radius: f32) -> [f32; 3] {
    let max_r = max_blur_radius.max(3.0);
    [(max_r * 0.22).max(2.0), (max_r * 0.54).max(4.0), max_r]
}

/// Convierte el desplazamiento vertical (`scroll_y` en px) en una intensidad `[0.0 .. 1.0]`
/// para mantener el velo y el desenfoque completamente transparentes en reposo (`scroll_y <= 0.5`)
/// y revelarlos suavemente al desplazar el contenido bajo la cabecera.
pub fn scroll_frost_strength(scroll_y: f64, ramp_px: f64) -> f32 {
    if scroll_y <= 0.5 || ramp_px <= 0.0 {
        return 0.0;
    }
    ((scroll_y - 0.5) / ramp_px).clamp(0.0, 1.0) as f32
}

/// Alto (px) del desvanecido inferior de una barra de cristal.
const GLASS_FADE_PX: f32 = 16.0;

/// Margen (px) que el contenido de una barra de cristal deja libre abajo: ahí va el filo del cristal.
const GLASS_RIM_PX: f32 = 2.0;

/// Tramo `(inicio, fin)` en el que el contenido pasa de opaco a invisible junto al borde inferior.
/// `remaining` es lo que queda por desplazar: al final de la lista la última fila se ve entera. `fade` es
/// el alto del desvanecido.
pub fn glass_bottom_fade_range(total_h: f32, remaining: f32, fade: f32) -> (f32, f32) {
    let end = (total_h - GLASS_RIM_PX).max(0.0);
    ((end - remaining.clamp(0.0, fade)).max(0.0), end)
}

/// Desplazamiento (px) en el que el velo y el desenfoque de una barra lateral llegan a su máximo.
pub const SIDEBAR_SCROLL_RAMP_PX: f64 = 20.0;

/// Desplazamiento (px) en el que el filete bajo la cabecera pasa de invisible a visible.
const CONTENT_HAIRLINE_RAMP_PX: f64 = 8.0;

/// Opacidad de los filetes de separación (sobre el color de texto del tema).
const HAIRLINE_ALPHA: f32 = 0.11;

/// Opacidad máxima del velo de los controles con fondo esmerilado propio (`add_backdrop`).
const BACKDROP_VEIL_ALPHA: f32 = 0.78;

/// En modo parejo, radio de desenfoque relativo a `max_blur_radius`.
const UNIFORM_BLUR_FACTOR: f32 = 0.5;

/// Alto de la caja completa de `widget`, con su relleno.
fn pill_height(widget: &gtk4::Widget) -> f64 {
    widget.compute_bounds(widget).map_or(0.0, |b| f64::from(b.height()))
}

mod imp {
    use super::*;

    type HeightChangedCb = Rc<dyn Fn(i32)>;
    /// Radio squircle de las esquinas superiores en función del ancho asignado.
    pub type TopRadiusFn = Box<dyn Fn(f32) -> f32>;

    pub struct FrostedHeaderOverlay {
        pub content: RefCell<Option<gtk4::Widget>>,
        pub veil: RefCell<Option<gtk4::Box>>,
        pub header: RefCell<Option<gtk4::Widget>>,
        pub footer: RefCell<Option<gtk4::Widget>>,
        pub footer_veil: RefCell<Option<gtk4::Box>>,
        pub max_blur_radius: Cell<f32>,
        pub feather_below: Cell<f32>,
        pub effect_strength: Cell<f32>,
        pub hairlines: Cell<bool>,
        pub uniform: Cell<bool>,
        pub last_header_h: Cell<i32>,
        pub last_footer_h: Cell<i32>,
        pub on_header_height: RefCell<Option<HeightChangedCb>>,
        pub on_footer_height: RefCell<Option<HeightChangedCb>>,
        /// Widgets de la cabecera con fondo esmerilado propio: `(widget, radio de esquina)`.
        pub backdrops: RefCell<Vec<(glib::WeakRef<gtk4::Widget>, f32)>>,
        /// Cápsulas de cristal de la cabecera: `(widget, cristal, radio según su altura)`.
        pub glasses: RefCell<Vec<(glib::WeakRef<gtk4::Widget>, Rc<GlassSlot>, fn(f64) -> f64)>>,
        /// Barra de cristal: el contenido se desvanece antes del borde inferior.
        pub glass_fade: Cell<bool>,
        /// Alto de ese desvanecido.
        pub bottom_fade: Cell<f32>,
        /// Recorte squircle (`n = 4.2`) opcional de las esquinas superiores de todo el widget.
        pub top_squircle: RefCell<Option<TopRadiusFn>>,
        /// Si el recorte squircle redondea también las esquinas inferiores.
        pub squircle_bottom: Cell<bool>,
        /// Sin velo: bajo la cabecera, el contenido se desvanece y deja ver el cristal.
        pub clear_top: Cell<bool>,
    }

    impl Default for FrostedHeaderOverlay {
        fn default() -> Self {
            Self {
                content: RefCell::new(None),
                veil: RefCell::new(None),
                header: RefCell::new(None),
                footer: RefCell::new(None),
                footer_veil: RefCell::new(None),
                max_blur_radius: Cell::new(24.0),
                feather_below: Cell::new(5.0),
                effect_strength: Cell::new(1.0),
                hairlines: Cell::new(false),
                uniform: Cell::new(false),
                last_header_h: Cell::new(0),
                last_footer_h: Cell::new(0),
                on_header_height: RefCell::new(None),
                on_footer_height: RefCell::new(None),
                backdrops: RefCell::new(Vec::new()),
                glasses: RefCell::new(Vec::new()),
                glass_fade: Cell::new(false),
                bottom_fade: Cell::new(GLASS_FADE_PX),
                top_squircle: RefCell::new(None),
                squircle_bottom: Cell::new(false),
                clear_top: Cell::new(false),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FrostedHeaderOverlay {
        const NAME: &'static str = "MalusFrostedHeaderOverlay";
        type Type = super::FrostedHeaderOverlay;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for FrostedHeaderOverlay {
        fn dispose(&self) {
            for slot in [&self.header, &self.footer] {
                if let Some(w) = slot.borrow_mut().take() {
                    w.unparent();
                }
            }
            for slot in [&self.veil, &self.footer_veil] {
                if let Some(w) = slot.borrow_mut().take() {
                    w.unparent();
                }
            }
            if let Some(content) = self.content.borrow_mut().take() {
                content.unparent();
            }
        }
    }

    /// Una franja de desenfoque pegada a un borde (superior o inferior) del widget.
    struct EdgeBand {
        /// `true` = borde superior (la rampa crece hacia `y = 0`); `false` = borde inferior.
        top: bool,
        band: ProgressiveBlurBand,
    }

    impl EdgeBand {
        fn rect(&self, w: f32, total_h: f32) -> gtk4::graphene::Rect {
            let y = if self.top { 0.0 } else { total_h - self.band.band_h };
            gtk4::graphene::Rect::new(0.0, y, w, self.band.band_h)
        }

        /// Gradiente desde el borde exterior (máximo efecto) hacia el interior (nítido).
        fn gradient(&self, total_h: f32) -> (gtk4::graphene::Point, gtk4::graphene::Point) {
            if self.top {
                (
                    gtk4::graphene::Point::new(0.0, 0.0),
                    gtk4::graphene::Point::new(0.0, self.band.band_h),
                )
            } else {
                (
                    gtk4::graphene::Point::new(0.0, total_h),
                    gtk4::graphene::Point::new(0.0, total_h - self.band.band_h),
                )
            }
        }

        /// Región de origen del blur: la franja más un margen hacia el interior para que el
        /// desenfoque no muestree vacío en el borde interno.
        fn source_rect(&self, w: f32, total_h: f32, blur_radius: f32) -> gtk4::graphene::Rect {
            let extra = blur_radius * 2.2;
            let h = (self.band.band_h + extra).min(total_h);
            let y = if self.top { 0.0 } else { total_h - h };
            gtk4::graphene::Rect::new(0.0, y, w, h)
        }
    }

    fn append_masked_blur_stage(
        snapshot: &gtk4::Snapshot,
        content_node: &gtk4::gsk::RenderNode,
        edge: &EdgeBand,
        w: f32,
        total_h: f32,
        blur_radius: f32,
        stops: &[gtk4::gsk::ColorStop],
    ) {
        let band_rect = edge.rect(w, total_h);
        let (grad_start, grad_end) = edge.gradient(total_h);
        let src_rect = edge.source_rect(w, total_h, blur_radius);

        snapshot.push_clip(&band_rect);
        snapshot.push_mask(gtk4::gsk::MaskMode::Alpha);
        snapshot.append_linear_gradient(&band_rect, &grad_start, &grad_end, stops);
        snapshot.pop();
        if blur_radius > 0.1 {
            snapshot.push_blur(blur_radius as f64);
            snapshot.push_clip(&src_rect);
            snapshot.append_node(content_node);
            snapshot.pop();
            snapshot.pop();
        } else {
            snapshot.append_node(content_node);
        }
        snapshot.pop();
        snapshot.pop();
    }

    fn white(a: f32) -> gdk::RGBA {
        gdk::RGBA::new(1.0, 1.0, 1.0, a)
    }

    /// Desenfoque lineal progresivo en 4 niveles (nítido → suave → medio → profundo hacia el borde).
    fn append_progressive_band(
        snapshot: &gtk4::Snapshot,
        content_node: &gtk4::gsk::RenderNode,
        edge: &EdgeBand,
        w: f32,
        total_h: f32,
        max_r: f32,
        strength: f32,
    ) {
        use gtk4::gsk::ColorStop;
        let effective_max_r = max_r * (0.35 + 0.65 * strength);
        let [r_light, r_mid, r_deep] = progressive_blur_radii(effective_max_r);
        let (s0, s1, s2) = (edge.band.s0, edge.band.s1, edge.band.s2);

        // En transición (0 < strength < 1), conservar el contenido nítido base debajo de la
        // franja desenfocada para un fundido completamente suave.
        let fading = strength < 0.999;
        if fading {
            snapshot.push_clip(&edge.rect(w, total_h));
            snapshot.append_node(content_node);
            snapshot.pop();
            snapshot.push_opacity(strength as f64);
        }

        let sharp = [
            ColorStop::new(0.0, white(0.0)),
            ColorStop::new(s1, white(0.0)),
            ColorStop::new(s2, white(0.55)),
            ColorStop::new(1.0, white(1.0)),
        ];
        append_masked_blur_stage(snapshot, content_node, edge, w, total_h, 0.0, &sharp);

        let light = [
            ColorStop::new(0.0, white(0.0)),
            ColorStop::new(s0, white(0.0)),
            ColorStop::new(s1, white(0.60)),
            ColorStop::new(s2, white(0.92)),
            ColorStop::new(1.0, white(0.0)),
        ];
        append_masked_blur_stage(snapshot, content_node, edge, w, total_h, r_light, &light);

        let mid = [
            ColorStop::new(0.0, white(0.25)),
            ColorStop::new(s0, white(0.65)),
            ColorStop::new(s1, white(0.95)),
            ColorStop::new(s2, white(0.0)),
            ColorStop::new(1.0, white(0.0)),
        ];
        append_masked_blur_stage(snapshot, content_node, edge, w, total_h, r_mid, &mid);

        let deep = [
            ColorStop::new(0.0, white(1.0)),
            ColorStop::new(s0, white(0.96)),
            ColorStop::new(s1, white(0.0)),
            ColorStop::new(1.0, white(0.0)),
        ];
        append_masked_blur_stage(snapshot, content_node, edge, w, total_h, r_deep, &deep);

        if fading {
            snapshot.pop();
        }
    }

    /// Lo que hay en la franja de arriba, en una imagen a los píxeles de la pantalla (`plain`), y esa imagen
    /// desenfocada. La barra y sus cápsulas parten de ella: dibujar el contenido para cada una sale caro si
    /// dentro hay una foto grande, y el desenfoque de GTK se aclara junto a los bordes de la ventana.
    struct Strip {
        plain: gtk4::gsk::RenderNode,
        blurred: gtk4::gsk::RenderNode,
    }

    fn capture_strip(obj: &super::FrostedHeaderOverlay, node: &gtk4::gsk::RenderNode, w: f32, height: f32, blur_radius: f32) -> Option<Strip> {
        use gtk4::cairo;
        use gtk4::graphene::{Point, Rect};
        let native = obj.native()?;
        let scale = native.surface()?.scale();
        let at = obj.compute_point(native.upcast_ref::<gtk4::Widget>(), &Point::new(0.0, 0.0))?;
        let (tx, ty) = native.surface_transform();
        // Alineada a los píxeles, también con escalas fraccionarias.
        let part = |v: f64| (v * scale).rem_euclid(1.0);
        let (fx, fy) = (part(f64::from(at.x()) + tx), part(f64::from(at.y()) + ty));
        let (pw, ph) = ((f64::from(w) * scale + fx).ceil() as i32, (f64::from(height) * scale + fy).ceil() as i32);
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, pw, ph).ok()?;
        {
            let cr = cairo::Context::new(&surface).ok()?;
            cr.translate(fx, fy);
            cr.scale(scale, scale);
            node.draw(&cr);
        }
        surface.flush();
        // En este formato las filas van seguidas, sin relleno.
        let pixels = surface.data().ok()?.to_vec();
        let (pw, ph) = (pw as usize, ph as usize);
        // El radio de GTK son dos desviaciones típicas.
        let (soft, sw, sh) = crate::toolbar_glass::soften(&pixels, pw, ph, blur_radius * 0.5 * scale as f32);
        let to_node = |pixels: Vec<u8>, w: usize, h: usize, zoom: f64| {
            let texture = gdk::MemoryTexture::new(
                w as i32,
                h as i32,
                gdk::MemoryFormat::B8g8r8a8Premultiplied,
                &glib::Bytes::from_owned(pixels),
                w * 4,
            );
            let size = |v: usize| (v as f64 * zoom / scale) as f32;
            let rect = Rect::new((-fx / scale) as f32, (-fy / scale) as f32, size(w), size(h));
            gtk4::gsk::TextureNode::new(&texture, &rect).upcast()
        };
        Some(Strip { plain: to_node(pixels, pw, ph, 1.0), blurred: to_node(soft, sw, sh, 4.0) })
    }

    /// Desenfoque parejo (mismo radio en toda la franja) con borde recto, estilo Finder Tahoe.
    fn append_uniform_band(
        snapshot: &gtk4::Snapshot,
        content_node: &gtk4::gsk::RenderNode,
        edge: &EdgeBand,
        w: f32,
        total_h: f32,
        blur_radius: f32,
    ) {
        snapshot.push_clip(&edge.rect(w, total_h));
        snapshot.push_blur(blur_radius as f64);
        snapshot.push_clip(&edge.source_rect(w, total_h, blur_radius));
        snapshot.append_node(content_node);
        snapshot.pop();
        snapshot.pop();
        snapshot.pop();
    }

    /// Contenido opaco hasta `start` que se desvanece hasta `end`.
    fn append_bottom_fade(
        snapshot: &gtk4::Snapshot,
        content_node: &gtk4::gsk::RenderNode,
        (start, end): (f32, f32),
        w: f32,
    ) {
        use gtk4::graphene::{Point, Rect};
        use gtk4::gsk::ColorStop;
        snapshot.push_clip(&Rect::new(0.0, 0.0, w, start));
        snapshot.append_node(content_node);
        snapshot.pop();
        if end - start < 0.5 {
            return;
        }
        let band = Rect::new(0.0, start, w, end - start);
        let stops = [
            ColorStop::new(0.0, white(1.0)),
            ColorStop::new(0.5, white(0.25)),
            ColorStop::new(1.0, white(0.0)),
        ];
        snapshot.push_clip(&band);
        snapshot.push_mask(gtk4::gsk::MaskMode::Alpha);
        snapshot.append_linear_gradient(&band, &Point::new(0.0, start), &Point::new(0.0, end), &stops);
        snapshot.pop();
        snapshot.append_node(content_node);
        snapshot.pop();
        snapshot.pop();
    }

    /// Contenido invisible en `y = 0` y opaco a partir de `end`.
    fn append_top_fade(snapshot: &gtk4::Snapshot, content_node: &gtk4::gsk::RenderNode, end: f32, w: f32, h: f32) {
        use gtk4::graphene::{Point, Rect};
        use gtk4::gsk::ColorStop;
        let stops = [ColorStop::new(0.0, white(0.0)), ColorStop::new((end / h).min(1.0), white(1.0))];
        snapshot.push_mask(gtk4::gsk::MaskMode::Alpha);
        snapshot.append_linear_gradient(&Rect::new(0.0, 0.0, w, h), &Point::new(0.0, 0.0), &Point::new(0.0, h), &stops);
        snapshot.pop();
        snapshot.append_node(content_node);
        snapshot.pop();
    }

    /// Busca el `ScrolledWindow` que hay bajo el centro del contenido y devuelve
    /// `(intensidad de scroll desde arriba [0..1], ¿queda contenido por debajo del borde inferior?)`.
    fn content_scroll_edges(obj: &super::FrostedHeaderOverlay, content: &gtk4::Widget) -> (f32, bool) {
        let (w, h) = (content.width() as f64, content.height() as f64);
        let mut cur = content.pick(w * 0.5, h * 0.5, gtk4::PickFlags::DEFAULT);
        while let Some(wd) = cur {
            if let Some(sw) = wd.downcast_ref::<gtk4::ScrolledWindow>() {
                let adj = sw.vadjustment();
                let top = scroll_frost_strength(adj.value(), CONTENT_HAIRLINE_RAMP_PX);
                let below = adj.upper() - adj.value() - adj.page_size() > 0.5;
                return (top, below);
            }
            if wd.as_ptr() == obj.upcast_ref::<gtk4::Widget>().as_ptr() {
                break;
            }
            cur = wd.parent();
        }
        (0.0, false)
    }

    fn natural_height(widget: &gtk4::Widget, w: i32, max_h: i32) -> i32 {
        if !widget.is_visible() {
            return 0;
        }
        let (_, nat_h, _, _) = widget.measure(gtk4::Orientation::Vertical, w.max(1));
        nat_h.clamp(0, max_h)
    }

    fn notify_height(last: &Cell<i32>, cb: &RefCell<Option<HeightChangedCb>>, next: i32) {
        if last.replace(next) != next {
            if let Some(cb) = cb.borrow().clone() {
                glib::idle_add_local_once(move || cb(next));
            }
        }
    }

    impl WidgetImpl for FrostedHeaderOverlay {
        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let measure_of = |w: &Option<gtk4::Widget>| -> (i32, i32) {
                w.as_ref()
                    .map(|c| {
                        let (mn, nt, _, _) = c.measure(orientation, for_size);
                        (mn, nt)
                    })
                    .unwrap_or((0, 0))
            };
            let (c_min, c_nat) = measure_of(&self.content.borrow());
            let (h_min, h_nat) = measure_of(&self.header.borrow());
            let (f_min, f_nat) = measure_of(&self.footer.borrow());

            for veil in [&self.veil, &self.footer_veil] {
                if let Some(v) = veil.borrow().as_ref() {
                    let _ = v.measure(orientation, for_size);
                }
            }

            if orientation == gtk4::Orientation::Vertical {
                // Cabecera y pie flotan sobre el contenido, pero ambos deben caber a la vez.
                (c_min.max(h_min + f_min), c_nat.max(h_nat + f_nat), -1, -1)
            } else {
                (c_min.max(h_min).max(f_min), c_nat.max(h_nat).max(f_nat), -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let w = width.max(0);
            let h = height.max(0);
            let feather = if self.uniform.get() {
                0
            } else {
                self.feather_below.get().round() as i32
            };

            if let Some(content) = self.content.borrow().as_ref() {
                content.allocate(w, h, baseline, None);
            }

            let mut header_h = 0;
            if let Some(header) = self.header.borrow().as_ref() {
                header_h = natural_height(header, w, h);
                header.allocate(w, header_h, baseline, None);
                notify_height(&self.last_header_h, &self.on_header_height, header_h);
            }

            if let Some(veil) = self.veil.borrow().as_ref() {
                let veil_h = if header_h > 0 { (header_h + feather).clamp(0, h) } else { 0 };
                veil.allocate(w, veil_h, baseline, None);
            }

            let mut footer_h = 0;
            if let Some(footer) = self.footer.borrow().as_ref() {
                footer_h = natural_height(footer, w, (h - header_h).max(0));
                let t = gtk4::gsk::Transform::new()
                    .translate(&gtk4::graphene::Point::new(0.0, (h - footer_h) as f32));
                footer.allocate(w, footer_h, -1, Some(t));
                notify_height(&self.last_footer_h, &self.on_footer_height, footer_h);
            }

            if let Some(veil) = self.footer_veil.borrow().as_ref() {
                let veil_h = if footer_h > 0 { (footer_h + feather).clamp(0, h) } else { 0 };
                let t = gtk4::gsk::Transform::new()
                    .translate(&gtk4::graphene::Point::new(0.0, (h - veil_h) as f32));
                veil.allocate(w, veil_h, -1, Some(t));
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let w = obj.width() as f32;
            let h = obj.height() as f32;
            if w <= 1.0 || h <= 1.0 {
                return;
            }
            let radius = self
                .top_squircle
                .borrow()
                .as_ref()
                .map_or(0.0, |f| f(w))
                .min(w * 0.5)
                .min(if self.squircle_bottom.get() { h * 0.5 } else { h });
            if radius <= 0.5 {
                self.snapshot_layers(snapshot, w, h);
                return;
            }
            // Máscara alfa con las esquinas superiores squircle (las inferiores, sólo si se pide).
            let bottom = self.squircle_bottom.get();
            snapshot.push_mask(gtk4::gsk::MaskMode::Alpha);
            let cr = snapshot.append_cairo(&gtk4::graphene::Rect::new(0.0, 0.0, w, h));
            crate::icon_selection::squircle_path_4corners(
                &cr,
                0.0,
                0.0,
                f64::from(w),
                f64::from(h),
                f64::from(radius),
                true,
                true,
                bottom,
                bottom,
            );
            cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
            let _ = cr.fill();
            drop(cr);
            snapshot.pop();
            self.snapshot_layers(snapshot, w, h);
            snapshot.pop();
        }
    }

    impl FrostedHeaderOverlay {
        /// Dibuja el contenido; en una barra de cristal, ya desvanecido por abajo y, sin velo, por arriba.
        fn snapshot_content(&self, content: &gtk4::Widget, snapshot: &gtk4::Snapshot, w: f32, h: f32) {
            let obj = self.obj();
            if !self.glass_fade.get() {
                obj.snapshot_child(content, snapshot);
                return;
            }
            let content_snap = gtk4::Snapshot::new();
            obj.snapshot_child(content, &content_snap);
            if let Some(node) = content_snap.to_node() {
                let remaining = content
                    .downcast_ref::<gtk4::ScrolledWindow>()
                    .map(|sw| sw.vadjustment())
                    .map_or(0.0, |a| a.upper() - a.value() - a.page_size());
                let range = glass_bottom_fade_range(h, remaining as f32, self.bottom_fade.get());
                let top = if self.clear_top.get() {
                    (self.last_header_h.get() as f32 + self.feather_below.get()) * self.effect_strength.get()
                } else {
                    0.0
                };
                if top < 0.5 {
                    append_bottom_fade(snapshot, &node, range, w);
                    return;
                }
                let faded = gtk4::Snapshot::new();
                append_bottom_fade(&faded, &node, range, w);
                if let Some(node) = faded.to_node() {
                    append_top_fade(snapshot, &node, top, w, h);
                }
            }
        }

        /// Dónde van los controles con fondo esmerilado propio (`add_backdrop`).
        fn backdrop_rects(&self) -> Vec<gtk4::gsk::RoundedRect> {
            let obj = self.obj();
            self.backdrops
                .borrow()
                .iter()
                .filter_map(|(weak, radius)| {
                    let wd = weak.upgrade().filter(|wd| wd.is_visible() && wd.is_mapped())?;
                    let rect = wd.compute_bounds(&*obj)?;
                    if rect.width() < 1.0 || rect.height() < 1.0 {
                        return None;
                    }
                    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5).max(0.0);
                    let corner = gtk4::graphene::Size::new(r, r);
                    Some(gtk4::gsk::RoundedRect::new(rect, corner, corner, corner, corner))
                })
                .collect()
        }

        /// Rehace el cristal de las cápsulas de la cabecera con el contenido, aún sin desenfocar ni
        /// velar, que tienen debajo.
        fn refresh_glasses(&self, content: Option<&gtk4::gsk::RenderNode>) {
            let obj = self.obj();
            self.glasses.borrow_mut().retain(|(weak, slot, radius)| {
                let Some(pill) = weak.upgrade().filter(|p| obj.is_header_descendant(p)) else {
                    slot.unplug();
                    return false;
                };
                if !pill.is_mapped() {
                    return true;
                }
                match content {
                    // Dentro de nuestro propio `snapshot` esto no pide otro fotograma: solo evita que
                    // la cabecera reutilice el dibujo anterior de la cápsula.
                    Some(node) if slot.refract(&pill, radius(pill_height(&pill)), obj.upcast_ref(), node, HEADER_VEIL_ALPHA) => {
                        pill.queue_draw()
                    }
                    Some(_) => {}
                    None => slot.unplug(),
                }
                true
            });
        }

        fn snapshot_layers(&self, snapshot: &gtk4::Snapshot, w: f32, h: f32) {
            let obj = self.obj();

            let visible_height = |slot: &RefCell<Option<gtk4::Widget>>| {
                slot.borrow()
                    .as_ref()
                    .filter(|wd| wd.is_visible())
                    .map(|wd| wd.height() as f32)
                    .unwrap_or(0.0)
            };
            let header_h = visible_height(&self.header);
            // `height()` excluye relleno, borde y márgenes CSS: con un pie con `padding` el filete
            // y la banda de desenfoque caían a media barra. Se usa la altura asignada en
            // `size_allocate`, que lo incluye todo.
            let footer_h = if visible_height(&self.footer) > 0.0 {
                self.last_footer_h.get() as f32
            } else {
                0.0
            };

            let max_r = self.max_blur_radius.get();
            let strength = self.effect_strength.get().clamp(0.0, 1.0);
            let reduce = malus_de_common::config::load_reduce_transparency();
            let uniform = self.uniform.get();
            let feather = if uniform { 0.0 } else { self.feather_below.get() };
            let effects_on = !reduce && max_r > 0.5;

            let top = (effects_on && strength > 0.001)
                .then(|| compute_progressive_blur_band(header_h, feather, h))
                .flatten()
                .map(|band| EdgeBand { top: true, band });
            // El pie siempre está activo: el contenido llega hasta él en reposo.
            let bottom = effects_on
                .then(|| compute_progressive_blur_band(footer_h, feather, h))
                .flatten()
                .filter(|b| b.band_h + top.as_ref().map_or(0.0, |t| t.band.band_h) <= h)
                .map(|band| EdgeBand { top: false, band });

            let has_backdrops =
                effects_on && !(self.backdrops.borrow().is_empty() && self.glasses.borrow().is_empty());
            let mut backdrop_source: Option<gtk4::gsk::RenderNode> = None;
            // Sin velo que lo tape, lo que pasa bajo el buscador se quita: solo queda su copia desenfocada.
            let clear_top = self.clear_top.get();
            let holes = if clear_top && strength > 0.001 { self.backdrop_rects() } else { Vec::new() };
            if !holes.is_empty() {
                snapshot.push_mask(gtk4::gsk::MaskMode::InvertedAlpha);
                for hole in &holes {
                    snapshot.push_rounded_clip(hole);
                    snapshot.append_color(&white(1.0), &hole.bounds());
                    snapshot.pop();
                }
                snapshot.pop();
            }
            if let Some(content) = self.content.borrow().clone() {
                if top.is_none() && bottom.is_none() && !has_backdrops {
                    self.snapshot_content(&content, snapshot, w, h);
                } else if top.is_none() && bottom.is_none() {
                    let content_snap = gtk4::Snapshot::new();
                    self.snapshot_content(&content, &content_snap, w, h);
                    if let Some(node) = content_snap.to_node() {
                        snapshot.append_node(&node);
                        backdrop_source = Some(node);
                    }
                } else {
                    let content_snap = gtk4::Snapshot::new();
                    self.snapshot_content(&content, &content_snap, w, h);
                    if let Some(node) = content_snap.to_node() {
                        let r_uniform = (max_r * UNIFORM_BLUR_FACTOR).max(2.0);
                        // Los controles con fondo propio desenfocan más y necesitan ver más allá.
                        let reach = if self.backdrops.borrow().is_empty() { r_uniform } else { max_r } * 2.2;
                        let strip = top.as_ref().filter(|_| uniform).and_then(|t| {
                            let below = reach.max(crate::toolbar_glass::MARGIN);
                            capture_strip(&obj, &node, w, (t.band.band_h + below).min(h), r_uniform)
                        });
                        if has_backdrops {
                            backdrop_source = Some(strip.as_ref().map_or_else(|| node.clone(), |s| s.plain.clone()));
                        }
                        // Zona central 100% nítida (ruta rápida).
                        let y0 = top.as_ref().map_or(0.0, |t| t.band.band_h);
                        let y1 = h - bottom.as_ref().map_or(0.0, |b| b.band.band_h);
                        if y1 > y0 {
                            snapshot.push_clip(&gtk4::graphene::Rect::new(0.0, y0, w, y1 - y0));
                            snapshot.append_node(&node);
                            snapshot.pop();
                        }
                        if uniform {
                            if let (Some(edge), Some(strip)) = (&top, &strip) {
                                snapshot.push_clip(&edge.rect(w, h));
                                snapshot.append_node(&strip.blurred);
                                snapshot.pop();
                            }
                            for edge in top.iter().filter(|_| strip.is_none()).chain(bottom.iter()) {
                                append_uniform_band(snapshot, &node, edge, w, h, r_uniform);
                            }
                        } else {
                            if let Some(ref edge) = top {
                                append_progressive_band(snapshot, &node, edge, w, h, max_r, strength);
                            }
                            if let Some(ref edge) = bottom {
                                append_progressive_band(snapshot, &node, edge, w, h, max_r, 1.0);
                            }
                        }
                    }
                }
            }

            if !holes.is_empty() {
                snapshot.pop();
            }

            // Velos lineales de transparencia (interior) a opacidad (borde) en el color del tema.
            if let Some(veil) = self.veil.borrow().as_ref().filter(|_| !clear_top) {
                if header_h > 1.0 && strength > 0.001 {
                    if reduce && uniform {
                        // «Reducir transparencia»: sin desenfoque, el velo dejaría leer lo de debajo.
                        if let Some(rect) = veil.compute_bounds(&*obj) {
                            use crate::toolbar_glass::{is_dark, view_background};
                            let bar = obj.upcast_ref();
                            let (r, g, b) = view_background(bar, is_dark(bar));
                            snapshot.append_color(&gdk::RGBA::new(r as f32, g as f32, b as f32, 1.0), &rect);
                        }
                    } else if strength < 0.999 {
                        snapshot.push_opacity(strength as f64);
                        obj.snapshot_child(veil, snapshot);
                        snapshot.pop();
                    } else {
                        obj.snapshot_child(veil, snapshot);
                    }
                }
            }
            if let Some(veil) = self.footer_veil.borrow().as_ref() {
                if footer_h > 1.0 {
                    obj.snapshot_child(veil, snapshot);
                }
            }

            // Fondo esmerilado propio de ciertos controles de la cabecera (p. ej. el buscador de
            // la barra lateral): desenfoque parejo del contenido que pasa justo por debajo.
            if let Some(ref node) = backdrop_source {
                // Desenfoque fuerte + velo denso en el color del tema: el texto que pasa por
                // debajo no debe poder leerse. El velo aparece con el scroll (en reposo no hay
                // nada debajo y el control conserva su aspecto normal).
                let r_blur = max_r.max(2.0);
                let fg = obj.color();
                let dark = fg.red() * 0.299 + fg.green() * 0.587 + fg.blue() * 0.114 > 0.5;
                let veil = if dark {
                    gdk::RGBA::new(0.15, 0.15, 0.17, BACKDROP_VEIL_ALPHA * strength)
                } else {
                    gdk::RGBA::new(0.97, 0.97, 0.98, BACKDROP_VEIL_ALPHA * strength)
                };
                for rounded in self.backdrop_rects() {
                    let rect = rounded.bounds();
                    let pad = r_blur * 2.2;
                    let src = gtk4::graphene::Rect::new(
                        rect.x() - pad,
                        rect.y() - pad,
                        rect.width() + pad * 2.0,
                        rect.height() + pad * 2.0,
                    );
                    snapshot.push_rounded_clip(&rounded);
                    snapshot.push_blur(r_blur as f64);
                    snapshot.push_clip(&src);
                    snapshot.append_node(node);
                    snapshot.pop();
                    snapshot.pop();
                    if veil.alpha() > 0.001 && !clear_top {
                        snapshot.append_color(&veil, &rect);
                    }
                    snapshot.pop();
                }
            }

            // En una barra lateral de cristal, detrás está el fondo de la ventana, que aquí no se conoce:
            // allí las cápsulas son un velo.
            self.refresh_glasses(backdrop_source.as_ref().filter(|_| !self.glass_fade.get()));

            // Filetes de separación finos (cabecera abajo, pie arriba), como en Finder.
            // Sólo aparecen cuando hay contenido desplazado por debajo de cada borde.
            if self.hairlines.get() {
                if let Some(content) = self.content.borrow().as_ref() {
                    let (top_k, below) = content_scroll_edges(&obj, content);
                    let fg = obj.color();
                    let line = |a: f32| gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), a);
                    if header_h > 1.0 && top_k > 0.001 {
                        snapshot.append_color(
                            &line(HAIRLINE_ALPHA * top_k),
                            &gtk4::graphene::Rect::new(0.0, header_h, w, 1.0),
                        );
                    }
                    if footer_h > 1.0 && below {
                        snapshot.append_color(
                            &line(HAIRLINE_ALPHA),
                            &gtk4::graphene::Rect::new(0.0, h - footer_h - 1.0, w, 1.0),
                        );
                    }
                }
            }

            if let Some(header) = self.header.borrow().as_ref() {
                obj.snapshot_child(header, snapshot);
            }
            if let Some(footer) = self.footer.borrow().as_ref() {
                obj.snapshot_child(footer, snapshot);
            }
        }
    }
}

glib::wrapper! {
    /// Superpone una cabecera flotante (semáforo/buscador o barra de herramientas) sobre contenido
    /// desplazable aplicando desenfoque lineal progresivo en GPU (menor → mayor hacia arriba)
    /// más un degradado lineal de transparencia a opacidad en el color del tema activo.
    pub struct FrostedHeaderOverlay(ObjectSubclass<imp::FrostedHeaderOverlay>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl FrostedHeaderOverlay {
    pub fn new(
        content: &impl IsA<gtk4::Widget>,
        header: &impl IsA<gtk4::Widget>,
        max_blur_radius: f32,
        feather_below: f32,
        kind: FrostedHeaderKind,
    ) -> Self {
        ensure_frosted_header_css();

        let obj: Self = glib::Object::new();
        obj.set_hexpand(true);
        obj.set_vexpand(true);
        obj.set_overflow(gtk4::Overflow::Hidden);

        let imp = obj.imp();
        imp.max_blur_radius.set(max_blur_radius.max(0.0));
        imp.feather_below.set(feather_below.max(0.0));

        let veil = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        veil.set_can_target(false);
        veil.set_hexpand(true);
        veil.set_vexpand(false);
        veil.add_css_class("malus-frosted-header-veil");
        match kind {
            FrostedHeaderKind::Sidebar => veil.add_css_class("malus-frosted-header-veil-sidebar"),
            FrostedHeaderKind::GlassSidebar => {
                veil.add_css_class("malus-frosted-header-veil-sidebar");
                imp.glass_fade.set(true);
            }
            FrostedHeaderKind::Content => veil.add_css_class("malus-frosted-header-veil-content"),
        }

        let c = content.clone().upcast::<gtk4::Widget>();
        let h = header.clone().upcast::<gtk4::Widget>();
        c.set_parent(&obj);
        veil.set_parent(&obj);
        h.set_parent(&obj);
        *imp.content.borrow_mut() = Some(c);
        *imp.veil.borrow_mut() = Some(veil);
        *imp.header.borrow_mut() = Some(h);

        // En barras laterales (Ajustes y Branches), el fondo y el blur lineal permanecen
        // transparentes hasta que el usuario empieza a hacer scroll.
        if kind != FrostedHeaderKind::Content {
            if let Some(sw) = content.as_ref().downcast_ref::<gtk4::ScrolledWindow>() {
                obj.bind_scrolled_window(sw);
            }
        }

        obj
    }

    /// Vincula la visibilidad del fondo lineal y el desenfoque progresivo al scroll vertical
    /// de `scrolled` (0% cuando `value <= 0.5`, 100% tras desplazar `SIDEBAR_SCROLL_RAMP_PX`).
    pub fn bind_scrolled_window(&self, scrolled: &gtk4::ScrolledWindow) {
        let sync_from_adj = {
            let weak = self.downgrade();
            move |adj: &gtk4::Adjustment| {
                if let Some(overlay) = weak.upgrade() {
                    let next = scroll_frost_strength(adj.value(), SIDEBAR_SCROLL_RAMP_PX);
                    let prev = overlay.imp().effect_strength.get();
                    if (prev - next).abs() > 1e-4 {
                        overlay.imp().effect_strength.set(next);
                        overlay.queue_draw();
                    }
                }
            }
        };

        let initial_adj = scrolled.vadjustment();
        self.imp()
            .effect_strength
            .set(scroll_frost_strength(initial_adj.value(), SIDEBAR_SCROLL_RAMP_PX));
        {
            let sync = sync_from_adj.clone();
            initial_adj.connect_value_changed(move |adj| sync(adj));
        }

        let sync_notify = sync_from_adj;
        scrolled.connect_vadjustment_notify(move |sw| {
            let adj = sw.vadjustment();
            sync_notify(&adj);
            let sync = sync_notify.clone();
            adj.connect_value_changed(move |a| sync(a));
        });
    }

    /// Pone el fondo como toca al desplazamiento de `scrolled`, ya vinculada: al cambiar de página.
    pub fn sync_to(&self, scrolled: &gtk4::ScrolledWindow) {
        self.imp().effect_strength.set(scroll_frost_strength(scrolled.vadjustment().value(), SIDEBAR_SCROLL_RAMP_PX));
        self.queue_draw();
    }

    /// Da a `widget` (un control dentro de la cabecera, como un buscador) un fondo esmerilado propio:
    /// el contenido que se desplaza por debajo se ve desenfocado dentro de sus límites, recortado
    /// con esquinas de radio `corner_radius`. El control dibuja encima su relleno translúcido.
    pub fn add_backdrop(&self, widget: &impl IsA<gtk4::Widget>, corner_radius: f32) {
        self.imp()
            .backdrops
            .borrow_mut()
            .push((widget.upcast_ref::<gtk4::Widget>().downgrade(), corner_radius.max(0.0)));
        self.queue_draw();
    }

    /// `widget` está en la cabecera de esta barra, y no en su contenido.
    fn is_header_descendant(&self, widget: &gtk4::Widget) -> bool {
        self.imp().header.borrow().as_ref().is_some_and(|h| widget == h || widget.is_ancestor(h))
    }

    /// Si `widget` está en la cabecera de una barra, esta rellena `slot` con el cristal de lo que pasa
    /// por debajo. Llamar cada vez que se muestra: las cápsulas cambian de sitio al personalizarla.
    pub fn plug_glass(widget: &impl IsA<gtk4::Widget>, slot: &Rc<GlassSlot>, radius: fn(f64) -> f64) {
        let widget = widget.upcast_ref::<gtk4::Widget>();
        let mut parent = widget.parent();
        while let Some(p) = parent {
            if let Some(bar) = p.downcast_ref::<Self>().filter(|b| b.is_header_descendant(widget)) {
                let mut glasses = bar.imp().glasses.borrow_mut();
                if !glasses.iter().any(|(_, s, _)| Rc::ptr_eq(s, slot)) {
                    glasses.push((widget.downgrade(), slot.clone(), radius));
                    bar.queue_draw();
                }
                return;
            }
            parent = p.parent();
        }
    }

    /// Añade un pie flotante (barra de estado, ruta…) anclado abajo: el contenido se desplaza por
    /// debajo con el mismo desenfoque progresivo y velo, en espejo respecto a la cabecera.
    pub fn set_footer(&self, footer: &impl IsA<gtk4::Widget>) {
        let imp = self.imp();
        if let Some(old) = imp.footer.borrow_mut().take() {
            old.unparent();
        }
        if imp.footer_veil.borrow().is_none() {
            let veil = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            veil.set_can_target(false);
            veil.add_css_class("malus-frosted-header-veil");
            veil.add_css_class("malus-frosted-footer-veil-content");
            if imp.uniform.get() {
                veil.add_css_class("malus-frosted-veil-uniform");
            }
            // Insertar el velo justo antes de la cabecera para respetar el orden de pintado.
            let before = imp.header.borrow().clone();
            veil.insert_before(self, before.as_ref());
            *imp.footer_veil.borrow_mut() = Some(veil);
        }
        let f = footer.clone().upcast::<gtk4::Widget>();
        f.set_parent(self);
        *imp.footer.borrow_mut() = Some(f);
        self.queue_resize();
    }

    /// Cambia de desenfoque lineal progresivo a desenfoque **parejo** con velo uniforme y borde
    /// recto (barra de herramientas y barra de estado de Finder en macOS Tahoe).
    pub fn set_uniform(&self, enabled: bool) {
        let imp = self.imp();
        imp.uniform.set(enabled);
        for veil in [&imp.veil, &imp.footer_veil] {
            if let Some(v) = veil.borrow().as_ref() {
                if enabled {
                    v.add_css_class("malus-frosted-veil-uniform");
                } else {
                    v.remove_css_class("malus-frosted-veil-uniform");
                }
            }
        }
        self.queue_resize();
    }

    /// Recorta todo el widget (contenido, desenfoque, velo y cabecera) con esquinas superiores
    /// squircle (`n = 4.2`) de radio `radius_for_width(ancho)`, para encajar en superficies
    /// redondeadas como las burbujas del Dock.
    pub fn set_top_squircle_radius<F: Fn(f32) -> f32 + 'static>(&self, radius_for_width: F) {
        *self.imp().top_squircle.borrow_mut() = Some(Box::new(radius_for_width));
        self.queue_draw();
    }

    /// Con `enabled`, el recorte de `set_top_squircle_radius` redondea también las esquinas
    /// inferiores (widget a ras de una superficie redondeada por abajo).
    pub fn set_bottom_squircle(&self, enabled: bool) {
        self.imp().squircle_bottom.set(enabled);
        self.queue_draw();
    }

    /// Alto del desvanecido de abajo en una barra de cristal, si el contenido es más grande que unas filas.
    pub fn set_bottom_fade(&self, height: f32) {
        self.imp().bottom_fade.set(height.max(0.0));
        self.queue_draw();
    }

    /// En una barra de cristal, cambia el velo de arriba por un desvanecido como el de abajo: el cristal
    /// conserva su tono, sea cual sea el fondo.
    pub fn set_clear_top(&self, enabled: bool) {
        self.imp().clear_top.set(enabled);
        self.queue_draw();
    }

    /// Dibuja filetes de 1 px bajo la cabecera y sobre el pie (separadores estilo Finder) cuando
    /// hay contenido desplazado por debajo de cada uno.
    pub fn set_hairlines(&self, enabled: bool) {
        self.imp().hairlines.set(enabled);
        self.queue_draw();
    }

    /// Registra un callback invocado cuando cambia la altura asignada al pie flotante
    /// (útil para sincronizar el margen inferior del contenido desplazable).
    pub fn connect_footer_height_changed<F: Fn(i32) + 'static>(&self, cb: F) {
        let imp = self.imp();
        let cb: Rc<dyn Fn(i32)> = Rc::new(cb);
        *imp.on_footer_height.borrow_mut() = Some(cb.clone());
        let cur = imp.last_footer_h.get();
        if cur > 0 {
            glib::idle_add_local_once(move || cb(cur));
        }
    }

    /// Registra un callback invocado cuando cambia la altura asignada a la cabecera flotante
    /// (útil para sincronizar el margen superior del contenido desplazable).
    pub fn connect_header_height_changed<F: Fn(i32) + 'static>(&self, cb: F) {
        let imp = self.imp();
        let cb: Rc<dyn Fn(i32)> = Rc::new(cb);
        *imp.on_header_height.borrow_mut() = Some(cb.clone());
        let cur = imp.last_header_h.get();
        if cur > 0 {
            glib::idle_add_local_once(move || cb(cur));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bottom_range(total_h: f32, remaining: f32) -> (f32, f32) {
        glass_bottom_fade_range(total_h, remaining, GLASS_FADE_PX)
    }

    #[test]
    fn progressive_blur_band_and_radii_increase_monotonically() {
        assert_eq!(compute_progressive_blur_band(0.0, 5.0, 600.0), None);
        assert_eq!(compute_progressive_blur_band(48.0, 5.0, 1.0), None);

        let band = compute_progressive_blur_band(48.0, 5.0, 700.0).expect("band válida");
        assert!((band.band_h - 53.0).abs() < 1e-4);
        assert!(0.0 < band.s0 && band.s0 < band.s1 && band.s1 < band.s2 && band.s2 < 1.0);

        let [r1, r2, r3] = progressive_blur_radii(24.0);
        assert!(r1 > 0.0 && r1 < r2 && r2 < r3);
        assert!((r3 - 24.0).abs() < 1e-4);

        let short = compute_progressive_blur_band(94.0, 5.0, 60.0).expect("band acotada");
        assert!((short.band_h - 60.0).abs() < 1e-4);

        assert!(FROSTED_HEADER_CSS.contains("@window_bg_color"));
        assert!(FROSTED_HEADER_CSS.contains("@view_bg_color"));

        assert_eq!(scroll_frost_strength(0.0, 20.0), 0.0);
        assert_eq!(scroll_frost_strength(0.5, 20.0), 0.0);
        assert!(scroll_frost_strength(10.5, 20.0) > 0.45 && scroll_frost_strength(10.5, 20.0) < 0.55);
        assert_eq!(scroll_frost_strength(25.0, 20.0), 1.0);
    }

    #[test]
    fn glass_fade_keeps_text_off_the_bottom_rim_and_spares_the_last_row() {
        assert_eq!(bottom_range(600.0, 300.0), (582.0, 598.0));
        assert_eq!(bottom_range(600.0, 5.0), (593.0, 598.0));
        // Final de la lista, o lista que cabe entera: sin desvanecido.
        assert_eq!(bottom_range(600.0, 0.0), (598.0, 598.0));
    }
}

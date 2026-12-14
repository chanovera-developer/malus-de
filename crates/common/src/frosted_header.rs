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

/// Tipo de superficie para adaptar el degradado lineal al color exacto del tema GTK/Adwaita.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrostedHeaderKind {
    /// Barra lateral translúcida (`@window_bg_color`, degradado transparente → opaco hacia el borde superior).
    Sidebar,
    /// Barra de herramientas sobre área de contenido (`@view_bg_color`, degradado transparente → opaco hacia arriba).
    Content,
}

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
            provider.load_from_string(FROSTED_HEADER_CSS);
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

const SIDEBAR_SCROLL_RAMP_PX: f64 = 20.0;

mod imp {
    use super::*;

    type HeightChangedCb = Rc<dyn Fn(i32)>;

    pub struct FrostedHeaderOverlay {
        pub content: RefCell<Option<gtk4::Widget>>,
        pub veil: RefCell<Option<gtk4::Box>>,
        pub header: RefCell<Option<gtk4::Widget>>,
        pub max_blur_radius: Cell<f32>,
        pub feather_below: Cell<f32>,
        pub effect_strength: Cell<f32>,
        pub last_header_h: Cell<i32>,
        pub on_header_height: RefCell<Option<HeightChangedCb>>,
    }

    impl Default for FrostedHeaderOverlay {
        fn default() -> Self {
            Self {
                content: RefCell::new(None),
                veil: RefCell::new(None),
                header: RefCell::new(None),
                max_blur_radius: Cell::new(24.0),
                feather_below: Cell::new(5.0),
                effect_strength: Cell::new(1.0),
                last_header_h: Cell::new(0),
                on_header_height: RefCell::new(None),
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
            if let Some(header) = self.header.borrow_mut().take() {
                header.unparent();
            }
            if let Some(veil) = self.veil.borrow_mut().take() {
                veil.unparent();
            }
            if let Some(content) = self.content.borrow_mut().take() {
                content.unparent();
            }
        }
    }

    fn append_masked_blur_stage(
        snapshot: &gtk4::Snapshot,
        content_node: &gtk4::gsk::RenderNode,
        w: f32,
        total_h: f32,
        band_h: f32,
        blur_radius: f32,
        stops: &[gtk4::gsk::ColorStop],
    ) {
        let band_rect = gtk4::graphene::Rect::new(0.0, 0.0, w, band_h);
        let grad_start = gtk4::graphene::Point::new(0.0, 0.0);
        let grad_end = gtk4::graphene::Point::new(0.0, band_h);
        let src_rect =
            gtk4::graphene::Rect::new(0.0, 0.0, w, (band_h + blur_radius * 2.2).min(total_h));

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

    impl WidgetImpl for FrostedHeaderOverlay {
        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (c_min, c_nat) = self
                .content
                .borrow()
                .as_ref()
                .map(|c| {
                    let (mn, nt, _, _) = c.measure(orientation, for_size);
                    (mn, nt)
                })
                .unwrap_or((0, 0));

            if let Some(veil) = self.veil.borrow().as_ref() {
                let _ = veil.measure(orientation, for_size);
            }

            let (h_min, h_nat) = self
                .header
                .borrow()
                .as_ref()
                .map(|h| {
                    let (mn, nt, _, _) = h.measure(orientation, for_size);
                    (mn, nt)
                })
                .unwrap_or((0, 0));

            (c_min.max(h_min), c_nat.max(h_nat), -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let w = width.max(0);
            let h = height.max(0);

            if let Some(content) = self.content.borrow().as_ref() {
                content.allocate(w, h, baseline, None);
            }

            let mut header_h = 0;
            if let Some(header) = self.header.borrow().as_ref() {
                let (_, nat_h, _, _) = header.measure(gtk4::Orientation::Vertical, w.max(1));
                header_h = nat_h.clamp(0, h);
                header.allocate(w, header_h, baseline, None);

                if self.last_header_h.replace(header_h) != header_h {
                    if let Some(cb) = self.on_header_height.borrow().clone() {
                        glib::idle_add_local_once(move || cb(header_h));
                    }
                }
            }

            if let Some(veil) = self.veil.borrow().as_ref() {
                let veil_h = if header_h > 0 {
                    (header_h + self.feather_below.get().round() as i32).clamp(0, h)
                } else {
                    0
                };
                veil.allocate(w, veil_h, baseline, None);
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let w = obj.width() as f32;
            let h = obj.height() as f32;
            if w <= 1.0 || h <= 1.0 {
                return;
            }

            let content_opt = self.content.borrow().clone();
            let veil_opt = self.veil.borrow().clone();
            let header_opt = self.header.borrow().clone();
            let header_h = header_opt
                .as_ref()
                .filter(|hw| hw.is_visible())
                .map(|hw| hw.height() as f32)
                .unwrap_or(0.0);

            let max_r = self.max_blur_radius.get();
            let strength = self.effect_strength.get().clamp(0.0, 1.0);
            let reduce = crate::config::load_reduce_transparency();
            let band = if !reduce && max_r > 0.5 && strength > 0.001 {
                compute_progressive_blur_band(header_h, self.feather_below.get(), h)
            } else {
                None
            };

            if let Some(ref content) = content_opt {
                if let Some(band) = band {
                    let content_snap = gtk4::Snapshot::new();
                    obj.snapshot_child(content, &content_snap);
                    if let Some(content_node) = content_snap.to_node() {
                        let band_h = band.band_h;
                        let effective_max_r = max_r * (0.35 + 0.65 * strength);
                        let [r_light, r_mid, r_deep] = progressive_blur_radii(effective_max_r);
                        let (s0, s1, s2) = (band.s0, band.s1, band.s2);

                        // 1. Parte inferior [band_h .. h]: 100% nítido (ruta rápida)
                        if h > band_h {
                            snapshot.push_clip(&gtk4::graphene::Rect::new(
                                0.0,
                                band_h,
                                w,
                                h - band_h,
                            ));
                            snapshot.append_node(&content_node);
                            snapshot.pop();
                        }

                        // En transición (0 < strength < 1), conservar el contenido nítido base
                        // debajo de la banda desenfocada para un fundido completamente suave.
                        let fading = strength < 0.999;
                        if fading {
                            snapshot.push_clip(&gtk4::graphene::Rect::new(0.0, 0.0, w, band_h));
                            snapshot.append_node(&content_node);
                            snapshot.pop();
                            snapshot.push_opacity(strength as f64);
                        }

                        // 2. Desenfoque lineal progresivo en 4 niveles (menor -> mayor hacia y = 0)
                        let sharp_stops = [
                            gtk4::gsk::ColorStop::new(0.0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.0)),
                            gtk4::gsk::ColorStop::new(s1, gdk::RGBA::new(1.0, 1.0, 1.0, 0.0)),
                            gtk4::gsk::ColorStop::new(s2, gdk::RGBA::new(1.0, 1.0, 1.0, 0.55)),
                            gtk4::gsk::ColorStop::new(1.0, gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)),
                        ];
                        append_masked_blur_stage(
                            snapshot,
                            &content_node,
                            w,
                            h,
                            band_h,
                            0.0,
                            &sharp_stops,
                        );

                        let light_stops = [
                            gtk4::gsk::ColorStop::new(0.0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.0)),
                            gtk4::gsk::ColorStop::new(s0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.0)),
                            gtk4::gsk::ColorStop::new(s1, gdk::RGBA::new(1.0, 1.0, 1.0, 0.60)),
                            gtk4::gsk::ColorStop::new(s2, gdk::RGBA::new(1.0, 1.0, 1.0, 0.92)),
                            gtk4::gsk::ColorStop::new(1.0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.0)),
                        ];
                        append_masked_blur_stage(
                            snapshot,
                            &content_node,
                            w,
                            h,
                            band_h,
                            r_light,
                            &light_stops,
                        );

                        let mid_stops = [
                            gtk4::gsk::ColorStop::new(0.0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.25)),
                            gtk4::gsk::ColorStop::new(s0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.65)),
                            gtk4::gsk::ColorStop::new(s1, gdk::RGBA::new(1.0, 1.0, 1.0, 0.95)),
                            gtk4::gsk::ColorStop::new(s2, gdk::RGBA::new(1.0, 1.0, 1.0, 0.0)),
                            gtk4::gsk::ColorStop::new(1.0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.0)),
                        ];
                        append_masked_blur_stage(
                            snapshot,
                            &content_node,
                            w,
                            h,
                            band_h,
                            r_mid,
                            &mid_stops,
                        );

                        let deep_stops = [
                            gtk4::gsk::ColorStop::new(0.0, gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)),
                            gtk4::gsk::ColorStop::new(s0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.96)),
                            gtk4::gsk::ColorStop::new(s1, gdk::RGBA::new(1.0, 1.0, 1.0, 0.0)),
                            gtk4::gsk::ColorStop::new(1.0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.0)),
                        ];
                        append_masked_blur_stage(
                            snapshot,
                            &content_node,
                            w,
                            h,
                            band_h,
                            r_deep,
                            &deep_stops,
                        );

                        if fading {
                            snapshot.pop();
                        }
                    }
                } else {
                    obj.snapshot_child(content, snapshot);
                }
            }

            // 3. Fondo lineal de transparencia (abajo) a opacidad (arriba) en el color del tema activo
            if let Some(ref veil) = veil_opt {
                if header_h > 1.0 && strength > 0.001 {
                    if strength < 0.999 {
                        snapshot.push_opacity(strength as f64);
                        obj.snapshot_child(veil, snapshot);
                        snapshot.pop();
                    } else {
                        obj.snapshot_child(veil, snapshot);
                    }
                }
            }

            if let Some(ref header) = header_opt {
                obj.snapshot_child(header, snapshot);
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
        if kind == FrostedHeaderKind::Sidebar {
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
}

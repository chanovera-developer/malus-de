//! Lienzo del Centro de Control: la rejilla de tarjetas y los paneles de submenú, uno encima del
//! otro en su sitio definitivo, y el morph entre una tarjeta y su panel.
//!
//! El morph imita el de macOS Tahoe (medido fotograma a fotograma): el rectángulo de la tarjeta
//! crece hasta el del panel con un muelle con amortiguamiento crítico (respuesta 0,25 s) mientras
//! los dos contenidos se cruzan. El de la tarjeta va pegado a la izquierda y centrado en vertical;
//! el del panel, pegado arriba, con lo que va a la derecha de la cabecera (el interruptor) pegado a
//! la derecha y el pie pegado abajo. Lo que queda debajo del rectángulo se ve borroso a través del
//! cristal. El cristal en sí lo dibuja el compositor (`GlassRegion`).
//!
//! La ventana mide siempre lo mismo de ancho y, durante el morph, lo que la mayor de las dos
//! vistas: nada se recorta ni se recoloca a mitad de la animación.

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk, Orientation};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Ancho de los paneles y de la ventana.
pub const CC_CANVAS_WIDTH: i32 = 308;
/// Frecuencia (1/s) del muelle con el que se mueve todo.
const SPRING_OMEGA: f64 = 25.0;
/// Pasado este tiempo todo ha llegado (el muelle, al 99,8 %).
pub const MORPH_TOTAL_MS: f64 = 340.0;
/// Desenfoque de las tarjetas que se ven a través del panel.
const UNDERLAY_BLUR_PX: f64 = 6.0;

/// Muelle con amortiguamiento crítico: progreso `0`–`1` a `ms` del inicio.
pub fn spring(ms: f64, omega: f64) -> f64 {
    let x = omega * (ms / 1000.0).max(0.0);
    1.0 - (1.0 + x) * (-x).exp()
}

pub fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MorphRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl MorphRect {
    pub fn lerp(self, dst: Self, t: f64) -> Self {
        Self {
            x: self.x + (dst.x - self.x) * t,
            y: self.y + (dst.y - self.y) * t,
            w: self.w + (dst.w - self.w) * t,
            h: self.h + (dst.h - self.h) * t,
        }
    }

    fn graphene(self) -> graphene::Rect {
        graphene::Rect::new(self.x as f32, self.y as f32, self.w as f32, self.h as f32)
    }
}

/// Todo lo que se anima en el morph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorphValues {
    /// Posición entre la tarjeta (`0`) y el panel (`1`).
    pub progress: f64,
    /// Contenido de las demás tarjetas.
    pub tiles: f64,
    /// Cristal de las demás tarjetas.
    pub glass: f64,
    /// Telón que desenfoca y atenúa el fondo alrededor de la rejilla.
    pub veil: f64,
    /// Botón «Editar controles».
    pub edit: f64,
    /// Contenido del panel.
    pub panel: f64,
    /// Contenido de la tarjeta de la que sale el panel.
    pub source: f64,
}

impl MorphValues {
    /// Rejilla a la vista.
    pub const GRID: Self = Self {
        progress: 0.0,
        tiles: 1.0,
        glass: 1.0,
        veil: 1.0,
        edit: 1.0,
        panel: 0.0,
        source: 1.0,
    };
    /// Panel a la vista.
    pub const PANEL: Self = Self {
        progress: 1.0,
        tiles: 0.0,
        glass: 0.0,
        veil: 0.0,
        edit: 0.0,
        panel: 1.0,
        source: 0.0,
    };

    /// Estado a `ms` del inicio, partiendo de `from` (que puede ser cualquier punto intermedio).
    pub fn at(opening: bool, from: Self, ms: f64) -> Self {
        let p = spring(ms, SPRING_OMEGA);
        let (to, t) = if opening {
            (
                Self::PANEL,
                Self {
                    progress: p,
                    tiles: p,
                    glass: p,
                    veil: 1.0 - smoothstep(0.1, 0.7, 1.0 - p),
                    edit: ((ms - 60.0) / 210.0).clamp(0.0, 1.0),
                    panel: p,
                    source: p,
                },
            )
        } else {
            (
                Self::GRID,
                Self {
                    progress: p,
                    tiles: spring(ms - 17.0, 40.0),
                    glass: ((ms - 60.0) / 210.0).clamp(0.0, 1.0),
                    veil: smoothstep(190.0, 310.0, ms),
                    edit: ((ms - 90.0) / 200.0).clamp(0.0, 1.0),
                    panel: p,
                    source: spring(ms - 17.0, 40.0),
                },
            )
        };
        if ms >= MORPH_TOTAL_MS {
            return to;
        }
        let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
        Self {
            progress: mix(from.progress, to.progress, t.progress),
            tiles: mix(from.tiles, to.tiles, t.tiles),
            glass: mix(from.glass, to.glass, t.glass),
            veil: mix(from.veil, to.veil, t.veil),
            edit: mix(from.edit, to.edit, t.edit),
            panel: mix(from.panel, to.panel, t.panel),
            source: mix(from.source, to.source, t.source),
        }
    }
}

/// Partes de un panel que no se mueven con su esquina superior izquierda.
#[derive(Clone)]
pub struct PanelParts {
    pub header: gtk4::Widget,
    /// Lo que va a la derecha de la cabecera (el interruptor).
    pub header_end: Option<gtk4::Widget>,
    pub footer: Option<gtk4::Widget>,
}

/// Un fotograma del morph.
#[derive(Clone)]
pub struct MorphFrame {
    pub values: MorphValues,
    /// Rectángulo actual del cristal.
    pub rect: MorphRect,
    pub radius: f64,
    /// Tarjeta de origen, en coordenadas del lienzo.
    pub source: MorphRect,
    /// Desde esta altura, lo de la rejilla es el botón «Editar controles».
    pub edit_top: f64,
    pub parts: PanelParts,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct CcCanvas {
        pub main: RefCell<Option<gtk4::Widget>>,
        pub panels: RefCell<Option<gtk4::Widget>>,
        pub panel_open: Cell<bool>,
        pub frame: RefCell<Option<MorphFrame>>,
        pub last_panel_h: Cell<i32>,
        pub on_panel_resized: RefCell<Option<Rc<dyn Fn()>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CcCanvas {
        const NAME: &'static str = "MalusCcCanvas";
        type Type = super::CcCanvas;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for CcCanvas {
        fn dispose(&self) {
            for slot in [&self.main, &self.panels] {
                if let Some(child) = slot.borrow_mut().take() {
                    child.unparent();
                }
            }
        }
    }

    impl CcCanvas {
        fn child_height(child: &RefCell<Option<gtk4::Widget>>) -> i32 {
            child
                .borrow()
                .as_ref()
                .map(|w| w.measure(Orientation::Vertical, CC_CANVAS_WIDTH).1)
                .unwrap_or(0)
        }
    }

    impl WidgetImpl for CcCanvas {
        fn measure(&self, orientation: Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == Orientation::Horizontal {
                return (CC_CANVAS_WIDTH, CC_CANVAS_WIDTH, -1, -1);
            }
            let morphing = self.frame.borrow().is_some();
            let open = self.panel_open.get();
            let mut h = 1;
            if morphing || !open {
                h = h.max(Self::child_height(&self.main));
            }
            if morphing || open {
                h = h.max(Self::child_height(&self.panels));
            }
            (h, h, -1, -1)
        }

        fn size_allocate(&self, _width: i32, _height: i32, _baseline: i32) {
            for slot in [&self.main, &self.panels] {
                if let Some(child) = slot.borrow().as_ref() {
                    let h = child.measure(Orientation::Vertical, CC_CANVAS_WIDTH).1;
                    child.allocate(CC_CANVAS_WIDTH, h, -1, None);
                }
            }
            if self.panel_open.get() && self.frame.borrow().is_none() {
                let h = Self::child_height(&self.panels);
                if self.last_panel_h.replace(h) != h {
                    if let Some(cb) = self.on_panel_resized.borrow().clone() {
                        glib::idle_add_local_once(move || cb());
                    }
                }
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let (main, panels) = (self.main.borrow().clone(), self.panels.borrow().clone());
            let (Some(main), Some(panels)) = (main, panels) else {
                return;
            };
            let Some(frame) = self.frame.borrow().clone() else {
                let shown = if self.panel_open.get() { &panels } else { &main };
                widget.snapshot_child(shown, snapshot);
                return;
            };
            let node_of = |child: &gtk4::Widget| {
                let s = gtk4::Snapshot::new();
                widget.snapshot_child(child, &s);
                s.to_node()
            };
            draw_grid(snapshot, node_of(&main).as_ref(), &frame, main.height() as f64);
            if let (Some(node), Some(b)) = (node_of(&panels), panels.compute_bounds(&*widget)) {
                let size = (b.width() as f64, b.height() as f64);
                draw_panel(snapshot, &node, &frame, size, &panels);
            }
        }
    }
}

const WHITE: gdk::RGBA = gdk::RGBA::WHITE;

fn clipped(snapshot: &gtk4::Snapshot, rect: MorphRect, draw: impl Fn()) {
    if rect.w > 0.0 && rect.h > 0.0 {
        snapshot.push_clip(&rect.graphene());
        draw();
        snapshot.pop();
    }
}

fn faded(snapshot: &gtk4::Snapshot, alpha: f64, draw: impl Fn()) {
    if alpha > 0.003 {
        if alpha < 0.997 {
            snapshot.push_opacity(alpha);
            draw();
            snapshot.pop();
        } else {
            draw();
        }
    }
}

/// Dibuja `draw` salvo donde pinta `hole`.
fn punched(snapshot: &gtk4::Snapshot, hole: impl Fn(), draw: impl Fn()) {
    snapshot.push_mask(gsk::MaskMode::InvertedAlpha);
    hole();
    snapshot.pop();
    draw();
    snapshot.pop();
}

fn at_offset(snapshot: &gtk4::Snapshot, node: &gsk::RenderNode, dx: f64, dy: f64) {
    snapshot.save();
    snapshot.translate(&graphene::Point::new(dx as f32, dy as f32));
    snapshot.append_node(node);
    snapshot.restore();
}

/// La rejilla durante el morph: nítida fuera del cristal, borrosa debajo, y el contenido de la
/// tarjeta de origen siguiendo al rectángulo.
fn draw_grid(
    snapshot: &gtk4::Snapshot,
    node: Option<&gsk::RenderNode>,
    f: &MorphFrame,
    height: f64,
) {
    let Some(node) = node else {
        return;
    };
    let v = &f.values;
    let rounded = gsk::RoundedRect::from_rect(
        f.rect.graphene(),
        f.radius.min(f.rect.h * 0.5).min(f.rect.w * 0.5) as f32,
    );
    let w = CC_CANVAS_WIDTH as f64;
    let source_hole = || snapshot.append_color(&WHITE, &f.source.graphene());

    if v.tiles.max(v.edit) > 0.003 {
        punched(
            snapshot,
            || {
                snapshot.push_rounded_clip(&rounded);
                snapshot.append_color(&WHITE, rounded.bounds());
                snapshot.pop();
                source_hole();
            },
            || {
                let split = f.edit_top.min(height);
                clipped(snapshot, MorphRect { x: -4.0, y: -4.0, w: w + 8.0, h: split + 4.0 }, || {
                    faded(snapshot, v.tiles, || snapshot.append_node(node))
                });
                clipped(
                    snapshot,
                    MorphRect { x: -4.0, y: split, w: w + 8.0, h: height - split + 4.0 },
                    || faded(snapshot, v.edit, || snapshot.append_node(node)),
                );
            },
        );
    }

    snapshot.push_rounded_clip(&rounded);
    // Bajo el cristal los textos vibrantes no pueden ir en su color clave (se mezclan con otros al
    // desenfocarse): se pintan en blanco con la opacidad de la luz que suman.
    faded(snapshot, v.tiles * 0.8, || {
        snapshot.push_blur(UNDERLAY_BLUR_PX);
        snapshot.push_color_matrix(&vibrant_to_white(), &graphene::Vec4::new(1.0, 1.0, 1.0, -1.0));
        punched(snapshot, source_hole, || snapshot.append_node(node));
        snapshot.pop();
        snapshot.pop();
    });
    faded(snapshot, v.source, || {
        let dx = f.rect.x - f.source.x;
        let dy = (f.rect.y + f.rect.h * 0.5) - (f.source.y + f.source.h * 0.5);
        clipped(
            snapshot,
            MorphRect { x: f.source.x + dx, y: f.source.y + dy, w: f.source.w, h: f.source.h },
            || at_offset(snapshot, node, dx, dy),
        );
    });
    snapshot.pop();
}

/// Matriz (con el desplazamiento `(1, 1, 1, -1)`) que pasa a blanco con alfa = azul + alfa − 1: el
/// color clave `rgb(255, 0, luz)` queda en blanco con alfa = luz, y el blanco se queda igual.
fn vibrant_to_white() -> graphene::Matrix {
    // Convención de GSK: cada columna de la matriz es un canal de salida.
    #[rustfmt::skip]
    let m = [
        0.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 1.0,
        0.0, 0.0, 0.0, 1.0,
    ];
    graphene::Matrix::from_float(m)
}

/// El panel recortado al rectángulo actual, con sus partes ancladas a cada borde.
fn draw_panel(
    snapshot: &gtk4::Snapshot,
    node: &gsk::RenderNode,
    f: &MorphFrame,
    (pw, ph): (f64, f64),
    panels: &gtk4::Widget,
) {
    let bounds = |w: &gtk4::Widget| {
        w.compute_bounds(panels).map(|b| MorphRect {
            x: b.x() as f64,
            y: b.y() as f64,
            w: b.width() as f64,
            h: b.height() as f64,
        })
    };
    let r = f.rect;
    let head_h = bounds(&f.parts.header).map_or(0.0, |b| b.y + b.h).min(r.h);
    let end_w = f
        .parts
        .header_end
        .as_ref()
        .and_then(bounds)
        .filter(|b| b.w > 1.0)
        .map_or(0.0, |b| pw - b.x + 4.0)
        .min(r.w);
    let foot_h = f
        .parts
        .footer
        .as_ref()
        .and_then(bounds)
        .filter(|b| b.h > 1.0)
        .map_or(0.0, |b| ph - b.y)
        .min((r.h - head_h).max(0.0));
    faded(snapshot, f.values.panel, || {
        let rounded = gsk::RoundedRect::from_rect(
            r.graphene(),
            f.radius.min(r.h * 0.5).min(r.w * 0.5) as f32,
        );
        snapshot.push_rounded_clip(&rounded);
        clipped(snapshot, MorphRect { x: r.x, y: r.y, w: r.w - end_w, h: head_h }, || {
            at_offset(snapshot, node, r.x, r.y)
        });
        clipped(
            snapshot,
            MorphRect { x: r.x + r.w - end_w, y: r.y, w: end_w, h: head_h },
            || at_offset(snapshot, node, r.x + r.w - pw, r.y),
        );
        clipped(
            snapshot,
            MorphRect { x: r.x, y: r.y + head_h, w: r.w, h: r.h - head_h - foot_h },
            || at_offset(snapshot, node, r.x, r.y),
        );
        clipped(
            snapshot,
            MorphRect { x: r.x, y: r.y + r.h - foot_h, w: r.w, h: foot_h },
            || at_offset(snapshot, node, r.x, r.y + r.h - ph),
        );
        snapshot.pop();
    });
}

glib::wrapper! {
    pub struct CcCanvas(ObjectSubclass<imp::CcCanvas>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl CcCanvas {
    pub fn new(main: &impl IsA<gtk4::Widget>, panels: &impl IsA<gtk4::Widget>) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        for (slot, child) in [
            (&imp.main, main.clone().upcast::<gtk4::Widget>()),
            (&imp.panels, panels.clone().upcast()),
        ] {
            child.set_parent(&obj);
            *slot.borrow_mut() = Some(child);
        }
        obj.sync_children();
        obj
    }

    /// Avisa cuando el panel a la vista cambia de alto (se rellena una lista, se despliega algo).
    pub fn connect_panel_resized(&self, f: Rc<dyn Fn()>) {
        *self.imp().on_panel_resized.borrow_mut() = Some(f);
    }

    /// Fotograma del morph, o `None` para dejar a la vista el panel (`panel_open`) o la rejilla.
    pub fn show(&self, panel_open: bool, frame: Option<MorphFrame>) {
        let imp = self.imp();
        let morphing = frame.is_some();
        let was = (imp.panel_open.replace(panel_open), imp.frame.replace(frame).is_some());
        if was != (panel_open, morphing) {
            self.sync_children();
            self.queue_resize();
        }
        self.queue_draw();
    }

    /// Alto del panel con su contenido actual.
    pub fn panel_height(&self) -> f64 {
        self.imp()
            .panels
            .borrow()
            .as_ref()
            .map(|w| w.measure(Orientation::Vertical, CC_CANVAS_WIDTH).1 as f64)
            .unwrap_or(0.0)
    }

    fn sync_children(&self) {
        let imp = self.imp();
        let morphing = imp.frame.borrow().is_some();
        let open = imp.panel_open.get();
        if let Some(w) = imp.main.borrow().as_ref() {
            w.set_child_visible(morphing || !open);
        }
        if let Some(w) = imp.panels.borrow().as_ref() {
            w.set_child_visible(morphing || open);
            w.set_can_target(open);
        }
        imp.last_panel_h.set(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn morph_reaches_both_ends_and_can_be_reversed() {
        let open = |ms| MorphValues::at(true, MorphValues::GRID, ms);
        assert_eq!(open(0.0), MorphValues::GRID);
        assert_eq!(open(MORPH_TOTAL_MS), MorphValues::PANEL);
        let mid = open(90.0);
        assert!(mid.progress > 0.5 && mid.progress < 0.8);
        // Volver a medio camino arranca donde estaba.
        assert_eq!(MorphValues::at(false, mid, 0.0), mid);
        assert_eq!(MorphValues::at(false, mid, MORPH_TOTAL_MS), MorphValues::GRID);
    }

    /// Valores medidos en la grabación de macOS (ms desde que se suelta el botón).
    #[test]
    fn morph_follows_the_measured_curves() {
        for (ms, tiles) in [(25.0, 0.87), (58.0, 0.59), (92.0, 0.36), (125.0, 0.20)] {
            let v = MorphValues::at(true, MorphValues::GRID, ms);
            assert!((v.tiles - tiles).abs() < 0.05, "{ms}: {}", v.tiles);
        }
        for (ms, veil) in [(58.0, 0.89), (92.0, 0.40), (108.0, 0.17), (142.0, 0.04)] {
            let v = MorphValues::at(true, MorphValues::GRID, ms);
            assert!((v.veil - veil).abs() < 0.12, "{ms}: {}", v.veil);
        }
        for (ms, edit) in [(150.0, 0.3), (217.0, 0.64), (283.0, 0.92)] {
            let v = MorphValues::at(false, MorphValues::PANEL, ms);
            assert!((v.edit - edit).abs() < 0.06, "{ms}: {}", v.edit);
        }
    }
}

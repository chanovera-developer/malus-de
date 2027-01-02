//! Rejilla de tarjetas del Centro de Control y su modo «Editar controles», con el comportamiento de
//! macOS Tahoe (medido fotograma a fotograma).
//!
//! La rejilla coloca cada tarjeta en un rectángulo que se mueve con un muelle con amortiguamiento
//! crítico: al apartarse, al cambiar de tamaño y al compactarse. Nada se mueve al entrar o salir de
//! la edición: aparecen los huecos y los botones «−» mientras se desvanece «Editar controles».
//!
//! El cristal, los huecos y la silueta de destino los dibuja el compositor a partir de
//! [`CcGrid::glass`]; aquí solo se pintan los huecos si no puede.

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk, Button, DrawingArea, Orientation};
use malus_de_common::config::{ControlCenterConfig, ControlWidgetEntry, ControlWidgetKind};
use malus_de_common::i18n::t;
use malus_de_common::ipc::GlassMaterial;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::ui::cc_canvas::MorphRect;
use crate::ui::cc_dnd::{compositor_glass, glass_anim, GlassShape};
use crate::ui::control_center::{CC_CELL_SIZE, CC_FULL_WIDTH, CC_GRID_SPACING, CC_PILL_WIDTH};

const COLS: usize = ControlCenterConfig::GRID_COLS as usize;
const STRIDE: f64 = (CC_CELL_SIZE + CC_GRID_SPACING) as f64;
/// Filas que se ven, como mínimo, al editar.
const EDIT_MIN_ROWS: u8 = 8;
/// Frecuencias (1/s) de los muelles: movimiento y fundidos, y lo que reacciona al ratón.
const MOVE_OMEGA: f64 = 13.5;
const HOVER_OMEGA: f64 = 60.0;
/// «Editar controles»: separación de la última fila y alto.
const EDIT_BTN_GAP: f64 = 16.0;
const EDIT_BTN_H: i32 = 24;
/// Botón «−»: diámetro y cuánto sobresale de la esquina de la tarjeta.
const BADGE_SIZE: i32 = 20;
const BADGE_OUTSET: i32 = 2;
/// Tirador: arco sobre una esquina de 32 pt, en una caja que sobresale lo que su grosor.
const HANDLE_BOX: i32 = 30;
const HANDLE_OUTSET: i32 = 4;
const HANDLE_RADIUS: f64 = 32.0;
/// Hasta dónde baja el texto de una tarjeta de dos filas.
const TEXT_FOOT: f64 = 123.0;
const HANDLE_ARC_DEG: (f64, f64) = (20.7, 69.3);

/// Muelle con amortiguamiento crítico que conserva la velocidad al cambiar de destino.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spring {
    pub pos: f64,
    vel: f64,
    pub target: f64,
}

impl Spring {
    pub fn at(v: f64) -> Self {
        Self { pos: v, vel: 0.0, target: v }
    }

    fn snap(&mut self, v: f64) {
        *self = Self::at(v);
    }

    /// Avanza `dt` segundos; `true` mientras no ha llegado (a menos de `eps`).
    fn step(&mut self, dt: f64, omega: f64, eps: f64) -> bool {
        let y = self.pos - self.target;
        let c = self.vel + omega * y;
        let e = (-omega * dt).exp();
        self.pos = self.target + (y + c * dt) * e;
        self.vel = (self.vel - omega * c * dt) * e;
        if (self.pos - self.target).abs() < eps && self.vel.abs() < eps * omega {
            self.snap(self.target);
            return false;
        }
        true
    }
}

fn span_px(cells: u8) -> f64 {
    cells.max(1) as f64 * STRIDE - CC_GRID_SPACING as f64
}

fn entry_rect(e: &ControlWidgetEntry) -> MorphRect {
    MorphRect {
        x: e.col as f64 * STRIDE,
        y: e.row as f64 * STRIDE,
        w: span_px(e.col_span),
        h: span_px(e.row_span),
    }
}

/// Celda más cercana a la esquina `(x, y)` de una tarjeta.
pub fn nearest_cell(x: f64, y: f64, rows: u8) -> (u8, u8) {
    let near = |v: f64, max: u8| (v / STRIDE).round().clamp(0.0, max as f64) as u8;
    (near(x, COLS as u8 - 1), near(y, rows.saturating_sub(1)))
}

/// Tamaño admitido más parecido a `w` × `h` px: cambia al pasar de la mitad de la celda siguiente.
fn nearest_size(sizes: &[(u8, u8)], w: f64, h: f64) -> Option<(u8, u8)> {
    let (cw, ch) =
        ((w + CC_GRID_SPACING as f64) / STRIDE, (h + CC_GRID_SPACING as f64) / STRIDE);
    let dist = |s: &(u8, u8)| (cw - s.0 as f64).powi(2) + (ch - s.1 as f64).powi(2);
    sizes.iter().copied().min_by(|a, b| dist(a).total_cmp(&dist(b)))
}

/// Los que son una barra que se arrastra.
pub fn is_slider(kind: ControlWidgetKind) -> bool {
    use ControlWidgetKind::*;
    matches!(kind, Display | Sound | KeyboardBrightness)
}

/// Forma del cristal de `kind` a un tamaño dado, también a mitad de un cambio de tamaño.
pub fn tile_shape(kind: ControlWidgetKind, w: f64, h: f64) -> GlassShape {
    if is_slider(kind) {
        return GlassShape::SLIDER;
    }
    let one = CC_CELL_SIZE as f64;
    let mix = |a: f64, b: f64, p: f64| a + (b - a) * p;
    // «Ahora suena», alargada, tiene las esquinas de las barras; las demás son cápsulas.
    let long = if kind == ControlWidgetKind::NowPlaying { ((w - one) / STRIDE).clamp(0.0, 1.0) } else { 0.0 };
    let tall = ((h - one) / STRIDE).clamp(0.0, 1.0);
    if long < 0.005 && tall < 0.005 {
        return GlassShape::CAPSULE;
    }
    let low = mix(GlassShape::CAPSULE.exponent, GlassShape::SLIDER.exponent, long);
    GlassShape {
        radius: mix(one * 0.5, GlassShape::MEDIA.radius, tall),
        exponent: mix(low, GlassShape::MEDIA.exponent, tall),
    }
}

/// Un trozo de cristal de la rejilla, en sus coordenadas.
pub struct GridGlass {
    /// Tarjeta a la que pertenece (`None` = huecos y telón).
    pub widget: Option<gtk4::Widget>,
    pub rect: MorphRect,
    pub shape: GlassShape,
    pub alpha: f64,
    pub material: GlassMaterial,
}

struct Tile {
    kind: ControlWidgetKind,
    widget: gtk4::Widget,
    badge: Button,
    handle: DrawingArea,
    /// x, y, ancho y alto.
    rect: [Spring; 4],
    alpha: Spring,
    handle_alpha: Spring,
    handle_thick: Rc<Cell<f64>>,
    handle_thick_spring: Spring,
    handle_hot: Rc<Cell<bool>>,
    span: (u8, u8),
    placed: bool,
    on_span: Rc<dyn Fn((u8, u8))>,
}

impl Tile {
    /// Rectángulo actual en píxeles enteros: el cristal también va en enteros y así no se separan.
    fn rounded(&self) -> MorphRect {
        let [x, y, w, h] = self.rect.map(|s| s.pos);
        let (x0, y0) = (x.round(), y.round());
        MorphRect { x: x0, y: y0, w: (x + w).round() - x0, h: (y + h).round() - y0 }
    }

    fn moving(&self) -> bool {
        self.rect.iter().any(|s| s.pos != s.target)
    }
}

/// Silueta donde está o va a caer lo que se arrastra.
struct Vacancy {
    rect: MorphRect,
    shape: GlassShape,
    alpha: Spring,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct CcGrid {
        pub(super) tiles: RefCell<Vec<Tile>>,
        pub(super) edit_btn: RefCell<Option<Button>>,
        pub(super) edit_btn_y: Cell<Spring>,
        /// Modo edición: `0`–`1`.
        pub(super) edit: Cell<Spring>,
        /// Alto que abarca el telón.
        pub(super) veil_h: Cell<Spring>,
        pub(super) slots: RefCell<Vec<[Spring; COLS]>>,
        pub(super) vacancies: RefCell<Vec<Vacancy>>,
        pub(super) dragging: Cell<Option<ControlWidgetKind>>,
        pub(super) resizing: Cell<Option<ControlWidgetKind>>,
        pub(super) hovered: Cell<Option<ControlWidgetKind>>,
        /// Por dónde va el puntero mientras se arrastra algo sobre la rejilla.
        pub(super) drag_at: Cell<Option<(f64, f64)>>,
        pub(super) editing: Cell<bool>,
        pub(super) rows: Cell<u8>,
        pub(super) content_h: Cell<f64>,
        pub(super) last_us: Cell<i64>,
        pub(super) ticking: Cell<bool>,
        pub(super) on_layout: RefCell<Option<Rc<dyn Fn()>>>,
        #[allow(clippy::type_complexity)]
        pub(super) on_resize: RefCell<Option<Rc<dyn Fn(ControlWidgetKind, (u8, u8), bool)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CcGrid {
        const NAME: &'static str = "MalusCcGrid";
        type Type = super::CcGrid;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for CcGrid {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for CcGrid {
        fn measure(&self, orientation: Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == Orientation::Horizontal {
                return (CC_FULL_WIDTH, CC_FULL_WIDTH, -1, -1);
            }
            let mut h = self.content_h.get() + EDIT_BTN_GAP + EDIT_BTN_H as f64;
            if self.editing.get() || self.edit.get().pos > 0.0 {
                h = h.max(self.veil_h.get().pos).max(self.veil_h.get().target);
            }
            let h = h.ceil() as i32;
            (h, h, -1, -1)
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let place = |w: &gtk4::Widget, x: i32, y: i32, width: i32, height: i32| {
                // GTK exige medir antes de repartir.
                let _ = w.measure(Orientation::Horizontal, -1);
                let _ = w.measure(Orientation::Vertical, width);
                let at = gsk::Transform::new()
                    .translate(&graphene::Point::new(x as f32, y as f32));
                w.allocate(width, height, -1, Some(at));
            };
            for tile in self.tiles.borrow().iter() {
                if !tile.widget.is_child_visible() {
                    continue;
                }
                let r = tile.rounded();
                if let Some(anim) = glass_anim(&tile.widget) {
                    anim.set_shape(tile_shape(tile.kind, r.w, r.h));
                }
                let (x, y, w, h) = (r.x as i32, r.y as i32, r.w as i32, r.h as i32);
                place(&tile.widget, x, y, w.max(1), h.max(1));
                if tile.badge.is_child_visible() {
                    let at = (x - BADGE_OUTSET, y - BADGE_OUTSET);
                    place(tile.badge.upcast_ref(), at.0, at.1, BADGE_SIZE, BADGE_SIZE);
                }
                if tile.handle.is_child_visible() {
                    let at = (
                        x + w + HANDLE_OUTSET - HANDLE_BOX,
                        y + h + HANDLE_OUTSET - HANDLE_BOX,
                    );
                    place(tile.handle.upcast_ref(), at.0, at.1, HANDLE_BOX, HANDLE_BOX);
                }
            }
            if let Some(btn) = self.edit_btn.borrow().as_ref() {
                let w = btn.measure(Orientation::Horizontal, -1).1;
                let y = self.edit_btn_y.get().pos.round() as i32;
                place(btn.upcast_ref(), (width - w) / 2, y, w, EDIT_BTN_H);
            }
            // El cristal se manda con las posiciones de este mismo fotograma.
            let notify = self.on_layout.borrow().clone();
            if let Some(f) = notify {
                f();
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let grid = self.obj();
            let edit = self.edit.get().pos.clamp(0.0, 1.0);
            let draw = |w: &gtk4::Widget, alpha: f64| {
                if alpha < 0.003 || !w.is_child_visible() {
                    return;
                }
                if alpha < 0.997 {
                    snapshot.push_opacity(alpha);
                    grid.snapshot_child(w, snapshot);
                    snapshot.pop();
                } else {
                    grid.snapshot_child(w, snapshot);
                }
            };
            if !compositor_glass() {
                for g in grid.glass().iter().filter(|g| g.widget.is_none()) {
                    let white = match g.material {
                        GlassMaterial::Slot => gdk::RGBA::new(0.57, 0.57, 0.57, 0.58),
                        GlassMaterial::Vacancy => gdk::RGBA::new(1.0, 1.0, 1.0, 0.10),
                        GlassMaterial::Glass | GlassMaterial::Card => continue,
                    };
                    let r = g.rect;
                    let area =
                        graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32);
                    let radius = g.shape.radius_for(r.w, r.h) as f32;
                    snapshot.push_opacity(g.alpha);
                    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(area, radius));
                    snapshot.append_color(&white, &area);
                    snapshot.pop();
                    snapshot.pop();
                }
            }
            let tiles = self.tiles.borrow();
            let dragging = self.dragging.get();
            for tile in tiles.iter().filter(|t| Some(t.kind) != dragging) {
                draw(&tile.widget, tile.alpha.pos);
            }
            if let Some(btn) = self.edit_btn.borrow().as_ref() {
                draw(btn.upcast_ref(), 1.0 - edit);
            }
            for tile in tiles.iter() {
                draw(tile.badge.upcast_ref(), edit * tile.alpha.pos);
                draw(tile.handle.upcast_ref(), tile.handle_alpha.pos);
            }
        }
    }
}

glib::wrapper! {
    pub struct CcGrid(ObjectSubclass<imp::CcGrid>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

fn badge_button() -> Button {
    let face = DrawingArea::new();
    face.set_can_target(false);
    face.set_draw_func(|area, cr, w, h| {
        let hot = area
            .parent()
            .is_some_and(|p| p.state_flags().contains(gtk4::StateFlags::PRELIGHT));
        let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
        cr.set_source_rgba(0.91, 0.91, 0.91, if hot { 0.88 } else { 0.70 });
        cr.arc(cx, cy, cx.min(cy), 0.0, std::f64::consts::TAU);
        let _ = cr.fill();
        cr.set_source_rgb(0.17, 0.17, 0.18);
        cr.rectangle(cx - 4.5, cy - 0.9, 9.0, 1.8);
        let _ = cr.fill();
    });
    let button = Button::builder()
        .css_classes(["cct-plain"])
        .has_frame(false)
        .focus_on_click(false)
        .tooltip_text(t("control_center.remove_from_cc"))
        .child(&face)
        .build();
    button.connect_state_flags_changed(move |_, _| face.queue_draw());
    button
}

fn resize_handle(thick: Rc<Cell<f64>>) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_cursor_from_name(Some("nwse-resize"));
    area.set_draw_func(move |_, cr, w, h| {
        let outset = HANDLE_OUTSET as f64;
        paint_handle(cr, w as f64 - outset, h as f64 - outset, 5.0 + 2.0 * thick.get());
    });
    area
}

/// La línea blanca de cambiar de tamaño, en la esquina `(x, y)` de una tarjeta.
fn paint_handle(cr: &gtk4::cairo::Context, x: f64, y: f64, width: f64) {
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_width(width);
    let (a, b) = (HANDLE_ARC_DEG.0.to_radians(), HANDLE_ARC_DEG.1.to_radians());
    cr.arc(x - HANDLE_RADIUS, y - HANDLE_RADIUS, HANDLE_RADIUS, a, b);
    let _ = cr.stroke();
}

/// La copia que se arrastra de una tarjeta de `w` × `h`, con su línea blanca en la esquina: va en la
/// misma imagen, así que no se separan. Sobresale un poco por abajo y por la derecha.
pub fn picture_with_handle(picture: &gdk::Paintable, w: i32, h: i32) -> Option<gdk::Paintable> {
    let (w, h, outset) = (w as f64, h as f64, HANDLE_OUTSET as f64);
    let snapshot = gtk4::Snapshot::new();
    picture.snapshot(&snapshot, w, h);
    let area = graphene::Rect::new(0.0, 0.0, (w + outset) as f32, (h + outset) as f32);
    paint_handle(&snapshot.append_cairo(&area), w, h, 5.0);
    snapshot.to_paintable(Some(&graphene::Size::new(area.width(), area.height())))
}

impl CcGrid {
    pub fn new(edit_btn: &Button) -> Self {
        let obj: Self = glib::Object::new();
        edit_btn.set_parent(&obj);
        *obj.imp().edit_btn.borrow_mut() = Some(edit_btn.clone());

        let motion = gtk4::EventControllerMotion::new();
        let weak = obj.downgrade();
        let hover = move |at: Option<(f64, f64)>| {
            if let Some(grid) = weak.upgrade() {
                let kind = at.and_then(|(x, y)| grid.tile_at(x, y));
                if grid.imp().hovered.replace(kind) != kind {
                    grid.animate();
                }
            }
        };
        let (enter, leave) = (hover.clone(), hover.clone());
        motion.connect_enter(move |_, x, y| enter(Some((x, y))));
        motion.connect_motion(move |_, x, y| hover(Some((x, y))));
        motion.connect_leave(move |_| leave(None));
        obj.add_controller(motion);
        obj
    }

    /// Añade una tarjeta, invisible hasta que [`Self::set_layout`] la coloque. `on_span` recibe su
    /// tamaño en celdas cuando cambia.
    pub fn add_tile(
        &self,
        kind: ControlWidgetKind,
        widget: &impl IsA<gtk4::Widget>,
        on_span: Rc<dyn Fn((u8, u8))>,
        on_remove: impl Fn() + 'static,
    ) {
        let badge = badge_button();
        badge.connect_clicked(move |_| on_remove());
        let thick = Rc::new(Cell::new(0.0));
        let handle = resize_handle(thick.clone());
        let handle_hot = Rc::new(Cell::new(false));
        self.wire_handle(kind, &handle, &handle_hot);
        let widget = widget.clone().upcast::<gtk4::Widget>();
        // Las tarjetas, debajo de todos los botones «−» y tiradores.
        let first_badge = self.imp().tiles.borrow().first().map(|t| t.badge.clone());
        widget.insert_before(self, first_badge.as_ref());
        for w in [badge.upcast_ref::<gtk4::Widget>(), handle.upcast_ref()] {
            w.set_parent(self);
            w.set_child_visible(false);
        }
        widget.set_child_visible(false);
        self.imp().tiles.borrow_mut().push(Tile {
            kind,
            widget,
            badge,
            handle,
            rect: [Spring::default(); 4],
            alpha: Spring::default(),
            handle_alpha: Spring::default(),
            handle_thick: thick,
            handle_thick_spring: Spring::default(),
            handle_hot,
            span: (0, 0),
            placed: false,
            on_span,
        });
    }

    fn wire_handle(&self, kind: ControlWidgetKind, handle: &DrawingArea, hot: &Rc<Cell<bool>>) {
        let motion = gtk4::EventControllerMotion::new();
        for (enter, hot) in [(true, hot.clone()), (false, hot.clone())] {
            let grid = self.downgrade();
            let set = move || {
                hot.set(enter);
                if let Some(grid) = grid.upgrade() {
                    grid.animate();
                }
            };
            if enter {
                motion.connect_enter(move |_, _, _| set());
            } else {
                motion.connect_leave(move |_| set());
            }
        }
        handle.add_controller(motion);

        // Tamaño de partida y punto donde se agarró, en coordenadas de la rejilla: el tirador se
        // mueve bajo el puntero mientras se arrastra.
        let grab: Rc<Cell<(f64, f64, f64, f64)>> = Rc::default();
        let current = Rc::new(Cell::new((0u8, 0u8)));
        let gesture = gtk4::GestureDrag::new();
        let in_grid = {
            let grid = self.downgrade();
            move |g: &gtk4::GestureDrag, dx: f64, dy: f64| {
                let (sx, sy) = g.start_point()?;
                let p = graphene::Point::new((sx + dx) as f32, (sy + dy) as f32);
                let p = g.widget()?.compute_point(&grid.upgrade()?, &p)?;
                Some((p.x() as f64, p.y() as f64))
            }
        };
        let (grid, g0, c0, at) =
            (self.downgrade(), grab.clone(), current.clone(), in_grid.clone());
        gesture.connect_drag_begin(move |g, _, _| {
            let (Some(grid), Some((px, py))) = (grid.upgrade(), at(g, 0.0, 0.0)) else {
                return;
            };
            g.set_state(gtk4::EventSequenceState::Claimed);
            if let Some(tile) = grid.imp().tiles.borrow().iter().find(|t| t.kind == kind) {
                g0.set((px, py, tile.rect[2].target, tile.rect[3].target));
                c0.set(tile.span);
            }
            grid.imp().resizing.set(Some(kind));
            grid.animate();
        });
        let (grid, c1) = (self.downgrade(), current.clone());
        gesture.connect_drag_update(move |g, dx, dy| {
            let (Some(grid), Some((px, py))) = (grid.upgrade(), in_grid(g, dx, dy)) else {
                return;
            };
            let (gx, gy, w, h) = grab.get();
            let Some(size) = nearest_size(kind.sizes(), w + px - gx, h + py - gy) else {
                return;
            };
            if c1.replace(size) != size {
                grid.notify_resize(kind, size, false);
            }
        });
        let grid = self.downgrade();
        gesture.connect_drag_end(move |_, _, _| {
            if let Some(grid) = grid.upgrade() {
                if grid.imp().resizing.take().is_some() {
                    grid.notify_resize(kind, current.get(), true);
                    grid.animate();
                }
            }
        });
        handle.add_controller(gesture);
    }

    fn notify_resize(&self, kind: ControlWidgetKind, size: (u8, u8), done: bool) {
        let f = self.imp().on_resize.borrow().clone();
        if let Some(f) = f {
            f(kind, size, done);
        }
    }

    /// `f(control, tamaño, terminado)` mientras se tira de la esquina de una tarjeta.
    pub fn connect_resize(&self, f: Rc<dyn Fn(ControlWidgetKind, (u8, u8), bool)>) {
        *self.imp().on_resize.borrow_mut() = Some(f);
    }

    /// Avisa cada vez que las tarjetas se recolocan, para reenviar el cristal.
    pub fn connect_layout(&self, f: Rc<dyn Fn()>) {
        *self.imp().on_layout.borrow_mut() = Some(f);
    }

    /// Por dónde va lo que se arrastra (`None` = fuera de la rejilla).
    pub fn set_drag_position(&self, at: Option<(f64, f64)>) {
        self.imp().drag_at.set(at);
    }

    fn tile_at(&self, x: f64, y: f64) -> Option<ControlWidgetKind> {
        self.imp().tiles.borrow().iter().find_map(|t| {
            let r = t.rounded();
            let inside = x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h;
            (t.placed && inside).then_some(t.kind)
        })
    }

    /// Filas de la rejilla tal como se ve ahora.
    pub fn rows(&self) -> u8 {
        self.imp().rows.get()
    }

    /// Modo edición: `0`–`1`.
    pub fn edit_progress(&self) -> f64 {
        self.imp().edit.get().pos.clamp(0.0, 1.0)
    }

    /// Coloca las tarjetas según `cfg`. La que se arrastra (`dragging`) no se ve: solo su silueta; al
    /// soltarla aparece ya en su sitio.
    pub fn set_layout(
        &self,
        cfg: &ControlCenterConfig,
        editing: bool,
        dragging: Option<ControlWidgetKind>,
    ) {
        let imp = self.imp();
        let mapped = self.is_mapped();
        let was_dragging = imp.dragging.replace(dragging);
        imp.editing.set(editing);

        let end = cfg.max_row_end().max(1);
        let rows = match (editing, dragging) {
            (true, Some(_)) => (end + 1).max(EDIT_MIN_ROWS).max(imp.rows.get()),
            (true, None) => (end + 1).max(EDIT_MIN_ROWS),
            (false, _) => end,
        };
        imp.rows.set(rows);
        let content_h = span_px(end);
        imp.content_h.set(content_h);

        let mut spans: Vec<(Rc<dyn Fn((u8, u8))>, (u8, u8))> = Vec::new();
        for tile in imp.tiles.borrow_mut().iter_mut() {
            let Some(entry) = cfg.widgets.iter().find(|w| w.kind == tile.kind) else {
                tile.placed = false;
                tile.alpha.target = 0.0;
                continue;
            };
            let r = entry_rect(entry);
            // Recién añadida o recién soltada: directamente en su sitio.
            let dropped = was_dragging == Some(tile.kind) && dragging.is_none();
            let fresh = !tile.placed && tile.alpha.pos < 0.02;
            for (spring, v) in tile.rect.iter_mut().zip([r.x, r.y, r.w, r.h]) {
                if fresh || dropped || dragging == Some(tile.kind) {
                    spring.snap(v);
                } else {
                    spring.target = v;
                }
            }
            tile.alpha.target = 1.0;
            if dropped {
                tile.alpha.snap(1.0);
                // La línea blanca venía con la copia: si el puntero sigue encima, no parpadea.
                let under = imp.drag_at.take().is_some_and(|(x, y)| {
                    x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
                });
                imp.hovered.set(under.then_some(tile.kind));
                if under && editing && tile.kind.sizes().len() > 1 {
                    tile.handle_alpha.snap(1.0);
                }
            }
            tile.placed = true;
            let span = (entry.col_span, entry.row_span);
            if tile.span != span {
                tile.span = span;
                spans.push((tile.on_span.clone(), span));
            }
        }

        // Silueta de lo que se arrastra: la primera sale de golpe; al cambiar de sitio, se funden.
        {
            let mut vacancies = imp.vacancies.borrow_mut();
            let target = dragging
                .and_then(|k| cfg.widgets.iter().find(|w| w.kind == k))
                .map(|e| (entry_rect(e), tile_shape(e.kind, span_px(e.col_span), span_px(e.row_span))));
            if dragging.is_none() {
                vacancies.clear();
            }
            for v in vacancies.iter_mut() {
                let stays = target.is_some_and(|(r, _)| r == v.rect);
                v.alpha.target = if stays { 1.0 } else { 0.0 };
            }
            if let Some((rect, shape)) =
                target.filter(|(r, _)| !vacancies.iter().any(|v| v.rect == *r))
            {
                let start = if was_dragging == dragging { 0.0 } else { 1.0 };
                let alpha = Spring { target: 1.0, ..Spring::at(start) };
                vacancies.push(Vacancy { rect, shape, alpha });
            }
        }

        {
            let mut slots = imp.slots.borrow_mut();
            let n = slots.len().max(rows as usize);
            slots.resize_with(n, Default::default);
            for (r, row) in slots.iter_mut().enumerate() {
                for (c, slot) in row.iter_mut().enumerate() {
                    let free = r < rows as usize && !cfg.is_cell_occupied(c as u8, r as u8);
                    slot.target = if editing && free { 1.0 } else { 0.0 };
                }
            }
        }

        let retarget = |cell: &Cell<Spring>, v: f64, snap: bool| {
            let mut s = cell.get();
            if snap {
                s.snap(v);
            } else {
                s.target = v;
            }
            cell.set(s);
        };
        let btn_hidden = imp.edit.get().pos > 0.98;
        retarget(&imp.edit_btn_y, content_h + EDIT_BTN_GAP, btn_hidden || !mapped);
        retarget(&imp.veil_h, if editing { span_px(rows) } else { content_h }, !mapped);
        retarget(&imp.edit, if editing { 1.0 } else { 0.0 }, false);
        if let Some(btn) = imp.edit_btn.borrow().as_ref() {
            btn.set_can_target(!editing);
        }

        for (f, span) in spans {
            f(span);
        }
        self.queue_resize();
        self.animate();
    }

    /// Avanza todas las animaciones `dt` segundos (`None` = al final). `true` si algo sigue.
    fn advance(&self, dt: Option<f64>) -> bool {
        let imp = self.imp();
        let mut running = false;
        let mut step = |s: &mut Spring, omega: f64, eps: f64| match dt {
            Some(dt) => running |= s.step(dt, omega, eps),
            None => s.snap(s.target),
        };
        let editing = imp.editing.get();
        let busy = imp.dragging.get().is_some();
        let resizing = imp.resizing.get();
        let shown = resizing.or(imp.hovered.get()).filter(|_| editing && !busy);
        for tile in imp.tiles.borrow_mut().iter_mut() {
            for s in tile.rect.iter_mut() {
                step(s, MOVE_OMEGA, 0.2);
            }
            step(&mut tile.alpha, MOVE_OMEGA, 0.004);
            let handle_on = shown == Some(tile.kind) && tile.kind.sizes().len() > 1;
            tile.handle_alpha.target = if handle_on { 1.0 } else { 0.0 };
            if busy {
                tile.handle_alpha.snap(0.0);
            }
            step(&mut tile.handle_alpha, HOVER_OMEGA, 0.01);
            let hot = tile.handle_hot.get() || resizing == Some(tile.kind);
            tile.handle_thick_spring.target = if hot { 1.0 } else { 0.0 };
            step(&mut tile.handle_thick_spring, HOVER_OMEGA, 0.01);
            if tile.handle_thick.replace(tile.handle_thick_spring.pos)
                != tile.handle_thick_spring.pos
            {
                tile.handle.queue_draw();
            }
        }
        for v in imp.vacancies.borrow_mut().iter_mut() {
            step(&mut v.alpha, MOVE_OMEGA, 0.004);
        }
        imp.vacancies.borrow_mut().retain(|v| v.alpha != Spring::default());
        for s in imp.slots.borrow_mut().iter_mut().flatten() {
            step(s, MOVE_OMEGA, 0.004);
        }
        for (cell, eps) in [(&imp.edit, 0.004), (&imp.veil_h, 0.2), (&imp.edit_btn_y, 0.2)] {
            let mut s = cell.get();
            step(&mut s, MOVE_OMEGA, eps);
            cell.set(s);
        }

        // Ocultar algo bajo el puntero hace que GTK avise en el acto a los controladores, que vuelven
        // aquí: los cambios se aplican con las tarjetas ya libres.
        let edit = imp.edit.get().pos;
        let mut changes: Vec<(gtk4::Widget, bool, Option<bool>)> = Vec::new();
        for tile in imp.tiles.borrow().iter() {
            // La que se arrastra sigue viva aunque no se vea: de ella depende el arrastre.
            let visible = tile.placed || tile.alpha.pos > 0.0;
            changes.push((tile.widget.clone(), visible, None));
            changes.push((
                tile.badge.clone().upcast(),
                visible && edit > 0.0 && !busy,
                Some(editing && tile.placed),
            ));
            let handle_on = tile.handle_alpha.target > 0.0;
            changes.push((
                tile.handle.clone().upcast(),
                visible && (handle_on || tile.handle_alpha.pos > 0.0),
                Some(handle_on),
            ));
        }
        for (widget, visible, target) in changes {
            if widget.is_child_visible() != visible {
                widget.set_child_visible(visible);
            }
            if let Some(target) = target.filter(|t| *t != widget.can_target()) {
                widget.set_can_target(target);
            }
        }
        running
    }

    fn animate(&self) {
        let imp = self.imp();
        if !self.is_mapped() || !self.settings().is_gtk_enable_animations() {
            // Oculta o con «Reducir movimiento», coloca los controles de golpe.
            self.advance(None);
            self.queue_allocate();
            self.queue_draw();
            return;
        }
        self.advance(Some(0.0));
        self.queue_allocate();
        self.queue_draw();
        if imp.ticking.replace(true) {
            return;
        }
        imp.last_us.set(0);
        self.add_tick_callback(|grid, clock| {
            let imp = grid.imp();
            let now = clock.frame_time();
            let last = imp.last_us.replace(now);
            let dt = if last == 0 { 0.008 } else { ((now - last) as f64 / 1e6).clamp(0.0, 0.05) };
            let was_editing = imp.edit.get().pos > 0.0;
            let running = grid.advance(Some(dt));
            grid.queue_allocate();
            grid.queue_draw();
            if was_editing && imp.edit.get().pos <= 0.0 {
                grid.queue_resize();
            }
            if running {
                return glib::ControlFlow::Continue;
            }
            imp.ticking.set(false);
            glib::ControlFlow::Break
        });
    }

    /// Termina de golpe lo que esté en marcha (la ventana se oculta y su reloj se para).
    pub fn settle(&self) {
        self.imp().hovered.set(None);
        self.advance(None);
        self.queue_resize();
    }

    /// Todo lo que tiene que dibujar el compositor, de abajo arriba.
    pub fn glass(&self) -> Vec<GridGlass> {
        let imp = self.imp();
        let mut out = Vec::new();
        for (r, row) in imp.slots.borrow().iter().enumerate() {
            for (c, slot) in row.iter().enumerate().filter(|(_, s)| s.pos > 0.003) {
                out.push(GridGlass {
                    widget: None,
                    rect: MorphRect {
                        x: c as f64 * STRIDE,
                        y: r as f64 * STRIDE,
                        w: CC_CELL_SIZE as f64,
                        h: CC_CELL_SIZE as f64,
                    },
                    shape: GlassShape::CAPSULE,
                    alpha: slot.pos,
                    material: GlassMaterial::Slot,
                });
            }
        }
        for v in imp.vacancies.borrow().iter().filter(|v| v.alpha.pos > 0.003) {
            out.push(GridGlass {
                widget: None,
                rect: v.rect,
                shape: v.shape,
                alpha: v.alpha.pos,
                material: GlassMaterial::Vacancy,
            });
        }
        // Tarjeta invisible: estira el telón hasta la última fila de huecos.
        out.push(GridGlass {
            widget: None,
            rect: MorphRect { x: 0.0, y: 0.0, w: CC_FULL_WIDTH as f64, h: imp.veil_h.get().pos },
            shape: GlassShape::CAPSULE,
            alpha: 0.0,
            material: GlassMaterial::Glass,
        });
        let dragging = imp.dragging.get();
        let tiles = imp.tiles.borrow();
        // Las que se mueven, encima.
        for moving in [false, true] {
            for tile in tiles.iter().filter(|t| {
                t.moving() == moving && t.alpha.pos > 0.003 && Some(t.kind) != dragging
            }) {
                let rect = tile.rounded();
                out.push(GridGlass {
                    widget: Some(tile.widget.clone()),
                    rect,
                    shape: tile_shape(tile.kind, rect.w, rect.h),
                    alpha: tile.alpha.pos,
                    material: GlassMaterial::Glass,
                });
            }
        }
        out
    }
}

/// Lo que hay dentro de una tarjeta.
enum BodyParts {
    /// Círculo con icono y texto a su derecha; en 2×2, el texto baja al pie; en 1×1 no hay texto y
    /// el círculo llena la tarjeta. `under` ocupa toda la tarjeta por debajo.
    Icon { under: Option<gtk4::Widget>, circle: gtk4::Widget, text: gtk4::Widget },
    /// Un contenido que ocupa toda la tarjeta.
    Fill(gtk4::Widget),
    /// «Ahora suena».
    Media(MediaParts),
}

/// Piezas de «Ahora suena»: en 2×2, portada, texto y tres botones uno bajo otro; en 4×1, en fila y sin
/// el de retroceder; en 1×1 solo queda `small`.
#[derive(Clone)]
pub struct MediaParts {
    pub art: gtk4::Widget,
    pub info: gtk4::Widget,
    pub prev: gtk4::Widget,
    pub play: gtk4::Widget,
    pub next: gtk4::Widget,
    pub small: gtk4::Widget,
}

impl MediaParts {
    fn all(&self) -> [&gtk4::Widget; 6] {
        [&self.art, &self.info, &self.prev, &self.play, &self.next, &self.small]
    }

    /// Rectángulo y opacidad de cada pieza, en el orden de [`Self::all`].
    fn layout(w: f64, h: f64) -> [(MorphRect, f64); 6] {
        let mix = |a: f64, b: f64, p: f64| a + (b - a) * p;
        let one = CC_CELL_SIZE as f64;
        let tall = ((h - one) / STRIDE).clamp(0.0, 1.0);
        // Lo de la tarjeta grande y el icono suelto se cruzan mientras crece la primera celda.
        let big = ((w - one) / STRIDE * 1.6 - 0.3).clamp(0.0, 1.0);
        let button = |strip: f64, card: f64| {
            let (cx, cy) = (mix(w - strip, w * 0.5 + card, tall), mix(32.0, 111.0, tall));
            MorphRect { x: cx - 20.5, y: cy - 11.0, w: 41.0, h: 22.0 }
        };
        let info_x = mix(64.0, 14.0, tall);
        let info_w = mix(w - 64.0 - 82.0, w - 26.0, tall).max(1.0);
        [
            (MorphRect { x: 14.0, y: mix(12.0, 14.0, tall), w: 40.0, h: 40.0 }, big),
            (MorphRect { x: info_x, y: mix(12.5, 61.0, tall), w: info_w, h: 39.0 }, big),
            (button(58.5, -41.0), big * (tall * 2.0 - 1.0).clamp(0.0, 1.0)),
            (button(58.5, 0.0), big),
            (button(28.0, 41.0), big),
            (MorphRect { x: 0.0, y: 0.0, w: one, h: one }, 1.0 - big),
        ]
    }
}

/// Reparto del círculo (posición y lado) y del texto (x, y, opacidad) según el tamaño. El texto, de
/// `text_h` px de alto, va centrado en una fila y pegado al pie en dos.
fn icon_layout(w: f64, h: f64, text_h: f64) -> ((f64, f64), (f64, f64, f64)) {
    let mix = |a: f64, b: f64, p: f64| a + (b - a) * p.clamp(0.0, 1.0);
    let small = (CC_PILL_WIDTH as f64 - w) / STRIDE;
    let tall = (h - CC_CELL_SIZE as f64) / STRIDE;
    (
        (mix(14.0, 0.0, small), mix(36.0, CC_CELL_SIZE as f64, small)),
        (
            mix(56.0, 14.0, tall),
            mix(32.0 - text_h * 0.5, TEXT_FOOT - text_h, tall),
            ((w - 90.0) / 40.0).clamp(0.0, 1.0),
        ),
    )
}

mod body_imp {
    use super::*;

    #[derive(Default)]
    pub struct TileBody {
        pub(super) parts: RefCell<Option<BodyParts>>,
        /// Lo que crece por encima de su tamaño, desde el centro.
        pub(super) grow: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TileBody {
        const NAME: &'static str = "MalusCcTileBody";
        type Type = super::TileBody;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for TileBody {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for TileBody {
        // El tamaño lo decide la rejilla: aquí no se pide nada para poder encoger a mitad de un
        // cambio de tamaño.
        fn measure(&self, _orientation: Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let place = |w: &gtk4::Widget, x: f64, y: f64, width: i32, height: i32| {
                let min_w = w.measure(Orientation::Horizontal, -1).0;
                let width = width.max(min_w);
                let min_h = w.measure(Orientation::Vertical, width).0;
                let at = gsk::Transform::new()
                    .translate(&graphene::Point::new(x as f32, y as f32));
                w.allocate(width, height.max(min_h), -1, Some(at));
            };
            match self.parts.borrow().as_ref() {
                Some(BodyParts::Fill(child)) => place(child, 0.0, 0.0, width, height),
                Some(BodyParts::Icon { under, circle, text }) => {
                    let reparto = |text_h| icon_layout(width as f64, height as f64, text_h);
                    let ((at, side), (x, _, alpha)) = reparto(0.0);
                    if let Some(under) = under {
                        place(under, 0.0, 0.0, width, height);
                    }
                    let (at, side) = (at.round(), side.round() as i32);
                    place(circle, at, at, side, side);
                    text.set_child_visible(alpha > 0.0);
                    if alpha > 0.0 {
                        let tw = (width as f64 - x - 11.0).round() as i32;
                        let th = text.measure(Orientation::Vertical, tw).1;
                        let y = reparto(th as f64).1 .1;
                        place(text, x.round(), y.round(), tw, th);
                    }
                }
                Some(BodyParts::Media(parts)) => {
                    let layout = MediaParts::layout(width as f64, height as f64);
                    for (piece, (r, alpha)) in parts.all().into_iter().zip(layout) {
                        piece.set_child_visible(alpha > 0.0);
                        if alpha > 0.0 {
                            place(piece, r.x.round(), r.y.round(), r.w.round() as i32, r.h.round() as i32);
                        }
                    }
                }
                None => {}
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let body = self.obj();
            let k = 1.0 + self.grow.get() as f32;
            if k != 1.0 {
                let (cx, cy) = (body.width() as f32 * 0.5, body.height() as f32 * 0.5);
                snapshot.translate(&graphene::Point::new(cx * (1.0 - k), cy * (1.0 - k)));
                snapshot.scale(k, k);
            }
            match self.parts.borrow().as_ref() {
                Some(BodyParts::Fill(child)) => body.snapshot_child(child, snapshot),
                Some(BodyParts::Icon { under, circle, text }) => {
                    let (_, (_, _, alpha)) =
                        icon_layout(body.width() as f64, body.height() as f64, 0.0);
                    if let Some(under) = under {
                        body.snapshot_child(under, snapshot);
                    }
                    body.snapshot_child(circle, snapshot);
                    if text.is_child_visible() {
                        snapshot.push_opacity(alpha);
                        body.snapshot_child(text, snapshot);
                        snapshot.pop();
                    }
                }
                Some(BodyParts::Media(parts)) => {
                    let layout = MediaParts::layout(body.width() as f64, body.height() as f64);
                    for (piece, (_, alpha)) in parts.all().into_iter().zip(layout) {
                        if !piece.is_child_visible() {
                            continue;
                        }
                        // Sin capa cuando está entera: el color clave no admite mezclas.
                        if alpha < 0.997 {
                            snapshot.push_opacity(alpha);
                        }
                        body.snapshot_child(piece, snapshot);
                        if alpha < 0.997 {
                            snapshot.pop();
                        }
                    }
                }
                None => {}
            }
        }
    }
}

glib::wrapper! {
    /// Contenido de una tarjeta, que se reparte según el tamaño que tenga en cada momento.
    pub struct TileBody(ObjectSubclass<body_imp::TileBody>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl TileBody {
    fn with(parts: BodyParts) -> Self {
        let obj: Self = glib::Object::new();
        obj.set_overflow(gtk4::Overflow::Hidden);
        match &parts {
            BodyParts::Fill(child) => child.set_parent(&obj),
            BodyParts::Icon { under, circle, text } => {
                if let Some(under) = under {
                    under.set_parent(&obj);
                }
                circle.set_parent(&obj);
                text.set_parent(&obj);
                text.set_can_target(false);
            }
            BodyParts::Media(parts) => {
                for piece in parts.all() {
                    piece.set_parent(&obj);
                }
            }
        }
        *obj.imp().parts.borrow_mut() = Some(parts);
        obj
    }

    pub fn fill(child: &impl IsA<gtk4::Widget>) -> Self {
        Self::with(BodyParts::Fill(child.clone().upcast()))
    }

    pub fn media(parts: MediaParts) -> Self {
        Self::with(BodyParts::Media(parts))
    }

    pub fn icon(
        under: Option<&gtk4::Widget>,
        circle: &impl IsA<gtk4::Widget>,
        text: &impl IsA<gtk4::Widget>,
    ) -> Self {
        // El tamaño del círculo lo pone la tarjeta.
        circle.set_size_request(-1, -1);
        circle.set_halign(gtk4::Align::Fill);
        circle.set_valign(gtk4::Align::Fill);
        Self::with(BodyParts::Icon {
            under: under.cloned(),
            circle: circle.clone().upcast(),
            text: text.clone().upcast(),
        })
    }

    /// Agranda lo que se ve en la proporción `grow`, sin cambiar el reparto.
    pub fn set_grow(&self, grow: f64) {
        if self.imp().grow.replace(grow) != grow {
            self.queue_draw();
        }
    }

    /// En 1×1 el círculo es la tarjeta entera.
    pub fn set_span(&self, (cols, _): (u8, u8)) {
        if cols <= 1 {
            self.add_css_class("cct-compact");
        } else {
            self.remove_css_class("cct-compact");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_matches_the_recording_and_keeps_its_speed_when_redirected() {
        let mut s = Spring { target: 1.0, ..Spring::default() };
        let at = |ms: f64, s: &mut Spring| {
            for _ in 0..(ms as usize) {
                s.step(0.001, MOVE_OMEGA, 1e-6);
            }
            s.pos
        };
        // Medido en macOS: la mitad a ~120 ms y el 90 % a ~290 ms.
        assert!((at(124.0, &mut s) - 0.5).abs() < 0.02);
        assert!((at(166.0, &mut s) - 0.9).abs() < 0.02);

        let mut s = Spring { target: 1.0, ..Spring::default() };
        at(100.0, &mut s);
        let before = s.pos;
        s.target = 0.0;
        assert!(at(5.0, &mut s) > before, "sin frenazo al cambiar de destino");
        let mut left = 0;
        while s.step(0.008, MOVE_OMEGA, 0.004) {
            left += 1;
        }
        assert!(left < 100 && s.pos == 0.0);
    }

    #[test]
    fn cells_and_sizes_snap_to_the_nearest() {
        assert_eq!(nearest_cell(37.0, 39.0, 8), (0, 1));
        assert_eq!(nearest_cell(-50.0, 9999.0, 8), (0, 7));
        assert_eq!(nearest_cell(9999.0, -3.0, 8), (3, 0));

        let wifi = ControlWidgetKind::Wifi.sizes();
        assert_eq!(nearest_size(wifi, 140.0, 64.0), Some((2, 1)));
        assert_eq!(nearest_size(wifi, 140.0, 64.0 + 37.0), Some((2, 1)));
        assert_eq!(nearest_size(wifi, 140.0, 64.0 + 39.0), Some((2, 2)));
        assert_eq!(nearest_size(wifi, 100.0, 64.0), Some((1, 1)));
    }

    #[test]
    fn shape_and_contents_follow_the_size() {
        let wifi = ControlWidgetKind::Wifi;
        assert_eq!(tile_shape(wifi, 140.0, 64.0), GlassShape::CAPSULE);
        assert_eq!(tile_shape(wifi, 140.0, 140.0), GlassShape::MEDIA);
        let mid = tile_shape(wifi, 140.0, 102.0);
        assert!((mid.radius - 39.0).abs() < 1e-9 && (mid.exponent - 2.5).abs() < 1e-9);

        assert_eq!(icon_layout(140.0, 64.0, 30.0), ((14.0, 36.0), (56.0, 17.0, 1.0)));
        assert_eq!(icon_layout(140.0, 140.0, 30.0), ((14.0, 36.0), (14.0, TEXT_FOOT - 30.0, 1.0)));
        assert_eq!(icon_layout(140.0, 140.0, 15.0).1 .1, TEXT_FOOT - 15.0, "pegado al pie");
        assert_eq!(icon_layout(64.0, 64.0, 30.0), ((0.0, 64.0), (56.0, 17.0, 0.0)));

        let media = ControlWidgetKind::NowPlaying;
        assert_eq!(tile_shape(media, 64.0, 64.0), GlassShape::CAPSULE);
        assert_eq!(tile_shape(media, 140.0, 140.0), GlassShape::MEDIA);
        assert_eq!(tile_shape(media, 292.0, 64.0), GlassShape::SLIDER);
        let shown = |w, h| MediaParts::layout(w, h).map(|(_, alpha)| alpha > 0.5);
        assert_eq!(shown(64.0, 64.0), [false, false, false, false, false, true]);
        assert_eq!(shown(292.0, 64.0), [true, true, false, true, true, false]);
        assert_eq!(shown(140.0, 140.0), [true, true, true, true, true, false]);
    }
}

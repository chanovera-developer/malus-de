//! Bloque de dibujo interactivo y barra flotante de herramientas (Fase 4, ADR 0029):
//! 8 útiles con textura/ángulo, borrador Píxel/Objeto, colores, 8 formas con tiradores,
//! cuadros de texto y firmas reutilizables.

use super::editor::{Embed, NoteView, Object};
use super::widgets::{self, Menu};
use super::{sheets, Ui};
use gtk4::prelude::*;
use gtk4::{gdk, glib, Align, Box as GtkBox, Button, DrawingArea, Orientation};
use malus_de_common::i18n::t;
use malus_de_ui::surface::Pill;
use malus_de_ui::tokens::Rgba;
use notes_core::doc::{Block, Drawing};
use notes_core::ink::{self, Brush, Canvas, Point, Shape, ShapeKind, Signature, Stroke, TextBox};
use notes_core::when;
use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Instant;

const DEFAULT_HEIGHT: u32 = 300;
const MIN_HEIGHT: u32 = 160;
const MAX_HEIGHT: u32 = 1400;
const WIDTHS: [f64; 5] = [1.8, 3.2, 5.5, 9.5, 16.0];
const ERASER_WIDTHS: [f64; 3] = [6.0, 12.0, 22.0];
/// 12 colores del inspector rápido de formas (igual que macOS 03:45).
const INSPECTOR_COLORS: [[u8; 4]; 12] = [
    [255, 255, 255, 255],
    [160, 160, 166, 255],
    [29, 29, 31, 255],
    [52, 211, 185, 255],
    [236, 72, 153, 255],
    [124, 58, 237, 255],
    [239, 68, 68, 255],
    [249, 115, 22, 255],
    [250, 204, 21, 255],
    [34, 197, 94, 255],
    [56, 189, 248, 255],
    [37, 99, 235, 255],
];
/// 12 tonos base de la fila superior del espectro 12×10 (`notas.mov` 01:50).
const SPECTRUM_TOP: [[u8; 4]; 12] = [
    [255, 59, 48, 255],
    [255, 149, 0, 255],
    [255, 204, 0, 255],
    [52, 199, 89, 255],
    [0, 199, 190, 255],
    [48, 176, 199, 255],
    [0, 122, 255, 255],
    [88, 86, 214, 255],
    [175, 82, 222, 255],
    [255, 45, 85, 255],
    [162, 132, 94, 255],
    [29, 29, 31, 255],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Draw(Brush),
    Erase { pixel: bool },
    Select,
}

#[derive(Debug, Clone)]
pub struct ToolState {
    pub mode: Mode,
    pub width: f64,
    pub color: [u8; 4],
    pub angle: f64,
    pub shape_fill: bool,
    pub shape_stroke: bool,
    pub opacity: f64,
}

impl Default for ToolState {
    fn default() -> Self {
        Self {
            mode: Mode::Draw(Brush::Pen),
            width: WIDTHS[1],
            color: SPECTRUM_TOP[11],
            angle: 35.0,
            shape_fill: true,
            shape_stroke: true,
            opacity: 1.0,
        }
    }
}

thread_local! {
    static TOOL: RefCell<ToolState> = RefCell::new(ToolState::default());
    static DRAWING_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static ACTIVE_CANVAS: RefCell<Weak<DrawBlock>> = const { RefCell::new(Weak::new()) };
}

pub fn is_drawing_mode() -> bool {
    DRAWING_ACTIVE.get()
}

pub fn set_drawing_mode(on: bool) {
    DRAWING_ACTIVE.set(on);
}

#[derive(Clone)]
enum DragKind {
    Stroke,
    Erase,
    MoveShape { idx: usize, ox: f64, oy: f64 },
    ResizeShape { idx: usize, handle: usize },
    MoveText { idx: usize, ox: f64, oy: f64 },
    ResizeHeight { start_h: u32 },
}

pub struct DrawBlock {
    me: Weak<DrawBlock>,
    ui: Weak<Ui>,
    view: glib::WeakRef<NoteView>,
    meta: RefCell<Drawing>,
    path: Option<PathBuf>,
    canvas: RefCell<Canvas>,
    root: GtkBox,
    area: DrawingArea,
    inspector: GtkBox,
    selected_shape: Cell<Option<usize>>,
    selected_text: Cell<Option<usize>>,
    drag: RefCell<Option<DragKind>>,
    last_pt: Cell<Option<(f64, f64, Instant)>>,
    width: Cell<i32>,
}

pub fn make(ui: &Weak<Ui>, view: &NoteView, path: Option<PathBuf>, meta: &Drawing) -> Object {
    let loaded = path.as_ref().and_then(|p| ink::load(p).ok()).unwrap_or_default();
    let root = GtkBox::builder().orientation(Orientation::Vertical).focusable(true).css_classes(["nt-draw-box"]).build();
    let area = DrawingArea::builder().content_height(meta.height.max(MIN_HEIGHT) as i32).hexpand(true).build();
    let inspector = GtkBox::builder()
        .spacing(4)
        .halign(Align::Start)
        .valign(Align::Start)
        .visible(false)
        .css_classes(["nt-shape-inspector"])
        .build();
    let overlay = gtk4::Overlay::new();
    overlay.set_child(Some(&area));
    overlay.add_overlay(&inspector);
    root.append(&overlay);

    let block = Rc::new_cyclic(|me| DrawBlock {
        me: me.clone(),
        ui: ui.clone(),
        view: view.downgrade(),
        meta: RefCell::new(meta.clone()),
        path,
        canvas: RefCell::new(loaded),
        root,
        area,
        inspector,
        selected_shape: Cell::new(None),
        selected_text: Cell::new(None),
        drag: RefCell::default(),
        last_pt: Cell::new(None),
        width: Cell::new(500),
    });
    block.wire();
    ACTIVE_CANVAS.set(block.me.clone());
    Object { widget: block.root.clone().upcast(), embed: block }
}

impl Embed for DrawBlock {
    fn read(&self) -> Block {
        Block::Drawing(self.meta.borrow().clone())
    }

    fn fit(&self, width: i32) {
        self.width.set(width.max(240));
        self.root.set_size_request(width.max(240), self.meta.borrow().height.max(MIN_HEIGHT) as i32);
    }

    fn enter(&self, _from: super::editor::Enter) -> bool {
        self.root.grab_focus()
    }
}

impl DrawBlock {
    fn wire(self: &Rc<Self>) {
        let weak = self.me.clone();
        self.area.set_draw_func(move |area, cr, w, h| {
            if let Some(b) = weak.upgrade() {
                b.paint(area, cr, f64::from(w), f64::from(h));
            }
        });

        let drag = gtk4::GestureDrag::builder().button(gdk::BUTTON_PRIMARY).build();
        let weak = self.me.clone();
        drag.connect_drag_begin(move |_, x, y| {
            if let Some(b) = weak.upgrade() {
                b.on_begin(x, y);
            }
        });
        let weak = self.me.clone();
        drag.connect_drag_update(move |g, dx, dy| {
            if let (Some(b), Some((sx, sy))) = (weak.upgrade(), g.start_point()) {
                b.on_update(sx + dx, sy + dy);
            }
        });
        let weak = self.me.clone();
        drag.connect_drag_end(move |_, _, _| {
            if let Some(b) = weak.upgrade() {
                b.on_end();
            }
        });
        self.area.add_controller(drag);

        let click = gtk4::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
        let weak = self.me.clone();
        click.connect_released(move |_, n, x, y| {
            if let Some(b) = weak.upgrade() {
                b.root.grab_focus();
                ACTIVE_CANVAS.set(b.me.clone());
                if n == 2 {
                    b.on_double_click(x, y);
                }
            }
        });
        self.area.add_controller(click);

        let weak = self.me.clone();
        widgets::on_context(&self.area, move |x, y| {
            if let Some(b) = weak.upgrade() {
                b.context_menu(x, y);
            }
        });

        let keys = gtk4::EventControllerKey::new();
        let weak = self.me.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(b) = weak.upgrade() else { return glib::Propagation::Proceed };
            if matches!(key, gdk::Key::Delete | gdk::Key::BackSpace) {
                if let Some(idx) = b.selected_shape.take() {
                    let mut c = b.canvas.borrow_mut();
                    if idx < c.shapes.len() {
                        c.shapes.remove(idx);
                        drop(c);
                        b.sync_inspector();
                        b.persist();
                        return glib::Propagation::Stop;
                    }
                }
                if let Some(idx) = b.selected_text.take() {
                    let mut c = b.canvas.borrow_mut();
                    if idx < c.texts.len() {
                        c.texts.remove(idx);
                        drop(c);
                        b.persist();
                        return glib::Propagation::Stop;
                    }
                }
            }
            glib::Propagation::Proceed
        });
        self.root.add_controller(keys);
    }

    fn editable(&self) -> bool {
        self.view.upgrade().is_some_and(|v| v.is_editable())
    }

    fn on_begin(self: &Rc<Self>, x: f64, y: f64) {
        if !self.editable() {
            return;
        }
        self.root.grab_focus();
        ACTIVE_CANVAS.set(self.me.clone());
        let h = f64::from(self.area.height());
        if y >= h - 12.0 {
            *self.drag.borrow_mut() = Some(DragKind::ResizeHeight { start_h: self.meta.borrow().height });
            return;
        }
        let tool = TOOL.with(|t| t.borrow().clone());
        match tool.mode {
            Mode::Select => {
                let c = self.canvas.borrow();
                if let Some(idx) = self.selected_shape.get() {
                    if let Some(sh) = c.shapes.get(idx) {
                        for (hi, (hx, hy, _)) in sh.handles().into_iter().enumerate() {
                            if (hx - x).hypot(hy - y) <= 10.0 {
                                *self.drag.borrow_mut() = Some(DragKind::ResizeShape { idx, handle: hi });
                                return;
                            }
                        }
                    }
                }
                if let Some(idx) = c.texts.iter().rposition(|t| t.contains(x, y)) {
                    let (ox, oy) = (x - c.texts[idx].x, y - c.texts[idx].y);
                    self.selected_shape.set(None);
                    self.selected_text.set(Some(idx));
                    *self.drag.borrow_mut() = Some(DragKind::MoveText { idx, ox, oy });
                    self.sync_inspector();
                    self.area.queue_draw();
                    return;
                }
                if let Some(idx) = c.shapes.iter().rposition(|s| s.contains(x, y, 8.0)) {
                    let (ox, oy) = (x - c.shapes[idx].x, y - c.shapes[idx].y);
                    self.selected_text.set(None);
                    self.selected_shape.set(Some(idx));
                    *self.drag.borrow_mut() = Some(DragKind::MoveShape { idx, ox, oy });
                    self.sync_inspector();
                    self.area.queue_draw();
                    return;
                }
                self.selected_shape.set(None);
                self.selected_text.set(None);
                self.sync_inspector();
                self.area.queue_draw();
            }
            Mode::Erase { pixel } => {
                *self.drag.borrow_mut() = Some(DragKind::Erase);
                let mut c = self.canvas.borrow_mut();
                let changed = if pixel { c.erase_pixel(x, y, tool.width * 2.2) } else { c.erase_object(x, y, tool.width * 2.2) };
                if changed {
                    self.area.queue_draw();
                }
            }
            Mode::Draw(brush) => {
                self.selected_shape.set(None);
                self.selected_text.set(None);
                self.sync_inspector();
                let seed = (x as u32).wrapping_mul(2654435761) ^ (y as u32).wrapping_mul(40503);
                let stroke = Stroke {
                    brush,
                    color: tool.color,
                    width: tool.width,
                    angle: tool.angle,
                    seed: seed.max(1),
                    points: vec![Point { x, y, p: 1.0 }],
                };
                self.canvas.borrow_mut().strokes.push(stroke);
                self.last_pt.set(Some((x, y, Instant::now())));
                *self.drag.borrow_mut() = Some(DragKind::Stroke);
                self.area.queue_draw();
            }
        }
    }

    fn on_update(self: &Rc<Self>, x: f64, y: f64) {
        let Some(kind) = self.drag.borrow().clone() else { return };
        match kind {
            DragKind::ResizeHeight { start_h } => {
                let nh = (y.round().clamp(f64::from(MIN_HEIGHT), f64::from(MAX_HEIGHT)) as u32).max(MIN_HEIGHT);
                if nh != start_h {
                    self.meta.borrow_mut().height = nh;
                    self.area.set_content_height(nh as i32);
                    self.root.set_size_request(self.width.get(), nh as i32);
                }
            }
            DragKind::Stroke => {
                let p = if let Some((lx, ly, lt)) = self.last_pt.get() {
                    let dt = lt.elapsed().as_secs_f64().max(0.004);
                    let dist = (x - lx).hypot(y - ly);
                    if dist < 1.5 {
                        return;
                    }
                    let vel = (dist / dt).clamp(40.0, 1400.0);
                    (1.35 - (vel - 40.0) / 1400.0).clamp(0.45, 1.35)
                } else {
                    1.0
                };
                self.last_pt.set(Some((x, y, Instant::now())));
                if let Some(s) = self.canvas.borrow_mut().strokes.last_mut() {
                    s.points.push(Point { x, y, p });
                }
                self.area.queue_draw();
            }
            DragKind::Erase => {
                let tool = TOOL.with(|t| t.borrow().clone());
                let pixel = matches!(tool.mode, Mode::Erase { pixel: true });
                let mut c = self.canvas.borrow_mut();
                let changed = if pixel { c.erase_pixel(x, y, tool.width * 2.2) } else { c.erase_object(x, y, tool.width * 2.2) };
                if changed {
                    self.area.queue_draw();
                }
            }
            DragKind::MoveShape { idx, ox, oy } => {
                if let Some(sh) = self.canvas.borrow_mut().shapes.get_mut(idx) {
                    sh.x = x - ox;
                    sh.y = y - oy;
                }
                self.area.queue_draw();
            }
            DragKind::MoveText { idx, ox, oy } => {
                if let Some(tb) = self.canvas.borrow_mut().texts.get_mut(idx) {
                    tb.x = x - ox;
                    tb.y = y - oy;
                }
                self.area.queue_draw();
            }
            DragKind::ResizeShape { idx, handle } => {
                if let Some(sh) = self.canvas.borrow_mut().shapes.get_mut(idx) {
                    apply_handle(sh, handle, x, y);
                }
                self.area.queue_draw();
            }
        }
    }

    fn on_end(&self) {
        if self.drag.take().is_some() {
            self.last_pt.set(None);
            self.sync_inspector();
            self.persist();
        }
    }

    fn on_double_click(self: &Rc<Self>, x: f64, y: f64) {
        if !self.editable() {
            return;
        }
        let found = self.canvas.borrow().texts.iter().rposition(|t| t.contains(x, y));
        let Some(idx) = found else { return };
        let current = self.canvas.borrow().texts[idx].text.clone();
        let Some(ui) = self.ui.upgrade() else { return };
        let me = self.me.clone();
        sheets::ask_name(&ui.shell.parent(), t("notes.draw_text"), &current, move |txt| {
            if let Some(b) = me.upgrade() {
                if let Some(tb) = b.canvas.borrow_mut().texts.get_mut(idx) {
                    tb.text = txt.to_string();
                }
                b.persist();
            }
        });
    }

    pub fn add_shape(&self, kind: ShapeKind) {
        let tool = TOOL.with(|t| t.borrow().clone());
        let w = f64::from(self.area.width().max(400));
        let h = f64::from(self.area.height().max(240));
        let mut sh = Shape {
            id: notes_core::new_id(),
            kind,
            x: (w - 150.0) * 0.5,
            y: (h - 105.0) * 0.5,
            w: 150.0,
            h: if matches!(kind, ShapeKind::Line | ShapeKind::Arrow) { 0.0 } else { 105.0 },
            stroke: tool.shape_stroke.then_some(tool.color),
            fill: tool.shape_fill.then_some([tool.color[0], tool.color[1], tool.color[2], 48]),
            line_width: tool.width.clamp(1.5, 10.0),
            opacity: tool.opacity,
            param: match kind {
                ShapeKind::Star => 5.0,
                ShapeKind::Polygon => 6.0,
                ShapeKind::Line | ShapeKind::Arrow => 0.0,
                _ => 0.22,
            },
        };
        if matches!(kind, ShapeKind::Line | ShapeKind::Arrow) {
            sh.fill = None;
            sh.stroke = Some(tool.color);
        }
        let mut c = self.canvas.borrow_mut();
        c.shapes.push(sh);
        let idx = c.shapes.len() - 1;
        drop(c);
        TOOL.with(|t| t.borrow_mut().mode = Mode::Select);
        self.selected_shape.set(Some(idx));
        self.sync_inspector();
        self.persist();
    }

    pub fn add_text(&self, text: String) {
        let tool = TOOL.with(|t| t.borrow().clone());
        let w = f64::from(self.area.width().max(400));
        let h = f64::from(self.area.height().max(240));
        let mut c = self.canvas.borrow_mut();
        c.texts.push(TextBox {
            id: notes_core::new_id(),
            x: (w - 220.0) * 0.5,
            y: (h - 40.0) * 0.5,
            w: 220.0,
            text,
            color: tool.color,
            size: 16.0,
        });
        let idx = c.texts.len() - 1;
        drop(c);
        TOOL.with(|t| t.borrow_mut().mode = Mode::Select);
        self.selected_text.set(Some(idx));
        self.persist();
    }

    pub fn insert_signature(&self, sig: &Signature) {
        let w = f64::from(self.area.width().max(400));
        let h = f64::from(self.area.height().max(240));
        let (ox, oy) = ((w - 240.0) * 0.5, (h - 90.0) * 0.5);
        let mut c = self.canvas.borrow_mut();
        for s in &sig.strokes {
            let mut copy = s.clone();
            for p in &mut copy.points {
                p.x += ox;
                p.y += oy;
            }
            c.strokes.push(copy);
        }
        drop(c);
        self.persist();
    }

    pub fn clear(&self) {
        *self.canvas.borrow_mut() = Canvas::default();
        self.selected_shape.set(None);
        self.selected_text.set(None);
        self.sync_inspector();
        self.persist();
    }

    /// Cápsula flotante contextual pegada a la forma seleccionada (`notas.mov` 03:27–04:15).
    fn sync_inspector(&self) {
        while let Some(child) = self.inspector.first_child() {
            self.inspector.remove(&child);
        }
        let Some(idx) = self.selected_shape.get() else {
            self.inspector.set_visible(false);
            return;
        };
        let shape = {
            let c = self.canvas.borrow();
            let Some(sh) = c.shapes.get(idx) else {
                self.inspector.set_visible(false);
                return;
            };
            sh.clone()
        };

        let is_line = matches!(shape.kind, ShapeKind::Line | ShapeKind::Arrow);
        let cx = shape.x + shape.w * 0.5;
        let top_y = shape.y.min(shape.y + shape.h);
        let bot_y = shape.y.max(shape.y + shape.h);
        let area_w = f64::from(self.area.width().max(400));
        let area_h = f64::from(self.area.height().max(200));
        let bar_w = if is_line { 76.0 } else { 132.0 };
        let mx = (cx - bar_w * 0.5).clamp(8.0, (area_w - bar_w - 8.0).max(8.0));
        let my = if top_y > 46.0 { top_y - 42.0 } else { (bot_y + 10.0).min((area_h - 42.0).max(8.0)) };
        self.inspector.set_margin_start(mx as i32);
        self.inspector.set_margin_top(my as i32);

        // Botón de relleno (solo formas cerradas)
        if !is_line {
            let fill_da = swatch_dot(shape.fill, false);
            let fill_btn = Button::builder()
                .child(&fill_da)
                .has_frame(false)
                .tooltip_text(t("notes.draw_fill"))
                .css_classes(["nt-tool"])
                .build();
            let me = self.me.clone();
            fill_btn.connect_clicked(move |btn| {
                if let Some(b) = me.upgrade() {
                    b.open_shape_color_popover(btn, idx, true);
                }
            });
            self.inspector.append(&fill_btn);
        }

        // Botón de trazo + grosor
        let stroke_da = swatch_dot(shape.stroke, true);
        let stroke_btn = Button::builder()
            .child(&stroke_da)
            .has_frame(false)
            .tooltip_text(t("notes.draw_stroke"))
            .css_classes(["nt-tool"])
            .build();
        let me = self.me.clone();
        stroke_btn.connect_clicked(move |btn| {
            if let Some(b) = me.upgrade() {
                b.open_shape_color_popover(btn, idx, false);
            }
        });
        self.inspector.append(&stroke_btn);

        // Botón de opacidad
        let op_da = DrawingArea::builder().content_width(18).content_height(18).build();
        op_da.set_draw_func(|a, cr, w, h| {
            let c = a.color();
            cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), 0.75);
            cr.set_line_width(1.6);
            cr.set_dash(&[2.5, 2.5], 0.0);
            cr.arc(f64::from(w) * 0.5, f64::from(h) * 0.5, 6.5, 0.0, 2.0 * PI);
            let _ = cr.stroke();
        });
        let op_btn = Button::builder()
            .child(&op_da)
            .has_frame(false)
            .tooltip_text(t("notes.draw_opacity"))
            .css_classes(["nt-tool"])
            .build();
        let me = self.me.clone();
        op_btn.connect_clicked(move |btn| {
            if let Some(b) = me.upgrade() {
                b.open_shape_opacity_popover(btn, idx);
            }
        });
        self.inspector.append(&op_btn);

        // Botón Aa: texto centrado sobre la forma (formas cerradas)
        if !is_line {
            let aa_btn = Button::builder()
                .label("Aa")
                .has_frame(false)
                .tooltip_text(t("notes.draw_text"))
                .css_classes(["nt-tool", "nt-insp-aa"])
                .build();
            let me = self.me.clone();
            aa_btn.connect_clicked(move |_| {
                let Some(b) = me.upgrade() else { return };
                let Some(ui) = b.ui.upgrade() else { return };
                let me2 = b.me.clone();
                let (tx, ty, tw) = {
                    let c = b.canvas.borrow();
                    c.shapes.get(idx).map(|s| (s.x + 12.0, s.y + s.h * 0.5 - 12.0, (s.w - 24.0).max(80.0))).unwrap_or((80.0, 80.0, 140.0))
                };
                sheets::ask_name(&ui.shell.parent(), t("notes.draw_text"), "", move |txt| {
                    if let Some(b) = me2.upgrade() {
                        let color = TOOL.with(|t| t.borrow().color);
                        b.canvas.borrow_mut().texts.push(TextBox {
                            id: notes_core::new_id(),
                            x: tx,
                            y: ty,
                            w: tw,
                            text: txt.to_string(),
                            color,
                            size: 15.0,
                        });
                        b.persist();
                    }
                });
            });
            self.inspector.append(&aa_btn);
        }

        self.inspector.set_visible(true);
    }

    /// Popover de relleno o trazo sobre una forma seleccionada (`notas.mov` 03:37, 03:45, 04:05).
    fn open_shape_color_popover(&self, anchor: &Button, idx: usize, is_fill: bool) {
        let current = {
            let c = self.canvas.borrow();
            c.shapes.get(idx).and_then(|s| if is_fill { s.fill } else { s.stroke })
        };
        let cur_w = self.canvas.borrow().shapes.get(idx).map_or(3.0, |s| s.line_width);
        let me_all = self.me.clone();
        widgets::open_bubble(anchor, true, move |pop, body| {
            let root = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(8)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(6)
                .margin_end(6)
                .build();

            let grid = gtk4::FlowBox::builder()
                .max_children_per_line(6)
                .min_children_per_line(6)
                .column_spacing(6)
                .row_spacing(6)
                .selection_mode(gtk4::SelectionMode::None)
                .build();
            for col in INSPECTOR_COLORS {
                let sel = current.is_some_and(|cur| cur[0] == col[0] && cur[1] == col[1] && cur[2] == col[2]);
                let da = DrawingArea::builder().content_width(24).content_height(24).build();
                da.set_draw_func(move |_, cr, w, h| {
                    let (cx, cy) = (f64::from(w) * 0.5, f64::from(h) * 0.5);
                    cr.arc(cx, cy, 10.0, 0.0, 2.0 * PI);
                    cr.set_source_rgb(f64::from(col[0]) / 255.0, f64::from(col[1]) / 255.0, f64::from(col[2]) / 255.0);
                    let _ = cr.fill_preserve();
                    cr.set_source_rgba(0.5, 0.5, 0.5, 0.35);
                    cr.set_line_width(1.0);
                    let _ = cr.stroke();
                    if sel {
                        cr.arc(cx, cy, 6.0, 0.0, 2.0 * PI);
                        cr.set_source_rgb(1.0, 1.0, 1.0);
                        cr.set_line_width(2.0);
                        let _ = cr.stroke();
                    }
                });
                let cb = Button::builder().child(&da).has_frame(false).css_classes(["nt-dot"]).build();
                let (me, p) = (me_all.clone(), pop.clone());
                cb.connect_clicked(move |_| {
                    if let Some(b) = me.upgrade() {
                        if let Some(sh) = b.canvas.borrow_mut().shapes.get_mut(idx) {
                            if is_fill {
                                sh.fill = Some([col[0], col[1], col[2], 185]);
                            } else {
                                sh.stroke = Some(col);
                            }
                        }
                        b.sync_inspector();
                        b.persist();
                    }
                    p.popdown();
                });
                grid.insert(&cb, -1);
            }
            root.append(&grid);

            let none_label = t(if is_fill { "notes.draw_no_fill" } else { "notes.draw_no_stroke" });
            let (none_pill, none_btn) = malus_de_ui::button::pill(none_label, Pill::Soft);
            none_pill.set_halign(Align::Center);
            let (me, p) = (me_all.clone(), pop.clone());
            none_btn.connect_clicked(move |_| {
                if let Some(b) = me.upgrade() {
                    if let Some(sh) = b.canvas.borrow_mut().shapes.get_mut(idx) {
                        if is_fill { sh.fill = None; } else { sh.stroke = None; }
                    }
                    b.sync_inspector();
                    b.persist();
                }
                p.popdown();
            });
            root.append(&none_pill);

            if !is_fill {
                let step_row = GtkBox::builder().spacing(8).halign(Align::Center).valign(Align::Center).build();
                let minus = Button::builder().label("−").has_frame(false).css_classes(["nt-tool"]).build();
                let pt_lbl = gtk4::Label::builder().label(format!("{} pt", cur_w.round() as i32)).width_chars(5).build();
                let plus = Button::builder().label("+").has_frame(false).css_classes(["nt-tool"]).build();
                for (btn, delta) in [(&minus, -1.0), (&plus, 1.0)] {
                    let (me, lbl) = (me_all.clone(), pt_lbl.clone());
                    btn.connect_clicked(move |_| {
                        if let Some(b) = me.upgrade() {
                            let nw = if let Some(sh) = b.canvas.borrow_mut().shapes.get_mut(idx) {
                                sh.line_width = (sh.line_width + delta).clamp(1.0, 24.0);
                                sh.line_width
                            } else {
                                return;
                            };
                            lbl.set_label(&format!("{} pt", nw.round() as i32));
                            b.persist();
                        }
                    });
                }
                step_row.append(&minus);
                step_row.append(&pt_lbl);
                step_row.append(&plus);
                root.append(&step_row);
            }

            body.append(&root);
        });
    }

    fn open_shape_opacity_popover(&self, anchor: &Button, idx: usize) {
        let cur = self.canvas.borrow().shapes.get(idx).map_or(1.0, |s| s.opacity);
        let me = self.me.clone();
        widgets::open_bubble(anchor, true, move |_pop, body| {
            let box_ = GtkBox::builder().spacing(8).margin_top(6).margin_bottom(6).margin_start(8).margin_end(8).build();
            let scale = gtk4::Scale::with_range(Orientation::Horizontal, 0.15, 1.0, 0.05);
            scale.set_width_request(150);
            scale.set_value(cur);
            let me = me.clone();
            scale.connect_value_changed(move |sc| {
                if let Some(b) = me.upgrade() {
                    if let Some(sh) = b.canvas.borrow_mut().shapes.get_mut(idx) {
                        sh.opacity = sc.value();
                    }
                    b.persist();
                }
            });
            box_.append(&scale);
            body.append(&box_);
        });
    }

    fn remove(&self) {
        if let Some(view) = self.view.upgrade().filter(|v| v.is_editable()) {
            if let Some(line) = view.note().line_of(&self.root) {
                view.rewrite((line, 0), |blocks| {
                    blocks.remove(line);
                });
                view.grab_focus();
            }
        }
    }

    fn persist(&self) {
        self.area.queue_draw();
        if let Some(path) = self.path.clone() {
            let canvas = self.canvas.borrow().clone();
            gtk4::gio::spawn_blocking(move || {
                if let Err(e) = ink::save(&path, &canvas) {
                    tracing::warn!("No se pudo guardar el dibujo: {e}");
                }
            });
        }
        if let Some(ui) = self.ui.upgrade() {
            if let Some(id) = ui.note.borrow().clone() {
                ui.store.borrow_mut().touch(&id, when::now());
                ui.touched();
            }
        }
    }

    fn context_menu(self: &Rc<Self>, x: f64, y: f64) {
        if !self.editable() {
            return;
        }
        let m = Menu::new();
        let me = self.me.clone();
        m.item(t("notes.draw_clear"), "", false, move || {
            if let Some(b) = me.upgrade() {
                b.clear();
            }
        });
        m.sep();
        let me = self.me.clone();
        m.item(t("notes.draw_delete"), "trash", false, move || {
            if let Some(b) = me.upgrade() {
                b.remove();
            }
        });
        m.popup(&self.area, Some((x, y)));
    }

    fn paint(&self, area: &DrawingArea, cr: &gtk4::cairo::Context, w: f64, h: f64) {
        let c = area.color();
        let fg = |a: f64| Rgba::new(c.red().into(), c.green().into(), c.blue().into(), a);
        malus_de_ui::shape::squircle(cr, 0.0, 0.0, w, h, 11.0);
        malus_de_ui::shape::fill(cr, fg(0.032));
        if cr.save().is_ok() {
            malus_de_ui::shape::squircle(cr, 1.0, 1.0, w - 2.0, h - 2.0, 10.0);
            cr.clip();
            paint_canvas(cr, &self.canvas.borrow(), self.selected_shape.get(), self.selected_text.get());
            let _ = cr.restore();
        }
        // Pequeña asa abajo para cambiar el alto del lienzo.
        malus_de_ui::shape::squircle(cr, (w - 44.0) * 0.5, h - 7.0, 44.0, 4.0, 2.0);
        malus_de_ui::shape::fill(cr, fg(0.22));
        malus_de_ui::shape::hairline(cr, 0.0, 0.0, w, h, 11.0, fg(if self.root.has_focus() { 0.35 } else { 0.12 }));
    }
}

fn apply_handle(sh: &mut Shape, handle: usize, x: f64, y: f64) {
    if matches!(sh.kind, ShapeKind::Line | ShapeKind::Arrow) {
        match handle {
            0 => {
                let (ex, ey) = (sh.x + sh.w, sh.y + sh.h);
                sh.x = x;
                sh.y = y;
                sh.w = ex - x;
                sh.h = ey - y;
            }
            1 => {
                sh.w = x - sh.x;
                sh.h = y - sh.y;
            }
            _ => {
                let my = sh.y + sh.h * 0.5;
                sh.param = ((y - my) / 60.0).clamp(-1.8, 1.8);
            }
        }
        return;
    }
    if handle == 8 {
        sh.param = match sh.kind {
            ShapeKind::Star => (((x - sh.x) / sh.w.max(1.0)) * 9.0 + 3.0).round().clamp(3.0, 12.0),
            ShapeKind::Polygon => (((x - sh.x) / sh.w.max(1.0)) * 7.0 + 3.0).round().clamp(3.0, 10.0),
            _ => ((x - sh.x) / sh.w.max(1.0)).clamp(0.05, 0.85),
        };
        return;
    }
    let (r, b) = (sh.x + sh.w, sh.y + sh.h);
    match handle {
        0 => { sh.x = x.min(r - 20.0); sh.y = y.min(b - 20.0); sh.w = r - sh.x; sh.h = b - sh.y; }
        1 => { sh.y = y.min(b - 20.0); sh.h = b - sh.y; }
        2 => { sh.w = (x - sh.x).max(20.0); sh.y = y.min(b - 20.0); sh.h = b - sh.y; }
        3 => { sh.w = (x - sh.x).max(20.0); }
        4 => { sh.w = (x - sh.x).max(20.0); sh.h = (y - sh.y).max(20.0); }
        5 => { sh.h = (y - sh.y).max(20.0); }
        6 => { sh.x = x.min(r - 20.0); sh.w = r - sh.x; sh.h = (y - sh.y).max(20.0); }
        7 => { sh.x = x.min(r - 20.0); sh.w = r - sh.x; }
        _ => {}
    }
}

/// Dibuja un `Canvas` completo en un contexto Cairo (sirve para el editor, miniaturas y PDF).
pub fn paint_canvas(cr: &gtk4::cairo::Context, canvas: &Canvas, sel_shape: Option<usize>, sel_text: Option<usize>) {
    for stroke in &canvas.strokes {
        paint_stroke(cr, stroke);
    }
    for (i, sh) in canvas.shapes.iter().enumerate() {
        paint_shape(cr, sh, sel_shape == Some(i));
    }
    for (i, tb) in canvas.texts.iter().enumerate() {
        paint_text(cr, tb, sel_text == Some(i));
    }
}

fn paint_stroke(cr: &gtk4::cairo::Context, s: &Stroke) {
    if s.points.is_empty() {
        return;
    }
    let [r, g, b, a] = s.color;
    let alpha = (f64::from(a) / 255.0) * s.brush.base_alpha();
    cr.set_source_rgba(f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0, alpha);
    cr.set_line_cap(match s.brush {
        Brush::Marker | Brush::Calligraphy => gtk4::cairo::LineCap::Butt,
        _ => gtk4::cairo::LineCap::Round,
    });
    cr.set_line_join(gtk4::cairo::LineJoin::Round);

    if s.points.len() == 1 {
        let p = s.points[0];
        cr.arc(p.x, p.y, (s.width * 0.5).max(1.0), 0.0, 2.0 * PI);
        let _ = cr.fill();
        return;
    }

    match s.brush {
        Brush::Pencil | Brush::Crayon => {
            // Textura estable derivada de `seed`.
            let mut rng = s.seed.max(1);
            let grain = if s.brush == Brush::Crayon { 5 } else { 3 };
            for w in s.points.windows(2) {
                for g_i in 0..grain {
                    rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                    let jx = ((rng & 255) as f64 / 255.0 - 0.5) * s.width * 0.9;
                    let jy = (((rng >> 8) & 255) as f64 / 255.0 - 0.5) * s.width * 0.9;
                    cr.set_line_width((s.width * if g_i == 0 { 0.65 } else { 0.35 }).max(0.8));
                    cr.move_to(w[0].x + jx, w[0].y + jy);
                    cr.line_to(w[1].x + jx, w[1].y + jy);
                    let _ = cr.stroke();
                }
            }
        }
        Brush::Calligraphy => {
            let rad = s.angle.to_radians();
            let (nx, ny) = (rad.cos() * s.width * 0.8, rad.sin() * s.width * 0.8);
            for w in s.points.windows(2) {
                cr.move_to(w[0].x - nx, w[0].y - ny);
                cr.line_to(w[0].x + nx, w[0].y + ny);
                cr.line_to(w[1].x + nx, w[1].y + ny);
                cr.line_to(w[1].x - nx, w[1].y - ny);
                cr.close_path();
                let _ = cr.fill();
            }
        }
        Brush::Watercolor => {
            for pass in 0..3 {
                cr.set_source_rgba(f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0, alpha * (0.45 - f64::from(pass) * 0.1));
                cr.set_line_width(s.width * (1.2 + f64::from(pass) * 0.65));
                cr.move_to(s.points[0].x, s.points[0].y);
                for p in &s.points[1..] {
                    cr.line_to(p.x, p.y);
                }
                let _ = cr.stroke();
            }
        }
        Brush::Fountain => {
            for w in s.points.windows(2) {
                let lw = (s.width * ((w[0].p + w[1].p) * 0.5)).max(1.0);
                cr.set_line_width(lw);
                cr.move_to(w[0].x, w[0].y);
                cr.line_to(w[1].x, w[1].y);
                let _ = cr.stroke();
            }
        }
        Brush::Marker => {
            cr.set_line_width(s.width * 2.4);
            cr.move_to(s.points[0].x, s.points[0].y);
            for p in &s.points[1..] {
                cr.line_to(p.x, p.y);
            }
            let _ = cr.stroke();
        }
        Brush::Pen | Brush::Monoline => {
            cr.set_line_width(s.width);
            cr.move_to(s.points[0].x, s.points[0].y);
            for w in s.points.windows(2) {
                let mx = (w[0].x + w[1].x) * 0.5;
                let my = (w[0].y + w[1].y) * 0.5;
                cr.curve_to(w[0].x, w[0].y, w[0].x, w[0].y, mx, my);
            }
            if let Some(last) = s.points.last() {
                cr.line_to(last.x, last.y);
            }
            let _ = cr.stroke();
        }
    }
}

fn paint_shape(cr: &gtk4::cairo::Context, sh: &Shape, selected: bool) {
    let op = sh.opacity.clamp(0.05, 1.0);
    let set_col = |c: [u8; 4]| cr.set_source_rgba(f64::from(c[0]) / 255.0, f64::from(c[1]) / 255.0, f64::from(c[2]) / 255.0, (f64::from(c[3]) / 255.0) * op);
    match sh.kind {
        ShapeKind::Line | ShapeKind::Arrow => {
            let (x0, y0, x1, y1) = (sh.x, sh.y, sh.x + sh.w, sh.y + sh.h);
            let cx = (x0 + x1) * 0.5;
            let cy = (y0 + y1) * 0.5 + sh.param * 60.0;
            if let Some(col) = sh.stroke {
                set_col(col);
                cr.set_line_width(sh.line_width);
                cr.set_line_cap(gtk4::cairo::LineCap::Round);
                cr.move_to(x0, y0);
                cr.curve_to(cx, cy, cx, cy, x1, y1);
                let _ = cr.stroke();
                if sh.kind == ShapeKind::Arrow {
                    let ang = (y1 - cy).atan2(x1 - cx);
                    let head = 11.0 + sh.line_width * 1.4;
                    cr.move_to(x1, y1);
                    cr.line_to(x1 - head * (ang - 0.45).cos(), y1 - head * (ang - 0.45).sin());
                    cr.move_to(x1, y1);
                    cr.line_to(x1 - head * (ang + 0.45).cos(), y1 - head * (ang + 0.45).sin());
                    let _ = cr.stroke();
                }
            }
        }
        kind => {
            shape_path(cr, kind, sh.x, sh.y, sh.w, sh.h, sh.param);
            if let Some(fill) = sh.fill {
                set_col(fill);
                let _ = cr.fill_preserve();
            }
            if let Some(stroke) = sh.stroke {
                set_col(stroke);
                cr.set_line_width(sh.line_width);
                let _ = cr.stroke();
            } else {
                cr.new_path();
            }
        }
    }
    if selected {
        for (hx, hy, green) in sh.handles() {
            cr.arc(hx, hy, 5.2, 0.0, 2.0 * PI);
            if green {
                cr.set_source_rgb(0.20, 0.78, 0.35);
            } else {
                cr.set_source_rgb(0.0, 0.48, 1.0);
            }
            let _ = cr.fill_preserve();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.6);
            let _ = cr.stroke();
        }
    }
}

fn shape_path(cr: &gtk4::cairo::Context, kind: ShapeKind, x: f64, y: f64, w: f64, h: f64, param: f64) {
    match kind {
        ShapeKind::Rect => cr.rectangle(x, y, w, h),
        ShapeKind::RoundedRect => malus_de_ui::shape::squircle(cr, x, y, w, h, w.min(h) * param.clamp(0.05, 0.45)),
        ShapeKind::Oval => {
            if cr.save().is_ok() {
                cr.translate(x + w * 0.5, y + h * 0.5);
                cr.scale((w * 0.5).max(1.0), (h * 0.5).max(1.0));
                cr.arc(0.0, 0.0, 1.0, 0.0, 2.0 * PI);
                let _ = cr.restore();
            }
        }
        ShapeKind::SpeechBubble => {
            let r = (w.min(h) * 0.22).min(24.0);
            let tail_x = x + w * param.clamp(0.15, 0.85);
            cr.new_sub_path();
            cr.arc(x + w - r, y + r, r, -PI * 0.5, 0.0);
            cr.arc(x + w - r, y + h - r, r, 0.0, PI * 0.5);
            cr.line_to((tail_x + 12.0).min(x + w - r), y + h);
            cr.line_to(tail_x, y + h + 18.0);
            cr.line_to((tail_x - 10.0).max(x + r), y + h);
            cr.arc(x + r, y + h - r, r, PI * 0.5, PI);
            cr.arc(x + r, y + r, r, PI, 1.5 * PI);
            cr.close_path();
        }
        ShapeKind::Star => {
            let pts = param.round().clamp(3.0, 12.0) as usize;
            let (cx, cy, rx, ry) = (x + w * 0.5, y + h * 0.5, w * 0.5, h * 0.5);
            for i in 0..(pts * 2) {
                let a = -PI * 0.5 + (i as f64) * PI / (pts as f64);
                let k = if i % 2 == 0 { 1.0 } else { 0.44 };
                let (px, py) = (cx + rx * k * a.cos(), cy + ry * k * a.sin());
                if i == 0 { cr.move_to(px, py) } else { cr.line_to(px, py) }
            }
            cr.close_path();
        }
        ShapeKind::Polygon => {
            let sides = param.round().clamp(3.0, 10.0) as usize;
            let (cx, cy, rx, ry) = (x + w * 0.5, y + h * 0.5, w * 0.5, h * 0.5);
            for i in 0..sides {
                let a = -PI * 0.5 + (i as f64) * 2.0 * PI / (sides as f64);
                let (px, py) = (cx + rx * a.cos(), cy + ry * a.sin());
                if i == 0 { cr.move_to(px, py) } else { cr.line_to(px, py) }
            }
            cr.close_path();
        }
        ShapeKind::Line | ShapeKind::Arrow => {}
    }
}

fn paint_text(cr: &gtk4::cairo::Context, tb: &TextBox, selected: bool) {
    let layout = pangocairo::functions::create_layout(cr);
    let mut font = gtk4::pango::FontDescription::from_string("Inter");
    font.set_absolute_size(tb.size * f64::from(gtk4::pango::SCALE));
    layout.set_font_description(Some(&font));
    layout.set_width((tb.w * f64::from(gtk4::pango::SCALE)) as i32);
    layout.set_text(&tb.text);
    let [r, g, b, a] = tb.color;
    cr.set_source_rgba(f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0, f64::from(a) / 255.0);
    cr.move_to(tb.x, tb.y);
    pangocairo::functions::show_layout(cr, &layout);
    if selected {
        let (_, ink) = layout.pixel_extents();
        let h = f64::from(ink.height()).max(26.0);
        malus_de_ui::shape::squircle(cr, tb.x - 5.0, tb.y - 4.0, tb.w + 10.0, h + 8.0, 6.0);
        cr.set_source_rgb(0.0, 0.48, 1.0);
        cr.set_line_width(1.5);
        let _ = cr.stroke();
    }
}

/// Genera una miniatura Cairo de un dibujo para la lista de notas, galería o explorador.
pub fn render_thumb(canvas: &Canvas, width: i32, height: i32) -> Option<gtk4::cairo::ImageSurface> {
    if canvas.is_empty() {
        return None;
    }
    let surface = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, width, height).ok()?;
    let cr = gtk4::cairo::Context::new(&surface).ok()?;
    cr.set_source_rgb(1.0, 1.0, 1.0);
    let _ = cr.paint();
    if let Some((bx, by, bw, bh)) = canvas.bounds() {
        let pad = 10.0;
        let sx = (f64::from(width) - 2.0 * pad) / bw;
        let sy = (f64::from(height) - 2.0 * pad) / bh;
        let scale = sx.min(sy).min(1.5);
        let tx = (f64::from(width) - bw * scale) * 0.5 - bx * scale;
        let ty = (f64::from(height) - bh * scale) * 0.5 - by * scale;
        cr.translate(tx, ty);
        cr.scale(scale, scale);
        paint_canvas(&cr, canvas, None, None);
    }
    Some(surface)
}

// ---- Auxiliares visuales de la barra e inspector ----

fn swatch_dot(color: Option<[u8; 4]>, is_stroke: bool) -> DrawingArea {
    let da = DrawingArea::builder().content_width(18).content_height(18).build();
    da.set_draw_func(move |a, cr, w, h| {
        let (cx, cy) = (f64::from(w) * 0.5, f64::from(h) * 0.5);
        match color {
            Some([r, g, b, _]) => {
                cr.set_source_rgb(f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0);
                if is_stroke {
                    cr.set_line_width(2.4);
                    cr.arc(cx, cy, 6.2, 0.0, 2.0 * PI);
                    let _ = cr.stroke();
                } else {
                    cr.arc(cx, cy, 7.0, 0.0, 2.0 * PI);
                    let _ = cr.fill_preserve();
                    cr.set_source_rgba(0.5, 0.5, 0.5, 0.35);
                    cr.set_line_width(1.0);
                    let _ = cr.stroke();
                }
            }
            None => {
                let c = a.color();
                cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), 0.35);
                cr.set_line_width(1.2);
                cr.arc(cx, cy, 6.5, 0.0, 2.0 * PI);
                let _ = cr.stroke();
                cr.set_source_rgb(0.92, 0.25, 0.22);
                cr.set_line_width(1.6);
                cr.move_to(cx - 5.0, cy + 5.0);
                cr.line_to(cx + 5.0, cy - 5.0);
                let _ = cr.stroke();
            }
        }
    });
    da
}

/// Dibuja un trazo caligráfico ondulado como los 5 grosores de macOS (`notas.mov` 01:42).
fn wavy_width_icon(width: f64, selected: bool) -> DrawingArea {
    let da = DrawingArea::builder().content_width(26).content_height(26).build();
    da.set_draw_func(move |a, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let c = a.color();
        if selected {
            malus_de_ui::shape::squircle(cr, 1.0, 1.0, w - 2.0, h - 2.0, 7.0);
            malus_de_ui::shape::fill(cr, Rgba::new(0.11, 0.11, 0.12, 0.95));
            cr.set_source_rgb(1.0, 1.0, 1.0);
        } else {
            cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), 0.88);
        }
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.set_line_join(gtk4::cairo::LineJoin::Round);
        cr.set_line_width((width * 0.34).clamp(1.2, 5.2));
        cr.move_to(6.0, h * 0.65);
        cr.curve_to(w * 0.35, h * 0.18, w * 0.62, h * 0.84, w - 6.0, h * 0.36);
        let _ = cr.stroke();
    });
    da
}

/// Calcula el color RGBA de la celda `(col, row)` de la cuadrícula de espectro 12×10 (`notas.mov` 01:50).
fn spectrum_color(col: usize, row: usize) -> [u8; 4] {
    if row == 0 {
        return SPECTRUM_TOP[col.min(11)];
    }
    if col == 11 {
        // Columna derecha: escala de blancos a negros
        let v = (255.0 * (1.0 - (row as f64) / 9.0)).round().clamp(0.0, 255.0) as u8;
        return [v, v, v, 255];
    }
    // 11 columnas cromáticas × 9 niveles de luminosidad (de pastel a oscuro)
    let h = (col as f64) / 11.0 * 360.0;
    let t = (row as f64) / 9.0; // 0.11 (muy claro) .. 1.0 (muy oscuro)
    let l = 0.88 - t * 0.68;
    let s = if t < 0.25 { 0.82 } else if t > 0.78 { 0.78 } else { 0.92 };
    hsl_to_rgb(h, s, l)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [u8; 4] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c * 0.5;
    let (r, g, b) = match (h as i32) / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        255,
    ]
}

fn draw_shape_glyph(kind: ShapeKind) -> DrawingArea {
    let da = DrawingArea::builder().content_width(26).content_height(26).build();
    da.set_draw_func(move |a, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let c = a.color();
        cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), 0.88);
        cr.set_line_width(1.6);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.set_line_join(gtk4::cairo::LineJoin::Round);
        match kind {
            ShapeKind::Line => {
                cr.move_to(5.0, h - 5.0);
                cr.line_to(w - 5.0, 5.0);
            }
            ShapeKind::Arrow => {
                cr.move_to(5.0, h - 5.0);
                cr.line_to(w - 5.0, 5.0);
                cr.move_to(w - 11.0, 5.0);
                cr.line_to(w - 5.0, 5.0);
                cr.line_to(w - 5.0, 11.0);
            }
            ShapeKind::Rect => cr.rectangle(5.0, 6.0, w - 10.0, h - 12.0),
            ShapeKind::RoundedRect => malus_de_ui::shape::squircle(cr, 5.0, 6.0, w - 10.0, h - 12.0, 4.5),
            ShapeKind::Oval => cr.arc(w * 0.5, h * 0.5, 8.0, 0.0, 2.0 * PI),
            ShapeKind::SpeechBubble => {
                malus_de_ui::shape::squircle(cr, 4.5, 5.0, w - 9.0, h - 13.0, 4.5);
                cr.move_to(9.0, h - 8.0);
                cr.line_to(6.0, h - 3.5);
                cr.line_to(13.5, h - 8.0);
            }
            ShapeKind::Star => {
                let (cx, cy) = (w * 0.5, h * 0.5 + 0.5);
                for i in 0..10 {
                    let r = if i % 2 == 0 { 8.8 } else { 3.8 };
                    let ang = -PI * 0.5 + f64::from(i) * PI / 5.0;
                    let (px, py) = (cx + ang.cos() * r, cy + ang.sin() * r);
                    if i == 0 { cr.move_to(px, py); } else { cr.line_to(px, py); }
                }
                cr.close_path();
            }
            ShapeKind::Polygon => {
                let (cx, cy) = (w * 0.5, h * 0.5);
                for i in 0..6 {
                    let ang = -PI * 0.5 + f64::from(i) * PI / 3.0;
                    let (px, py) = (cx + ang.cos() * 8.5, cy + ang.sin() * 8.5);
                    if i == 0 { cr.move_to(px, py); } else { cr.line_to(px, py); }
                }
                cr.close_path();
            }
        }
        let _ = cr.stroke();
    });
    da
}

// ---- Barra flotante de dibujo (`notas.mov` 01:15, 01:42) ----
// Una sola cápsula centrada con 6 controles: Selección · [Útil ⌄] · Color │ Formas · Texto · Firma.

pub struct DrawBar {
    root: GtkBox,
    select_btn: Button,
    brush_btn: Button,
    brush_icon: gtk4::Image,
    color_dot: DrawingArea,
}

impl DrawBar {
    pub fn new(ui: &Weak<Ui>) -> Rc<Self> {
        let root = GtkBox::builder()
            .spacing(4)
            .halign(Align::Center)
            .valign(Align::End)
            .margin_bottom(14)
            .visible(false)
            .css_classes(["nt-draw-bar"])
            .build();

        let select_btn = widgets::tool("select", t("notes.draw_select"), None);

        // Cápsula negra del útil activo + flecha `⌄`, igual que macOS (`01:42`).
        let brush_inner = GtkBox::builder().spacing(3).halign(Align::Center).valign(Align::Center).build();
        let brush_icon = widgets::image("draw", 15);
        let chev = gtk4::Label::builder().label("⌄").css_classes(["nt-brush-chev"]).build();
        brush_inner.append(&brush_icon);
        brush_inner.append(&chev);
        let brush_btn = Button::builder()
            .child(&brush_inner)
            .has_frame(false)
            .tooltip_text(t("notes.draw_pen"))
            .css_classes(["nt-brush-pill"])
            .build();
        brush_btn.set_focus_on_click(false);

        let color_dot = DrawingArea::builder().content_width(22).content_height(22).build();
        color_dot.set_draw_func(|_, cr, w, h| {
            let [r, g, b, _] = TOOL.with(|t| t.borrow().color);
            cr.arc(f64::from(w) * 0.5, f64::from(h) * 0.5, 8.5, 0.0, 2.0 * PI);
            cr.set_source_rgb(f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.5, 0.5, 0.5, 0.45);
            cr.set_line_width(1.2);
            let _ = cr.stroke();
        });
        let color_btn = Button::builder()
            .child(&color_dot)
            .has_frame(false)
            .tooltip_text(t("notes.draw_color"))
            .css_classes(["nt-tool"])
            .build();
        color_btn.set_focus_on_click(false);

        let sep = gtk4::Separator::builder()
            .orientation(Orientation::Vertical)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(4)
            .margin_end(4)
            .build();

        let shapes_btn = widgets::tool("shapes", t("notes.draw_shapes"), None);
        let text_btn = widgets::tool("textbox", t("notes.draw_text"), None);
        let sig_btn = widgets::tool("signature", t("notes.draw_signature"), None);

        root.append(&select_btn);
        root.append(&brush_btn);
        root.append(&color_btn);
        root.append(&sep);
        root.append(&shapes_btn);
        root.append(&text_btn);
        root.append(&sig_btn);

        let bar = Rc::new(Self {
            root,
            select_btn: select_btn.clone(),
            brush_btn: brush_btn.clone(),
            brush_icon,
            color_dot: color_dot.clone(),
        });
        bar.sync();

        let b = Rc::downgrade(&bar);
        select_btn.connect_clicked(move |_| {
            TOOL.with(|t| t.borrow_mut().mode = Mode::Select);
            if let Some(bar) = b.upgrade() {
                bar.sync();
            }
        });

        // Popover de útiles + 5 trazos caligráficos + Borrador (Píxel/Objeto) (`01:42`, `02:17`).
        let b = Rc::downgrade(&bar);
        brush_btn.connect_clicked(move |btn| {
            let b = b.clone();
            widgets::open_bubble(btn, true, move |pop, body| {
            let box_ = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(4)
                .margin_top(4)
                .margin_bottom(4)
                .margin_start(4)
                .margin_end(4)
                .build();
            let top_slot = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).build();
            let populate_top = {
                let (top_slot, pop, b) = (top_slot.clone(), pop.clone(), b.clone());
                Rc::new(move || {
                    while let Some(c) = top_slot.first_child() {
                        top_slot.remove(&c);
                    }
                    let (mode, cur_w) = TOOL.with(|t| (t.borrow().mode, t.borrow().width));
                    match mode {
                        Mode::Erase { pixel } => {
                            // 3 tamaños de borrador + Píxel | Objeto (`02:17`).
                            let dots = GtkBox::builder().spacing(8).halign(Align::Center).build();
                            for w in ERASER_WIDTHS {
                                let sel = (cur_w - w).abs() < 2.0;
                                let da = DrawingArea::builder().content_width(26).content_height(26).build();
                                da.set_draw_func(move |a, cr, ww, hh| {
                                    let c = a.color();
                                    let r = (w * 0.36).clamp(3.0, 9.0);
                                    cr.arc(f64::from(ww) * 0.5, f64::from(hh) * 0.5, r, 0.0, 2.0 * PI);
                                    cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), if sel { 0.92 } else { 0.45 });
                                    let _ = cr.fill();
                                });
                                let wb = Button::builder().child(&da).has_frame(false).css_classes(["nt-tool"]).build();
                                let (p, b2) = (pop.clone(), b.clone());
                                wb.connect_clicked(move |_| {
                                    TOOL.with(|t| t.borrow_mut().width = w);
                                    if let Some(bar) = b2.upgrade() { bar.sync(); }
                                    p.popdown();
                                });
                                dots.append(&wb);
                            }
                            top_slot.append(&dots);

                            let seg = GtkBox::builder().spacing(2).homogeneous(true).css_classes(["nt-seg-box"]).build();
                            for (key, is_px) in [("notes.draw_eraser_pixel", true), ("notes.draw_eraser_object", false)] {
                                let sb = Button::builder().label(t(key)).has_frame(false).css_classes(["nt-seg-btn"]).build();
                                if pixel == is_px {
                                    sb.add_css_class("on");
                                }
                                let (p, b2) = (pop.clone(), b.clone());
                                sb.connect_clicked(move |_| {
                                    TOOL.with(|t| t.borrow_mut().mode = Mode::Erase { pixel: is_px });
                                    if let Some(bar) = b2.upgrade() { bar.sync(); }
                                    p.popdown();
                                });
                                seg.append(&sb);
                            }
                            top_slot.append(&seg);
                        }
                        _ => {
                            // 5 trazos caligráficos ondulados (`01:42`).
                            let wrow = GtkBox::builder().spacing(4).halign(Align::Center).build();
                            for w in WIDTHS {
                                let sel = (cur_w - w).abs() < 0.4;
                                let wb = Button::builder()
                                    .child(&wavy_width_icon(w, sel))
                                    .has_frame(false)
                                    .css_classes(["nt-dot"])
                                    .build();
                                let (p, b2) = (pop.clone(), b.clone());
                                wb.connect_clicked(move |_| {
                                    TOOL.with(|t| t.borrow_mut().width = w);
                                    if let Some(bar) = b2.upgrade() { bar.sync(); }
                                    p.popdown();
                                });
                                wrow.append(&wb);
                            }
                            top_slot.append(&wrow);
                        }
                    }
                })
            };
            populate_top();
            box_.append(&top_slot);
            box_.append(&gtk4::Separator::builder().orientation(Orientation::Horizontal).margin_top(2).margin_bottom(2).build());

            let cur_mode = TOOL.with(|t| t.borrow().mode);
            for brush in Brush::ALL {
                let row_box = GtkBox::builder().spacing(8).valign(Align::Center).build();
                let check = gtk4::Label::builder()
                    .label(if cur_mode == Mode::Draw(brush) { "✓" } else { "" })
                    .width_request(12)
                    .build();
                row_box.append(&check);
                row_box.append(&widgets::image("draw", 13));
                row_box.append(&gtk4::Label::builder().label(t(brush.key())).xalign(0.0).hexpand(true).build());
                let row = Button::builder().child(&row_box).has_frame(false).css_classes(["mui-menu-row"]).build();
                let (p, b2) = (pop.clone(), b.clone());
                row.connect_clicked(move |_| {
                    TOOL.with(|t| t.borrow_mut().mode = Mode::Draw(brush));
                    if let Some(bar) = b2.upgrade() { bar.sync(); }
                    p.popdown();
                });
                box_.append(&row);
            }

            // Borrador al final de la lista, igual que macOS (`01:42`, `02:17`).
            let erase_box = GtkBox::builder().spacing(8).valign(Align::Center).build();
            let erase_check = gtk4::Label::builder()
                .label(if matches!(cur_mode, Mode::Erase { .. }) { "✓" } else { "" })
                .width_request(12)
                .build();
            erase_box.append(&erase_check);
            erase_box.append(&widgets::image("trash", 13));
            erase_box.append(&gtk4::Label::builder().label(t("notes.draw_eraser")).xalign(0.0).hexpand(true).build());
            let erase_row = Button::builder().child(&erase_box).has_frame(false).css_classes(["mui-menu-row"]).build();
            let (b2, repop) = (b.clone(), populate_top.clone());
            erase_row.connect_clicked(move |_| {
                TOOL.with(|t| {
                    let mut st = t.borrow_mut();
                    if !matches!(st.mode, Mode::Erase { .. }) {
                        st.mode = Mode::Erase { pixel: true };
                        st.width = ERASER_WIDTHS[1];
                    }
                });
                if let Some(bar) = b2.upgrade() { bar.sync(); }
                repop();
            });
            box_.append(&erase_row);

            body.append(&box_);
            });
        });

        // Selector de color: cuadrícula de espectro 12×10 + «Mostrar colores…» (`01:50`).
        let (b, u_col) = (Rc::downgrade(&bar), ui.clone());
        color_btn.connect_clicked(move |btn| {
            let (b, u_col) = (b.clone(), u_col.clone());
            widgets::open_bubble(btn, true, move |pop, body| {
            let root = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(8)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(6)
                .margin_end(6)
                .build();

            let cell = 18.0_f64;
            let cols = 12_usize;
            let rows = 10_usize;
            let spec = DrawingArea::builder()
                .content_width((cols as f64 * cell) as i32)
                .content_height((rows as f64 * cell) as i32 + 6)
                .build();
            spec.set_draw_func(move |_, cr, _, _| {
                let active = TOOL.with(|t| t.borrow().color);
                for r in 0..rows {
                    let y = r as f64 * cell + if r > 0 { 6.0 } else { 0.0 };
                    for c in 0..cols {
                        let x = c as f64 * cell;
                        let col = spectrum_color(c, r);
                        cr.set_source_rgb(f64::from(col[0]) / 255.0, f64::from(col[1]) / 255.0, f64::from(col[2]) / 255.0);
                        cr.rectangle(x, y, cell, cell);
                        let _ = cr.fill();
                        if col[0] == active[0] && col[1] == active[1] && col[2] == active[2] {
                            cr.set_source_rgb(1.0, 1.0, 1.0);
                            cr.set_line_width(2.0);
                            cr.rectangle(x + 1.0, y + 1.0, cell - 2.0, cell - 2.0);
                            let _ = cr.stroke();
                        }
                    }
                }
            });
            let click = gtk4::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
            let (p, b2) = (pop.clone(), b.clone());
            click.connect_released(move |_, _, x, y| {
                let c = (x / cell).floor().clamp(0.0, (cols - 1) as f64) as usize;
                let r = if y < cell {
                    0
                } else {
                    (((y - 6.0) / cell).floor().clamp(1.0, (rows - 1) as f64)) as usize
                };
                TOOL.with(|t| t.borrow_mut().color = spectrum_color(c, r));
                if let Some(bar) = b2.upgrade() { bar.sync(); }
                p.popdown();
            });
            spec.add_controller(click);
            root.append(&spec);

            let (more_pill, more_btn) = malus_de_ui::button::pill(t("notes.draw_more_colors"), Pill::Soft);
            more_pill.set_halign(Align::Center);
            let (p, b2, u2) = (pop.clone(), b.clone(), u_col.clone());
            more_btn.connect_clicked(move |_| {
                p.popdown();
                let win = u2.upgrade().map(|ui| ui.shell.window.clone().upcast::<gtk4::Window>());
                let cur = TOOL.with(|t| t.borrow().color);
                let init = gdk::RGBA::new(f32::from(cur[0]) / 255.0, f32::from(cur[1]) / 255.0, f32::from(cur[2]) / 255.0, 1.0);
                let dlg = gtk4::ColorDialog::new();
                let b3 = b2.clone();
                dlg.choose_rgba(win.as_ref(), Some(&init), gtk4::gio::Cancellable::NONE, move |res| {
                    if let Ok(rgba) = res {
                        let col = [
                            (rgba.red() * 255.0).round() as u8,
                            (rgba.green() * 255.0).round() as u8,
                            (rgba.blue() * 255.0).round() as u8,
                            255,
                        ];
                        TOOL.with(|t| t.borrow_mut().color = col);
                        if let Some(bar) = b3.upgrade() { bar.sync(); }
                    }
                });
            });
            root.append(&more_pill);

            body.append(&root);
            });
        });

        // Popover de Formas: cuadrícula compacta de 2×4 iconos (`03:42`).
        let (u, b_sh) = (ui.clone(), Rc::downgrade(&bar));
        shapes_btn.connect_clicked(move |btn| {
            let (u, b_sh) = (u.clone(), b_sh.clone());
            widgets::open_bubble(btn, true, move |pop, body| {
            let grid = gtk4::Grid::builder()
                .column_spacing(4)
                .row_spacing(4)
                .margin_top(4)
                .margin_bottom(4)
                .margin_start(4)
                .margin_end(4)
                .build();
            for (i, kind) in ShapeKind::ALL.into_iter().enumerate() {
                let sb = Button::builder()
                    .child(&draw_shape_glyph(kind))
                    .has_frame(false)
                    .tooltip_text(t(kind.key()))
                    .css_classes(["nt-shape-cell"])
                    .build();
                let (u2, p, b2) = (u.clone(), pop.clone(), b_sh.clone());
                sb.connect_clicked(move |_| {
                    if let Some(canvas) = ACTIVE_CANVAS.with(|c| c.borrow().upgrade()) {
                        canvas.add_shape(kind);
                    } else if let Some(ui) = u2.upgrade() {
                        ui.insert_drawing();
                    }
                    if let Some(bar) = b2.upgrade() { bar.sync(); }
                    p.popdown();
                });
                grid.attach(&sb, (i % 2) as i32, (i / 2) as i32, 1, 1);
            }
            body.append(&grid);
            });
        });

        let u = ui.clone();
        text_btn.connect_clicked(move |_| {
            let Some(ui) = u.upgrade() else { return };
            sheets::ask_name(&ui.shell.parent(), t("notes.draw_text"), "", move |txt| {
                if let Some(canvas) = ACTIVE_CANVAS.with(|c| c.borrow().upgrade()) {
                    canvas.add_text(txt.to_string());
                }
            });
        });

        // Popover de Firma anclado sobre el botón (`notas.mov` 01:20–01:35).
        let u = ui.clone();
        sig_btn.connect_clicked(move |btn| {
            let Some(ui) = u.upgrade() else { return };
            open_signature_popover(&ui, btn);
        });

        bar
    }

    pub fn widget(&self) -> &GtkBox {
        &self.root
    }

    pub fn set_visible(&self, on: bool) {
        self.root.set_visible(on);
        self.sync();
    }

    fn sync(&self) {
        let mode = TOOL.with(|t| t.borrow().mode);
        if mode == Mode::Select {
            self.select_btn.add_css_class("on");
        } else {
            self.select_btn.remove_css_class("on");
        }
        if matches!(mode, Mode::Draw(_) | Mode::Erase { .. }) {
            self.brush_btn.add_css_class("active");
        } else {
            self.brush_btn.remove_css_class("active");
        }
        let icon = if matches!(mode, Mode::Erase { .. }) { "notes-trash-symbolic" } else { "notes-draw-symbolic" };
        self.brush_icon.set_icon_name(Some(icon));
        self.color_dot.queue_draw();
    }
}

/// Popover de firma anclado a la barra de dibujo, estilo macOS Tahoe (`notas.mov` 01:20–01:35).
fn open_signature_popover(ui: &Ui, anchor: &Button) {
    let dir = ui.store.borrow().dir().to_path_buf();
    let saved = ink::load_signatures(&dir);
    widgets::open_bubble(anchor, true, move |pop, body| {
    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .width_request(390)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(10)
        .margin_end(10)
        .build();

    // Pestaña superior «Trackpad» en cápsula amarilla (`01:20`)
    let tab = gtk4::Label::builder()
        .label(t("notes.draw_sig_trackpad"))
        .halign(Align::Center)
        .css_classes(["nt-sig-tab"])
        .build();
    root.append(&tab);

    // Firmas guardadas (si existen): clic para insertar directamente
    if !saved.is_empty() {
        let saved_row = GtkBox::builder().spacing(6).halign(Align::Start).build();
        for sig in saved {
            let (pill, btn) = malus_de_ui::button::pill(&sig.label, Pill::Soft);
            let (s, p) = (sig.clone(), pop.clone());
            btn.connect_clicked(move |_| {
                if let Some(canvas) = ACTIVE_CANVAS.with(|c| c.borrow().upgrade()) {
                    canvas.insert_signature(&s);
                }
                p.popdown();
            });
            saved_row.append(&pill);
        }
        root.append(&saved_row);
    }

    // Lienzo de firma con botón «Haz clic aquí para comenzar» que desaparece al firmar (`01:20`–`01:30`)
    let strokes: Rc<RefCell<Vec<Stroke>>> = Rc::default();
    let started: Rc<Cell<bool>> = Rc::new(Cell::new(false));
    let pad = DrawingArea::builder().content_width(362).content_height(150).build();
    let st = strokes.clone();
    pad.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let c = area.color();
        malus_de_ui::shape::squircle(cr, 0.0, 0.0, w, h, 10.0);
        malus_de_ui::shape::fill(cr, Rgba::new(c.red().into(), c.green().into(), c.blue().into(), 0.05));
        // Línea guía inferior de firma
        cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), 0.22);
        cr.set_line_width(1.0);
        cr.move_to(24.0, h - 32.0);
        cr.line_to(w - 24.0, h - 32.0);
        let _ = cr.stroke();
        for s in st.borrow().iter() {
            paint_stroke(cr, s);
        }
        malus_de_ui::shape::hairline(cr, 0.0, 0.0, w, h, 10.0, Rgba::new(c.red().into(), c.green().into(), c.blue().into(), 0.18));
    });

    let start_btn = Button::builder()
        .label(t("notes.draw_sig_start"))
        .has_frame(false)
        .halign(Align::Center)
        .valign(Align::End)
        .margin_bottom(14)
        .css_classes(["nt-sig-start"])
        .build();
    let (sb_hide, st_flag) = (start_btn.clone(), started.clone());
    start_btn.connect_clicked(move |_| {
        st_flag.set(true);
        sb_hide.set_visible(false);
    });

    let drag = gtk4::GestureDrag::new();
    let (st, p2, sb_hide, st_flag) = (strokes.clone(), pad.downgrade(), start_btn.clone(), started.clone());
    drag.connect_drag_begin(move |_, x, y| {
        st_flag.set(true);
        sb_hide.set_visible(false);
        st.borrow_mut().push(Stroke { brush: Brush::Fountain, width: 2.8, points: vec![Point { x, y, p: 1.0 }], ..Stroke::default() });
        if let Some(p) = p2.upgrade() { p.queue_draw(); }
    });
    let (st, p2) = (strokes.clone(), pad.downgrade());
    drag.connect_drag_update(move |g, dx, dy| {
        if let Some((sx, sy)) = g.start_point() {
            if let Some(s) = st.borrow_mut().last_mut() {
                s.points.push(Point { x: sx + dx, y: sy + dy, p: 1.0 });
            }
            if let Some(p) = p2.upgrade() { p.queue_draw(); }
        }
    });
    pad.add_controller(drag);

    let pad_overlay = gtk4::Overlay::new();
    pad_overlay.set_child(Some(&pad));
    pad_overlay.add_overlay(&start_btn);
    root.append(&pad_overlay);

    let hint = widgets::label(t("notes.draw_sig_pad_hint"), "nt-dim");
    hint.set_halign(Align::Center);
    root.append(&hint);

    // Fila Descripción + campo
    let desc_row = GtkBox::builder().spacing(8).halign(Align::Center).valign(Align::Center).build();
    desc_row.append(&widgets::label(&format!("{}:", t("notes.sig_desc")), "nt-dim"));
    let desc = gtk4::Entry::builder()
        .placeholder_text(t("notes.draw_signature"))
        .width_chars(16)
        .css_classes(["nt-entry"])
        .build();
    desc_row.append(&malus_de_ui::glass::input_shell(&desc, 28, None));
    root.append(&desc_row);

    // Pie: Borrar a la izquierda; Cancelar y OK a la derecha (`01:20`–`01:35`)
    let (clear_pill, clear_btn) = malus_de_ui::button::pill(t("notes.draw_clear"), Pill::Soft);
    let (cancel_pill, cancel_btn) = malus_de_ui::button::pill(t("common.cancel"), Pill::Soft);
    let (ok_pill, ok_btn) = malus_de_ui::button::pill(t("notes.find_done"), Pill::Accent);

    let (st, p2, sb_show, st_flag) = (strokes.clone(), pad.downgrade(), start_btn.clone(), started.clone());
    clear_btn.connect_clicked(move |_| {
        st.borrow_mut().clear();
        st_flag.set(false);
        sb_show.set_visible(true);
        if let Some(p) = p2.upgrade() { p.queue_draw(); }
    });
    let p = pop.clone();
    cancel_btn.connect_clicked(move |_| p.popdown());

    let (p, st) = (pop.clone(), strokes.clone());
    ok_btn.connect_clicked(move |_| {
        let drawn = st.borrow().clone();
        if !drawn.is_empty() {
            let label = desc.text().trim().to_string();
            let sig = Signature {
                id: notes_core::new_id(),
                label: if label.is_empty() { t("notes.draw_signature").into() } else { label },
                strokes: drawn,
            };
            let mut all = ink::load_signatures(&dir);
            all.push(sig.clone());
            let _ = ink::save_signatures(&dir, &all);
            if let Some(canvas) = ACTIVE_CANVAS.with(|c| c.borrow().upgrade()) {
                canvas.insert_signature(&sig);
            }
        }
        p.popdown();
    });

    let foot = GtkBox::builder().spacing(8).build();
    foot.append(&clear_pill);
    let sp = GtkBox::builder().hexpand(true).build();
    foot.append(&sp);
    foot.append(&cancel_pill);
    foot.append(&ok_pill);
    root.append(&foot);

    body.append(&root);
    });
}

impl Ui {
    pub fn insert_drawing(&self) {
        let Some(id) = self.note.borrow().clone() else { return };
        let draw_id = notes_core::new_id();
        let meta = Drawing { id: draw_id, height: DEFAULT_HEIGHT };
        if let Some(path) = self.store.borrow().file(&id, &meta.file()) {
            let _ = ink::save(&path, &Canvas::default());
        }
        self.shell.view.insert_objects(vec![Block::Drawing(meta)]);
        self.toggle_draw_mode(true);
    }

    pub fn toggle_draw_mode(&self, on: bool) {
        set_drawing_mode(on);
        self.draw_bar.set_visible(on);
        if on {
            self.shell.tools.draw.add_css_class("on");
        } else {
            self.shell.tools.draw.remove_css_class("on");
        }
        self.refresh_state();
    }
}

//! Ratón, teclado y gestos del lienzo.

use super::{handles, rect_handles, Canvas, Event, Item, TextSel, Tool, ZoomMode};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, gio};
use malus_de_common::i18n::t;
use preview_core::annot::{Annot, Kind, Style};
use preview_core::document::{resolve_target, DocKind, Source};
use preview_core::geom::{Point, Rect};
use preview_core::model::{self, Mat4, Scene};
use preview_core::poppler::LinkTarget;
use preview_core::settings::PageLayout;
use std::sync::Arc;

#[derive(Default)]
pub enum Drag {
    #[default]
    None,
    /// Seleccionando texto; `unit`: 1 letras, 2 palabras, 3 líneas.
    Text { unit: u32, start: std::ops::Range<usize>, page: usize },
    Rect { page: u64, from: Point, orig: Option<(Rect, Option<usize>)>, redact: bool },
    Stroke { page: u64, last: (f64, f64, u32), slow: f64 },
    Annots { page: u64, from: Point, orig: Vec<Annot>, handle: Option<usize>, started: bool },
    Auto { page: u64, seed: (usize, usize) },
    Orbit(f64, f64),
    Pan(f64, f64),
    Object { page: u64, orig: Arc<Scene>, from: (f64, f64) },
}

const TOL: f64 = 4.0;

impl Canvas {
    pub(super) fn setup_input(&self) {
        // Un solo gesto para pulsar, arrastrar y soltar.
        let drag = gtk4::GestureDrag::builder().button(0).build();
        let me = self.downgrade();
        drag.connect_drag_begin(move |g, x, y| {
            if let Some(c) = me.upgrade() {
                let button = g.current_button();
                let mods = g.current_event_state();
                c.press(button, x, y, g.current_event_time(), mods);
            }
        });
        let me = self.downgrade();
        drag.connect_drag_update(move |g, dx, dy| {
            if let (Some(c), Some((x, y))) = (me.upgrade(), g.start_point()) {
                c.motion(x + dx, y + dy, g.current_event_time(), g.current_event_state());
                c.auto_scroll(x + dx, y + dy);
            }
        });
        let me = self.downgrade();
        drag.connect_drag_end(move |g, dx, dy| {
            if let Some(c) = me.upgrade() {
                let (x, y) = g.start_point().unwrap_or_default();
                c.release(x + dx, y + dy);
            }
        });
        let me = self.downgrade();
        drag.connect_cancel(move |_, _| {
            if let Some(c) = me.upgrade() {
                c.release(0.0, 0.0);
            }
        });
        self.add_controller(drag);

        let motion = gtk4::EventControllerMotion::new();
        let me = self.downgrade();
        motion.connect_motion(move |_, x, y| {
            if let Some(c) = me.upgrade() {
                let loupe = {
                    let mut s = c.st();
                    s.pointer = Some((x, y));
                    s.loupe
                };
                if loupe {
                    c.queue_draw();
                }
                c.update_cursor(x, y);
            }
        });
        let me = self.downgrade();
        motion.connect_leave(move |_| {
            if let Some(c) = me.upgrade() {
                c.st().pointer = None;
                c.queue_draw();
            }
        });
        self.add_controller(motion);

        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
        let me = self.downgrade();
        scroll.connect_scroll(move |e, dx, dy| {
            let Some(c) = me.upgrade() else { return glib::Propagation::Proceed };
            let wheel = e.unit() == gdk::ScrollUnit::Wheel;
            let zooming = e.current_event_state().intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK);
            if c.is_model() || zooming {
                let at = c.st().pointer;
                let k = if wheel { 1.15f64.powf(-dy) } else { 1.006f64.powf(-dy) };
                if c.is_model() && !wheel && !zooming {
                    let h = c.clear_height();
                    c.edit_view(|_, v| v.pan((-dx / h) as f32, (-dy / h) as f32));
                } else {
                    c.zoom_by(k, at);
                }
                return glib::Propagation::Stop;
            }
            // De una en una, la rueda pasa de página al llegar al borde.
            if c.st().layout != PageLayout::Continuous && wheel {
                if let Some(a) = c.vadjustment() {
                    let (top, bottom) = (a.value() <= 0.5, a.value() >= a.upper() - a.page_size() - 0.5);
                    if (dy < 0.0 && top) || (dy > 0.0 && bottom) {
                        c.step_page(dy > 0.0);
                        return glib::Propagation::Stop;
                    }
                }
            }
            glib::Propagation::Proceed
        });
        self.add_controller(scroll);

        let pinch = gtk4::GestureZoom::new();
        let start = std::rc::Rc::new(std::cell::Cell::new(1.0f64));
        let (me, s) = (self.downgrade(), start.clone());
        pinch.connect_begin(move |_, _| s.set(me.upgrade().map_or(1.0, |c| if c.is_model() { 1.0 } else { c.zoom() })));
        let (me, s) = (self.downgrade(), start);
        pinch.connect_scale_changed(move |g, k| {
            let Some(c) = me.upgrade() else { return };
            let at = g.bounding_box_center();
            if c.is_model() {
                c.edit_view(|_, v| v.zoom((k / s.get()) as f32));
                s.set(k);
            } else {
                c.set_zoom(ZoomMode::Fixed(s.get() * k), at);
            }
        });
        self.add_controller(pinch);

        let keys = gtk4::EventControllerKey::new();
        let me = self.downgrade();
        keys.connect_key_pressed(move |_, key, _, mods| me.upgrade().map_or(glib::Propagation::Proceed, |c| c.key(key, mods)));
        self.add_controller(keys);

        let drop = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let me = self.downgrade();
        drop.connect_drop(move |_, v, _, _| {
            let files: Vec<_> = v.get::<gdk::FileList>().map(|l| l.files().iter().filter_map(|f: &gio::File| f.path()).collect()).unwrap_or_default();
            if let (Some(c), false) = (me.upgrade(), files.is_empty()) {
                c.emit(Event::Open(files));
                return true;
            }
            false
        });
        self.add_controller(drop);
    }

    /// La anotación de arriba bajo el punto.
    fn annot_at(&self, it: &Item, p: Point) -> Option<Annot> {
        let page = self.page_arc(it.id)?;
        let tol = TOL / it.s;
        // La máscara ocupa todo su hueco: solo se toca su borde.
        page.annots.iter().rev().find(|a| a.hit(p, tol) && (a.kind != Kind::Mask || !a.rect.inflate(-tol * 2.0).contains(p))).cloned()
    }

    /// Asa de la anotación elegida (si solo hay una) bajo el punto.
    fn handle_at(&self, it: &Item, p: Point) -> Option<(Annot, usize)> {
        let ids = self.selected_annots();
        let [id] = ids[..] else { return None };
        let a = self.page_arc(it.id)?.annot(id)?.clone();
        let tol = 8.0 / it.s;
        let near = |q: &Point| (q.0 - p.0).hypot(q.1 - p.1) <= tol;
        // Las añadidas detrás (punta, radio) ganan a las esquinas.
        let i = handles(&a).iter().rposition(near)?;
        Some((a, i))
    }

    fn update_cursor(&self, x: f64, y: f64) {
        let name = self.cursor_name(x, y);
        self.set_cursor_from_name(Some(name));
    }

    fn cursor_name(&self, x: f64, y: f64) -> &'static str {
        const SIDES: [&str; 8] = ["nw-resize", "n-resize", "ne-resize", "e-resize", "se-resize", "s-resize", "sw-resize", "w-resize"];
        let Some((it, p, inside)) = self.locate(x, y) else { return "default" };
        let tool = self.tool();
        if self.is_model() {
            return if matches!(tool, Tool::Move3d | Tool::Rotate3d | Tool::Scale3d) { "move" } else { "grab" };
        }
        if let Some((a, h)) = self.handle_at(&it, p) {
            return if a.is_line() || h >= 8 { "crosshair" } else { SIDES[h] };
        }
        if let Some((_, r)) = self.rect_selection().filter(|s| s.0 == it.id) {
            if let Some(h) = rect_handles(r).iter().position(|q| (q.0 - p.0).hypot(q.1 - p.1) <= 8.0 / it.s) {
                return SIDES[h];
            }
            if r.contains(p) {
                return "move";
            }
        }
        if !inside {
            return "default";
        }
        match tool {
            Tool::Rect | Tool::Auto | Tool::Sketch | Tool::Draw => return "crosshair",
            _ => {}
        }
        if self.annot_at(&it, p).is_some_and(|a| !a.is_text_markup()) {
            return "move";
        }
        let Some(info) = self.info(it.id) else { return "default" };
        if tool == Tool::Text {
            if let Some(f) = info.fields.iter().find(|f| !f.read_only && f.area.contains(p)) {
                return if matches!(f.kind, preview_core::poppler::FieldKind::Text { .. }) { "text" } else { "pointer" };
            }
            if info.links.iter().any(|l| l.area.contains(p)) {
                return "pointer";
            }
        }
        if info.text.hit(p) {
            "text"
        } else if tool == Tool::Redact {
            "crosshair"
        } else {
            "default"
        }
    }

    fn press(&self, button: u32, x: f64, y: f64, time: u32, mods: gdk::ModifierType) {
        // Doble y triple clic.
        let (last, lx, ly, n) = self.imp().clicks.get();
        let n = if time.wrapping_sub(last) < 400 && (x - lx).hypot(y - ly) < 6.0 { n % 3 + 1 } else { 1 };
        self.imp().clicks.set((time, x, y, n));
        self.commit_editor();
        self.grab_focus();
        let Some((it, p, inside)) = self.locate(x, y) else { return };
        if self.st().layout != PageLayout::Continuous || inside {
            let changed = {
                let mut s = self.st();
                let c = s.cur != it.index;
                s.cur = it.index;
                c
            };
            if changed {
                self.emit(Event::Page(it.index));
            }
        }
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        if self.is_model() {
            self.press_model(button, x, y, mods);
            if button == 3 {
                self.emit(Event::Menu(x, y));
            }
            return;
        }
        if button == 3 {
            // El clic derecho sobre una anotación también la elige.
            if let Some(a) = self.annot_at(&it, p).filter(|a| !self.selected_annots().contains(&a.id)) {
                self.select_annots(vec![a.id]);
            }
            self.emit(Event::Menu(x, y));
            return;
        }
        if button == 2 {
            *self.imp().drag.borrow_mut() = Drag::Pan(x, y);
            return;
        }
        if button != 1 {
            return;
        }
        let Some(page) = self.page_arc(it.id) else { return };
        let tool = self.tool();
        // Asas primero: están por encima de todo.
        if let Some((a, h)) = self.handle_at(&it, p) {
            *self.imp().drag.borrow_mut() = Drag::Annots { page: it.id, from: p, orig: vec![a], handle: Some(h), started: false };
            return;
        }
        match tool {
            Tool::Sketch | Tool::Draw if inside => {
                let kind = if tool == Tool::Sketch { Kind::Sketch } else { Kind::Draw };
                {
                    let mut s = self.st();
                    s.annot_sel.clear();
                    s.stroke = Some((it.id, kind, vec![(p.0, p.1, 1.0)]));
                }
                *self.imp().drag.borrow_mut() = Drag::Stroke { page: it.id, last: (x, y, time), slow: 1.0 };
                self.queue_draw();
                return;
            }
            Tool::Auto => {
                if let (Some(r), true) = (page.image(), inside) {
                    let seed = ((p.0 * r.density) as usize, (p.1 * r.density) as usize);
                    self.set_mask(it.id, preview_core::segment::flood(r, seed.0, seed.1, 0.06));
                    *self.imp().drag.borrow_mut() = Drag::Auto { page: it.id, seed };
                } else {
                    self.clear_selection();
                }
                return;
            }
            Tool::Rect => {
                self.press_rect(&it, p, inside, false);
                return;
            }
            _ => {}
        }
        // Lo ya elegido se arrastra también desde dentro, aunque no lleve relleno.
        let held = || page.annots.iter().rev().find(|a| self.selected_annots().contains(&a.id) && a.is_resizable() && !a.is_line() && a.rect.contains(p)).cloned();
        if let Some(a) = self.annot_at(&it, p).or_else(held).filter(|_| tool != Tool::Redact) {
            if n == 2 && a.has_text() {
                self.select_annots(vec![a.id]);
                self.edit_annot(a.id, false);
                return;
            }
            if n == 2 && (a.kind == Kind::Note || a.is_text_markup()) {
                self.select_annots(vec![a.id]);
                self.emit(Event::Note(a.id));
                return;
            }
            let mut sel = self.selected_annots();
            let had = sel.contains(&a.id);
            if shift {
                if had { sel.retain(|i| *i != a.id) } else { sel.push(a.id) }
                self.select_annots(sel);
                return;
            }
            if !had {
                sel = vec![a.id];
                self.select_annots(sel.clone());
            }
            // Lo pegado al texto no se arrastra: el arrastre sigue seleccionando texto.
            if !a.is_text_markup() {
                let orig = page.annots.iter().filter(|a| sel.contains(&a.id) && !a.is_text_markup()).cloned().collect();
                *self.imp().drag.borrow_mut() = Drag::Annots { page: it.id, from: p, orig, handle: None, started: false };
                return;
            }
        } else if !self.selected_annots().is_empty() && !shift {
            self.select_annots(Vec::new());
        }
        let info = self.info(it.id);
        if tool == Tool::Text && inside {
            if let Some(i) = &info {
                if let Some(f) = i.fields.iter().find(|f| !f.read_only && f.area.contains(p)).cloned() {
                    self.use_field(it.id, &f, x, y);
                    return;
                }
            }
        }
        let text = info.filter(|i| !i.text.is_empty()).map(|i| i.text.clone());
        let on_text = text.as_ref().is_some_and(|t| t.hit(p));
        if tool == Tool::Redact && !on_text {
            self.press_rect(&it, p, inside, true);
            return;
        }
        let Some(tx) = text else {
            self.st().text_sel = None;
            // Sin texto, arrastrar la página la mueve.
            *self.imp().drag.borrow_mut() = Drag::Pan(x, y);
            self.queue_draw();
            self.emit(Event::Selection);
            return;
        };
        let Some(c) = tx.caret(p) else { return };
        if shift && n == 1 {
            let had = self.st().text_sel.as_mut().map(|t| t.b = (it.index, c)).is_some();
            if had {
                *self.imp().drag.borrow_mut() = Drag::Text { unit: 1, start: c..c, page: it.index };
                self.queue_draw();
                self.emit(Event::Selection);
                return;
            }
        }
        let near = tx.nearest(p).unwrap_or(c);
        let start = match n {
            2 => tx.word_at(near),
            3 => tx.line_at(near),
            _ => c..c,
        };
        self.st().text_sel = Some(TextSel { a: (it.index, start.start), b: (it.index, start.end) });
        *self.imp().drag.borrow_mut() = Drag::Text { unit: n, start, page: it.index };
        self.queue_draw();
        self.emit(Event::Selection);
    }

    fn press_rect(&self, it: &Item, p: Point, inside: bool, redact: bool) {
        let sel = self.rect_selection().filter(|s| s.0 == it.id && !redact);
        if let Some((_, r)) = sel {
            let h = rect_handles(r).iter().position(|q| (q.0 - p.0).hypot(q.1 - p.1) <= 9.0 / it.s);
            if h.is_some() || r.contains(p) {
                *self.imp().drag.borrow_mut() = Drag::Rect { page: it.id, from: p, orig: Some((r, h)), redact };
                return;
            }
        }
        self.st().rect_sel = None;
        if inside {
            *self.imp().drag.borrow_mut() = Drag::Rect { page: it.id, from: p, orig: None, redact };
        }
        self.queue_draw();
        self.emit(Event::Selection);
    }

    fn press_model(&self, button: u32, x: f64, y: f64, mods: gdk::ModifierType) {
        let Some(page) = self.current_page() else { return };
        let Source::Model(scene, view) = &page.source else { return };
        let tool = self.tool();
        let manip = matches!(tool, Tool::Move3d | Tool::Rotate3d | Tool::Scale3d);
        let picked = (button == 1).then(|| model::render::pick(scene, view, self.width().max(1) as usize, self.clear_height() as usize, x, y - self.top())).flatten();
        if manip && picked.is_some() {
            let id = picked.unwrap_or(0);
            self.edit_view(|_, v| v.selected = id);
            *self.imp().drag.borrow_mut() = Drag::Object { page: page.id, orig: scene.clone(), from: (x, y) };
            self.emit(Event::Selection);
            return;
        }
        *self.imp().drag.borrow_mut() = if button != 1 || mods.contains(gdk::ModifierType::SHIFT_MASK) { Drag::Pan(x, y) } else { Drag::Orbit(x, y) };
    }

    /// Objeto elegido en la escena.
    pub fn selected_object(&self) -> Option<u64> {
        let p = self.current_page()?;
        if let Source::Model(_, v) = &p.source { Some(v.selected).filter(|s| *s != 0) } else { None }
    }

    fn motion(&self, x: f64, y: f64, time: u32, mods: gdk::ModifierType) {
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let taken = std::mem::take(&mut *self.imp().drag.borrow_mut());
        let next = self.drag_to(taken, x, y, time, shift);
        *self.imp().drag.borrow_mut() = next;
    }

    /// Punto en el espacio de una página concreta, aunque caiga fuera de ella.
    fn point_in(&self, page: u64, x: f64, y: f64) -> Option<(Point, f64)> {
        let o = self.origin();
        let s = self.st();
        let it = s.items.iter().find(|i| i.id == page)?;
        Some((((x - o.0 - it.r.x) / it.s, (y - o.1 - it.r.y) / it.s), it.s))
    }

    fn drag_to(&self, drag: Drag, x: f64, y: f64, time: u32, shift: bool) -> Drag {
        match drag {
            Drag::None => Drag::None,
            Drag::Pan(px, py) => {
                if self.is_model() {
                    let h = self.clear_height();
                    self.edit_view(|_, v| v.pan(((x - px) / h) as f32, ((y - py) / h) as f32));
                } else {
                    if let Some(a) = self.hadjustment() {
                        a.set_value(a.value() - (x - px));
                    }
                    if let Some(a) = self.vadjustment() {
                        a.set_value(a.value() - (y - py));
                    }
                }
                Drag::Pan(x, y)
            }
            Drag::Orbit(px, py) => {
                self.edit_view(|_, v| v.orbit(((x - px) * 0.008) as f32, ((y - py) * 0.008) as f32));
                Drag::Orbit(x, y)
            }
            Drag::Object { page, orig, from } => {
                self.drag_object(page, &orig, x - from.0, y - from.1);
                Drag::Object { page, orig, from }
            }
            Drag::Auto { page, seed } => {
                let (_, sx, sy, _) = self.imp().clicks.get();
                let tol = 0.06 + (x - sx).hypot(y - sy) / 420.0;
                if let Some(p) = self.page_arc(page) {
                    if let Some(r) = p.image() {
                        self.set_mask(page, preview_core::segment::flood(r, seed.0, seed.1, tol.min(1.0)));
                    }
                }
                Drag::Auto { page, seed }
            }
            Drag::Text { unit, start, page } => {
                let Some((it, p, _)) = self.locate(x, y) else { return Drag::Text { unit, start, page } };
                let Some(info) = self.info(it.id).filter(|i| !i.text.is_empty()) else { return Drag::Text { unit, start, page } };
                let c = info.text.caret(p).unwrap_or(0);
                let near = info.text.nearest(p).unwrap_or(c);
                let r = match unit {
                    2 => info.text.word_at(near),
                    3 => info.text.line_at(near),
                    _ => c..c,
                };
                let before = (it.index, r.start) < (page, start.start);
                let sel = if before { TextSel { a: (page, start.end), b: (it.index, r.start) } } else { TextSel { a: (page, start.start), b: (it.index, r.end) } };
                self.st().text_sel = Some(sel);
                self.queue_draw();
                Drag::Text { unit, start, page }
            }
            Drag::Rect { page, from, orig, redact } => {
                let (Some((p, _)), Some(size)) = (self.point_in(page, x, y), self.page_arc(page).map(|p| p.size())) else { return Drag::None };
                let whole = Rect::new(0.0, 0.0, size.0, size.1);
                let r = match orig {
                    None => {
                        let mut q = p;
                        if shift {
                            let d = (p.0 - from.0).abs().max((p.1 - from.1).abs());
                            q = (from.0 + d.copysign(p.0 - from.0), from.1 + d.copysign(p.1 - from.1));
                        }
                        Rect::between(from, q)
                    }
                    Some((r, Some(h))) => resize_rect(r, h, p, shift),
                    Some((r, None)) => {
                        let dx = (p.0 - from.0).clamp(-r.x, size.0 - r.right());
                        let dy = (p.1 - from.1).clamp(-r.y, size.1 - r.bottom());
                        r.translated(dx, dy)
                    }
                };
                self.st().rect_sel = r.intersect(&whole).map(|r| (page, r));
                self.queue_draw();
                Drag::Rect { page, from, orig, redact }
            }
            Drag::Stroke { page, last, slow } => {
                let Some((p, _)) = self.point_in(page, x, y) else { return Drag::None };
                let step = (x - last.0).hypot(y - last.1);
                if step < 1.2 {
                    return Drag::Stroke { page, last, slow };
                }
                // Rápido, fino; despacio, grueso.
                let speed = step / f64::from(time.wrapping_sub(last.2).max(1));
                let want = (1.45 - speed * 0.42).clamp(0.35, 1.45);
                let slow = slow + (want - slow) * 0.35;
                if let Some(t) = &mut self.st().stroke {
                    t.2.push((p.0, p.1, slow));
                }
                self.queue_draw();
                Drag::Stroke { page, last: (x, y, time), slow }
            }
            Drag::Annots { page, from, orig, handle, started } => {
                let Some((p, s)) = self.point_in(page, x, y) else { return Drag::None };
                let d = (p.0 - from.0, p.1 - from.1);
                if !started && d.0.hypot(d.1) * s < 3.0 {
                    return Drag::Annots { page, from, orig, handle, started };
                }
                let name = t(if handle.is_some() { "preview.undo_resize_annot" } else { "preview.undo_move_annot" });
                self.with_doc_mut(|doc| {
                    if started { doc.touch() } else { doc.checkpoint(name) }
                    let Some(pg) = doc.page_mut(page) else { return };
                    for o in &orig {
                        let Some(a) = pg.annots.iter_mut().find(|a| a.id == o.id) else { continue };
                        *a = o.clone();
                        match handle {
                            Some(h) => move_handle(a, o, h, p, shift),
                            None => {
                                // Con Mayúsculas, solo en horizontal o en vertical.
                                let d = if shift { if d.0.abs() > d.1.abs() { (d.0, 0.0) } else { (0.0, d.1) } } else { d };
                                a.translate(d.0, d.1);
                            }
                        }
                    }
                });
                self.sync();
                Drag::Annots { page, from, orig, handle, started: true }
            }
        }
    }

    fn drag_object(&self, page: u64, orig: &Arc<Scene>, dx: f64, dy: f64) {
        let tool = self.tool();
        let pivot = self.st().pivot;
        let h = self.clear_height();
        self.with_doc_mut(|d| {
            let Some(Source::Model(s, v)) = d.page_mut(page).map(|p| &mut p.source) else { return };
            let mut scene = (**orig).clone();
            let Some(o) = scene.objects.iter_mut().find(|o| o.id == v.selected) else { return };
            let k = (f64::from(v.distance) * f64::from(v.fov * 0.5).tan() * 2.0 / h) as f32;
            let (dx, dy) = (dx as f32, dy as f32);
            let (r, u, _) = v.axes();
            let c = object_pivot(o, pivot);
            let about = |m: Mat4| Mat4::translate(c).then(m).then(Mat4::translate(c.map(|v| -v)));
            let m = match tool {
                Tool::Rotate3d => about(Mat4::rotate(u, dx * 0.01).then(Mat4::rotate(r, dy * 0.01))),
                Tool::Scale3d => about(Mat4::scale([(1.0 - dy * 0.006 + dx * 0.002).max(0.02); 3])),
                _ => Mat4::translate(model::add(model::mul(r, dx * k), model::mul(u, -dy * k))),
            };
            o.transform = m.then(o.transform);
            *s = Arc::new(scene);
        });
        self.model_moved();
    }

    fn release(&self, x: f64, y: f64) {
        if let Some(t) = self.imp().autoscroll.borrow_mut().take() {
            t.remove();
        }
        let drag = std::mem::take(&mut *self.imp().drag.borrow_mut());
        let (_, sx, sy, n) = self.imp().clicks.get();
        let still = (x - sx).hypot(y - sy) < 4.0;
        match drag {
            Drag::Text { .. } => {
                let empty = !self.has_text_selection();
                if empty {
                    self.st().text_sel = None;
                    if still && n == 1 {
                        self.follow_link(x, y);
                    }
                } else if self.tool() == Tool::Redact {
                    self.redact_selection();
                } else {
                    let marker = self.st().marker;
                    if let Some((kind, color)) = marker {
                        self.mark_selection(t(mark_name(kind)), kind, color);
                    }
                }
                self.queue_draw();
                self.emit(Event::Selection);
            }
            Drag::Pan(..) if still && !self.is_model() => self.follow_link(x, y),
            Drag::Rect { page, redact, orig, .. } => {
                let small = self.rect_selection().is_none_or(|(_, r)| r.w < 2.0 || r.h < 2.0);
                if redact {
                    let r = self.st().rect_sel.take();
                    if let (Some((_, r)), false) = (r, small) {
                        self.edit(t("preview.undo_redact"), |d| {
                            if let Some(p) = d.page_mut(page) {
                                p.annots.push(Annot::new(Kind::Redact, r, &Style::default()));
                            }
                        });
                    }
                    self.queue_draw();
                } else if small && orig.is_none() {
                    self.st().rect_sel = None;
                    self.queue_draw();
                }
                self.emit(Event::Selection);
            }
            Drag::Stroke { page, .. } => self.finish_stroke(page),
            Drag::Annots { started: true, .. } => {
                self.edited();
                self.emit(Event::Selection);
            }
            Drag::Object { page, orig, from } if (x - from.0).hypot(y - from.1) > 2.0 => {
                // Lo movido cuenta como un solo paso: vuelve atrás, apunta y rehace.
                let moved = self.page_arc(page);
                self.with_doc_mut(|d| {
                    if let Some(Source::Model(s, _)) = d.page_mut(page).map(|p| &mut p.source) {
                        *s = orig;
                    }
                    d.checkpoint(t("preview.undo_transform"));
                    if let (Some(p), Some(m)) = (d.page_mut(page), moved) {
                        p.source = m.source.clone();
                    }
                });
                self.edited();
            }
            _ => {}
        }
    }

    fn finish_stroke(&self, page: u64) {
        let Some((_, kind, pts)) = self.st().stroke.take() else { return };
        let (style, author) = {
            let s = self.st();
            (s.style.clone(), s.author.clone())
        };
        let unit = self.page_arc(page).map_or(1.0, |p| p.unit());
        // El boceto reconoce figuras sencillas; el dibujo se queda tal cual.
        let made = (kind == Kind::Sketch).then(|| recognize(&pts, &style, unit)).flatten().or_else(|| Annot::from_strokes(kind, &[pts], &style));
        let Some(mut a) = made else { return };
        a.author = author;
        let sketched = kind == Kind::Sketch;
        let id = a.id;
        self.edit(t("preview.undo_draw"), |d| {
            if let Some(p) = d.page_mut(page) {
                p.annots.push(a);
            }
        });
        if sketched {
            self.st().annot_sel = vec![id];
            self.queue_draw();
        }
        self.emit(Event::Selection);
    }

    fn follow_link(&self, x: f64, y: f64) {
        let Some((it, p, true)) = self.locate(x, y) else { return };
        let Some(link) = self.info(it.id).and_then(|i| i.links.iter().find(|l| l.area.contains(p)).cloned()) else { return };
        let src = self.page_arc(it.id).and_then(|p| if let Source::Pdf(s, _) = &p.source { Some(s.id) } else { None });
        match (&link.target, src) {
            (LinkTarget::Uri(u), _) => self.emit(Event::Uri(u.clone())),
            (t, Some(src)) => {
                if let Some((i, y)) = self.with_doc(|d| resolve_target(d, src, t)).flatten() {
                    self.jump(i, y);
                }
            }
            _ => {}
        }
    }

    /// Mientras se arrastra fuera de la vista, sigue avanzando.
    fn auto_scroll(&self, x: f64, y: f64) {
        let wants = matches!(*self.imp().drag.borrow(), Drag::Text { .. } | Drag::Rect { .. } | Drag::Annots { .. });
        let (w, h) = (f64::from(self.width()), f64::from(self.height()));
        let over = |v: f64, min: f64, max: f64| if v < min { v - min } else if v > max { v - max } else { 0.0 };
        let (dx, dy) = (over(x, 0.0, w), over(y, self.top(), h));
        if !wants || (dx == 0.0 && dy == 0.0) {
            if let Some(t) = self.imp().autoscroll.borrow_mut().take() {
                t.remove();
            }
            return;
        }
        if self.imp().autoscroll.borrow().is_some() {
            return;
        }
        let id = self.add_tick_callback(move |c, _| {
            if let Some(a) = c.vadjustment() {
                a.set_value(a.value() + (dy * 0.25).clamp(-30.0, 30.0));
            }
            if let Some(a) = c.hadjustment() {
                a.set_value(a.value() + (dx * 0.25).clamp(-30.0, 30.0));
            }
            c.motion(x, y, 0, gdk::ModifierType::empty());
            glib::ControlFlow::Continue
        });
        *self.imp().autoscroll.borrow_mut() = Some(id);
    }

    /// Página anterior o siguiente, conservando el modo.
    pub fn step_page(&self, forward: bool) {
        let step = if self.st().layout == PageLayout::Two { 2 } else { 1 };
        let n = self.with_doc(|d| d.pages.len()).unwrap_or(0);
        let c = self.current();
        let to = if forward { c + step } else { c.saturating_sub(step) };
        if to < n && to != c {
            self.go_to(to, 0.0, true);
        }
    }

    fn key(&self, key: gdk::Key, mods: gdk::ModifierType) -> glib::Propagation {
        use gdk::Key as K;
        if self.is_editing() || mods.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::CONTROL_MASK) {
            return glib::Propagation::Proceed;
        }
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let arrow = match key {
            K::Left => Some((-1.0, 0.0)),
            K::Right => Some((1.0, 0.0)),
            K::Up => Some((0.0, -1.0)),
            K::Down => Some((0.0, 1.0)),
            _ => None,
        };
        if let Some((dx, dy)) = arrow {
            let k = if shift { 10.0 } else { 1.0 };
            if !self.selected_annots().is_empty() {
                self.edit_selected(t("preview.undo_move_annot"), |a| {
                    if !a.is_text_markup() {
                        a.translate(dx * k, dy * k);
                    }
                });
                return glib::Propagation::Stop;
            }
            if let Some((p, r)) = self.rect_selection() {
                self.set_rect_selection(Some((p, r.translated(dx * k, dy * k))));
                return glib::Propagation::Stop;
            }
            if self.is_model() {
                self.edit_view(|_, v| v.orbit(-dx as f32 * 0.08, -dy as f32 * 0.08));
                return glib::Propagation::Stop;
            }
            let adj = if dx != 0.0 { self.hadjustment() } else { self.vadjustment() };
            if let Some(a) = adj {
                let room = a.upper() - a.page_size();
                let d = dx + dy;
                let stuck = room < 1.0 || (d < 0.0 && a.value() < 0.5) || (d > 0.0 && a.value() > room - 0.5);
                if stuck {
                    // Sin nada que mover, las flechas pasan de página.
                    self.step_page(d > 0.0);
                } else {
                    a.set_value(a.value() + d * 60.0);
                }
            }
            return glib::Propagation::Stop;
        }
        match key {
            K::Delete | K::BackSpace if !self.selected_annots().is_empty() => self.delete_selected(),
            K::Escape => {
                let idle = self.tool() == Tool::Text && self.selected_annots().is_empty() && !self.has_text_selection();
                if idle {
                    let loupe = std::mem::take(&mut self.st().loupe);
                    self.queue_draw();
                    if loupe {
                        self.emit(Event::Tool);
                        return glib::Propagation::Stop;
                    }
                    return glib::Propagation::Proceed;
                }
                self.clear_selection();
                self.set_tool(Tool::Text);
            }
            K::Page_Down | K::space | K::Page_Up => {
                let down = key != K::Page_Up && !(key == K::space && shift);
                if let Some(a) = self.vadjustment() {
                    let room = a.upper() - a.page_size();
                    if self.st().layout != PageLayout::Continuous && ((down && a.value() > room - 1.0) || (!down && a.value() < 1.0)) {
                        self.step_page(down);
                    } else {
                        let v = a.value() + if down { self.screenful() } else { -self.screenful() };
                        a.set_value(v);
                    }
                }
            }
            K::Home => self.go_to(0, 0.0, true),
            K::End => self.go_to(usize::MAX, 0.0, true),
            K::Tab if self.with_doc(|d| d.kind == DocKind::Pdf).unwrap_or(false) && !self.text_fields().is_empty() => self.next_field(true),
            K::Return if self.selected_annots().len() == 1 => {
                let id = self.selected_annots()[0];
                self.edit_annot(id, false);
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }
}

pub fn mark_name(k: Kind) -> &'static str {
    match k {
        Kind::Underline => "preview.undo_underline",
        Kind::Strike => "preview.undo_strike",
        _ => "preview.undo_highlight",
    }
}

/// Punto fijo de un objeto al girarlo o escalarlo: `pivot` va de −1 a 1 dentro de su caja.
fn object_pivot(o: &model::Object, pivot: model::V3) -> model::V3 {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &o.mesh.pos {
        let p = o.transform.point(*p);
        (0..3).for_each(|i| (lo[i], hi[i]) = (lo[i].min(p[i]), hi[i].max(p[i])));
    }
    [0, 1, 2].map(|i| (lo[i] + hi[i]) * 0.5 + (hi[i] - lo[i]) * 0.5 * pivot[i])
}

/// Lleva el asa `h` a `p`. Con `keep`, sin cambiar la proporción.
pub(super) fn resize_rect(r: Rect, h: usize, p: Point, keep: bool) -> Rect {
    let (mut l, mut t, mut rr, mut b) = (r.x, r.y, r.right(), r.bottom());
    if matches!(h, 0 | 6 | 7) {
        l = p.0;
    }
    if matches!(h, 2..=4) {
        rr = p.0;
    }
    if matches!(h, 0..=2) {
        t = p.1;
    }
    if matches!(h, 4..=6) {
        b = p.1;
    }
    if keep && h % 2 == 0 && r.w > 0.0 && r.h > 0.0 {
        let k = ((rr - l).abs() / r.w).max((b - t).abs() / r.h);
        let (w, hh) = (r.w * k, r.h * k);
        if matches!(h, 0 | 6) { l = rr - w } else { rr = l + w }
        if matches!(h, 0 | 2) { t = b - hh } else { b = t + hh }
    }
    Rect::between((l, t), (rr, b))
}

fn move_handle(a: &mut Annot, o: &Annot, h: usize, p: Point, shift: bool) {
    if a.is_line() {
        let mut p = p;
        if shift && h < 2 {
            // De 45 en 45 grados respecto al otro extremo.
            let q = o.points[1 - h];
            let (dx, dy) = (p.0 - q.0, p.1 - q.1);
            let step = std::f64::consts::FRAC_PI_4;
            let t = (dy.atan2(dx) / step).round() * step;
            let l = dx.hypot(dy);
            p = (q.0 + t.cos() * l, q.1 + t.sin() * l);
        }
        if h == 2 {
            let m = ((a.points[0].0 + a.points[1].0) / 2.0, (a.points[0].1 + a.points[1].1) / 2.0);
            a.points.truncate(2);
            // Cerca del centro, la línea vuelve a ser recta.
            if (p.0 - m.0).hypot(p.1 - m.1) > 4.0 {
                a.points.push(p);
            }
        } else {
            if let Some(c) = o.points.get(2) {
                // La curva acompaña al extremo.
                let d = ((p.0 - o.points[h].0) / 2.0, (p.1 - o.points[h].1) / 2.0);
                a.points[2] = (c.0 + d.0, c.1 + d.1);
            }
            a.points[h] = p;
        }
        a.sync_line_rect();
        return;
    }
    if h >= 8 {
        if a.kind == Kind::Star {
            let c = a.rect.center();
            a.amount = ((p.0 - c.0) / (a.rect.w / 2.0)).hypot((p.1 - c.1) / (a.rect.h / 2.0)).clamp(0.08, 0.95);
        } else {
            a.points = vec![p];
        }
        return;
    }
    let ratio = shift || matches!(a.kind, Kind::Signature | Kind::Loupe);
    let r = resize_rect(o.rect, h, p, ratio);
    a.rect = Rect::new(r.x, r.y, r.w.max(4.0), r.h.max(4.0));
    if a.kind == Kind::Bubble {
        if let Some(t) = o.points.first() {
            // La punta se queda donde señalaba.
            a.points = vec![*t];
        }
    }
    if a.kind == Kind::Text {
        a.rect.h = a.text_height().max(a.style.font.size * 1.5);
    }
}

/// Figura que parece un trazo: línea, flecha no; rectángulo u óvalo si se cierra.
fn recognize(pts: &[(f64, f64, f64)], style: &Style, unit: f64) -> Option<Annot> {
    if pts.len() < 8 {
        return None;
    }
    let (a, b) = (pts[0], pts[pts.len() - 1]);
    let r = Rect::bounding(pts.iter().map(|p| (p.0, p.1)))?;
    let size = r.w.hypot(r.h);
    if size < 18.0 * unit {
        return None;
    }
    let chord = (a.0 - b.0).hypot(a.1 - b.1);
    let off = pts.iter().map(|p| preview_core::geom::segment_distance((p.0, p.1), (a.0, a.1), (b.0, b.1))).fold(0.0, f64::max);
    if chord > size * 0.9 && off < size * 0.035 {
        let mut l = Annot::new(Kind::Line, r, style);
        l.points = vec![(a.0, a.1), (b.0, b.1)];
        l.sync_line_rect();
        return Some(l);
    }
    if chord > size * 0.16 {
        return None;
    }
    // Cuánto se aparta el trazo de cada figura inscrita en su marco.
    let c = r.center();
    let (hw, hh) = ((r.w / 2.0).max(1.0), (r.h / 2.0).max(1.0));
    let (mut oval, mut boxy) = (0.0, 0.0);
    for p in pts {
        let (x, y) = (((p.0 - c.0) / hw).abs(), ((p.1 - c.1) / hh).abs());
        oval += (x.hypot(y) - 1.0).abs();
        boxy += (x.max(y) - 1.0).abs();
    }
    let n = pts.len() as f64;
    let (oval, boxy) = (oval / n, boxy / n);
    let kind = if oval < boxy && oval < 0.09 { Kind::Oval } else if boxy < 0.07 { Kind::Rectangle } else { return None };
    Some(Annot::new(kind, r, style))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_resize_and_keep_ratio() {
        let r = Rect::new(10.0, 10.0, 20.0, 10.0);
        assert_eq!(resize_rect(r, 4, (50.0, 40.0), false), Rect::new(10.0, 10.0, 40.0, 30.0));
        let k = resize_rect(r, 4, (50.0, 15.0), true);
        assert!((k.w / k.h - 2.0).abs() < 1e-9 && (k.w - 40.0).abs() < 1e-9);
        // Pasarse del lado contrario le da la vuelta sin dejarlo negativo.
        assert_eq!(resize_rect(r, 3, (0.0, 0.0), false), Rect::new(0.0, 10.0, 10.0, 10.0));
    }

    #[test]
    fn a_sketch_becomes_the_shape_it_looks_like() {
        let s = Style::default();
        let ring: Vec<_> = (0..=60).map(|i| f64::from(i) / 60.0 * std::f64::consts::TAU).map(|t| (100.0 + 50.0 * t.cos(), 100.0 + 30.0 * t.sin(), 1.0)).collect();
        assert_eq!(recognize(&ring, &s, 1.0).map(|a| a.kind), Some(Kind::Oval));
        let line: Vec<_> = (0..20).map(|i| (f64::from(i) * 5.0, f64::from(i) * 2.0 + f64::from(i % 2) * 0.5, 1.0)).collect();
        assert_eq!(recognize(&line, &s, 1.0).map(|a| a.kind), Some(Kind::Line));
        let mut b = Vec::new();
        for (p, q) in [((0.0, 0.0), (80.0, 0.0)), ((80.0, 0.0), (80.0, 50.0)), ((80.0, 50.0), (0.0, 50.0)), ((0.0, 50.0), (0.0, 0.0))] {
            b.extend((0..12).map(|i| f64::from(i) / 12.0).map(|t| (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t, 1.0)));
        }
        assert_eq!(recognize(&b, &s, 1.0).map(|a| a.kind), Some(Kind::Rectangle));
        let wave: Vec<_> = (0..40).map(|i| (f64::from(i) * 4.0, (f64::from(i) * 0.6).sin() * 30.0, 1.0)).collect();
        assert!(recognize(&wave, &s, 1.0).is_none());
    }
}

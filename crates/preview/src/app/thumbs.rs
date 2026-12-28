//! Miniaturas de las páginas: la columna de la barra lateral y la hoja de contactos.
//!
//! Se dibujan solo las que se ven; el arrastre reordena páginas, las pasa de un documento a otro
//! (también de otra ventana) y recibe archivos.

use super::canvas::{rect, rgba, texture, Docs};
use super::work::{Done, Job, Key, Output, Pool, What};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, gio, graphene, gsk, pango};
use malus_de_common::i18n::{t, tf};
use preview_core::document::Values;
use preview_core::geom::Rect;
use preview_core::model::render::Quality;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

const LABEL: f64 = 18.0;
const PAD: f64 = 8.0;
const HEADER: f64 = 24.0;
/// Lo que viaja al arrastrar páginas.
const DRAG_PREFIX: &str = "malus-preview-pages:";

pub enum ThumbEvent {
    /// Página elegida (documento, página).
    Select(u64, u64),
    Activate(u64, u64),
    /// Páginas arrastradas delante de la posición `at` de un documento.
    Move { pages: Vec<u64>, doc: u64, at: usize, copy: bool },
    /// Archivos soltados: sobre un documento, en esa posición; si no, como documentos nuevos.
    Files { paths: Vec<PathBuf>, into: Option<(u64, usize)> },
    Delete,
    Menu(f64, f64),
}

#[derive(Clone)]
struct CellBox {
    doc: u64,
    page: u64,
    index: usize,
    r: Rect,
    label: String,
}

#[derive(Default)]
struct State {
    docs: Docs,
    cells: Vec<CellBox>,
    headers: Vec<(Rect, String, u64)>,
    selected: Vec<u64>,
    /// Desde dónde se extiende la selección con Mayúsculas.
    anchor: u64,
    tex: HashMap<u64, (Key, gdk::MemoryTexture)>,
    values: HashMap<u64, Arc<Values>>,
    drop_at: Option<(u64, usize, Rect)>,
    height: f64,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Thumbs {
        pub(super) st: RefCell<State>,
        pub grid: Cell<bool>,
        pub size: Cell<f64>,
        pub scroll: OnceCell<glib::WeakRef<gtk4::ScrolledWindow>>,
        pub pool: OnceCell<Pool>,
        pub on_event: RefCell<Option<Rc<dyn Fn(ThumbEvent)>>>,
        pub scheduled: Cell<bool>,
        pub laid_width: Cell<i32>,
        /// Alto de la barra que flota encima.
        pub top: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Thumbs {
        const NAME: &'static str = "MalusPreviewThumbs";
        type Type = super::Thumbs;
        type ParentType = gtk4::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("previewthumbs");
            klass.set_accessible_role(gtk4::AccessibleRole::List);
        }
    }

    impl ObjectImpl for Thumbs {
        fn constructed(&self) {
            self.parent_constructed();
            let o = self.obj();
            o.set_focusable(true);
            self.size.set(132.0);
            let w = o.downgrade();
            let _ = self.pool.set(Pool::new("miniaturas", move |d| {
                if let Some(t) = w.upgrade() {
                    t.finished(d);
                }
            }));
            o.setup_input();
        }
    }

    impl WidgetImpl for Thumbs {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, o: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if o == gtk4::Orientation::Horizontal {
                return (0, 120, -1, -1);
            }
            let w = if for_size > 0 { for_size } else { self.obj().width().max(1) };
            let h = self.obj().layout(w).ceil() as i32;
            (h, h, -1, -1)
        }

        fn size_allocate(&self, w: i32, _h: i32, _b: i32) {
            self.obj().layout(w);
            self.obj().schedule();
        }

        fn snapshot(&self, s: &gtk4::Snapshot) {
            self.obj().draw(s);
        }

        fn focus(&self, d: gtk4::DirectionType) -> bool {
            // Con las flechas, el foco se queda aquí: mueven la selección.
            if matches!(d, gtk4::DirectionType::TabForward | gtk4::DirectionType::TabBackward) {
                if self.obj().has_focus() { false } else { self.obj().grab_focus() }
            } else {
                self.obj().has_focus()
            }
        }
    }
}

glib::wrapper! {
    pub struct Thumbs(ObjectSubclass<imp::Thumbs>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Thumbs {
    /// Las miniaturas dentro de su zona con desplazamiento.
    pub fn new(docs: &Docs, grid: bool) -> (Self, gtk4::ScrolledWindow) {
        let t: Self = glib::Object::new();
        t.imp().st.borrow_mut().docs = docs.clone();
        t.imp().grid.set(grid);
        if grid {
            t.imp().size.set(170.0);
        }
        let scroll = gtk4::ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).vexpand(true).hexpand(true).child(&t).build();
        let _ = t.imp().scroll.set(scroll.downgrade());
        let w = t.downgrade();
        scroll.vadjustment().connect_value_changed(move |_| {
            if let Some(t) = w.upgrade() {
                t.schedule();
                t.queue_draw();
            }
        });
        (t, scroll)
    }

    pub fn connect_event(&self, f: impl Fn(ThumbEvent) + 'static) {
        *self.imp().on_event.borrow_mut() = Some(Rc::new(f));
    }

    fn emit(&self, e: ThumbEvent) {
        let f = self.imp().on_event.borrow().clone();
        if let Some(f) = f {
            f(e);
        }
    }

    fn view(&self) -> Rect {
        let v = self.imp().scroll.get().and_then(|s| s.upgrade()).map(|s| s.vadjustment());
        v.map_or(Rect::new(0.0, 0.0, 1000.0, 1000.0), |a| Rect::new(0.0, a.value(), f64::from(self.width()), a.page_size()))
    }

    /// El contenido cambió: recoloca y vuelve a pedir.
    pub fn sync(&self) {
        self.imp().laid_width.set(-1);
        self.queue_resize();
        self.schedule();
        self.queue_draw();
    }

    /// Deja arriba el hueco de la barra: las miniaturas pasan por debajo.
    pub fn set_top(&self, top: i32) {
        if self.imp().top.replace(top) == top {
            return;
        }
        if let Some(s) = self.imp().scroll.get().and_then(|s| s.upgrade()) {
            s.vscrollbar().set_margin_top(top);
        }
        self.sync();
    }

    pub fn set_size(&self, s: f64) {
        self.imp().size.set(s);
        self.sync();
    }

    pub fn size(&self) -> f64 {
        self.imp().size.get()
    }

    fn layout(&self, width: i32) -> f64 {
        let i = self.imp();
        if i.laid_width.get() == width {
            return i.st.borrow().height;
        }
        i.laid_width.set(width);
        let grid = i.grid.get();
        let mut st = i.st.borrow_mut();
        let docs = st.docs.clone();
        let docs = docs.borrow();
        let w = f64::from(width);
        let size = i.size.get();
        let (mut cells, mut headers) = (Vec::new(), Vec::new());
        let mut y = f64::from(i.top.get()) + if grid { 12.0 } else { 4.0 };
        for d in docs.iter() {
            let old = st.values.get(&d.id).filter(|v| ***v == d.values).cloned();
            st.values.insert(d.id, old.unwrap_or_else(|| Arc::new(d.values.clone())));
            let many = d.pages.len() > 1;
            if many && docs.len() > 1 {
                headers.push((Rect::new(PAD, y, w - PAD * 2.0, HEADER), d.title.clone(), d.id));
                y += HEADER;
            }
            // Caja de la miniatura: tan ancha como se pida y no más alta que ancha y un tercio.
            let boxw = if grid { size } else { size.min(w - 28.0) };
            let fit = |p: &preview_core::document::Page| {
                let (pw, ph) = p.size();
                let k = (boxw / pw).min(boxw * 1.32 / ph).min(if p.image().is_some() { 1.0f64.max(24.0 / pw.max(ph)) } else { f64::MAX });
                ((pw * k).max(4.0), (ph * k).max(4.0))
            };
            let cols = if grid { (((w - 24.0) / (boxw + 24.0)).floor() as usize).max(1) } else { 1 };
            let gap = if grid { (w - cols as f64 * boxw) / (cols as f64 + 1.0) } else { 0.0 };
            for row in (0..d.pages.len()).step_by(cols) {
                let n = cols.min(d.pages.len() - row);
                let tallest = (row..row + n).map(|k| fit(&d.pages[k]).1).fold(0.0, f64::max);
                for c in 0..n {
                    let index = row + c;
                    let p = &d.pages[index];
                    let (tw, th) = fit(p);
                    let cx = if grid { gap + c as f64 * (boxw + gap) + boxw / 2.0 } else { w / 2.0 };
                    let label = if many || p.label.is_some() { p.label.clone().unwrap_or_else(|| (index + 1).to_string()) } else { d.title.clone() };
                    cells.push(CellBox { doc: d.id, page: p.id, index, r: Rect::new(cx - tw / 2.0, y + PAD + (tallest - th) / 2.0, tw, th), label });
                }
                y += tallest + PAD * 2.0 + LABEL + if grid { 12.0 } else { 6.0 };
            }
            if many && docs.len() > 1 {
                y += 6.0;
            }
        }
        st.selected.retain(|s| cells.iter().any(|c| c.page == *s));
        st.tex.retain(|k, _| cells.iter().any(|c| c.page == *k));
        st.cells = cells;
        st.headers = headers;
        st.height = y + 8.0;
        st.height
    }

    fn schedule(&self) {
        if self.imp().scheduled.replace(true) {
            return;
        }
        let w = self.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(t) = w.upgrade() {
                t.imp().scheduled.set(false);
                t.request();
            }
        });
    }

    fn request(&self) {
        if !self.is_mapped() {
            return;
        }
        let view = self.view();
        let near = view.inflate(view.h);
        let sf = self.native().and_then(|n| n.surface()).map_or(1.0, |s| s.scale());
        let st = self.imp().st.borrow();
        let docs = st.docs.borrow();
        let (mut now, mut later) = (Vec::new(), Vec::new());
        for c in st.cells.iter().filter(|c| c.r.intersect(&near).is_some()) {
            let Some(p) = docs.iter().find(|d| d.id == c.doc).and_then(|d| d.pages.get(c.index)) else { continue };
            let (pw, ph) = p.size();
            let what = if p.is_model() {
                What::Model { w: (c.r.w * sf) as usize, h: (c.r.h * sf) as usize, quality: Quality::Draft }
            } else {
                What::Page { scale: c.r.w * sf / pw, area: Rect::new(0.0, 0.0, pw, ph), annots: true }
            };
            let j = Job { page: p.clone(), values: st.values.get(&c.doc).cloned().unwrap_or_default(), what, proof: None };
            if st.tex.get(&c.page).is_some_and(|t| t.0 == j.key()) {
                continue;
            }
            if c.r.intersect(&view).is_some() { now.push(j) } else { later.push(j) }
        }
        now.append(&mut later);
        if let Some(p) = self.imp().pool.get() {
            p.want(now);
        }
    }

    fn finished(&self, d: Done) {
        let key = d.job.key();
        if let Output::Image(i) = d.output {
            self.imp().st.borrow_mut().tex.insert(d.job.page.id, (key, texture(&i)));
        }
        self.queue_draw();
        // Mientras se dibujaba pudo cambiar algo.
        self.schedule();
    }

    fn draw(&self, s: &gtk4::Snapshot) {
        let view = self.view().inflate(40.0);
        let st = self.imp().st.borrow();
        let focused = self.has_focus();
        let fg = self.color();
        let accent = malus_de_ui::tokens::accent();
        let layout = self.create_pango_layout(None);
        let mut font = self.pango_context().font_description().unwrap_or_default();
        font.set_absolute_size(12.0 * f64::from(pango::SCALE));
        layout.set_ellipsize(pango::EllipsizeMode::Middle);
        layout.set_alignment(pango::Alignment::Center);
        for (r, title, _) in &st.headers {
            if r.intersect(&view).is_none() {
                continue;
            }
            let mut f = font.clone();
            f.set_weight(pango::Weight::Semibold);
            layout.set_font_description(Some(&f));
            layout.set_width((r.w * f64::from(pango::SCALE)) as i32);
            layout.set_text(title);
            s.save();
            s.translate(&graphene::Point::new(r.x as f32, r.y as f32 + 5.0));
            s.append_layout(&layout, &gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), 0.75));
            s.restore();
        }
        layout.set_font_description(Some(&font));
        // Tras una imagen transparente la sombra se vería como un fondo.
        let docs = st.docs.borrow();
        let see_through = |id: u64| docs.iter().find_map(|d| d.pages.iter().find(|p| p.id == id)).and_then(|p| p.image()).is_some_and(|i| i.has_alpha);
        for c in st.cells.iter().filter(|c| c.r.inflate(30.0).intersect(&view).is_some()) {
            let on = st.selected.contains(&c.page);
            let cell = cell_rect(c, self.imp().size.get());
            if on {
                let cr = s.append_cairo(&rect(cell));
                malus_de_ui::shape::squircle(&cr, cell.x, cell.y, cell.w, cell.h, 12.0);
                if focused {
                    cr.set_source_rgba(accent.r, accent.g, accent.b, 1.0);
                } else {
                    cr.set_source_rgba(f64::from(fg.red()), f64::from(fg.green()), f64::from(fg.blue()), 0.14);
                }
                let _ = cr.fill();
            }
            let g = rect(c.r);
            // Sombra corta a capas: la de GSK deja manchas en las esquinas a este tamaño.
            let shadow: &[(f64, f32)] = if see_through(c.page) { &[] } else { &[(2.0, 0.05), (1.0, 0.09), (0.5, 0.10)] };
            for &(by, alpha) in shadow {
                s.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, alpha), &rect(c.r.inflate(by).translated(0.0, 0.5)));
            }
            match st.tex.get(&c.page) {
                Some((_, t)) => s.append_scaled_texture(t, gsk::ScalingFilter::Linear, &g),
                None => s.append_color(&gdk::RGBA::new(1.0, 1.0, 1.0, 0.85), &g),
            }
            layout.set_width((cell.w * f64::from(pango::SCALE)) as i32 - 12 * pango::SCALE);
            layout.set_text(&c.label);
            s.save();
            s.translate(&graphene::Point::new(cell.x as f32 + 6.0, (cell.bottom() - LABEL - 1.0) as f32));
            let ink = if on && focused { gdk::RGBA::WHITE } else { gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), 0.85) };
            s.append_layout(&layout, &ink);
            s.restore();
        }
        if let Some((_, _, r)) = &st.drop_at {
            s.append_color(&rgba(accent, 1.0), &rect(*r));
        }
    }

    // ---- Selección ----

    /// Páginas elegidas, en el orden en que se ven.
    pub fn selected(&self) -> Vec<(u64, u64)> {
        let st = self.imp().st.borrow();
        st.cells.iter().filter(|c| st.selected.contains(&c.page)).map(|c| (c.doc, c.page)).collect()
    }

    /// Sigue al lienzo: elige la página y la deja a la vista.
    pub fn select(&self, page: u64) {
        {
            let mut st = self.imp().st.borrow_mut();
            if st.selected.len() != 1 || st.selected[0] != page {
                st.selected = vec![page];
            }
            st.anchor = page;
        }
        self.reveal(page);
        self.queue_draw();
    }

    pub fn select_all(&self) {
        let mut st = self.imp().st.borrow_mut();
        st.selected = st.cells.iter().map(|c| c.page).collect();
        drop(st);
        self.queue_draw();
    }

    fn reveal(&self, page: u64) {
        let r = {
            let st = self.imp().st.borrow();
            let Some(c) = st.cells.iter().find(|c| c.page == page) else { return };
            cell_rect(c, self.imp().size.get())
        };
        let Some(a) = self.imp().scroll.get().and_then(|s| s.upgrade()).map(|s| s.vadjustment()) else { return };
        let top = f64::from(self.imp().top.get());
        if r.y < a.value() + top {
            a.set_value(r.y - 6.0 - top);
        } else if r.bottom() > a.value() + a.page_size() {
            a.set_value(r.bottom() + 6.0 - a.page_size());
        }
    }

    fn at(&self, x: f64, y: f64) -> Option<CellBox> {
        let st = self.imp().st.borrow();
        let size = self.imp().size.get();
        st.cells.iter().find(|c| cell_rect(c, size).contains((x, y))).cloned()
    }

    /// Hueco donde caería lo arrastrado: documento, posición y raya que lo señala.
    fn gap(&self, x: f64, y: f64) -> Option<(u64, usize, Rect)> {
        let st = self.imp().st.borrow();
        let size = self.imp().size.get();
        let grid = self.imp().grid.get();
        let c = st.cells.iter().min_by(|a, b| {
            let d = |c: &CellBox| {
                let m = cell_rect(c, size).center();
                (m.1 - y).abs() * if grid { 3.0 } else { 1.0 } + if grid { (m.0 - x).abs() } else { 0.0 }
            };
            d(a).total_cmp(&d(b))
        })?;
        let r = cell_rect(c, size);
        let after = if grid { x > r.center().0 } else { y > r.center().1 };
        let line = if grid {
            Rect::new(if after { r.right() + 3.0 } else { r.x - 5.0 }, r.y, 2.5, r.h)
        } else {
            Rect::new(r.x, if after { r.bottom() + 2.0 } else { r.y - 4.0 }, r.w, 2.5)
        };
        Some((c.doc, c.index + usize::from(after), line))
    }

    fn setup_input(&self) {
        let click = gtk4::GestureClick::builder().button(0).build();
        let me = self.downgrade();
        click.connect_pressed(move |g, n, x, y| {
            let Some(t) = me.upgrade() else { return };
            t.grab_focus();
            let c = t.at(x, y);
            let mods = g.current_event_state();
            let Some(c) = c else { return };
            if g.current_button() == 3 {
                if !t.imp().st.borrow().selected.contains(&c.page) {
                    t.select(c.page);
                    t.emit(ThumbEvent::Select(c.doc, c.page));
                }
                t.emit(ThumbEvent::Menu(x, y));
                return;
            }
            if n == 2 {
                t.emit(ThumbEvent::Activate(c.doc, c.page));
                return;
            }
            let toggle = mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK);
            if toggle || mods.contains(gdk::ModifierType::SHIFT_MASK) {
                let mut st = t.imp().st.borrow_mut();
                if toggle {
                    if st.selected.contains(&c.page) && st.selected.len() > 1 {
                        st.selected.retain(|p| *p != c.page);
                    } else if !st.selected.contains(&c.page) {
                        st.selected.push(c.page);
                    }
                    st.anchor = c.page;
                } else {
                    let i = |p: u64| st.cells.iter().position(|c| c.page == p).unwrap_or(0);
                    let (a, b) = (i(st.anchor), i(c.page));
                    st.selected = st.cells[a.min(b)..=a.max(b)].iter().map(|c| c.page).collect();
                }
                drop(st);
                t.queue_draw();
                t.emit(ThumbEvent::Select(c.doc, c.page));
            } else if !t.imp().st.borrow().selected.contains(&c.page) {
                t.select(c.page);
                t.emit(ThumbEvent::Select(c.doc, c.page));
            }
        });
        let me = self.downgrade();
        click.connect_released(move |g, n, x, y| {
            let Some(t) = me.upgrade() else { return };
            // Pulsar una de varias elegidas la deja sola, pero al soltar: si no, no se podrían arrastrar.
            let plain = !g.current_event_state().intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK | gdk::ModifierType::SHIFT_MASK);
            if let (1, 1, true, Some(c)) = (n, g.current_button(), plain, t.at(x, y)) {
                t.select(c.page);
                t.emit(ThumbEvent::Select(c.doc, c.page));
            }
        });
        self.add_controller(click);

        let keys = gtk4::EventControllerKey::new();
        let me = self.downgrade();
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(t) = me.upgrade() else { return glib::Propagation::Proceed };
            if mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK | gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            let step: isize = match key {
                gdk::Key::Up if t.imp().grid.get() => -(t.columns() as isize),
                gdk::Key::Down if t.imp().grid.get() => t.columns() as isize,
                gdk::Key::Up | gdk::Key::Left => -1,
                gdk::Key::Down | gdk::Key::Right => 1,
                gdk::Key::Delete | gdk::Key::BackSpace => {
                    t.emit(ThumbEvent::Delete);
                    return glib::Propagation::Stop;
                }
                gdk::Key::Return => {
                    if let Some((d, p)) = t.selected().first() {
                        t.emit(ThumbEvent::Activate(*d, *p));
                    }
                    return glib::Propagation::Stop;
                }
                _ => return glib::Propagation::Proceed,
            };
            let to = {
                let st = t.imp().st.borrow();
                let at = st.selected.last().and_then(|p| st.cells.iter().position(|c| c.page == *p));
                let next = at.map_or(0, |a| a as isize + step);
                usize::try_from(next).ok().and_then(|n| st.cells.get(n)).map(|c| (c.doc, c.page))
            };
            if let Some((d, p)) = to {
                t.select(p);
                t.emit(ThumbEvent::Select(d, p));
            }
            glib::Propagation::Stop
        });
        self.add_controller(keys);
        let focus = gtk4::EventControllerFocus::new();
        let me = self.downgrade();
        focus.connect_enter(move |_| {
            if let Some(t) = me.upgrade() {
                t.queue_draw();
            }
        });
        let me = self.downgrade();
        focus.connect_leave(move |_| {
            if let Some(t) = me.upgrade() {
                t.queue_draw();
            }
        });
        self.add_controller(focus);

        let drag = gtk4::DragSource::builder().actions(gdk::DragAction::MOVE | gdk::DragAction::COPY).build();
        let me = self.downgrade();
        drag.connect_prepare(move |_, x, y| {
            let t = me.upgrade()?;
            t.at(x, y)?;
            let ids: Vec<String> = t.selected().iter().map(|p| p.1.to_string()).collect();
            (!ids.is_empty()).then(|| gdk::ContentProvider::for_value(&format!("{DRAG_PREFIX}{}", ids.join(",")).to_value()))
        });
        let me = self.downgrade();
        drag.connect_drag_begin(move |s, _| {
            let Some(t) = me.upgrade() else { return };
            let st = t.imp().st.borrow();
            if let Some((_, tex)) = st.selected.first().and_then(|p| st.tex.get(p)) {
                let snap = gtk4::Snapshot::new();
                let k = 96.0 / tex.width().max(tex.height()) as f32;
                let (w, h) = (tex.width() as f32 * k, tex.height() as f32 * k);
                for i in (0..st.selected.len().min(3)).rev() {
                    let d = i as f32 * 5.0;
                    snap.append_color(&gdk::RGBA::new(1.0, 1.0, 1.0, 0.9), &graphene::Rect::new(d, d, w, h));
                    if i == 0 {
                        snap.append_scaled_texture(tex, gsk::ScalingFilter::Linear, &graphene::Rect::new(0.0, 0.0, w, h));
                    }
                }
                s.set_icon(snap.to_paintable(None).as_ref(), 20, 20);
            }
        });
        self.add_controller(drag);

        let drop = gtk4::DropTarget::new(glib::Type::INVALID, gdk::DragAction::MOVE | gdk::DragAction::COPY);
        drop.set_types(&[gdk::FileList::static_type(), String::static_type()]);
        drop.set_preload(true);
        let me = self.downgrade();
        drop.connect_motion(move |d, x, y| {
            let Some(t) = me.upgrade() else { return gdk::DragAction::empty() };
            let pages = d.value().and_then(|v| v.get::<String>().ok()).is_some_and(|s| s.starts_with(DRAG_PREFIX));
            let g = t.gap(x, y);
            t.imp().st.borrow_mut().drop_at = g;
            t.queue_draw();
            if pages && !d.current_event_state().contains(gdk::ModifierType::ALT_MASK) { gdk::DragAction::MOVE } else { gdk::DragAction::COPY }
        });
        let me = self.downgrade();
        drop.connect_leave(move |_| {
            if let Some(t) = me.upgrade() {
                t.imp().st.borrow_mut().drop_at = None;
                t.queue_draw();
            }
        });
        let me = self.downgrade();
        drop.connect_drop(move |d, v, x, y| {
            let Some(t) = me.upgrade() else { return false };
            let g = t.gap(x, y);
            t.imp().st.borrow_mut().drop_at = None;
            t.queue_draw();
            if let Ok(l) = v.get::<gdk::FileList>() {
                let paths: Vec<PathBuf> = l.files().iter().filter_map(|f: &gio::File| f.path()).collect();
                // Entre dos páginas de un documento, se insertan; al final de la lista, aparte.
                let last = t.imp().st.borrow().height - 12.0;
                let into = g.filter(|_| y < last).map(|g| (g.0, g.1));
                t.emit(ThumbEvent::Files { paths, into });
                return true;
            }
            let Some(ids) = v.get::<String>().ok().and_then(|s| s.strip_prefix(DRAG_PREFIX).map(|l| l.split(',').filter_map(|i| i.parse().ok()).collect::<Vec<u64>>())) else { return false };
            let Some((doc, at, _)) = g else { return false };
            let copy = d.current_event_state().contains(gdk::ModifierType::ALT_MASK);
            t.emit(ThumbEvent::Move { pages: ids, doc, at, copy });
            true
        });
        self.add_controller(drop);
        self.set_has_tooltip(true);
        self.connect_query_tooltip(|t, x, y, _, tip| {
            let Some(c) = t.at(f64::from(x), f64::from(y)) else { return false };
            let st = t.imp().st.borrow();
            let docs = st.docs.borrow();
            let Some(d) = docs.iter().find(|d| d.id == c.doc) else { return false };
            let page = tf("preview.page_n_of", &[("n", &(c.index + 1).to_string()), ("total", &d.pages.len().to_string())]);
            tip.set_text(Some(&if d.pages.len() > 1 { format!("{} — {page}", d.title) } else { d.title.clone() }));
            true
        });
        self.update_property(&[gtk4::accessible::Property::Label(t("preview.menu_thumbnails"))]);
    }

    fn columns(&self) -> usize {
        let st = self.imp().st.borrow();
        let Some(first) = st.cells.first() else { return 1 };
        let mid = |c: &CellBox| c.r.center().1;
        st.cells.iter().take_while(|c| (mid(c) - mid(first)).abs() < 2.0).count().max(1)
    }
}

fn cell_rect(c: &CellBox, size: f64) -> Rect {
    let w = (c.r.w + PAD * 2.0).max((size * 0.8).min(110.0));
    let m = c.r.center();
    Rect::new(m.0 - w / 2.0, c.r.y - PAD, w, c.r.h + PAD * 1.5 + LABEL + 3.0)
}

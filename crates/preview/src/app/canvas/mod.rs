//! El lienzo: páginas del documento a la vista, con su zoom, su texto y sus anotaciones.
//!
//! La página se dibuja en otro hilo **sin** anotaciones y llega como textura; las anotaciones
//! van encima, en directo, y así se arrastran sin esperar a nadie.

mod edit;
mod input;

pub use input::mark_name;

use super::work::{Done, Info, Job, Output, Pool, What};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, graphene, gsk, Adjustment};
use libadwaita::prelude::AnimationExt;
use malus_de_ui::tokens::Rgba;
use preview_core::annot::{Annot, Kind, Style};
use preview_core::document::{DocKind, Document, Page, Source, Values};
use preview_core::geom::{Point, Rect};
use preview_core::model::render::Quality;
use preview_core::raster::Raster;
use preview_core::settings::{FullScale, PageLayout};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

pub type Docs = Rc<RefCell<Vec<Document>>>;

/// Separación entre páginas y con el borde.
const GAP: f64 = 12.0;
/// Píxeles de la textura de una página entera; con más zoom se añade el trozo que se ve.
const MAX_TEXTURE: f64 = 9_000_000.0;
pub const MIN_ZOOM: f64 = 0.02;
pub const MAX_ZOOM: f64 = 32.0;
const HANDLE: f64 = 4.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Seleccionar texto (y anotaciones).
    #[default]
    Text,
    Rect,
    /// Selección automática: zona de color parecido.
    Auto,
    Redact,
    Sketch,
    Draw,
    /// Manipulador 3D.
    Move3d,
    Rotate3d,
    Scale3d,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ZoomMode {
    Fit,
    Fixed(f64),
}

pub enum Event {
    /// Otra página a la vista.
    Page(usize),
    /// Cambió lo seleccionado (texto, anotación o rectángulo).
    Selection,
    /// Se editó el documento.
    Edited,
    Tool,
    Zoom,
    /// Llegó el texto, los enlaces y los campos de una página.
    Info(u64),
    Uri(String),
    Open(Vec<std::path::PathBuf>),
    /// Botón derecho en este punto del lienzo.
    Menu(f64, f64),
    /// Abrir el texto de una nota.
    Note(u64),
}

/// Página colocada: rectángulo en el contenido y escala de sus unidades.
#[derive(Debug, Clone, Copy)]
pub(super) struct Item {
    pub id: u64,
    pub index: usize,
    pub r: Rect,
    pub s: f64,
}

struct Tex {
    base: Arc<Page>,
    values: Arc<Values>,
    proof: Option<Arc<Vec<u8>>>,
    texture: gdk::MemoryTexture,
    raster: Raster,
    surface: OnceCell<Option<cairo::ImageSurface>>,
    scale: f64,
    area: Rect,
    /// En un modelo: con toda la calidad.
    full: bool,
}

pub(super) struct TextSel {
    /// (página, hueco) donde empezó y donde está.
    pub a: (usize, usize),
    pub b: (usize, usize),
}

#[derive(Default)]
pub(super) struct State {
    pub docs: Option<Docs>,
    pub doc: u64,
    pub items: Vec<Item>,
    pub content: (f64, f64),
    pub zoom: f64,
    pub mode: Option<ZoomMode>,
    pub layout: PageLayout,
    pub cur: usize,
    pub image_scale: FullScale,
    pub pdf_scale: FullScale,
    pub proof: Option<Arc<Vec<u8>>>,
    pub checker: bool,
    pub background: Option<(f64, f64, f64)>,
    /// La página sin anotaciones, estable mientras no cambie el contenido.
    bases: HashMap<u64, Arc<Page>>,
    values: Arc<Values>,
    tex: HashMap<u64, Tex>,
    detail: HashMap<u64, Tex>,
    nodes: HashMap<u64, (Arc<Page>, u64, u64, gsk::RenderNode)>,
    pub info: HashMap<u64, (Arc<Page>, Arc<Info>)>,
    pub tool: Tool,
    /// Resaltar en cuanto se selecciona: tipo y color.
    pub marker: Option<(Kind, preview_core::annot::Color)>,
    pub style: Style,
    pub author: String,
    pub text_sel: Option<TextSel>,
    pub rect_sel: Option<(u64, Rect)>,
    pub mask_sel: Option<(u64, Rc<Vec<bool>>, gdk::MemoryTexture)>,
    pub annot_sel: Vec<u64>,
    pub hits: HashMap<u64, Vec<Vec<Rect>>>,
    pub hit: Option<(u64, usize)>,
    pub forms: bool,
    pub loupe: bool,
    pub pointer: Option<Point>,
    pub pivot: preview_core::model::V3,
    pub moving_model: bool,
    /// Trazos en curso, en espacio de página.
    pub stroke: Option<(u64, Kind, Vec<(f64, f64, f64)>)>,
}

mod imp {
    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::Canvas)]
    pub struct Canvas {
        #[property(get, set = Self::set_hadj, override_interface = gtk4::Scrollable, nullable)]
        pub hadjustment: RefCell<Option<Adjustment>>,
        #[property(get, set = Self::set_vadj, override_interface = gtk4::Scrollable, nullable)]
        pub vadjustment: RefCell<Option<Adjustment>>,
        #[property(get, set, override_interface = gtk4::Scrollable, builder(gtk4::ScrollablePolicy::Minimum))]
        pub hscroll_policy: Cell<gtk4::ScrollablePolicy>,
        #[property(get, set, override_interface = gtk4::Scrollable, builder(gtk4::ScrollablePolicy::Minimum))]
        pub vscroll_policy: Cell<gtk4::ScrollablePolicy>,
        pub(in crate::app) state: RefCell<State>,
        pub on_event: RefCell<Option<Rc<dyn Fn(Event)>>>,
        pub pool: OnceCell<Pool>,
        pub reader: OnceCell<Pool>,
        pub scheduled: Cell<bool>,
        pub handlers: RefCell<Vec<(Adjustment, glib::SignalHandlerId)>>,
        pub drag: RefCell<input::Drag>,
        pub clicks: Cell<(u32, f64, f64, u32)>,
        pub editor: RefCell<Option<edit::Editor>>,
        pub settle: RefCell<Option<glib::SourceId>>,
        pub anim: RefCell<Option<libadwaita::TimedAnimation>>,
        pub autoscroll: RefCell<Option<gtk4::TickCallbackId>>,
        pub history: RefCell<(Vec<(usize, f64)>, Vec<(usize, f64)>)>,
        /// Alto de la barra que flota encima: las páginas pasan por debajo.
        pub top: Cell<f64>,
    }

    // A mano: `ScrollablePolicy` no tiene valor por defecto.
    impl Default for Canvas {
        fn default() -> Self {
            Self {
                hadjustment: RefCell::default(),
                vadjustment: RefCell::default(),
                hscroll_policy: Cell::new(gtk4::ScrollablePolicy::Minimum),
                vscroll_policy: Cell::new(gtk4::ScrollablePolicy::Minimum),
                state: RefCell::default(),
                on_event: RefCell::default(),
                pool: OnceCell::new(),
                reader: OnceCell::new(),
                scheduled: Cell::default(),
                handlers: RefCell::default(),
                drag: RefCell::default(),
                clicks: Cell::default(),
                editor: RefCell::default(),
                settle: RefCell::default(),
                anim: RefCell::default(),
                autoscroll: RefCell::default(),
                history: RefCell::default(),
                top: Cell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "MalusPreviewCanvas";
        type Type = super::Canvas;
        type ParentType = gtk4::Widget;
        type Interfaces = (gtk4::Scrollable,);

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("previewcanvas");
            klass.set_accessible_role(gtk4::AccessibleRole::Document);
        }
    }

    impl Canvas {
        fn attach(&self, slot: &RefCell<Option<Adjustment>>, adj: Option<Adjustment>) {
            if let Some(old) = slot.borrow_mut().take() {
                self.handlers.borrow_mut().retain_mut(|(a, _)| *a != old);
            }
            if let Some(a) = &adj {
                let w = self.obj().downgrade();
                let id = a.connect_value_changed(move |_| {
                    if let Some(c) = w.upgrade() {
                        c.scrolled();
                    }
                });
                self.handlers.borrow_mut().push((a.clone(), id));
            }
            *slot.borrow_mut() = adj;
            self.obj().queue_allocate();
        }

        fn set_hadj(&self, adj: Option<Adjustment>) {
            self.attach(&self.hadjustment, adj);
        }

        fn set_vadj(&self, adj: Option<Adjustment>) {
            self.attach(&self.vadjustment, adj);
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for Canvas {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_focusable(true);
            obj.set_overflow(gtk4::Overflow::Hidden);
            obj.set_hexpand(true);
            obj.set_vexpand(true);
            let done = |w: glib::WeakRef<super::Canvas>| {
                move |d| {
                    if let Some(c) = w.upgrade() {
                        c.finished(d);
                    }
                }
            };
            let _ = self.pool.set(Pool::new("lienzo", done(obj.downgrade())));
            let _ = self.reader.set(Pool::new("lector", done(obj.downgrade())));
            obj.setup_input();
        }

        fn dispose(&self) {
            if let Some(e) = self.editor.borrow_mut().take() {
                e.widget.unparent();
            }
        }
    }

    impl WidgetImpl for Canvas {
        fn measure(&self, _o: gtk4::Orientation, _for: i32) -> (i32, i32, i32, i32) {
            (0, 400, -1, -1)
        }

        fn size_allocate(&self, _w: i32, _h: i32, _b: i32) {
            self.obj().relayout(None);
            self.obj().place_editor();
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.obj().draw(snapshot);
            if let Some(e) = self.editor.borrow().as_ref() {
                self.obj().snapshot_child(&e.widget, snapshot);
            }
        }
    }

    impl ScrollableImpl for Canvas {}
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Scrollable;
}

pub fn rect(r: Rect) -> graphene::Rect {
    graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
}

pub fn rgba(c: Rgba, a: f64) -> gdk::RGBA {
    gdk::RGBA::new(c.r as f32, c.g as f32, c.b as f32, (c.a * a) as f32)
}

pub fn texture(r: &Raster) -> gdk::MemoryTexture {
    let bytes = glib::Bytes::from_owned(SharedPx(r.px.clone()));
    gdk::MemoryTexture::new(r.width as i32, r.height as i32, gdk::MemoryFormat::B8g8r8a8, &bytes, r.width * 4)
}

/// Los píxeles de un `Raster`, prestados a la textura sin copiarlos.
struct SharedPx(Arc<Vec<u8>>);

impl AsRef<[u8]> for SharedPx {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// ¿Darían las dos páginas la misma imagen, sin contar anotaciones?
fn same_base(a: &Page, b: &Page) -> bool {
    a.rotation == b.rotation
        && a.crop == b.crop
        && match (&a.source, &b.source) {
            (Source::Pdf(p, i), Source::Pdf(q, j)) => Arc::ptr_eq(p, q) && i == j,
            (Source::Image(p), Source::Image(q)) => Arc::ptr_eq(&p.px, &q.px) && p.density == q.density,
            (Source::Blank(w, h), Source::Blank(x, y)) => w == x && h == y,
            (Source::Model(p, v), Source::Model(q, u)) => Arc::ptr_eq(p, q) && v == u,
            _ => false,
        }
}

impl Default for Canvas {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl Canvas {
    pub fn new(docs: &Docs) -> Self {
        let c = Self::default();
        {
            let mut s = c.imp().state.borrow_mut();
            s.docs = Some(docs.clone());
            s.zoom = 1.0;
            s.mode = Some(ZoomMode::Fit);
        }
        c
    }

    pub(super) fn st(&self) -> std::cell::RefMut<'_, State> {
        self.imp().state.borrow_mut()
    }

    pub fn connect_event(&self, f: impl Fn(Event) + 'static) {
        *self.imp().on_event.borrow_mut() = Some(Rc::new(f));
    }

    pub(super) fn emit(&self, e: Event) {
        let f = self.imp().on_event.borrow().clone();
        if let Some(f) = f {
            f(e);
        }
    }

    pub(super) fn docs(&self) -> Docs {
        self.imp().state.borrow().docs.clone().unwrap_or_default()
    }

    /// El documento a la vista.
    pub fn with_doc<R>(&self, f: impl FnOnce(&Document) -> R) -> Option<R> {
        let (docs, id) = (self.docs(), self.imp().state.borrow().doc);
        let docs = docs.borrow();
        docs.iter().find(|d| d.id == id).map(f)
    }

    pub(super) fn with_doc_mut<R>(&self, f: impl FnOnce(&mut Document) -> R) -> Option<R> {
        let (docs, id) = (self.docs(), self.imp().state.borrow().doc);
        let mut docs = docs.borrow_mut();
        docs.iter_mut().find(|d| d.id == id).map(f)
    }

    pub fn page_arc(&self, id: u64) -> Option<Arc<Page>> {
        self.with_doc(|d| d.page(id).cloned()).flatten()
    }

    pub fn current_page(&self) -> Option<Arc<Page>> {
        let i = self.st().cur;
        self.with_doc(|d| d.pages.get(i).cloned()).flatten()
    }

    pub fn is_model(&self) -> bool {
        self.current_page().is_some_and(|p| p.is_model())
    }

    /// Pasa a otro documento (o a otra página del mismo).
    pub fn show(&self, doc: u64, page: usize) {
        let changed = self.st().doc != doc;
        self.commit_editor();
        if changed {
            {
                let mut s = self.st();
                s.doc = doc;
                s.cur = page;
                s.items.clear();
                s.text_sel = None;
                s.rect_sel = None;
                s.mask_sel = None;
                s.annot_sel.clear();
                s.tex.clear();
                s.detail.clear();
                s.nodes.clear();
                s.bases.clear();
                s.info.clear();
                s.values = Arc::default();
                s.mode = Some(ZoomMode::Fit);
            }
            *self.imp().history.borrow_mut() = Default::default();
            self.sync();
            self.go_to(page, 0.0, false);
            self.emit(Event::Selection);
        } else {
            self.go_to(page, 0.0, true);
        }
    }

    /// Tras editar el documento desde fuera: vuelve a colocar y a pedir lo que falte.
    pub fn sync(&self) {
        let Some((pages, values)) = self.with_doc(|d| (d.pages.clone(), d.values.clone())) else {
            let mut s = self.st();
            s.items.clear();
            s.doc = 0;
            drop(s);
            self.queue_draw();
            return;
        };
        {
            let mut s = self.st();
            if *s.values != values {
                s.values = Arc::new(values);
            }
            for p in &pages {
                if !s.bases.get(&p.id).is_some_and(|b| same_base(b, p)) {
                    let base = if p.annots.is_empty() { p.clone() } else { Arc::new(Page { annots: Vec::new(), ..(**p).clone() }) };
                    s.bases.insert(p.id, base);
                    s.detail.remove(&p.id);
                }
            }
            let alive = |id: &u64| pages.iter().any(|p| p.id == *id);
            s.bases.retain(|k, _| alive(k));
            s.tex.retain(|k, _| alive(k));
            s.info.retain(|k, _| alive(k));
            s.annot_sel.retain(|a| pages.iter().any(|p| p.annot(*a).is_some()));
            if s.rect_sel.is_some_and(|(p, _)| !alive(&p)) {
                s.rect_sel = None;
            }
            if s.mask_sel.as_ref().is_some_and(|(p, m, _)| pages.iter().find(|q| q.id == *p).and_then(|q| q.image()).is_none_or(|r| r.width * r.height != m.len())) {
                s.mask_sel = None;
            }
            if pages.iter().map(|p| p.id).ne(s.items.iter().map(|i| i.id)) {
                s.text_sel = None;
            }
            s.cur = s.cur.min(pages.len().saturating_sub(1));
        }
        self.relayout(None);
        self.queue_draw();
        // Aunque nada cambie de sitio, el contenido puede ser otro.
        self.schedule();
    }

    /// Unidades de pantalla por unidad de página con el zoom al 100 %.
    fn factor(s: &State, kind: DocKind, p: &Page) -> f64 {
        let print = 96.0 / 72.0;
        match kind {
            DocKind::Image => if s.image_scale == FullScale::Print { p.points() * print } else { 1.0 },
            DocKind::Model => 1.0,
            _ => p.points() * if s.pdf_scale == FullScale::Print { print } else { 1.0 },
        }
    }

    fn surface_scale(&self) -> f64 {
        self.native().and_then(|n| n.surface()).map_or(1.0, |s| s.scale()).max(1.0)
    }

    /// Lo que tapa por arriba la barra.
    pub(super) fn top(&self) -> f64 {
        self.imp().top.get()
    }

    /// Alto de la vista bajo la barra.
    pub(super) fn clear_height(&self) -> f64 {
        (f64::from(self.height()) - self.top()).max(1.0)
    }

    /// Lo que avanza una pantalla: lo que se ve entero, con un poco repetido.
    pub fn screenful(&self) -> f64 {
        self.clear_height() * 0.9
    }

    /// Cambia el alto de la barra. Lo que estaba justo debajo de ella sigue estándolo.
    pub fn set_top(&self, top: f64) {
        let old = self.imp().top.replace(top);
        if old != top {
            self.relayout_from(old, None);
        }
    }

    /// Coloca las páginas. `focus`: punto de la vista que no debe moverse.
    pub(super) fn relayout(&self, focus: Option<Point>) {
        self.relayout_from(self.top(), focus);
    }

    /// `was`: alto de la barra con el que están colocadas ahora.
    fn relayout_from(&self, was: f64, focus: Option<Point>) {
        let (vw, vh) = (f64::from(self.width()), f64::from(self.height()));
        if vw < 2.0 || vh < 2.0 {
            return;
        }
        let top = self.top();
        // Al principio del documento se sigue en el principio.
        let start = focus.is_none() && self.vadjustment().is_none_or(|a| a.value() < 0.5);
        // Qué hay ahora bajo el punto fijo: página y proporción dentro de ella.
        let (focus, to) = focus.map_or(((vw / 2.0, was), (vw / 2.0, top)), |f| (f, f));
        let held = {
            let o = self.origin();
            let s = self.st();
            let p = (focus.0 - o.0, focus.1 - o.1);
            s.items
                .iter()
                .min_by(|a, b| dist_to(a.r, p).total_cmp(&dist_to(b.r, p)))
                .map(|i| (i.id, (p.0 - i.r.x) / i.r.w, (p.1 - i.r.y) / i.r.h))
        };
        let sf = self.surface_scale();
        let laid = self.with_doc(|d| {
            let mut s = self.st();
            s.cur = s.cur.min(d.pages.len().saturating_sub(1));
            let single = d.pages.len() == 1;
            let shown: Vec<usize> = match s.layout {
                _ if d.pages.is_empty() => Vec::new(),
                PageLayout::Continuous => (0..d.pages.len()).collect(),
                PageLayout::Single => vec![s.cur],
                PageLayout::Two => {
                    let a = s.cur / 2 * 2;
                    (a..(a + 2).min(d.pages.len())).collect()
                }
            };
            if d.kind == DocKind::Model {
                s.items = d.pages.iter().take(1).map(|p| Item { id: p.id, index: 0, r: Rect::new(0.0, top, vw, (vh - top).max(1.0)), s: vw / p.size().0 }).collect();
                s.content = (vw, vh);
                return;
            }
            let dims: Vec<(f64, f64, f64)> = shown
                .iter()
                .map(|&i| {
                    let p = &d.pages[i];
                    let f = Self::factor(&s, d.kind, p);
                    (p.size().0 * f, p.size().1 * f, f)
                })
                .collect();
            let two = s.layout == PageLayout::Two;
            if s.mode == Some(ZoomMode::Fit) {
                let (mw, mh) = dims.iter().fold((1.0f64, 1.0f64), |a, b| (a.0.max(b.0), a.1.max(b.1)));
                let mw = if two { dims.iter().map(|d| d.0).sum::<f64>() + GAP * (dims.len() as f64 - 1.0) } else { mw };
                let (fw, fh) = ((vw - GAP * 2.0) / mw, (vh - top - GAP * 2.0) / mh);
                s.zoom = if d.kind == DocKind::Image && single {
                    fw.min(fh).min(1.0)
                } else if s.layout == PageLayout::Continuous && !single {
                    // De corrido se lee a lo ancho, sin letras gigantes en pantallas anchas.
                    fw.min(1.5).min((fh * 2.2).max(0.1))
                } else {
                    fw.min(fh).min(2.0)
                }
                .clamp(MIN_ZOOM, MAX_ZOOM);
            }
            let snap = |v: f64| (v * sf).round().max(1.0) / sf;
            let z = s.zoom;
            let sized: Vec<(f64, f64, f64)> = dims
                .iter()
                .map(|d| {
                    // El alto sale del ancho ya redondeado: así mide lo mismo que su textura.
                    let w = snap(d.0 * z);
                    (w, snap(w * d.1 / d.0), w / d.0 * d.2)
                })
                .collect();
            let row_w = if two { sized.iter().map(|d| d.0).sum::<f64>() + GAP * (sized.len() as f64 - 1.0) } else { sized.iter().map(|d| d.0).fold(0.0, f64::max) };
            let cw = row_w + GAP * 2.0;
            let (mut x, mut y) = (GAP, top + GAP);
            let tallest = sized.iter().map(|d| d.1).fold(0.0, f64::max);
            let mut items = Vec::with_capacity(sized.len());
            for (&index, (w, h, k)) in shown.iter().zip(&sized) {
                let r = if two { Rect::new(snap(x), snap(top + GAP + (tallest - h) / 2.0), *w, *h) } else { Rect::new(snap((cw - w) / 2.0), snap(y), *w, *h) };
                items.push(Item { id: d.pages[index].id, index, r, s: *k });
                x += w + GAP;
                y += h + GAP;
            }
            s.items = items;
            s.content = (cw, if two { top + tallest + GAP * 2.0 } else { y });
        });
        if laid.is_none() {
            self.st().content = (vw, vh);
        }
        let content = self.st().content;
        let set = |adj: Option<Adjustment>, size: f64, page: f64, want: Option<f64>| {
            if let Some(a) = adj {
                let upper = size.max(page).ceil();
                let v = want.unwrap_or(a.value()).clamp(0.0, (upper - page).max(0.0));
                a.configure(v, 0.0, upper, 40.0, (page - top).max(1.0) * 0.9, page);
            }
        };
        // Lo que estaba bajo el punto fijo sigue debajo.
        let at = held.and_then(|(id, fx, fy)| {
            let s = self.st();
            s.items.iter().find(|i| i.id == id).map(|i| (i.r.x + fx * i.r.w - to.0, i.r.y + fy * i.r.h - to.1))
        });
        set(self.hadjustment(), content.0, vw, at.map(|a| a.0));
        set(self.vadjustment(), content.1, vh, if start { Some(0.0) } else { at.map(|a| a.1) });
        self.place_editor();
        self.schedule();
        self.queue_draw();
    }

    /// De contenido a vista: lo que hay que sumar.
    pub(super) fn origin(&self) -> Point {
        let (vw, vh) = (f64::from(self.width()), f64::from(self.height()));
        let c = self.st().content;
        let v = |a: Option<Adjustment>| a.map_or(0.0, |a| a.value());
        let sf = self.surface_scale();
        let snap = |v: f64| (v * sf).round() / sf;
        let ox = if c.0 <= vw { (vw - c.0) / 2.0 } else { -v(self.hadjustment()) };
        let oy = if c.1 <= vh { (vh - c.1) / 2.0 } else { -v(self.vadjustment()) };
        (snap(ox), snap(oy))
    }

    fn scrolled(&self) {
        self.place_editor();
        self.update_current();
        self.schedule();
        self.queue_draw();
    }

    fn update_current(&self) {
        let o = self.origin();
        let (top, vh) = (self.top(), f64::from(self.height()));
        let new = {
            let mut s = self.st();
            if s.layout != PageLayout::Continuous {
                return;
            }
            // La que más ocupa en la vista.
            let best = s.items.iter().max_by(|a, b| {
                let shown = |i: &Item| (i.r.bottom() + o.1).min(vh) - (i.r.y + o.1).max(top);
                (shown(a) / a.r.h.min(vh - top)).total_cmp(&(shown(b) / b.r.h.min(vh - top)))
            });
            match best.map(|b| b.index) {
                Some(i) if i != s.cur => {
                    s.cur = i;
                    Some(i)
                }
                _ => None,
            }
        };
        if let Some(i) = new {
            self.emit(Event::Page(i));
        }
    }

    pub fn current(&self) -> usize {
        self.st().cur
    }

    /// Lleva la página `index` arriba, bajo la barra, con `y` (en sus unidades) a la vista.
    pub fn go_to(&self, index: usize, y: f64, animate: bool) {
        let n = self.with_doc(|d| d.pages.len()).unwrap_or(0);
        if n == 0 {
            return;
        }
        let index = index.min(n - 1);
        let changed = {
            let mut s = self.st();
            let c = s.cur != index;
            s.cur = index;
            c
        };
        if self.st().layout != PageLayout::Continuous {
            self.relayout(None);
        } else if self.st().items.is_empty() {
            self.relayout(None);
        }
        let to = self.st().items.iter().find(|i| i.index == index).map(|i| i.r.y + y * i.s - GAP - self.top());
        if let (Some(a), Some(v)) = (self.vadjustment(), to) {
            let far = (v - a.value()).abs() > a.page_size() * 4.0;
            self.scroll_to(&a, v, animate && !far);
        }
        if changed {
            self.emit(Event::Page(index));
        }
        self.queue_draw();
    }

    fn scroll_to(&self, a: &Adjustment, v: f64, animate: bool) {
        let v = v.clamp(0.0, (a.upper() - a.page_size()).max(0.0));
        if let Some(old) = self.imp().anim.borrow_mut().take() {
            old.pause();
        }
        if !animate || !self.is_mapped() {
            a.set_value(v);
            return;
        }
        let target = {
            let a = a.clone();
            libadwaita::CallbackAnimationTarget::new(move |v| a.set_value(v))
        };
        let anim = libadwaita::TimedAnimation::new(self, a.value(), v, 220, target);
        anim.set_easing(libadwaita::Easing::EaseOutCubic);
        anim.play();
        *self.imp().anim.borrow_mut() = Some(anim);
    }

    /// Deja a la vista `r` (en unidades de la página), sin mover si ya se ve.
    pub fn reveal(&self, index: usize, r: Rect) {
        let hidden = {
            let s = self.st();
            s.layout != PageLayout::Continuous && !s.items.iter().any(|i| i.index == index)
        };
        if hidden {
            self.go_to(index, 0.0, false);
        }
        let o = self.origin();
        let Some(i) = self.st().items.iter().find(|i| i.index == index).copied() else { return };
        let v = Rect::new(i.r.x + r.x * i.s, i.r.y + r.y * i.s, r.w * i.s, r.h * i.s);
        for (adj, lo, hi, o, from, to) in [
            (self.vadjustment(), v.y, v.bottom(), o.1, self.top(), f64::from(self.height())),
            (self.hadjustment(), v.x, v.right(), o.0, 0.0, f64::from(self.width())),
        ] {
            if lo + o < from + 30.0 || hi + o > to - 30.0 {
                if let Some(a) = adj {
                    self.scroll_to(&a, (lo + hi - from - to) / 2.0, true);
                }
            }
        }
    }

    // ---- Historial de saltos ----

    fn place(&self) -> (usize, f64) {
        let o = self.origin();
        let s = self.st();
        let y = s.items.iter().find(|i| i.index == s.cur).map_or(0.0, |i| (-o.1 + GAP + self.top() - i.r.y) / i.s);
        (s.cur, y)
    }

    /// Salta recordando de dónde venía (enlaces, índice, resultados…).
    pub fn jump(&self, index: usize, y: f64) {
        let here = self.place();
        {
            let mut h = self.imp().history.borrow_mut();
            h.0.push(here);
            h.1.clear();
        }
        self.go_to(index, y, true);
        self.emit(Event::Selection);
    }

    pub fn can_go(&self) -> (bool, bool) {
        let h = self.imp().history.borrow();
        (!h.0.is_empty(), !h.1.is_empty())
    }

    pub fn travel(&self, forward: bool) {
        let here = self.place();
        let to = {
            let mut h = self.imp().history.borrow_mut();
            let h = &mut *h;
            let (from, other) = if forward { (&mut h.1, &mut h.0) } else { (&mut h.0, &mut h.1) };
            let to = from.pop();
            if to.is_some() {
                other.push(here);
            }
            to
        };
        if let Some((i, y)) = to {
            self.go_to(i, y, true);
            self.emit(Event::Selection);
        }
    }

    // ---- Zoom ----

    pub fn zoom(&self) -> f64 {
        self.st().zoom
    }

    pub fn is_fit(&self) -> bool {
        self.st().mode == Some(ZoomMode::Fit)
    }

    pub fn set_zoom(&self, mode: ZoomMode, focus: Option<Point>) {
        if self.is_model() {
            if mode == ZoomMode::Fit {
                self.edit_view(|scene, v| v.frame(scene));
            }
            return;
        }
        {
            let mut s = self.st();
            s.mode = Some(mode);
            if let ZoomMode::Fixed(z) = mode {
                s.zoom = z.clamp(MIN_ZOOM, MAX_ZOOM);
            }
        }
        let c = (f64::from(self.width()) / 2.0, self.top() + self.clear_height() / 2.0);
        self.relayout(Some(focus.unwrap_or(c)));
        self.emit(Event::Zoom);
    }

    pub fn zoom_by(&self, k: f64, focus: Option<Point>) {
        if self.is_model() {
            self.edit_view(|_, v| v.zoom(k as f32));
            return;
        }
        let z = self.zoom() * k;
        // Al pasar cerca del 100 %, se queda en él.
        let z = if (z - 1.0).abs() < 0.02 && (self.zoom() - 1.0).abs() > 0.02 { 1.0 } else { z };
        self.set_zoom(ZoomMode::Fixed(z), focus);
    }

    /// Escala para que `r` llene la vista.
    pub fn zoom_to_rect(&self, page: u64, r: Rect) {
        let Some(i) = self.st().items.iter().find(|i| i.id == page).copied() else { return };
        let (vw, vh) = (f64::from(self.width()), self.clear_height());
        let k = ((vw - 40.0) / (r.w * i.s)).min((vh - 40.0) / (r.h * i.s));
        self.set_zoom(ZoomMode::Fixed(self.zoom() * k), None);
        let Some(i) = self.st().items.iter().find(|i| i.id == page).copied() else { return };
        let c = r.center();
        if let Some(a) = self.hadjustment() {
            a.set_value(i.r.x + c.0 * i.s - vw / 2.0);
        }
        if let Some(a) = self.vadjustment() {
            a.set_value(i.r.y + c.1 * i.s - vh / 2.0 - self.top());
        }
    }

    pub fn set_layout(&self, l: PageLayout) {
        self.st().layout = l;
        self.relayout(None);
        let c = self.current();
        self.go_to(c, 0.0, false);
    }

    // ---- 3D ----

    /// Cambia el punto de vista. No cuenta como edición.
    pub fn edit_view(&self, f: impl FnOnce(&preview_core::model::Scene, &mut preview_core::model::View)) {
        let Some(id) = self.current_page().map(|p| p.id) else { return };
        self.with_doc_mut(|d| {
            if let Some(Source::Model(s, v)) = d.page_mut(id).map(|p| &mut p.source) {
                f(s, v);
            }
        });
        self.model_moved();
    }

    /// Enseña enseguida un borrador y, al parar, la imagen buena.
    pub(super) fn model_moved(&self) {
        self.st().moving_model = true;
        self.sync();
        if let Some(t) = self.imp().settle.borrow_mut().take() {
            t.remove();
        }
        let w = self.downgrade();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(140), move || {
            if let Some(c) = w.upgrade() {
                c.imp().settle.borrow_mut().take();
                c.st().moving_model = false;
                c.schedule();
            }
        });
        *self.imp().settle.borrow_mut() = Some(id);
    }

    // ---- Encargos ----

    pub(super) fn schedule(&self) {
        if self.imp().scheduled.replace(true) {
            return;
        }
        let w = self.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(c) = w.upgrade() {
                c.imp().scheduled.set(false);
                c.request();
            }
        });
    }

    /// Pide lo que se ve y no está, y luego lo de al lado.
    fn request(&self) {
        let o = self.origin();
        let sf = self.surface_scale();
        let view = Rect::new(-o.0, -o.1, f64::from(self.width()), f64::from(self.height()));
        let mut s = self.st();
        let s = &mut *s;
        let near = view.inflate(view.h * 1.5);
        let mut jobs = Vec::new();
        let mut late = Vec::new();
        let mut read = Vec::new();
        let mut keep = Vec::new();
        for it in &s.items {
            if it.r.intersect(&near).is_none() {
                continue;
            }
            keep.push(it.id);
            let seen = it.r.intersect(&view);
            let Some(base) = s.bases.get(&it.id) else { continue };
            let job = |what: What, proof: bool| Job { page: base.clone(), values: s.values.clone(), what, proof: s.proof.clone().filter(|_| proof) };
            let (pw, ph) = base.size();
            let out = if seen.is_some() { &mut jobs } else { &mut late };
            match &base.source {
                Source::Model(..) => {
                    let (w, h) = ((it.r.w * sf).round() as usize, (it.r.h * sf).round() as usize);
                    let t = s.tex.get(&it.id);
                    let fresh = t.is_some_and(|t| same_base(&t.base, base) && same_proof(&t.proof, &s.proof));
                    let sized = t.is_some_and(|t| t.raster.width == w && t.raster.height == h);
                    if s.moving_model && !fresh {
                        // El borrador, a la mitad en pantallas densas.
                        let k = if w * h > 1_600_000 { 2 } else { 1 };
                        out.push(job(What::Model { w: w / k, h: h / k, quality: Quality::Draft }, true));
                    } else if !s.moving_model && !(fresh && sized && t.is_some_and(|t| t.full)) {
                        out.push(job(What::Model { w, h, quality: Quality::Full }, true));
                    }
                    continue;
                }
                // Las imágenes ya están: van a la GPU tal cual, salvo que se simule un perfil.
                Source::Image(r) if s.proof.is_none() => {
                    if !s.tex.get(&it.id).is_some_and(|t| same_base(&t.base, base) && t.proof.is_none()) {
                        let t = Tex {
                            base: base.clone(),
                            values: s.values.clone(),
                            proof: None,
                            texture: texture(r),
                            raster: r.clone(),
                            surface: OnceCell::new(),
                            scale: r.density,
                            area: Rect::new(0.0, 0.0, pw, ph),
                            full: true,
                        };
                        s.tex.insert(it.id, t);
                        // Ya se había dibujado sin ella.
                        self.queue_draw();
                    }
                }
                _ => {
                    let want = it.r.w * sf / pw;
                    let whole = Rect::new(0.0, 0.0, pw, ph);
                    let scale = want.min((MAX_TEXTURE / (pw * ph)).sqrt());
                    let good = |t: &Tex, scale: f64| {
                        same_base(&t.base, base) && Arc::ptr_eq(&t.values, &s.values) && same_proof(&t.proof, &s.proof) && (t.scale / scale - 1.0).abs() < 0.001
                    };
                    if !s.tex.get(&it.id).is_some_and(|t| good(t, scale)) {
                        out.push(job(What::Page { scale, area: whole, annots: false }, true));
                    }
                    if let (Some(v), true) = (seen, want > scale * 1.01) {
                        let v = Rect::new((v.x - it.r.x) / it.s, (v.y - it.r.y) / it.s, v.w / it.s, v.h / it.s);
                        let has = s.detail.get(&it.id).is_some_and(|t| good(t, want) && t.area.inflate(0.01).intersect(&v).is_some_and(|i| i.w >= v.w - 0.05 && i.h >= v.h - 0.05));
                        if !has {
                            // Un poco más de lo que se ve, en píxeles enteros.
                            let big = v.inflate(v.w.max(v.h) * 0.25).intersect(&whole).unwrap_or(v);
                            let a = Rect::between(
                                ((big.x * want).floor() / want, (big.y * want).floor() / want),
                                ((big.right() * want).ceil() / want, (big.bottom() * want).ceil() / want),
                            );
                            out.push(job(What::Page { scale: want, area: a, annots: false }, true));
                        }
                    }
                }
            }
            if !s.info.get(&it.id).is_some_and(|(b, _)| Arc::ptr_eq(b, base)) && !matches!(base.source, Source::Blank(..)) {
                let slow = base.image().is_some();
                if !slow || (seen.is_some() && preview_core::ocr::available()) {
                    read.push((slow, job(What::Info, false)));
                }
            }
        }
        s.tex.retain(|k, _| keep.contains(k));
        s.detail.retain(|k, _| keep.contains(k));
        s.nodes.retain(|k, _| keep.contains(k));
        jobs.append(&mut late);
        read.sort_by_key(|r| r.0);
        if let Some(p) = self.imp().pool.get() {
            p.want(jobs);
        }
        if let Some(p) = self.imp().reader.get() {
            p.want(read.into_iter().map(|r| r.1).collect());
        }
    }

    fn finished(&self, d: Done) {
        let id = d.job.page.id;
        {
            let mut s = self.st();
            let Some(base) = s.bases.get(&id).cloned() else { return };
            if !same_base(&base, &d.job.page) && !base.is_model() {
                return;
            }
            match d.output {
                Output::Info(i) => {
                    s.info.insert(id, (base, i));
                    drop(s);
                    self.emit(Event::Info(id));
                    return;
                }
                Output::Image(img) => {
                    let (scale, area, full, part) = match d.job.what {
                        What::Page { scale, area, .. } => {
                            let (w, h) = base.size();
                            (scale, area, true, area.w < w - 0.01 || area.h < h - 0.01)
                        }
                        What::Model { quality, w, .. } => {
                            let (pw, ph) = base.size();
                            (w as f64 / pw, Rect::new(0.0, 0.0, pw, ph), quality == Quality::Full, false)
                        }
                        What::Info => return,
                    };
                    let t = Tex { base: d.job.page, values: d.job.values, proof: d.job.proof, texture: texture(&img), raster: img, surface: OnceCell::new(), scale, area, full };
                    if part {
                        s.detail.insert(id, t);
                    } else {
                        s.tex.insert(id, t);
                    }
                }
            }
        }
        self.queue_draw();
        self.schedule();
    }

    pub fn info(&self, page: u64) -> Option<Arc<Info>> {
        self.st().info.get(&page).map(|i| i.1.clone())
    }

    // ---- Dibujo ----

    fn draw(&self, snap: &gtk4::Snapshot) {
        let (vw, vh) = (f64::from(self.width()), f64::from(self.height()));
        let view = Rect::new(0.0, 0.0, vw, vh);
        let o = self.origin();
        if let Some((r, g, b)) = self.st().background {
            snap.append_color(&gdk::RGBA::new(r as f32, g as f32, b as f32, 1.0), &rect(view));
        }
        self.draw_pages(snap, o, view);
        self.draw_selection(snap, o);
        let (on, at) = {
            let s = self.st();
            (s.loupe, s.pointer)
        };
        if let (true, Some(p)) = (on, at) {
            // La lupa: lo mismo, más grande, dentro de un círculo que sigue al puntero.
            let (rad, k) = (110.0, 2.5);
            let r = Rect::new(p.0 - rad, p.1 - rad, rad * 2.0, rad * 2.0);
            let round = gsk::RoundedRect::from_rect(rect(r), rad as f32);
            snap.append_outset_shadow(&round, &gdk::RGBA::new(0.0, 0.0, 0.0, 0.35), 0.0, 3.0, 0.0, 14.0);
            snap.push_rounded_clip(&round);
            snap.append_color(&gdk::RGBA::new(0.92, 0.92, 0.93, 1.0), &rect(r));
            snap.save();
            snap.translate(&graphene::Point::new((p.0 * (1.0 - k)) as f32, (p.1 * (1.0 - k)) as f32));
            snap.scale(k as f32, k as f32);
            self.draw_pages(snap, o, Rect::new(p.0 - rad / k, p.1 - rad / k, rad * 2.0 / k, rad * 2.0 / k));
            snap.restore();
            snap.pop();
            snap.append_border(&round, &[2.0; 4], &[gdk::RGBA::new(1.0, 1.0, 1.0, 0.9); 4]);
        }
    }

    fn draw_pages(&self, snap: &gtk4::Snapshot, o: Point, view: Rect) {
        let editing = self.imp().editor.borrow().as_ref().and_then(|e| e.annot());
        let docs = self.docs();
        let docs = docs.borrow();
        let mut s = self.st();
        let s = &mut *s;
        let Some(doc) = docs.iter().find(|d| d.id == s.doc) else { return };
        let dark = libadwaita::StyleManager::default().is_dark();
        for it in &s.items {
            let r = it.r.translated(o.0, o.1);
            if r.intersect(&view).is_none() {
                continue;
            }
            let Some(page) = doc.pages.get(it.index) else { continue };
            let gr = rect(r);
            let tex = s.tex.get(&it.id);
            let transparent = matches!(&page.source, Source::Image(i) if i.has_alpha);
            if !page.is_model() && !transparent {
                let round = gsk::RoundedRect::from_rect(gr, 0.0);
                snap.append_outset_shadow(&round, &gdk::RGBA::new(0.0, 0.0, 0.0, if dark { 0.5 } else { 0.22 }), 0.0, 1.0, 0.0, 5.0);
                snap.append_outset_shadow(&round, &gdk::RGBA::new(0.0, 0.0, 0.0, if dark { 0.5 } else { 0.10 }), 0.0, 0.0, 0.5, 0.0);
                if page.image().is_none() || tex.is_none() {
                    snap.append_color(&gdk::RGBA::WHITE, &gr);
                }
            } else if transparent && s.checker {
                checkerboard(snap, r, dark);
            }
            let marks = page.annots.iter().any(|a| a.kind == Kind::Highlight);
            if marks {
                snap.push_blend(gsk::BlendMode::Multiply);
            }
            if let Some(t) = tex {
                // De cerca, los píxeles se ven como píxeles.
                let near = page.image().is_some() && it.s / t.scale >= 3.0;
                let filter = if near { gsk::ScalingFilter::Nearest } else if it.r.w * 2.0 < t.raster.width as f64 { gsk::ScalingFilter::Trilinear } else { gsk::ScalingFilter::Linear };
                snap.append_scaled_texture(&t.texture, filter, &gr);
            }
            if let Some(t) = s.detail.get(&it.id).filter(|t| same_base(&t.base, page) && t.scale > tex.map_or(0.0, |t| t.scale)) {
                let a = t.area;
                snap.append_texture(&t.texture, &rect(Rect::new(r.x + a.x * it.s, r.y + a.y * it.s, a.w * it.s, a.h * it.s)));
            }
            let paint = |cr: &cairo::Context, highlights: bool| {
                cr.translate(r.x, r.y);
                cr.scale(it.s, it.s);
                let size = page.size();
                let back = |cr: &cairo::Context| {
                    let Some(t) = tex else { return };
                    let surf = t.surface.get_or_init(|| t.raster.to_surface().ok());
                    if let Some(img) = surf {
                        cr.scale(1.0 / t.scale, 1.0 / t.scale);
                        let _ = cr.set_source_surface(img, 0.0, 0.0);
                        let _ = cr.paint();
                    }
                };
                for a in page.annots.iter().filter(|a| (a.kind == Kind::Highlight) == highlights) {
                    if Some(a.id) == editing {
                        let mut a = a.clone();
                        a.text.clear();
                        a.draw(cr, size, Some(&back));
                    } else {
                        a.draw(cr, size, Some(&back));
                    }
                }
            };
            if marks {
                snap.pop();
                let cr = snap.append_cairo(&gr);
                paint(&cr, true);
                drop(cr);
                snap.pop();
            }
            if page.annots.iter().any(|a| a.kind != Kind::Highlight) {
                let cr = snap.append_cairo(&gr);
                paint(&cr, false);
            }
            let to_view = |q: &Rect| rect(Rect::new(r.x + q.x * it.s, r.y + q.y * it.s, q.w * it.s, q.h * it.s));
            let accent = malus_de_ui::tokens::accent();
            // Campos por rellenar.
            if let Some((_, info)) = s.info.get(&it.id).filter(|_| s.forms) {
                for f in info.fields.iter().filter(|f| !f.read_only) {
                    snap.append_color(&rgba(accent, 0.13), &to_view(&f.area));
                }
            }
            if let Some(hits) = s.hits.get(&it.id) {
                for (n, h) in hits.iter().enumerate() {
                    let on = s.hit == Some((it.id, n));
                    let c = if on { gdk::RGBA::new(1.0, 0.62, 0.0, 0.55) } else { gdk::RGBA::new(1.0, 0.85, 0.0, 0.33) };
                    h.iter().for_each(|q| snap.append_color(&c, &to_view(&q.inflate(1.0))));
                }
            }
            if let Some(range) = s.text_sel.as_ref().and_then(|t| sel_range(t, it.index, s.info.get(&it.id).map_or(0, |i| i.1.text.chars.len()))) {
                if let Some((_, info)) = s.info.get(&it.id) {
                    for q in info.text.range_rects(range) {
                        snap.append_color(&rgba(accent, 0.30), &to_view(&q));
                    }
                }
            }
            if let Some((_, _, t)) = s.mask_sel.as_ref().filter(|m| m.0 == it.id) {
                snap.append_scaled_texture(t, gsk::ScalingFilter::Linear, &gr);
            }
            if let Some((_, kind, pts)) = s.stroke.as_ref().filter(|t| t.0 == it.id) {
                if let Some(a) = Annot::from_strokes(*kind, &[pts.clone()], &s.style) {
                    let cr = snap.append_cairo(&gr);
                    cr.translate(r.x, r.y);
                    cr.scale(it.s, it.s);
                    a.draw(&cr, page.size(), None);
                }
            }
        }
    }

    fn draw_selection(&self, snap: &gtk4::Snapshot, o: Point) {
        let docs = self.docs();
        let docs = docs.borrow();
        let s = self.st();
        let Some(doc) = docs.iter().find(|d| d.id == s.doc) else { return };
        let accent = malus_de_ui::tokens::accent();
        for it in &s.items {
            let Some(page) = doc.pages.get(it.index) else { continue };
            let r = it.r.translated(o.0, o.1);
            let at = |p: Point| (r.x + p.0 * it.s, r.y + p.1 * it.s);
            if let Some((_, q)) = s.rect_sel.filter(|x| x.0 == it.id) {
                let (a, b) = (at((q.x, q.y)), at((q.right(), q.bottom())));
                let v = Rect::between(a, b);
                let cr = snap.append_cairo(&rect(r.union(&v).inflate(8.0)));
                // Lo de fuera, apagado; el borde, a rayas.
                cr.set_fill_rule(cairo::FillRule::EvenOdd);
                cr.rectangle(r.x, r.y, r.w, r.h);
                cr.rectangle(v.x, v.y, v.w, v.h);
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.22);
                let _ = cr.fill();
                cr.rectangle(v.x + 0.5, v.y + 0.5, v.w - 1.0, v.h - 1.0);
                cr.set_line_width(1.0);
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
                let _ = cr.stroke_preserve();
                cr.set_dash(&[4.0, 4.0], 0.0);
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.8);
                let _ = cr.stroke();
                cr.set_dash(&[], 0.0);
                for h in rect_handles(v) {
                    knob(&cr, h, accent);
                }
            }
            for a in page.annots.iter().filter(|a| s.annot_sel.contains(&a.id)) {
                let b = if a.is_line() || !a.is_resizable() { a.bounds() } else { a.rect };
                let v = Rect::between(at((b.x, b.y)), at((b.right(), b.bottom())));
                let hs: Vec<Point> = handles(a).into_iter().map(at).collect();
                let area = hs.iter().fold(v, |r, p| r.union(&Rect::new(p.0, p.1, 0.0, 0.0))).inflate(10.0);
                let cr = snap.append_cairo(&rect(area));
                if !a.is_line() {
                    let pad = if a.is_resizable() { 0.0 } else { 2.0 };
                    let v = v.inflate(pad);
                    cr.rectangle(v.x, v.y, v.w, v.h);
                    cr.set_line_width(1.0);
                    cr.set_source_rgba(accent.r, accent.g, accent.b, 0.75);
                    let _ = cr.stroke();
                }
                for h in hs {
                    knob(&cr, h, accent);
                }
            }
        }
    }

    // ---- Selección ----

    pub fn has_text_selection(&self) -> bool {
        self.st().text_sel.as_ref().is_some_and(|t| t.a != t.b)
    }

    /// Texto elegido, página a página.
    pub fn text_selection(&self) -> Vec<(u64, Range<usize>, Arc<Info>)> {
        let s = self.st();
        let Some(t) = &s.text_sel else { return Vec::new() };
        s.items
            .iter()
            .filter_map(|it| {
                let (_, i) = s.info.get(&it.id)?;
                Some((it.id, sel_range(t, it.index, i.text.chars.len())?, i.clone()))
            })
            .collect()
    }

    pub fn selected_text(&self) -> String {
        self.text_selection().iter().map(|(_, r, i)| i.text.slice(r.clone())).collect::<Vec<_>>().join("\n")
    }

    pub fn selected_annots(&self) -> Vec<u64> {
        self.st().annot_sel.clone()
    }

    pub fn select_annots(&self, ids: Vec<u64>) {
        {
            let mut s = self.st();
            s.annot_sel = ids;
            s.text_sel = None;
        }
        self.queue_draw();
        self.emit(Event::Selection);
    }

    pub fn clear_selection(&self) {
        {
            let mut s = self.st();
            s.annot_sel.clear();
            s.text_sel = None;
            s.rect_sel = None;
            s.mask_sel = None;
        }
        self.queue_draw();
        self.emit(Event::Selection);
    }

    pub fn rect_selection(&self) -> Option<(u64, Rect)> {
        self.st().rect_sel
    }

    pub fn mask_selection(&self) -> Option<(u64, Rc<Vec<bool>>)> {
        self.st().mask_sel.as_ref().map(|m| (m.0, m.1.clone()))
    }

    pub fn set_rect_selection(&self, r: Option<(u64, Rect)>) {
        self.st().rect_sel = r;
        self.queue_draw();
        self.emit(Event::Selection);
    }

    pub fn set_mask(&self, page: u64, mask: Vec<bool>) {
        let Some(img) = self.page_arc(page).and_then(|p| p.image().map(|r| (r.width, r.height))) else { return };
        if !mask.iter().any(|m| *m) {
            self.st().mask_sel = None;
        } else {
            let a = malus_de_ui::tokens::accent();
            let c = [(a.b * 255.0) as u8, (a.g * 255.0) as u8, (a.r * 255.0) as u8, 110];
            let px: Vec<u8> = mask.iter().flat_map(|m| if *m { c } else { [0; 4] }).collect();
            let t = texture(&Raster::new(img.0, img.1, px));
            self.st().mask_sel = Some((page, Rc::new(mask), t));
        }
        self.queue_draw();
        self.emit(Event::Selection);
    }

    pub fn select_all(&self) {
        let last = self.with_doc(|d| (d.pages.len(), d.kind == DocKind::Image, d.pages.first().map(|p| (p.id, p.size()))));
        let Some((n, image, Some((id, size)))) = last else { return };
        if self.tool() == Tool::Rect || (image && n == 1 && self.info(id).is_none_or(|i| i.text.is_empty())) {
            let (id, size) = self.current_page().map_or((id, size), |p| (p.id, p.size()));
            self.set_rect_selection(Some((id, Rect::new(0.0, 0.0, size.0, size.1))));
            return;
        }
        self.st().text_sel = Some(TextSel { a: (0, 0), b: (n - 1, usize::MAX) });
        self.queue_draw();
        self.emit(Event::Selection);
    }

    /// Lo contrario de lo elegido con el rectángulo o la selección automática (imágenes).
    pub fn invert_selection(&self) {
        let Some(p) = self.current_page() else { return };
        let Some(img) = p.image() else { return };
        let mask: Vec<bool> = match (self.mask_selection(), self.rect_selection()) {
            (Some((id, m)), _) if id == p.id => m.iter().map(|v| !v).collect(),
            (_, Some((id, r))) if id == p.id => rect_mask(img, r).into_iter().map(|v| !v).collect(),
            _ => vec![true; img.width * img.height],
        };
        self.st().rect_sel = None;
        self.set_mask(p.id, mask);
    }

    pub fn set_tool(&self, t: Tool) {
        self.commit_editor();
        {
            let mut s = self.st();
            s.tool = t;
            if t != Tool::Rect {
                s.rect_sel = None;
            }
            if t != Tool::Auto {
                s.mask_sel = None;
            }
        }
        self.queue_draw();
        self.emit(Event::Tool);
        self.emit(Event::Selection);
    }

    pub fn tool(&self) -> Tool {
        self.st().tool
    }

    // ---- Edición ----

    /// Cambia el documento con vuelta atrás y avisa.
    pub fn edit(&self, name: &str, f: impl FnOnce(&mut Document)) {
        self.with_doc_mut(|d| d.edit(name, f));
        self.edited();
    }

    pub(super) fn edited(&self) {
        self.sync();
        self.emit(Event::Edited);
    }

    /// Cambia las anotaciones elegidas.
    pub fn edit_selected(&self, name: &str, f: impl Fn(&mut Annot)) {
        let ids = self.selected_annots();
        if ids.is_empty() {
            return;
        }
        self.edit(name, |d| {
            for p in &mut d.pages {
                if p.annots.iter().any(|a| ids.contains(&a.id)) {
                    for a in Arc::make_mut(p).annots.iter_mut().filter(|a| ids.contains(&a.id)) {
                        f(a);
                        a.modified = preview_core::annot::now();
                    }
                }
            }
        });
    }

    /// Mete una anotación nueva en el centro de lo que se ve y la deja elegida.
    pub fn insert(&self, name: &str, make: impl FnOnce(Point, f64) -> Annot) -> Option<u64> {
        self.commit_editor();
        let page = self.current_page()?;
        let c = {
            let o = self.origin();
            let s = self.st();
            let it = s.items.iter().find(|i| i.id == page.id)?;
            let view = Rect::new(-o.0, self.top() - o.1, f64::from(self.width()), self.clear_height());
            let seen = it.r.intersect(&view).unwrap_or(it.r).center();
            ((seen.0 - it.r.x) / it.s, (seen.1 - it.r.y) / it.s)
        };
        let mut a = make(c, page.unit());
        a.author = self.st().author.clone();
        let id = a.id;
        self.with_doc_mut(|d| {
            d.edit(name, |d| {
                if let Some(p) = d.page_mut(page.id) {
                    p.annots.push(a);
                }
            })
        });
        {
            let mut s = self.st();
            s.annot_sel = vec![id];
            s.text_sel = None;
        }
        self.edited();
        self.emit(Event::Selection);
        self.grab_focus();
        Some(id)
    }

    /// Resalta, subraya o tacha lo elegido. Devuelve si había algo.
    pub fn mark_selection(&self, name: &str, kind: Kind, color: preview_core::annot::Color) -> bool {
        let sel = self.text_selection();
        if sel.is_empty() {
            return false;
        }
        let author = self.st().author.clone();
        self.edit(name, |d| {
            for (id, r, info) in &sel {
                let quads = info.text.range_rects(r.clone());
                if let (false, Some(p)) = (quads.is_empty(), d.page_mut(*id)) {
                    // Lo mismo otra vez en el mismo sitio sustituye a lo que había.
                    p.annots.retain(|a| a.kind != kind || !a.quads.iter().all(|q| quads.iter().any(|n| n.inflate(1.0).intersect(q).is_some_and(|i| i.w >= q.w - 1.0))));
                    let mut a = Annot::markup(kind, quads, color);
                    a.author = author.clone();
                    p.annots.push(a);
                }
            }
        });
        self.st().text_sel = None;
        self.queue_draw();
        self.emit(Event::Selection);
        true
    }

    /// Oculta lo elegido con texto.
    pub(super) fn redact_selection(&self) {
        let sel = self.text_selection();
        let name = malus_de_common::i18n::t("preview.undo_redact");
        if sel.is_empty() {
            return;
        }
        self.edit(name, |d| {
            for (id, r, info) in &sel {
                if let Some(p) = d.page_mut(*id) {
                    for q in info.text.range_rects(r.clone()) {
                        p.annots.push(Annot::new(Kind::Redact, q.inflate(0.8), &Style::default()));
                    }
                }
            }
        });
        self.st().text_sel = None;
        self.queue_draw();
        self.emit(Event::Selection);
    }

    pub fn delete_selected(&self) {
        let ids = self.selected_annots();
        if ids.is_empty() {
            return;
        }
        self.edit(malus_de_common::i18n::t("preview.undo_delete_annot"), |d| {
            for p in &mut d.pages {
                if p.annots.iter().any(|a| ids.contains(&a.id)) {
                    Arc::make_mut(p).annots.retain(|a| !ids.contains(&a.id));
                }
            }
        });
        self.st().annot_sel.clear();
        self.emit(Event::Selection);
    }

    /// Página y punto (en sus unidades) que hay en un punto de la vista. Fuera de toda página,
    /// la más cercana.
    pub(super) fn locate(&self, x: f64, y: f64) -> Option<(Item, Point, bool)> {
        let o = self.origin();
        let s = self.st();
        let p = (x - o.0, y - o.1);
        let it = s.items.iter().min_by(|a, b| dist_to(a.r, p).total_cmp(&dist_to(b.r, p))).copied()?;
        Some((it, ((p.0 - it.r.x) / it.s, (p.1 - it.r.y) / it.s), it.r.contains(p)))
    }

    /// De página a vista.
    pub fn to_view(&self, page: u64, r: Rect) -> Option<Rect> {
        let o = self.origin();
        let s = self.st();
        let it = s.items.iter().find(|i| i.id == page)?;
        Some(Rect::new(it.r.x + o.0 + r.x * it.s, it.r.y + o.1 + r.y * it.s, r.w * it.s, r.h * it.s))
    }
}

fn same_proof(a: &Option<Arc<Vec<u8>>>, b: &Option<Arc<Vec<u8>>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

fn dist_to(r: Rect, p: Point) -> f64 {
    let dx = (r.x - p.0).max(p.0 - r.right()).max(0.0);
    let dy = (r.y - p.1).max(p.1 - r.bottom()).max(0.0);
    dx * dx + dy * dy
}

/// Parte de la selección que cae en la página `index`, que tiene `len` caracteres.
fn sel_range(t: &TextSel, index: usize, len: usize) -> Option<Range<usize>> {
    let (a, b) = if t.a <= t.b { (t.a, t.b) } else { (t.b, t.a) };
    if index < a.0 || index > b.0 {
        return None;
    }
    let from = if index == a.0 { a.1.min(len) } else { 0 };
    let to = if index == b.0 { b.1.min(len) } else { len };
    (from < to).then_some(from..to)
}

pub fn rect_mask(img: &Raster, r: Rect) -> Vec<bool> {
    let d = img.density;
    let inside = Rect::new((r.x * d).round(), (r.y * d).round(), (r.w * d).round(), (r.h * d).round());
    let mut m = vec![false; img.width * img.height];
    for y in (inside.y.max(0.0) as usize)..(inside.bottom().max(0.0) as usize).min(img.height) {
        let (a, b) = (inside.x.max(0.0) as usize, (inside.right().max(0.0) as usize).min(img.width));
        if a < b {
            m[y * img.width + a..y * img.width + b].fill(true);
        }
    }
    m
}

pub(super) fn rect_handles(r: Rect) -> [Point; 8] {
    let c = r.center();
    [(r.x, r.y), (c.0, r.y), (r.right(), r.y), (r.right(), c.1), (r.right(), r.bottom()), (c.0, r.bottom()), (r.x, r.bottom()), (r.x, c.1)]
}

/// Asas de una anotación, en espacio de página. Los rectángulos llevan ocho y, detrás, la punta
/// del globo o el radio de la estrella; las líneas, sus extremos y el punto de la curva.
pub(super) fn handles(a: &Annot) -> Vec<Point> {
    if a.is_line() {
        let (p, q) = (a.points[0], a.points[1]);
        return vec![p, q, a.points.get(2).copied().unwrap_or(((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0))];
    }
    if !a.is_resizable() {
        return Vec::new();
    }
    let mut v = rect_handles(a.rect).to_vec();
    match a.kind {
        Kind::Bubble => v.extend(a.points.first()),
        Kind::Star => {
            let c = a.rect.center();
            let t = std::f64::consts::PI / f64::from(a.sides.max(3)) - std::f64::consts::FRAC_PI_2;
            v.push((c.0 + t.cos() * a.rect.w / 2.0 * a.amount, c.1 + t.sin() * a.rect.h / 2.0 * a.amount));
        }
        _ => {}
    }
    v
}

fn knob(cr: &cairo::Context, p: Point, c: Rgba) {
    cr.new_path();
    cr.arc(p.0, p.1, HANDLE, 0.0, std::f64::consts::TAU);
    cr.set_source_rgb(1.0, 1.0, 1.0);
    let _ = cr.fill_preserve();
    cr.set_line_width(1.5);
    cr.set_source_rgba(c.r, c.g, c.b, 1.0);
    let _ = cr.stroke();
}

fn checkerboard(snap: &gtk4::Snapshot, r: Rect, dark: bool) {
    let (a, b) = if dark { (0.25, 0.32) } else { (1.0, 0.88) };
    let grey = |v: f32| gdk::RGBA::new(v, v, v, 1.0);
    snap.push_repeat(&rect(r), Some(&graphene::Rect::new(r.x as f32, r.y as f32, 20.0, 20.0)));
    for (x, y, v) in [(0.0, 0.0, a), (10.0, 0.0, b), (0.0, 10.0, b), (10.0, 10.0, a)] {
        snap.append_color(&grey(v), &graphene::Rect::new(r.x as f32 + x, r.y as f32 + y, 10.0, 10.0));
    }
    snap.pop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_spans_pages_in_any_direction() {
        let t = TextSel { a: (2, 5), b: (0, 3) };
        assert_eq!(sel_range(&t, 0, 10), Some(3..10));
        assert_eq!(sel_range(&t, 1, 10), Some(0..10));
        assert_eq!(sel_range(&t, 2, 10), Some(0..5));
        assert_eq!(sel_range(&t, 3, 10), None);
    }

    #[test]
    fn rect_mask_covers_only_the_inside() {
        let img = Raster::filled(6, 4, [0, 0, 0, 255]);
        let m = rect_mask(&img, Rect::new(1.0, 1.0, 2.0, 9.0));
        assert_eq!(m.iter().filter(|v| **v).count(), 6);
        assert!(m[7] && !m[6] && !m[9]);
    }
}

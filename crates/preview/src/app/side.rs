//! Lo que enseña la barra lateral además de las miniaturas: índice, notas, marcadores y
//! resultados de búsqueda. También la búsqueda misma, página a página en otro hilo.

use super::markup::kind_name;
use super::thumbs::Thumbs;
use super::widgets;
use super::window::Win;
use gtk4::prelude::*;
use gtk4::{gio, Box as GtkBox, Label, ListBox, Orientation, ScrolledWindow, Stack};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::frosted_header::FrostedHeaderOverlay;
use preview_core::annot::Kind;
use preview_core::document::{resolve_target, Renderer};
use preview_core::geom::Rect;
use preview_core::poppler::{LinkTarget, OutlineItem};
use preview_core::text::PageText;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Filas de resultados que se pintan; el recuento sigue siendo el de verdad.
const MAX_ROWS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pane {
    #[default]
    Thumbnails,
    Outline,
    Notes,
    Bookmarks,
    Results,
}

impl Pane {
    pub fn id(self) -> &'static str {
        match self {
            Self::Thumbnails => "thumbnails",
            Self::Outline => "outline",
            Self::Notes => "notes",
            Self::Bookmarks => "bookmarks",
            Self::Results => "results",
        }
    }
}

type Texts = HashMap<u64, (usize, Arc<PageText>)>;

pub struct Side {
    pub stack: Stack,
    /// Las listas, cada una con su zona de desplazamiento.
    scrolls: Vec<(gtk4::Widget, ScrolledWindow)>,
    /// Alto de la cabecera, que flota encima.
    top: Rc<Cell<i32>>,
    pub pane: Cell<Pane>,
    outline: ScrolledWindow,
    outlined: Cell<u64>,
    notes: ListBox,
    bookmarks: ListBox,
    results: ListBox,
    count: Label,
    /// Textos ya leídos, con la dirección de la página de la que salieron.
    texts: RefCell<Texts>,
    /// Las páginas tal como estaban al buscar.
    searched: RefCell<Vec<(u64, usize)>>,
    pub query: RefCell<String>,
    pub whole_words: Cell<bool>,
    found: RefCell<Vec<Hit>>,
    turn: Cell<u64>,
}

#[derive(Clone)]
struct Hit {
    page: u64,
    /// Cuál de los de su página.
    n: usize,
    rect: Rect,
    context: (String, String, String),
}

fn listbox(empty: &str) -> ListBox {
    let l = ListBox::builder().selection_mode(gtk4::SelectionMode::Single).css_classes(["pv-list"]).build();
    malus_de_ui::list::style(&l);
    l.set_placeholder(Some(&Label::builder().label(empty).wrap(true).justify(gtk4::Justification::Center).css_classes(["pv-empty"]).build()));
    l
}

fn scrolled(w: &impl IsA<gtk4::Widget>) -> ScrolledWindow {
    ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).vexpand(true).child(w).build()
}

/// Dos líneas: título y detalle.
fn two_lines(a: &str, b: &str) -> GtkBox {
    let col = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["pv-row"]).build();
    let l = widgets::label(a, "pv-row-title");
    l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    col.append(&l);
    if !b.is_empty() {
        let d = Label::builder().label(b).xalign(0.0).wrap(true).wrap_mode(gtk4::pango::WrapMode::WordChar).lines(3).ellipsize(gtk4::pango::EllipsizeMode::End).css_classes(["pv-row-detail"]).build();
        col.append(&d);
    }
    col
}

fn clear(l: &ListBox) {
    // `remove_all` conserva el aviso de vacío.
    l.remove_all();
}

/// Con el teclado, la fila elegida puede quedar bajo la cabecera: baja la lista lo que falte.
fn keep_clear(list: &impl IsA<gtk4::Widget>, scroll: &ScrolledWindow, top: &Rc<Cell<i32>>) {
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let (list_ref, scroll, top) = (list.upcast_ref::<gtk4::Widget>().downgrade(), scroll.downgrade(), top.clone());
    keys.connect_key_pressed(move |_, _, _, _| {
        let (list, scroll, top) = (list_ref.clone(), scroll.clone(), top.get());
        // Después de que la lista atienda la tecla.
        glib::idle_add_local_once(move || {
            let (Some(list), Some(scroll)) = (list.upgrade(), scroll.upgrade()) else { return };
            let Some(row) = list.focus_child().and_then(|r| r.compute_bounds(&scroll)) else { return };
            let hidden = f64::from(top) - f64::from(row.y());
            if hidden > 0.0 {
                let a = scroll.vadjustment();
                a.set_value(a.value() - hidden);
            }
        });
        glib::Propagation::Proceed
    });
    list.add_controller(keys);
}

impl Side {
    pub fn new(thumbs: &impl IsA<gtk4::Widget>) -> Self {
        let stack = Stack::builder().vexpand(true).transition_type(gtk4::StackTransitionType::Crossfade).transition_duration(120).build();
        let outline = scrolled(&GtkBox::new(Orientation::Vertical, 0));
        let notes = listbox(t("preview.no_notes"));
        let bookmarks = listbox(t("preview.no_bookmarks"));
        let results = listbox(t("preview.no_results"));
        let count = widgets::label("", "pv-count");
        let found = GtkBox::new(Orientation::Vertical, 0);
        found.append(&count);
        found.append(&results);
        let found_scroll = scrolled(&found);
        let notes_scroll = scrolled(&notes);
        let bookmarks_scroll = scrolled(&bookmarks);
        stack.add_named(thumbs, Some("thumbnails"));
        stack.add_named(&outline, Some("outline"));
        stack.add_named(&notes_scroll, Some("notes"));
        stack.add_named(&bookmarks_scroll, Some("bookmarks"));
        stack.add_named(&found_scroll, Some("results"));
        let top: Rc<Cell<i32>> = Rc::default();
        for (list, scroll) in [(&notes, &notes_scroll), (&bookmarks, &bookmarks_scroll), (&results, &found_scroll)] {
            keep_clear(list, scroll, &top);
        }
        let scrolls = vec![(notes.clone().upcast(), notes_scroll), (bookmarks.clone().upcast(), bookmarks_scroll), (found.upcast(), found_scroll)];
        Self {
            stack,
            scrolls,
            top,
            pane: Cell::default(),
            outline,
            outlined: Cell::new(0),
            notes,
            bookmarks,
            results,
            count,
            texts: RefCell::default(),
            searched: RefCell::default(),
            query: RefCell::default(),
            whole_words: Cell::new(false),
            found: RefCell::default(),
            turn: Cell::new(0),
        }
    }

    /// Las listas pasan por debajo de la cabecera de `bar`, que se esmerila al desplazarse la que se ve.
    pub fn float_under(&self, bar: &FrostedHeaderOverlay, thumbs: &Thumbs, height: i32) {
        let set_top = {
            let (thumbs, top) = (thumbs.downgrade(), self.top.clone());
            let lists: Vec<_> = self.scrolls.iter().map(|(l, s)| (l.downgrade(), s.downgrade())).collect();
            let outline = self.outline.downgrade();
            move |h: i32| {
                top.set(h);
                if let Some(t) = thumbs.upgrade() {
                    t.set_top(h);
                }
                for (l, s) in &lists {
                    if let (Some(l), Some(s)) = (l.upgrade(), s.upgrade()) {
                        l.set_margin_top(h);
                        s.vscrollbar().set_margin_top(h);
                    }
                }
                if let Some(o) = outline.upgrade() {
                    o.vscrollbar().set_margin_top(h);
                }
            }
        };
        set_top(height);
        bar.connect_header_height_changed(set_top);
        let sync = {
            let (bar, stack) = (bar.downgrade(), self.stack.downgrade());
            move || {
                let (Some(bar), Some(stack)) = (bar.upgrade(), stack.upgrade()) else { return };
                if let Some(s) = stack.visible_child().and_downcast::<ScrolledWindow>() {
                    bar.sync_to(&s);
                }
            }
        };
        let mut page = self.stack.first_child();
        while let Some(p) = page {
            if let Some(s) = p.downcast_ref::<ScrolledWindow>() {
                let sync = sync.clone();
                s.vadjustment().connect_value_changed(move |_| sync());
            }
            page = p.next_sibling();
        }
        self.stack.connect_visible_child_notify(move |_| sync());
    }

    pub fn connect(&self, win: &Rc<Win>) {
        let w = Rc::downgrade(win);
        self.notes.connect_row_activated(move |_, r| {
            let Some(w) = w.upgrade() else { return };
            let id: u64 = r.widget_name().parse().unwrap_or(0);
            let at = w.canvas.with_doc(|d| d.pages.iter().enumerate().find_map(|(i, p)| Some((i, p.annot(id)?.bounds())))).flatten();
            if let Some((i, b)) = at {
                w.canvas.reveal(i, b);
                w.canvas.select_annots(vec![id]);
            }
        });
        let w = Rc::downgrade(win);
        self.bookmarks.connect_row_activated(move |_, r| {
            if let (Some(w), Ok(i)) = (w.upgrade(), r.widget_name().parse::<usize>()) {
                w.canvas.jump(i, 0.0);
            }
        });
        let w = Rc::downgrade(win);
        self.results.connect_row_activated(move |_, r| {
            if let (Some(w), i) = (w.upgrade(), r.index()) {
                w.go_to_hit(i.max(0) as usize);
            }
        });
    }

    pub fn show(&self, win: &Rc<Win>, pane: Pane) {
        self.pane.set(pane);
        self.stack.set_visible_child_name(pane.id());
        self.sync(win);
    }

    /// Rehace lo que se está viendo.
    pub fn sync(&self, win: &Rc<Win>) {
        match self.pane.get() {
            Pane::Outline => self.fill_outline(win),
            Pane::Notes => self.fill_notes(win),
            Pane::Bookmarks => self.fill_bookmarks(win),
            _ => {}
        }
    }

    fn fill_outline(&self, win: &Rc<Win>) {
        let doc = win.canvas.st().doc;
        if self.outlined.replace(doc) == doc {
            return;
        }
        let items = win.canvas.with_doc(|d| d.outline.clone()).unwrap_or_default();
        if items.is_empty() {
            self.outline.set_child(Some(&Label::builder().label(t("preview.no_outline")).wrap(true).margin_top(self.top.get()).justify(gtk4::Justification::Center).css_classes(["pv-empty"]).build()));
            return;
        }
        let model = |items: &[OutlineItem]| {
            let s = gio::ListStore::new::<glib::BoxedAnyObject>();
            items.iter().for_each(|i| s.append(&glib::BoxedAnyObject::new(i.clone())));
            s
        };
        // Pocos apartados: con el primer nivel abierto.
        let open = items.len() <= 12;
        let tree = gtk4::TreeListModel::new(model(&items), false, false, move |o| {
            let i = o.downcast_ref::<glib::BoxedAnyObject>()?.borrow::<OutlineItem>().children.clone();
            (!i.is_empty()).then(|| model(&i).upcast())
        });
        if open {
            let mut i = 0;
            while let Some(r) = tree.item(i).and_downcast::<gtk4::TreeListRow>() {
                if r.depth() == 0 {
                    r.set_expanded(true);
                }
                i += 1;
            }
        }
        let factory = gtk4::SignalListItemFactory::new();
        factory.connect_setup(|_, li| {
            let Some(li) = li.downcast_ref::<gtk4::ListItem>() else { return };
            let e = gtk4::TreeExpander::new();
            e.set_child(Some(&Label::builder().xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build()));
            li.set_child(Some(&e));
        });
        factory.connect_bind(|_, li| {
            let Some(li) = li.downcast_ref::<gtk4::ListItem>() else { return };
            let (Some(row), Some(e)) = (li.item().and_downcast::<gtk4::TreeListRow>(), li.child().and_downcast::<gtk4::TreeExpander>()) else { return };
            e.set_list_row(Some(&row));
            let title = row.item().and_downcast::<glib::BoxedAnyObject>().map(|o| o.borrow::<OutlineItem>().title.clone()).unwrap_or_default();
            if let Some(l) = e.child().and_downcast::<Label>() {
                l.set_text(&title);
                l.set_tooltip_text(Some(&title));
            }
        });
        // El hueco de la cabecera, como encabezado: el margen de una lista así no se desplaza con ella.
        let space = gtk4::SignalListItemFactory::new();
        let top = self.top.clone();
        space.connect_setup(move |_, h| {
            if let Some(h) = h.downcast_ref::<gtk4::ListHeader>() {
                h.set_child(Some(&GtkBox::builder().height_request(top.get()).build()));
            }
        });
        let sel = gtk4::SingleSelection::builder().model(&tree).autoselect(false).can_unselect(true).build();
        let list = gtk4::ListView::builder().model(&sel).factory(&factory).single_click_activate(true).css_classes(["pv-outline"]).build();
        list.set_header_factory(Some(&space));
        keep_clear(&list, &self.outline, &self.top);
        let w = Rc::downgrade(win);
        list.connect_activate(move |l, i| {
            let (Some(w), Some(row)) = (w.upgrade(), l.model().and_then(|m| m.item(i)).and_downcast::<gtk4::TreeListRow>()) else { return };
            let target = row.item().and_downcast::<glib::BoxedAnyObject>().and_then(|o| o.borrow::<OutlineItem>().target.clone());
            match target {
                Some(LinkTarget::Uri(u)) => w.open_uri(&u),
                Some(target) => {
                    let to = w.canvas.with_doc(|d| d.primary.as_ref().and_then(|s| resolve_target(d, s.id, &target))).flatten();
                    if let Some((i, y)) = to {
                        w.canvas.jump(i, y);
                    }
                }
                None => {}
            }
        });
        self.outline.set_child(Some(&list));
        // La lista se ancla a la primera fila y dejaría el hueco fuera de la vista.
        let (o, frames) = (self.outline.downgrade(), Cell::new(0));
        list.add_tick_callback(move |_, _| {
            // Una vez colocada.
            if frames.replace(frames.get() + 1) == 0 {
                return glib::ControlFlow::Continue;
            }
            if let Some(o) = o.upgrade() {
                o.vadjustment().set_value(0.0);
            }
            glib::ControlFlow::Break
        });
    }

    fn fill_notes(&self, win: &Rc<Win>) {
        clear(&self.notes);
        let rows = win
            .canvas
            .with_doc(|d| {
                let mut v = Vec::new();
                for (i, p) in d.pages.iter().enumerate() {
                    for a in &p.annots {
                        v.push((a.id, i, a.kind, a.text.clone(), a.author.clone(), a.quads.clone(), p.id));
                    }
                }
                v
            })
            .unwrap_or_default();
        for (id, page, kind, text, author, quads, pid) in rows.into_iter().take(MAX_ROWS) {
            // De un resaltado se enseña lo resaltado.
            let marked = matches!(kind, Kind::Highlight | Kind::Underline | Kind::Strike)
                .then(|| win.canvas.info(pid))
                .flatten()
                .map(|i| quads.iter().filter_map(|q| text_under(&i.text, *q)).collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            let body = [marked.as_str(), text.trim()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
            let mut head = format!("{} · {}", kind_name(kind), tf("preview.page_n", &[("n", &(page + 1).to_string())]));
            if !author.is_empty() {
                head.push_str(&format!(" · {author}"));
            }
            let row = malus_de_ui::list::append(&self.notes, &two_lines(&head, &body));
            row.set_widget_name(&id.to_string());
        }
    }

    fn fill_bookmarks(&self, win: &Rc<Win>) {
        clear(&self.bookmarks);
        for (page, name) in win.bookmarks() {
            let row = GtkBox::builder().spacing(4).build();
            let text = two_lines(&name, &tf("preview.page_n", &[("n", &(page + 1).to_string())]));
            text.set_hexpand(true);
            row.append(&text);
            let del = gtk4::Button::builder().icon_name("window-close-symbolic").has_frame(false).valign(gtk4::Align::Center).tooltip_text(t("preview.delete_bookmark")).css_classes(["pv-mini"]).build();
            let w = Rc::downgrade(win);
            del.connect_clicked(move |_| {
                if let Some(w) = w.upgrade() {
                    w.set_bookmarks(|b| b.retain(|x| x.0 != page));
                }
            });
            row.append(&del);
            malus_de_ui::list::append(&self.bookmarks, &row).set_widget_name(&page.to_string());
        }
    }
}

/// Texto que queda debajo de un rectángulo.
fn text_under(text: &PageText, q: Rect) -> Option<String> {
    let inside = |i: &usize| text.rects.get(*i).is_some_and(|r| r.w > 0.0 && q.inflate(1.0).contains(r.center()));
    let first = (0..text.chars.len()).find(inside)?;
    let last = (0..text.chars.len()).rev().find(inside)?;
    Some(text.slice(first..last + 1).trim().to_string())
}

/// Huella de la página para saber si el texto guardado sigue valiendo.
fn stamp(p: &Arc<preview_core::document::Page>) -> usize {
    use preview_core::document::Source;
    let s = match &p.source {
        Source::Pdf(s, i) => (Arc::as_ptr(s) as usize) ^ (i << 1),
        Source::Image(r) => Arc::as_ptr(&r.px) as usize,
        _ => 1,
    };
    s ^ (usize::from(p.rotation) << 60) ^ p.crop.map_or(0, |c| (c.x.to_bits() ^ c.y.to_bits().rotate_left(7) ^ c.w.to_bits().rotate_left(13)) as usize)
}

fn stamps(pages: &[Arc<preview_core::document::Page>]) -> Vec<(u64, usize)> {
    pages.iter().map(|p| (p.id, stamp(p))).collect()
}

impl Win {
    /// Busca `query` en el documento: lo leído ya, al momento; lo demás, según se lee.
    pub fn search(self: &Rc<Self>, query: &str) {
        self.search_with(query, false);
    }

    /// Vuelve a buscar si las páginas cambiaron (girar, recortar, borrar…), sin mover la vista.
    pub fn refresh_search(self: &Rc<Self>) {
        let query = self.side.query.borrow().clone();
        if !query.is_empty() && self.canvas.with_doc(|d| stamps(&d.pages)).is_some_and(|n| n != *self.side.searched.borrow()) {
            self.search_with(&query, true);
        }
    }

    fn search_with(self: &Rc<Self>, query: &str, again: bool) {
        let s = &self.side;
        let query = query.trim().to_string();
        let turn = s.turn.get() + 1;
        s.turn.set(turn);
        *s.query.borrow_mut() = query.clone();
        s.found.borrow_mut().clear();
        {
            let mut st = self.canvas.st();
            st.hits.clear();
            st.hit = None;
        }
        self.canvas.queue_draw();
        if query.is_empty() {
            clear(&s.results);
            if s.pane.get() == Pane::Results {
                s.show(self, Pane::Thumbnails);
            }
            self.app.refresh_menu();
            return;
        }
        if !again {
            s.show(self, Pane::Results);
        }
        clear(&s.results);
        s.count.set_text(t("preview.searching"));
        let Some((pages, values)) = self.canvas.with_doc(|d| (d.pages.clone(), d.values.clone())) else { return };
        s.searched.replace(stamps(&pages));
        let (tx, rx) = async_channel::bounded::<(usize, Option<PageText>)>(64);
        let known: Vec<Option<Arc<PageText>>> = {
            let texts = s.texts.borrow();
            pages.iter().map(|p| texts.get(&p.id).filter(|t| t.0 == stamp(p)).map(|t| t.1.clone())).collect()
        };
        let todo: Vec<Option<Arc<preview_core::document::Page>>> = pages.iter().zip(&known).map(|(p, k)| k.is_none().then(|| p.clone())).collect();
        std::thread::spawn(move || {
            let mut r = Renderer::new();
            r.set_values(values);
            for (i, p) in todo.into_iter().enumerate() {
                let text = p.map(|p| match p.image() {
                    Some(img) => preview_core::ocr::recognize(img).unwrap_or_default(),
                    None => r.text(&p),
                });
                // Si ya se busca otra cosa, nadie escucha.
                if tx.send_blocking((i, text)).is_err() {
                    return;
                }
            }
        });
        let win = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok((i, text)) = rx.recv().await {
                let Some(w) = win.upgrade() else { return };
                if w.side.turn.get() != turn {
                    return;
                }
                let text = match (text, &known[i]) {
                    (Some(t), _) => {
                        let t = Arc::new(t);
                        w.side.texts.borrow_mut().insert(pages[i].id, (stamp(&pages[i]), t.clone()));
                        t
                    }
                    (None, Some(t)) => t.clone(),
                    _ => continue,
                };
                w.add_hits(i, pages[i].id, &text, &query, again);
            }
            if let Some(w) = win.upgrade().filter(|w| w.side.turn.get() == turn) {
                w.search_done();
            }
        });
    }

    fn add_hits(self: &Rc<Self>, index: usize, page: u64, text: &PageText, query: &str, again: bool) {
        let ranges = text.find(query, self.side.whole_words.get());
        if ranges.is_empty() {
            return;
        }
        let first = self.side.found.borrow().is_empty();
        let mut boxes = Vec::new();
        for r in ranges {
            let rects = text.range_rects(r.clone());
            let Some(rect) = rects.iter().skip(1).fold(rects.first().copied(), |a, b| a.map(|a| a.union(b))) else { continue };
            let hit = Hit { page, n: boxes.len(), rect, context: text.context(&r, 38) };
            boxes.push(rects);
            let n = self.side.found.borrow().len();
            if n < MAX_ROWS {
                let row = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["pv-row"]).build();
                row.append(&widgets::label(&tf("preview.page_n", &[("n", &(index + 1).to_string())]), "pv-row-title"));
                let e = |s: &str| glib::markup_escape_text(&s.split_whitespace().collect::<Vec<_>>().join(" ")).to_string();
                let gap = |s: &str, end: bool| if (end && s.ends_with(char::is_whitespace)) || (!end && s.starts_with(char::is_whitespace)) { " " } else { "" };
                let (a, m, z) = &hit.context;
                let l = Label::builder().use_markup(true).label(format!("{}{}<b>{}</b>{}{}", e(a), gap(a, true), e(m), gap(z, false), e(z))).xalign(0.0).wrap(true).wrap_mode(gtk4::pango::WrapMode::WordChar).lines(3).ellipsize(gtk4::pango::EllipsizeMode::End).css_classes(["pv-row-detail"]).build();
                row.append(&l);
                malus_de_ui::list::append(&self.side.results, &row);
            }
            self.side.found.borrow_mut().push(hit);
        }
        self.canvas.st().hits.insert(page, boxes);
        self.canvas.queue_draw();
        let n = self.side.found.borrow().len();
        self.side.count.set_text(&self.count_text(n));
        if first && !again {
            // Al primero que haya desde la página de ahora, sin robar el foco al buscador.
            self.go_to_hit(0);
        }
    }

    fn count_text(&self, n: usize) -> String {
        match n {
            0 => t("preview.no_results").into(),
            1 => t("preview.one_result").into(),
            n => tf("preview.n_results", &[("n", &n.to_string())]),
        }
    }

    fn search_done(self: &Rc<Self>) {
        let n = self.side.found.borrow().len();
        // Sin resultados ya lo dice el hueco de la lista.
        self.side.count.set_text(&if n == 0 { String::new() } else { self.count_text(n) });
        self.app.refresh_menu();
    }

    pub fn has_hits(&self) -> bool {
        !self.side.found.borrow().is_empty()
    }

    pub fn go_to_hit(self: &Rc<Self>, i: usize) {
        let Some(h) = self.side.found.borrow().get(i).cloned() else { return };
        self.canvas.st().hit = Some((h.page, h.n));
        if let Some(index) = self.canvas.with_doc(|d| d.index_of(h.page)).flatten() {
            self.canvas.reveal(index, h.rect);
        }
        self.canvas.queue_draw();
        if let Some(r) = self.side.results.row_at_index(i as i32) {
            self.side.results.select_row(Some(&r));
        }
    }

    pub fn step_hit(self: &Rc<Self>, forward: bool) {
        let n = self.side.found.borrow().len();
        if n == 0 {
            return;
        }
        let now = self.canvas.st().hit;
        let at = now.and_then(|(p, k)| self.side.found.borrow().iter().position(|h| h.page == p && h.n == k));
        let to = match at {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None => 0,
        };
        self.go_to_hit(to);
    }

    /// Lo que se recuerda del documento a la vista.
    pub fn bookmarks(&self) -> Vec<(usize, String)> {
        let path = self.canvas.with_doc(|d| d.path.clone()).flatten();
        path.and_then(|p| self.app.settings.borrow().documents.get(&p).map(|r| r.bookmarks.clone())).unwrap_or_default()
    }

    pub fn set_bookmarks(self: &Rc<Self>, f: impl FnOnce(&mut Vec<(usize, String)>)) {
        let Some(p) = self.canvas.with_doc(|d| d.path.clone()).flatten() else { return };
        self.app.set(|s| {
            let mut r = s.documents.get(&p).cloned().unwrap_or_default();
            f(&mut r.bookmarks);
            r.bookmarks.sort_by_key(|b| b.0);
            s.remember(&p, r);
        });
        self.side.sync(self);
        self.tools.update(self);
        self.app.refresh_menu();
    }

    pub fn toggle_bookmark(self: &Rc<Self>) {
        let page = self.canvas.current();
        // El nombre, el del apartado del índice en el que cae o el número de página.
        let name = self
            .canvas
            .with_doc(|d| {
                let mut best: Option<(usize, String)> = None;
                let mut todo: Vec<&OutlineItem> = d.outline.iter().collect();
                while let Some(o) = todo.pop() {
                    todo.extend(&o.children);
                    let at = o.target.as_ref().zip(d.primary.as_ref()).and_then(|(t, s)| resolve_target(d, s.id, t));
                    if let Some((i, _)) = at.filter(|a| a.0 <= page) {
                        if best.as_ref().is_none_or(|b| i > b.0) {
                            best = Some((i, o.title.clone()));
                        }
                    }
                }
                best.map(|b| b.1)
            })
            .flatten()
            .unwrap_or_else(|| tf("preview.page_n", &[("n", &(page + 1).to_string())]));
        let added = !self.bookmarks().iter().any(|b| b.0 == page);
        self.set_bookmarks(|b| if added { b.push((page, name)) } else { b.retain(|x| x.0 != page) });
        self.toast.show(t(if added { "preview.bookmark_added" } else { "preview.bookmark_removed" }));
    }
}

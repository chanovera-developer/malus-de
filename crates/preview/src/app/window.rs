//! La ventana: barra lateral de cristal con los documentos, cabecera con sus herramientas,
//! barras de marcado y aviso, el lienzo y el inspector.

use super::canvas::{Canvas, Docs, Event};
use super::inspector::Inspector;
use super::markup::{Bar, Mode};
use super::side::{Pane, Side};
use super::thumbs::{ThumbEvent, Thumbs};
use super::toolbar::Toolbar;
use malus_de_ui::frosted_header::{FrostedHeaderKind, FrostedHeaderOverlay};
use super::{widgets, AppRc};
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Label, Orientation, PackType, Revealer, RevealerTransitionType, Stack, WindowControls, WindowHandle};
use malus_de_common::i18n::{t, tf};
use preview_core::annot::Kind;
use preview_core::document::{DocKind, Document, Values};
use preview_core::settings::Remembered;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const SIDEBAR_WIDTH: i32 = malus_de_common::config::GLASS_SIDEBAR_WIDTH;
const INSET: i32 = 8;
/// Alto de la barra de herramientas y de la cabecera lateral, antes de medirlas.
const HEADER_HEIGHT: i32 = 53;

pub struct Win {
    pub app: AppRc,
    pub window: ApplicationWindow,
    pub docs: Docs,
    pub canvas: Canvas,
    pub thumbs: Thumbs,
    pub sheet: Thumbs,
    pub side: Side,
    pub bar: Bar,
    pub tools: Toolbar,
    pub inspector: Inspector,
    pub scrim: malus_de_ui::modal::Scrim,
    pub toast: malus_de_ui::toast::Toast,
    sidebar: Revealer,
    collapsed: GtkBox,
    body: Stack,
    title: Label,
    subtitle: Label,
    header: WindowHandle,
    pub info_bar: Revealer,
    /// Documentos en los que ya se cerró el aviso de autorrelleno.
    pub info_closed: RefCell<Vec<u64>>,
    pub speech: RefCell<Option<std::process::Child>>,
    pub proof: Cell<Option<usize>>,
    pub closing: Cell<bool>,
}

fn controls() -> WindowControls {
    WindowControls::builder().side(PackType::Start).valign(Align::Center).build()
}

fn weak(win: &Rc<Win>, f: impl Fn(&Rc<Win>) + 'static) -> impl Fn() + 'static {
    let w = Rc::downgrade(win);
    move || {
        if let Some(w) = w.upgrade() {
            f(&w);
        }
    }
}

impl Win {
    pub fn new(app: &AppRc) -> Rc<Self> {
        let window = ApplicationWindow::builder()
            .application(&app.gtk)
            .title(t("preview.app_name"))
            .default_width(1100)
            .default_height(760)
            .width_request(620)
            .height_request(400)
            .css_classes(["malus-sidebar-window", "malus-preview-window"])
            .build();
        window.set_titlebar(Some(&GtkBox::builder().visible(false).build()));
        let docs: Docs = Rc::default();
        let canvas = Canvas::new(&docs);
        let (thumbs, thumb_scroll) = Thumbs::new(&docs, false);
        let (sheet, sheet_scroll) = Thumbs::new(&docs, true);
        let side = Side::new(&thumb_scroll);
        let bar = Bar::new();
        let tools = Toolbar::new();
        let inspector = Inspector::new();

        // ---- Barra lateral ----
        let col = GtkBox::builder().orientation(Orientation::Vertical).hexpand(false).vexpand(true).css_classes(["macos-sidebar", "malus-sw-sidebar", "pv-sidebar"]).build();
        col.set_overflow(gtk4::Overflow::Hidden);
        col.set_layout_manager(Some(malus_de_ui::fixed_width::FixedWidthLayout::new(SIDEBAR_WIDTH)));
        let head = GtkBox::builder().spacing(8).margin_start(INSET).margin_end(INSET).css_classes(["pv-side-header"]).build();
        let (pill, side_menu) = sidebar_buttons();
        head.append(&controls());
        head.append(&GtkBox::builder().hexpand(true).build());
        head.append(&pill);
        let head = WindowHandle::builder().child(&head).build();
        let side_frosted = FrostedHeaderOverlay::new(&side.stack, &head, 24.0, 4.0, FrostedHeaderKind::GlassSidebar);
        side.float_under(&side_frosted, &thumbs, HEADER_HEIGHT);
        col.append(&side_frosted);
        let foot = GtkBox::builder().margin_start(INSET).margin_end(INSET).margin_bottom(INSET).margin_top(4).build();
        let add = widgets::tool("add", t("preview.menu_insert_file"), None);
        foot.append(&widgets::capsule(&[add.upcast_ref()]));
        col.append(&foot);
        let sidebar = Revealer::builder().hexpand(false).transition_type(RevealerTransitionType::SlideRight).transition_duration(220).child(&col).build();
        // Al terminar de cerrarse, fuera del todo: el Revealer seguía pidiendo ancho.
        sidebar.connect_child_revealed_notify(|r| {
            if !r.is_child_revealed() && !r.reveals_child() {
                r.set_visible(false);
            }
        });

        // ---- Cabecera ----
        let collapsed = GtkBox::builder().spacing(10).build();
        let (pill, collapsed_menu) = sidebar_buttons();
        collapsed.append(&controls());
        collapsed.append(&pill);
        let titles = GtkBox::builder().orientation(Orientation::Vertical).valign(Align::Center).margin_start(8).build();
        let title = Label::builder().xalign(0.0).width_chars(12).ellipsize(gtk4::pango::EllipsizeMode::Middle).css_classes(["pv-title"]).build();
        let subtitle = Label::builder().xalign(0.0).width_chars(12).ellipsize(gtk4::pango::EllipsizeMode::End).css_classes(["pv-subtitle"]).build();
        titles.append(&title);
        titles.append(&subtitle);
        let bar_row = GtkBox::builder().spacing(12).css_classes(["pv-header"]).build();
        bar_row.append(&collapsed);
        bar_row.append(&titles);
        bar_row.append(&tools.root);
        let header = WindowHandle::builder().child(&bar_row).build();

        // ---- Aviso de autorrelleno ----
        let info = GtkBox::builder().spacing(8).css_classes(["pv-info-bar"]).build();
        info.append(&gtk4::Image::from_icon_name("menu-autofill-symbolic"));
        let l = widgets::label(t("preview.autofill_hint"), "pv-info-text");
        l.set_hexpand(true);
        l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        info.append(&l);
        let fill = Button::builder().label(t("preview.autofill_form")).action_name("app.autofill").has_frame(false).build();
        malus_de_ui::button::style(&fill, malus_de_ui::button::Look::Soft, 10, 3);
        info.append(&fill);
        let info_close = Button::builder().icon_name("window-close-symbolic").has_frame(false).valign(Align::Center).tooltip_text(t("common.close")).css_classes(["pv-mini"]).build();
        info.append(&info_close);
        let info_bar = Revealer::builder().transition_type(RevealerTransitionType::SlideDown).transition_duration(160).child(&info).build();

        // ---- Contenido ----
        let body = Stack::builder().hexpand(true).vexpand(true).transition_type(gtk4::StackTransitionType::Crossfade).transition_duration(120).build();
        let canvas_scroll = gtk4::ScrolledWindow::builder().child(&canvas).css_classes(["pv-canvas-scroll"]).build();
        body.add_named(&canvas_scroll, Some("canvas"));
        body.add_named(&sheet_scroll, Some("sheet"));
        let middle = GtkBox::builder().css_classes(["pv-content"]).build();
        middle.append(&body);
        middle.append(&inspector.root);
        // Las barras flotan juntas sobre el contenido, que pasa por debajo.
        let bars = GtkBox::new(Orientation::Vertical, 0);
        bars.append(&header);
        bars.append(&bar.root);
        bars.append(&info_bar);
        let content = FrostedHeaderOverlay::new(&middle, &bars, 24.0, 6.0, FrostedHeaderKind::Content);
        content.add_css_class("pv-frosted");
        content.set_uniform(true);
        content.set_hairlines(true);
        let set_top = {
            let (canvas, sheet, side) = (canvas.downgrade(), sheet.downgrade(), inspector.root.downgrade());
            let scroll = canvas_scroll.downgrade();
            move |h: i32| {
                if let (Some(c), Some(sheet), Some(side), Some(scroll)) = (canvas.upgrade(), sheet.upgrade(), side.upgrade(), scroll.upgrade()) {
                    c.set_top(f64::from(h));
                    sheet.set_top(h);
                    side.set_margin_top(h);
                    scroll.vscrollbar().set_margin_top(h);
                }
            }
        };
        set_top(HEADER_HEIGHT);
        content.connect_header_height_changed(set_top);
        let row = GtkBox::new(Orientation::Horizontal, 0);
        row.append(&sidebar);
        row.append(&content);
        let toast = malus_de_ui::toast::Toast::new();
        let scrim = malus_de_ui::modal::Scrim::new();
        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&row));
        overlay.add_overlay(toast.widget());
        overlay.add_overlay(scrim.widget());
        window.set_child(Some(&overlay));

        let win = Rc::new(Self {
            app: app.clone(),
            window,
            docs,
            canvas,
            thumbs,
            sheet,
            side,
            bar,
            tools,
            inspector,
            scrim,
            toast,
            sidebar,
            collapsed,
            body,
            title,
            subtitle,
            header,
            info_bar,
            info_closed: RefCell::default(),
            speech: RefCell::default(),
            proof: Cell::new(None),
            closing: Cell::new(false),
        });
        win.connect(&[side_menu, collapsed_menu], &add, &info_close);
        win.apply_settings();
        let hidden = app.settings.borrow().sidebar_hidden;
        win.sidebar.set_reveal_child(!hidden);
        win.sidebar.set_visible(!hidden);
        win.collapsed.set_visible(hidden);
        win.header.set_visible(true);
        let bare = app.settings.borrow().toolbar_hidden;
        win.tools.root.set_visible(!bare);
        win.tools.rebuild(&win);
        app.windows.borrow_mut().push(win.clone());
        app.set_active(&win);
        win
    }

    fn connect(self: &Rc<Self>, menus: &[Button], add: &Button, info_close: &Button) {
        let w = Rc::downgrade(self);
        self.canvas.connect_event(move |e| {
            if let Some(w) = w.upgrade() {
                w.on_canvas(e);
            }
        });
        for th in [&self.thumbs, &self.sheet] {
            let w = Rc::downgrade(self);
            let me = th.downgrade();
            th.connect_event(move |e| {
                if let (Some(w), Some(t)) = (w.upgrade(), me.upgrade()) {
                    w.on_thumbs(&t, e);
                }
            });
        }
        for m in menus {
            let w = Rc::downgrade(self);
            m.connect_clicked(move |b| {
                if let Some(w) = w.upgrade() {
                    w.sidebar_menu(b);
                }
            });
        }
        let f = weak(self, |w| w.insert_files());
        add.connect_clicked(move |_| f());
        let f = weak(self, |w| {
            let doc = w.canvas.st().doc;
            w.info_closed.borrow_mut().push(doc);
            w.info_bar.set_reveal_child(false);
        });
        info_close.connect_clicked(move |_| f());
        self.side.connect(self);
        self.inspector.connect(self);

        let s = &self.tools.search;
        let w = Rc::downgrade(self);
        s.connect_search_changed(move |s| {
            if let Some(w) = w.upgrade() {
                w.search(&s.text());
            }
        });
        let f = weak(self, |w| w.step_hit(true));
        s.connect_activate(move |_| f());
        let f = weak(self, |w| w.step_hit(true));
        s.connect_next_match(move |_| f());
        let f = weak(self, |w| w.step_hit(false));
        s.connect_previous_match(move |_| f());
        let f = weak(self, |w| {
            w.tools.search.set_text("");
            w.canvas.grab_focus();
        });
        s.connect_stop_search(move |_| f());
        let w = Rc::downgrade(self);
        self.tools.search_menu.connect_clicked(move |s| {
            let Some(w) = w.upgrade() else { return };
            let m = widgets::Menu::new();
            for (key, whole) in [("search_contains", false), ("search_whole", true)] {
                let w2 = w.clone();
                m.item(t(&format!("preview.{key}")), "", w.side.whole_words.get() == whole, move || {
                    w2.side.whole_words.set(whole);
                    let q = w2.tools.search.text();
                    w2.search(&q);
                });
            }
            m.popup(s, None);
        });

        let w = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |win| {
            if let Some(w) = w.upgrade().filter(|_| win.is_active()) {
                w.app.set_active(&w);
                w.check_changed_on_disk();
            }
        });
        let w = Rc::downgrade(self);
        self.window.connect_fullscreened_notify(move |_| {
            if let Some(w) = w.upgrade() {
                w.app.refresh_menu();
            }
        });
        let w = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            let Some(w) = w.upgrade() else { return glib::Propagation::Proceed };
            if !w.closing.get() {
                w.close(|_| {});
            }
            // Sin nada que guardar ya se puede cerrar, y hay que hacerlo en este mismo aviso: GTK no
            // atiende otra petición de cierre mientras lo reparte.
            if !w.closing.get() {
                return glib::Propagation::Stop;
            }
            w.remember_place();
            w.stop_speaking();
            w.app.forget(&w);
            glib::Propagation::Proceed
        });
        // Soltar archivos en la barra lateral aunque no haya miniaturas debajo.
        let drop = gtk4::DropTarget::new(gtk4::gdk::FileList::static_type(), gtk4::gdk::DragAction::COPY);
        let w = Rc::downgrade(self);
        drop.connect_drop(move |_, v, _, _| {
            let (Some(w), Ok(l)) = (w.upgrade(), v.get::<gtk4::gdk::FileList>()) else { return false };
            let paths: Vec<PathBuf> = l.files().iter().filter_map(|f| f.path()).collect();
            w.app.open(paths, Some(w.clone()));
            true
        });
        self.side.stack.add_controller(drop);
    }

    /// Lleva al lienzo las preferencias.
    pub fn apply_settings(self: &Rc<Self>) {
        let s = self.app.settings.borrow().clone();
        {
            let mut st = self.canvas.st();
            st.image_scale = s.image_scale;
            st.pdf_scale = s.pdf_scale;
            st.layout = s.layout;
            st.background = s.background;
            st.style = s.style.clone();
            st.author = if s.sign_annotations { s.author.clone() } else { String::new() };
        }
        if self.canvas.is_model() {
            self.canvas.edit_view(|_, v| {
                v.engine = s.engine;
                v.double_sided = s.double_sided;
            });
        }
        self.canvas.sync();
        self.canvas.set_layout(s.layout);
        self.tools.update(self);
    }

    // ---- Documentos ----

    pub fn doc_id(&self) -> u64 {
        self.canvas.st().doc
    }

    pub fn document_at(&self, path: &Path) -> Option<u64> {
        self.docs.borrow().iter().find(|d| d.path.as_deref() == Some(path)).map(|d| d.id)
    }

    /// Cambia un documento cualquiera de la ventana.
    pub fn with<R>(&self, id: u64, f: impl FnOnce(&mut Document) -> R) -> Option<R> {
        self.docs.borrow_mut().iter_mut().find(|d| d.id == id).map(f)
    }

    pub fn add_documents(self: &Rc<Self>, mut new: Vec<Document>) {
        let Some(first) = new.first().map(|d| d.id) else { return };
        let empty = self.docs.borrow().is_empty();
        if empty {
            self.size_for(&new[0]);
        }
        let s = self.app.settings.borrow().clone();
        for d in &mut new {
            for p in &mut d.pages {
                if let preview_core::document::Source::Model(_, v) = &mut std::sync::Arc::make_mut(p).source {
                    v.engine = s.engine;
                    v.double_sided = s.double_sided;
                }
            }
        }
        // Se abre por donde se dejó.
        let last = new[0].path.as_ref().filter(|_| s.resume_last_page).and_then(|p| s.documents.get(p)).map(|r| r.last_page);
        let page = last.and_then(|i| new[0].pages.get(i)).map(|p| p.id);
        self.docs.borrow_mut().extend(new);
        self.thumbs.sync();
        self.sheet.sync();
        self.show_document(first, page);
        if !self.window.is_visible() {
            self.window.present();
        }
        self.canvas.grab_focus();
    }

    /// Tamaño de la ventana para su primer documento: el de la imagen, si cabe con holgura.
    fn size_for(&self, d: &Document) {
        let (sw, sh) = gtk4::gdk::Display::default()
            .and_then(|d| d.monitors().item(0))
            .and_downcast::<gtk4::gdk::Monitor>()
            .map_or((1440, 900), |m| (m.geometry().width(), m.geometry().height()));
        let side = if self.app.settings.borrow().sidebar_hidden { 0 } else { SIDEBAR_WIDTH };
        let (w, h) = match (d.kind, d.pages.first()) {
            (DocKind::Image, Some(p)) => (p.size().0 + 40.0, p.size().1 + 53.0 + 40.0),
            (DocKind::Model, _) => (900.0, 720.0),
            (_, Some(p)) => (p.size().0.max(p.size().1).max(640.0) + 120.0, f64::from(sh) * 0.86),
            _ => (900.0, 700.0),
        };
        let (maxw, maxh) = (f64::from(sw) * 0.86, f64::from(sh) * 0.86);
        self.window.set_default_size((w + f64::from(side)).clamp(980.0f64.min(maxw), maxw) as i32, h.clamp(600.0f64.min(maxh), maxh) as i32);
    }

    pub fn take_documents(self: &Rc<Self>) -> Vec<Document> {
        self.remember_place();
        self.closing.set(true);
        self.app.forget(self);
        std::mem::take(&mut *self.docs.borrow_mut())
    }

    /// Enseña un documento, en la página dada o donde estaba.
    pub fn show_document(self: &Rc<Self>, id: u64, page: Option<u64>) {
        let index = self.docs.borrow().iter().find(|d| d.id == id).map(|d| page.and_then(|p| d.index_of(p)).unwrap_or(0));
        let Some(index) = index else { return };
        if self.doc_id() == id {
            self.canvas.go_to(index, 0.0, true);
        } else {
            self.remember_place();
            self.canvas.commit_editor();
            self.canvas.show(id, index);
            let q = self.side.query.borrow().clone();
            if !q.is_empty() {
                self.search(&q);
            }
        }
        self.document_changed();
        if let Some(p) = self.canvas.current_page() {
            self.thumbs.select(p.id);
            self.sheet.select(p.id);
        }
    }

    /// Otro documento a la vista, o el mismo con otras páginas.
    pub fn document_changed(self: &Rc<Self>) {
        self.update_title();
        self.side.sync(self);
        self.bar.sync(self);
        self.tools.update(self);
        self.inspector.sync(self);
        self.offer_autofill();
        self.refresh_search();
        self.app.refresh_menu();
    }

    /// Quita un documento de la ventana; sin ninguno, la ventana se cierra.
    pub fn drop_document(self: &Rc<Self>, id: u64) {
        self.remember_place();
        self.canvas.commit_editor();
        let next = {
            let mut docs = self.docs.borrow_mut();
            let Some(i) = docs.iter().position(|d| d.id == id) else { return };
            docs.remove(i);
            docs.get(i).or(docs.last()).map(|d| d.id)
        };
        self.thumbs.sync();
        self.sheet.sync();
        match next {
            Some(n) if self.doc_id() == id => self.show_document(n, None),
            Some(_) => self.document_changed(),
            None => {
                self.closing.set(true);
                self.window.close();
            }
        }
    }

    /// Guarda la página en la que se está.
    pub fn remember_place(&self) {
        let page = self.canvas.current();
        let Some(p) = self.canvas.with_doc(|d| d.path.clone().filter(|_| d.pages.len() > 1)).flatten() else { return };
        self.app.set(|s| {
            let old = s.documents.get(&p).cloned().unwrap_or_default();
            s.remember(&p, Remembered { last_page: page, ..old });
        });
    }

    /// Tras cambiar páginas o anotaciones de cualquier documento.
    pub fn pages_changed(self: &Rc<Self>) {
        self.canvas.sync();
        self.thumbs.sync();
        self.sheet.sync();
        self.document_changed();
    }

    pub fn update_title(&self) {
        let docs = self.docs.borrow();
        let pages: usize = docs.iter().map(|d| d.pages.len()).sum();
        let id = self.doc_id();
        let Some(d) = docs.iter().find(|d| d.id == id) else { return };
        self.title.set_text(&d.title);
        let n = pages.to_string();
        let mut sub = match (docs.len(), d.pages.len()) {
            (1, 1) => t("preview.one_page").to_string(),
            (1, p) => {
                let i = self.canvas.current();
                let logical = self.app.settings.borrow().logical_pages;
                let name = d.pages.get(i).and_then(|p| p.label.clone()).filter(|_| logical).unwrap_or_else(|| (i + 1).to_string());
                tf("preview.page_n_of", &[("n", &name), ("total", &p.to_string())])
            }
            (k, _) => tf("preview.docs_and_pages", &[("docs", &k.to_string()), ("pages", &n)]),
        };
        if d.is_modified() {
            sub.push_str(" — ");
            sub.push_str(t("preview.modified"));
        }
        self.subtitle.set_text(&sub);
        self.window.set_title(Some(&d.title));
    }

    pub fn menu_title(&self) -> String {
        self.canvas.with_doc(|d| d.title.clone()).unwrap_or_else(|| t("preview.app_name").into())
    }

    // ---- Eventos ----

    pub fn on_canvas(self: &Rc<Self>, e: Event) {
        match e {
            Event::Page(_) => {
                if let Some(p) = self.canvas.current_page() {
                    self.thumbs.select(p.id);
                }
                self.update_title();
                self.tools.update(self);
                self.inspector.sync(self);
                self.app.refresh_menu();
            }
            Event::Selection => {
                self.bar.sync(self);
                self.inspector.selection(self);
                self.app.refresh_menu();
            }
            Event::Edited => {
                self.thumbs.sync();
                self.sheet.sync();
                self.document_changed();
            }
            Event::Tool => {
                self.bar.sync(self);
                self.tools.update(self);
                self.app.refresh_menu();
            }
            Event::Zoom => {
                self.tools.update(self);
                self.app.refresh_menu();
            }
            Event::Info(_) => {
                self.offer_autofill();
                self.app.refresh_menu();
            }
            Event::Uri(u) => self.open_uri(&u),
            Event::Open(paths) => self.app.open(paths, Some(self.clone())),
            Event::Menu(x, y) => self.context_menu(x, y),
            Event::Note(id) => self.edit_note(id),
        }
    }

    fn on_thumbs(self: &Rc<Self>, from: &Thumbs, e: ThumbEvent) {
        match e {
            ThumbEvent::Select(doc, page) => {
                self.show_document(doc, Some(page));
                self.app.refresh_menu();
            }
            ThumbEvent::Activate(doc, page) => {
                self.set_sheet(false);
                self.show_document(doc, Some(page));
                self.canvas.grab_focus();
            }
            ThumbEvent::Delete => self.delete_pages(),
            ThumbEvent::Move { pages, doc, at, copy } => self.move_pages(&pages, doc, at, copy),
            ThumbEvent::Files { paths, into: None } => self.app.open(paths, Some(self.clone())),
            ThumbEvent::Files { paths, into: Some((doc, at)) } => self.insert_paths(paths, doc, at),
            ThumbEvent::Menu(x, y) => {
                let m = widgets::Menu::new();
                let a = &self.app.gtk;
                m.action(a, t("preview.menu_cut"), "", "cut");
                m.action(a, t("preview.menu_copy"), "", "copy");
                m.action(a, t("preview.menu_paste"), "", "paste");
                m.action(a, t("preview.menu_delete"), "", "delete");
                m.sep();
                m.action(a, t("preview.menu_rotate_left"), &widgets::icon_name("rotate-left"), "rotate-left");
                m.action(a, t("preview.menu_rotate_right"), &widgets::icon_name("rotate-right"), "rotate-right");
                m.sep();
                m.action(a, t("preview.menu_insert_file"), "", "insert-file");
                m.action(a, t("preview.menu_insert_blank"), "", "insert-blank");
                m.sep();
                m.action(a, t("preview.menu_export"), "", "export");
                m.action(a, t("preview.menu_close_document"), "", "close-document");
                m.popup(from, Some((x, y)));
            }
        }
    }

    pub fn open_uri(&self, uri: &str) {
        // Solo direcciones: un PDF no debe poder lanzar un programa ni abrir un archivo.
        let ok = ["http://", "https://", "mailto:"].iter().any(|s| uri.to_ascii_lowercase().starts_with(s));
        if ok {
            gtk4::UriLauncher::new(uri).launch(Some(&self.window), gtk4::gio::Cancellable::NONE, |_| {});
        } else {
            self.toast.show(t("preview.link_blocked"));
        }
    }

    // ---- Páginas ----

    /// Páginas elegidas en las miniaturas o, si no incluyen la de ahora, la de ahora.
    pub fn target_pages(&self) -> Vec<(u64, u64)> {
        let sel = if self.is_sheet() { self.sheet.selected() } else { self.thumbs.selected() };
        let cur = self.canvas.current_page().map(|p| (self.doc_id(), p.id));
        match cur {
            Some(c) if !sel.contains(&c) => vec![c],
            _ => sel,
        }
    }

    fn move_pages(self: &Rc<Self>, pages: &[u64], doc: u64, at: usize, copy: bool) {
        let owner = self.app.windows.borrow().iter().find_map(|w| Some((w.clone(), w.docs.borrow().iter().find(|d| pages.iter().any(|p| d.index_of(*p).is_some()))?.id)));
        let Some((win, from)) = owner else { return };
        if from == doc && !copy {
            self.with(doc, |d| d.edit(t("preview.undo_move_pages"), |d| d.move_pages(pages, at)));
            self.pages_changed();
            return;
        }
        let taken = win.with(from, |d| (d.pages.iter().filter(|p| pages.contains(&p.id)).cloned().collect::<Vec<_>>(), d.values.clone()));
        let Some((list, values)) = taken else { return };
        // Entre documentos siempre se copia: el original sigue entero.
        self.with(doc, |d| d.edit(t("preview.undo_insert_pages"), |d| d.insert_pages(at, list, &values)));
        self.pages_changed();
    }

    pub fn insert_paths(self: &Rc<Self>, paths: Vec<PathBuf>, doc: u64, at: usize) {
        let w = Rc::downgrade(self);
        self.app.read_all(paths, move |docs| {
            let Some(w) = w.upgrade() else { return };
            let mut pages = Vec::new();
            let mut values = Values::new();
            for d in docs {
                pages.extend(d.pages);
                values.extend(d.values);
            }
            let first = w.with(doc, |d| {
                d.edit(t("preview.undo_insert_pages"), |d| d.insert_pages(at, pages, &values));
                d.pages.get(at).map(|p| p.id)
            });
            w.pages_changed();
            if let Some(p) = first {
                w.show_document(doc, p);
            }
        });
    }

    /// «+»: elegir archivos y meter sus páginas detrás de la actual.
    pub fn insert_files(self: &Rc<Self>) {
        let doc = self.doc_id();
        let at = self.canvas.current() + 1;
        if !self.can_change_pages() {
            return;
        }
        let w = Rc::downgrade(self);
        let req = super::open_request(t("preview.insert_title")).multiple(true);
        malus_de_ui::file_chooser::choose(Some(self.window.upcast_ref()), req, move |paths| {
            if let Some(w) = w.upgrade().filter(|_| !paths.is_empty()) {
                w.insert_paths(paths, doc, at);
            }
        });
    }

    pub fn can_change_pages(&self) -> bool {
        self.canvas.with_doc(|d| d.kind != DocKind::Model && d.allows(preview_core::poppler::PERM_ASSEMBLE)).unwrap_or(false)
    }

    /// Borra las páginas elegidas. Un documento no se queda sin ninguna: se cierra.
    pub fn delete_pages(self: &Rc<Self>) {
        let targets = self.target_pages();
        let mut docs: Vec<u64> = targets.iter().map(|x| x.0).collect();
        docs.dedup();
        for doc in docs {
            let ids: Vec<u64> = targets.iter().filter(|x| x.0 == doc).map(|x| x.1).collect();
            let all = self.with(doc, |d| d.pages.len() <= ids.len()).unwrap_or(false);
            if all {
                self.close_document(doc);
            } else {
                self.with(doc, |d| {
                    if d.allows(preview_core::poppler::PERM_ASSEMBLE) {
                        d.edit(t("preview.undo_delete_pages"), |d| d.remove_pages(&ids));
                    }
                });
            }
        }
        if !self.docs.borrow().is_empty() {
            self.pages_changed();
        }
    }

    // ---- Vistas ----

    pub fn is_sheet(&self) -> bool {
        self.body.visible_child_name().as_deref() == Some("sheet")
    }

    pub fn set_sheet(self: &Rc<Self>, on: bool) {
        self.body.set_visible_child_name(if on { "sheet" } else { "canvas" });
        if on {
            self.sheet.sync();
            self.sheet.grab_focus();
        }
        self.tools.update(self);
        self.app.refresh_menu();
    }

    pub fn sidebar_shown(&self) -> bool {
        self.sidebar.reveals_child()
    }

    pub fn set_sidebar(self: &Rc<Self>, on: bool) {
        if on {
            self.sidebar.set_visible(true);
        }
        self.sidebar.set_reveal_child(on);
        self.collapsed.set_visible(!on);
        self.app.set(|s| s.sidebar_hidden = !on);
        self.app.refresh_menu();
    }

    pub fn show_pane(self: &Rc<Self>, p: Pane) {
        self.set_sidebar(true);
        self.side.show(self, p);
        self.app.refresh_menu();
    }

    fn sidebar_menu(self: &Rc<Self>, anchor: &Button) {
        let m = widgets::Menu::new();
        let shown = self.sidebar_shown();
        let now = self.side.pane.get();
        let w = self.clone();
        m.item(t("preview.menu_hide_sidebar"), &widgets::icon_name("sidebar"), !shown, move || w.set_sidebar(false));
        for (p, key, icon) in [
            (Pane::Thumbnails, "menu_thumbnails", "thumbnails"),
            (Pane::Outline, "menu_outline", "outline"),
            (Pane::Notes, "menu_notes", "notes"),
            (Pane::Bookmarks, "menu_bookmarks", "bookmark"),
        ] {
            let w = self.clone();
            m.item(t(&format!("preview.{key}")), &widgets::icon_name(icon), shown && now == p, move || w.show_pane(p));
        }
        let w = self.clone();
        let on = self.is_sheet();
        m.item(t("preview.menu_contact_sheet"), &widgets::icon_name("contact-sheet"), on, move || w.set_sheet(!on));
        m.sep();
        for (l, key) in [
            (preview_core::settings::PageLayout::Continuous, "menu_continuous"),
            (preview_core::settings::PageLayout::Single, "menu_single_page"),
            (preview_core::settings::PageLayout::Two, "menu_two_pages"),
        ] {
            let w = self.clone();
            let on = self.canvas.st().layout == l;
            m.item(t(&format!("preview.{key}")), "", on, move || {
                w.canvas.set_layout(l);
                w.app.refresh_menu();
            });
        }
        m.popup(anchor, None);
    }

    /// ¿Está encendido este botón de la barra?
    pub fn is_on(&self, key: &str) -> bool {
        use super::canvas::Tool;
        match key {
            "highlight" => self.canvas.st().marker.is_some(),
            "markup" => self.bar.mode.get() == Mode::Markup,
            "form" => self.bar.mode.get() == Mode::Form,
            "inspector" => self.inspector.is_shown(),
            "loupe" => self.canvas.st().loupe,
            "text" => self.canvas.tool() == Tool::Text,
            "rect" => self.canvas.tool() == Tool::Rect,
            "contact-sheet" => self.is_sheet(),
            "bookmark" => {
                let c = self.canvas.current();
                self.bookmarks().iter().any(|b| b.0 == c)
            }
            _ => false,
        }
    }

    pub fn go_to_label(self: &Rc<Self>, text: &str) -> bool {
        let text = text.trim();
        let logical = self.app.settings.borrow().logical_pages;
        let to = self
            .canvas
            .with_doc(|d| {
                let named = d.pages.iter().position(|p| logical && p.label.as_deref() == Some(text));
                named.or_else(|| text.parse::<usize>().ok().filter(|n| (1..=d.pages.len()).contains(n)).map(|n| n - 1))
            })
            .flatten();
        if let Some(i) = to {
            self.canvas.jump(i, 0.0);
        }
        to.is_some()
    }

    // ---- Nota y menú contextual ----

    fn edit_note(self: &Rc<Self>, id: u64) {
        let found = self.canvas.with_doc(|d| d.pages.iter().find_map(|p| Some((p.id, p.annot(id)?.clone())))).flatten();
        let Some((page, a)) = found else { return };
        let Some(r) = self.canvas.to_view(page, a.bounds()) else { return };
        let pop = malus_de_ui::bubble::Bubble::menu();
        let c = a.style.stroke.unwrap_or(preview_core::annot::YELLOW);
        let head = GtkBox::builder().spacing(6).css_classes(["pv-note-head"]).build();
        if a.kind == Kind::Note {
            let dots = GtkBox::builder().spacing(4).hexpand(true).build();
            for (name, col) in preview_core::annot::HIGHLIGHTS {
                let b = Button::builder().child(&widgets::swatch(Some(col), 16)).has_frame(false).tooltip_text(t(&format!("preview.color_{name}"))).css_classes(["pv-dot"]).build();
                let w = Rc::downgrade(self);
                b.connect_clicked(move |_| {
                    if let Some(w) = w.upgrade() {
                        w.canvas.select_annots(vec![id]);
                        w.canvas.edit_selected(t("preview.undo_style"), |a| a.style.fill = Some(col));
                    }
                });
                dots.append(&b);
            }
            head.append(&dots);
        } else {
            head.append(&widgets::swatch(Some(c), 14));
            let l = widgets::label(super::markup::kind_name(a.kind), "pv-row-title");
            l.set_hexpand(true);
            head.append(&l);
        }
        let when = widgets::date(a.modified);
        let who = if a.author.is_empty() { when } else { format!("{} · {when}", a.author) };
        let view = gtk4::TextView::builder().wrap_mode(gtk4::WrapMode::WordChar).css_classes(["pv-note"]).build();
        view.buffer().set_text(&a.text);
        let field = view.clone();
        let scroll = gtk4::ScrolledWindow::builder().child(&view).width_request(230).height_request(110).build();
        let foot = widgets::label(&who, "pv-dim");
        foot.set_margin_start(6);
        foot.set_margin_bottom(2);
        for w in [head.upcast_ref::<gtk4::Widget>(), scroll.upcast_ref(), foot.upcast_ref()] {
            pop.body.append(w);
        }
        let w = Rc::downgrade(self);
        pop.popover.connect_closed(move |_| {
            let Some(w) = w.upgrade() else { return };
            let b = view.buffer();
            let text = b.text(&b.start_iter(), &b.end_iter(), false).to_string();
            if text != a.text {
                w.canvas.select_annots(vec![id]);
                w.canvas.edit_selected(t("preview.undo_text"), |a| a.text.clone_from(&text));
            }
        });
        widgets::popup(&pop.popover, &self.canvas, Some((r.x + r.w / 2.0, r.bottom())));
        field.grab_focus();
    }

    fn context_menu(self: &Rc<Self>, x: f64, y: f64) {
        let m = widgets::Menu::new();
        let a = &self.app.gtk;
        let act = |key: &str, icon: &str, action: &'static str| {
            let icon = if icon.is_empty() { String::new() } else { widgets::icon_name(icon) };
            m.action(a, t(&format!("preview.{key}")), &icon, action);
        };
        let annots = self.canvas.selected_annots();
        if !annots.is_empty() {
            act("menu_cut", "", "cut");
            act("menu_copy", "", "copy");
            act("menu_delete", "", "delete");
            m.sep();
            if let [id] = annots[..] {
                let w = self.clone();
                m.item(t("preview.attach_note"), &widgets::icon_name("note"), false, move || w.edit_note(id));
            }
            for (key, front) in [("to_front", true), ("to_back", false)] {
                let w = self.clone();
                m.item(t(&format!("preview.{key}")), "", false, move || w.restack(front));
            }
        } else if self.canvas.has_text_selection() {
            act("menu_copy", "", "copy");
            let w = self.clone();
            m.item(t("preview.search_web"), "", false, move || {
                let q: String = w.canvas.selected_text().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect();
                w.open_uri(&format!("https://duckduckgo.com/?q={}", glib::Uri::escape_string(&q, None, false)));
            });
            act("menu_speak", "", "speak");
            m.sep();
            act("menu_highlight", "highlight", "mark-highlight");
            act("menu_underline", "", "mark-underline");
            act("menu_strike", "", "mark-strike");
        } else {
            act("menu_copy", "", "copy");
            act("menu_paste", "", "paste");
            m.sep();
            act("menu_zoom_in", "zoom-in", "zoom-in");
            act("menu_zoom_out", "zoom-out", "zoom-out");
            act("menu_zoom_fit", "zoom-fit", "zoom-fit");
            m.sep();
            act("menu_rotate_left", "rotate-left", "rotate-left");
            act("menu_rotate_right", "rotate-right", "rotate-right");
            act("menu_crop", "crop", "crop");
            act("menu_remove_background", "remove-background", "remove-background");
            m.sep();
            act("menu_note", "note", "add-note");
            act("menu_add_bookmark", "bookmark", "bookmark");
        }
        m.popup(&self.canvas, Some((x, y)));
    }

    fn restack(self: &Rc<Self>, front: bool) {
        let ids = self.canvas.selected_annots();
        self.canvas.edit(t("preview.undo_order"), |d| {
            for p in &mut d.pages {
                if p.annots.iter().any(|a| ids.contains(&a.id)) {
                    let p = std::sync::Arc::make_mut(p);
                    // Orden estable: los elegidos van juntos al principio o al final.
                    p.annots.sort_by_key(|a| ids.contains(&a.id) == front);
                }
            }
        });
    }
}

/// Cápsula de la barra lateral: esconderla y elegir qué enseña.
fn sidebar_buttons() -> (GtkBox, Button) {
    let toggle = widgets::tool("sidebar", t("preview.menu_sidebar_tip"), Some("sidebar"));
    let menu = widgets::chevron(t("preview.sidebar_options"));
    (widgets::capsule(&[toggle.upcast_ref(), menu.upcast_ref()]), menu)
}

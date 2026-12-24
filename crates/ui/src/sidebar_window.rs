//! Plantilla de ventana con barra lateral (la de Ajustes) y barra de herramientas a su derecha.
//!
//! - **Barra lateral de cristal** de 212 px: semáforo, buscador esmerilado y filas con icono del
//!   color de acento (las de Ajustes). Los grupos llevan el título plegable de Branches.
//! - **Barra de herramientas** sobre el contenido: cápsula ‹ › con historial, título, subtítulo y
//!   una zona libre a la derecha para los botones de cada app. El contenido se desplaza por
//!   debajo con el desenfoque progresivo de `FrostedHeaderOverlay`.
//! - **Páginas** en un `Stack`, una por fila de la barra lateral (o una sola que la app rehace).
//! - **Pie** opcional (ruta, barra de estado…), también esmerilado.
//!
//! ```ignore
//! let win = SidebarWindow::new(app, &SidebarWindowSpec { title: "Mi app", ..Default::default() });
//! let group = win.add_group("Favoritos");
//! win.add_row(Some(group), "inicio", "user-home-symbolic", "Inicio");
//! win.add_page("inicio", &SidebarWindow::scrolled_page(&mi_contenido));
//! win.connect_selected(|id| println!("{id}"));
//! win.select("inicio");
//! win.window().present();
//! ```

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{
    glib, Align, ApplicationWindow, Box as GtkBox, Button, DrawingArea, Image, Label, Orientation,
    Overlay, PackType, PolicyType, ScrolledWindow, SearchEntry, Stack, StackTransitionType,
    WindowControls, WindowHandle,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::frosted_header::{FrostedHeaderKind, FrostedHeaderOverlay};

/// Ancho de la barra lateral (el de Ajustes y Branches).
pub const SIDEBAR_WIDTH: i32 = malus_de_common::config::GLASS_SIDEBAR_WIDTH;
/// Alto de la barra de herramientas (8 px alrededor de cápsulas de 37 px, como Branches).
pub const HEADER_HEIGHT: i32 = 53;
/// Alto del buscador de la barra lateral.
pub const SEARCH_HEIGHT: i32 = crate::glass::SEARCH_FIELD_HEIGHT;
/// Radio del buscador (cápsula completa).
pub const SEARCH_RADIUS: f64 = SEARCH_HEIGHT as f64 / 2.0;

pub(crate) const CSS: &str = include_str!("sidebar_window.css");

/// Lo que se llama al elegir una página (con su id).
type SelectHandler = Rc<dyn Fn(&str)>;

/// Opciones de la ventana.
#[derive(Debug, Clone)]
pub struct SidebarWindowSpec {
    pub title: String,
    pub width: i32,
    pub height: i32,
    /// Texto del buscador de la barra lateral (`None` = sin buscador).
    pub search_placeholder: Option<String>,
    /// Cápsula ‹ › con el historial de filas visitadas.
    pub navigation: bool,
    /// El buscador filtra las filas de la barra lateral. Con `false` no las toca: la app
    /// filtra su propio contenido con [`SidebarWindow::search_entry`].
    pub search_filters_rows: bool,
}

impl Default for SidebarWindowSpec {
    fn default() -> Self {
        Self {
            title: String::new(),
            width: 940,
            height: 680,
            search_placeholder: Some(malus_de_common::i18n::t("common.search").to_string()),
            navigation: true,
            search_filters_rows: true,
        }
    }
}

/// Grupo de la barra lateral (índice devuelto por [`SidebarWindow::add_group`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidebarGroup(usize);

struct Row {
    id: String,
    button: Button,
    label: String,
    keywords: String,
    group: Option<usize>,
}

struct Group {
    header: GtkBox,
    collapsed: Rc<Cell<bool>>,
}

struct Inner {
    window: ApplicationWindow,
    sidebar: GtkBox,
    sidebar_body: GtkBox,
    search: Option<SearchEntry>,
    title: Label,
    subtitle: Label,
    toolbar_center: GtkBox,
    toolbar_end: GtkBox,
    stack: Stack,
    frosted: FrostedHeaderOverlay,
    back: Option<Button>,
    forward: Option<Button>,
    rows: RefCell<Vec<Row>>,
    groups: RefCell<Vec<Group>>,
    history: RefCell<Vec<String>>,
    index: Cell<usize>,
    current: RefCell<Option<String>>,
    on_select: RefCell<Vec<SelectHandler>>,
    /// Contenidos de las páginas, para dejarles sitio bajo el pie.
    page_insets: RefCell<Vec<glib::WeakRef<gtk4::Widget>>>,
    footer_height: Cell<i32>,
}

/// Ventana con barra lateral y barra de herramientas. Clonarla es barato (comparte el estado).
#[derive(Clone)]
pub struct SidebarWindow {
    inner: Rc<Inner>,
}

/// Botón de icono de una cápsula de la barra de herramientas.
fn pill_icon(icon: &str, tooltip: &str) -> Button {
    let img = Image::from_icon_name(icon);
    img.set_pixel_size(18);
    Button::builder()
        .child(&img)
        .tooltip_text(tooltip)
        .css_classes(["branches-nav-btn"])
        .has_frame(false)
        .valign(Align::Center)
        .build()
}

impl SidebarWindow {
    pub fn new(app: &impl IsA<gtk4::Application>, spec: &SidebarWindowSpec) -> Self {
        install_css();

        let window = ApplicationWindow::builder()
            .application(app)
            .title(spec.title.as_str())
            .default_width(spec.width)
            .default_height(spec.height)
            .decorated(true)
            .css_classes(["malus-sidebar-window"])
            .build();
        window.set_titlebar(Some(&GtkBox::builder().visible(false).build()));

        // ---- Barra lateral ----
        let sidebar = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["macos-sidebar", "malus-sw-sidebar"])
            .halign(Align::Start)
            .vexpand(true)
            .width_request(SIDEBAR_WIDTH)
            .build();
        sidebar.set_overflow(gtk4::Overflow::Hidden);
        let controls = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["sidebar-windowcontrols"])
            .valign(Align::Center)
            .build();
        controls.append(&WindowControls::builder().side(PackType::Start).valign(Align::Center).build());
        let top_header = GtkBox::builder().orientation(Orientation::Vertical).hexpand(true).build();
        top_header.append(&WindowHandle::builder().child(&controls).build());

        let search = spec.search_placeholder.as_deref().map(|placeholder| {
            SearchEntry::builder()
                .placeholder_text(placeholder)
                .width_chars(8)
                .max_width_chars(14)
                .height_request(SEARCH_HEIGHT)
                .valign(Align::Center)
                .hexpand(true)
                .css_classes(["sidebar-search-input"])
                .build()
        });
        let search_shell = search.as_ref().map(|entry| {
            let (shell, _) = search_shell(entry);
            let header = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .css_classes(["sidebar-search-header"])
                .hexpand(true)
                .build();
            header.append(&shell);
            top_header.append(&header);
            shell
        });

        let sidebar_body = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .valign(Align::Start)
            .margin_top(if search.is_some() { 94 } else { 52 })
            .css_classes(["sidebar-body"])
            .build();
        let sidebar_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .overlay_scrolling(true)
            .propagate_natural_height(false)
            .child(&sidebar_body)
            .hexpand(true)
            .vexpand(true)
            .build();
        let sidebar_frosted =
            FrostedHeaderOverlay::new(&sidebar_scroll, &top_header, 24.0, 4.0, FrostedHeaderKind::GlassSidebar);
        {
            let body = sidebar_body.clone();
            sidebar_frosted.connect_header_height_changed(move |hh| {
                if hh > 0 && body.margin_top() != hh {
                    body.set_margin_top(hh);
                }
            });
        }
        if let Some(shell) = &search_shell {
            sidebar_frosted.add_backdrop(shell, SEARCH_RADIUS as f32);
        }
        sidebar.append(&sidebar_frosted);

        // ---- Barra de herramientas y contenido ----
        let toolbar = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["content-header-toolbar"])
            .spacing(12)
            .valign(Align::Center)
            .margin_start(SIDEBAR_WIDTH)
            .build();
        let (back, forward) = if spec.navigation {
            let pill = crate::glass::GlassPill::new_box();
            pill.add_css_class("branches-nav-group");
            pill.add_css_class("linked");
            let back = pill_icon("go-previous-symbolic", malus_de_common::i18n::t("common.back"));
            let forward = pill_icon("go-next-symbolic", malus_de_common::i18n::t("common.forward"));
            back.set_sensitive(false);
            forward.set_sensitive(false);
            pill.append(&back);
            pill.append(
                &GtkBox::builder()
                    .orientation(Orientation::Vertical)
                    .css_classes(["branches-pill-divider"])
                    .valign(Align::Center)
                    .build(),
            );
            pill.append(&forward);
            toolbar.append(&pill);
            (Some(back), Some(forward))
        } else {
            (None, None)
        };
        let title_col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(1)
            .hexpand(true)
            .valign(Align::Center)
            .build();
        let title = Label::builder()
            .label(spec.title.as_str())
            .css_classes(["content-header-title"])
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let subtitle = Label::builder()
            .css_classes(["content-header-subtitle"])
            .xalign(0.0)
            .visible(false)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        title_col.append(&title);
        title_col.append(&subtitle);
        toolbar.append(&title_col);
        let toolbar_end = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .valign(Align::Center)
            .build();
        toolbar.append(&toolbar_end);
        let controls_end = WindowControls::builder().side(PackType::End).valign(Align::Center).build();
        controls_end.set_visible(!controls_end.is_empty());
        controls_end.connect_empty_notify(|wc| wc.set_visible(!wc.is_empty()));
        toolbar.append(&controls_end);

        let stack = Stack::builder()
            .transition_type(StackTransitionType::Crossfade)
            .transition_duration(160)
            .hhomogeneous(false)
            .hexpand(true)
            .vexpand(true)
            .build();
        // El centro va encima, sin empujar a lo demás ni impedir arrastrar la ventana.
        let toolbar_center = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Center)
            .valign(Align::Center)
            .margin_start(SIDEBAR_WIDTH)
            .can_target(false)
            .build();
        let toolbar = gtk4::Overlay::builder().child(&toolbar).build();
        toolbar.add_overlay(&toolbar_center);
        let frosted = FrostedHeaderOverlay::new(
            &stack,
            &WindowHandle::builder().child(&toolbar).hexpand(true).build(),
            24.0,
            6.0,
            FrostedHeaderKind::Content,
        );
        frosted.set_uniform(true);
        frosted.set_hairlines(true);
        let content_area = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["malus-sw-content"])
            .hexpand(true)
            .vexpand(true)
            .build();
        content_area.append(&frosted);

        let split = SplitBox::new(&content_area, &sidebar, SIDEBAR_WIDTH);
        window.set_child(Some(&split));

        let this = Self {
            inner: Rc::new(Inner {
                window,
                sidebar,
                sidebar_body,
                search,
                title,
                subtitle,
                toolbar_center,
                toolbar_end,
                stack,
                frosted,
                back,
                forward,
                rows: RefCell::new(Vec::new()),
                groups: RefCell::new(Vec::new()),
                history: RefCell::new(Vec::new()),
                index: Cell::new(0),
                current: RefCell::new(None),
                on_select: RefCell::new(Vec::new()),
                page_insets: RefCell::new(Vec::new()),
                footer_height: Cell::new(0),
            }),
        };
        this.wire_navigation();
        {
            // El esmerilado sigue al desplazamiento de la página que se ve, no al de la anterior.
            let weak = Rc::downgrade(&this.inner);
            this.inner.stack.connect_visible_child_notify(move |stack| {
                let Some(inner) = weak.upgrade() else { return };
                if let Some(page) = stack.visible_child().and_downcast::<ScrolledWindow>() {
                    inner.frosted.sync_to(&page);
                }
            });
        }
        if spec.search_filters_rows {
            this.wire_search();
        }
        // Los callbacks suelen capturar la propia SidebarWindow (ciclo de Rc):
        // al destruirse la ventana se sueltan para que todo se libere.
        let weak = Rc::downgrade(&this.inner);
        this.inner.window.connect_destroy(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.on_select.borrow_mut().clear();
            }
        });
        this
    }

    pub fn window(&self) -> &ApplicationWindow {
        &self.inner.window
    }

    /// `Stack` de páginas (para añadir páginas a mano o cambiar la transición).
    pub fn stack(&self) -> &Stack {
        &self.inner.stack
    }

    /// Zona de la barra de herramientas a la derecha del título, para los botones de la app.
    pub fn toolbar_end(&self) -> &GtkBox {
        &self.inner.toolbar_end
    }

    /// Centro de la barra de herramientas, respecto al contenido: el nombre de lo que se ve cuando su
    /// título ya no está a la vista. No recibe el ratón.
    pub fn toolbar_center(&self) -> &GtkBox {
        &self.inner.toolbar_center
    }

    /// Botón de icono en su cápsula de cristal, como los de atrás y adelante. Devuelve lo que hay
    /// que colocar y el botón.
    pub fn toolbar_button(icon: &str, tooltip: &str) -> (GtkBox, Button) {
        let pill = crate::glass::GlassPill::new_box();
        pill.add_css_class("branches-nav-group");
        pill.set_valign(Align::Center);
        let button = pill_icon(icon, tooltip);
        pill.append(&button);
        (pill, button)
    }

    /// Columna de la barra lateral, bajo el buscador: para añadir contenido propio (los
    /// mosaicos de Contraseñas) en lugar de filas o junto a ellas.
    pub fn sidebar_body(&self) -> &GtkBox {
        &self.inner.sidebar_body
    }

    pub fn search_entry(&self) -> Option<&SearchEntry> {
        self.inner.search.as_ref()
    }

    pub fn set_title(&self, title: &str) {
        self.inner.title.set_label(title);
    }

    pub fn set_subtitle(&self, subtitle: Option<&str>) {
        self.inner.subtitle.set_label(subtitle.unwrap_or(""));
        self.inner.subtitle.set_visible(subtitle.is_some_and(|s| !s.is_empty()));
    }

    /// Fila seleccionada.
    pub fn current(&self) -> Option<String> {
        self.inner.current.borrow().clone()
    }

    /// Añade un título de grupo plegable (el de Branches).
    pub fn add_group(&self, title: &str) -> SidebarGroup {
        let (header, chevron, angle) = section_header(title);
        let first = self.inner.sidebar_body.first_child().is_none();
        if first {
            header.add_css_class("malus-sw-first-group");
        }
        self.inner.sidebar_body.append(&header);
        let index = self.inner.groups.borrow().len();
        let collapsed = Rc::new(Cell::new(false));
        let click = gtk4::GestureClick::new();
        {
            let weak = Rc::downgrade(&self.inner);
            let collapsed = collapsed.clone();
            let header_w = header.downgrade();
            click.connect_released(move |_, _, _, _| {
                let Some(inner) = weak.upgrade() else { return };
                let now = !collapsed.get();
                collapsed.set(now);
                angle.set(if now { -std::f64::consts::FRAC_PI_2 } else { 0.0 });
                chevron.queue_draw();
                if let Some(h) = header_w.upgrade() {
                    if now {
                        h.add_css_class("collapsed");
                    } else {
                        h.remove_css_class("collapsed");
                    }
                }
                for row in inner.rows.borrow().iter().filter(|r| r.group == Some(index)) {
                    row.button.set_visible(!now);
                }
            });
        }
        header.add_controller(click);
        self.inner.groups.borrow_mut().push(Group { header, collapsed });
        SidebarGroup(index)
    }

    /// Añade una fila (icono + texto). Al pulsarla se selecciona `id`.
    pub fn add_row(&self, group: Option<SidebarGroup>, id: &str, icon: &str, label: &str) -> Button {
        let button = nav_button(icon, label);
        self.inner.sidebar_body.append(&button);
        {
            let this = self.clone();
            let id = id.to_string();
            button.connect_clicked(move |_| this.select(&id));
        }
        self.inner.rows.borrow_mut().push(Row {
            id: id.to_string(),
            button: button.clone(),
            label: label.to_lowercase(),
            keywords: String::new(),
            group: group.map(|g| g.0),
        });
        button
    }

    /// Número (o texto corto) a la derecha de la fila `id`; `None` lo quita.
    pub fn set_row_badge(&self, id: &str, text: Option<&str>) {
        let rows = self.inner.rows.borrow();
        let content = rows.iter().find(|r| r.id == id).and_then(|r| row_content(&r.button));
        let Some(content) = content else { return };
        let last = content.last_child().filter(|w| w.has_css_class("malus-sw-row-badge")).and_downcast::<Label>();
        match (last, text) {
            (Some(label), Some(text)) => label.set_label(text),
            (Some(label), None) => content.remove(&label),
            (None, Some(text)) => content.append(
                &Label::builder().label(text).css_classes(["malus-sw-row-badge"]).margin_end(8).valign(Align::Center).build(),
            ),
            (None, None) => {}
        }
    }

    /// Pie fijo de la barra lateral (la cuenta del usuario).
    pub fn set_sidebar_footer(&self, footer: &impl IsA<gtk4::Widget>) {
        self.inner.sidebar.append(footer);
    }

    /// Palabras extra con las que el buscador encuentra la fila `id`.
    pub fn set_row_keywords(&self, id: &str, keywords: &str) {
        if let Some(row) = self.inner.rows.borrow_mut().iter_mut().find(|r| r.id == id) {
            row.keywords = keywords.to_lowercase();
        }
    }

    /// Añade la página `id`. Se le deja el sitio de la barra lateral, de la barra de
    /// herramientas y del pie; si es un `ScrolledWindow`, el desenfoque sigue su desplazamiento.
    pub fn add_page(&self, id: &str, page: &impl IsA<gtk4::Widget>) {
        let page = page.as_ref();
        page.set_margin_start(SIDEBAR_WIDTH);
        if let Ok(sw) = page.clone().downcast::<ScrolledWindow>() {
            sw.set_hscrollbar_policy(PolicyType::Automatic);
            let inner_child = sw.child().map(|c| match c.clone().downcast::<gtk4::Viewport>() {
                Ok(vp) => vp.child().unwrap_or(c),
                Err(_) => c,
            });
            if let Some(child) = inner_child {
                child.set_margin_top(child.margin_top() + HEADER_HEIGHT);
                child.set_margin_bottom(child.margin_bottom() + self.inner.footer_height.get());
                self.inner.page_insets.borrow_mut().push(child.downgrade());
            }
            self.inner.frosted.bind_scrolled_window(&sw);
        } else {
            page.set_margin_top(page.margin_top() + HEADER_HEIGHT);
        }
        self.inner.stack.add_named(page, Some(id));
    }

    /// Quita la página `id`, si no es la que se ve.
    pub fn remove_page(&self, id: &str) {
        let stack = &self.inner.stack;
        if let Some(page) = stack.child_by_name(id).filter(|p| stack.visible_child().as_ref() != Some(p)) {
            stack.remove(&page);
        }
    }

    /// `ScrolledWindow` listo para [`Self::add_page`].
    pub fn scrolled_page(child: &impl IsA<gtk4::Widget>) -> ScrolledWindow {
        ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Automatic)
            .vscrollbar_policy(PolicyType::Automatic)
            .hexpand(true)
            .vexpand(true)
            .child(child)
            .build()
    }

    /// Pie esmerilado anclado abajo, a la derecha de la barra lateral (ruta, estado…).
    pub fn set_footer(&self, footer: &impl IsA<gtk4::Widget>) {
        let footer = footer.as_ref();
        footer.set_margin_start(SIDEBAR_WIDTH);
        footer.add_css_class("malus-sw-footer");
        self.inner.frosted.set_footer(footer);
        let weak = Rc::downgrade(&self.inner);
        self.inner.frosted.connect_footer_height_changed(move |h| {
            let Some(inner) = weak.upgrade() else { return };
            let old = inner.footer_height.replace(h);
            inner.page_insets.borrow_mut().retain(|w| {
                let Some(w) = w.upgrade() else { return false };
                w.set_margin_bottom((w.margin_bottom() - old + h).max(0));
                true
            });
        });
    }

    /// Llama a `f` cada vez que cambia la fila seleccionada (también con ‹ ›).
    pub fn connect_selected<F: Fn(&str) + 'static>(&self, f: F) {
        self.inner.on_select.borrow_mut().push(Rc::new(f));
    }

    /// Selecciona `id` y lo añade al historial.
    pub fn select(&self, id: &str) {
        if self.inner.current.borrow().as_deref() == Some(id) {
            return;
        }
        {
            let mut history = self.inner.history.borrow_mut();
            let idx = self.inner.index.get();
            if !history.is_empty() {
                history.truncate(idx + 1);
            }
            history.push(id.to_string());
            self.inner.index.set(history.len() - 1);
        }
        self.show(id);
    }

    fn show(&self, id: &str) {
        *self.inner.current.borrow_mut() = Some(id.to_string());
        let mut label = None;
        for row in self.inner.rows.borrow().iter() {
            if row.id == id {
                row.button.add_css_class("sidebar-btn-active");
                label = row_label(&row.button);
            } else {
                row.button.remove_css_class("sidebar-btn-active");
            }
        }
        if let Some(label) = label {
            self.inner.title.set_label(&label);
        }
        if self.inner.stack.child_by_name(id).is_some() {
            self.inner.stack.set_visible_child_name(id);
        }
        let idx = self.inner.index.get();
        let len = self.inner.history.borrow().len();
        if let Some(b) = &self.inner.back {
            b.set_sensitive(idx > 0);
        }
        if let Some(f) = &self.inner.forward {
            f.set_sensitive(idx + 1 < len);
        }
        let callbacks: Vec<_> = self.inner.on_select.borrow().clone();
        for cb in callbacks {
            cb(id);
        }
    }

    /// Hay una página a la que volver.
    pub fn can_go_back(&self) -> bool {
        self.inner.index.get() > 0
    }

    /// Lo mismo que el botón ‹.
    pub fn back(&self) {
        self.step(-1);
    }

    fn step(&self, delta: isize) {
        let target = {
            let history = self.inner.history.borrow();
            let next = self.inner.index.get() as isize + delta;
            if next < 0 || next as usize >= history.len() {
                return;
            }
            self.inner.index.set(next as usize);
            history[next as usize].clone()
        };
        self.show(&target);
    }

    fn wire_navigation(&self) {
        if let Some(b) = &self.inner.back {
            let weak = Rc::downgrade(&self.inner);
            b.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    SidebarWindow { inner }.step(-1);
                }
            });
        }
        if let Some(f) = &self.inner.forward {
            let weak = Rc::downgrade(&self.inner);
            f.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    SidebarWindow { inner }.step(1);
                }
            });
        }
    }

    fn wire_search(&self) {
        let Some(entry) = &self.inner.search else { return };
        let weak = Rc::downgrade(&self.inner);
        entry.connect_search_changed(move |entry| {
            let Some(inner) = weak.upgrade() else { return };
            let query = entry.text().to_lowercase();
            let rows = inner.rows.borrow();
            for (gi, group) in inner.groups.borrow().iter().enumerate() {
                let any = rows
                    .iter()
                    .filter(|r| r.group == Some(gi))
                    .any(|r| row_matches(r, &query));
                group.header.set_visible(any);
            }
            for row in rows.iter() {
                let collapsed = row
                    .group
                    .and_then(|g| inner.groups.borrow().get(g).map(|g| g.collapsed.get()))
                    .unwrap_or(false);
                let visible = if query.is_empty() { !collapsed } else { row_matches(row, &query) };
                row.button.set_visible(visible);
            }
        });
    }
}

fn row_matches(row: &Row, query: &str) -> bool {
    query.is_empty() || row.label.contains(query) || row.keywords.contains(query) || row.id.contains(query)
}

/// La caja con el icono y el texto de una fila de [`nav_button`], sobre la capa del fondo.
fn row_content(button: &Button) -> Option<GtkBox> {
    button.child().and_downcast::<Overlay>()?.last_child().and_downcast()
}

fn row_label(button: &Button) -> Option<String> {
    let mut child = row_content(button).and_then(|row| row.first_child());
    while let Some(w) = child {
        if let Ok(label) = w.clone().downcast::<Label>() {
            return Some(label.label().to_string());
        }
        child = w.next_sibling();
    }
    None
}

/// Instala el CSS de la plantilla (una vez por pantalla) y el tamaño de la barra lateral.
pub fn install_css() {
    thread_local! {
        static INSTALLED: Cell<bool> = const { Cell::new(false) };
    }
    if INSTALLED.with(|c| c.replace(true)) {
        return;
    }
    let Some(display) = gtk4::gdk::Display::default() else { return };
    let provider = gtk4::CssProvider::new();
    let scale = malus_de_common::config::liquid_glass_scale_for(malus_de_common::config::load_liquid_glass_opacity());
    let side_a = malus_de_common::config::sidebar_glass_alpha(scale);
    let side_tint =
        malus_de_common::config::sidebar_tint_background_image_css(malus_de_common::config::load_tint_windows_with_wallpaper());
    let content_bg = malus_de_common::config::content_pane_split_background_image_css(
        SIDEBAR_WIDTH as u32,
        malus_de_common::config::load_tint_content_pane(),
    );
    provider.load_from_string(&format!(
        "{CSS}\n.malus-sw-sidebar {{ background-color: alpha(@window_bg_color, {side_a:.3}); \
         background-image: {side_tint}; }}\n\
         .malus-sw-content {{ background-color: transparent; background-image: {content_bg}; }}\n"
    ));
    gtk4::style_context_add_provider_for_display(&display, &provider, gtk4::STYLE_PROVIDER_PRIORITY_USER);
    crate::sidebar_style::install_sidebar_size_sync(&display);
}

/// Fila de barra lateral con icono del color de acento y texto (la de Ajustes).
pub fn nav_button(icon_name: &str, label: &str) -> Button {
    let btn = Button::builder()
        .css_classes(["sidebar-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .valign(Align::Start)
        .hexpand(true)
        .build();
    // El alto y el relleno (`malus-sidebar-row`) van en la fila y no en el botón, como en Branches,
    // y la fila lo llena: el fondo squircle mide lo que ella.
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_start(4)
        .margin_end(4)
        .halign(Align::Fill)
        .valign(Align::Fill)
        .hexpand(true)
        .build();
    let glyph = Image::builder()
        .icon_name(icon_name)
        .css_classes(["settings-sidebar-icon", "malus-sidebar-icon"])
        .halign(Align::Start)
        .valign(Align::Center)
        .build();
    let lbl = Label::builder()
        .label(label)
        .css_classes(["settings-sidebar-label", "malus-sidebar-label"])
        .xalign(0.0)
        .halign(Align::Start)
        .valign(Align::Center)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    crate::sidebar_style::register_sidebar_row(&row);
    crate::sidebar_style::register_sidebar_icon(&glyph);
    row.append(&glyph);
    row.append(&lbl);
    btn.add_css_class("mui-nav-row");
    install_nav_row_css();
    let bg = DrawingArea::builder().can_target(false).build();
    {
        let btn = btn.downgrade();
        bg.set_draw_func(move |area, cr, w, h| {
            let Some(btn) = btn.upgrade() else { return };
            paint_nav_row(area, &btn, cr, w as f64, h as f64);
        });
    }
    {
        let bg = bg.clone();
        btn.connect_state_flags_changed(move |_, _| bg.queue_draw());
    }
    {
        // La fila elegida se marca con la clase `sidebar-btn-active`, no con un estado de GTK.
        let bg = bg.clone();
        btn.connect_css_classes_notify(move |_| bg.queue_draw());
    }
    crate::paint::repaint_on_accent_change(&bg);
    btn.set_child(Some(&crate::surface::layer(&bg, row.upcast_ref())));
    btn
}

/// Hoja de las filas de [`nav_button`], completa para que no dependa de la de la app ni de la
/// de [`SidebarWindow`]: sin fondo de CSS en ningún estado (lo dibuja [`paint_nav_row`] en
/// squircle), texto al 88 % y la elegida en acento y seminegrita, con el icono en acento;
/// desactivada, al 48 %.
/// Por encima de las hojas de las apps (Ajustes `USER + 1`) y de los tamaños de la barra
/// lateral (`USER + 3`), que también dan alto y `padding` al botón: aquí se anulan, porque ya
/// los lleva la fila.
pub(crate) const NAV_ROW_CSS: &str = "
button.sidebar-btn.mui-nav-row,
button.sidebar-btn.mui-nav-row:hover,
button.sidebar-btn.mui-nav-row:active,
button.sidebar-btn.mui-nav-row.sidebar-btn-active,
button.sidebar-btn.mui-nav-row.sidebar-btn-active:hover {
    min-height: 0;
    padding: 0;
    margin: 1px 6px;
    border: none;
    border-radius: 0;
    background-color: transparent;
    background-image: none;
    box-shadow: none;
    outline: none;
    color: alpha(currentColor, 0.88);
    font-weight: 400;
}
button.sidebar-btn.mui-nav-row.sidebar-btn-active,
button.sidebar-btn.mui-nav-row.sidebar-btn-active:hover {
    color: @accent_bg_color;
    font-weight: 600;
}
button.sidebar-btn.mui-nav-row image.malus-sidebar-icon {
    color: @accent_bg_color;
}
button.sidebar-btn.mui-nav-row:disabled {
    opacity: 0.48;
}
";

fn install_nav_row_css() {
    thread_local! {
        static INSTALLED: Cell<bool> = const { Cell::new(false) };
    }
    if INSTALLED.with(|i| i.replace(true)) {
        return;
    }
    let Some(display) = gtk4::gdk::Display::default() else { return };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(NAV_ROW_CSS);
    gtk4::style_context_add_provider_for_display(&display, &provider, gtk4::STYLE_PROVIDER_PRIORITY_USER + 4);
}

/// Fondo squircle de una fila de la barra lateral: la elegida, en acento al 16 % (22 % con el
/// ratón encima) con filo de acento al 28 %; las demás, primer plano al 5,5 % con el ratón
/// encima. Los mismos colores que las filas de Branches, y el radio squircle de fila elegida, que se
/// ve como sus 9 px circulares (con 9 de squircle las esquinas salen casi rectas).
fn paint_nav_row(area: &DrawingArea, btn: &Button, cr: &gtk4::cairo::Context, w: f64, h: f64) {
    use crate::shape;
    use crate::tokens::radius;
    if w <= 2.0 || h <= 2.0 {
        return;
    }
    let flags = btn.state_flags();
    let hover = flags.contains(gtk4::StateFlags::PRELIGHT);
    if btn.has_css_class("sidebar-btn-active") {
        let accent = crate::paint::theme_accent(area);
        shape::squircle(cr, 0.0, 0.0, w, h, radius::ROW);
        shape::fill(cr, accent.with_alpha(if hover { 0.22 } else { 0.16 }));
        shape::hairline(cr, 0.0, 0.0, w, h, radius::ROW, accent.with_alpha(0.28));
    } else if hover {
        let fg = crate::paint::foreground(area);
        shape::squircle(cr, 0.0, 0.0, w, h, radius::ROW);
        shape::fill(cr, fg.with_alpha(0.055));
    }
    if flags.contains(gtk4::StateFlags::FOCUS_VISIBLE) {
        shape::focus_ring(cr, 0.0, 0.0, w, h, radius::ROW, shape::FOCUS_RING_WIDTH, crate::paint::theme_accent(area));
    }
}

/// Fondo squircle del buscador de la barra lateral. Devuelve la cápsula y su área de dibujo
/// (para redibujarla si cambian el tema o el acento).
pub fn search_shell(entry: &SearchEntry) -> (Overlay, DrawingArea) {
    let shell = Overlay::builder()
        .height_request(SEARCH_HEIGHT)
        .valign(Align::Center)
        .hexpand(true)
        .css_classes(["sidebar-search-shell"])
        .build();
    let bg = DrawingArea::builder().hexpand(true).vexpand(true).can_target(false).build();
    let focus = gtk4::EventControllerFocus::new();
    let focus_state = focus.clone();
    {
        let bg = bg.clone();
        focus.connect_enter(move |_| bg.queue_draw());
    }
    {
        let bg = bg.clone();
        focus.connect_leave(move |_| bg.queue_draw());
    }
    entry.add_controller(focus);
    if let Some(settings) = gtk4::Settings::default() {
        let bg_w = bg.downgrade();
        settings.connect_notify_local(None, move |_, _| {
            if let Some(bg) = bg_w.upgrade() {
                bg.queue_draw();
            }
        });
    }
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let dark = crate::glass::widget_is_dark(area);
        let focused = focus_state.contains_focus();
        if cr.save().is_ok() {
            crate::icon_selection::squircle_path_4corners(cr, 0.0, 0.0, w, h, SEARCH_RADIUS, true, true, true, true);
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, if focused { 0.11 } else { 0.08 });
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, if focused { 0.075 } else { 0.055 });
            }
            let _ = cr.fill();
            let _ = cr.restore();
        }
        crate::glass::paint_glass_input_outline(cr, w, h, SEARCH_RADIUS, dark, focused);
    });
    shell.set_child(Some(&bg));
    shell.add_overlay(entry);
    shell.set_measure_overlay(entry, true);
    (shell, bg)
}

/// Título de grupo de Branches: texto gris y chevrón que aparece al pasar el puntero y se queda
/// girado con el grupo plegado. Devuelve el título, el chevrón y su ángulo.
pub fn section_header(title: &str) -> (GtkBox, DrawingArea, Rc<Cell<f64>>) {
    let label = Label::builder()
        .label(title)
        .halign(Align::Start)
        .hexpand(true)
        .css_classes(["branches-sidebar-section-title"])
        .build();
    let angle = Rc::new(Cell::new(0.0_f64));
    let chevron = DrawingArea::builder()
        .content_width(16)
        .content_height(16)
        .halign(Align::End)
        .valign(Align::Center)
        .css_classes(["branches-sidebar-section-chevron"])
        .build();
    {
        let angle = angle.clone();
        chevron.set_draw_func(move |area, cr, w, h| {
            let col = area.color();
            let _ = cr.save();
            cr.translate(w as f64 * 0.5, h as f64 * 0.5);
            cr.rotate(angle.get());
            cr.set_source_rgba(col.red() as f64, col.green() as f64, col.blue() as f64, col.alpha() as f64);
            cr.set_line_width(1.35);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            cr.set_line_join(gtk4::cairo::LineJoin::Round);
            cr.move_to(-3.5, -1.6);
            cr.line_to(0.0, 1.9);
            cr.line_to(3.5, -1.6);
            let _ = cr.stroke();
            let _ = cr.restore();
        });
    }
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .hexpand(true)
        .css_classes(["malus-sw-section-header"])
        .build();
    header.append(&label);
    header.append(&chevron);
    let motion = gtk4::EventControllerMotion::new();
    {
        let h = header.downgrade();
        motion.connect_enter(move |_, _, _| {
            if let Some(h) = h.upgrade() {
                h.add_css_class("hovered");
            }
        });
        let h = header.downgrade();
        motion.connect_leave(move |_| {
            if let Some(h) = h.upgrade() {
                h.remove_css_class("hovered");
            }
        });
    }
    header.add_controller(motion);
    (header, chevron, angle)
}

// ============================================================================
// SplitBox: el contenido ocupa todo el ancho y la barra lateral flota encima, a la izquierda.
// ============================================================================

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SplitBox {
        pub content: RefCell<Option<glib::WeakRef<gtk4::Widget>>>,
        pub sidebar: RefCell<Option<glib::WeakRef<gtk4::Widget>>>,
        pub sidebar_width: Cell<i32>,
        /// Si devuelve `true`, el contenido bajo la barra lateral se dibuja desenfocado.
        pub bleed: RefCell<Option<Box<dyn Fn() -> bool>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SplitBox {
        const NAME: &'static str = "MalusSidebarSplitBox";
        type Type = super::SplitBox;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for SplitBox {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for SplitBox {
        fn measure(&self, orientation: Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let sw = self.sidebar_width.get();
            let (c_min, c_nat) = self
                .content
                .borrow()
                .as_ref()
                .and_then(|r| r.upgrade())
                .map(|c| {
                    let (mn, nt, _, _) = c.measure(orientation, for_size);
                    (mn, nt)
                })
                .unwrap_or((0, 0));
            if let Some(sidebar) = self.sidebar.borrow().as_ref().and_then(|r| r.upgrade()) {
                let sidebar_for = match orientation {
                    Orientation::Vertical => sw,
                    _ => for_size,
                };
                let _ = sidebar.measure(orientation, sidebar_for);
            }
            match orientation {
                Orientation::Horizontal => (c_min.max(sw), c_nat.max(sw), -1, -1),
                _ => (c_min.max(200), c_nat.max(200), -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let sw = self.sidebar_width.get().min(width.max(0));
            if let Some(content) = self.content.borrow().as_ref().and_then(|r| r.upgrade()) {
                content.allocate(width.max(0), height.max(0), baseline, None);
            }
            if let Some(sidebar) = self.sidebar.borrow().as_ref().and_then(|r| r.upgrade()) {
                sidebar.allocate(sw, height.max(0), baseline, None);
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width() as f32, obj.height() as f32);
            if w <= 1.0 || h <= 1.0 {
                return;
            }
            let sw = (self.sidebar_width.get() as f32).min(w);
            let bleed = self.bleed.borrow().as_ref().is_some_and(|f| f());
            if let Some(content) = self.content.borrow().as_ref().and_then(|r| r.upgrade()) {
                let content_snap = gtk4::Snapshot::new();
                obj.snapshot_child(&content, &content_snap);
                if let Some(node) = content_snap.to_node() {
                    // Derecha: nítida. Izquierda: solo desenfocada, y solo si la página sangra.
                    if w > sw {
                        snapshot.push_clip(&gtk4::graphene::Rect::new(sw, 0.0, w - sw, h));
                        snapshot.append_node(&node);
                        snapshot.pop();
                    }
                    if bleed && sw > 0.0 {
                        let left = gtk4::graphene::Rect::new(0.0, 0.0, sw, h);
                        snapshot.push_clip(&left);
                        snapshot.push_blur(32.0);
                        snapshot.push_clip(&left);
                        snapshot.append_node(&node);
                        snapshot.pop();
                        snapshot.pop();
                        snapshot.pop();
                    }
                }
            }
            if let Some(sidebar) = self.sidebar.borrow().as_ref().and_then(|r| r.upgrade()) {
                obj.snapshot_child(&sidebar, snapshot);
            }
        }
    }
}

glib::wrapper! {
    /// Contenido a todo el ancho con la barra lateral de cristal flotando a la izquierda.
    pub struct SplitBox(ObjectSubclass<imp::SplitBox>)
        @extends gtk4::Widget;
}

impl SplitBox {
    pub fn new(
        content: &impl IsA<gtk4::Widget>,
        sidebar: &impl IsA<gtk4::Widget>,
        sidebar_width: i32,
    ) -> Self {
        let obj: Self = glib::Object::new();
        obj.set_hexpand(true);
        obj.set_vexpand(true);
        content.set_parent(&obj);
        sidebar.set_parent(&obj);
        *obj.imp().content.borrow_mut() = Some(content.as_ref().downgrade());
        *obj.imp().sidebar.borrow_mut() = Some(sidebar.as_ref().downgrade());
        obj.imp().sidebar_width.set(sidebar_width);
        obj
    }

    /// Decide en cada fotograma si el contenido se ve desenfocado bajo la barra lateral.
    pub fn set_bleed_check<F: Fn() -> bool + 'static>(&self, f: F) {
        *self.imp().bleed.borrow_mut() = Some(Box::new(f));
    }
}

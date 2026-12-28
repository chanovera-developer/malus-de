//! La galería de «Editar widgets»: una hoja que sube desde el borde de abajo con todos los widgets. Un clic
//! añade el widget al final del centro de notificaciones, o al escritorio si se abrió desde él;
//! arrastrándolo se elige dónde.
//!
//! El cristal, la subida y el fundido al arrastrar los hace el compositor (`widget_sheet.rs`).

use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{
    gdk, glib, Align, Application, Box as GtkBox, Button, DragSource, DrawingArea, EventControllerKey, Fixed, Label,
    Orientation, Overlay, PolicyType, ScrolledWindow, SearchEntry, Window,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{send_ipc_message, GlassRegion, IpcMessage, WIDGET_GALLERY_CLOSE_MS};
use malus_de_common::widgets::{WidgetApp, WidgetItem, WidgetKind, WidgetSize};
use malus_de_ui::frosted_header::{FrostedHeaderKind, FrostedHeaderOverlay};
use malus_de_ui::gallery::{accent_button, row_back, search_face};
use malus_de_ui::shape::squircle;
use malus_de_widgets::cities::plain;
use malus_de_widgets::draw::Pen;
use malus_de_widgets::paint::{is_glass, outline};
use malus_de_widgets::{view, WidgetView};

use crate::center::{set_carried, widget_glass, Carried, Center, VIEW_WIDTH};
use crate::stage::Rect;
use crate::{desktop, widget_store};

const WIDTH: i32 = 1027;
const HEIGHT: i32 = 530;
/// Lo que se deja libre a los lados, y la parte de la pantalla que ocupa como mucho.
const SIDE_ROOM: i32 = 36;
const MAX_PART: f64 = 0.62;
const SIDEBAR: i32 = 240;
const FOOTER: i32 = 62;
const INSET: i32 = 20;
const FIELD: i32 = 30;
const FIELD_RADIUS: f64 = 12.0;
const ROW: i32 = 40;
/// Desde el divisor hasta los títulos.
const MARGIN: i32 = 28;
/// Escalas de las muestras: el mosaico de sugerencias, y las pequeñas y medianas o las grandes de una sección.
const MOSAIC: f64 = 0.69;
const SMALL: f64 = 0.62;
const LARGE: f64 = 0.565;
/// Lo que asoma el «+» de la esquina.
const BADGE_OUT: i32 = 6;
const BADGE: i32 = 20;
/// Lo que tarda la muestra en crecer a su tamaño al cogerla.
const LIFT: Duration = Duration::from_millis(180);
/// Lo que se queda al soltarla, hasta que el widget se pinta en la barra.
const DROPPED: Duration = Duration::from_millis(60);
const FADE: f32 = 26.0;
/// Fondo de los widgets de cristal, que aquí no lo tienen debajo.
const GLASS_TINT: f64 = 0.62;

use WidgetKind as K;
use WidgetSize::{Medium as M, Small as S};

/// El mosaico: seis columnas por dos filas.
const SUGGESTED: [(K, WidgetSize, u8, u8); 9] = [
    (K::ClockOne, S, 0, 0),
    (K::Month, S, 1, 0),
    (K::UpNext, M, 2, 0),
    (K::Battery, S, 4, 0),
    (K::Performance, S, 5, 0),
    (K::Forecast, M, 0, 1),
    (K::RecentFiles, S, 2, 1),
    (K::Tips, S, 3, 1),
    (K::NowPlaying, M, 4, 1),
];

thread_local! {
    /// Se ha abierto desde el escritorio: un clic añade a él.
    static TO_DESKTOP: Cell<bool> = const { Cell::new(false) };
    static GALLERY: RefCell<Option<Rc<Gallery>>> = const { RefCell::new(None) };
}

struct Gallery {
    window: Window,
    root: GtkBox,
    center: Weak<Center>,
    search: SearchEntry,
    content: GtkBox,
    scroll: ScrolledWindow,
    /// `None` = todas las apps.
    selected: Cell<Option<WidgetApp>>,
    rows: RefCell<Vec<(Option<WidgetApp>, Button)>>,
    /// Lo que se está enseñando: app, búsqueda, si va el consejo y el ancho.
    shown: RefCell<Option<(Option<WidgetApp>, String, bool, i32)>>,
    width: Cell<i32>,
    closing: RefCell<Option<glib::SourceId>>,
    hint: Label,
    done: Rc<dyn Fn()>,
}

fn is_dark() -> bool {
    malus_de_common::config::is_dark_mode_active()
}

/// Enseña la galería en la pantalla del centro de notificaciones. `done` = «OK» o Escape.
pub fn show(app: &Application, center: &Rc<Center>, done: impl Fn() + 'static) {
    let gallery = GALLERY.with(|g| g.borrow_mut().get_or_insert_with(|| Gallery::new(app, center, Rc::new(done))).clone());
    gallery.show(center);
}

pub fn hide() {
    if let Some(g) = GALLERY.with(|g| g.borrow().clone()) {
        g.hide();
    }
}

/// Lo que se elija con un clic va al escritorio, y no al centro de notificaciones.
pub fn set_to_desktop(on: bool) {
    TO_DESKTOP.set(on);
}

/// Al cambiar el tema o el idioma, se vuelve a montar la próxima vez.
pub fn forget() {
    let old = GALLERY.with(|g| g.borrow_mut().take_if(|g| !g.window.is_visible()));
    if let Some(g) = old {
        g.window.destroy();
    }
}

pub fn sync_theme(dark: bool) {
    if let Some(g) = GALLERY.with(|g| g.borrow().clone()) {
        g.sync_theme(dark);
    }
}

/// Ancho, alto y margen izquierdo en una pantalla: centrada en lo que deja libre el centro de notificaciones.
fn placement(screen: (i32, i32)) -> (i32, i32, i32) {
    let free = screen.0 - VIEW_WIDTH;
    let w = (free - SIDE_ROOM).clamp(720, WIDTH);
    let h = ((f64::from(screen.1) * MAX_PART) as i32).clamp(360, HEIGHT);
    (w, h, ((free - w) / 2).max(0))
}

/// Los widgets de cada app, por orden alfabético y cada uno en todos sus tamaños.
fn sections(selected: Option<WidgetApp>, query: &str) -> Vec<(WidgetApp, Vec<(WidgetKind, WidgetSize)>)> {
    let query = plain(query.trim());
    let mut apps: Vec<WidgetApp> = WidgetApp::ALL.to_vec();
    apps.sort_by_key(|a| plain(a.display_name()));
    // Buscar mira en todas, esté elegida la que esté.
    apps.retain(|a| !query.is_empty() || selected.is_none_or(|s| s == *a));
    apps.into_iter()
        .filter_map(|app| {
            let whole = plain(app.display_name()).contains(&query);
            let kinds: Vec<_> = WidgetKind::ALL
                .iter()
                .filter(|k| k.app() == app && (whole || plain(k.display_name()).contains(&query)))
                .flat_map(|k| k.sizes().iter().map(|s| (*k, *s)))
                .collect();
            (!kinds.is_empty()).then_some((app, kinds))
        })
        .collect()
}

impl Gallery {
    fn new(app: &Application, center: &Rc<Center>, done: Rc<dyn Fn()>) -> Rc<Self> {
        let window = Window::builder()
            .application(app)
            .title(t("widgets.window_title"))
            .decorated(false)
            .resizable(false)
            .css_classes(["wg-window"])
            .build();
        if gtk4_layer_shell::is_supported() {
            window.init_layer_shell();
            window.set_layer(Layer::Overlay);
            window.set_namespace("malus-widget-gallery");
            window.set_keyboard_mode(KeyboardMode::OnDemand);
            window.set_anchor(Edge::Bottom, true);
            window.set_anchor(Edge::Left, true);
            // Por encima del Dock, que se queda detrás del cristal.
            window.set_exclusive_zone(-1);
        }

        let search = SearchEntry::builder()
            .placeholder_text(t("widgets.search"))
            .css_classes(["wg-search"])
            .width_chars(10)
            .max_width_chars(16)
            .height_request(FIELD)
            .hexpand(true)
            .build();
        let field = Overlay::builder()
            .margin_top(INSET)
            .margin_start(INSET)
            .margin_end(INSET)
            .margin_bottom(12)
            .vexpand(false)
            .build();
        field.set_child(Some(&search_face(&search, FIELD_RADIUS)));
        field.add_overlay(&search);
        field.set_measure_overlay(&search, true);

        let list = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .valign(Align::Start)
            .margin_start(14)
            .margin_end(14)
            .margin_bottom(12)
            .build();
        let sidebar_scroll = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).child(&list).vexpand(true).build();
        let sidebar = FrostedHeaderOverlay::new(&sidebar_scroll, &field, 24.0, 4.0, FrostedHeaderKind::GlassSidebar);
        let rows_box = list.clone();
        sidebar.connect_header_height_changed(move |h| {
            if h > 0 && rows_box.margin_top() != h {
                rows_box.set_margin_top(h);
            }
        });
        sidebar.add_backdrop(&field, FIELD_RADIUS as f32 * 0.52);
        sidebar.set_clear_top(true);
        sidebar.set_bottom_fade(FADE);
        sidebar.set_hexpand(false);
        sidebar.set_size_request(SIDEBAR, -1);

        let content = GtkBox::builder().orientation(Orientation::Vertical).valign(Align::Start).build();
        let scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .child(&content)
            .hexpand(true)
            .vexpand(true)
            .build();
        let edge = GtkBox::builder().height_request(24).can_target(false).build();
        let main = FrostedHeaderOverlay::new(&scroll, &edge, 24.0, 4.0, FrostedHeaderKind::GlassSidebar);
        main.set_bottom_fade(FADE);
        main.set_clear_top(true);

        let columns = GtkBox::builder().vexpand(true).build();
        columns.append(&sidebar);
        columns.append(&main);

        let ok = Label::builder().label(t("widgets.done")).css_classes(["wg-done-label"]).height_request(28).build();
        let ok_button = Button::builder()
            .child(&ok)
            .css_classes(["wg-done"])
            .has_frame(false)
            .valign(Align::Center)
            .build();
        accent_button(&ok_button, 11.0, 24);
        let footer = GtkBox::builder().height_request(FOOTER).margin_start(INSET).margin_end(INSET).vexpand(false).build();
        let hint = Label::builder()
            .css_classes(["wg-hint"])
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        footer.append(&hint);
        footer.append(&ok_button);
        let root = GtkBox::builder().orientation(Orientation::Vertical).build();
        root.append(&columns);
        root.append(&footer);

        // Los dos divisores; todo lo demás del fondo lo pone el compositor.
        let lines = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
        lines.set_draw_func(|_, cr, w, h| {
            let (w, foot) = (f64::from(w), f64::from(h - FOOTER));
            let ink = f64::from(u8::from(is_dark()));
            cr.set_source_rgba(ink, ink, ink, 0.13);
            cr.rectangle(f64::from(SIDEBAR), 0.0, 1.0, foot);
            cr.rectangle(0.0, foot, w, 1.0);
            let _ = cr.fill();
        });
        let layers = Overlay::new();
        layers.set_child(Some(&lines));
        layers.add_overlay(&root);
        layers.set_measure_overlay(&root, true);
        window.set_child(Some(&layers));

        let this = Rc::new(Self {
            window: window.clone(),
            root,
            center: Rc::downgrade(center),
            search: search.clone(),
            content,
            scroll,
            selected: Cell::new(None),
            rows: RefCell::default(),
            shown: RefCell::default(),
            width: Cell::new(WIDTH),
            closing: RefCell::default(),
            hint,
            done: done.clone(),
        });
        this.fill_sidebar(&list);
        this.sync_theme(is_dark());

        ok_button.connect_clicked(move |_| done());
        let weak = Rc::downgrade(&this);
        search.connect_search_changed(move |_| {
            if let Some(g) = weak.upgrade() {
                g.refresh();
            }
        });
        // En captura: el buscador se quedaría con Escape. Con algo escrito, primero lo borra.
        let keys = EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(&this);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(g) = weak.upgrade().filter(|_| key == gdk::Key::Escape) else { return glib::Propagation::Proceed };
            if g.search.text().is_empty() {
                (g.done)();
            } else {
                g.search.set_text("");
            }
            glib::Propagation::Stop
        });
        window.add_controller(keys);
        this
    }

    fn sync_theme(&self, dark: bool) {
        if dark {
            self.window.add_css_class("dark");
        } else {
            self.window.remove_css_class("dark");
        }
    }

    fn show(self: &Rc<Self>, center: &Rc<Center>) {
        if let Some(timer) = self.closing.take() {
            timer.remove();
        }
        let monitor = center.window.surface().and_then(|s| gdk::Display::default()?.monitor_at_surface(&s));
        // Recién abierto aún no está en ninguna: el compositor pondrá las dos ventanas en la misma.
        let first = || gdk::Display::default()?.monitors().item(0).and_downcast::<gdk::Monitor>();
        let geometry = monitor.clone().or_else(first).map(|m| m.geometry());
        let screen = geometry.map_or((1536, 864), |g| (g.width(), g.height()));
        let (w, h, left) = placement(screen);
        if !self.window.is_visible() {
            self.root.set_size_request(w, h);
            self.window.set_default_size(w, h);
            self.width.set(w);
            if gtk4_layer_shell::is_supported() {
                self.window.set_margin(Edge::Left, left);
                if let Some(monitor) = &monitor {
                    self.window.set_monitor(monitor);
                }
            }
            self.scroll.vadjustment().set_value(0.0);
            self.search.set_text("");
            self.select(None);
        }
        self.hint.set_label(t(if TO_DESKTOP.get() { "widgets.footer_hint_desktop" } else { "widgets.footer_hint" }));
        self.refresh();
        let _ = send_ipc_message(&IpcMessage::WidgetGalleryShown { shown: true });
        self.window.present();
        self.search.grab_focus();
    }

    fn hide(self: &Rc<Self>) {
        if !self.window.is_visible() || self.closing.borrow().is_some() {
            return;
        }
        set_carried(None);
        let _ = send_ipc_message(&IpcMessage::WidgetGalleryShown { shown: false });
        // Un par de fotogramas de más: hasta que se oculta, el compositor la mantiene fuera de la vista.
        let wait = Duration::from_millis(WIDGET_GALLERY_CLOSE_MS + 30);
        let weak = Rc::downgrade(self);
        *self.closing.borrow_mut() = Some(glib::timeout_add_local_once(wait, move || {
            if let Some(g) = weak.upgrade() {
                g.closing.take();
                g.window.set_visible(false);
            }
        }));
    }

    fn fill_sidebar(self: &Rc<Self>, list: &GtkBox) {
        let mut apps: Vec<WidgetApp> = WidgetApp::ALL.to_vec();
        apps.sort_by_key(|a| plain(a.display_name()));
        for app in std::iter::once(None).chain(apps.into_iter().map(Some)) {
            let row = app_row(app);
            let weak = Rc::downgrade(self);
            row.connect_clicked(move |_| {
                if let Some(g) = weak.upgrade() {
                    g.select(app);
                    g.refresh();
                }
            });
            list.append(&row);
            self.rows.borrow_mut().push((app, row));
        }
    }

    fn select(&self, app: Option<WidgetApp>) {
        self.selected.set(app);
        for (other, row) in self.rows.borrow().iter() {
            if *other == app {
                row.add_css_class("selected");
            } else {
                row.remove_css_class("selected");
            }
        }
    }

    /// Vuelve a montar lo de la derecha si ha cambiado lo que hay que enseñar.
    fn refresh(self: &Rc<Self>) {
        let hint = self.center.upgrade().is_some() && !widget_store::read(|cfg| cfg.tip_hidden);
        let wanted = (self.selected.get(), self.search.text().to_string(), hint, self.width.get());
        if self.shown.borrow().as_ref() == Some(&wanted) {
            return;
        }
        while let Some(child) = self.content.first_child() {
            self.content.remove(&child);
        }
        self.scroll.vadjustment().set_value(0.0);
        let everything = wanted.0.is_none() && wanted.1.trim().is_empty();
        if everything {
            if hint {
                self.content.append(&self.banner());
            }
            self.content.append(&section_title(t("widgets.suggestions"), if hint { 14 } else { 22 }));
            self.content.append(&self.mosaic());
        }
        let found = sections(wanted.0, &wanted.1);
        for (i, (app, kinds)) in found.iter().enumerate() {
            if i > 0 || everything {
                let line = GtkBox::builder().css_classes(["wg-line"]).height_request(1).margin_start(MARGIN - 6).margin_end(18).build();
                self.content.append(&line);
            }
            self.content.append(&section_title(app.display_name(), if i > 0 || everything { 12 } else { 22 }));
            self.content.append(&self.section(kinds));
        }
        if found.is_empty() {
            let none = Label::builder().label(t("widgets.empty_search")).css_classes(["wg-about"]).margin_top(120).build();
            self.content.append(&none);
        }
        *self.shown.borrow_mut() = Some(wanted);
    }

    /// Tres por fila (o las que quepan), centradas en su columna y a la misma altura.
    fn section(self: &Rc<Self>, kinds: &[(WidgetKind, WidgetSize)]) -> GtkBox {
        let room = self.width.get() - SIDEBAR;
        let columns = (room / 240).max(1);
        let column = room / columns;
        let out = GtkBox::builder().orientation(Orientation::Vertical).margin_bottom(14).build();
        for row in kinds.chunks(columns as usize) {
            let scale = |size: WidgetSize| if size == WidgetSize::Large { LARGE } else { SMALL };
            let tallest = row.iter().map(|(_, s)| s.pixels().1 * scale(*s)).fold(0.0, f64::max).ceil() as i32;
            let line = GtkBox::builder().margin_bottom(22).build();
            for (kind, size) in row {
                let stand = GtkBox::builder().height_request(tallest + 2 * BADGE_OUT).halign(Align::Center).build();
                let card = self.card(*kind, *size, scale(*size));
                card.set_valign(Align::Center);
                card.set_vexpand(true);
                stand.append(&card);
                let cell = GtkBox::builder().orientation(Orientation::Vertical).width_request(column).valign(Align::Start).build();
                cell.append(&stand);
                let label = |text: &str, class: &str| {
                    Label::builder()
                        .label(text)
                        .css_classes([class])
                        .wrap(true)
                        .justify(gtk4::Justification::Center)
                        .width_request(200)
                        .max_width_chars(1)
                        .halign(Align::Center)
                        .build()
                };
                let name = label(kind.display_name(), "wg-name");
                name.set_margin_top(20);
                cell.append(&name);
                cell.append(&label(kind.description(), "wg-about"));
                line.append(&cell);
            }
            out.append(&line);
        }
        out
    }

    fn mosaic(self: &Rc<Self>) -> Fixed {
        let (side, _) = S.pixels();
        let whole = side * 6.0 + WidgetSize::GAP * 5.0;
        let scale = (f64::from(self.width.get() - SIDEBAR - MARGIN - 20) / whole).min(MOSAIC);
        let fixed = Fixed::builder().margin_start(MARGIN - BADGE_OUT).margin_top(12).margin_bottom(22).build();
        let step = (side + WidgetSize::GAP) * scale;
        for (kind, size, col, row) in SUGGESTED {
            fixed.put(&self.card(kind, size, scale), (f64::from(col) * step).round(), (f64::from(row) * step).round());
        }
        fixed
    }

    /// La muestra de un widget, con su «+» al pasar el ratón: se pulsa o se arrastra.
    fn card(self: &Rc<Self>, kind: WidgetKind, size: WidgetSize, scale: f64) -> Overlay {
        let item = WidgetItem::new(kind, size);
        let sample = WidgetView::new(item.clone(), true, scale);
        let layers = Overlay::new();
        layers.set_child(Some(sample.widget()));
        if is_glass(kind) {
            // Debajo va el fondo oscuro, como en macOS: el cristal lo tienen al cogerlos y ya puestos.
            let back = DrawingArea::builder().can_target(false).build();
            back.set_draw_func(move |_, cr, _, _| tint(cr, size, scale));
            layers.set_child(Some(&back));
            layers.add_overlay(sample.widget());
            layers.set_measure_overlay(sample.widget(), true);
        }
        let name = tf("widgets.card_tooltip", &[("name", kind.display_name()), ("size", size.display_name())]);
        let button = Button::builder()
            .child(&layers)
            .css_classes(["wg-card"])
            .has_frame(false)
            .focus_on_click(false)
            .tooltip_text(&name)
            .halign(Align::Center)
            .valign(Align::Center)
            .margin_top(BADGE_OUT)
            .margin_bottom(BADGE_OUT)
            .margin_start(BADGE_OUT)
            .margin_end(BADGE_OUT)
            .build();
        button.update_property(&[gtk4::accessible::Property::Label(&name)]);
        let badge = plus_badge();
        let stand = Overlay::builder().halign(Align::Center).valign(Align::Center).build();
        stand.set_child(Some(&button));
        stand.add_overlay(&badge);
        button.connect_state_flags_changed(move |b, _| {
            badge.set_visible(b.state_flags().intersects(gtk4::StateFlags::PRELIGHT | gtk4::StateFlags::FOCUS_VISIBLE));
        });
        let weak = self.center.clone();
        button.connect_clicked(move |_| {
            // Vive lo que el botón: solo la suya la mantiene al día.
            let _ = &sample;
            if let Some(c) = weak.upgrade() {
                let monitor = c.on_monitor().map(|m| m.0);
                if !TO_DESKTOP.get() || !desktop::add_widget(monitor.as_ref(), kind, size) {
                    c.add_widget(kind, size);
                }
            }
        });
        button.add_controller(drag_source(item, scale));
        stand
    }

    /// El consejo de arriba, que se puede quitar.
    fn banner(self: &Rc<Self>) -> Overlay {
        let text = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).hexpand(true).valign(Align::Center).build();
        for (key, class) in [("widgets.banner_title", "wg-banner-title"), ("widgets.banner_body", "wg-banner-body")] {
            text.append(
                &Label::builder()
                    .label(t(key))
                    .css_classes([class])
                    .wrap(true)
                    .width_request(320)
                    .max_width_chars(1)
                    .hexpand(true)
                    .xalign(0.0)
                    .build(),
            );
        }
        let content = GtkBox::builder().spacing(24).margin_top(20).margin_bottom(20).margin_start(32).margin_end(40).build();
        content.append(&text);
        content.append(&picture());
        let back = DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
        back.set_draw_func(|_, cr, w, h| {
            squircle(cr, 0.0, 0.0, f64::from(w), f64::from(h), 24.0);
            let (ink, alpha) = if is_dark() { (1.0, 0.05) } else { (0.0, 0.055) };
            cr.set_source_rgba(ink, ink, ink, alpha);
            let _ = cr.fill();
        });
        let cross = DrawingArea::builder().content_width(18).content_height(18).build();
        cross.set_draw_func(|_, cr, _, _| {
            let ink = f64::from(u8::from(is_dark()));
            cr.set_source_rgba(ink, ink, ink, 0.6);
            cr.set_line_width(1.3);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            for (a, b) in [((5.5, 5.5), (12.5, 12.5)), ((12.5, 5.5), (5.5, 12.5))] {
                cr.move_to(a.0, a.1);
                cr.line_to(b.0, b.1);
            }
            let _ = cr.stroke();
        });
        let close = Button::builder()
            .child(&cross)
            .css_classes(["wg-card"])
            .has_frame(false)
            .halign(Align::End)
            .valign(Align::Start)
            .margin_top(8)
            .margin_end(8)
            .tooltip_text(t("widgets.banner_close"))
            .build();
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            // Se va el propio botón: fuera de su aviso de clic.
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                let Some(g) = weak.upgrade() else { return };
                widget_store::change(|cfg| cfg.tip_hidden = true);
                g.refresh();
            });
        });
        let banner = Overlay::builder().margin_top(INSET).margin_start(INSET).margin_end(INSET).build();
        banner.set_child(Some(&back));
        banner.add_overlay(&content);
        banner.set_measure_overlay(&content, true);
        banner.add_overlay(&close);
        banner
    }
}

fn section_title(text: &str, top: i32) -> Label {
    Label::builder()
        .label(text)
        .css_classes(["wg-section"])
        .xalign(0.0)
        .margin_start(MARGIN)
        .margin_top(top)
        .margin_bottom(6)
        .build()
}

/// Fondo oscuro de un widget de cristal a escala `k`.
fn tint(cr: &gtk4::cairo::Context, size: WidgetSize, k: f64) {
    let (w, h) = size.pixels();
    let _ = cr.save();
    cr.scale(k, k);
    outline(cr, 0.0, 0.0, w, h);
    cr.set_source_rgba(0.09, 0.09, 0.10, GLASS_TINT);
    let _ = cr.fill();
    let _ = cr.restore();
}

/// Un escritorio en miniatura con tres widgets a la derecha.
fn picture() -> DrawingArea {
    let area = DrawingArea::builder().content_width(204).content_height(118).valign(Align::Center).can_target(false).build();
    area.set_draw_func(|area, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        squircle(cr, 0.0, 0.0, w, h, 18.0);
        cr.clip();
        let sky = gtk4::cairo::LinearGradient::new(0.0, 0.0, w * 0.6, h);
        sky.add_color_stop_rgb(0.0, 0.36, 0.45, 0.62);
        sky.add_color_stop_rgb(0.6, 0.55, 0.50, 0.62);
        sky.add_color_stop_rgb(1.0, 0.72, 0.56, 0.52);
        if cr.set_source(&sky).is_ok() {
            let _ = cr.paint();
        }
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.16);
        cr.rectangle(0.0, 0.0, w, 7.0);
        let _ = cr.fill();
        let k = 0.205;
        let step = (S.pixels().0 + WidgetSize::GAP) * k;
        for (kind, size, x, y) in [(K::Month, S, 0.0, 0.0), (K::ClockOne, S, 1.0, 0.0), (K::Forecast, M, 0.0, 1.0), (K::Tips, M, 0.0, 2.0)] {
            let _ = cr.save();
            cr.translate(w - 6.0 - M.pixels().0 * k + x * step, 11.0 + y * step);
            if is_glass(kind) {
                tint(cr, size, k);
            }
            view::draw(area, cr, &WidgetItem::new(kind, size), true, k);
            let _ = cr.restore();
        }
    });
    area
}

fn plus_badge() -> DrawingArea {
    let badge = DrawingArea::builder()
        .content_width(BADGE)
        .content_height(BADGE)
        .can_target(false)
        .visible(false)
        .halign(Align::Start)
        .valign(Align::Start)
        .build();
    badge.set_draw_func(|_, cr, w, h| {
        let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        cr.arc(cx, cy, cx, 0.0, TAU);
        cr.set_source_rgb(0.20, 0.70, 0.33);
        let _ = cr.fill();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.set_line_width(1.9);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.move_to(cx - 4.4, cy);
        cr.line_to(cx + 4.4, cy);
        cr.move_to(cx, cy - 4.4);
        cr.line_to(cx, cy + 4.4);
        let _ = cr.stroke();
    });
    badge
}

pub fn aside(aside: bool) {
    let _ = send_ipc_message(&IpcMessage::WidgetGalleryAside { aside });
}

/// El cristal que el compositor pone bajo la copia que se arrastra.
fn drag_glass(region: Option<GlassRegion>) {
    let _ = send_ipc_message(&IpcMessage::SetControlCenterDragGlass { region });
}

/// Al cogerla, la muestra crece hasta su tamaño alrededor del puntero y la galería se aparta.
fn drag_source(item: WidgetItem, scale: f64) -> DragSource {
    let source = DragSource::builder().actions(gdk::DragAction::COPY).build();
    let grab = Rc::new(Cell::new((0.0, 0.0)));
    let (at, id) = (grab.clone(), item.kind.id());
    source.connect_prepare(move |_, x, y| {
        at.set((x / scale, y / scale));
        Some(gdk::ContentProvider::for_value(&id.to_value()))
    });
    source.connect_drag_begin(move |_, drag| {
        let grab = grab.get();
        set_carried(Some(Carried { kind: item.kind, size: item.size, grab }));
        let (w, h) = item.size.pixels();
        let picture = DrawingArea::builder().content_width(w as i32).content_height(h as i32).build();
        let (started, shown) = (Instant::now(), item.clone());
        let own_glass = crate::center::own_glass();
        picture.set_draw_func(move |area, cr, _, _| {
            let p = (started.elapsed().as_secs_f64() / LIFT.as_secs_f64()).min(1.0);
            let k = scale + (1.0 - scale) * (1.0 - (1.0 - p).powi(3));
            let at = (grab.0 * (1.0 - k), grab.1 * (1.0 - k));
            cr.translate(at.0, at.1);
            if is_glass(shown.kind) {
                if own_glass {
                    tint(cr, shown.size, k);
                } else {
                    drag_glass(Some(widget_glass(Rect::new(at.0, at.1, w * k, h * k), k, 1.0)));
                }
            }
            view::draw(area, cr, &shown, true, k);
        });
        picture.add_tick_callback(move |area, _| {
            area.queue_draw();
            if started.elapsed() > LIFT + Duration::from_millis(40) {
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        if let Ok(icon) = gtk4::DragIcon::for_drag(drag).downcast::<gtk4::DragIcon>() {
            icon.set_child(Some(&picture));
        }
        drag.set_hotspot(grab.0 as i32, grab.1 as i32);
        aside(true);
    });
    source.connect_drag_end(|_, _, _| {
        set_carried(None);
        aside(false);
        // La copia se queda hasta que el widget está pintado en su sitio.
        glib::timeout_add_local_once(DROPPED, || drag_glass(None));
    });
    source
}

/// Fila de la barra lateral: el icono de la app, o tres tarjetas en «Todos los widgets».
fn app_row(app: Option<WidgetApp>) -> Button {
    let icon = DrawingArea::builder().content_width(26).content_height(26).valign(Align::Center).build();
    icon.set_draw_func(move |area, cr, _, _| {
        let pen = Pen::new(cr, area, is_dark(), malus_de_ui::tokens::accent(), f64::from(area.scale_factor()));
        match app {
            Some(app) => {
                pen.icon(app.icon_name(), 0.0, 0.0, 26.0);
            }
            None => {
                let ink = f64::from(u8::from(is_dark()));
                cr.set_source_rgba(ink, ink, ink, 0.5);
                cr.set_line_width(1.3);
                for (x, y, w, h) in [(1.6, 6.0, 11.0, 6.0), (4.6, 14.6, 8.0, 6.0), (15.4, 6.6, 8.6, 13.4)] {
                    squircle(cr, x, y, w, h, 2.2);
                    let _ = cr.stroke();
                }
            }
        }
    });
    let content = GtkBox::builder().spacing(8).margin_start(7).margin_end(8).build();
    content.append(&icon);
    content.append(
        &Label::builder()
            .label(app.map_or(t("widgets.all"), WidgetApp::display_name))
            .css_classes(["wg-app"])
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build(),
    );
    let row = Button::builder().css_classes(["wg-row"]).has_frame(false).focus_on_click(false).height_request(ROW).build();
    let layers = Overlay::new();
    layers.set_child(Some(&row_back(&row, |row| row.has_css_class("selected"))));
    layers.add_overlay(&content);
    layers.set_measure_overlay(&content, true);
    row.set_child(Some(&layers));
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gallery_offers_every_widget_in_every_size_once() {
        let all: Vec<_> = sections(None, "").into_iter().flat_map(|(_, k)| k).collect();
        assert_eq!(all.len(), WidgetKind::ALL.iter().map(|k| k.sizes().len()).sum::<usize>());
        let clocks = sections(Some(WidgetApp::Clock), "");
        assert!(clocks.len() == 1 && clocks[0].1.iter().all(|(k, _)| k.app() == WidgetApp::Clock));
    }

    #[test]
    fn searching_looks_everywhere_by_app_and_by_name() {
        let by_app = sections(Some(WidgetApp::Clock), &WidgetApp::Weather.display_name().to_uppercase());
        assert_eq!(by_app[0].0, WidgetApp::Weather);
        let by_name = sections(None, WidgetKind::Battery.display_name());
        assert!(by_name.iter().flat_map(|(_, k)| k).any(|(k, _)| *k == WidgetKind::Battery));
        assert!(sections(None, "nada de esto").is_empty());
    }

    #[test]
    fn suggestions_fill_two_rows_of_six_without_overlapping() {
        let mut taken = [[false; 6]; 2];
        for (kind, size, col, row) in SUGGESTED {
            assert!(kind.sizes().contains(&size));
            for c in col..col + if size == M { 2 } else { 1 } {
                assert!(!std::mem::replace(&mut taken[row as usize][c as usize], true));
            }
        }
        assert!(taken.iter().flatten().all(|t| *t));
    }

    #[test]
    fn the_sheet_fits_beside_the_notification_center() {
        // La pantalla de la grabación.
        assert_eq!(placement((1440, 900)), (1027, 530, 18));
        let (w, h, left) = placement((1280, 720));
        assert!(left + w <= 1280 - VIEW_WIDTH && h <= 720 * 62 / 100);
    }
}

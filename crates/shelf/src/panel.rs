//! El estante flotante. Sale al agitar lo que se arrastra, junto al puntero, o con su atajo, donde se dejó;
//! se mueve por su fondo y, vacío, se va solo.

use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader};
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{
    gdk, Align, Application, Box as GtkBox, Button, DrawingArea, FlowBoxChild, GestureClick, GestureDrag, Image, Label,
    Orientation, Overlay, PolicyType, ScrolledWindow, Stack, Window,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use malus_de_common::config::{is_dark_mode_active, load_reduce_transparency, NotificationsConfig, TOP_BAR_HEIGHT};
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{
    connect_ipc_socket, send_ipc_message, GlassMaterial, GlassRegion, IpcMessage, NotificationBannerGlass, ShelfDragPhase,
};
use malus_de_common::shelf::{ShelfConfig, ShelfPlace, ShelfReveal};
use malus_de_ui::file_thumb::{forget_icons, paint_pile};
use malus_de_ui::surface::{self, Round};
use malus_de_ui::tokens::{accent, radius, Rgba};
use malus_de_ui::{bubble, glass, monitors, paint, shape};

use crate::bar::{self, action_bar};
use crate::drag;
use crate::grid::Grid;
use crate::hub::hub;

/// Lo que mide plegado, y el lado de su montón.
const WIDTH: i32 = 196;
const PILE: i32 = 148;
const PADDING: i32 = 10;
/// Alto máximo de la cuadrícula.
const GRID_HEIGHT: i32 = 318;
/// Lo que se separa del puntero al salir y de los bordes de la pantalla.
const FROM_POINTER: i32 = 30;
const MARGIN: i32 = 8;
/// Lo que tarda en aparecer o irse (s).
const FADE: f64 = 0.14;
/// Lo que se mueve el puntero antes de que el estante lo siga.
const LIFT: f64 = 4.0;
/// Cada cuánto se mira si ha empezado otro día.
const DAY_CHECK: u32 = 900;

struct Panel {
    window: Window,
    back: DrawingArea,
    title: Label,
    toggle: Image,
    stack: Stack,
    pile: DrawingArea,
    empty: GtkBox,
    notice: Label,
    monitor: RefCell<Option<gdk::Monitor>>,
    /// Su esquina, en px de la pantalla.
    at: Cell<(i32, i32)>,
    /// Quiere verse, y cuánto se ve ya.
    open: Cell<bool>,
    shown: Cell<f64>,
    fading: Cell<bool>,
    /// Lo ha sacado un arrastre: si al acabar sigue vacío, se va.
    by_drag: Cell<bool>,
    had_items: Cell<bool>,
    hover: Cell<bool>,
    /// Por dónde se ha cogido para moverlo.
    grab: Cell<Option<(f64, f64)>>,
    pointer: RefCell<Option<(String, f64, f64)>>,
    /// El compositor puede dibujar el cristal.
    glass_ready: Cell<bool>,
    sent: RefCell<Option<NotificationBannerGlass>>,
}

pub(crate) fn ensure_css() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    let Some(display) = gdk::Display::default().filter(|_| !DONE.replace(true)) else { return };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(include_str!("panel.css"));
    gtk4::style_context_add_provider_for_display(&display, &provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
}

/// Pone el estante en el shell: escucha al compositor y se crea la primera vez que hace falta.
pub fn attach(app: &Application) {
    let (tx, rx) = async_channel::unbounded();
    let listen = move || loop {
        if let Ok(stream) = connect_ipc_socket() {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let Ok(message) = serde_json::from_str::<IpcMessage>(&line) else { continue };
                let ours = matches!(
                    message,
                    IpcMessage::ToggleShelf
                        | IpcMessage::ShelfDrag { .. }
                        | IpcMessage::ShelfPointer { .. }
                        | IpcMessage::BackdropLuminance { .. }
                        | IpcMessage::ThemeChanged { .. }
                );
                if ours && tx.send_blocking(message).is_err() {
                    return;
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    };
    if let Err(err) = std::thread::Builder::new().name("malus-shelf-ipc".into()).spawn(listen) {
        tracing::error!("No se pudo escuchar al compositor para la bandeja de paso: {err}");
        return;
    }
    // Vigila el índice desde el principio, y así lo vacía cada día aunque no se abra.
    hub().connect_changed(&keeper(app), || {});
    glib::timeout_add_seconds_local(DAY_CHECK, || {
        hub().drop_yesterday();
        glib::ControlFlow::Continue
    });
    glib::timeout_add_seconds_local_once(5, || hub().drop_yesterday());

    let app = app.clone();
    glib::spawn_future_local(async move {
        let mut panel: Option<Rc<Panel>> = None;
        let mut glass_ready = false;
        while let Ok(message) = rx.recv().await {
            let wanted = match &message {
                IpcMessage::ToggleShelf => true,
                IpcMessage::ShelfDrag { phase, .. } => reveals(*phase),
                IpcMessage::BackdropLuminance { vibrant_text, .. } => {
                    glass_ready = *vibrant_text;
                    false
                }
                _ => false,
            };
            if wanted && panel.is_none() {
                let made = Panel::new(&app);
                made.glass_ready.set(glass_ready);
                panel = Some(made);
            }
            if let Some(panel) = &panel {
                panel.handle(message);
            }
        }
    });
}

/// Un widget que vive lo que el proceso.
fn keeper(app: &Application) -> GtkBox {
    let keeper = GtkBox::new(Orientation::Vertical, 0);
    let held = keeper.clone();
    app.connect_shutdown(move |_| drop(held.clone()));
    keeper
}

fn reveals(phase: ShelfDragPhase) -> bool {
    if drag::is_quiet() {
        return false;
    }
    match phase {
        ShelfDragPhase::Started => ShelfConfig::load().reveal == ShelfReveal::Drag,
        ShelfDragPhase::Shaken => ShelfConfig::load().reveal != ShelfReveal::Never,
        ShelfDragPhase::Ended => false,
    }
}

impl Panel {
    fn new(app: &Application) -> Rc<Self> {
        ensure_css();
        let window = Window::builder().application(app).title(t("shelf.title")).decorated(false).resizable(false).css_classes(["malus-shelf"]).build();
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("malus-shelf");
        // Sin teclado: al cogerlo o soltarle algo, la ventana en la que se trabaja sigue activa.
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_exclusive_zone(-1);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.connect_close_request(|_| glib::Propagation::Stop);

        let body = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(6)
            .margin_top(PADDING)
            .margin_bottom(PADDING)
            .margin_start(PADDING)
            .margin_end(PADDING)
            .width_request(WIDTH - 2 * PADDING)
            .build();
        let (close, close_button) = corner("window-close-symbolic", t("shelf.hide"));
        let (toggle_root, toggle_button) = corner("pan-down-symbolic", t("shelf.expand"));
        let title = Label::builder().css_classes(["shelf-title"]).hexpand(true).ellipsize(gtk4::pango::EllipsizeMode::End).build();
        let head = GtkBox::new(Orientation::Horizontal, 4);
        head.append(&close);
        head.append(&title);
        head.append(&toggle_root);
        body.append(&head);

        let pile = DrawingArea::builder().content_width(PILE).content_height(PILE).halign(Align::Center).valign(Align::Center).build();
        let empty = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).halign(Align::Center).valign(Align::Center).can_target(false).build();
        empty.append(&Image::builder().icon_name(crate::ICON).pixel_size(30).opacity(0.55).build());
        empty.append(&Label::builder().label(t("shelf.drop_here")).css_classes(["shelf-hint"]).build());
        let folded = Overlay::builder().child(&pile).build();
        folded.add_overlay(&empty);

        let grid = Grid::new();
        grid.widget().set_max_children_per_line(3);
        let scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .max_content_height(GRID_HEIGHT)
            .child(grid.widget())
            .build();
        let stack = Stack::builder().vhomogeneous(false).hhomogeneous(false).build();
        stack.add_named(&folded, Some("pile"));
        stack.add_named(&scroll, Some("grid"));
        body.append(&stack);

        let notice = Label::builder()
            .css_classes(["shelf-hint"])
            .wrap(true)
            .lines(3)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .justify(gtk4::Justification::Center)
            .max_width_chars(24)
            .visible(false)
            .build();
        body.append(&notice);
        let chosen = grid.clone();
        // Plegado no se ve qué hay elegido: se actúa sobre todo.
        let open = stack.clone();
        body.append(&action_bar(Rc::new(move || {
            if open.visible_child_name().as_deref() == Some("grid") { chosen.selected_or_all() } else { hub().items().clone() }
        })));

        let back = DrawingArea::builder().can_target(false).build();
        let root = Overlay::builder().child(&back).css_classes(["shelf-drop"]).build();
        root.add_overlay(&body);
        root.set_measure_overlay(&body, true);
        window.set_child(Some(&root));

        let toggle = toggle_button.child().and_downcast::<Image>().unwrap_or_default();
        let this = Rc::new(Self {
            window,
            back,
            title,
            toggle,
            stack,
            pile,
            empty,
            notice,
            monitor: RefCell::default(),
            at: Cell::default(),
            open: Cell::new(false),
            shown: Cell::new(0.0),
            fading: Cell::new(false),
            by_drag: Cell::new(false),
            had_items: Cell::new(false),
            hover: Cell::new(false),
            grab: Cell::new(None),
            pointer: RefCell::default(),
            glass_ready: Cell::new(false),
            sent: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        close_button.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.hide();
            }
        });
        let weak = Rc::downgrade(&this);
        toggle_button.connect_clicked(move |b| {
            if let Some(p) = weak.upgrade() {
                let open = p.fold(p.is_expanded());
                b.set_tooltip_text(Some(t(if open { "shelf.collapse" } else { "shelf.expand" })));
            }
        });
        this.connect(&root);
        let weak = Rc::downgrade(&this);
        hub().connect_changed(&this.window, move || {
            if let Some(p) = weak.upgrade() {
                p.refresh();
            }
        });
        this.sync_theme();
        this.refresh();
        this
    }

    /// La tinta de los avisos: en el shell, sin esto, sería la blanca de la barra de menús.
    fn sync_theme(&self) {
        if is_dark_mode_active() {
            self.window.add_css_class("dark");
        } else {
            self.window.remove_css_class("dark");
        }
    }

    fn connect(self: &Rc<Self>, root: &Overlay) {
        let weak = Rc::downgrade(self);
        self.back.set_draw_func(move |area, cr, w, h| {
            if let Some(p) = weak.upgrade() {
                p.paint_back(area, cr, w, h);
            }
        });
        let weak = Rc::downgrade(self);
        self.back.connect_resize(move |_, _, _| {
            // Al desplegarse cerca de un borde, se aparta para caber.
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(p) = weak.upgrade() {
                    p.place(p.at.get());
                }
            });
        });
        self.pile.set_draw_func(|area, cr, w, _| {
            let (hub, side, dark) = (hub(), f64::from(w), is_dark_mode_active());
            let (items, thumbs) = (hub.items(), hub.thumbs());
            if items.is_empty() {
                let ink = paint::foreground(area).with_alpha(0.24);
                shape::squircle(cr, 6.0, 6.0, side - 12.0, side - 12.0, 24.0);
                cr.set_line_width(1.5);
                cr.set_dash(&[6.0, 5.0], 0.0);
                cr.set_source_rgba(ink.r, ink.g, ink.b, ink.a);
                let _ = cr.stroke();
                return;
            }
            paint_pile(cr, area, items.iter().map(|i| (&i.content, thumbs.get(&i.content))), (0.0, 0.0, side), dark);
        });
        self.pile.add_controller(drag::drag_source(|_, _| hub().items().clone()));
        let click = GestureClick::builder().button(0).build();
        let weak = Rc::downgrade(self);
        click.connect_released(move |g, _, x, y| {
            let Some(p) = weak.upgrade().filter(|_| !hub().is_empty()) else { return };
            match g.current_button() {
                gdk::BUTTON_SECONDARY => bar::item_menu(&p.pile, hub().items().clone(), x, y),
                gdk::BUTTON_PRIMARY => {
                    p.fold(false);
                }
                _ => {}
            }
        });
        self.pile.add_controller(click);

        let (over, dropped) = (Rc::downgrade(self), Rc::downgrade(self));
        root.add_controller(drag::drop_target(
            move |on| {
                if let Some(p) = over.upgrade() {
                    p.hover.set(on);
                    p.back.queue_draw();
                }
            },
            move |any| {
                if let Some(p) = dropped.upgrade().filter(|_| any) {
                    p.by_drag.set(false);
                }
            },
        ));

        let mover = GestureDrag::new();
        let weak = Rc::downgrade(self);
        let start: Rc<Cell<Option<(f64, f64)>>> = Rc::default();
        let (from, area) = (start.clone(), root.downgrade());
        mover.connect_drag_begin(move |g, x, y| {
            let Some(root) = area.upgrade() else { return };
            let under = root.pick(x, y, gtk4::PickFlags::DEFAULT);
            let taken = under.is_some_and(|w| {
                let within = |ty: glib::Type| w.is::<gtk4::Widget>() && (w.type_().is_a(ty) || w.ancestor(ty).is_some());
                within(Button::static_type())
                    || within(FlowBoxChild::static_type())
                    || (w.is::<DrawingArea>() && !hub().is_empty())
            });
            from.set((!taken).then_some((x, y)));
            if taken {
                g.set_state(gtk4::EventSequenceState::Denied);
            }
        });
        let from = start.clone();
        mover.connect_drag_update(move |g, dx, dy| {
            let Some(p) = weak.upgrade().filter(|p| p.grab.get().is_none()) else { return };
            let Some(grab) = from.get().filter(|_| dx.hypot(dy) >= LIFT) else { return };
            g.set_state(gtk4::EventSequenceState::Claimed);
            p.grab.set(Some(grab));
            let _ = send_ipc_message(&IpcMessage::FollowPointerForShelf { on: true });
        });
        let weak = Rc::downgrade(self);
        mover.connect_drag_end(move |_, _, _| {
            start.set(None);
            if let Some(p) = weak.upgrade() {
                p.let_go();
            }
        });
        root.add_controller(mover);
    }

    fn handle(self: &Rc<Self>, message: IpcMessage) {
        match message {
            IpcMessage::ToggleShelf => {
                if self.open.get() {
                    self.hide();
                } else {
                    self.by_drag.set(false);
                    self.show_in_place(None);
                }
            }
            IpcMessage::ShelfDrag { phase, output, x, y } => match phase {
                ShelfDragPhase::Started if reveals(phase) && !self.open.get() => {
                    self.by_drag.set(true);
                    self.show_in_place(Some(&output));
                }
                ShelfDragPhase::Shaken if reveals(phase) => {
                    if !self.open.get() {
                        self.by_drag.set(true);
                    }
                    self.show_by_pointer(&output, x, y);
                }
                ShelfDragPhase::Ended if self.by_drag.get() => {
                    // Lo que se suelta en él tarda un momento en llegar.
                    let weak = Rc::downgrade(self);
                    glib::timeout_add_local_once(Duration::from_millis(500), move || {
                        if let Some(p) = weak.upgrade().filter(|p| p.by_drag.get()) {
                            if hub().is_empty() && !hub().is_busy() {
                                p.hide();
                            }
                            p.by_drag.set(false);
                        }
                    });
                }
                _ => {}
            },
            IpcMessage::ShelfPointer { output, x, y } => self.follow(output, x, y),
            IpcMessage::BackdropLuminance { vibrant_text, .. } => {
                if self.glass_ready.replace(vibrant_text) != vibrant_text {
                    self.back.queue_draw();
                }
            }
            IpcMessage::ThemeChanged { .. } => {
                forget_icons();
                self.sync_theme();
                self.window.queue_draw();
                self.back.queue_draw();
                self.pile.queue_draw();
            }
            _ => {}
        }
    }

    fn is_expanded(&self) -> bool {
        self.stack.visible_child_name().as_deref() == Some("grid")
    }

    /// Lo pliega o lo despliega. Devuelve si queda desplegado.
    fn fold(&self, fold: bool) -> bool {
        let open = !fold && !hub().is_empty();
        self.stack.set_visible_child_name(if open { "grid" } else { "pile" });
        self.toggle.set_icon_name(Some(if open { "pan-up-symbolic" } else { "pan-down-symbolic" }));
        open
    }

    fn refresh(self: &Rc<Self>) {
        let hub = hub();
        let count = hub.items().len();
        self.title.set_label(&match count {
            0 => t("shelf.title").to_string(),
            1 => t("shelf.count_one").to_string(),
            n => tf("shelf.count", &[("count", &n.to_string())]),
        });
        self.empty.set_visible(count == 0);
        self.pile.set_cursor_from_name((count > 0).then_some("grab"));
        self.pile.set_opacity(if hub.is_busy() { 0.45 } else { 1.0 });
        self.toggle.set_opacity(if count == 0 { 0.3 } else { 1.0 });
        let notice = hub.notice();
        self.notice.set_visible(notice.is_some());
        self.notice.set_label(notice.as_deref().unwrap_or_default());
        if count == 0 && self.is_expanded() {
            self.fold(true);
        }
        self.pile.queue_draw();
        // Se ha sacado o quitado lo último: ya no hace falta.
        if self.had_items.replace(count > 0) && count == 0 && self.open.get() {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(700), move || {
                if let Some(p) = weak.upgrade().filter(|_| super::hub::hub().is_empty()) {
                    p.hide();
                }
            });
        }
    }

    // ── Dónde ───────────────────────────────────────────────────────────────────────────────────

    fn size(&self) -> (i32, i32) {
        let (w, h) = (self.back.width(), self.back.height());
        if w > 1 && self.window.is_visible() {
            return (w, h);
        }
        let Some(child) = self.window.child() else { return (WIDTH, WIDTH) };
        let (_, natural) = child.preferred_size();
        (natural.width(), natural.height())
    }

    /// Lo coloca con la esquina en `at`, sin salirse de su pantalla.
    fn place(&self, at: (i32, i32)) {
        let Some(geo) = self.monitor.borrow().as_ref().map(gdk::Monitor::geometry) else { return };
        let (w, h) = self.size();
        let at = clamp(at, (w, h), (geo.width(), geo.height()));
        self.at.set(at);
        self.window.set_margin(Edge::Left, at.0);
        self.window.set_margin(Edge::Top, at.1);
    }

    fn set_monitor(&self, monitor: gdk::Monitor) {
        if self.monitor.borrow().as_ref() == Some(&monitor) {
            return;
        }
        monitors::disconnect_layer_shell_invalidate(&monitor);
        self.window.set_monitor(&monitor);
        *self.monitor.borrow_mut() = Some(monitor);
    }

    /// Junto al puntero, sin taparlo.
    fn show_by_pointer(self: &Rc<Self>, output: &str, x: f64, y: f64) {
        let Some(monitor) = on_output(Some(output)) else { return };
        let width = monitor.geometry().width();
        self.set_monitor(monitor);
        let (w, h) = self.size();
        let (x, y) = (x.round() as i32, y.round() as i32);
        let right = x + FROM_POINTER;
        let left = if right + w + MARGIN <= width { right } else { x - FROM_POINTER - w };
        self.show((left, y - h / 2));
    }

    /// Donde se dejó, o a media altura en el borde derecho.
    fn show_in_place(self: &Rc<Self>, output: Option<&str>) {
        let saved = ShelfConfig::load().place;
        let kept = saved.as_ref().and_then(|p| monitors::all().into_iter().find(|m| monitors::key(m) == p.display));
        // Si se arrastra en otra pantalla, en esa.
        let here = on_output(output);
        let Some(monitor) = here.clone().filter(|_| output.is_some()).or_else(|| kept.clone()).or(here) else { return };
        let saved = saved.filter(|_| kept.as_ref() == Some(&monitor));
        let geo = monitor.geometry();
        self.set_monitor(monitor);
        let (w, h) = self.size();
        self.show(saved.map_or((geo.width() - w - 2 * MARGIN, (geo.height() - h) / 2), |p| (p.x, p.y)));
    }

    fn show(self: &Rc<Self>, at: (i32, i32)) {
        hub().drop_yesterday();
        // Puede haberse borrado algún archivo desde la última vez.
        hub().reload();
        self.open.set(true);
        self.place(at);
        if !self.window.is_visible() {
            self.window.set_opacity(0.0);
            self.window.present();
        }
        self.fade();
    }

    fn hide(self: &Rc<Self>) {
        self.open.set(false);
        self.hover.set(false);
        self.fade();
    }

    fn follow(&self, output: String, x: f64, y: f64) {
        let Some(grab) = self.grab.get() else { return };
        let here = self.monitor.borrow().as_ref().and_then(|m| m.connector()).is_some_and(|c| c == output);
        *self.pointer.borrow_mut() = Some((output, x, y));
        // Cambiar de pantalla cierra su ventana: solo al soltarlo.
        if here {
            self.place(((x - grab.0).round() as i32, (y - grab.1).round() as i32));
        }
    }

    fn let_go(self: &Rc<Self>) {
        let Some(grab) = self.grab.take() else { return };
        let _ = send_ipc_message(&IpcMessage::FollowPointerForShelf { on: false });
        if let Some((output, x, y)) = self.pointer.take() {
            if let Some(monitor) = on_output(Some(&output)) {
                self.set_monitor(monitor);
                self.place(((x - grab.0).round() as i32, (y - grab.1).round() as i32));
            }
        }
        let Some(display) = self.monitor.borrow().as_ref().map(monitors::key) else { return };
        let (x, y) = self.at.get();
        bar::save(|cfg| cfg.place = Some(ShelfPlace { display, x, y }));
    }

    // ── Aspecto ─────────────────────────────────────────────────────────────────────────────────

    /// Lo lleva poco a poco a verse o a no verse.
    fn fade(self: &Rc<Self>) {
        if self.fading.replace(true) {
            return;
        }
        let animated = self.window.settings().is_gtk_enable_animations();
        let last = Cell::new(None);
        let weak = Rc::downgrade(self);
        self.window.add_tick_callback(move |window, clock| {
            let Some(p) = weak.upgrade() else { return glib::ControlFlow::Break };
            let now = clock.frame_time();
            let dt = last.replace(Some(now)).map_or(0.008, |at: i64| ((now - at) as f64 / 1e6).clamp(0.0, 0.05));
            let goal = f64::from(u8::from(p.open.get()));
            let step = if animated { dt / FADE } else { 1.0 };
            let shown = if goal > p.shown.get() { (p.shown.get() + step).min(goal) } else { (p.shown.get() - step).max(goal) };
            p.shown.set(shown);
            window.set_opacity(shown);
            p.sync_glass();
            if shown != goal {
                return glib::ControlFlow::Continue;
            }
            p.fading.set(false);
            if goal == 0.0 {
                window.set_visible(false);
                p.sync_glass();
                p.fold(true);
            }
            glib::ControlFlow::Break
        });
    }

    /// El relleno, el filo y la sombra los dibuja el compositor.
    fn has_glass(&self) -> bool {
        self.glass_ready.get() && !load_reduce_transparency() && NotificationsConfig::load().effective_refraction_enabled()
    }

    /// Le dice al compositor dónde está el cristal, si ha cambiado.
    fn sync_glass(&self) {
        let (width, height) = (self.back.width(), self.back.height());
        let visible = self.window.is_visible() && width > 4;
        let glass = visible.then(|| bubble::wayland_surface_id(&self.window)).flatten().map(|surface| NotificationBannerGlass {
            surface,
            regions: vec![GlassRegion {
                x: 0,
                y: 0,
                width,
                height,
                radius: radius::PANEL as f32,
                fade: (1.0 - self.window.opacity()) as f32,
                material: GlassMaterial::Card,
                ..Default::default()
            }],
        });
        if *self.sent.borrow() != glass && send_ipc_message(&IpcMessage::SetShelfGlass { glass: glass.clone() }).is_ok() {
            *self.sent.borrow_mut() = glass;
        }
    }

    fn paint_back(&self, area: &DrawingArea, cr: &gtk4::cairo::Context, w: i32, h: i32) {
        // Antes del primer fotograma de cada tamaño: el cristal cambia a la vez que el contenido.
        self.sync_glass();
        let (w, h, r) = (f64::from(w), f64::from(h), radius::PANEL);
        if !self.has_glass() {
            let dark = glass::widget_is_dark(area);
            shape::squircle(cr, 0.0, 0.0, w, h, r);
            shape::fill(cr, if dark { Rgba::hex(0x2a2b31).with_alpha(0.97) } else { Rgba::hex(0xf4f6fa).with_alpha(0.97) });
            shape::hairline(cr, 0.0, 0.0, w, h, r, paint::foreground(area).with_alpha(0.14));
        }
        if self.hover.get() {
            shape::squircle(cr, 1.5, 1.5, w - 3.0, h - 3.0, r - 1.5);
            shape::fill_preserve(cr, accent().with_alpha(0.10));
            cr.set_line_width(3.0);
            shape::stroke_preserve(cr, accent());
            cr.new_path();
        }
    }
}

/// Botón redondo de una esquina: lo que se coloca y el botón.
fn corner(icon: &str, tooltip: &str) -> (Overlay, Button) {
    let image = Image::builder().icon_name(icon).pixel_size(12).build();
    let button = Button::builder().child(&image).tooltip_text(tooltip).has_frame(false).css_classes(["shelf-corner"]).build();
    (surface::round(&button, 22, Round::Subtle), button)
}

/// La pantalla `output`, o la principal.
fn on_output(output: Option<&str>) -> Option<gdk::Monitor> {
    let all = monitors::all();
    let named = output.and_then(|o| all.iter().find(|m| m.connector().is_some_and(|c| c == o)).cloned());
    named.or_else(|| {
        let displays = malus_de_common::config::DisplaysConfig::load();
        all.get(monitors::primary_index(&all, &displays)).cloned()
    })
}

/// La esquina más cercana a `at` con la que cabe entero, por debajo de la barra de menús.
fn clamp(at: (i32, i32), (w, h): (i32, i32), (screen_w, screen_h): (i32, i32)) -> (i32, i32) {
    let top = TOP_BAR_HEIGHT + MARGIN;
    (at.0.min(screen_w - w - MARGIN).max(MARGIN), at.1.min(screen_h - h - MARGIN).max(top))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_never_leaves_the_screen() {
        let (size, screen) = ((200, 260), (1000, 700));
        assert_eq!(clamp((300, 200), size, screen), (300, 200));
        assert_eq!(clamp((-50, 0), size, screen), (MARGIN, TOP_BAR_HEIGHT + MARGIN));
        assert_eq!(clamp((990, 690), size, screen), (1000 - 200 - MARGIN, 700 - 260 - MARGIN));
        // Más alto que la pantalla: que se vea lo de arriba.
        assert_eq!(clamp((0, 300), (200, 900), screen).1, TOP_BAR_HEIGHT + MARGIN);
    }
}

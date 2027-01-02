//! Los widgets del escritorio: una ventana por pantalla, debajo de todas las demás, que solo existe
//! mientras tiene alguno o se están editando.
//!
//! Se arrastran sin entrar en «Editar widgets». El cristal lo dibuja el compositor sobre el fondo de
//! pantalla. Los iconos se apartan de ellos: [`malus_de_common::widgets::set_taken`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{cairo, gdk, glib, graphene, Application, Button, DropTarget, GestureClick, GestureDrag, Window};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use malus_de_common::config::{DesktopDockConfig, DisplaysConfig, DockConfig, DockPosition, TOP_BAR_HEIGHT};
use malus_de_common::ipc::{send_ipc_message, GlassRegion, HeldWidget, IpcMessage, WidgetSpot};
use malus_de_common::widgets::{
    arrange_desktop, set_taken, settle, DesktopWidget, Place, WidgetItem, WidgetKind, WidgetSize,
};
use malus_de_ui::monitors;
use malus_de_widgets::draw::{DIM_GAIN, LUMA};
use malus_de_widgets::paint::{fades_itself, is_glass, Action};
use malus_de_widgets::WidgetView;

use crate::center::{
    carried, minus_button, own_glass, paint_slab, tint, widget_glass, COPYING, LIFT_PX, MINUS, MINUS_AT, TINT,
};
use crate::stage::{place, Rect, Spring, Stage};
use crate::widget_menu::{self, Host};
use crate::{gallery, shelf_widget, widget_store};

/// Lo que se separan del borde de la pantalla.
const MARGIN: f64 = 16.0;
/// Desde la barra de menús hasta el primero.
const UNDER_BAR: f64 = 10.0;
/// Frecuencias (1/s) de los muelles: moverse, aparecer y atenuarse.
const MOVE_OMEGA: f64 = 20.0;
const DIM_OMEGA: f64 = 11.0;
/// Atenuados, como en macOS, son solo su contenido, en gris, sobre el cristal: lo que ganan de luz para
/// que los colores no queden oscuros y lo que pierden de opacidad.
const DIM_INK: f64 = 0.10;
/// Margen alrededor de cada uno en el que también se recibe el puntero al editar, por el «−».
const REACH: i32 = 8;
/// Margen mínimo alrededor de la caja compacta en reposo para evitar recortes por redondeo.
const COMPACT_PAD: i32 = 4;

/// Geometría activa de la capa `malus-desktop-widgets`: compacta en reposo para no asignar
/// búferes SHM a pantalla completa y expandida al editar, arrastrar o soltar desde la galería.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceMode {
    FullScreen,
    Compact { x: i32, y: i32, w: i32, h: i32 },
}

impl SurfaceMode {
    fn origin(self) -> (i32, i32) {
        match self {
            Self::FullScreen => (0, 0),
            Self::Compact { x, y, .. } => (x, y),
        }
    }
}

/// Calcula la caja mínima que cubre todos los rectángulos `rects` dentro de una pantalla
/// `monitor` (`width`, `height`), con margen `pad`.
fn compact_surface_mode(rects: &[Rect], monitor: (i32, i32), pad: i32) -> SurfaceMode {
    let (mon_w, mon_h) = (monitor.0.max(1), monitor.1.max(1));
    if rects.is_empty() {
        return SurfaceMode::FullScreen;
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for r in rects {
        min_x = min_x.min(r.x);
        min_y = min_y.min(r.y);
        max_x = max_x.max(r.x + r.w);
        max_y = max_y.max(r.y + r.h);
    }
    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return SurfaceMode::FullScreen;
    }
    let x0 = (min_x.floor() as i32 - pad).clamp(0, mon_w - 1);
    let y0 = (min_y.floor() as i32 - pad).clamp(0, mon_h - 1);
    let x1 = (max_x.ceil() as i32 + pad).clamp(x0 + 1, mon_w);
    let y1 = (max_y.ceil() as i32 + pad).clamp(y0 + 1, mon_h);
    let w = x1 - x0;
    let h = y1 - y0;
    if x0 == 0 && y0 == 0 && w >= mon_w && h >= mon_h {
        SurfaceMode::FullScreen
    } else {
        SurfaceMode::Compact { x: x0, y: y0, w, h }
    }
}

thread_local! {
    static APP: RefCell<Option<Application>> = const { RefCell::new(None) };
    static DESKS: RefCell<Vec<Rc<Desk>>> = const { RefCell::new(Vec::new()) };
    static EDITING: Cell<bool> = const { Cell::new(false) };
    /// Se arrastra uno desde la galería.
    static RECEIVING: Cell<bool> = const { Cell::new(false) };
    /// Hay una app activa, y no el escritorio.
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static LOOK: Cell<Look> = const { Cell::new(Look { shown: true, room: true, dim: 0 }) };
    static CARRIED_ID: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Lo que se elige en Ajustes > Escritorio y Dock.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    shown: bool,
    /// Los iconos les hacen sitio: se ven ahora mismo, con el Organizador visual o sin él.
    room: bool,
    /// `0` = mientras se usa una app, `1` = siempre, `2` = nunca.
    dim: u8,
}

impl Look {
    fn load() -> Self {
        Self::from(&DesktopDockConfig::load())
    }

    fn from(cfg: &DesktopDockConfig) -> Self {
        Self {
            // El compositor los funde al entrar en el Organizador visual o salir de él: han de seguir ahí.
            shown: cfg.widgets_on_desktop || cfg.widgets_in_stage_manager,
            room: if cfg.stage_manager_enabled { cfg.widgets_in_stage_manager } else { cfg.widgets_on_desktop },
            dim: cfg.dim_widgets_on_desktop,
        }
    }

    fn dims(self, busy: bool, editing: bool) -> bool {
        !editing && self.dim != 2 && (self.dim == 1 || busy)
    }
}

struct Slot {
    item: WidgetItem,
    view: WidgetView,
    minus: Button,
    x: Spring,
    y: Spring,
    grow: Spring,
    a: Spring,
    gone: bool,
    /// Se lo traga el agujero negro, que ya lo dibuja el compositor.
    swallowed: bool,
}

impl Slot {
    fn rect(&self) -> Rect {
        let (w, h) = self.item.size.pixels();
        let k = self.grow.pos;
        Rect::new(self.x.pos + w * (1.0 - k) * 0.5, self.y.pos + h * (1.0 - k) * 0.5, w * k, h * k)
    }

    /// Lo que ocupa ahora en la pantalla, en píxeles enteros.
    fn spot(&self) -> [i32; 4] {
        let (w, h) = self.item.size.pixels();
        let r = Rect::new(self.x.pos, self.y.pos, w, h).rounded();
        [r.x as i32, r.y as i32, r.w as i32, r.h as i32]
    }

    fn place(&self) -> Place {
        let (w, h) = self.item.size.pixels();
        Place::new(self.x.target, self.y.target, w, h)
    }
}

struct State {
    slots: Vec<Slot>,
    held: Option<u32>,
    /// Por dónde se tiene cogido.
    grab: (f64, f64),
    editing: Spring,
    dim: Spring,
}

/// Lo que se le dice al compositor: los cristales, dónde está cada widget y cuál se arrastra.
#[derive(Clone, Default, PartialEq)]
struct Sent {
    regions: Vec<GlassRegion>,
    widgets: Vec<WidgetSpot>,
    held: Option<HeldWidget>,
}

struct Desk {
    window: Window,
    view: Stage,
    monitor: gdk::Monitor,
    state: RefCell<State>,
    ticking: Cell<bool>,
    last_us: Cell<i64>,
    input: RefCell<Option<Vec<[i32; 4]>>>,
    sent: RefCell<Sent>,
    /// Cambia con cada región de entrada: GTK no manda un fotograma en el que no se pinta nada distinto.
    beat: Cell<bool>,
    /// Modo de superficie solicitado a `gtk4-layer-shell`.
    mode: Cell<Option<SurfaceMode>>,
    /// Origen `(x, y)` de la superficie respecto a su monitor en el último tamaño asignado.
    origin: Cell<(i32, i32)>,
}

/// Empieza a enseñar los widgets del escritorio.
pub fn attach(app: &Application) {
    if !gtk4_layer_shell::is_supported() {
        return;
    }
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    LOOK.set(Look::load());
    if let Some(display) = gdk::Display::default() {
        // Una pantalla nueva llega sin medidas ni nombre: se espera a que los tenga.
        display.monitors().connect_items_changed(|_, _, _, _| {
            glib::timeout_add_local_once(Duration::from_millis(250), sync_monitors);
        });
    }
    sync_monitors();
}

fn desks() -> Vec<Rc<Desk>> {
    DESKS.with(|d| d.borrow().clone())
}

/// Una ventana por pantalla conectada.
fn sync_monitors() {
    let Some(app) = APP.with(|a| a.borrow().clone()) else { return };
    let monitors = monitors::all();
    let old = DESKS.with(|d| std::mem::take(&mut *d.borrow_mut()));
    let (kept, left): (Vec<_>, Vec<_>) = old.into_iter().partition(|d| monitors.contains(&d.monitor));
    for desk in left {
        desk.retire();
    }
    let desks: Vec<Rc<Desk>> = monitors
        .into_iter()
        .map(|m| kept.iter().find(|d| d.monitor == m).cloned().unwrap_or_else(|| Desk::new(&app, m)))
        .collect();
    DESKS.with(|d| *d.borrow_mut() = desks);
    sync();
}

/// Pone cada pantalla al día con la lista. Los de una pantalla desconectada están, mientras, en la
/// principal.
pub fn sync() {
    let desks = desks();
    if desks.is_empty() {
        return;
    }
    let keys: Vec<String> = desks.iter().map(|d| monitors::key(&d.monitor)).collect();
    let monitors: Vec<gdk::Monitor> = desks.iter().map(|d| d.monitor.clone()).collect();
    let primary = monitors::primary_index(&monitors, &DisplaysConfig::load());
    let saved = if LOOK.get().shown || EDITING.get() { widget_store::read(|cfg| cfg.desktop.clone()) } else { Vec::new() };
    let mut taken = Vec::new();
    for (i, desk) in desks.iter().enumerate() {
        let (mut mine, mut guests): (Vec<&DesktopWidget>, Vec<&DesktopWidget>) = (Vec::new(), Vec::new());
        for w in &saved {
            if w.display == keys[i] {
                mine.push(w);
            } else if i == primary && !keys.contains(&w.display) {
                guests.push(w);
            }
        }
        mine.append(&mut guests);
        let places = desk.sync(&mine);
        taken.push((keys[i].clone(), if LOOK.get().room { places } else { Vec::new() }));
    }
    set_taken(taken);
}

/// Han cambiado los ajustes de Escritorio y Dock.
pub fn reload_look() {
    let look = Look::load();
    if LOOK.replace(look) != look {
        sync();
    }
}

/// Una app pasa a estar activa, o lo deja de estar.
pub fn set_busy(busy: bool) {
    if BUSY.replace(busy) != busy {
        desks().iter().for_each(|d| d.kick());
    }
}

/// Entra o sale de «Editar widgets».
pub fn set_editing(on: bool) {
    if EDITING.replace(on) != on {
        if !on {
            let_go();
        }
        sync();
    }
}

/// Mientras se arrastra uno desde la galería, todo el escritorio lo recibe.
pub fn set_receiving(on: bool) {
    if RECEIVING.replace(on) != on {
        desks().iter().for_each(|d| {
            d.update_surface_mode();
            d.update_input();
        });
    }
}

/// El compositor dibuja ahora el cristal, o ha dejado de hacerlo; o ha cambiado el tema.
pub fn redraw() {
    desks().iter().for_each(|d| d.view.queue_draw());
}

/// Lo pone en el primer sitio libre de la pantalla `monitor`.
pub fn add_widget(monitor: Option<&gdk::Monitor>, kind: WidgetKind, size: WidgetSize) -> bool {
    let desks = desks();
    let Some(desk) = desks.iter().find(|d| Some(&d.monitor) == monitor).or(desks.first()) else { return false };
    let area = desk.area();
    let at = settle(size.pixels(), (area.x, area.y), &desk.places(None), area);
    let key = monitors::key(&desk.monitor);
    widget_store::edit(|cfg| {
        cfg.insert_on_desktop(WidgetItem::new(kind, size), &key, at);
    });
    true
}

/// Se lleva uno cogido, de una pantalla a otra o entre el escritorio y el centro de notificaciones.
pub fn is_carrying() -> bool {
    CARRIED_ID.get().is_some()
}

/// Lleva el widget `id` con el puntero, que está en `at` de la pantalla `monitor`. `grab` es por dónde se
/// tiene cogido.
pub fn carry(id: u32, monitor: &gdk::Monitor, at: (f64, f64), grab: (f64, f64)) {
    if CARRIED_ID.replace(Some(id)).is_none() && EDITING.get() {
        gallery::aside(true);
    }
    let geo = monitor.geometry();
    let global = (f64::from(geo.x()) + at.0, f64::from(geo.y()) + at.1);
    let within = |m: &gdk::Monitor| {
        let g = m.geometry();
        let (x, y) = (global.0 - f64::from(g.x()), global.1 - f64::from(g.y()));
        (x >= 0.0 && y >= 0.0 && x < f64::from(g.width()) && y < f64::from(g.height())).then_some((x, y))
    };
    let desks = desks();
    let from = desks.iter().find(|d| d.state.borrow().held == Some(id));
    let center = crate::notification_center().filter(|c| c.is_editing());
    if let Some((c, (m, corner))) = center.as_ref().and_then(|c| Some((c, c.on_monitor()?))) {
        if let Some((x, y)) = within(&m).filter(|p| p.0 >= corner.0) {
            c.hold_widget(id, x - corner.0 - grab.0, y - corner.1 - grab.1, y - corner.1);
            if let Some(desk) = from {
                desk.give_away(id);
            }
            return;
        }
    }
    // Entre dos pantallas de distinto alto no hay ninguna: se queda en la que estaba.
    let to = desks.iter().find_map(|d| Some((d, within(&d.monitor)?)));
    let stay = || {
        let desk = from.or_else(|| desks.iter().find(|d| d.monitor == *monitor))?;
        let g = desk.monitor.geometry();
        Some((desk, (global.0 - f64::from(g.x()), global.1 - f64::from(g.y()))))
    };
    let Some((desk, (x, y))) = to.or_else(stay) else { return };
    let slot = from.filter(|d| !Rc::ptr_eq(d, desk)).and_then(|d| d.take_slot(id));
    desk.hold(id, slot, (x - grab.0, y - grab.1), grab);
    if let Some(c) = center.filter(|c| c.holds(id)) {
        c.give_away(id);
    }
}

/// Se suelta el que se llevaba.
pub fn let_go() {
    if CARRIED_ID.take().is_none() {
        return;
    }
    if EDITING.get() {
        gallery::aside(false);
    }
    if let Some(c) = crate::notification_center() {
        c.drop_held();
    }
    desks().iter().for_each(|d| d.drop_held());
}

impl Desk {
    fn new(app: &Application, monitor: gdk::Monitor) -> Rc<Self> {
        monitors::disconnect_layer_shell_invalidate(&monitor);
        let window = Window::builder()
            .application(app)
            .decorated(false)
            .resizable(false)
            .css_classes(["nc-desktop"])
            .build();
        window.init_layer_shell();
        window.set_monitor(&monitor);
        window.set_layer(Layer::Bottom);
        window.set_namespace("malus-desktop-widgets");
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_exclusive_zone(-1);
        window.connect_close_request(|_| glib::Propagation::Stop);
        let view = Stage::new(0, 0);
        view.add_css_class("nc-view");
        window.set_child(Some(&view));
        let this = Rc::new(Self {
            window,
            view,
            monitor: monitor.clone(),
            state: RefCell::new(State {
                slots: Vec::new(),
                held: None,
                grab: (0.0, 0.0),
                editing: Spring::at(0.0),
                dim: Spring::at(0.0),
            }),
            ticking: Cell::new(false),
            last_us: Cell::new(0),
            input: RefCell::default(),
            sent: RefCell::default(),
            beat: Cell::new(false),
            mode: Cell::new(None),
            origin: Cell::new((0, 0)),
        });
        this.connect();
        // Otra resolución: los que ya no caben se acercan.
        monitor.connect_geometry_notify(|_| {
            glib::idle_add_local_once(sync);
        });
        this
    }

    /// Su pantalla ya no está. La superficie se cierra cuando el compositor ha terminado de quitarla: antes,
    /// un `commit` tardío tiraría el proceso.
    fn retire(&self) {
        self.window.set_opacity(0.0);
        self.window.set_can_target(false);
        self.window.set_default_size(1, 1);
        let window = self.window.clone();
        glib::timeout_add_local_once(Duration::from_secs(2), move || window.destroy());
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.view.set_layout(move |w, h| {
            if let Some(d) = weak.upgrade() {
                d.layout(w, h);
            }
        });
        let weak = Rc::downgrade(self);
        self.view.set_paint(move |snap| {
            if let Some(d) = weak.upgrade() {
                d.paint(snap);
            }
        });

        let click = GestureClick::builder().button(0).build();
        let weak = Rc::downgrade(self);
        click.connect_released(move |g, _, x, y| {
            if let Some(d) = weak.upgrade() {
                d.click(g.current_button(), x, y);
            }
        });
        self.view.add_controller(click);

        let drag = GestureDrag::new();
        let begun: Rc<Cell<Option<(u32, f64, f64, i32, i32)>>> = Rc::default();
        let (weak, grab) = (Rc::downgrade(self), begun.clone());
        drag.connect_drag_begin(move |_, x, y| {
            // Del widget de la bandeja se cogen sus cosas; por lo demás se mueve, como todos.
            // El grab implícito del botón en Wayland mantiene el origen de la superficie al pulsar
            // durante todo el arrastre aunque la ventana se expanda después a pantalla completa.
            let found = weak.upgrade().and_then(|d| {
                let (ox, oy) = d.origin.get();
                d.widget_at(x, y).map(|w| (w, ox, oy))
            });
            let found = found.filter(|(w, _, _)| EDITING.get() || shelf_widget::grabbed(&w.1, w.2, w.3).is_empty());
            grab.set(found.map(|(w, ox, oy)| (w.0, w.2, w.3, ox, oy)));
        });
        let (weak, grab) = (Rc::downgrade(self), begun.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            let Some((d, (id, gx, gy, ox, oy))) = weak.upgrade().zip(grab.get()) else { return };
            let Some((x, y)) = g.start_point() else { return };
            if is_carrying() || dx.hypot(dy) >= LIFT_PX {
                g.set_state(gtk4::EventSequenceState::Claimed);
                carry(id, &d.monitor, (f64::from(ox) + x + dx, f64::from(oy) + y + dy), (gx, gy));
            }
        });
        drag.connect_drag_end(move |_, _, _| {
            begun.set(None);
            let_go();
        });
        self.view.add_controller(drag);

        let drop = DropTarget::new(glib::types::Type::STRING, gdk::DragAction::COPY);
        drop.connect_accept(|_, _| carried().is_some());
        drop.connect_enter(|_, _, _| gdk::DragAction::COPY);
        drop.connect_motion(|_, _, _| gdk::DragAction::COPY);
        let weak = Rc::downgrade(self);
        drop.connect_drop(move |_, _, x, y| {
            let Some((d, c)) = weak.upgrade().zip(carried()) else { return false };
            let (ox, oy) = d.origin.get();
            d.receive(
                WidgetItem::new(c.kind, c.size),
                (f64::from(ox) + x - c.grab.0, f64::from(oy) + y - c.grab.1),
            );
            true
        });
        self.view.add_controller(drop);
        let weak = Rc::downgrade(self);
        shelf_widget::connect(&self.view, move |x, y| {
            let (_, view, x, y) = weak.upgrade().filter(|_| !EDITING.get())?.widget_at(x, y)?;
            Some((view, x, y))
        });
    }

    /// Por dónde pueden estar: ni debajo de la barra de menús ni del Dock.
    fn area(&self) -> Place {
        let geo = self.monitor.geometry();
        let top = f64::from(TOP_BAR_HEIGHT) + UNDER_BAR;
        let mut area = Place::new(MARGIN, top, f64::from(geo.width()) - 2.0 * MARGIN, f64::from(geo.height()) - top - MARGIN);
        let dock = DockConfig::load_or_create_default();
        let depth = f64::from(dock.reserved());
        match dock.position {
            DockPosition::Bottom => area.h -= depth,
            DockPosition::Left => {
                area.x += depth;
                area.w -= depth;
            }
            DockPosition::Right => area.w -= depth,
        }
        area
    }

    /// Lo que ocupan los que se quedan, sin contar a `but`.
    fn places(&self, but: Option<u32>) -> Vec<Place> {
        let st = self.state.borrow();
        st.slots.iter().filter(|s| !s.gone && Some(s.item.id) != but).map(Slot::place).collect()
    }

    /// Crea los que faltan y despide los que sobran. Devuelve lo que ocupan.
    fn sync(self: &Rc<Self>, widgets: &[&DesktopWidget]) -> Vec<Place> {
        let sizes: Vec<_> = widgets.iter().map(|w| (w.item.size, (w.x, w.y))).collect();
        let places = arrange_desktop(&sizes, self.area());
        for (w, at) in widgets.iter().zip(&places) {
            let same = {
                let mut st = self.state.borrow_mut();
                let held = st.held == Some(w.item.id);
                let slot = st.slots.iter_mut().find(|s| s.item.id == w.item.id && !s.gone);
                slot.is_some_and(|s| {
                    // Con otro tamaño entra uno nuevo en su sitio y este se va.
                    let same = s.item.size == w.item.size && s.item.kind == w.item.kind;
                    s.gone = !same;
                    if same {
                        s.item = w.item.clone();
                        s.view.set_item(w.item.clone());
                        if !held {
                            (s.x.target, s.y.target) = *at;
                        }
                    }
                    same
                })
            };
            if !same {
                let slot = self.build_slot(&w.item, *at, false);
                self.state.borrow_mut().slots.push(slot);
            }
        }
        {
            let mut st = self.state.borrow_mut();
            for s in &mut st.slots {
                s.gone |= !widgets.iter().any(|w| w.item.id == s.item.id);
            }
        }
        self.update_surface_mode();
        self.show_if_needed();
        self.kick();
        sizes.iter().zip(places).map(|((size, _), (x, y))| Place::new(x, y, size.pixels().0, size.pixels().1)).collect()
    }

    fn build_slot(self: &Rc<Self>, item: &WidgetItem, (x, y): (f64, f64), whole: bool) -> Slot {
        let view = WidgetView::new(item.clone(), false, 1.0);
        // El arrastre lo sigue la vista: el widget puede cambiar de pantalla sin que se pierda.
        view.widget().set_can_target(false);
        view.widget().set_parent(&self.view);
        let minus = minus_button();
        minus.set_parent(&self.view);
        let id = item.id;
        minus.connect_clicked(move |_| {
            // El que lo tenga ahora.
            if let Some(d) = desks().into_iter().find(|d| d.has(id)) {
                d.remove_widget(id);
            }
        });
        Slot {
            item: item.clone(),
            view,
            minus,
            x: Spring::at(x),
            y: Spring::at(y),
            grow: Spring::toward(if whole { 1.0 } else { 0.7 }, 1.0),
            a: Spring::toward(if whole { 1.0 } else { 0.0 }, 1.0),
            gone: false,
            swallowed: false,
        }
    }

    fn has(&self, id: u32) -> bool {
        self.state.borrow().slots.iter().any(|s| s.item.id == id && !s.gone)
    }

    /// Lo suelta la galería con la esquina en `at`: de ahí va a su sitio.
    fn receive(self: &Rc<Self>, item: WidgetItem, at: (f64, f64)) {
        let to = settle(item.size.pixels(), at, &self.places(None), self.area());
        let key = monitors::key(&self.monitor);
        let id = widget_store::change(|cfg| cfg.insert_on_desktop(item.clone(), &key, to));
        let slot = self.build_slot(&WidgetItem { id, ..item }, at, true);
        self.state.borrow_mut().slots.push(slot);
        sync();
    }

    /// El widget `id` va cogido, con la esquina en `at`. `slot` es el que traía si viene de otra pantalla.
    fn hold(self: &Rc<Self>, id: u32, slot: Option<Slot>, at: (f64, f64), grab: (f64, f64)) {
        if !self.has(id) {
            let key = monitors::key(&self.monitor);
            widget_store::change(|cfg| cfg.move_to_desktop(id, &key, at));
            let slot = match slot {
                Some(slot) => {
                    slot.view.widget().set_parent(&self.view);
                    slot.minus.set_parent(&self.view);
                    slot
                }
                None => {
                    let Some(item) = widget_store::read(|cfg| cfg.get(id).cloned()) else { return };
                    self.build_slot(&item, at, true)
                }
            };
            self.state.borrow_mut().slots.push(slot);
        }
        {
            let mut st = self.state.borrow_mut();
            (st.held, st.grab) = (Some(id), grab);
            // Encima de los demás.
            st.slots.sort_by_key(|s| s.item.id == id);
            if let Some(s) = st.slots.iter_mut().find(|s| s.item.id == id && !s.gone) {
                s.x.snap(at.0);
                s.y.snap(at.1);
            }
        }
        self.update_surface_mode();
        self.show_if_needed();
        self.kick();
    }

    /// Se va a otra pantalla, con lo suyo.
    fn take_slot(&self, id: u32) -> Option<Slot> {
        let slot = {
            let mut st = self.state.borrow_mut();
            st.held = None;
            let at = st.slots.iter().position(|s| s.item.id == id && !s.gone)?;
            st.slots.remove(at)
        };
        slot.view.widget().unparent();
        slot.minus.unparent();
        self.view.queue_allocate();
        self.view.queue_draw();
        Some(slot)
    }

    /// Se ha ido al centro de notificaciones.
    fn give_away(self: &Rc<Self>, id: u32) {
        self.take_slot(id);
        self.kick();
    }

    fn drop_held(self: &Rc<Self>) {
        let held = {
            let mut st = self.state.borrow_mut();
            let id = st.held.take();
            id.and_then(|id| st.slots.iter().find(|s| s.item.id == id && !s.gone).map(|s| (id, s.item.size, (s.x.pos, s.y.pos))))
        };
        let Some((id, size, at)) = held else { return };
        let to = settle(size.pixels(), at, &self.places(Some(id)), self.area());
        let key = monitors::key(&self.monitor);
        widget_store::edit(|cfg| cfg.move_to_desktop(id, &key, to));
    }

    fn widget_at(&self, x: f64, y: f64) -> Option<(u32, WidgetView, f64, f64)> {
        let (ox, oy) = self.origin.get();
        let (mx, my) = (x + f64::from(ox), y + f64::from(oy));
        let st = self.state.borrow();
        st.slots.iter().rev().filter(|s| !s.gone && !s.swallowed).find_map(|s| {
            let r = s.rect();
            r.contains(mx, my).then(|| (s.item.id, s.view.clone(), mx - r.x, my - r.y))
        })
    }

    fn click(self: &Rc<Self>, button: u32, x: f64, y: f64) {
        let Some((id, view, wx, wy)) = self.widget_at(x, y) else { return };
        let host: Rc<dyn Host> = self.clone();
        match button {
            gdk::BUTTON_SECONDARY => widget_menu::show(&host, id, x, y),
            gdk::BUTTON_PRIMARY => match view.action_at(wx, wy) {
                Some(Action::ChooseCity) => widget_menu::edit_widget(&host, id),
                Some(action) if !EDITING.get() => {
                    if let Some(rest) = malus_de_widgets::view::handle(action) {
                        crate::run_widget_action(rest);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    // ── Ventana ─────────────────────────────────────────────────────────────────────────────────

    fn desired_mode(&self) -> SurfaceMode {
        let st = self.state.borrow();
        let finishing_fullscreen =
            self.mode.get() == Some(SurfaceMode::FullScreen) && self.ticking.get();
        if EDITING.get()
            || RECEIVING.get()
            || st.held.is_some()
            || st.editing.pos > 0.004
            || st.slots.is_empty()
            || finishing_fullscreen
        {
            return SurfaceMode::FullScreen;
        }
        let geo = self.monitor.geometry();
        if geo.width() <= 0 || geo.height() <= 0 {
            return SurfaceMode::FullScreen;
        }
        let mut rects = Vec::with_capacity(st.slots.len() * 2);
        for s in &st.slots {
            let (w, h) = s.item.size.pixels();
            rects.push(Rect::new(s.x.pos, s.y.pos, w, h));
            rects.push(Rect::new(s.x.target, s.y.target, w, h));
        }
        compact_surface_mode(&rects, (geo.width(), geo.height()), COMPACT_PAD)
    }

    fn update_surface_mode(&self) {
        if !self.is_needed() {
            return;
        }
        let next = self.desired_mode();
        let prev = self.mode.get();
        if prev == Some(next) {
            return;
        }
        let geo = self.monitor.geometry();
        match next {
            SurfaceMode::FullScreen => {
                for edge in [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left] {
                    self.window.set_anchor(edge, true);
                    self.window.set_margin(edge, 0);
                }
                let (w, h) = (geo.width().max(1), geo.height().max(1));
                self.view.set_natural(w, h);
                self.window.set_default_size(w, h);
            }
            SurfaceMode::Compact { x, y, w, h } => {
                self.window.set_anchor(Edge::Top, true);
                self.window.set_anchor(Edge::Left, true);
                self.window.set_anchor(Edge::Right, false);
                self.window.set_anchor(Edge::Bottom, false);
                self.window.set_margin(Edge::Left, x);
                self.window.set_margin(Edge::Top, y);
                self.window.set_margin(Edge::Right, 0);
                self.window.set_margin(Edge::Bottom, 0);
                self.view.set_natural(w, h);
                self.window.set_default_size(w, h);
            }
        }
        self.mode.set(Some(next));
        let same_size = matches!(
            (prev, next),
            (Some(SurfaceMode::Compact { w: pw, h: ph, .. }), SurfaceMode::Compact { w, h, .. })
                if pw == w && ph == h
        );
        if !self.window.is_visible() || same_size {
            self.origin.set(next.origin());
        }
        self.input.take();
        self.view.queue_allocate();
        self.view.queue_draw();
        if matches!(prev, Some(SurfaceMode::FullScreen)) && matches!(next, SurfaceMode::Compact { .. }) {
            // Dar margen a Wayland para soltar los búferes SHM antiguos antes de recortar el heap.
            glib::timeout_add_local_once(Duration::from_millis(300), || {
                malus_de_common::memory::release_free_heap();
            });
        }
    }

    fn is_needed(&self) -> bool {
        EDITING.get() || !self.state.borrow().slots.is_empty()
    }

    fn show_if_needed(&self) {
        if self.is_needed() && !self.window.is_visible() {
            // Al volver a mapearse hay que mandar otra vez la región de entrada.
            self.input.take();
            self.window.present();
        }
    }

    /// Transparente y del tamaño de la pantalla, son dos búferes de ~32 MB a 4K: sin widgets, ninguno.
    fn hide_if_idle(&self) {
        if !self.is_needed() && self.window.is_visible() {
            self.window.set_visible(false);
            gtk4::prelude::WidgetExt::unrealize(&self.window);
            self.mode.set(None);
            self.origin.set((0, 0));
            self.send_glass(Sent::default());
            malus_de_common::memory::release_free_heap();
        }
    }

    fn send_glass(&self, next: Sent) {
        if *self.sent.borrow() == next {
            return;
        }
        let Some(output) = self.monitor.connector() else { return };
        let Sent { regions, widgets, held } = next.clone();
        let message = IpcMessage::SetDesktopWidgetGlass { output: output.to_string(), regions, widgets, held };
        // Si el compositor aún no escucha, se vuelve a mandar en el fotograma siguiente.
        if send_ipc_message(&message).is_ok() {
            *self.sent.borrow_mut() = next;
        }
    }

    /// Fuera de los widgets, los clics son del escritorio.
    fn update_input(&self) {
        let (ox, oy) = self.origin.get();
        let next: Vec<[i32; 4]> = if RECEIVING.get() {
            let geo = self.monitor.geometry();
            vec![[0, 0, geo.width(), geo.height()]]
        } else {
            let st = self.state.borrow();
            let reach = if EDITING.get() { REACH } else { 0 };
            let place = |s: &Slot| {
                // Donde se ve: por ella sabe el compositor en qué sitio lo ha pintado este fotograma.
                let [x, y, w, h] = s.spot();
                [x - ox - reach, y - oy - reach, w + 2 * reach, h + 2 * reach]
            };
            st.slots.iter().filter(|s| !s.gone && !s.swallowed).map(place).collect()
        };
        if self.input.borrow().as_ref() == Some(&next) {
            return;
        }
        let Some(surface) = self.window.surface() else { return };
        let region = cairo::Region::create();
        for [x, y, w, h] in &next {
            let _ = region.union_rectangle(&cairo::RectangleInt::new(*x, *y, *w, *h));
        }
        surface.set_input_region(&region);
        *self.input.borrow_mut() = Some(next);
        self.beat.set(!self.beat.get());
        // La región viaja con el siguiente fotograma.
        self.view.queue_draw();
    }

    // ── Animación y pintado ─────────────────────────────────────────────────────────────────────

    fn advance(&self, dt: Option<f64>) -> bool {
        let move_dt = if self.view.settings().is_gtk_enable_animations() { dt } else { None };
        let mut gone = Vec::new();
        let moving = {
            let mut st = self.state.borrow_mut();
            let st = &mut *st;
            let editing = EDITING.get();
            st.editing.target = f64::from(u8::from(editing));
            st.dim.target = f64::from(u8::from(LOOK.get().dims(BUSY.get(), editing)));
            let mut moving = st.editing.step(dt, MOVE_OMEGA, 0.002);
            moving |= st.dim.step(dt, DIM_OMEGA, 0.002);
            for s in &mut st.slots {
                s.view.set_wash(1.0 - st.dim.pos);
                if s.gone {
                    (s.a.target, s.grow.target) = (0.0, 0.8);
                    if s.swallowed {
                        s.a.snap(0.0);
                    }
                }
                for v in [&mut s.x, &mut s.y] {
                    moving |= v.step(move_dt, MOVE_OMEGA, 0.05);
                }
                moving |= s.grow.step(move_dt, MOVE_OMEGA, 0.004);
                moving |= s.a.step(dt, MOVE_OMEGA, 0.004);
                s.minus.set_child_visible(st.editing.pos > 0.02 && !s.gone);
            }
            st.slots.retain_mut(|s| {
                let done = s.gone && s.a.pos <= 0.004;
                if done {
                    gone.push((s.view.widget().clone(), s.minus.clone()));
                }
                !done
            });
            moving
        };
        // Fuera del préstamo: soltar un widget puede disparar señales.
        for (view, minus) in gone {
            view.unparent();
            minus.unparent();
        }
        moving
    }

    fn kick(self: &Rc<Self>) {
        if !self.window.is_visible() {
            self.advance(None);
            return;
        }
        if self.ticking.replace(true) {
            return;
        }
        self.last_us.set(0);
        let weak = Rc::downgrade(self);
        self.view.add_tick_callback(move |view, clock| {
            let Some(d) = weak.upgrade() else { return glib::ControlFlow::Break };
            let now = clock.frame_time();
            let last = d.last_us.replace(now);
            let dt = if last == 0 { 0.008 } else { ((now - last) as f64 / 1e6).clamp(0.0, 0.05) };
            let moving = d.advance(Some(dt));
            view.queue_allocate();
            view.queue_draw();
            if moving {
                return glib::ControlFlow::Continue;
            }
            d.ticking.set(false);
            d.hide_if_idle();
            d.update_surface_mode();
            glib::ControlFlow::Break
        });
    }

    fn layout(&self, alloc_w: i32, alloc_h: i32) {
        if let Some(mode) = self.mode.get() {
            let geo = self.monitor.geometry();
            let matches_mode = match mode {
                SurfaceMode::FullScreen => {
                    alloc_w >= geo.width().saturating_sub(2) && alloc_h >= geo.height().saturating_sub(2)
                }
                SurfaceMode::Compact { w, h, .. } => {
                    (alloc_w - w).abs() <= 2 && (alloc_h - h).abs() <= 2
                }
            };
            if matches_mode && self.origin.replace(mode.origin()) != mode.origin() {
                self.input.take();
            }
        }
        let (ox, oy) = self.origin.get();
        let (ox_f, oy_f) = (f64::from(ox), f64::from(oy));
        let next = {
            let st = self.state.borrow();
            let mut next = Sent::default();
            for s in &st.slots {
                let (w, h) = s.item.size.pixels();
                place(s.view.widget(), Rect::new(s.x.pos - ox_f, s.y.pos - oy_f, w, h));
                if s.minus.is_child_visible() {
                    let r = s.rect();
                    place(
                        &s.minus,
                        Rect::new(r.x - ox_f + MINUS_AT - MINUS * 0.5, r.y - oy_f + MINUS_AT - MINUS * 0.5, MINUS, MINUS),
                    );
                }
            }
            for s in st.slots.iter().filter(|s| !(s.gone && s.swallowed)) {
                let glass = slot_glass(s, st.dim.pos);
                if !s.gone {
                    next.widgets.push(WidgetSpot {
                        id: s.item.id,
                        rect: s.spot(),
                        radius: widget_glass(s.rect(), 1.0, 1.0).radius,
                        glass: glass.is_some().then_some(next.regions.len()),
                    });
                    if st.held == Some(s.item.id) {
                        let (w, h) = s.item.size.pixels();
                        next.held = Some(HeldWidget { id: s.item.id, grab: [st.grab.0 / w, st.grab.1 / h] });
                    }
                }
                next.regions.extend(glass);
            }
            next
        };
        if self.window.is_visible() {
            self.send_glass(next);
            self.update_input();
        }
    }

    fn paint(&self, snap: &gtk4::Snapshot) {
        let (ox, oy) = self.origin.get();
        let (ox_f, oy_f) = (f64::from(ox), f64::from(oy));
        let st = self.state.borrow();
        let own_glass = own_glass();
        let dark = malus_de_common::config::is_dark_mode_active();
        let dim = st.dim.pos;
        let trace = gdk::RGBA::new(0.0, 0.0, 0.0, if self.beat.get() { 0.008 } else { 0.004 });
        snap.append_color(&trace, &graphene::Rect::new(0.0, 0.0, 1.0, 1.0));
        for s in st.slots.iter().filter(|s| s.a.pos > 0.004) {
            let (r_mon, k, glass) = (s.rect(), s.grow.pos, is_glass(s.item.kind));
            let r = Rect::new(r_mon.x - ox_f, r_mon.y - oy_f, r_mon.w, r_mon.h);
            if own_glass {
                if let Some(mut g) = slot_glass(s, dim) {
                    g.x -= ox;
                    g.y -= oy;
                    paint_slab(snap, &g, dark);
                    // Sin el cristal del compositor hace falta algo de tono para leer el texto blanco.
                    let tone = if glass { 1.0 - 0.5 * dim } else { 0.5 * dim };
                    tint(snap, r.rounded(), k, TINT * tone * s.a.pos);
                }
            }
            snap.save();
            if (k - 1.0).abs() > 1e-3 {
                let (cx, cy) = ((r.x + r.w * 0.5) as f32, (r.y + r.h * 0.5) as f32);
                snap.translate(&graphene::Point::new(cx, cy));
                snap.scale(k as f32, k as f32);
                snap.translate(&graphene::Point::new(-cx, -cy));
            }
            let filter = dim > 0.004 && !fades_itself(s.item.kind);
            if filter {
                snap.push_color_matrix(&saturation(1.0 - dim, 1.0 + DIM_GAIN * dim), &graphene::Vec4::zero());
            }
            self.view.draw(snap, s.view.widget(), s.a.pos * (1.0 - DIM_INK * dim));
            if filter {
                snap.pop();
            }
            snap.restore();
            self.view.draw(snap, &s.minus, s.a.pos * st.editing.pos);
        }
    }
}

/// El cristal de un widget. Los de fondo opaco solo lo tienen, detrás, al atenuarse.
fn slot_glass(s: &Slot, dim: f64) -> Option<GlassRegion> {
    let alpha = s.a.pos * if is_glass(s.item.kind) { 1.0 } else { dim };
    (alpha > 0.004).then(|| GlassRegion { clear: dim as f32, ..widget_glass(s.rect(), s.grow.pos, alpha) })
}

/// Matriz que deja `k` del color (`1` = todo, `0` = gris) y multiplica la luz por `gain`.
fn saturation(k: f64, gain: f64) -> graphene::Matrix {
    let (k, gain) = (k as f32, gain as f32);
    let part = |own: f32| (gain * (own + (1.0 - own) * k), gain * own * (1.0 - k));
    let ((r, r0), (g, g0), (b, b0)) = (part(LUMA.0 as f32), part(LUMA.1 as f32), part(LUMA.2 as f32));
    graphene::Matrix::from_float([r, r0, r0, 0.0, g0, g, g0, 0.0, b0, b0, b, 0.0, 0.0, 0.0, 0.0, 1.0])
}

impl Host for Desk {
    fn view(&self) -> gtk4::Widget {
        self.view.clone().upcast()
    }

    fn is_editing(&self) -> bool {
        EDITING.get()
    }

    /// Lo quita, con el agujero negro si está activado para las ventanas.
    fn remove_widget(self: Rc<Self>, id: u32) {
        let region = {
            let mut st = self.state.borrow_mut();
            let Some(s) = st.slots.iter_mut().find(|s| s.item.id == id && !s.gone && !s.swallowed) else { return };
            s.swallowed = self.window.is_visible() && DesktopDockConfig::load().black_hole_close_effect;
            s.swallowed.then(|| widget_glass(s.rect(), 1.0, 1.0))
        };
        if let Some(region) = region {
            let output = self.monitor.connector().map(|c| c.to_string());
            let _ = send_ipc_message(&IpcMessage::SwallowWidget { region, output });
            glib::timeout_add_local_once(COPYING, move || widget_store::edit(|cfg| cfg.remove(id)));
        } else {
            widget_store::edit(|cfg| cfg.remove(id));
        }
    }

    fn edit_all(&self) {
        crate::edit_desktop_widgets();
    }

    /// El teclado solo hace falta para buscar ciudad: con un clic en un widget, la app sigue activa.
    fn spot(&self, id: u32) -> Option<(gdk::Monitor, Rect)> {
        let st = self.state.borrow();
        let slot = st.slots.iter().find(|s| s.item.id == id && !s.gone)?;
        Some((self.monitor.clone(), slot.rect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widgets_dim_while_an_app_is_in_use() {
        let look = |dim| Look { shown: true, room: true, dim };
        assert!(look(0).dims(true, false) && !look(0).dims(false, false));
        assert!(look(1).dims(false, false));
        assert!(!look(2).dims(true, false));
        // Al editarlos se ven como son.
        assert!(!look(1).dims(true, true));
    }

    #[test]
    fn icons_only_make_room_for_the_widgets_in_view() {
        let mut cfg = DesktopDockConfig { widgets_on_desktop: false, widgets_in_stage_manager: true, ..Default::default() };
        cfg.stage_manager_enabled = false;
        assert!(Look::from(&cfg).shown && !Look::from(&cfg).room);
        cfg.stage_manager_enabled = true;
        assert!(Look::from(&cfg).room);
        cfg.widgets_in_stage_manager = false;
        assert!(!Look::from(&cfg).shown && !Look::from(&cfg).room);
    }

    #[test]
    fn compact_surface_bounds_shrink_single_and_multiple_widgets() {
        // Un solo widget mediano en pantalla 1280×800: superficie mínima en vez de pantalla completa.
        let one = [Rect::new(16.0, 55.57, 338.0, 158.0)];
        assert_eq!(
            compact_surface_mode(&one, (1280, 800), COMPACT_PAD),
            SurfaceMode::Compact { x: 12, y: 51, w: 346, h: 167 }
        );

        // Varios widgets: cubre su unión con margen y respeta los bordes de la pantalla.
        let two = [Rect::new(0.0, 38.0, 164.0, 164.0), Rect::new(1120.0, 640.0, 164.0, 164.0)];
        assert_eq!(
            compact_surface_mode(&two, (1280, 800), COMPACT_PAD),
            SurfaceMode::Compact { x: 0, y: 34, w: 1280, h: 766 }
        );

        // Si cubre toda la pantalla, pasa a FullScreen; sin rects, también FullScreen.
        let full = [Rect::new(0.0, 0.0, 1280.0, 800.0)];
        assert_eq!(compact_surface_mode(&full, (1280, 800), COMPACT_PAD), SurfaceMode::FullScreen);
        assert_eq!(compact_surface_mode(&[], (1280, 800), COMPACT_PAD), SurfaceMode::FullScreen);
    }
}

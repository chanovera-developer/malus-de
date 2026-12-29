//! Los widgets del centro: van debajo de las notificaciones, y en «Editar widgets» ocupan su sitio para
//! añadirlos, moverlos y quitarlos.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::{gdk, glib, graphene, gsk, Button, DrawingArea, DropTarget, GestureDrag, Label};
use malus_de_common::i18n::t;
use malus_de_common::config::{DesktopDockConfig, DockConfig, DockPosition, TOP_BAR_HEIGHT};
use malus_de_common::ipc::{send_ipc_message, GlassMaterial, GlassRegion, IpcMessage};
use malus_de_common::widgets::{arrange, nearest_place, WidgetItem, WidgetKind, WidgetSize};
use malus_de_widgets::paint::{is_glass, Action, EXPONENT, RADIUS};
use malus_de_widgets::WidgetView;

use super::{
    glass_region, paint_slab, shift, Center, CenterEvent, Pill, State, CARD_W, CARD_X, FOOTER_GAP, FOOTER_H, HOVER_OMEGA,
    MOVE_OMEGA, SLIDE_PX, VIEW_WIDTH,
};
use crate::stage::{height_for, place, Rect, Spring};
use crate::widget_menu::{self, Host};
use crate::{desktop, shelf_widget, widget_store};

/// Desde la barra superior hasta el primer widget si no hay nada encima.
const TOP: f64 = 10.0;
/// Lo que se separa «OK» del borde de abajo.
const DONE_BOTTOM: f64 = 40.0;
/// Botón «−»: lado, y su centro respecto a la esquina del widget.
pub const MINUS: f64 = 20.0;
pub const MINUS_AT: f64 = 6.0;
/// Velo oscuro de los widgets de cristal cuando no lo dibuja el compositor, para que su texto blanco se lea.
pub const TINT: f64 = 0.60;
/// Lo que hay que mover un widget para que se suelte de su sitio.
pub const LIFT_PX: f64 = 6.0;
/// Junto a los bordes de la pantalla, la franja en la que se desvanecen al desplazar la lista.
const FADE_TOP: f64 = 26.0;
const FADE_BOTTOM: f64 = 46.0;
/// Al arrastrar cerca de un borde la lista se desplaza: hasta dónde, y cuánto cada vez.
const NUDGE_EDGE: f64 = 48.0;
const NUDGE: f64 = 14.0;
/// Lo que tarda el compositor en copiar un widget antes de tragárselo (unos fotogramas).
pub const COPYING: Duration = Duration::from_millis(60);
/// Lo que el agujero negro tarda en tragárselo; hasta entonces los demás no ocupan su sitio.
const SWALLOWING: Duration = Duration::from_millis(520);

/// Un widget que se arrastra desde la galería: qué es y por dónde se tiene cogido (a tamaño real).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Carried {
    pub kind: WidgetKind,
    pub size: WidgetSize,
    pub grab: (f64, f64),
}

thread_local! {
    static CARRIED: Cell<Option<Carried>> = const { Cell::new(None) };
}

/// Lo que lleva el puntero (`None` = ya no lleva nada).
pub fn set_carried(carried: Option<Carried>) {
    CARRIED.set(carried);
    crate::desktop::set_receiving(carried.is_some());
    // Un widget de la galería no es para la bandeja de paso.
    malus_de_shelf::drag::set_quiet(carried.is_some());
}

pub fn carried() -> Option<Carried> {
    CARRIED.get()
}

struct Slot {
    item: WidgetItem,
    view: WidgetView,
    minus: Button,
    /// Desde el borde izquierdo de las tarjetas y el de arriba de la lista.
    x: Spring,
    y: Spring,
    grow: Spring,
    a: Spring,
    gone: bool,
    /// Se lo traga el agujero negro: hasta cuándo guarda su sitio.
    swallowed: Option<Instant>,
}

impl Slot {
    /// Ya no está, pero los demás esperan.
    fn keeps_place(&self) -> bool {
        self.gone && self.swallowed.is_some_and(|until| Instant::now() < until)
    }
}

/// El hueco en el que caería el que se arrastra.
struct Ghost {
    carried: Carried,
    view: WidgetView,
    at: usize,
    x: Spring,
    y: Spring,
    a: Spring,
    gone: bool,
}

/// Uno de los de la barra, cogido.
#[derive(Clone, Copy)]
struct Held {
    id: u32,
    at: usize,
}

pub(super) struct Bar {
    slots: Vec<Slot>,
    ghost: Option<Ghost>,
    held: Option<Held>,
    on: bool,
    /// `1` = editando.
    pub(super) editing: Spring,
    done: Pill,
    /// Centro de «OK»: abajo del todo, o debajo del último widget si no caben.
    done_y: Spring,
    hint: gtk4::Box,
    hint_a: Spring,
    /// Dónde empieza el primero.
    top: f64,
    bottom: f64,
}

/// Quién ocupa un puesto de la barra.
#[derive(Clone, Copy, PartialEq)]
enum Who {
    Slot(u32),
    Ghost,
}

impl Bar {
    pub(super) fn new(view: &crate::stage::Stage) -> Self {
        let done = Pill::new(FOOTER_H, false, Some(t("widgets.done")), 1.0, None);
        done.button.set_parent(view);
        done.button.set_child_visible(false);
        let hint = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).spacing(14).can_target(false).build();
        hint.append(&hint_sign());
        hint.append(
            &Label::builder()
                .label(t("widgets.drop_hint"))
                .css_classes(["nc-empty", "nc-widgets-hint"])
                .wrap(true)
                .justify(gtk4::Justification::Center)
                .max_width_chars(30)
                .halign(gtk4::Align::Center)
                .build(),
        );
        hint.set_parent(view);
        hint.set_child_visible(false);
        Self {
            slots: Vec::new(),
            ghost: None,
            held: None,
            on: false,
            editing: Spring::at(0.0),
            done,
            done_y: Spring::at(f64::NAN),
            hint,
            hint_a: Spring::at(0.0),
            top: TOP,
            bottom: TOP,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        widget_store::read(|cfg| cfg.items.is_empty())
    }

    pub(super) fn is_on(&self) -> bool {
        self.on
    }

    pub(super) fn end(&self) -> f64 {
        self.bottom
    }

    /// Dónde acababan las notificaciones, si había.
    pub(super) fn above(&self) -> Option<f64> {
        (self.top > TOP).then_some(self.top - WidgetSize::GAP)
    }

    pub(super) fn done_button(&self) -> &Button {
        &self.done.button
    }

    /// Los que se quedan, por orden, con el que se arrastra ya en su puesto.
    fn order(&self) -> Vec<(Who, WidgetSize)> {
        let held = self.held.map(|h| h.id);
        let mut out: Vec<(Who, WidgetSize)> = self
            .slots
            .iter()
            .filter(|s| (!s.gone || s.keeps_place()) && Some(s.item.id) != held)
            .map(|s| (Who::Slot(s.item.id), s.item.size))
            .collect();
        if let Some(h) = self.held {
            if let Some(s) = self.slots.iter().find(|s| s.item.id == h.id) {
                out.insert(h.at.min(out.len()), (Who::Slot(h.id), s.item.size));
            }
        }
        if let Some(g) = self.ghost.as_ref().filter(|g| !g.gone) {
            out.insert(g.at.min(out.len()), (Who::Ghost, g.carried.size));
        }
        out
    }

    /// Decide a dónde va cada uno. `above` = donde acaban las notificaciones (`None` si no hay). Devuelve
    /// dónde acaba el último.
    pub(super) fn retarget(&mut self, above: Option<f64>, view_h: f64) -> f64 {
        self.editing.target = f64::from(u8::from(self.on));
        let top = above.filter(|_| !self.on).map_or(TOP, |y| y + WidgetSize::GAP);
        self.top = top;
        let order = self.order();
        let sizes: Vec<WidgetSize> = order.iter().map(|o| o.1).collect();
        let (at, height) = arrange(&sizes);
        let held = self.held.map(|h| h.id);
        for ((who, _), (x, y)) in order.iter().zip(at) {
            let y = top + y;
            match who {
                // El cogido va con el puntero.
                Who::Slot(id) if Some(*id) == held => {}
                Who::Slot(id) => {
                    if let Some(s) = self.slots.iter_mut().find(|s| s.item.id == *id && !s.gone) {
                        if s.y.pos.is_nan() {
                            s.x.snap(x);
                            s.y.snap(y);
                        }
                        (s.x.target, s.y.target) = (x, y);
                        (s.a.target, s.grow.target) = (1.0, 1.0);
                    }
                }
                Who::Ghost => {
                    if let Some(g) = &mut self.ghost {
                        if g.y.pos.is_nan() || g.a.pos < 0.02 {
                            g.x.snap(x);
                            g.y.snap(y);
                        }
                        (g.x.target, g.y.target, g.a.target) = (x, y, 1.0);
                    }
                }
            }
        }
        for s in self.slots.iter_mut().filter(|s| s.gone) {
            (s.a.target, s.grow.target) = (0.0, if s.swallowed.is_some() { 1.0 } else { 0.8 });
        }
        if let Some(g) = self.ghost.as_mut().filter(|g| g.gone) {
            g.a.target = 0.0;
        }
        self.hint_a.target = f64::from(u8::from(self.on && order.is_empty()));
        self.done.retarget(false);
        self.bottom = top + height;
        self.done_y.target = (view_h - DONE_BOTTOM).max(self.bottom + FOOTER_GAP + FOOTER_H * 0.5);
        if self.done_y.pos.is_nan() || self.editing.pos <= 0.0 {
            self.done_y.snap(self.done_y.target);
        }
        self.bottom
    }

    pub(super) fn step(&mut self, dt: Option<f64>) -> bool {
        let mut moving = self.editing.step(dt, MOVE_OMEGA, 0.002);
        moving |= self.hint_a.step(dt, MOVE_OMEGA, 0.004);
        moving |= self.done.step(dt);
        moving |= self.done_y.step(dt, MOVE_OMEGA, 0.05);
        for s in &mut self.slots {
            for v in [&mut s.x, &mut s.y] {
                moving |= v.step(dt, MOVE_OMEGA, 0.05);
            }
            for v in [&mut s.grow, &mut s.a] {
                moving |= v.step(dt, MOVE_OMEGA, 0.004);
            }
            s.view.widget().set_child_visible(s.a.pos > 0.004);
            s.minus.set_child_visible(self.editing.pos > 0.02 && !s.gone);
        }
        if let Some(g) = &mut self.ghost {
            moving |= g.x.step(dt, MOVE_OMEGA, 0.05);
            moving |= g.y.step(dt, MOVE_OMEGA, 0.05);
            moving |= g.a.step(dt, HOVER_OMEGA * 1.4, 0.004);
        }
        self.done.button.set_child_visible(self.editing.pos > 0.02);
        self.hint.set_child_visible(self.hint_a.pos > 0.004);
        moving
    }

    /// Lo que ya se ha ido, para soltarlo fuera del préstamo.
    pub(super) fn take_gone(&mut self) -> Vec<gtk4::Widget> {
        let mut out = Vec::new();
        self.slots.retain(|s| {
            let done = s.gone && s.a.pos <= 0.004 && !s.keeps_place();
            if done {
                out.push(s.view.widget().clone().upcast());
                out.push(s.minus.clone().upcast());
            }
            !done
        });
        if self.ghost.as_ref().is_some_and(|g| g.gone && g.a.pos <= 0.004) {
            out.extend(self.ghost.take().map(|g| g.view.widget().clone().upcast()));
        }
        out
    }

    /// Los demás dejan de esperar a los que se está tragando el agujero negro.
    fn close_ranks(&mut self) {
        for s in self.slots.iter_mut().filter(|s| s.gone && s.swallowed.is_some()) {
            s.swallowed = Some(Instant::now());
        }
    }

    /// Los pone en el orden de `items`. Los que ya no están siguen detrás del que tenían delante.
    fn sort_slots(&mut self) {
        let ids: Vec<u32> = widget_store::read(|cfg| cfg.items.iter().map(|i| i.id).collect());
        let now: Vec<(u32, bool)> = self.slots.iter().map(|s| (s.item.id, s.gone)).collect();
        let mut slots: Vec<_> = ranks(&ids, &now).into_iter().zip(self.slots.drain(..)).collect();
        slots.sort_by_key(|(rank, _)| *rank);
        self.slots = slots.into_iter().map(|(_, s)| s).collect();
    }

    /// Lo que ocupan todas las cosas al editar, para saber cuánto se puede desplazar.
    pub(super) fn editing_height(&self) -> f64 {
        self.bottom + FOOTER_GAP * 2.0 + FOOTER_H
    }
}

/// Puesto de cada widget de `slots` (cuál es y si ya se ha ido) con el orden de `items`.
fn ranks(items: &[u32], slots: &[(u32, bool)]) -> Vec<(usize, bool)> {
    let mut last = 0;
    let rank = |&(id, gone): &(u32, bool)| {
        if let Some(at) = items.iter().position(|i| *i == id) {
            last = at + 1;
        }
        (last, gone)
    };
    slots.iter().map(rank).collect()
}

/// Unas tarjetas con un «+», como las de la galería.
fn hint_sign() -> DrawingArea {
    let area = DrawingArea::builder().content_width(46).content_height(38).halign(gtk4::Align::Center).build();
    area.set_draw_func(|_, cr, _, _| {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.84);
        cr.set_line_width(2.2);
        for (x, y, w, h) in [(2.0, 2.0, 19.0, 14.0), (2.0, 21.0, 19.0, 14.0), (26.0, 2.0, 18.0, 33.0)] {
            malus_de_ui::shape::squircle(cr, x, y, w, h, 5.0);
            let _ = cr.stroke();
        }
    });
    area
}

fn slot_rect(st: &State, s: &Slot) -> Rect {
    let (w, h) = s.item.size.pixels();
    let r = Rect::new(CARD_X + s.x.pos, s.y.pos, w, h);
    let k = s.grow.pos;
    shift(st, Rect::new(r.x + w * (1.0 - k) * 0.5, r.y + h * (1.0 - k) * 0.5, w * k, h * k))
}

fn ghost_rect(st: &State, g: &Ghost) -> Rect {
    let (w, h) = g.carried.size.pixels();
    shift(st, Rect::new(CARD_X + g.x.pos, g.y.pos, w, h))
}

/// Opacidad del cristal de un widget, que no puede desvanecerse por partes. `r` ya está en su sitio.
fn edge(st: &State, r: &Rect) -> f64 {
    super::edge_alpha(r.y, r.h, st.view_h)
}

/// Cuánto se nota el desvanecido de arriba y el de abajo: solo si queda algo más allá.
fn fades(st: &State) -> (f64, f64) {
    let left = st.max_scroll - st.scroll.pos;
    ((st.scroll.pos / FADE_TOP).clamp(0.0, 1.0), (left / FADE_BOTTOM).clamp(0.0, 1.0))
}

/// Lo que se pinte hasta el `pop` se desvanece hacia los bordes de la pantalla.
fn push_fades(st: &State, snap: &gtk4::Snapshot, (top, bottom): (f64, f64)) {
    let h = st.view_h.max(1.0);
    let stop = |y: f64, a: f64| gsk::ColorStop::new((y / h) as f32, gdk::RGBA::new(0.0, 0.0, 0.0, a as f32));
    snap.push_mask(gsk::MaskMode::Alpha);
    snap.append_linear_gradient(
        &graphene::Rect::new(0.0, 0.0, VIEW_WIDTH as f32, h as f32),
        &graphene::Point::new(0.0, 0.0),
        &graphene::Point::new(0.0, h as f32),
        &[stop(0.0, 1.0 - top), stop(FADE_TOP, 1.0), stop(h - FADE_BOTTOM, 1.0), stop(h, 1.0 - bottom)],
    );
    snap.pop();
}

fn done_rect(st: &State) -> Rect {
    let w = st.bar.done.full_width();
    let r = Rect::new(CARD_X + (CARD_W - w) * 0.5, st.bar.done_y.pos - FOOTER_H * 0.5, w, FOOTER_H);
    shift(st, r)
}

/// Un widget de cristal: el mismo que el de los controles del Centro de Control.
pub fn widget_glass(r: Rect, k: f64, alpha: f64) -> GlassRegion {
    GlassRegion {
        radius: (RADIUS * k) as f32,
        exponent: Some(EXPONENT as f32),
        material: GlassMaterial::Glass,
        ..glass_region(r.rounded(), alpha)
    }
}

/// Coloca los widgets, «−», «OK» y el aviso.
pub(super) fn layout(st: &State) {
    let bar = &st.bar;
    for s in &bar.slots {
        if s.view.widget().is_child_visible() {
            // A su tamaño: lo que crece o encoge se hace al pintar.
            let (w, h) = s.item.size.pixels();
            place(s.view.widget(), shift(st, Rect::new(CARD_X + s.x.pos, s.y.pos, w, h)));
        }
        if s.minus.is_child_visible() {
            let r = slot_rect(st, s);
            place(&s.minus, Rect::new(r.x + MINUS_AT - MINUS * 0.5, r.y + MINUS_AT - MINUS * 0.5, MINUS, MINUS));
        }
    }
    if let Some(g) = &bar.ghost {
        place(g.view.widget(), ghost_rect(st, g));
    }
    if bar.done.button.is_child_visible() {
        place(&bar.done.button, done_rect(st));
    }
    if bar.hint.is_child_visible() {
        let w = CARD_W - 40.0;
        let h = height_for(&bar.hint, w);
        let r = Rect::new(CARD_X + 20.0, 146.0, w, h);
        place(&bar.hint, Rect { x: r.x + st.slide.pos * SLIDE_PX, ..r });
    }
}

pub(super) fn regions(st: &State, add: &mut dyn FnMut(GlassRegion)) {
    let bar = &st.bar;
    if let Some(g) = &bar.ghost {
        let r = ghost_rect(st, g);
        add(widget_glass(r, 1.0, 0.8 * g.a.pos * edge(st, &r)));
    }
    let swallowed = |s: &Slot| s.gone && s.swallowed.is_some();
    for s in bar.slots.iter().filter(|s| is_glass(s.item.kind) && !swallowed(s)) {
        let r = slot_rect(st, s);
        add(widget_glass(r, s.grow.pos, s.a.pos * edge(st, &r)));
    }
    add(bar.done.glass(done_rect(st), bar.editing.pos));
}

/// `own_glass` = el compositor no pone el cristal.
pub(super) fn paint(center: &Center, st: &State, snap: &gtk4::Snapshot, own_glass: bool, dark: bool) {
    let (bar, view) = (&st.bar, &center.view);
    let held = bar.held.map(|h| h.id);
    let slab = |g: GlassRegion| {
        if own_glass {
            paint_slab(snap, &g, dark);
        }
    };
    let fades = fades(st);
    let faded = fades != (0.0, 0.0) && st.view_h > FADE_TOP + FADE_BOTTOM;
    if faded {
        push_fades(st, snap, fades);
    }
    if let Some(g) = &bar.ghost {
        let r = ghost_rect(st, g);
        let a = g.a.pos;
        slab(widget_glass(r, 1.0, 0.8 * a));
        if own_glass && is_glass(g.carried.kind) {
            tint(snap, r, 1.0, 0.3 * a);
        }
        view.draw(snap, g.view.widget(), 0.24 * a);
    }
    // El cogido, por encima de los demás.
    let mut order: Vec<&Slot> = bar.slots.iter().collect();
    order.sort_by_key(|s| Some(s.item.id) == held);
    for s in order {
        let r = slot_rect(st, s);
        let a = s.a.pos;
        if a < 0.004 || r.y > st.view_h || r.y + r.h < 0.0 {
            continue;
        }
        // Ya lo dibuja el compositor.
        if s.gone && s.swallowed.is_some() {
            continue;
        }
        if own_glass && is_glass(s.item.kind) {
            slab(widget_glass(r, s.grow.pos, a));
            tint(snap, r.rounded(), s.grow.pos, TINT * a);
        }
        let k = s.grow.pos;
        if (k - 1.0).abs() > 1e-3 {
            let (cx, cy) = ((r.x + r.w * 0.5) as f32, (r.y + r.h * 0.5) as f32);
            snap.save();
            snap.translate(&graphene::Point::new(cx, cy));
            snap.scale(k as f32, k as f32);
            snap.translate(&graphene::Point::new(-cx, -cy));
            view.draw(snap, s.view.widget(), a);
            snap.restore();
        } else {
            view.draw(snap, s.view.widget(), a);
        }
        view.draw(snap, &s.minus, a * bar.editing.pos);
    }
    if faded {
        snap.pop();
    }
    view.draw(snap, &bar.hint, bar.hint_a.pos);
    slab(bar.done.glass(done_rect(st), bar.editing.pos));
    view.draw(snap, &bar.done.button, bar.editing.pos);
}

pub fn tint(snap: &gtk4::Snapshot, r: Rect, k: f64, alpha: f64) {
    if alpha < 0.004 {
        return;
    }
    let cr = snap.append_cairo(&r.graphene());
    malus_de_ui::shape::superellipse(&cr, r.x, r.y, r.w, r.h, RADIUS * k, EXPONENT);
    cr.set_source_rgba(0.07, 0.07, 0.08, alpha);
    let _ = cr.fill();
}

impl Center {
    pub fn is_editing(&self) -> bool {
        self.state.borrow().bar.on
    }

    /// Entra o sale de «Editar widgets».
    pub fn set_editing(self: &Rc<Self>, on: bool) {
        {
            let mut st = self.state.borrow_mut();
            if st.bar.on == on {
                return;
            }
            st.bar.on = on;
            st.bar.held = None;
            if let Some(g) = &mut st.bar.ghost {
                g.gone = true;
            }
            st.drawer = None;
            st.hovered = None;
            st.scroll.target = 0.0;
        }
        self.kick();
    }

    /// Pone en pantalla los widgets guardados.
    pub(super) fn reload_widgets(self: &Rc<Self>) {
        widget_store::reload();
        self.sync_widgets(None);
    }

    /// Crea los que faltan y despide los que sobran. `from` = de dónde sale uno recién soltado.
    pub fn sync_widgets(self: &Rc<Self>, from: Option<(u32, f64, f64)>) {
        let items = widget_store::read(|cfg| cfg.items.clone());
        for item in &items {
            let old = {
                let mut st = self.state.borrow_mut();
                st.bar.slots.iter_mut().find(|s| s.item.id == item.id && !s.gone).map(|s| {
                    // Otro tamaño: entra uno nuevo en su sitio y este se va.
                    let same = s.item.size == item.size && s.item.kind == item.kind;
                    s.gone = !same;
                    if same {
                        s.item = item.clone();
                        s.view.set_item(item.clone());
                    }
                    (same, s.x.pos, s.y.pos)
                })
            };
            if matches!(old, Some((true, ..))) {
                continue;
            }
            let mut slot = self.build_slot(item);
            if let Some((_, x, y)) = old {
                (slot.x, slot.y) = (Spring::at(x), Spring::at(y));
            }
            if let Some((_, x, y)) = from.filter(|f| f.0 == item.id) {
                (slot.x, slot.y) = (Spring::at(x), Spring::at(y));
                (slot.a, slot.grow) = (Spring::at(1.0), Spring::at(1.0));
            }
            self.state.borrow_mut().bar.slots.push(slot);
        }
        {
            let mut st = self.state.borrow_mut();
            let bar = &mut st.bar;
            for s in &mut bar.slots {
                s.gone |= !items.iter().any(|i| i.id == s.item.id);
            }
            bar.sort_slots();
        }
        if self.window.is_visible() {
            self.retarget();
            self.kick();
        } else {
            self.advance(None);
        }
    }

    fn build_slot(self: &Rc<Self>, item: &WidgetItem) -> Slot {
        let view = WidgetView::new(item.clone(), false, 1.0);
        view.widget().set_parent(&self.view);
        let minus = minus_button();
        minus.set_parent(&self.view);
        let (weak, id) = (Rc::downgrade(self), item.id);
        minus.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.swallow_widget(id);
            }
        });
        Slot {
            item: item.clone(),
            view,
            minus,
            x: Spring::at(0.0),
            y: Spring::at(f64::NAN),
            grow: Spring::at(0.7),
            a: Spring::at(0.0),
            gone: false,
            swallowed: None,
        }
    }

    /// Lo quita, con el agujero negro si está activado para las ventanas.
    fn swallow_widget(self: &Rc<Self>, id: u32) {
        let swallow = self.window.is_visible() && DesktopDockConfig::load().black_hole_close_effect;
        let rect = {
            let mut st = self.state.borrow_mut();
            let at = st.bar.slots.iter().position(|s| s.item.id == id && !s.gone && s.swallowed.is_none());
            // Ya se está yendo.
            let Some(at) = at else { return };
            if swallow {
                st.bar.slots[at].swallowed = Some(Instant::now() + COPYING + SWALLOWING);
            }
            slot_rect(&st, &st.bar.slots[at]).rounded()
        };
        if !swallow {
            widget_store::edit(|cfg| cfg.remove(id));
            return;
        }
        let _ = send_ipc_message(&IpcMessage::SwallowWidget { region: widget_glass(rect, 1.0, 1.0), output: None });
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(COPYING, move || {
            widget_store::edit(|cfg| cfg.remove(id));
            glib::timeout_add_local_once(SWALLOWING, move || {
                if let Some(c) = weak.upgrade() {
                    c.retarget();
                    c.kick();
                }
            });
        });
    }

    /// Añade uno al final, y baja hasta él.
    pub fn add_widget(self: &Rc<Self>, kind: WidgetKind, size: WidgetSize) {
        widget_store::edit(|cfg| {
            cfg.insert(usize::MAX, WidgetItem::new(kind, size));
        });
        self.scroll_by(1e6, false);
    }

    /// El widget bajo un punto de la vista, con el punto dentro de él.
    fn widget_at(&self, x: f64, y: f64) -> Option<(u32, WidgetView, f64, f64)> {
        let st = self.state.borrow();
        st.bar.slots.iter().filter(|s| !s.gone).find_map(|s| {
            let r = slot_rect(&st, s);
            r.contains(x, y).then(|| (s.item.id, s.view.clone(), x - r.x, y - r.y))
        })
    }

    /// Un clic en un punto de la vista. `true` si era de un widget.
    pub(super) fn click_widget(self: &Rc<Self>, button: u32, x: f64, y: f64) -> bool {
        let Some((id, view, wx, wy)) = self.widget_at(x, y) else { return false };
        let host: Rc<dyn Host> = self.clone();
        match button {
            gdk::BUTTON_SECONDARY => widget_menu::show(&host, id, x, y),
            gdk::BUTTON_PRIMARY => {
                let action = view.action_at(wx, wy);
                let asks = action == Some(Action::ChooseCity);
                if asks {
                    widget_menu::edit_widget(&host, id);
                } else if let Some(action) = action.filter(|_| !self.is_editing()) {
                    if let Some(rest) = malus_de_widgets::view::handle(action) {
                        self.emit(CenterEvent::Widget(rest));
                    }
                }
            }
            _ => {}
        }
        true
    }

    /// Mover los que ya están y recibir los que llegan de la galería.
    pub(super) fn connect_widget_drags(self: &Rc<Self>) {
        let drag = GestureDrag::new();
        // Cuál, y por dónde se tiene cogido.
        let begun: Rc<Cell<Option<(u32, f64, f64)>>> = Rc::default();
        let (weak, grab) = (Rc::downgrade(self), begun.clone());
        drag.connect_drag_begin(move |_, x, y| {
            let found = weak.upgrade().filter(|c| c.is_editing()).and_then(|c| c.widget_at(x, y));
            grab.set(found.map(|w| (w.0, w.2, w.3)));
        });
        let (weak, grab) = (Rc::downgrade(self), begun.clone());
        drag.connect_drag_update(move |g, dx, dy| {
            let Some((c, (id, gx, gy))) = weak.upgrade().zip(grab.get()) else { return };
            let Some((x, y)) = g.start_point().map(|p| (p.0 + dx, p.1 + dy)) else { return };
            if !desktop::is_carrying() && dx.hypot(dy) < LIFT_PX {
                return;
            }
            g.set_state(gtk4::EventSequenceState::Claimed);
            if let Some((monitor, corner)) = c.on_monitor() {
                desktop::carry(id, &monitor, (corner.0 + x, corner.1 + y), (gx, gy));
            }
        });
        drag.connect_drag_end(move |_, _, _| {
            begun.set(None);
            desktop::let_go();
        });
        self.view.add_controller(drag);

        let drop = DropTarget::new(glib::types::Type::STRING, gdk::DragAction::COPY);
        let weak = Rc::downgrade(self);
        drop.connect_accept(move |_, _| CARRIED.get().is_some() && weak.upgrade().is_some_and(|c| c.is_editing()));
        let weak = Rc::downgrade(self);
        let hover = move |_: &DropTarget, x: f64, y: f64| {
            if let Some(c) = weak.upgrade() {
                c.nudge_scroll(y);
                c.hover_carried(x, y);
            }
            gdk::DragAction::COPY
        };
        let enter = hover.clone();
        drop.connect_enter(move |t, x, y| enter(t, x, y));
        drop.connect_motion(move |t, x, y| hover(t, x, y));
        let weak = Rc::downgrade(self);
        drop.connect_leave(move |_| {
            if let Some(c) = weak.upgrade() {
                c.forget_ghost();
            }
        });
        let weak = Rc::downgrade(self);
        drop.connect_drop(move |_, _, x, y| weak.upgrade().is_some_and(|c| c.drop_carried(x, y)));
        self.view.add_controller(drop);
        let weak = Rc::downgrade(self);
        shelf_widget::connect(&self.view, move |x, y| {
            let (_, view, x, y) = weak.upgrade().filter(|c| !c.is_editing())?.widget_at(x, y)?;
            Some((view, x, y))
        });
    }

    /// Desplaza la lista si lo que se arrastra está junto a un borde.
    fn nudge_scroll(self: &Rc<Self>, y: f64) {
        let view_h = self.state.borrow().view_h;
        if y < NUDGE_EDGE * 0.5 {
            self.scroll_by(-NUDGE, false);
        } else if y > view_h - NUDGE_EDGE {
            self.scroll_by(NUDGE, false);
        }
    }

    /// Su pantalla, y dónde está la esquina de la vista en ella.
    pub fn on_monitor(&self) -> Option<(gdk::Monitor, (f64, f64))> {
        let monitor = gdk::Display::default()?.monitor_at_surface(&self.window.surface()?)?;
        // El compositor la deja debajo de la barra de menús y junto al Dock, si está a la derecha.
        let dock = DockConfig::load_or_create_default();
        let beside = if dock.position == DockPosition::Right { dock.reserved() } else { 0 };
        let x = monitor.geometry().width() - beside - VIEW_WIDTH;
        Some((monitor, (f64::from(x), f64::from(TOP_BAR_HEIGHT))))
    }

    /// El widget `id` va cogido, con su esquina en (`x`, `y`) de la vista. Si estaba en el escritorio, se
    /// viene.
    pub fn hold_widget(self: &Rc<Self>, id: u32, x: f64, y: f64, pointer_y: f64) {
        self.nudge_scroll(pointer_y);
        let scroll = self.state.borrow().scroll.pos;
        let (x, y) = (x - CARD_X, y + scroll);
        if widget_store::read(|cfg| cfg.items.iter().all(|i| i.id != id)) {
            widget_store::change(|cfg| cfg.move_to_center(id));
            self.sync_widgets(Some((id, x, y)));
        }
        {
            let mut st = self.state.borrow_mut();
            let bar = &mut st.bar;
            bar.close_ranks();
            let Some(slot) = bar.slots.iter_mut().find(|s| s.item.id == id && !s.gone && s.swallowed.is_none()) else { return };
            slot.x.snap(x);
            slot.y.snap(y);
            slot.grow.target = 1.0;
            let size = slot.item.size;
            let others: Vec<WidgetSize> =
                bar.slots.iter().filter(|s| !s.gone && s.item.id != id).map(|s| s.item.size).collect();
            let at = nearest_place(&others, size, x, y - bar.top);
            bar.held = Some(Held { id, at });
        }
        self.kick();
    }

    pub fn holds(&self, id: u32) -> bool {
        self.state.borrow().bar.held.is_some_and(|h| h.id == id)
    }

    /// El cogido se ha soltado aquí.
    pub fn drop_held(self: &Rc<Self>) {
        let held = self.state.borrow_mut().bar.held.take();
        if let Some(h) = held {
            widget_store::edit(|cfg| cfg.move_to(h.id, h.at));
        }
    }

    /// El cogido se ha ido al escritorio: aquí no se desvanece, porque sigue a la vista allí.
    pub fn give_away(self: &Rc<Self>, id: u32) {
        {
            let mut st = self.state.borrow_mut();
            st.bar.held = None;
            if let Some(s) = st.bar.slots.iter_mut().find(|s| s.item.id == id) {
                s.a.snap(0.0);
                s.gone = true;
            }
        }
        self.sync_widgets(None);
    }

    /// El que llega de la galería pasa por encima: se le abre un hueco donde caería.
    fn hover_carried(self: &Rc<Self>, x: f64, y: f64) {
        let Some(carried) = CARRIED.get() else { return };
        let known = self.state.borrow().bar.ghost.as_ref().is_some_and(|g| g.carried.kind == carried.kind && g.carried.size == carried.size);
        if !known {
            let view = WidgetView::new(WidgetItem::new(carried.kind, carried.size), true, 1.0);
            view.widget().set_parent(&self.view);
            let ghost = Ghost {
                carried,
                view,
                at: 0,
                x: Spring::at(0.0),
                y: Spring::at(f64::NAN),
                a: Spring::at(0.0),
                gone: false,
            };
            let old = self.state.borrow_mut().bar.ghost.replace(ghost);
            if let Some(old) = old {
                old.view.widget().unparent();
            }
        }
        {
            let mut st = self.state.borrow_mut();
            let y = y + st.scroll.pos - st.bar.top;
            let bar = &mut st.bar;
            bar.close_ranks();
            let sizes: Vec<WidgetSize> = bar.slots.iter().filter(|s| !s.gone).map(|s| s.item.size).collect();
            if let Some(g) = &mut bar.ghost {
                g.gone = false;
                g.at = nearest_place(&sizes, carried.size, x - carried.grab.0 - CARD_X, y - carried.grab.1);
            }
        }
        self.kick();
    }

    fn forget_ghost(self: &Rc<Self>) {
        if let Some(g) = &mut self.state.borrow_mut().bar.ghost {
            g.gone = true;
        }
        self.kick();
    }

    fn drop_carried(self: &Rc<Self>, x: f64, y: f64) -> bool {
        self.hover_carried(x, y);
        let Some(c) = CARRIED.get() else { return false };
        let (at, scroll) = {
            let mut st = self.state.borrow_mut();
            let scroll = st.scroll.pos;
            let Some(g) = &mut st.bar.ghost else { return false };
            // El widget tapa el hueco en el mismo sitio: no hace falta que se desvanezca.
            g.gone = true;
            g.a.snap(0.0);
            (g.at, scroll)
        };
        // Se queda donde se ha soltado, y de ahí va a su puesto.
        let from = (x - c.grab.0 - CARD_X, y - c.grab.1 + scroll);
        let id = widget_store::change(|cfg| cfg.insert(at, WidgetItem::new(c.kind, c.size)));
        self.sync_widgets(Some((id, from.0, from.1)));
        true
    }

    /// Zona que recibe el puntero al editar: toda la franja.
    pub(super) fn editing_input(view_h: f64) -> [i32; 4] {
        let x = (CARD_X - 10.0) as i32;
        [x, 0, VIEW_WIDTH - x, view_h as i32]
    }
}

pub fn minus_button() -> Button {
    let sign = DrawingArea::builder().content_width(MINUS as i32).content_height(MINUS as i32).can_target(false).build();
    let button = Button::builder()
        .child(&sign)
        .css_classes(["nc-icon-button"])
        .has_frame(false)
        .focus_on_click(false)
        .build();
    button.update_property(&[gtk4::accessible::Property::Label(t("widgets.remove"))]);
    let weak = button.downgrade();
    sign.set_draw_func(move |_, cr, w, h| {
        let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        let hot = weak.upgrade().is_some_and(|b| b.state_flags().contains(gtk4::StateFlags::PRELIGHT));
        let v = if hot { 0.90 } else { 0.80 };
        cr.arc(cx, cy, cx - 0.5, 0.0, std::f64::consts::TAU);
        cr.set_source_rgba(v, v, v, 0.96);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.18);
        cr.set_line_width(0.5);
        let _ = cr.stroke();
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.66);
        cr.set_line_width(1.7);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.move_to(cx - 4.2, cy);
        cr.line_to(cx + 4.2, cy);
        let _ = cr.stroke();
    });
    button.connect_state_flags_changed(move |_, _| sign.queue_draw());
    button
}

impl Host for Center {
    fn view(&self) -> gtk4::Widget {
        self.view.clone().upcast()
    }

    fn is_editing(&self) -> bool {
        Self::is_editing(self)
    }

    fn remove_widget(self: Rc<Self>, id: u32) {
        self.swallow_widget(id);
    }

    fn edit_all(&self) {
        self.emit(CenterEvent::EditWidgets);
    }

    fn spot(&self, id: u32) -> Option<(gdk::Monitor, Rect)> {
        let (monitor, corner) = self.on_monitor()?;
        let st = self.state.borrow();
        let r = slot_rect(&st, st.bar.slots.iter().find(|s| s.item.id == id && !s.gone)?);
        Some((monitor, Rect::new(corner.0 + r.x, corner.1 + r.y, r.w, r.h)))
    }
}

#[cfg(test)]
mod tests {
    use super::ranks;

    fn sorted(items: &[u32], slots: &[(u32, bool)]) -> Vec<u32> {
        let mut out: Vec<_> = ranks(items, slots).into_iter().zip(slots.iter().map(|s| s.0)).collect();
        out.sort_by_key(|(rank, _)| *rank);
        out.into_iter().map(|(_, id)| id).collect()
    }

    #[test]
    fn a_swallowed_widget_keeps_its_place() {
        assert_eq!(sorted(&[1, 3], &[(1, false), (2, true), (3, false)]), [1, 2, 3]);
        assert_eq!(sorted(&[2, 3], &[(1, true), (2, false), (3, false)]), [1, 2, 3]);
        assert_eq!(sorted(&[1], &[(1, false), (2, true), (3, true)]), [1, 2, 3]);
        // Los nuevos llegan al final de la lista y van a su sitio.
        assert_eq!(sorted(&[1, 4, 3], &[(1, false), (3, false), (4, false)]), [1, 4, 3]);
    }
}

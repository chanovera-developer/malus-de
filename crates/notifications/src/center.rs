//! Lista del Centro de Notificaciones, con la forma y el comportamiento de macOS Tahoe (medidos
//! fotograma a fotograma sobre una grabación).
//!
//! Todo vive en una sola superficie fija a la derecha de la pantalla: nada se reconstruye al abrir,
//! desplegar, responder o descartar; cada pieza se mueve con su muelle. Las notificaciones de una
//! misma app forman una pila (la segunda asoma por debajo de la primera) que se despliega al pulsarla.
//!
//! El cristal de las tarjetas, las píldoras y el telón los dibuja el compositor a partir de las
//! regiones que se le mandan desde la misma colocación; aquí solo se pinta un fondo si no puede.

use gtk4::prelude::*;
use gtk4::{
    cairo, gdk, glib, graphene, gsk, Align, ApplicationWindow, Box as GtkBox, Button,
    EventControllerKey, EventControllerMotion, EventControllerScroll,
    EventControllerScrollFlags, GestureClick, Label, Orientation, Popover,
};
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{send_ipc_message, GlassMaterial, GlassRegion, IpcMessage};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

mod widget_bar;

pub use widget_bar::{
    carried, minus_button, set_carried, tint, widget_glass, Carried, LIFT_PX, MINUS, MINUS_AT, TINT, COPYING,
};

use malus_de_widgets::paint::Action;
use widget_bar::Bar;

use crate::history::{
    relative_time, split_subtitle, NotificationAction, NotificationGroup, NotificationRecord,
    INLINE_REPLY_ACTION,
};
use crate::stage::{
    glyph, height_for, natural_width, place, superellipse, Glyph, Rect, Spring, Stage,
};

/// Ancho de la superficie: las tarjetas, el margen de la derecha y el sitio de la ✕ que sobresale.
pub const VIEW_WIDTH: i32 = 376;
const CARD_X: f64 = 16.0;
const CARD_W: f64 = 344.0;
const CARD_RADIUS: f64 = 28.0;
const CARD_EXPONENT: f64 = 3.0;
/// Sin notificaciones la sombra baja un poco más que el pie.
const EMPTY_VEIL_EXTRA: f64 = 30.0;
/// Alto mínimo de la sombra al editar los widgets.
const EDITING_VEIL: f64 = 400.0;
/// Recorrido de la entrada desde el borde derecho.
const SLIDE_PX: f64 = VIEW_WIDTH as f64;

/// Desde el borde inferior de la barra superior hasta el título y la primera tarjeta.
const TITLE_Y: f64 = 22.0;
const FIRST_CARD_Y: f64 = 50.0;
const CARD_GAP: f64 = 6.0;
/// Fila «App · Mostrar menos · ✕» de un grupo desplegado: dónde empieza bajo la tarjeta anterior y
/// cuánto ocupa en total.
const GROUP_ROW_OFFSET: f64 = 23.0;
const GROUP_ROW_TOTAL: f64 = 50.0;
const AFTER_GROUP_GAP: f64 = 22.0;
/// Hoja de detrás en una pila.
const SHEET_PEEK: f64 = 8.0;
const SHEET_INSET: f64 = 8.6;
const SHEET_ALPHA: f64 = 0.6;
const FOOTER_GAP: f64 = 16.0;
const FOOTER_H: f64 = 24.0;
const FOOTER_PILL_GAP: f64 = 8.0;
const PILL_H: f64 = 20.0;
const FOCUS_H: f64 = 36.0;
/// Cuánto sobresale la ✕ de la esquina de la tarjeta.
const CLOSE_OUT: (f64, f64) = (6.0, 4.0);

/// Reparto de una tarjeta.
const PAD_Y: f64 = 12.0;
const TEXT_X: f64 = 58.0;
const BODY_W: f64 = 258.0;
const TITLE_LINE: f64 = 17.0;
const BODY_LINE: f64 = 16.0;
const TIME_RIGHT: f64 = 14.5;
const MIN_CARD_H: f64 = 58.0;
const ACTION_H: f64 = 22.0;
const ACTION_MARGIN: f64 = 10.0;
/// Cajón de respuesta: campo y botón, medidos desde la línea que lo separa.
const REPLY_FIELD: (f64, f64) = (13.5, 26.5);
const REPLY_SEND_Y: f64 = 49.5;
const REPLY_H: f64 = 81.5;
const DRAWER_INSET: f64 = 12.0;
/// Pregunta «¿Seguir recibiendo…?»: dónde empieza el texto y su ancho máximo.
const ASK_TOP: f64 = 14.0;
const ASK_W: f64 = 284.0;

/// Frecuencias (1/s) de los muelles.
const MOVE_OMEGA: f64 = 20.0;
const DRAWER_OMEGA: f64 = 25.0;
const HOVER_OMEGA: f64 = 16.0;
const CLOSE_OMEGA: f64 = 60.0;
/// Descarte: distancia que se va a la derecha y retardo entre tarjetas al borrar varias.
const DISMISS_PX: f64 = 120.0;
const DISMISS_STAGGER: f64 = 0.028;
/// Margen junto a los bordes de la pantalla donde las tarjetas se desvanecen al desplazar la lista.
const EDGE: f64 = 4.0;

/// Lo que pide el usuario desde la lista. El historial lo lleva quien escucha.
#[derive(Debug, Clone, PartialEq)]
pub enum CenterEvent {
    /// Se despliega o se recoge un grupo: recogido puede enseñar su resumen.
    Unfolded,
    Activate(u32),
    Action { id: u32, key: String },
    Reply { id: u32, text: String },
    Dismiss(Vec<u32>),
    ClearAll,
    EditWidgets,
    /// «OK», Escape o cerrar el centro con la edición abierta.
    EditDone,
    /// Un clic en un widget.
    Widget(Action),
    FocusOff,
    NotificationSettings,
    MuteApp(u32),
    /// «Conservar…»: seguir igual, o solo en la lista.
    KeepApp { id: u32, quietly: bool },
}

thread_local! {
    static LAST_SENT: RefCell<Vec<GlassRegion>> = const { RefCell::new(Vec::new()) };
    /// El compositor sabe dibujar el cristal (se confirma cada vez que se abre).
    static COMPOSITOR_GLASS: Cell<bool> = const { Cell::new(true) };
}

fn send_glass(regions: Vec<GlassRegion>) {
    let changed = LAST_SENT.with(|last| {
        let mut last = last.borrow_mut();
        let changed = *last != regions;
        last.clone_from(&regions);
        changed
    });
    if changed {
        let _ = send_ipc_message(&IpcMessage::SetNotificationCenterGlassRegions { regions });
    }
}

/// Si el compositor sabe dibujar el cristal de las tarjetas.
pub fn compositor_glass() -> bool {
    COMPOSITOR_GLASS.get()
}

/// Los cristales de la lista los pinta ella, y no el compositor.
pub fn own_glass() -> bool {
    !COMPOSITOR_GLASS.get()
}

/// Lo que contesta el compositor cuando se le anuncia el primer cristal. Devuelve si ha cambiado.
pub fn set_compositor_glass(ready: bool) -> bool {
    COMPOSITOR_GLASS.replace(ready) != ready
}

// ── Píldoras ────────────────────────────────────────────────────────────────────────────────────

/// Botón de cristal: una píldora con texto, un círculo con ✕, o una ✕ que al pasar el ratón crece
/// hasta decir «Borrar todo».
struct Pill {
    button: Button,
    height: f64,
    cross: bool,
    text: Option<Label>,
    /// Crece: hacia la derecha (`1`) o hacia la izquierda (`-1`).
    side: f64,
    grow: Spring,
    shared_grow: Rc<Cell<f64>>,
    hover: Spring,
}

impl Pill {
    fn new(height: f64, cross: bool, text: Option<&str>, side: f64, name: Option<&str>) -> Self {
        let stage = Stage::new(-1, height as i32);
        let shared_grow = Rc::new(Cell::new(0.0));
        let label = text.map(|s| {
            let l = Label::builder().label(s).css_classes(["nc-pill-label"]).build();
            l.set_parent(&stage);
            l
        });
        let icon = cross.then(|| {
            let g = glyph(Glyph::Cross, Rc::new(Cell::new(0.0)));
            g.set_parent(&stage);
            g
        });
        {
            let (label, icon) = (label.clone(), icon.clone());
            stage.set_layout(move |w, h| {
                if let Some(l) = &label {
                    let lw = natural_width(l);
                    let lh = height_for(l, lw);
                    let y = (h as f64 - lh) * 0.5;
                    place(l, Rect::new((w as f64 - lw) * 0.5, y, lw, lh));
                }
                if let Some(g) = &icon {
                    let x = if side < 0.0 { (w - h) as f64 } else { 0.0 };
                    place(g, Rect::new(x, 0.0, h as f64, h as f64));
                }
            });
        }
        {
            let (weak, grow) = (stage.downgrade(), shared_grow.clone());
            stage.set_paint(move |snap| {
                let Some(stage) = weak.upgrade() else { return };
                let g: f64 = grow.get();
                if let Some(i) = &icon {
                    stage.draw(snap, i, (1.0 - g * 2.5).max(0.0));
                }
                if let Some(l) = &label {
                    let a = if cross { (g * 2.0 - 1.0).max(0.0) } else { 1.0 };
                    stage.draw(snap, l, a);
                }
            });
        }
        stage.set_overflow(gtk4::Overflow::Hidden);
        let text = stage.first_child().and_downcast::<Label>();
        let button = Button::builder()
            .child(&stage)
            .css_classes(["nc-pill"])
            .has_frame(false)
            .focus_on_click(false)
            .build();
        if let Some(name) = name {
            button.update_property(&[gtk4::accessible::Property::Label(name)]);
        }
        Self {
            button,
            height,
            cross,
            text,
            side,
            grow: Spring::at(0.0),
            shared_grow,
            hover: Spring::at(0.0),
        }
    }

    fn full_width(&self) -> f64 {
        self.text.as_ref().map_or(self.height, |l| natural_width(l) + 20.0)
    }

    fn width(&self) -> f64 {
        if !self.cross {
            return self.full_width();
        }
        self.height + (self.full_width() - self.height) * self.grow.pos.clamp(0.0, 1.0)
    }

    /// Rectángulo de la píldora cuyo círculo sin crecer está en (`x`, `y`).
    fn rect_at(&self, x: f64, y: f64) -> Rect {
        let w = self.width();
        let x = if self.side < 0.0 { x + self.height - w } else { x };
        Rect::new(x, y, w, self.height)
    }

    fn retarget(&mut self, may_grow: bool) {
        let hot = self.button.state_flags().contains(gtk4::StateFlags::PRELIGHT);
        self.hover.target = f64::from(u8::from(hot));
        self.grow.target = f64::from(u8::from(hot && may_grow && self.text.is_some()));
    }

    fn step(&mut self, dt: Option<f64>) -> bool {
        let a = self.grow.step(dt, DRAWER_OMEGA, 0.004);
        let b = self.hover.step(dt, HOVER_OMEGA, 0.004);
        if self.shared_grow.replace(self.grow.pos) != self.grow.pos {
            if let Some(stage) = self.button.child() {
                stage.queue_draw();
            }
        }
        a || b
    }

    fn glass(&self, r: Rect, alpha: f64) -> GlassRegion {
        GlassRegion { hover: self.hover.pos as f32, ..capsule_region(r.rounded(), alpha) }
    }
}

fn glass_region(r: Rect, alpha: f64) -> GlassRegion {
    GlassRegion {
        x: r.x as i32,
        y: r.y as i32,
        width: r.w as i32,
        height: r.h as i32,
        radius: CARD_RADIUS as f32,
        exponent: Some(CARD_EXPONENT as f32),
        fade: (1.0 - alpha.clamp(0.0, 1.0)) as f32,
        material: GlassMaterial::Card,
        ..Default::default()
    }
}

/// Botones y píldoras: extremos de círculo, no de superelipse como las tarjetas.
fn capsule_region(r: Rect, alpha: f64) -> GlassRegion {
    GlassRegion {
        radius: (r.h * 0.5) as f32,
        is_capsule: true,
        exponent: Some(2.0),
        ..glass_region(r, alpha)
    }
}

// ── Tarjetas ────────────────────────────────────────────────────────────────────────────────────

/// Lo que se abre por debajo del texto de una tarjeta.
enum Drawer {
    None,
    Reply { field: gtk4::Text, send: Button },
    Options(Vec<Button>),
    /// «¿Seguir recibiendo notificaciones de…?». Está siempre abierto.
    Ask { question: Label, keep: Button, stop: Button },
}

impl Drawer {
    /// Altura de los botones bajo la pregunta, desde el principio del cajón.
    fn ask_buttons_y(question: &Label) -> f64 {
        ASK_TOP + height_for(question, ASK_W) + 13.0
    }

    fn height(&self) -> f64 {
        match self {
            Drawer::None => 0.0,
            Drawer::Reply { .. } => REPLY_H,
            Drawer::Options(buttons) => {
                let rows = buttons.len().div_ceil(2) as f64;
                DRAWER_INSET * 2.0 + rows * ACTION_H + (rows - 1.0) * 8.0
            }
            Drawer::Ask { question, .. } => Self::ask_buttons_y(question) + ACTION_H + 11.5,
        }
    }
}

struct Card {
    rec: NotificationRecord,
    /// Posición en la lista: grupo y puesto dentro de él (`0` = la más reciente).
    slot: (usize, usize),
    body: Stage,
    icon: gtk4::Widget,
    icon_size: f64,
    icon_over: f64,
    title: Label,
    subtitle: Option<Label>,
    text: Option<Label>,
    time: Label,
    action: Button,
    chevron: Button,
    turn: Rc<Cell<f64>>,
    dots: Button,
    drawer: Drawer,
    close: Pill,
    /// Alto sin el cajón.
    base_h: f64,
    x: Spring,
    y: Spring,
    h: Spring,
    inset: Spring,
    glass: Spring,
    content: Spring,
    hover: Spring,
    close_a: Spring,
    open: Spring,
    /// Se está yendo; `delay` = cuánto falta para que empiece.
    gone: bool,
    delay: f64,
}

impl Card {
    fn rect(&self) -> Rect {
        Rect::new(
            CARD_X + self.x.pos + self.inset.pos,
            self.y.pos,
            CARD_W - self.inset.pos * 2.0,
            self.h.pos,
        )
    }

    fn close_rect(&self) -> Rect {
        self.close.rect_at(
            CARD_X + self.x.pos - CLOSE_OUT.0,
            self.y.pos - CLOSE_OUT.1,
        )
    }

    /// GTK guarda la colocación y el dibujo de cada widget: si cambia algo de dentro sin cambiar el
    /// tamaño hay que decírselo.
    fn redraw(&self) {
        self.body.queue_allocate();
        self.body.queue_draw();
    }

    fn measure(&mut self) {
        let lines = if self.subtitle.is_some() { 2.0 } else { 1.0 };
        let text = self.text.as_ref().map_or(0.0, |l| height_for(l, BODY_W));
        let base_h = (PAD_Y * 2.0 + TITLE_LINE * lines + text).max(MIN_CARD_H);
        if base_h != self.base_h {
            self.base_h = base_h;
            self.redraw();
        }
    }

    fn step(&mut self, dt: Option<f64>) -> bool {
        if self.gone && self.delay > 0.0 {
            match dt {
                Some(dt) => {
                    self.delay -= dt;
                    return true;
                }
                None => self.delay = 0.0,
            }
        }
        if self.gone {
            self.x.target = DISMISS_PX;
            self.glass.target = 0.0;
            self.content.target = 0.0;
        }
        let mut moving = false;
        for s in [&mut self.x, &mut self.y, &mut self.inset] {
            moving |= s.step(dt, MOVE_OMEGA, 0.05);
        }
        let before = (self.hover.pos, self.open.pos, self.h.pos);
        // El alto acompaña al cajón, que es más rápido que el resto.
        let h_omega = if self.open.pos != self.open.target { DRAWER_OMEGA } else { MOVE_OMEGA };
        moving |= self.h.step(dt, h_omega, 0.05);
        moving |= self.glass.step(dt, MOVE_OMEGA, 0.004);
        // Al irse, el texto se apaga antes: la de abajo sube y se cruzaría con el suyo.
        let content_omega = if self.gone { MOVE_OMEGA * 2.2 } else { MOVE_OMEGA };
        moving |= self.content.step(dt, content_omega, 0.004);
        moving |= self.hover.step(dt, HOVER_OMEGA, 0.004);
        moving |= self.close_a.step(dt, CLOSE_OMEGA, 0.004);
        moving |= self.open.step(dt, DRAWER_OMEGA, 0.002);
        moving |= self.close.step(dt);
        if before != (self.hover.pos, self.open.pos, self.h.pos) {
            self.redraw();
        }
        if self.turn.replace(self.open.pos) != self.open.pos {
            if let Some(arrow) = self.chevron.child() {
                arrow.queue_draw();
            }
        }
        moving
    }

    /// Dónde va la píldora de acción, en coordenadas de la tarjeta.
    fn action_rect(&self) -> Rect {
        let w = natural_width(&self.action).max(ACTION_H);
        Rect::new(
            CARD_W - ACTION_MARGIN - w,
            self.base_h - ACTION_MARGIN - ACTION_H,
            w,
            ACTION_H,
        )
    }

    fn layout_body(&self) {
        let y = ((self.base_h - self.icon_size) * 0.5).round();
        // Centrado a 29 pt del borde; el distintivo de la app sobresale un poco del avatar.
        let side = self.icon_size + self.icon_over;
        place(&self.icon, Rect::new(29.0 - self.icon_size * 0.5, y, side, side));

        let time_w = natural_width(&self.time);
        let time_x = CARD_W - TIME_RIGHT - time_w;
        let time_h = height_for(&self.time, time_w);
        place(
            &self.time,
            Rect::new(time_x, PAD_Y + (TITLE_LINE - time_h) * 0.5, time_w, time_h),
        );
        let title_w = natural_width(&self.title).min(time_x - 8.0 - TEXT_X);
        place(&self.title, Rect::new(TEXT_X, PAD_Y, title_w, TITLE_LINE));
        let mut y = PAD_Y + TITLE_LINE;
        if let Some(l) = &self.subtitle {
            let w = natural_width(l).min(BODY_W);
            place(l, Rect::new(TEXT_X, y, w, TITLE_LINE));
            y += TITLE_LINE;
        }
        if let Some(l) = &self.text {
            place(l, Rect::new(TEXT_X, y, BODY_W, height_for(l, BODY_W)));
        }
        place(&self.action, self.action_rect());
        // Centros medidos: ⌄ a 16,5 pt del borde derecho y ⋯ 22,5 más a la izquierda.
        place(&self.chevron, Rect::new(CARD_W - 16.5 - 11.0, 5.5, 22.0, 22.0));
        place(&self.dots, Rect::new(CARD_W - 39.0 - 11.0, 5.5, 22.0, 22.0));

        let inner = CARD_W - DRAWER_INSET * 2.0;
        match &self.drawer {
            Drawer::None => {}
            Drawer::Reply { field, send } => {
                let (fy, fh) = REPLY_FIELD;
                let lh = height_for(field, inner - 16.0).min(fh);
                place(
                    field,
                    Rect::new(
                        DRAWER_INSET + 8.0,
                        self.base_h + fy + (fh - lh) * 0.5,
                        inner - 16.0,
                        lh,
                    ),
                );
                place(
                    send,
                    Rect::new(DRAWER_INSET, self.base_h + REPLY_SEND_Y, inner, ACTION_H),
                );
            }
            Drawer::Options(buttons) => {
                for (i, r) in option_rects(buttons.len()).into_iter().enumerate() {
                    place(&buttons[i], Rect { y: r.y + self.base_h, ..r });
                }
            }
            Drawer::Ask { question, keep, stop } => {
                let h = height_for(question, ASK_W);
                place(question, Rect::new(DRAWER_INSET, self.base_h + ASK_TOP, ASK_W, h));
                let y = self.base_h + Drawer::ask_buttons_y(question);
                for (b, r) in [keep, stop].into_iter().zip(option_rects(2)) {
                    place(b, Rect { y, ..r });
                }
            }
        }
    }

    fn paint_body(&self, snap: &gtk4::Snapshot, dark: bool) {
        let body = &self.body;
        let open = self.open.pos.clamp(0.0, 1.0);
        let hover = self.hover.pos.clamp(0.0, 1.0);
        let ink = |a: f64| if dark { (1.0, 1.0, 1.0, a) } else { (0.0, 0.0, 0.0, a) };
        if open > 0.004 {
            let cr = snap.append_cairo(&graphene::Rect::new(
                0.0,
                0.0,
                CARD_W as f32,
                self.h.pos as f32 + 1.0,
            ));
            let set = |(r, g, b, a): (f64, f64, f64, f64)| cr.set_source_rgba(r, g, b, a * open);
            match &self.drawer {
                Drawer::None => {}
                Drawer::Reply { .. } => {
                    set(ink(0.14));
                    let w = CARD_W - DRAWER_INSET * 2.0;
                    cr.rectangle(DRAWER_INSET, self.base_h, w, 1.0);
                    let _ = cr.fill();
                    let field = Rect::new(
                        DRAWER_INSET + 0.5,
                        self.base_h + REPLY_FIELD.0,
                        w - 1.0,
                        REPLY_FIELD.1,
                    );
                    superellipse(&cr, field, 6.0, malus_de_ui::tokens::SQUIRCLE_EXPONENT);
                    set(if dark { (0.10, 0.10, 0.12, 0.85) } else { (1.0, 1.0, 1.0, 1.0) });
                    let _ = cr.fill_preserve();
                    set(ink(0.45));
                    cr.set_line_width(0.75);
                    let _ = cr.stroke();
                }
                Drawer::Options(_) | Drawer::Ask { .. } => {
                    // Banda más oscura hasta el pie, recortada a la silueta de la tarjeta.
                    let _ = cr.save();
                    let whole = Rect::new(0.0, 0.0, CARD_W, self.h.pos.round());
                    superellipse(&cr, whole, CARD_RADIUS, CARD_EXPONENT);
                    cr.clip();
                    set(ink(if dark { 0.06 } else { 0.13 }));
                    cr.rectangle(0.0, self.base_h, CARD_W, self.h.pos);
                    let _ = cr.fill();
                    set(ink(0.14));
                    cr.rectangle(0.0, self.base_h, CARD_W, 1.0);
                    let _ = cr.fill();
                    let _ = cr.restore();
                }
            }
        }
        body.draw(snap, &self.icon, 1.0);
        body.draw(snap, &self.title, 1.0);
        if let Some(l) = &self.subtitle {
            body.draw(snap, l, 1.0);
        }
        // La pregunta ya trae sus botones: con el ratón encima la hora se queda y no sale píldora.
        let asks = self.asks();
        let hover = if asks { 0.0 } else { hover };
        let quiet = if asks { 1.0 } else { 1.0 - open };
        body.draw(snap, &self.time, (1.0 - hover) * quiet);

        let pill = hover * quiet;
        if let Some(l) = &self.text {
            if pill < 0.004 {
                body.draw(snap, l, 1.0);
            } else {
                // Las líneas que quedan bajo la píldora se desvanecen antes de tocarla.
                let r = self.action_rect();
                let (w, h) = (CARD_W as f32, self.h.pos as f32);
                let lines_y = PAD_Y + TITLE_LINE * if self.subtitle.is_some() { 2.0 } else { 1.0 };
                let split = lines_y + first_line_under(r.y - lines_y) * BODY_LINE;
                let split = split as f32;
                snap.push_clip(&graphene::Rect::new(0.0, 0.0, w, split));
                body.draw(snap, l, 1.0);
                snap.pop();
                snap.push_clip(&graphene::Rect::new(0.0, split, w, (h - split).max(0.0)));
                snap.push_mask(gsk::MaskMode::Alpha);
                let stop = |x: f64, a: f64| {
                    gsk::ColorStop::new(
                        (x / CARD_W) as f32,
                        gdk::RGBA::new(0.0, 0.0, 0.0, a as f32),
                    )
                };
                snap.append_linear_gradient(
                    &graphene::Rect::new(0.0, 0.0, w, h.max(1.0)),
                    &graphene::Point::new(0.0, 0.0),
                    &graphene::Point::new(w, 0.0),
                    &[stop(0.0, 1.0), stop(r.x - 30.0, 1.0), stop(r.x - 4.0, 1.0 - pill)],
                );
                snap.pop();
                body.draw(snap, l, 1.0);
                snap.pop();
                snap.pop();
            }
        }
        body.draw(snap, &self.action, pill);
        body.draw(snap, &self.chevron, hover.max(1.0 - quiet));
        body.draw(snap, &self.dots, 1.0 - quiet);
        match &self.drawer {
            Drawer::None => {}
            Drawer::Reply { field, send } => {
                body.draw(snap, field, open);
                body.draw(snap, send, open);
            }
            Drawer::Options(buttons) => {
                for b in buttons {
                    body.draw(snap, b, open);
                }
            }
            Drawer::Ask { question, keep, stop } => {
                body.draw(snap, question, open);
                body.draw(snap, keep, open);
                body.draw(snap, stop, open);
            }
        }
    }

    fn asks(&self) -> bool {
        matches!(self.drawer, Drawer::Ask { .. })
    }

    /// Botones que responden al ratón y al teclado: solo los que se ven.
    fn sync_children(&self) {
        let seen = self.content.pos > 0.004;
        self.body.set_child_visible(seen);
        let hot = self.hover.target > 0.5;
        let open = self.open.target > 0.5;
        let has_drawer = !matches!(self.drawer, Drawer::None) && !self.asks();
        self.action.set_child_visible((hot || self.hover.pos > 0.02) && !open);
        self.chevron.set_child_visible(has_drawer && (hot || open || self.hover.pos > 0.02));
        self.dots.set_child_visible(open && has_drawer);
        self.close.button.set_child_visible(self.close_a.pos > 0.02 && self.glass.pos > 0.02);
        let drawer_seen = open || self.open.pos > 0.004;
        match &self.drawer {
            Drawer::None => {}
            Drawer::Reply { field, send } => {
                field.set_child_visible(drawer_seen);
                send.set_child_visible(drawer_seen);
            }
            Drawer::Options(buttons) => {
                buttons.iter().for_each(|b| b.set_child_visible(drawer_seen));
            }
            Drawer::Ask { question, keep, stop } => {
                question.set_child_visible(drawer_seen);
                keep.set_child_visible(drawer_seen);
                stop.set_child_visible(drawer_seen);
            }
        }
    }
}

/// Primera línea del cuerpo que pisa la píldora, que empieza a `y` del texto. Rozarla por abajo (los
/// rasgos de la «g») no cuenta.
fn first_line_under(y: f64) -> f64 {
    ((y + 5.0) / BODY_LINE).floor().max(0.0)
}

/// Botones del cajón de opciones: de dos en dos, y el último solo ocupa todo el ancho.
fn option_rects(n: usize) -> Vec<Rect> {
    let inner = CARD_W - DRAWER_INSET * 2.0;
    let half = (inner - 8.0) * 0.5;
    (0..n)
        .map(|i| {
            let (row, col) = ((i / 2) as f64, (i % 2) as f64);
            let alone = i + 1 == n && n % 2 == 1;
            Rect::new(
                DRAWER_INSET + col * (half + 8.0),
                DRAWER_INSET + row * (ACTION_H + 8.0),
                if alone { inner } else { half },
                ACTION_H,
            )
        })
        .collect()
}

// ── Cabeceras de grupo ──────────────────────────────────────────────────────────────────────────

struct Header {
    group: String,
    title: Label,
    less: Pill,
    clear: Pill,
    y: Spring,
    alpha: Spring,
}

struct FocusBar {
    row: GtkBox,
    label: Label,
    active: bool,
    alpha: Spring,
}

// ── Estado ──────────────────────────────────────────────────────────────────────────────────────

struct State {
    cards: Vec<Card>,
    headers: Vec<Header>,
    groups: Vec<String>,
    expanded: HashSet<String>,
    focus: FocusBar,
    title: Label,
    title_a: Spring,
    /// Opacidad de la ✕ del pie: sin notificaciones no hay nada que apartar y solo queda la píldora.
    dismiss_a: Spring,
    clear: Pill,
    edit: Pill,
    dismiss: Pill,
    footer_y: Spring,
    empty: Label,
    empty_a: Spring,
    hovered: Option<u32>,
    /// Tarjeta con el cajón abierto.
    drawer: Option<u32>,
    /// `0` = en su sitio, `1` = fuera de la pantalla.
    slide: Spring,
    scroll: Spring,
    max_scroll: f64,
    view_h: f64,
    bar: Bar,
}

/// Dónde queda cada cosa cuando todo se detiene.
#[derive(Debug, Default, PartialEq)]
struct Plan {
    /// (y, alto, hundida en la pila) de cada tarjeta que se queda.
    cards: Vec<(f64, f64, Depth)>,
    /// y de la fila de cada grupo.
    headers: Vec<f64>,
    footer_y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Depth {
    #[default]
    Front,
    /// Asoma por debajo de la primera.
    Sheet,
    Hidden,
}

/// Coloca los grupos (alto de cada tarjeta y si está desplegado) uno debajo de otro.
fn plan(groups: &[(Vec<f64>, bool)], focus: bool) -> Plan {
    let mut out = Plan::default();
    let mut bottom = FIRST_CARD_Y - CARD_GAP;
    let mut gap = CARD_GAP;
    if focus {
        bottom += CARD_GAP + FOCUS_H;
    }
    for (heights, expanded) in groups {
        out.headers.push(bottom + GROUP_ROW_OFFSET);
        if *expanded && heights.len() > 1 {
            let mut y = bottom + GROUP_ROW_TOTAL;
            for h in heights {
                out.cards.push((y, *h, Depth::Front));
                bottom = y + h;
                y = bottom + CARD_GAP;
            }
            gap = AFTER_GROUP_GAP;
        } else if let Some(front) = heights.first() {
            let y = bottom + gap;
            bottom = y + front;
            out.cards.push((y, *front, Depth::Front));
            for i in 1..heights.len() {
                let depth = if i == 1 { Depth::Sheet } else { Depth::Hidden };
                out.cards.push((y + SHEET_PEEK, *front, depth));
            }
            if heights.len() > 1 {
                bottom += SHEET_PEEK;
            }
            gap = CARD_GAP;
        }
    }
    out.footer_y = bottom + FOOTER_GAP;
    out
}

/// Cuánto se ve algo que ocupa de `y` a `y + h` al acercarse a los bordes de una vista de alto `view`.
fn edge_alpha(y: f64, h: f64, view: f64) -> f64 {
    let run = (h * 0.7).max(1.0);
    let top = 1.0 - (EDGE - y) / run;
    let bottom = 1.0 - (y + h - (view - EDGE)) / run;
    top.min(bottom).clamp(0.0, 1.0)
}

pub struct Center {
    pub window: ApplicationWindow,
    view: Stage,
    state: RefCell<State>,
    open: Cell<bool>,
    dark: Cell<bool>,
    ticking: Cell<bool>,
    last_us: Cell<i64>,
    input: Cell<[i32; 8]>,
    pointer: Cell<Option<(f64, f64)>>,
    on_event: Rc<dyn Fn(CenterEvent)>,
}

impl Center {
    /// Monta la lista dentro de `window`, vacía y cerrada.
    pub fn new(window: &ApplicationWindow, on_event: impl Fn(CenterEvent) + 'static) -> Rc<Self> {
        let view = Stage::new(VIEW_WIDTH, 0);
        view.add_css_class("nc-view");
        view.set_overflow(gtk4::Overflow::Hidden);

        let title = Label::builder()
            .label(t("notifications.center_heading"))
            .css_classes(["nc-heading"])
            .xalign(0.0)
            .build();
        let clear_all = t("notifications.clear_all");
        let clear = Pill::new(PILL_H, true, Some(clear_all), -1.0, Some(clear_all));
        let edit = Pill::new(FOOTER_H, false, Some(t("notifications.edit_widgets")), 1.0, None);
        let dismiss =
            Pill::new(FOOTER_H, true, None, 1.0, Some(t("notifications.center_close")));
        let empty = Label::builder()
            .label(t("notifications.empty_state"))
            .css_classes(["nc-empty"])
            .build();
        let focus_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["nc-focus"])
            .spacing(8)
            .build();
        let focus_icon = gtk4::Image::builder()
            .icon_name("weather-clear-night-symbolic")
            .pixel_size(15)
            .build();
        let focus_label = Label::builder()
            .css_classes(["nc-focus-label"])
            .hexpand(true)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let focus_off = Button::builder()
            .label(t("notifications.focus_turn_off"))
            .css_classes(["nc-action"])
            .has_frame(false)
            .valign(Align::Center)
            .build();
        focus_row.append(&focus_icon);
        focus_row.append(&focus_label);
        focus_row.append(&focus_off);

        focus_row.set_parent(&view);
        title.set_parent(&view);
        empty.set_parent(&view);
        for pill in [&clear, &edit, &dismiss] {
            pill.button.set_parent(&view);
        }

        let state = State {
            cards: Vec::new(),
            headers: Vec::new(),
            groups: Vec::new(),
            expanded: HashSet::new(),
            focus: FocusBar {
                row: focus_row,
                label: focus_label,
                active: false,
                alpha: Spring::at(0.0),
            },
            title,
            title_a: Spring::at(0.0),
            dismiss_a: Spring::at(0.0),
            clear,
            edit,
            dismiss,
            footer_y: Spring::at(FIRST_CARD_Y),
            empty,
            empty_a: Spring::at(0.0),
            hovered: None,
            drawer: None,
            slide: Spring::at(1.0),
            scroll: Spring::at(0.0),
            max_scroll: 0.0,
            view_h: 0.0,
            bar: Bar::new(&view),
        };
        let this = Rc::new(Self {
            window: window.clone(),
            view: view.clone(),
            state: RefCell::new(state),
            open: Cell::new(false),
            dark: Cell::new(false),
            ticking: Cell::new(false),
            last_us: Cell::new(0),
            input: Cell::new([-1; 8]),
            pointer: Cell::new(None),
            on_event: Rc::new(on_event),
        });
        {
            let st = this.state.borrow();
            this.watch(&st.clear.button);
            this.watch(&st.edit.button);
            this.watch(&st.dismiss.button);
            this.watch(st.bar.done_button());
            this.emit_on_click(st.bar.done_button(), || CenterEvent::EditDone);
            this.emit_on_click(&st.clear.button, || CenterEvent::ClearAll);
            this.emit_on_click(&st.edit.button, || CenterEvent::EditWidgets);
            this.emit_on_click(&focus_off, || CenterEvent::FocusOff);
            let weak = Rc::downgrade(&this);
            st.dismiss.button.connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    c.hide();
                }
            });
        }
        this.connect_view();
        this.connect_widget_drags();
        window.set_child(Some(&view));
        // Los «hace 2 min» se ponen al día mientras está abierto.
        let weak = Rc::downgrade(&this);
        glib::timeout_add_seconds_local(20, move || {
            let Some(c) = weak.upgrade() else { return glib::ControlFlow::Break };
            if c.is_open() {
                c.refresh_times();
            }
            glib::ControlFlow::Continue
        });
        this
    }

    fn connect_view(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.view.set_layout(move |w, h| {
            if let Some(c) = weak.upgrade() {
                c.layout(w, h);
            }
        });
        let weak = Rc::downgrade(self);
        self.view.set_paint(move |snap| {
            if let Some(c) = weak.upgrade() {
                c.paint(snap);
            }
        });

        let motion = EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        let track = move |x: f64, y: f64| {
            if let Some(c) = weak.upgrade() {
                c.pointer.set(Some((x, y)));
                let hit = c.card_at(x, y);
                c.set_hovered(hit);
            }
        };
        let enter = track.clone();
        motion.connect_enter(move |_, x, y| enter(x, y));
        motion.connect_motion(move |_, x, y| track(x, y));
        let weak = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            if let Some(c) = weak.upgrade() {
                c.pointer.set(None);
                c.set_hovered(None);
            }
        });
        self.view.add_controller(motion);

        let click = GestureClick::builder().button(0).build();
        let weak = Rc::downgrade(self);
        click.connect_released(move |g, _, x, y| {
            let Some(c) = weak.upgrade() else { return };
            if c.click_widget(g.current_button(), x, y) {
                return;
            }
            let Some(id) = c.card_at(x, y).filter(|id| !c.in_drawer(*id, y)) else { return };
            match g.current_button() {
                gdk::BUTTON_PRIMARY => c.card_clicked(id),
                gdk::BUTTON_SECONDARY => c.show_card_menu(id, x, y),
                _ => {}
            }
        });
        self.view.add_controller(click);

        let scroll = EventControllerScroll::new(
            EventControllerScrollFlags::VERTICAL | EventControllerScrollFlags::KINETIC,
        );
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |ctl, _, dy| {
            if let Some(c) = weak.upgrade() {
                let fine = ctl.unit() == gdk::ScrollUnit::Surface;
                c.scroll_by(if fine { dy } else { dy * 64.0 }, fine);
            }
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(self);
        scroll.connect_decelerate(move |_, _, vy| {
            if let Some(c) = weak.upgrade() {
                c.scroll_by(vy * 0.18, false);
            }
        });
        self.view.add_controller(scroll);

        let keys = EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(c) = weak.upgrade() else { return glib::Propagation::Proceed };
            let page = (c.state.borrow().view_h * 0.8).max(120.0);
            let writing = c.state.borrow().drawer.is_some();
            match key {
                gdk::Key::Escape if writing => c.set_drawer(None),
                gdk::Key::Escape if c.is_editing() => c.emit(CenterEvent::EditDone),
                gdk::Key::Escape => c.hide(),
                gdk::Key::Down => c.scroll_by(80.0, false),
                gdk::Key::Up => c.scroll_by(-80.0, false),
                gdk::Key::Page_Down => c.scroll_by(page, false),
                gdk::Key::Page_Up => c.scroll_by(-page, false),
                gdk::Key::Home if !writing => c.scroll_by(-1e6, false),
                gdk::Key::End if !writing => c.scroll_by(1e6, false),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.window.add_controller(keys);
    }

    /// Reanuda la animación cuando cambia el estado (encima, pulsado) de un botón.
    fn watch(self: &Rc<Self>, button: &Button) {
        let weak = Rc::downgrade(self);
        button.connect_state_flags_changed(move |_, _| {
            if let Some(c) = weak.upgrade() {
                c.kick();
            }
        });
    }

    fn emit_on_click(
        self: &Rc<Self>,
        button: &Button,
        event: impl Fn() -> CenterEvent + 'static,
    ) {
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.emit(event());
            }
        });
    }

    fn emit(&self, event: CenterEvent) {
        let f = self.on_event.clone();
        f(event);
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    // ── Abrir y cerrar ──────────────────────────────────────────────────────────────────────────

    pub fn show(self: &Rc<Self>) {
        self.open.set(true);
        self.refresh_times();
        if !self.window.is_visible() {
            self.reload_widgets();
            {
                let mut st = self.state.borrow_mut();
                st.slide.snap(1.0);
                st.scroll.snap(0.0);
                st.hovered = None;
                st.drawer = None;
            }
            self.advance(None);
            self.state.borrow_mut().slide.snap(1.0);
            // Al volver a mapearse hay que mandar otra vez la región de entrada.
            self.input.set([-1; 8]);
            self.window.present();
        }
        self.kick();
    }

    pub fn hide(self: &Rc<Self>) {
        self.open.set(false);
        self.end_editing();
        if self.window.is_visible() {
            let mut st = self.state.borrow_mut();
            st.hovered = None;
            drop(st);
            self.kick();
        } else {
            send_glass(Vec::new());
        }
    }

    /// Al cerrarse con la edición abierta, avisa para que se vaya también la galería.
    fn end_editing(&self) {
        if self.is_editing() {
            self.emit(CenterEvent::EditDone);
        }
    }

    pub fn hide_now(self: &Rc<Self>) {
        self.open.set(false);
        self.end_editing();
        self.finish_hiding();
    }

    fn finish_hiding(self: &Rc<Self>) {
        {
            let mut st = self.state.borrow_mut();
            st.slide.snap(1.0);
            st.scroll.snap(0.0);
            st.hovered = None;
            st.drawer = None;
        }
        self.window.set_visible(false);
        // Oculta, su reloj se para: lo que estuviera a medias termina ya.
        self.advance(None);
        send_glass(Vec::new());
    }

    // ── Contenido ───────────────────────────────────────────────────────────────────────────────

    /// Pone la lista al día con el historial: las que ya no están se van deslizando, las nuevas
    /// aparecen y las demás se recolocan.
    pub fn sync(self: &Rc<Self>, groups: &[NotificationGroup], focus: Option<String>) {
        let mut fresh = Vec::new();
        {
            let mut st = self.state.borrow_mut();
            let st = &mut *st;
            if let Some(text) = &focus {
                st.focus.label.set_label(text);
            }
            st.focus.active = focus.is_some();
            st.groups = groups.iter().map(|g| g.group_key.clone()).collect();
            st.expanded.retain(|g| {
                groups.iter().any(|x| x.group_key == *g && x.items.len() > 1)
            });
            // Las que se ven salen una tras otra; el resto de su pila, con la primera.
            let (scroll, view_h) = (st.scroll.pos, st.view_h);
            let (mut leaving, mut delay) = (0.0, 0.0);
            for card in st.cards.iter_mut().filter(|c| !c.gone) {
                let still = groups.iter().any(|g| g.items.iter().any(|r| r.id == card.rec.id));
                if !still {
                    card.gone = true;
                    let seen = edge_alpha(card.y.pos - scroll, card.h.pos, view_h) > 0.0;
                    if card.content.pos > 0.5 && seen {
                        delay = leaving * DISMISS_STAGGER;
                        leaving += 1.0;
                    }
                    card.delay = delay;
                }
            }
            for (gi, group) in groups.iter().enumerate() {
                for (i, rec) in group.items.iter().enumerate() {
                    let at = st.cards.iter().position(|c| !c.gone && c.rec.id == rec.id);
                    let same = at.is_some_and(|k| same_content(&st.cards[k].rec, rec));
                    match at {
                        Some(k) if same => st.cards[k].slot = (gi, i),
                        _ => fresh.push((at, (gi, i), rec.clone(), group.app_icon.clone())),
                    }
                }
            }
        }
        let mut old = Vec::new();
        for (at, slot, rec, icon) in fresh {
            let mut card = self.build_card(rec, &icon);
            card.slot = slot;
            let mut st = self.state.borrow_mut();
            match at {
                // Sustituida por la app: el contenido cambia sin moverse del sitio.
                Some(k) => {
                    let prev = &st.cards[k];
                    for (new, old) in [
                        (&mut card.x, prev.x),
                        (&mut card.y, prev.y),
                        (&mut card.h, prev.h),
                        (&mut card.inset, prev.inset),
                        (&mut card.glass, prev.glass),
                        (&mut card.content, prev.content),
                    ] {
                        *new = old;
                    }
                    old.push(std::mem::replace(&mut st.cards[k], card));
                }
                None => {
                    card.y.pos = f64::NAN;
                    st.cards.push(card);
                }
            }
        }
        for group in groups.iter().filter(|g| g.items.len() > 1) {
            let known = self.state.borrow().headers.iter().any(|h| h.group == group.group_key);
            if !known {
                let header = self.build_header(&group.group_key, &group.app_name);
                self.state.borrow_mut().headers.push(header);
            }
        }
        {
            let mut st = self.state.borrow_mut();
            let kept: HashSet<String> = st.groups.iter().cloned().collect();
            let ids: HashSet<u32> =
                st.cards.iter().filter(|c| !c.gone).map(|c| c.rec.id).collect();
            st.drawer = st.drawer.filter(|id| ids.contains(id));
            st.hovered = st.hovered.filter(|id| ids.contains(id));
            for h in &mut st.headers {
                if !kept.contains(&h.group) {
                    h.alpha.target = 0.0;
                }
            }
            st.cards.sort_by_key(|c| c.slot);
        }
        drop_cards(old);
        if self.window.is_visible() {
            self.retarget();
            self.kick();
        } else {
            self.advance(None);
        }
    }

    fn refresh_times(&self) {
        let st = self.state.borrow();
        for c in &st.cards {
            set_time(&c.time, &c.rec);
        }
        drop(st);
        self.view.queue_resize();
    }

    pub fn set_dark(&self, dark: bool) {
        self.dark.set(dark);
        if dark {
            self.view.add_css_class("dark");
        } else {
            self.view.remove_css_class("dark");
        }
        self.view.queue_draw();
    }

    pub fn redraw(&self) {
        self.view.queue_draw();
    }

    pub fn expand_group(self: &Rc<Self>, group: &str) {
        self.set_expanded(group, true);
    }

    /// Abre la respuesta rápida de `id`.
    pub fn open_reply(self: &Rc<Self>, id: u32) {
        let replyable = {
            let st = self.state.borrow();
            let card = st.cards.iter().find(|c| !c.gone && c.rec.id == id);
            card.filter(|c| matches!(c.drawer, Drawer::Reply { .. }))
                .map(|c| c.rec.group_key.clone())
        };
        if let Some(group) = replyable {
            self.set_expanded(&group, true);
            self.set_drawer(Some(id));
        }
    }

    fn set_expanded(self: &Rc<Self>, group: &str, on: bool) {
        {
            let mut st = self.state.borrow_mut();
            if on {
                st.expanded.insert(group.to_string());
            } else {
                st.expanded.remove(group);
                st.drawer = None;
            }
        }
        self.kick();
        self.emit(CenterEvent::Unfolded);
    }

    pub fn is_expanded(&self, group: &str) -> bool {
        self.state.borrow().expanded.contains(group)
    }

    fn set_drawer(self: &Rc<Self>, id: Option<u32>) {
        let field = {
            let mut st = self.state.borrow_mut();
            st.drawer = id;
            st.cards.iter().find(|c| !c.gone && Some(c.rec.id) == id).and_then(|c| {
                match &c.drawer {
                    Drawer::Reply { field, .. } => Some(field.clone()),
                    _ => None,
                }
            })
        };
        self.retarget();
        match field {
            Some(field) => {
                field.set_child_visible(true);
                field.grab_focus();
            }
            None => gtk4::prelude::GtkWindowExt::set_focus(&self.window, gtk4::Widget::NONE),
        }
        self.kick();
    }

    fn toggle_drawer(self: &Rc<Self>, id: u32) {
        let open = self.state.borrow().drawer == Some(id);
        self.set_drawer((!open).then_some(id));
    }

    fn send_reply(self: &Rc<Self>, id: u32) {
        let text = {
            let st = self.state.borrow();
            let Some(card) = st.cards.iter().find(|c| !c.gone && c.rec.id == id) else { return };
            let Drawer::Reply { field, .. } = &card.drawer else { return };
            let text = field.text().trim().to_string();
            if text.is_empty() {
                return;
            }
            let field = field.clone();
            drop(st);
            field.set_text("");
            text
        };
        self.set_drawer(None);
        self.emit(CenterEvent::Reply { id, text });
    }

    // ── Ratón ───────────────────────────────────────────────────────────────────────────────────

    /// Tarjeta bajo el puntero. Mientras está señalada cuenta también la ✕ que le sobresale.
    fn card_at(&self, x: f64, y: f64) -> Option<u32> {
        let st = self.state.borrow();
        if st.bar.is_on() {
            return None;
        }
        let y = y + st.scroll.pos;
        let hit = |c: &&Card| {
            let r = c.rect();
            let mut hot = r.contains(x, y);
            if st.hovered == Some(c.rec.id) {
                hot |= c.close_rect().contains(x, y);
            }
            !c.gone && c.content.target > 0.5 && hot
        };
        st.cards.iter().find(hit).map(|c| c.rec.id)
    }

    fn set_hovered(self: &Rc<Self>, id: Option<u32>) {
        let changed = {
            let mut st = self.state.borrow_mut();
            let changed = st.hovered != id;
            st.hovered = id;
            changed
        };
        if changed {
            self.kick();
        }
    }

    /// La altura `y` cae en el cajón abierto de la tarjeta: ahí el clic no la activa.
    fn in_drawer(&self, id: u32, y: f64) -> bool {
        let st = self.state.borrow();
        let y = y + st.scroll.pos;
        st.cards
            .iter()
            .any(|c| c.rec.id == id && c.open.target > 0.5 && y > c.y.pos + c.base_h)
    }

    fn card_clicked(self: &Rc<Self>, id: u32) {
        let (group, stacked) = {
            let st = self.state.borrow();
            let Some(card) = st.cards.iter().find(|c| !c.gone && c.rec.id == id) else { return };
            let group = card.rec.group_key.clone();
            let n = st.cards.iter().filter(|c| !c.gone && c.rec.group_key == group).count();
            let stacked = n > 1 && !st.expanded.contains(&group);
            (group, stacked)
        };
        if stacked {
            self.set_expanded(&group, true);
        } else {
            self.emit(CenterEvent::Activate(id));
        }
    }

    fn scroll_by(self: &Rc<Self>, delta: f64, at_once: bool) {
        {
            let mut st = self.state.borrow_mut();
            let to = (st.scroll.target + delta).clamp(0.0, st.max_scroll);
            if to == st.scroll.target {
                return;
            }
            if at_once {
                st.scroll.snap(to);
            } else {
                st.scroll.target = to;
            }
        }
        self.kick();
    }

    /// Menú «⋯» (y del botón derecho).
    fn show_card_menu(self: &Rc<Self>, id: u32, x: f64, y: f64) {
        let rows = [
            (t("notifications.menu_settings"), CenterEvent::NotificationSettings),
            (t("notifications.menu_mute"), CenterEvent::MuteApp(id)),
        ];
        self.show_menu(rows, x, y);
    }

    fn show_menu(self: &Rc<Self>, items: [(&str, CenterEvent); 2], x: f64, y: f64) {
        let pop = Popover::new();
        let rows = GtkBox::new(Orientation::Vertical, 0);
        for (text, event) in items {
            let row = malus_de_ui::button::menu_row(text);
            let (weak, menu) = (Rc::downgrade(self), pop.downgrade());
            row.connect_clicked(move |_| {
                if let Some(menu) = menu.upgrade() {
                    menu.popdown();
                }
                if let Some(c) = weak.upgrade() {
                    c.emit(event.clone());
                }
            });
            rows.append(&row);
        }
        malus_de_ui::popover::set_content(&pop, &rows);
        pop.set_parent(&self.view);
        pop.set_position(gtk4::PositionType::Bottom);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        pop.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();
    }

    // ── Construcción ────────────────────────────────────────────────────────────────────────────

    fn build_header(self: &Rc<Self>, group: &str, app_name: &str) -> Header {
        let title = Label::builder()
            .label(app_name)
            .css_classes(["nc-heading"])
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let less = Pill::new(PILL_H, false, Some(t("notifications.show_less")), 1.0, None);
        let clear_all = t("notifications.clear_all");
        let clear = Pill::new(PILL_H, true, Some(clear_all), -1.0, Some(clear_all));
        title.set_parent(&self.view);
        for pill in [&less, &clear] {
            pill.button.set_parent(&self.view);
            self.watch(&pill.button);
        }
        let (weak, key) = (Rc::downgrade(self), group.to_string());
        less.button.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.set_expanded(&key, false);
            }
        });
        let (weak, key) = (Rc::downgrade(self), group.to_string());
        clear.button.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                let ids = c.group_ids(&key);
                c.emit(CenterEvent::Dismiss(ids));
            }
        });
        Header {
            group: group.to_string(),
            title,
            less,
            clear,
            y: Spring::at(f64::NAN),
            alpha: Spring::at(0.0),
        }
    }

    fn group_ids(&self, group: &str) -> Vec<u32> {
        let st = self.state.borrow();
        let ids = st.cards.iter().filter(|c| !c.gone && c.rec.group_key == group);
        ids.map(|c| c.rec.id).collect()
    }

    fn build_card(self: &Rc<Self>, rec: NotificationRecord, group_icon: &str) -> Card {
        let id = rec.id;
        let line = |text: &str, class: &str| {
            Label::builder()
                .label(text)
                .css_classes([class])
                .xalign(0.0)
                .yalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .can_target(false)
                .build()
        };
        let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let gist = rec.gist.as_ref();
        let heading = [gist.map_or("", |g| g.title.trim()), rec.summary.trim(), rec.app_name.trim()]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or(t("notifications.default_title"));
        let title = line(&one_line(heading), "nc-title");
        let (sub, text) = match gist {
            Some(gist) => (None, gist.text.clone()),
            None => split_subtitle(&rec.body),
        };
        let subtitle = sub.map(|s| line(&one_line(&s), "nc-title"));
        let text = crate::compact_notification_text(
            &text,
            crate::CENTER_BODY_MAX_LINES as usize,
            crate::NOTIF_BODY_MAX_CHARS,
        );
        let text = (!text.is_empty()).then(|| {
            let l = line(&text, "nc-body");
            l.set_wrap(true);
            l.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            l.set_natural_wrap_mode(gtk4::NaturalWrapMode::None);
            l.set_lines(crate::CENTER_BODY_MAX_LINES);
            l
        });
        let time = Label::builder().css_classes(["nc-time"]).can_target(false).build();
        set_time(&time, &rec);
        let app_icon =
            if rec.app_icon.trim().is_empty() { group_icon } else { rec.app_icon.as_str() };
        let (icon, icon_size, icon_over) =
            crate::build_center_icon(rec.image.as_ref(), app_icon, &rec.app_name);
        icon.set_can_target(false);

        let small = |glyph_kind: Glyph, turn: Rc<Cell<f64>>| {
            Button::builder()
                .child(&glyph(glyph_kind, turn))
                .css_classes(["nc-icon-button"])
                .has_frame(false)
                .focus_on_click(false)
                .build()
        };
        let turn = Rc::new(Cell::new(0.0));
        let chevron = small(Glyph::Chevron, turn.clone());
        let dots = small(Glyph::Dots, Rc::new(Cell::new(0.0)));

        let body = Stage::new(CARD_W as i32, -1);
        body.set_overflow(gtk4::Overflow::Hidden);
        let drawer = self.build_drawer(&rec);
        let action = Button::builder()
            .label(main_action_label(&rec))
            .css_classes(["nc-action"])
            .has_frame(false)
            .focus_on_click(false)
            .build();
        for w in [&icon, title.upcast_ref(), time.upcast_ref()] {
            w.set_parent(&body);
        }
        for l in [&subtitle, &text].into_iter().flatten() {
            l.set_parent(&body);
        }
        match &drawer {
            Drawer::None => {}
            Drawer::Reply { field, send } => {
                field.set_parent(&body);
                send.set_parent(&body);
            }
            Drawer::Options(buttons) => buttons.iter().for_each(|b| b.set_parent(&body)),
            Drawer::Ask { question, keep, stop } => {
                question.set_parent(&body);
                keep.set_parent(&body);
                stop.set_parent(&body);
            }
        }
        for b in [&action, &chevron, &dots] {
            b.set_parent(&body);
        }
        body.set_parent(&self.view);

        let clear_all = t("notifications.clear_all");
        let close = Pill::new(
            PILL_H,
            true,
            Some(clear_all),
            1.0,
            Some(t("notifications.close_tooltip")),
        );
        close.button.set_parent(&self.view);
        self.watch(&close.button);

        let asks = matches!(drawer, Drawer::Ask { .. });
        let has_drawer = !matches!(drawer, Drawer::None) && !asks;
        let single = match main_action(&rec) {
            MainAction::Run(a) => Some(a.key),
            _ => None,
        };
        let weak = Rc::downgrade(self);
        action.connect_clicked(move |_| {
            let Some(c) = weak.upgrade() else { return };
            match &single {
                _ if has_drawer => c.set_drawer(Some(id)),
                Some(key) => c.emit(CenterEvent::Action { id, key: key.clone() }),
                None => c.emit(CenterEvent::Activate(id)),
            }
        });
        let weak = Rc::downgrade(self);
        chevron.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.toggle_drawer(id);
            }
        });
        let weak = Rc::downgrade(self);
        dots.connect_clicked(move |b| {
            let Some(c) = weak.upgrade() else { return };
            if let Some(r) = b.compute_bounds(&c.view) {
                c.show_card_menu(id, (r.x() + r.width() * 0.5) as f64, (r.y() + r.height()) as f64);
            }
        });
        let (weak, group) = (Rc::downgrade(self), rec.group_key.clone());
        close.button.connect_clicked(move |_| {
            let Some(c) = weak.upgrade() else { return };
            let collapsed = !c.state.borrow().expanded.contains(&group);
            let ids = if collapsed { c.group_ids(&group) } else { vec![id] };
            c.emit(CenterEvent::Dismiss(ids));
        });

        let weak = Rc::downgrade(self);
        body.set_layout(move |_, _| {
            with_card(&weak, id, |c, _| c.layout_body());
        });
        let weak = Rc::downgrade(self);
        body.set_paint(move |snap| {
            with_card(&weak, id, |c, center| c.paint_body(snap, center.dark.get()));
        });

        Card {
            rec,
            slot: (0, 0),
            body,
            icon,
            icon_size,
            icon_over,
            title,
            subtitle,
            text,
            time,
            action,
            chevron,
            turn,
            dots,
            drawer,
            close,
            base_h: MIN_CARD_H,
            x: Spring::at(0.0),
            y: Spring::at(0.0),
            h: Spring::at(0.0),
            inset: Spring::at(0.0),
            glass: Spring::at(0.0),
            content: Spring::at(0.0),
            hover: Spring::at(0.0),
            close_a: Spring::at(0.0),
            // La pregunta no se abre: ya está ahí cuando llega la tarjeta.
            open: Spring::at(f64::from(u8::from(asks))),
            gone: false,
            delay: 0.0,
        }
    }

    fn build_drawer(self: &Rc<Self>, rec: &NotificationRecord) -> Drawer {
        let id = rec.id;
        let button = |text: &str, class: &str| {
            Button::builder()
                .label(text)
                .css_classes(["nc-action", class])
                .has_frame(false)
                .focus_on_click(false)
                .build()
        };
        if rec.actions.iter().any(|a| a.key == INLINE_REPLY_ACTION) {
            let field = gtk4::Text::builder()
                .css_classes(["nc-reply-field"])
                .placeholder_text(rec.reply_placeholder.as_deref().unwrap_or_default())
                .build();
            let send = button(t("notifications.reply_send"), "nc-send");
            send.set_sensitive(false);
            let s = send.clone();
            field.connect_changed(move |f| s.set_sensitive(!f.text().trim().is_empty()));
            let weak = Rc::downgrade(self);
            field.connect_activate(move |_| {
                if let Some(c) = weak.upgrade() {
                    c.send_reply(id);
                }
            });
            let weak = Rc::downgrade(self);
            send.connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    c.send_reply(id);
                }
            });
            return Drawer::Reply { field, send };
        }
        if rec.actions.len() > 1 {
            let buttons = rec.actions.iter().map(|a| {
                let b = button(&a.label, "nc-option");
                let key = a.key.clone();
                self.emit_on_click(&b, move || CenterEvent::Action { id, key: key.clone() });
                b
            });
            return Drawer::Options(buttons.collect());
        }
        if rec.asks_to_keep {
            let name = Some(rec.rule_name().trim()).filter(|n| !n.is_empty());
            let name = name.unwrap_or(t("notifications.default_app_system"));
            let question = Label::builder()
                .label(tf("notifications.keep_question", &[("name", name)]))
                .css_classes(["nc-question"])
                .xalign(0.0)
                .yalign(0.0)
                .wrap(true)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .natural_wrap_mode(gtk4::NaturalWrapMode::None)
                .lines(2)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .can_target(false)
                .build();
            let keep = button(t("notifications.keep_button"), "nc-option");
            let weak = Rc::downgrade(self);
            keep.connect_clicked(move |b| {
                let Some(c) = weak.upgrade() else { return };
                if let Some(r) = b.compute_bounds(&c.view) {
                    let rows = [("notifications.keep_same", false), ("notifications.keep_quiet", true)]
                        .map(|(key, quietly)| (t(key), CenterEvent::KeepApp { id, quietly }));
                    c.show_menu(rows, (r.x() + r.width() * 0.5) as f64, (r.y() + r.height()) as f64);
                }
            });
            let stop = button(t("notifications.keep_stop"), "nc-option");
            self.emit_on_click(&stop, move || CenterEvent::MuteApp(id));
            return Drawer::Ask { question, keep, stop };
        }
        Drawer::None
    }

    // ── Animación ───────────────────────────────────────────────────────────────────────────────

    /// Recalcula a dónde va cada cosa.
    fn retarget(&self) {
        let mut st = self.state.borrow_mut();
        let st = &mut *st;
        st.slide.target = if self.open.get() { 0.0 } else { 1.0 };

        let mut groups: Vec<(Vec<f64>, bool)> = Vec::new();
        for name in &st.groups {
            let expanded = st.expanded.contains(name);
            let mut heights = Vec::new();
            for c in st.cards.iter_mut().filter(|c| !c.gone && c.rec.group_key == *name) {
                c.measure();
                let open = c.asks() || st.drawer == Some(c.rec.id);
                c.open.target = f64::from(u8::from(open));
                heights.push(c.base_h + if open { c.drawer.height() } else { 0.0 });
            }
            groups.push((heights, expanded));
        }
        let plan = plan(&groups, st.focus.active);

        let hovered = st.hovered;
        for (c, (y, h, depth)) in st.cards.iter_mut().filter(|c| !c.gone).zip(&plan.cards) {
            if c.y.pos.is_nan() {
                // Recién llegada: baja un poco hasta su sitio mientras aparece.
                c.y = Spring::at(y - 16.0);
                c.h = Spring::at(*h);
            }
            c.y.target = *y;
            c.h.target = *h;
            c.inset.target = if *depth == Depth::Front { 0.0 } else { SHEET_INSET };
            c.glass.target = match depth {
                Depth::Front => 1.0,
                Depth::Sheet => SHEET_ALPHA,
                Depth::Hidden => 0.0,
            };
            c.content.target = if *depth == Depth::Front { 1.0 } else { 0.0 };
            let hot = hovered == Some(c.rec.id) && *depth == Depth::Front;
            c.hover.target = f64::from(u8::from(hot));
            c.close_a.target = c.hover.target;
            let n = groups.get(c.slot.0).map_or(1, |g| if g.1 { 1 } else { g.0.len() });
            c.close.retarget(n > 1);
        }
        for c in st.cards.iter_mut().filter(|c| c.gone) {
            c.hover.target = 0.0;
            c.close_a.target = 0.0;
            c.close.retarget(false);
        }
        for h in &mut st.headers {
            let at = st.groups.iter().position(|g| *g == h.group);
            let shown = at.is_some_and(|i| groups[i].1 && groups[i].0.len() > 1);
            h.alpha.target = f64::from(u8::from(shown));
            if let Some(i) = at {
                h.y.target = plan.headers[i];
                if h.y.pos.is_nan() || h.alpha.pos <= 0.0 {
                    h.y.snap(plan.headers[i]);
                }
            }
            h.less.retarget(false);
            h.clear.retarget(true);
        }
        let any = !plan.cards.is_empty();
        st.title_a.target = f64::from(u8::from(any));
        st.dismiss_a.target = st.title_a.target;
        // Al borrar todo, el pie y «Sin notificaciones» esperan a que se hayan ido las tarjetas.
        let leaving = !any && st.cards.iter().any(|c| c.gone && c.glass.pos > 0.35);
        let editing = st.bar.is_on();
        st.empty_a.target = f64::from(u8::from(!any && !leaving && !editing && st.bar.is_empty()));
        st.focus.alpha.target = f64::from(u8::from(st.focus.active));
        st.clear.retarget(true);
        st.edit.retarget(false);
        st.dismiss.retarget(false);
        let list_end = plan.footer_y - FOOTER_GAP;
        let above = if leaving { st.bar.above() } else { (any || st.focus.active).then_some(list_end) };
        let bar_end = st.bar.retarget(above, st.view_h);
        if !st.bar.is_empty() {
            st.footer_y.target = bar_end + FOOTER_GAP;
        } else if !leaving {
            st.footer_y.target = if any { plan.footer_y } else { plan.footer_y + 34.0 };
        }
        let content = if editing { st.bar.editing_height() } else { st.footer_y.target + FOOTER_H + FOOTER_GAP };
        st.max_scroll = (content - st.view_h).max(0.0);
        st.scroll.target = st.scroll.target.clamp(0.0, st.max_scroll);
        // Con el cajón recién abierto, que quepa entero en pantalla.
        if let Some(c) = st.cards.iter().find(|c| !c.gone && Some(c.rec.id) == st.drawer) {
            if c.open.pos < 0.5 && st.view_h > 0.0 {
                let below = c.y.target + c.h.target + CARD_GAP - st.view_h;
                st.scroll.target = st.scroll.target.max(below).clamp(0.0, st.max_scroll);
            }
        }
    }

    /// Avanza `dt` segundos (o hasta el final) y quita lo que ya se ha ido.
    fn advance(&self, dt: Option<f64>) -> bool {
        let dt = if self.view.settings().is_gtk_enable_animations() { dt } else { None };
        self.retarget();
        let mut done = Vec::new();
        let mut headers = Vec::new();
        let gone_widgets;
        let moving = {
            let mut st = self.state.borrow_mut();
            let st = &mut *st;
            let mut moving = false;
            for c in &mut st.cards {
                moving |= c.step(dt);
                c.sync_children();
            }
            for h in &mut st.headers {
                moving |= h.y.step(dt, MOVE_OMEGA, 0.05);
                moving |= h.alpha.step(dt, MOVE_OMEGA, 0.004);
                moving |= h.less.step(dt);
                moving |= h.clear.step(dt);
                let seen = h.alpha.pos > 0.004;
                h.title.set_child_visible(seen);
                h.less.button.set_child_visible(seen);
                h.clear.button.set_child_visible(seen);
            }
            moving |= st.slide.step(dt, MOVE_OMEGA, 0.0002);
            moving |= st.scroll.step(dt, MOVE_OMEGA, 0.05);
            moving |= st.footer_y.step(dt, MOVE_OMEGA, 0.05);
            moving |= st.bar.step(dt);
            for a in [&mut st.title_a, &mut st.dismiss_a, &mut st.empty_a, &mut st.focus.alpha] {
                moving |= a.step(dt, MOVE_OMEGA, 0.004);
            }
            for p in [&mut st.clear, &mut st.edit, &mut st.dismiss] {
                moving |= p.step(dt);
            }
            st.title.set_child_visible(st.title_a.pos > 0.004);
            st.clear.button.set_child_visible(st.title_a.pos > 0.004);
            let foot = 1.0 - st.bar.editing.pos;
            st.edit.button.set_child_visible(foot > 0.02);
            st.dismiss.button.set_child_visible(st.dismiss_a.pos * foot > 0.02);
            st.empty.set_child_visible(st.empty_a.pos > 0.004);
            st.focus.row.set_child_visible(st.focus.alpha.pos > 0.004);

            let gone = |c: &Card| c.gone && c.delay <= 0.0 && c.glass.pos <= 0.004;
            let mut i = 0;
            while i < st.cards.len() {
                if gone(&st.cards[i]) {
                    done.push(st.cards.remove(i));
                } else {
                    i += 1;
                }
            }
            gone_widgets = st.bar.take_gone();
            let mut i = 0;
            while i < st.headers.len() {
                let h = &st.headers[i];
                if h.alpha.pos <= 0.0 && !st.groups.contains(&h.group) {
                    headers.push(st.headers.remove(i));
                } else {
                    i += 1;
                }
            }
            moving
        };
        // Fuera del préstamo: soltar un widget puede disparar señales.
        drop_cards(done);
        gone_widgets.iter().for_each(|w| w.unparent());
        for h in headers {
            h.title.unparent();
            h.less.button.unparent();
            h.clear.button.unparent();
        }
        moving
    }

    /// Pone en marcha el reloj de la animación si estaba parado.
    fn kick(self: &Rc<Self>) {
        if !self.window.is_visible() || self.ticking.replace(true) {
            return;
        }
        self.last_us.set(0);
        let weak = Rc::downgrade(self);
        self.view.add_tick_callback(move |view, clock| {
            let Some(c) = weak.upgrade() else { return glib::ControlFlow::Break };
            let now = clock.frame_time();
            let last = c.last_us.replace(now);
            let dt = if last == 0 { 0.008 } else { ((now - last) as f64 / 1e6).clamp(0.0, 0.05) };
            // Las tarjetas se mueven bajo un puntero quieto.
            let under = c.pointer.get().filter(|_| c.is_open()).and_then(|(x, y)| c.card_at(x, y));
            c.state.borrow_mut().hovered = under;
            let moving = c.advance(Some(dt));
            view.queue_allocate();
            view.queue_draw();
            if moving {
                return glib::ControlFlow::Continue;
            }
            c.ticking.set(false);
            if !c.is_open() {
                c.finish_hiding();
            }
            glib::ControlFlow::Break
        });
    }

    // ── Colocación y pintado ────────────────────────────────────────────────────────────────────

    fn layout(self: &Rc<Self>, _width: i32, height: i32) {
        if self.state.borrow().view_h != height as f64 {
            self.state.borrow_mut().view_h = height as f64;
            self.retarget();
        }
        let st = self.state.borrow();
        let at = |r: Rect| aside(&st, r);
        for c in &st.cards {
            if c.body.is_child_visible() {
                let r = at(Rect::new(CARD_X + c.x.pos, c.y.pos, CARD_W, c.h.pos));
                place(&c.body, r);
            }
            if c.close.button.is_child_visible() {
                place(&c.close.button, at(c.close_rect()));
            }
        }
        for h in st.headers.iter().filter(|h| h.title.is_child_visible()) {
            let (less, clear) = header_rects(h);
            place(&h.less.button, at(less));
            place(&h.clear.button, at(clear));
            place_heading(&h.title, at(Rect::new(CARD_X, h.y.pos, less.x - CARD_X - 8.0, PILL_H)));
        }
        if st.title.is_child_visible() {
            let clear = title_clear_rect(&st);
            place(&st.clear.button, at(clear));
            place_heading(&st.title, at(Rect::new(CARD_X, TITLE_Y, clear.x - CARD_X - 8.0, PILL_H)));
        }
        if st.empty.is_child_visible() {
            let h = height_for(&st.empty, CARD_W);
            place(&st.empty, at(Rect::new(CARD_X, st.footer_y.pos - FOOTER_GAP - 30.0, CARD_W, h)));
        }
        if st.focus.row.is_child_visible() {
            place(&st.focus.row, at(Rect::new(CARD_X, FIRST_CARD_Y, CARD_W, FOCUS_H)));
        }
        let (edit, dismiss) = footer_rects(&st);
        for (button, r) in [(&st.edit.button, edit), (&st.dismiss.button, dismiss)] {
            if button.is_child_visible() {
                place(button, shift(&st, r));
            }
        }
        widget_bar::layout(&st);

        let regions = regions(&st);
        drop(st);
        if self.window.is_visible() {
            send_glass(regions);
            self.update_input();
        }
    }

    /// Fuera de la lista los clics pasan de largo: así cierran el centro.
    fn update_input(&self) {
        let st = self.state.borrow();
        let clip = |y0: f64, y1: f64| {
            let y0 = (y0 - st.scroll.target).clamp(0.0, st.view_h) as i32;
            let y1 = (y1 - st.scroll.target).clamp(0.0, st.view_h) as i32;
            (y0, y1 - y0)
        };
        let next = if self.open.get() && st.bar.is_on() {
            let [x, y, w, h] = Self::editing_input(st.view_h);
            [x, y, w, h, 0, 0, 0, 0]
        } else if self.open.get() {
            let (edit, dismiss) = footer_rects(&st);
            let foot = st.footer_y.target;
            let top = if st.title_a.target > 0.0 || st.bar.is_empty() { TITLE_Y - 4.0 } else { 4.0 };
            let (y, h) = clip(top, foot - FOOTER_GAP + 4.0);
            let (fy, fh) = clip(foot, foot + FOOTER_H);
            let x = (CARD_X - CLOSE_OUT.0) as i32;
            let fw = if st.dismiss_a.target > 0.0 { dismiss.x + dismiss.w - edit.x } else { edit.w };
            [x, y, VIEW_WIDTH - x, h, edit.x as i32, fy, fw.ceil() as i32, fh]
        } else {
            [0; 8]
        };
        if self.input.get() == next {
            return;
        }
        let Some(surface) = self.window.surface() else { return };
        self.input.set(next);
        let region = cairo::Region::create();
        for r in next.chunks(4) {
            let _ = region.union_rectangle(&cairo::RectangleInt::new(r[0], r[1], r[2], r[3]));
        }
        surface.set_input_region(&region);
        // La región viaja con el siguiente fotograma.
        self.view.queue_draw();
    }

    fn paint(&self, snap: &gtk4::Snapshot) {
        let st = self.state.borrow();
        let own_glass = own_glass();
        let dark = self.dark.get();
        let slab = |g: GlassRegion| {
            if own_glass {
                paint_slab(snap, &g, dark);
            }
        };
        let view = &self.view;
        let scroll = st.scroll.pos;
        widget_bar::paint(self, &st, snap, own_glass, dark);
        for h in &st.headers {
            let (less, clear) = header_rects(h);
            let alpha = h.alpha.pos * edge(&st, h.y.pos, PILL_H);
            // La primera tarjeta del grupo sale de encima al desplegarse.
            let below = group_top(&st, h) - scroll;
            snap.push_clip(&graphene::Rect::new(0.0, 0.0, VIEW_WIDTH as f32, below as f32));
            for (pill, r) in [(&h.less, less), (&h.clear, clear)] {
                slab(pill.glass(aside(&st, r), alpha));
                view.draw(snap, &pill.button, alpha);
            }
            view.draw(snap, &h.title, alpha);
            snap.pop();
        }
        for (i, c) in st.cards.iter().enumerate().rev() {
            slab(card_glass(&st, c));
            let alpha = c.content.pos * edge(&st, c.y.pos, c.h.pos);
            if alpha > 0.004 {
                // Las que salen de debajo de otra no asoman por encima de ella.
                let top = covered_until(&st.cards, i) - scroll;
                let clip = Rect::new(0.0, top, VIEW_WIDTH as f64, (st.view_h - top).max(0.0));
                snap.push_clip(&clip.graphene());
                view.draw(snap, &c.body, alpha);
                snap.pop();
            }
        }
        let title_a = st.title_a.pos * edge(&st, TITLE_Y, PILL_H);
        slab(st.clear.glass(aside(&st, title_clear_rect(&st)), title_a));
        view.draw(snap, &st.title, title_a);
        view.draw(snap, &st.clear.button, title_a);
        view.draw(snap, &st.empty, st.empty_a.pos);
        let focus_a = st.focus.alpha.pos * edge(&st, FIRST_CARD_Y, FOCUS_H);
        slab(focus_glass(&st));
        view.draw(snap, &st.focus.row, focus_a);
        let (edit, dismiss) = footer_rects(&st);
        let foot_a = edge(&st, st.footer_y.pos, FOOTER_H) * (1.0 - st.bar.editing.pos);
        for (pill, r, a) in [(&st.edit, edit, foot_a), (&st.dismiss, dismiss, foot_a * st.dismiss_a.pos)] {
            slab(pill.glass(shift(&st, r), a));
            view.draw(snap, &pill.button, a);
        }
        for c in &st.cards {
            slab(close_glass(&st, c));
            let alpha = c.close_a.pos * c.glass.pos * edge(&st, c.y.pos, PILL_H);
            view.draw(snap, &c.close.button, alpha);
        }
        // Los menús emergentes se pintan solos.
    }
}

fn with_card(center: &Weak<Center>, id: u32, f: impl FnOnce(&Card, &Center)) {
    let Some(center) = center.upgrade() else { return };
    let st = center.state.borrow();
    // Durante un relevo puede haber dos con el mismo id; la que se va ya no se recoloca.
    let card = st.cards.iter().find(|c| c.rec.id == id && !c.gone);
    if let Some(card) = card.or_else(|| st.cards.iter().find(|c| c.rec.id == id)) {
        f(card, &center);
    }
}

fn drop_cards(cards: Vec<Card>) {
    for c in cards {
        c.body.unparent();
        c.close.button.unparent();
    }
}

fn set_time(label: &Label, rec: &NotificationRecord) {
    let when = relative_time(rec.received_at, glib::DateTime::now_local().ok().as_ref());
    let badge = rec.silenced_by_focus.then(|| t("notifications.focus_badge").to_string());
    let parts: Vec<String> = [badge, when].into_iter().flatten().collect();
    label.set_label(&parts.join(" · "));
}

fn same_content(a: &NotificationRecord, b: &NotificationRecord) -> bool {
    a.received_at == b.received_at
        && a.summary == b.summary
        && a.body == b.body
        && a.actions == b.actions
        && a.app_icon == b.app_icon
        && a.asks_to_keep == b.asks_to_keep
        && a.group_key == b.group_key
        && a.gist == b.gist
}

/// Qué hace la píldora que aparece al pasar el ratón por una tarjeta.
#[derive(Debug, PartialEq)]
enum MainAction {
    Reply(NotificationAction),
    Options,
    Run(NotificationAction),
    Open,
}

fn main_action(rec: &NotificationRecord) -> MainAction {
    if let Some(a) = rec.actions.iter().find(|a| a.key == INLINE_REPLY_ACTION) {
        return MainAction::Reply(a.clone());
    }
    match rec.actions.as_slice() {
        [] => MainAction::Open,
        [one] => MainAction::Run(one.clone()),
        _ => MainAction::Options,
    }
}

fn main_action_label(rec: &NotificationRecord) -> String {
    match main_action(rec) {
        MainAction::Reply(a) | MainAction::Run(a) => a.label,
        MainAction::Options => t("notifications.options").to_string(),
        MainAction::Open => t("notifications.show").to_string(),
    }
}

/// Hasta dónde tapan a la tarjeta `i` las que tiene por encima en su grupo.
fn covered_until(cards: &[Card], i: usize) -> f64 {
    let (group, rank) = cards[i].slot;
    cards
        .iter()
        .filter(|c| !c.gone && !cards[i].gone && c.slot.0 == group && c.slot.1 < rank)
        .map(|c| c.y.pos + c.h.pos)
        .fold(f64::NEG_INFINITY, f64::max)
        .max(-1e4)
}

/// Borde superior de la primera tarjeta del grupo de `h`.
fn group_top(st: &State, h: &Header) -> f64 {
    let first = st.cards.iter().find(|c| !c.gone && c.rec.group_key == h.group);
    first.map_or(1e4, |c| c.y.pos)
}

fn edge(st: &State, y: f64, h: f64) -> f64 {
    edge_alpha(y - st.scroll.pos, h, st.view_h)
}

fn shift(st: &State, r: Rect) -> Rect {
    Rect { x: r.x + st.slide.pos * SLIDE_PX, y: r.y - st.scroll.pos, ..r }
}

/// Como [`shift`], para las notificaciones: al editar los widgets se van por la derecha.
fn aside(st: &State, r: Rect) -> Rect {
    let r = shift(st, r);
    Rect { x: r.x + st.bar.editing.pos * SLIDE_PX, ..r }
}

/// «Mostrar menos» y ✕ de la fila de un grupo.
fn header_rects(h: &Header) -> (Rect, Rect) {
    let clear = h.clear.rect_at(CARD_X + CARD_W - PILL_H, h.y.pos);
    let w = h.less.width();
    (Rect::new(clear.x - 8.0 - w, h.y.pos, w, PILL_H), clear)
}

fn title_clear_rect(st: &State) -> Rect {
    st.clear.rect_at(CARD_X + CARD_W - PILL_H, TITLE_Y)
}

fn footer_rects(st: &State) -> (Rect, Rect) {
    let (w, y) = (st.edit.width(), st.footer_y.pos);
    let x = CARD_X + (CARD_W - w - (FOOTER_PILL_GAP + FOOTER_H) * st.dismiss_a.pos) * 0.5;
    (
        Rect::new(x, y, w, FOOTER_H),
        Rect::new(x + w + FOOTER_PILL_GAP, y, FOOTER_H, FOOTER_H),
    )
}

/// Título de sección, centrado en la altura de los botones de su fila.
fn place_heading(label: &Label, row: Rect) {
    let w = natural_width(label).min(row.w);
    let h = height_for(label, w);
    place(label, Rect::new(row.x, row.y + (row.h - h) * 0.5, w, h));
}

fn card_glass(st: &State, c: &Card) -> GlassRegion {
    let alpha = c.glass.pos * edge(st, c.y.pos, c.h.pos);
    glass_region(aside(st, c.rect()).rounded(), alpha)
}

fn close_glass(st: &State, c: &Card) -> GlassRegion {
    let alpha = c.close_a.pos * c.glass.pos * edge(st, c.y.pos, PILL_H);
    c.close.glass(aside(st, c.close_rect()), alpha)
}

fn focus_glass(st: &State) -> GlassRegion {
    let r = aside(st, Rect::new(CARD_X, FIRST_CARD_Y, CARD_W, FOCUS_H)).rounded();
    let alpha = st.focus.alpha.pos * edge(st, FIRST_CARD_Y, FOCUS_H);
    capsule_region(r, alpha)
}

/// Lo que dibuja el compositor, de abajo arriba. La primera región no se ve: es lo que ocupa la
/// lista, y de ella cuelga el telón.
fn regions(st: &State) -> Vec<GlassRegion> {
    let bottom = st.footer_y.pos + FOOTER_H + EMPTY_VEIL_EXTRA * st.empty_a.pos - st.scroll.pos;
    // Al editar, el telón llega hasta el último widget, o hasta el aviso de que no hay ninguno.
    let edited = (st.bar.end() - st.scroll.pos).max(EDITING_VEIL);
    let bottom = (bottom + (edited - bottom) * st.bar.editing.pos).min(st.view_h);
    let list = shift(st, Rect::new(CARD_X, 0.0, CARD_W, 0.0));
    let list = Rect { y: 0.0, h: bottom.max(1.0), ..list };
    let mut out = vec![glass_region(list.rounded(), 0.0)];
    let mut add = |g: GlassRegion| {
        if g.fade < 0.996 {
            out.push(g);
        }
    };
    widget_bar::regions(st, &mut add);
    for h in &st.headers {
        let (less, clear) = header_rects(h);
        let alpha = h.alpha.pos * edge(st, h.y.pos, PILL_H);
        add(h.less.glass(aside(st, less), alpha));
        add(h.clear.glass(aside(st, clear), alpha));
    }
    st.cards.iter().rev().for_each(|c| add(card_glass(st, c)));
    let title_a = st.title_a.pos * edge(st, TITLE_Y, PILL_H);
    add(st.clear.glass(aside(st, title_clear_rect(st)), title_a));
    add(focus_glass(st));
    let (edit, dismiss) = footer_rects(st);
    let foot_a = edge(st, st.footer_y.pos, FOOTER_H) * (1.0 - st.bar.editing.pos);
    add(st.edit.glass(shift(st, edit), foot_a));
    add(st.dismiss.glass(shift(st, dismiss), foot_a * st.dismiss_a.pos));
    st.cards.iter().for_each(|c| add(close_glass(st, c)));
    out
}

/// Fondo sin cristal, para cuando el compositor no puede dibujarlo o se reduce la transparencia.
pub fn paint_slab(snap: &gtk4::Snapshot, g: &GlassRegion, dark: bool) {
    let alpha = 1.0 - g.fade as f64;
    if alpha < 0.004 {
        return;
    }
    let r = Rect::new(g.x as f64, g.y as f64, g.width as f64, g.height as f64);
    let cr = snap.append_cairo(&r.graphene());
    let n = if g.is_capsule { 2.0 } else { CARD_EXPONENT };
    superellipse(&cr, r, g.radius as f64, n);
    let base = if malus_de_common::config::load_reduce_transparency() { 0.98 } else { 0.90 };
    let (v, b) = if dark { (0.17, 0.20) } else { (0.93, 0.95) };
    cr.set_source_rgba(v, v, b, base * alpha);
    let _ = cr.fill();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(key: &str, label: &str) -> NotificationAction {
        NotificationAction { key: key.into(), label: label.into() }
    }

    #[test]
    fn round_buttons_ask_the_compositor_for_round_ends() {
        let pill = capsule_region(Rect::new(0.0, 0.0, 20.0, 20.0), 1.0);
        assert!(pill.is_capsule);
        assert_eq!(pill.exponent, Some(2.0));
        assert_eq!(glass_region(Rect::new(0.0, 0.0, 344.0, 58.0), 1.0).exponent, Some(3.0));
    }

    #[test]
    fn plan_matches_the_measured_macos_layout() {
        // Tarjeta de 91, grupo desplegado de 75 y 58, y otra suelta de 58.
        let p = plan(
            &[(vec![91.0], false), (vec![75.0, 58.0], true), (vec![58.0], false)],
            false,
        );
        let ys: Vec<f64> = p.cards.iter().map(|c| c.0).collect();
        assert_eq!(ys, [50.0, 191.0, 272.0, 352.0]);
        assert_eq!(p.headers[1], 141.0 + 23.0);
        assert_eq!(p.footer_y, 410.0 + 16.0);
    }

    #[test]
    fn collapsed_stack_shows_one_sheet_and_pushes_the_next_card() {
        let p = plan(&[(vec![75.0, 58.0, 91.0], false), (vec![58.0], false)], false);
        assert_eq!(p.cards[1], (58.0, 75.0, Depth::Sheet));
        assert_eq!(p.cards[2].2, Depth::Hidden);
        assert_eq!(p.cards[3].0, 50.0 + 75.0 + 8.0 + 6.0);
        // Un grupo de una sola tarjeta nunca se despliega.
        assert_eq!(plan(&[(vec![58.0], true)], false).cards, [(50.0, 58.0, Depth::Front)]);
    }

    #[test]
    fn first_group_expanded_and_focus_bar_leave_room_above() {
        let p = plan(&[(vec![58.0, 58.0], true)], false);
        assert_eq!((p.headers[0], p.cards[0].0), (67.0, 94.0));
        assert_eq!(plan(&[(vec![58.0], false)], true).cards[0].0, 50.0 + 42.0);
        assert_eq!(plan(&[], false).footer_y, 60.0);
    }

    #[test]
    fn cards_fade_only_when_they_leave_the_view() {
        assert_eq!(edge_alpha(50.0, 58.0, 800.0), 1.0);
        assert_eq!(edge_alpha(-60.0, 58.0, 800.0), 0.0);
        let half = edge_alpha(-16.0, 58.0, 800.0);
        assert!(half > 0.4 && half < 0.6, "{half}");
        assert_eq!(edge_alpha(800.0, 58.0, 800.0), 0.0);
    }

    #[test]
    fn hover_pill_offers_reply_then_the_only_action_then_options() {
        let mut rec = NotificationRecord::sample(1, "Chat", "Hola");
        assert_eq!(main_action(&rec), MainAction::Open);
        rec.actions = vec![action("settings", "Ajustes")];
        assert_eq!(main_action(&rec), MainAction::Run(action("settings", "Ajustes")));
        rec.actions.push(action("mute", "Silenciar"));
        assert_eq!(main_action(&rec), MainAction::Options);
        rec.actions.push(action(INLINE_REPLY_ACTION, "Responder"));
        assert_eq!(main_action(&rec), MainAction::Reply(action(INLINE_REPLY_ACTION, "Responder")));
    }

    #[test]
    fn text_fades_from_the_first_line_the_pill_really_covers() {
        // Tarjeta de 91 con subtítulo: la píldora empieza 13 px por debajo del texto y solo roza la
        // primera línea; en una de 58 cae sobre la única que hay.
        assert_eq!(first_line_under(91.0 - 32.0 - 46.0), 1.0);
        assert_eq!(first_line_under(58.0 - 32.0 - 29.0), 0.0);
    }

    #[test]
    fn options_go_two_by_two_and_the_odd_one_takes_the_row() {
        let r = option_rects(3);
        assert_eq!((r[0].x, r[0].w, r[1].x), (12.0, 156.0, 176.0));
        assert_eq!((r[2].y, r[2].w), (42.0, 320.0));
        assert_eq!(REPLY_H + MIN_CARD_H, 139.5);
    }
}

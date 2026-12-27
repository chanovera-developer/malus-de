//! Toggle personalizado estilo macOS Tahoe (`MacSwitch`).
//!
//! GTK `GtkSwitch` fuerza un ancho mínimo de `2 * ancho_del_slider`, lo que
//! impide mantener una perilla ancha (~65% del track) dentro de un toggle
//! compacto (~40px). Este widget usa un contenedor `Box` vertical (`mac-switch`)
//! con un hijo `Box` (`mac-switch-knob`) que se coloca y se desliza de un lado a otro;
//! encendido es `StateFlags::CHECKED`.
//!
//! Un clic desliza la perilla, blanca. Si se mantiene pulsado, la perilla se hace lente de cristal
//! ([`crate::lens`]) y se puede arrastrar; al soltarla, se queda en el lado más cercano.

use crate::lens::{self, LensLayout, Motion, Rect};
use crate::shape;
use crate::tokens::Rgba;
use gtk4::gdk::Key;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    AccessibleRole, Align, Box as GtkBox, DrawingArea, EventControllerKey, EventSequenceState, GestureDrag, Orientation,
    StateFlags,
};
use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::Rc;
use std::time::Duration;

/// Lo que tarda la perilla en ir de un lado al otro, en segundos.
const SLIDE: f64 = 0.20;
/// A partir de cuándo un clic es sostenido y la perilla se hace cristal.
const HOLD: Duration = Duration::from_millis(160);
/// Lo que hay que mover el puntero para que sea un arrastre, en píxeles.
const DRAG_THRESHOLD: f64 = 3.0;
/// Cuánto crece la perilla al hacerse lente: sobresale unos 2 px del carril, como en macOS.
const LENS_GROWTH: (f64, f64) = (1.40, 1.55);
/// Tamaño al que se ve el carril a través de la lente.
const LENS_ZOOM: f64 = 0.74;
/// Lo que tarda el carril en cambiar de color, en segundos (la transición de switch.css).
const TINT: f64 = 0.14;

type StateSetCallback = Rc<dyn Fn(&MacSwitch, bool) -> glib::Propagation>;

/// Switch estilo macOS Tahoe con píldora externa de ~40×19 px y perilla blanca de 26×15 px.
#[derive(Clone)]
pub struct MacSwitch {
    root: GtkBox,
    knob: GtkBox,
    glass: DrawingArea,
    slide: Rc<Slide>,
    active: Rc<Cell<bool>>,
    on_state_set: Rc<RefCell<Option<StateSetCallback>>>,
}

/// Dónde está la perilla y hacia dónde va, de 0 (apagado) a 1 (encendido).
#[derive(Default)]
struct Slide {
    pos: Cell<f64>,
    from: Cell<f64>,
    to: Cell<f64>,
    /// Inicio del deslizamiento en curso (µs del reloj de fotogramas); 0, en el próximo.
    started: Cell<Option<i64>>,
    /// Color del carril visto por la lente: de 0 (apagado) a 1 (acento).
    tint: Cell<f64>,
    tinted_at: Cell<i64>,
    motion: Motion,
    ticking: Cell<bool>,
    /// Dónde se pulsó, mientras no se suelte. (`ACTIVE` no sirve: GTK lo quita antes de avisar al gesto.)
    pressed: Cell<Option<(f64, f64)>>,
    /// Espera a que el clic sea sostenido.
    hold: RefCell<Option<glib::SourceId>>,
    /// Posición de la perilla al empezar a arrastrarla.
    dragged_from: Cell<Option<f64>>,
}

impl Slide {
    fn jump(&self, to: f64) {
        self.pos.set(to);
        self.to.set(to);
        self.started.set(None);
    }

    fn go(&self, to: f64) {
        if self.to.get() != to || self.pos.get() != to {
            self.from.set(self.pos.get());
            self.to.set(to);
            self.started.set(Some(0));
        }
    }

    /// Avanza el deslizamiento hasta `now`. Devuelve si aún se mueve.
    fn advance(&self, now: i64, animated: bool) -> bool {
        let Some(started) = self.started.get() else { return false };
        if !animated {
            self.jump(self.to.get());
            return false;
        }
        if started == 0 {
            self.started.set(Some(now));
            return true;
        }
        let t = ((now - started) as f64 / 1e6 / SLIDE).clamp(0.0, 1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        self.pos.set(self.from.get() + (self.to.get() - self.from.get()) * eased);
        if t >= 1.0 {
            self.jump(self.to.get());
        }
        t < 1.0
    }

    /// Acerca el color del carril al de `on`. Devuelve si aún cambia.
    fn advance_tint(&self, now: i64, on: bool, animated: bool) -> bool {
        let dt = ((now - self.tinted_at.replace(now)) as f64 / 1e6).clamp(0.0, 0.05);
        let (tint, to) = (self.tint.get(), if on { 1.0 } else { 0.0 });
        // Sin cristal no se ve: que empiece ya con el color del carril.
        let step = if animated && self.motion.is_glass() { dt / TINT } else { 1.0 };
        self.tint.set(if tint < to { (tint + step).min(to) } else { (tint - step).max(to) });
        self.tint.get() != to
    }

    fn cancel_hold(&self) {
        if let Some(id) = self.hold.borrow_mut().take() {
            id.remove();
        }
    }
}

impl Deref for MacSwitch {
    type Target = GtkBox;

    fn deref(&self) -> &Self::Target {
        &self.root
    }
}

impl MacSwitch {
    /// Crea un nuevo `MacSwitch` en el estado inicial indicado.
    pub fn new(active: bool) -> Self {
        crate::style::ensure_switch();
        let root = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .hexpand(false)
            .vexpand(false)
            .valign(Align::Center)
            .focusable(true)
            .accessible_role(AccessibleRole::Switch)
            .css_classes(["mac-switch"])
            .build();

        let knob = GtkBox::builder()
            .hexpand(false)
            .vexpand(false)
            .can_target(false)
            .css_classes(["mac-switch-knob"])
            .build();
        // La lente, por encima de la perilla y sobresaliendo del carril.
        let glass = DrawingArea::builder().can_target(false).visible(false).build();

        root.append(&knob);
        root.append(&glass);
        let slide = Rc::new(Slide::default());
        install_layout(&root, &knob, &glass, &slide);

        let sw = Self {
            root,
            knob,
            glass,
            slide,
            active: Rc::new(Cell::new(active)),
            on_state_set: Rc::new(RefCell::new(None)),
        };
        sw.apply_visual(active);
        sw.install_controllers();
        sw
    }

    /// Constructor estilo builder compatible con el patrón de `gtk4::Switch::builder()`.
    pub fn builder() -> MacSwitchBuilder {
        MacSwitchBuilder::default()
    }

    /// Devuelve el widget GTK raíz para añadirlo a contenedores.
    pub fn widget(&self) -> &GtkBox {
        &self.root
    }

    /// Indica si el toggle está activado.
    pub fn is_active(&self) -> bool {
        self.active.get()
    }

    /// Cambia el estado visual sin disparar `connect_state_set` (seguro para sincronización).
    pub fn set_active(&self, active: bool) {
        self.apply_visual(active);
    }

    /// Alias de `set_active` para compatibilidad directa con código que usaba `Switch::set_state`.
    pub fn set_state(&self, active: bool) {
        self.apply_visual(active);
    }

    /// Registra un manejador invocado cuando el usuario alterna el toggle.
    pub fn connect_state_set<F>(&self, f: F)
    where
        F: Fn(&MacSwitch, bool) -> glib::Propagation + 'static,
    {
        *self.on_state_set.borrow_mut() = Some(Rc::new(f));
    }

    fn apply_visual(&self, active: bool) {
        self.active.set(active);
        self.paint_as(active);
        let to = if active { 1.0 } else { 0.0 };
        if self.root.is_mapped() {
            self.slide.go(to);
            self.animate();
        } else {
            self.slide.jump(to);
            self.root.queue_allocate();
        }
    }

    /// Color del carril: encendido o apagado.
    fn paint_as(&self, active: bool) {
        if active {
            self.root.set_state_flags(StateFlags::CHECKED, false);
        } else {
            self.root.unset_state_flags(StateFlags::CHECKED);
        }
    }

    /// Mueve la perilla fotograma a fotograma hasta que se queda quieta.
    fn animate(&self) {
        if self.slide.ticking.replace(true) {
            return;
        }
        self.slide.motion.restart();
        let (slide, knob, glass) = (self.slide.clone(), self.knob.downgrade(), self.glass.downgrade());
        self.root.add_tick_callback(move |root, clock| {
            let (Some(knob), Some(glass)) = (knob.upgrade(), glass.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            let animated = lens::animations_enabled(root);
            let sliding = slide.advance(clock.frame_time(), animated);
            let travel = f64::from(root.width() - knob.width());
            let tinting = slide.advance_tint(clock.frame_time(), root.state_flags().contains(StateFlags::CHECKED), animated);
            let morphing = slide.motion.advance(clock.frame_time(), slide.pos.get() * travel, animated);
            if slide.motion.is_glass() {
                knob.add_css_class(lens::HIDDEN_KNOB);
            } else {
                knob.remove_css_class(lens::HIDDEN_KNOB);
            }
            glass.set_visible(slide.motion.is_glass());
            root.queue_allocate();
            glass.queue_draw();
            // Quieta y sin soltar no hay nada que repintar: el arrastre vuelve a llamar aquí.
            if sliding || morphing || tinting {
                return glib::ControlFlow::Continue;
            }
            slide.ticking.set(false);
            glib::ControlFlow::Break
        });
    }

    fn user_toggle(&self) {
        if !self.root.is_sensitive() {
            return;
        }
        let next = !self.active.get();
        self.apply_visual(next);
        let cb = self.on_state_set.borrow().clone();
        if let Some(cb) = cb {
            if cb(self, next) == glib::Propagation::Stop {
                self.apply_visual(!next);
            }
        }
    }

    fn install_controllers(&self) {
        let press = GestureDrag::new();
        press.set_button(1);

        let sw = self.clone();
        press.connect_drag_begin(move |_, x, y| {
            if !sw.root.is_sensitive() {
                return;
            }
            sw.root.set_state_flags(StateFlags::ACTIVE, false);
            sw.slide.pressed.set(Some((x, y)));
            sw.slide.cancel_hold();
            let held = sw.clone();
            let id = glib::timeout_add_local_once(HOLD, move || {
                held.slide.hold.borrow_mut().take();
                held.slide.motion.hold(true);
                held.animate();
            });
            sw.slide.hold.replace(Some(id));
        });

        let sw = self.clone();
        press.connect_drag_update(move |press, dx, _| {
            if sw.slide.pressed.get().is_none() {
                return;
            }
            let from = match sw.slide.dragged_from.get() {
                Some(from) => from,
                None if dx.abs() < DRAG_THRESHOLD => return,
                None => {
                    // Arrastrar la perilla no desplaza la lista que la contiene.
                    press.set_state(EventSequenceState::Claimed);
                    sw.slide.cancel_hold();
                    sw.slide.motion.hold(true);
                    let from = sw.slide.pos.get();
                    sw.slide.dragged_from.set(Some(from));
                    from
                }
            };
            let travel = f64::from(sw.root.width() - sw.knob.width()).max(1.0);
            sw.slide.jump((from + dx / travel).clamp(0.0, 1.0));
            sw.paint_as(sw.slide.pos.get() > 0.5);
            sw.animate();
        });

        let sw = self.clone();
        press.connect_drag_end(move |_, dx, dy| {
            let Some((x, y)) = sw.release() else { return };
            if sw.slide.dragged_from.take().is_some() {
                let active = sw.slide.pos.get() > 0.5;
                if active == sw.active.get() {
                    sw.apply_visual(active);
                } else {
                    sw.user_toggle();
                }
                return;
            }
            let (x, y) = (x + dx, y + dy);
            let (w, h) = (sw.root.width() as f64, sw.root.height() as f64);
            let edge = TRACK_PADDING;
            if x >= -edge && y >= -edge && x <= w + edge && y <= h + edge {
                sw.user_toggle();
            }
        });

        let sw = self.clone();
        press.connect_cancel(move |_, _| {
            sw.release();
            if sw.slide.dragged_from.take().is_some() {
                sw.apply_visual(sw.active.get());
            }
        });
        self.root.add_controller(press);

        let key = EventControllerKey::new();
        let sw_k = self.clone();
        key.connect_key_pressed(move |_, keyval, _, _| {
            if matches!(keyval, Key::space | Key::Return | Key::KP_Enter) {
                sw_k.user_toggle();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.root.add_controller(key);
    }

    /// Suelta la perilla: deja de ser cristal. Devuelve dónde se pulsó, si lo estaba.
    fn release(&self) -> Option<(f64, f64)> {
        self.slide.cancel_hold();
        self.slide.motion.hold(false);
        if self.slide.motion.is_glass() {
            self.animate();
        }
        self.root.unset_state_flags(StateFlags::ACTIVE);
        self.slide.pressed.take()
    }
}

/// Relleno del carril alrededor de la perilla (`box.mac-switch` en switch.css). Las coordenadas del
/// widget empiezan por dentro de él.
const TRACK_PADDING: f64 = 2.0;

/// Coloca la perilla según `slide` y la lente alrededor del carril. El tamaño lo pone la perilla (y el
/// mínimo de la hoja de estilo).
fn install_layout(root: &GtkBox, knob: &GtkBox, glass: &DrawingArea, slide: &Rc<Slide>) {
    let (measured, placed) = (knob.downgrade(), knob.downgrade());
    let (glass_weak, at) = (glass.downgrade(), slide.clone());
    root.set_layout_manager(Some(LensLayout::new(
        move |orientation| {
            let (min, natural, ..) = measured.upgrade().map_or((0, 0, -1, -1), |k| k.measure(orientation, -1));
            (min, natural)
        },
        move |w, h| {
            let Some(knob) = placed.upgrade() else { return };
            let (_, kw, _, _) = knob.measure(Orientation::Horizontal, -1);
            let (_, kh, _, _) = knob.measure(Orientation::Vertical, -1);
            let x = f64::from(w - kw) * at.pos.get();
            // Con decimales: el deslizamiento no va a saltos de un píxel.
            let shift = gtk4::gsk::Transform::new().translate(&gtk4::graphene::Point::new(x as f32, ((h - kh) / 2) as f32));
            knob.allocate(kw, kh, -1, Some(shift));
            if let Some(glass) = glass_weak.upgrade() {
                lens::place(&glass, w, h);
            }
        },
    )));
    let (knob, slide) = (knob.downgrade(), slide.clone());
    glass.set_draw_func(move |area, cr, w, h| {
        let Some(knob) = knob.upgrade() else { return };
        let o = f64::from(lens::OVERFLOW);
        let (w, h) = (f64::from(w) - 2.0 * o, f64::from(h) - 2.0 * o);
        let (kw, kh) = (f64::from(knob.width()), f64::from(knob.height()));
        let at = Rect::new(o + (w - kw) * slide.pos.get(), o + (h - kh) / 2.0, kw, kh);
        let track = Rect::new(o, o, w, h).inset(-TRACK_PADDING);
        paint_lens(cr, area, at, track, &slide);
    });
}

/// La perilla hecha lente: deja ver el carril reducido, con el fondo alrededor.
fn paint_lens(cr: &gtk4::cairo::Context, area: &DrawingArea, knob: Rect, track: Rect, slide: &Slide) {
    let dark = crate::glass::widget_is_dark(area);
    let p = slide.motion.glass();
    let r = slide.motion.lens_rect(knob, LENS_GROWTH.0, LENS_GROWTH.1);
    lens::paint_shadow(cr, r, p);

    // El fondo real no se puede leer: el de una tarjeta, que es donde van los interruptores.
    let (ground, ink) = if dark { (0.19, 1.0) } else { (0.98, 0.0) };
    let accent = crate::paint::theme_accent(area);
    let device = f64::from(area.scale_factor()).max(1.0) * 2.0;
    lens::minify(cr, r, device, LENS_ZOOM, p, dark, |c| {
        c.set_source_rgb(ground, ground, ground);
        let _ = c.paint();
        track.capsule(c);
        shape::fill(c, Rgba::new(ink, ink, ink, 0.22));
        track.capsule(c);
        shape::fill(c, Rgba { a: accent.a * slide.tint.get(), ..accent });
    });
    // El blanco de la perilla, que se va aclarando.
    lens::paint_veil(cr, r, p, 0.0, 0.0);
}

/// Builder ergonómico para `MacSwitch`.
#[derive(Default)]
pub struct MacSwitchBuilder {
    active: bool,
    valign: Option<Align>,
    halign: Option<Align>,
    sensitive: Option<bool>,
    tooltip_text: Option<String>,
    margin_end: Option<i32>,
    extra_classes: Vec<String>,
}

impl MacSwitchBuilder {
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn valign(mut self, valign: Align) -> Self {
        self.valign = Some(valign);
        self
    }

    pub fn halign(mut self, halign: Align) -> Self {
        self.halign = Some(halign);
        self
    }

    pub fn sensitive(mut self, sensitive: bool) -> Self {
        self.sensitive = Some(sensitive);
        self
    }

    pub fn tooltip_text(mut self, text: &str) -> Self {
        self.tooltip_text = Some(text.to_string());
        self
    }

    pub fn margin_end(mut self, margin: i32) -> Self {
        self.margin_end = Some(margin);
        self
    }

    pub fn css_classes<'a, I>(mut self, classes: I) -> Self
    where
        I: IntoIterator<Item = &'a str>,
    {
        for cls in classes {
            if cls != "macos-switch" && cls != "mac-switch" {
                self.extra_classes.push(cls.to_string());
            }
        }
        self
    }

    pub fn build(self) -> MacSwitch {
        let sw = MacSwitch::new(self.active);
        if let Some(v) = self.valign {
            sw.root.set_valign(v);
        }
        if let Some(h) = self.halign {
            sw.root.set_halign(h);
        }
        if let Some(s) = self.sensitive {
            sw.root.set_sensitive(s);
        }
        if let Some(ref t) = self.tooltip_text {
            sw.root.set_tooltip_text(Some(t));
        }
        if let Some(m) = self.margin_end {
            sw.root.set_margin_end(m);
        }
        for cls in self.extra_classes {
            sw.root.add_css_class(&cls);
        }
        sw
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_knob_slides_to_the_other_side() {
        let s = Slide::default();
        s.go(1.0);
        let mut now = 1_000_000;
        let mut last = 0.0;
        let mut frames = 0;
        while s.advance(now, true) {
            assert!(s.pos.get() >= last);
            last = s.pos.get();
            now += 16_667;
            frames += 1;
            assert!(frames < 60);
        }
        assert_eq!(s.pos.get(), 1.0);
        assert!((11..=14).contains(&frames), "{frames} fotogramas");
    }

    #[test]
    fn a_change_halfway_turns_back_from_where_it_is() {
        let s = Slide::default();
        s.go(1.0);
        for i in 0..7 {
            s.advance(1_000_000 + i * 16_667, true);
        }
        let halfway = s.pos.get();
        assert!(halfway > 0.1 && halfway < 0.9);
        s.go(0.0);
        s.advance(2_000_000, true);
        s.advance(2_016_667, true);
        assert!((s.pos.get() - halfway).abs() < 0.1);
    }

    #[test]
    fn without_animations_it_jumps() {
        let s = Slide::default();
        s.go(1.0);
        assert!(!s.advance(1, false));
        assert_eq!(s.pos.get(), 1.0);
    }
}

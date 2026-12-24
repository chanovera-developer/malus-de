//! El botón de una app en una tienda, calcado del App Store: una cápsula («Obtener», «Abrir»…) que
//! al empezar encoge hasta quedar en el anillo de avance ([`ProgressRing`]), y que al acabar crece
//! desde el borde izquierdo mientras el anillo se desvanece.
//!
//! La cápsula conserva su sitio mientras está el anillo, así que lo de alrededor no se mueve.

use crate::progress_ring::{animations, track, Progress, ProgressRing, LINE, SIZE};
use crate::surface::{pill_fill, pill_radius, Pill};
use crate::tokens::Rgba;
use crate::{button, paint, shape};
use gtk4::prelude::*;
use gtk4::{glib, Align, Button, DrawingArea, Overlay, StateFlags};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Ancho mínimo: «Obtener» y «Abrir» miden lo mismo.
const MIN_WIDTH: i32 = 76;
/// Duración de cada cambio, en segundos.
const TO_RING: f64 = 0.2;
const TO_PILL: f64 = 0.25;

#[derive(Clone, Copy, PartialEq)]
enum Morph {
    ToRing,
    /// Con el anillo completo (acabó) o vacío (se canceló).
    ToPill { done: bool },
}

struct Inner {
    look: Pill,
    root: Overlay,
    /// Lo que se dibuja durante el cambio, debajo del texto.
    morph_area: DrawingArea,
    pill: Overlay,
    button: Button,
    stop: String,
    ring: RefCell<Option<ProgressRing>>,
    on_stop: RefCell<Option<Rc<dyn Fn()>>>,
    morph: Cell<Option<(Morph, f64)>>,
    ticking: Cell<bool>,
}

#[derive(Clone)]
pub struct InstallButton(Rc<Inner>);

impl InstallButton {
    /// `stop`: el aviso del anillo, lo que hace pulsarlo.
    pub fn new(text: &str, look: Pill, stop: &str) -> Self {
        let (pill, button) = button::pill(text, look);
        button.set_width_request(MIN_WIDTH);
        let morph_area = DrawingArea::builder().can_target(false).build();
        let root = Overlay::builder().child(&morph_area).halign(Align::Center).valign(Align::Center).build();
        root.add_overlay(&pill);
        root.set_measure_overlay(&pill, true);
        let inner = Rc::new(Inner {
            look,
            root,
            morph_area: morph_area.clone(),
            pill,
            button,
            stop: stop.into(),
            ring: RefCell::default(),
            on_stop: RefCell::default(),
            morph: Cell::new(None),
            ticking: Cell::new(false),
        });
        let weak = Rc::downgrade(&inner);
        morph_area.set_draw_func(move |area, cr, w, h| {
            let Some(this) = weak.upgrade() else { return };
            let Some((morph, t)) = this.morph.get() else { return };
            draw(&this, morph, t, area, cr, f64::from(w), f64::from(h));
        });
        Self(inner)
    }

    /// Lo que se coloca.
    pub fn widget(&self) -> &Overlay {
        &self.0.root
    }

    /// El botón de la cápsula.
    pub fn button(&self) -> &Button {
        &self.0.button
    }

    /// Se pulsó el anillo.
    pub fn connect_stop(&self, f: impl Fn() + 'static) {
        *self.0.on_stop.borrow_mut() = Some(Rc::new(f));
    }

    /// Enseña el anillo.
    pub fn set_progress(&self, progress: Progress) {
        let this = &self.0;
        if let Some(ring) = &*this.ring.borrow() {
            ring.set(progress);
            // Vuelve a empezar antes de que acabe de cerrarse.
            if !matches!(this.morph.get(), Some((Morph::ToPill { .. }, _))) {
                return;
            }
        }
        let ring = this.ring.borrow_mut().take().unwrap_or_else(|| self.make_ring());
        ring.set(progress);
        ring.widget().set_can_target(true);
        *this.ring.borrow_mut() = Some(ring);
        this.button.set_can_target(false);
        this.button.set_can_focus(false);
        self.start(Morph::ToRing);
    }

    /// Enseña la cápsula con `text`. `done`: se llega aquí por haber acabado, no por cancelar.
    pub fn set_ready(&self, text: &str, sensitive: bool, done: bool) {
        let this = &self.0;
        button::set_text(&this.button, text);
        this.button.set_sensitive(sensitive);
        this.button.set_can_target(true);
        this.button.set_can_focus(true);
        let closing = matches!(this.morph.get(), Some((Morph::ToPill { .. }, _)));
        if let (Some(ring), false) = (&*this.ring.borrow(), closing) {
            ring.widget().set_can_target(false);
        } else {
            return;
        }
        self.start(Morph::ToPill { done });
    }

    fn make_ring(&self) -> ProgressRing {
        let this = &self.0;
        // Sobre una imagen o un color, el acento no se lee.
        let on_color = this.look == Pill::OnColor;
        let ring = ProgressRing::with(&this.stop, move |a| if on_color { paint::foreground(a) } else { paint::theme_accent(a) });
        let weak = Rc::downgrade(this);
        ring.button().connect_clicked(move |_| {
            let f = weak.upgrade().and_then(|t| t.on_stop.borrow().clone());
            if let Some(f) = f {
                f();
            }
        });
        this.root.add_overlay(ring.widget());
        ring
    }

    fn start(&self, morph: Morph) {
        let this = &self.0;
        if !this.root.is_mapped() || !animations(&this.root) {
            this.morph.set(Some((morph, 1.0)));
            self.finish(morph);
            return;
        }
        this.morph.set(Some((morph, 0.0)));
        self.apply(morph, 0.0);
        if this.ticking.replace(true) {
            return;
        }
        let (weak, last) = (Rc::downgrade(this), Cell::new(None::<i64>));
        this.root.add_tick_callback(move |_, clock| {
            let Some(this) = weak.upgrade().map(InstallButton) else { return glib::ControlFlow::Break };
            let now = clock.frame_time();
            let dt = last.replace(Some(now)).map_or(0.0, |l| (now - l).clamp(0, 50_000) as f64 / 1e6);
            let Some((morph, t)) = this.0.morph.get() else {
                this.0.ticking.set(false);
                return glib::ControlFlow::Break;
            };
            let t = t + dt / if morph == Morph::ToRing { TO_RING } else { TO_PILL };
            if t >= 1.0 {
                this.0.ticking.set(false);
                this.finish(morph);
                return glib::ControlFlow::Break;
            }
            this.0.morph.set(Some((morph, t)));
            this.apply(morph, t);
            glib::ControlFlow::Continue
        });
    }

    /// Opacidad del texto y del anillo a mitad del cambio; el fondo lo pone [`draw`].
    fn apply(&self, morph: Morph, t: f64) {
        let this = &self.0;
        if let Some(bg) = this.pill.child() {
            bg.set_opacity(0.0);
        }
        let (text, ring) = match morph {
            Morph::ToRing => (1.0 - t, ((t - 0.6) / 0.4).max(0.0)),
            Morph::ToPill { .. } => (1.0, 0.0),
        };
        this.button.set_opacity(text);
        if let Some(r) = &*this.ring.borrow() {
            r.widget().set_opacity(ring);
        }
        this.morph_area.queue_draw();
    }

    fn finish(&self, morph: Morph) {
        let this = &self.0;
        this.morph.set(None);
        this.morph_area.queue_draw();
        let on = morph != Morph::ToRing;
        if let Some(bg) = this.pill.child() {
            bg.set_opacity(if on { 1.0 } else { 0.0 });
        }
        this.button.set_opacity(if on { 1.0 } else { 0.0 });
        if on {
            if let Some(ring) = this.ring.borrow_mut().take() {
                this.root.remove_overlay(ring.widget());
            }
        } else if let Some(ring) = &*this.ring.borrow() {
            ring.widget().set_opacity(1.0);
        }
    }
}

fn ease_out(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn draw(this: &Inner, morph: Morph, t: f64, area: &DrawingArea, cr: &gtk4::cairo::Context, w: f64, h: f64) {
    if w <= 2.0 || h <= 2.0 {
        return;
    }
    let fill = pill_fill(this.look, crate::glass::widget_is_dark(area), StateFlags::empty());
    let e = ease_out(t);
    let ring = f64::from(SIZE);
    match morph {
        Morph::ToRing => {
            // Encoge hacia el centro, que es donde aparece el anillo.
            let (pw, ph) = (w + (ring - w) * e, h + (ring - h) * e);
            shape::squircle(cr, (w - pw) / 2.0, (h - ph) / 2.0, pw, ph, pill_radius(ph));
            shape::fill(cr, fill.with_alpha(fill.a * (1.0 - t)));
        }
        Morph::ToPill { done } => {
            let pw = h + (w - h) * e;
            shape::squircle(cr, 0.5, 0.5, pw - 1.0, h - 1.0, pill_radius(h - 1.0));
            shape::fill(cr, fill);
            let color: Rgba = match (done, this.look) {
                (false, _) => track(area),
                (true, Pill::OnColor) => paint::foreground(area),
                // El anillo de acento no se vería sobre la cápsula de acento.
                (true, Pill::Accent) => Rgba::new(1.0, 1.0, 1.0, 1.0),
                (true, _) => paint::theme_accent(area),
            };
            cr.new_path();
            cr.set_line_width(LINE);
            cr.arc(h / 2.0, h / 2.0, (ring.min(h) - LINE) / 2.0, 0.0, std::f64::consts::TAU);
            shape::stroke_preserve(cr, color.with_alpha(color.a * (1.0 - t)));
            cr.new_path();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_reaches_both_ends() {
        assert_eq!((ease_out(0.0), ease_out(1.0), ease_out(2.0)), (0.0, 1.0, 1.0));
        assert!(ease_out(0.5) > 0.5);
    }
}

//! Anillo de avance de una instalación, el del App Store: gris y abierto, girando, mientras se
//! espera; con el arco de acento y un cuadro de «parar» dentro mientras se puede interrumpir, y sin
//! el cuadro en el tramo final.

use crate::tokens::Rgba;
use crate::{paint, shape};
use gtk4::prelude::*;
use gtk4::{glib, Align, Button, DrawingArea, Overlay, StateFlags};
use std::cell::Cell;
use std::f64::consts::TAU;
use std::rc::Rc;

pub const SIZE: i32 = 26;
pub(crate) const LINE: f64 = 2.0;
/// Vueltas por segundo del anillo abierto, y parte de la vuelta que ocupa.
const SPEED: f64 = 1.0;
const OPEN_ARC: f64 = 0.8;
/// Constante de tiempo, en segundos, con la que el arco alcanza cada nuevo valor.
const EASE: f64 = 0.12;

/// Lo que enseña el anillo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    /// Sin empezar o sin saber cuánto falta.
    Waiting,
    /// Fracción hecha; se puede parar.
    Running(f64),
    /// Fracción hecha, en el tramo que ya no se puede parar.
    Finishing(f64),
}

impl Progress {
    fn fraction(self) -> Option<f64> {
        match self {
            Progress::Waiting => None,
            Progress::Running(f) | Progress::Finishing(f) => Some(f.clamp(0.0, 1.0)),
        }
    }
}

struct Inner {
    area: DrawingArea,
    button: Button,
    progress: Cell<Progress>,
    /// Fracción dibujada, que persigue a la de `progress`.
    shown: Cell<f64>,
    phase: Cell<f64>,
    ticking: Cell<bool>,
}

#[derive(Clone)]
pub struct ProgressRing {
    root: Overlay,
    inner: Rc<Inner>,
}

/// Gris del anillo vacío: el mismo tono que la cápsula de «Obtener».
pub(crate) fn track(area: &DrawingArea) -> Rgba {
    paint::foreground(area).with_alpha(if crate::glass::widget_is_dark(area) { 0.16 } else { 0.08 })
}

impl ProgressRing {
    /// `tooltip`: lo que hace pulsarlo (parar).
    pub fn new(tooltip: &str) -> Self {
        Self::with(tooltip, paint::theme_accent)
    }

    /// Con el arco del color que dé `color`.
    pub fn with(tooltip: &str, color: impl Fn(&DrawingArea) -> Rgba + 'static) -> Self {
        Self::build(tooltip, SIZE, track, color)
    }

    /// Solo el anillo abierto que gira, de acento, de `size` × `size` y sin nada que pulsar.
    pub fn spinner(size: i32) -> Self {
        let ring = Self::build("", size, paint::theme_accent, paint::theme_accent);
        ring.root.set_can_target(false);
        ring.inner.button.set_can_focus(false);
        ring
    }

    fn build(
        tooltip: &str,
        size: i32,
        waiting: impl Fn(&DrawingArea) -> Rgba + 'static,
        color: impl Fn(&DrawingArea) -> Rgba + 'static,
    ) -> Self {
        crate::style::ensure();
        let area = DrawingArea::builder().content_width(size).content_height(size).can_target(false).build();
        let button = Button::builder()
            .has_frame(false)
            .css_classes(["mui-button"])
            .width_request(size)
            .height_request(size)
            .build();
        button.set_tooltip_text(Some(tooltip).filter(|t| !t.is_empty()));
        let root = Overlay::builder().child(&area).halign(Align::Center).valign(Align::Center).build();
        root.add_overlay(&button);
        let inner = Rc::new(Inner {
            area: area.clone(),
            button: button.clone(),
            progress: Cell::new(Progress::Waiting),
            shown: Cell::new(0.0),
            phase: Cell::new(0.0),
            ticking: Cell::new(false),
        });
        let weak = Rc::downgrade(&inner);
        area.set_draw_func(move |area, cr, w, h| {
            let Some(this) = weak.upgrade() else { return };
            let r = f64::from(w.min(h)) / 2.0 - LINE / 2.0;
            let (cx, cy) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
            let color = color(area);
            cr.set_line_width(LINE);
            let arc = |from: f64, sweep: f64, color: Rgba| {
                let start = (from - 0.25) * TAU;
                cr.new_path();
                cr.arc(cx, cy, r, start, start + sweep * TAU);
                shape::stroke_preserve(cr, color);
                cr.new_path();
            };
            let progress = this.progress.get();
            match progress.fraction() {
                None => arc(this.phase.get(), OPEN_ARC, waiting(area)),
                Some(_) => {
                    arc(0.0, 1.0, track(area));
                    arc(0.0, this.shown.get(), color);
                }
            }
            // Esperando también se puede parar: el cuadro sale al pasar el cursor.
            let hover = this.button.state_flags().contains(StateFlags::PRELIGHT);
            let stop = match progress {
                Progress::Running(_) => true,
                Progress::Waiting => hover,
                Progress::Finishing(_) => false,
            };
            if stop && this.button.is_sensitive() {
                shape::squircle(cr, cx - 3.5, cy - 3.5, 7.0, 7.0, 2.0);
                shape::fill(cr, color);
            }
        });
        {
            let area = area.clone();
            button.connect_state_flags_changed(move |_, _| area.queue_draw());
        }
        {
            // Colocado, vive aunque nadie guarde el `ProgressRing`.
            let inner = inner.clone();
            root.connect_destroy(move |_| {
                let _ = &inner;
            });
        }
        let ring = Self { root, inner };
        ring.animate();
        ring
    }

    pub fn widget(&self) -> &Overlay {
        &self.root
    }

    /// El botón de parar. No responde en el tramo final.
    pub fn button(&self) -> &Button {
        &self.inner.button
    }

    pub fn set(&self, progress: Progress) {
        let this = &self.inner;
        let before = this.progress.replace(progress);
        if before == progress {
            return;
        }
        if before == Progress::Waiting {
            this.shown.set(0.0);
        }
        this.button.set_can_target(!matches!(progress, Progress::Finishing(_)));
        this.button.set_can_focus(!matches!(progress, Progress::Finishing(_)));
        self.animate();
        this.area.queue_draw();
    }

    /// Gira o alcanza el nuevo valor, y para cuando no queda nada que mover.
    fn animate(&self) {
        if self.inner.ticking.replace(true) {
            return;
        }
        let (weak, last) = (Rc::downgrade(&self.inner), Cell::new(None::<i64>));
        self.inner.area.add_tick_callback(move |area, clock| {
            let Some(this) = weak.upgrade() else { return glib::ControlFlow::Break };
            let now = clock.frame_time();
            let dt = last.replace(Some(now)).map_or(0.0, |l| (now - l).clamp(0, 100_000) as f64 / 1e6);
            area.queue_draw();
            let Some(target) = this.progress.get().fraction() else {
                this.phase.set((this.phase.get() + dt * SPEED).fract());
                return glib::ControlFlow::Continue;
            };
            let left = target - this.shown.get();
            if left.abs() < 0.002 || !animations(area) {
                this.shown.set(target);
                this.ticking.set(false);
                return glib::ControlFlow::Break;
            }
            this.shown.set(this.shown.get() + left * (1.0 - (-dt / EASE).exp()));
            glib::ControlFlow::Continue
        });
    }
}

/// Las animaciones están activadas en el sistema.
pub(crate) fn animations(widget: &impl IsA<gtk4::Widget>) -> bool {
    widget.settings().is_gtk_enable_animations()
}

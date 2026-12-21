//! Aviso breve al pie de la ventana («Copiado», «Guardado»…): cápsula squircle que aparece con
//! un fundido sobre el contenido y se va sola.
//!
//! ```ignore
//! let toast = Toast::new();
//! overlay.add_overlay(toast.widget()); // el `Overlay` que envuelve el contenido de la ventana
//! toast.show("Copiado");
//! ```

use crate::shape;
use crate::tokens::Rgba;
use gtk4::prelude::*;
use gtk4::{glib, Align, DrawingArea, Label, Overlay, Revealer, RevealerTransitionType};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// Cuánto se ve el aviso.
pub const DURATION: Duration = Duration::from_millis(2200);
/// Duración del fundido al aparecer y al irse.
const FADE_MS: u32 = 160;
/// Margen alrededor de la cápsula para su sombra.
const SHADOW: i32 = 8;
/// Separación entre la cápsula y el borde inferior de la ventana.
const BOTTOM_GAP: i32 = 18;

/// Aviso al pie. Se clona barato: todas las copias muestran el mismo aviso.
#[derive(Clone)]
pub struct Toast {
    revealer: Revealer,
    label: Label,
    timer: Rc<RefCell<Option<glib::SourceId>>>,
}

impl Default for Toast {
    fn default() -> Self {
        Self::new()
    }
}

impl Toast {
    pub fn new() -> Self {
        crate::style::ensure();
        let label = Label::builder()
            .css_classes(["mui-toast-label"])
            .margin_top(SHADOW + 7)
            .margin_bottom(SHADOW + 7)
            .margin_start(SHADOW + 16)
            .margin_end(SHADOW + 16)
            .build();
        let bg = DrawingArea::builder().can_target(false).build();
        bg.set_draw_func(|area, cr, w, h| {
            let pad = SHADOW as f64;
            let (x, y, w, h) = (pad, pad, w as f64 - 2.0 * pad, h as f64 - 2.0 * pad);
            if w <= 2.0 || h <= 2.0 {
                return;
            }
            // Cápsula: el squircle con radio de medio alto.
            let r = h / 2.0;
            let dark = crate::glass::widget_is_dark(area);
            shape::soft_shadow(cr, x, y, w, h, r, pad * 0.75);
            shape::squircle(cr, x, y, w, h, r);
            shape::fill(cr, if dark { Rgba::new(0.17, 0.17, 0.19, 0.96) } else { Rgba::new(1.0, 1.0, 1.0, 0.97) });
            let edge = if dark { Rgba::new(1.0, 1.0, 1.0, 0.12) } else { Rgba::new(0.0, 0.0, 0.0, 0.08) };
            shape::hairline(cr, x, y, w, h, r, edge);
        });
        let pill = Overlay::builder().child(&bg).build();
        pill.add_overlay(&label);
        pill.set_measure_overlay(&label, true);
        let revealer = Revealer::builder()
            .transition_type(RevealerTransitionType::Crossfade)
            .transition_duration(FADE_MS)
            .halign(Align::Center)
            .valign(Align::End)
            .margin_bottom(BOTTOM_GAP - SHADOW)
            .can_target(false)
            .child(&pill)
            .build();
        Self { revealer, label, timer: Rc::new(RefCell::new(None)) }
    }

    /// Lo que se añade como capa del `Overlay` que envuelve el contenido de la ventana.
    pub fn widget(&self) -> &Revealer {
        &self.revealer
    }

    /// Muestra `text` durante [`DURATION`]. Otro aviso antes de tiempo lo sustituye y vuelve a
    /// contar.
    pub fn show(&self, text: &str) {
        self.label.set_label(text);
        self.revealer.set_reveal_child(true);
        if let Some(id) = self.timer.borrow_mut().take() {
            id.remove();
        }
        let revealer = self.revealer.downgrade();
        let timer = Rc::downgrade(&self.timer);
        let id = glib::timeout_add_local_once(DURATION, move || {
            if let Some(timer) = timer.upgrade() {
                // Ya ha saltado: se olvida sin quitarlo.
                timer.borrow_mut().take();
            }
            if let Some(r) = revealer.upgrade() {
                r.set_reveal_child(false);
            }
        });
        *self.timer.borrow_mut() = Some(id);
    }

    /// Lo quita ya.
    pub fn hide(&self) {
        if let Some(id) = self.timer.borrow_mut().take() {
            id.remove();
        }
        self.revealer.set_reveal_child(false);
    }
}

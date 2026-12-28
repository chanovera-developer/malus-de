//! Ir a la carpeta anterior o a la siguiente deslizando dos dedos de lado en el trackpad, o con los botones
//! «Atrás» y «Adelante» de un ratón (con ellos llega también el gesto de tres dedos).

use gtk4::{gdk, glib, prelude::*};
use malus_de_common::config::TrackpadPrefsConfig;
use std::cell::Cell;

/// Botones de un ratón con «Atrás» y «Adelante», con el número que les da GTK.
const BACK: u32 = 8;
const FORWARD: u32 = 9;
/// Recorrido de los dedos con el que se cambia de carpeta.
const FAR: f64 = 110.0;

/// Un desplazamiento de dos dedos, desde que se apoyan hasta que se levantan.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Swipe {
    x: f64,
    y: f64,
    /// Ya cambió de carpeta, o es otra cosa: no hace nada más hasta que se levanten los dedos.
    over: bool,
}

impl Swipe {
    /// Suma un movimiento. `scrolls` dice si lo de debajo aún puede desplazarse hacia allí: entonces el
    /// gesto es suyo. Devuelve si hay que ir atrás (`true`) o adelante.
    fn add(&mut self, dx: f64, dy: f64, scrolls: impl FnOnce(bool) -> bool) -> Option<bool> {
        if self.over {
            return None;
        }
        self.x += dx;
        self.y += dy;
        if self.y.abs() > self.x.abs().max(12.0) || (self.x != 0.0 && scrolls(self.x < 0.0)) {
            self.over = true;
            return None;
        }
        if self.x.abs() < FAR {
            return None;
        }
        self.over = true;
        Some(self.x < 0.0)
    }
}

/// Si lo que hay en `(x, y)`, o algo que lo contiene, puede desplazarse hacia la izquierda (`left`) o hacia
/// la derecha.
fn can_scroll(root: &gtk4::Widget, (x, y): (f64, f64), left: bool) -> bool {
    let mut widget = root.pick(x, y, gtk4::PickFlags::DEFAULT);
    while let Some(current) = widget {
        if let Some(scroller) = current.downcast_ref::<gtk4::ScrolledWindow>() {
            let h = scroller.hadjustment();
            let room = if left { h.value() - h.lower() } else { h.upper() - h.page_size() - h.value() };
            if scroller.policy().0 != gtk4::PolicyType::Never && room > 0.5 {
                return true;
            }
        }
        widget = current.parent();
    }
    false
}

/// Llama a `turn` con `true` para ir atrás y con `false` para ir adelante.
pub fn attach(root: &impl IsA<gtk4::Widget>, turn: impl Fn(bool) + Clone + 'static) {
    let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
    scroll.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let swipe = std::rc::Rc::new(Cell::new(Swipe::default()));
    let start = swipe.clone();
    scroll.connect_scroll_begin(move |_| {
        let two_fingers = matches!(TrackpadPrefsConfig::load().swipe_pages_idx, 1 | 3);
        start.set(Swipe { over: !two_fingers, ..Swipe::default() });
    });
    let turn_swipe = turn.clone();
    scroll.connect_scroll(move |scroll, dx, dy| {
        // Las ruedas no tienen principio ni fin: lo suyo es desplazar.
        if scroll.unit() != gdk::ScrollUnit::Surface {
            return glib::Propagation::Proceed;
        }
        let mut now = swipe.get();
        let back = now.add(dx, dy, |left| {
            scroll.widget().zip(scroll.current_event()).is_some_and(|(root, event)| {
                event.position().and_then(|(x, y)| to_widget(&root, x, y)).is_some_and(|at| can_scroll(&root, at, left))
            })
        });
        swipe.set(now);
        if let Some(back) = back {
            turn_swipe(back);
        }
        glib::Propagation::Proceed
    });
    root.add_controller(scroll);

    let buttons = gtk4::GestureClick::builder().button(0).propagation_phase(gtk4::PropagationPhase::Capture).build();
    buttons.connect_pressed(move |gesture, _, _, _| {
        let button = gesture.current_button();
        if button == BACK || button == FORWARD {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            turn(button == BACK);
        }
    });
    root.add_controller(buttons);
}

/// De la superficie de la ventana, que lleva la sombra alrededor, a `widget`.
fn to_widget(widget: &gtk4::Widget, x: f64, y: f64) -> Option<(f64, f64)> {
    let native = widget.native()?;
    let (left, top) = native.surface_transform();
    let at = gtk4::graphene::Point::new((x - left) as f32, (y - top) as f32);
    native.compute_point(widget, &at).map(|p| (p.x().into(), p.y().into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swipe(dx: f64, dy: f64, scrolls: bool) -> Vec<bool> {
        let mut swipe = Swipe::default();
        (0..40).filter_map(|_| swipe.add(dx, dy, |_| scrolls)).collect()
    }

    #[test]
    fn a_long_sideways_swipe_turns_one_page() {
        assert_eq!(swipe(-10.0, 1.0, false), [true]);
        assert_eq!(swipe(10.0, -1.0, false), [false]);
    }

    #[test]
    fn scrolling_does_not_turn_pages() {
        assert!(swipe(1.0, 10.0, false).is_empty(), "arriba y abajo");
        assert!(swipe(10.0, 0.0, true).is_empty(), "las columnas aún se mueven");
    }
}

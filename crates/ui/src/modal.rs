//! Modales de una app: velo sobre la ventana padre mientras hay uno abierto ([`Scrim`]) y su
//! teclado ([`keys`]: Esc cierra, Intro pulsa el botón por defecto).
//!
//! Los modales no dibujan radio propio: el compositor recorta toda ventana con
//! `window_corner_radius`, el mismo que su ventana padre ([`crate::tokens::window_radius`]).

use gtk4::prelude::*;
use gtk4::{gdk, glib, Box as GtkBox, Button, EventControllerKey, PropagationPhase, Revealer, RevealerTransitionType};

/// Duración del fundido del velo.
const FADE_MS: u32 = 150;

/// Velo negro al [`crate::tokens::alpha::SCRIM`] (en la hoja del crate, `box.mui-scrim`) que se pone encima del contenido de la ventana (como capa de
/// un `Overlay`) y se funde al abrir y cerrar un modal.
#[derive(Clone)]
pub struct Scrim {
    revealer: Revealer,
}

impl Default for Scrim {
    fn default() -> Self {
        Self::new()
    }
}

impl Scrim {
    pub fn new() -> Self {
        crate::style::ensure();
        let revealer = Revealer::builder()
            .transition_type(RevealerTransitionType::Crossfade)
            .transition_duration(FADE_MS)
            .can_target(false)
            .child(&GtkBox::builder().hexpand(true).vexpand(true).css_classes(["mui-scrim"]).build())
            .build();
        Self { revealer }
    }

    /// Lo que se añade como capa del `Overlay` de la ventana.
    pub fn widget(&self) -> &Revealer {
        &self.revealer
    }

    pub fn set_dimmed(&self, dimmed: bool) {
        self.revealer.set_reveal_child(dimmed);
    }

    /// Presenta `dialog` con el velo puesto, y lo quita cuando el modal se cierra.
    pub fn present(&self, dialog: &impl IsA<gtk4::Window>) {
        self.set_dimmed(true);
        let revealer = self.revealer.downgrade();
        dialog.connect_close_request(move |_| {
            if let Some(r) = revealer.upgrade() {
                r.set_reveal_child(false);
            }
            gtk4::glib::Propagation::Proceed
        });
        dialog.present();
    }
}

/// Teclado de un modal, como en macOS:
/// - Esc, Ctrl+W y Super+W lo cierran. Esc llega después que a los controles, así que un
///   buscador con texto lo usa antes para borrarlo.
/// - Intro pulsa `default` (el botón principal: Guardar, Aceptar, Listo…) si está activo, también
///   con el foco en un campo de texto. Con el foco en otro botón, Intro pulsa ese (así, Intro
///   sobre «Cancelar» cancela). En un texto de varias líneas, Intro sigue siendo un salto de
///   línea. Sin `default`, Intro hace lo de siempre (pulsa el botón con el foco).
pub fn keys(dialog: &impl IsA<gtk4::Window>, default: Option<&Button>) {
    let dialog = dialog.as_ref();
    let close = EventControllerKey::new();
    {
        let d = dialog.downgrade();
        close.connect_key_pressed(move |_, key, _, mods| {
            if is_close_key(key, mods) {
                if let Some(d) = d.upgrade() {
                    d.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    dialog.add_controller(close);

    let Some(default) = default else { return };
    dialog.set_default_widget(Some(default));
    // Antes que los campos de texto, que si no se quedarían con el Intro.
    let enter = EventControllerKey::new();
    enter.set_propagation_phase(PropagationPhase::Capture);
    {
        let d = dialog.downgrade();
        let b = default.downgrade();
        enter.connect_key_pressed(move |_, key, _, mods| {
            let (Some(d), Some(b)) = (d.upgrade(), b.upgrade()) else { return glib::Propagation::Proceed };
            let focus = gtk4::prelude::GtkWindowExt::focus(&d);
            let in_text_view =
                focus.as_ref().is_some_and(|f| f.is::<gtk4::TextView>() || f.ancestor(gtk4::TextView::static_type()).is_some());
            let on_other_button = focus.as_ref().is_some_and(|f| {
                let button = if f.is::<Button>() { Some(f.clone()) } else { f.ancestor(Button::static_type()) };
                button.is_some_and(|other| other != *b.upcast_ref::<gtk4::Widget>())
            });
            if is_enter_key(key, mods) && !in_text_view && !on_other_button && b.is_sensitive() && b.is_visible() {
                b.emit_clicked();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    dialog.add_controller(enter);
}

/// Esc, o W con Ctrl o Super.
fn is_close_key(key: gdk::Key, mods: gdk::ModifierType) -> bool {
    key == gdk::Key::Escape
        || (mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK)
            && matches!(key, gdk::Key::w | gdk::Key::W))
}

/// Intro (también el del teclado numérico) sin Ctrl, Alt ni Super.
fn is_enter_key(key: gdk::Key, mods: gdk::ModifierType) -> bool {
    matches!(key, gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter)
        && !mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_and_enter_keys() {
        let none = gdk::ModifierType::empty();
        assert!(is_close_key(gdk::Key::Escape, none));
        assert!(is_close_key(gdk::Key::w, gdk::ModifierType::CONTROL_MASK));
        assert!(is_close_key(gdk::Key::W, gdk::ModifierType::SUPER_MASK));
        assert!(!is_close_key(gdk::Key::w, none));
        assert!(is_enter_key(gdk::Key::Return, none));
        assert!(is_enter_key(gdk::Key::KP_Enter, gdk::ModifierType::SHIFT_MASK));
        assert!(!is_enter_key(gdk::Key::Return, gdk::ModifierType::CONTROL_MASK));
        assert!(!is_enter_key(gdk::Key::space, none));
    }
}

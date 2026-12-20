//! Modales de una app: velo sobre la ventana padre mientras hay uno abierto.
//!
//! Los modales no dibujan radio propio: el compositor recorta toda ventana con
//! `window_corner_radius`, el mismo que su ventana padre ([`crate::tokens::window_radius`]).

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Revealer, RevealerTransitionType};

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

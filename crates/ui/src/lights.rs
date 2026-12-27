//! Semáforo de una ventana propia de la app (cabecera hecha a mano).
//!
//! Los colores y medidas de los botones vienen de la hoja del semáforo del sistema
//! (`windowcontrols-*.css` en `malus-de-common`), que viste a todas las apps GTK. Aquí se
//! elige qué botones hay y se añaden los puntos apagados: en macOS, una ventana que no se
//! minimiza ni amplía («Acerca de», ajustes pequeños) enseña esos dos círculos en gris.

use gtk4::prelude::*;
use gtk4::{gdk, Align, Box as GtkBox, CssProvider, PackType, WindowControls};
use std::cell::Cell;

/// Qué botones lleva el semáforo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lights {
    /// Cerrar, minimizar y ampliar.
    Full,
    /// Solo cerrar.
    CloseOnly,
    /// Cerrar y dos puntos apagados en lugar de minimizar y ampliar.
    CloseWithDimmed,
}

/// Por encima de la hoja del semáforo del sistema (prioridad de usuario), que fija márgenes.
const PRIORITY: u32 = gtk4::STYLE_PROVIDER_PRIORITY_USER + 4;

pub(crate) const CSS: &str = "
box.mui-lights-dimmed windowcontrols.start { margin-right: 9px; }
box.mui-light-off {
    min-width: 14px; min-height: 14px;
    margin: 10px 9px 10px 0;
    border-radius: 9999px;
    background-image: linear-gradient(to bottom, alpha(currentColor, 0.08), alpha(currentColor, 0.05));
    box-shadow: inset 0.6px 0 0 0 alpha(currentColor, 0.30),
        inset -0.6px 0 0 0 alpha(currentColor, 0.30),
        inset 0 0 0 0.5px alpha(currentColor, 0.06);
}
";

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if INSTALLED.get() {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = CssProvider::new();
    provider.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(&display, &provider, PRIORITY);
    INSTALLED.set(true);
}

/// Semáforo para la cabecera de una ventana, a la izquierda.
pub fn traffic_lights(lights: Lights) -> GtkBox {
    ensure_css();
    let layout = match lights {
        Lights::Full => "close,minimize,maximize:",
        Lights::CloseOnly | Lights::CloseWithDimmed => "close:",
    };
    let controls = WindowControls::builder().side(PackType::Start).decoration_layout(layout).valign(Align::Center).build();
    let bar = GtkBox::builder().valign(Align::Center).build();
    bar.append(&controls);
    if lights == Lights::CloseWithDimmed {
        bar.add_css_class("mui-lights-dimmed");
        for _ in 0..2 {
            bar.append(&GtkBox::builder().css_classes(["mui-light-off"]).valign(Align::Center).sensitive(false).build());
        }
    }
    bar
}

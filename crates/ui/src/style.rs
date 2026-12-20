//! Hoja de estilo de los componentes. Solo deja transparentes los widgets de GTK sobre los que
//! se dibuja (botones, filas, campos, menús): fondos, radios y colores los pinta Cairo.

use gtk4::{gdk, CssProvider};
use std::cell::Cell;

const CSS: &str = include_str!("style.css");

/// Por encima de la hoja de cada app (`APPLICATION + 2`), para que ninguna regla suya más
/// específica (`button.x:hover`) devuelva un fondo o un relleno a un componente.
const PRIORITY: u32 = gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 3;

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

/// Instala la hoja en la pantalla por defecto, una sola vez. Los componentes la llaman al
/// crearse; las apps no tienen que hacer nada.
pub fn ensure() {
    if INSTALLED.get() {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = CssProvider::new();
    provider.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(&display, &provider, PRIORITY);
    INSTALLED.set(true);
}

#[cfg(test)]
mod tests {
    use super::CSS;
    use crate::tokens::alpha;

    #[test]
    fn stylesheet_uses_the_tokens() {
        assert!(CSS.contains(&format!("rgba(0, 0, 0, {})", alpha::SCRIM)));
        assert!(CSS.contains(&format!("alpha(currentColor, {})", alpha::SEPARATOR)));
    }

    #[test]
    fn stylesheet_has_no_rounded_corners_but_capsules() {
        for line in CSS.lines().filter(|l| l.contains("border-radius:")) {
            let value = line.split(':').nth(1).unwrap().trim().trim_end_matches(';');
            assert!(value == "0" || value == "99px", "radio no squircle: {line}");
        }
    }
}

//! Hoja de estilo de los componentes. Solo deja transparentes los widgets de GTK sobre los que
//! se dibuja (botones, filas, campos, menús): fondos, radios y colores los pinta Cairo.

use gtk4::{gdk, CssProvider};
use std::cell::Cell;

const CSS: &str = include_str!("style.css");
const SWITCH_CSS: &str = include_str!("switch.css");
const PILL_CSS: &str = include_str!("pill.css");
const RANGE_CSS: &str = include_str!("range.css");

/// Por encima de las hojas de las apps (hasta `USER + 3`) y de la del sistema (`gtk.css`, de
/// prioridad de usuario, que da fondo y relleno a todo `popover > contents`): ninguna regla
/// suya devuelve un fondo, un radio o un relleno a un componente.
const PRIORITY: u32 = gtk4::STYLE_PROVIDER_PRIORITY_USER + 10;

/// Por debajo de las hojas de las apps: el interruptor trae un aspecto base que cada app (y la
/// hoja del sistema) puede ajustar.
const BASE_PRIORITY: u32 = gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION - 1;

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
    static SWITCH_INSTALLED: Cell<bool> = const { Cell::new(false) };
    static PILL_INSTALLED: Cell<bool> = const { Cell::new(false) };
    static RANGE_INSTALLED: Cell<bool> = const { Cell::new(false) };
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

/// Instala el aspecto base del interruptor, una sola vez.
pub(crate) fn ensure_switch() {
    ensure_base(&SWITCH_INSTALLED, SWITCH_CSS);
}

/// Instala el aspecto base de la cápsula, una sola vez.
pub(crate) fn ensure_pill() {
    ensure_base(&PILL_INSTALLED, PILL_CSS);
}

/// Instala el aspecto base del rango, una sola vez.
pub(crate) fn ensure_range() {
    ensure_base(&RANGE_INSTALLED, RANGE_CSS);
}

/// Instala `css` por debajo de las hojas de las apps, si `installed` no dice que ya está.
fn ensure_base(installed: &'static std::thread::LocalKey<Cell<bool>>, css: &str) {
    if installed.get() {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = CssProvider::new();
    provider.load_from_string(css);
    gtk4::style_context_add_provider_for_display(&display, &provider, BASE_PRIORITY);
    installed.set(true);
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
    fn menu_row_text_moves_with_its_background() {
        use crate::tokens::motion::{MENU_ROW_CURVE, MENU_ROW_MS};
        let (x1, y1, x2, y2) = MENU_ROW_CURVE;
        let rule = format!("transition: color {MENU_ROW_MS}ms cubic-bezier({x1}, {y1}, {x2}, {y2});");
        assert!(CSS.contains(&rule), "style.css debe llevar {rule}");
    }

    #[test]
    fn stylesheet_has_no_rounded_corners_but_capsules() {
        for line in CSS.lines().chain(super::SWITCH_CSS.lines()).chain(super::PILL_CSS.lines()).chain(super::RANGE_CSS.lines()).filter(|l| l.contains("border-radius:")) {
            let value = line.split(':').nth(1).unwrap().trim().trim_end_matches(';');
            assert!(value == "0" || value == "0px" || value == "99px" || value == "999px", "radio no squircle: {line}");
        }
    }
}

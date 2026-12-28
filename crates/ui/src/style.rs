//! Hoja de estilo de los componentes. Solo deja transparentes los widgets de GTK sobre los que
//! se dibuja (botones, filas, campos, menús): fondos, radios y colores los pinta Cairo.

use gtk4::{gdk, CssProvider};
use std::cell::Cell;

const CSS: &str = include_str!("style.css");
const SWITCH_CSS: &str = include_str!("switch.css");
const PILL_CSS: &str = include_str!("pill.css");
const RANGE_CSS: &str = include_str!("range.css");
const LIST_CSS: &str = include_str!("list.css");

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
    static LIST_INSTALLED: Cell<bool> = const { Cell::new(false) };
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
    crate::tab_focus::install();
    // Las filas de lista (`mui-row`) también las usan las apps en filas hechas a mano.
    ensure_list();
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

/// Instala el aspecto base de las filas de lista, una sola vez.
pub(crate) fn ensure_list() {
    ensure_base(&LIST_INSTALLED, LIST_CSS);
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

    /// El tema anima todos los botones: sin esto, el texto llegaría tarde al resaltado.
    #[test]
    fn menu_rows_light_up_without_animation() {
        let start = CSS.find("button.mui-menu-row {").unwrap();
        let rule = &CSS[start..start + CSS[start..].find('}').unwrap()];
        assert!(rule.contains("transition: none;"), "{rule}");
    }

    /// ADR 0022, punto 5: todo radio es squircle dibujado; en CSS solo caben 0 y las cápsulas
    /// (riel y tirador del rango, interruptor, puntos del semáforo, cápsula «Copiado»).
    #[test]
    fn stylesheets_have_no_rounded_corners_but_capsules() {
        let sheets = [
            ("style.css", CSS),
            ("switch.css", super::SWITCH_CSS),
            ("pill.css", super::PILL_CSS),
            ("range.css", super::RANGE_CSS),
            ("list.css", super::LIST_CSS),
            ("sidebar_window.css", crate::sidebar_window::CSS),
            ("sidebar_window.rs (filas)", crate::sidebar_window::NAV_ROW_CSS),
            ("lights.rs", crate::lights::CSS),
        ];
        for (name, sheet) in sheets {
            for decl in sheet.split([';', '{', '}']).filter(|d| d.contains("border-radius")) {
                let Some((prop, value)) = decl.split_once(':') else { continue };
                if prop.trim() != "border-radius" {
                    continue;
                }
                let value = value.trim();
                let ok = matches!(value, "0" | "0px") || value.strip_suffix("px").and_then(|v| v.parse::<u32>().ok()).is_some_and(|v| v >= 99);
                assert!(ok, "{name}: radio que no es squircle ni cápsula: border-radius: {value}");
            }
        }
    }
}

//! Popover con flecha estilo Finder para los menús de la barra de herramientas: el globo de
//! cristal de `malus-de-ui` ([`malus_de_ui::bubble`]) con las clases de Branches.

pub struct FinderPopover {
    pub popover: gtk4::Popover,
    /// Caja vertical del cuerpo, donde va el contenido del menú.
    pub body: gtk4::Box,
}

/// Crea un popover estilo Finder de `width` px lógicos con la clase extra `extra_class`.
pub fn new(extra_class: &str, width: i32) -> FinderPopover {
    use gtk4::prelude::*;
    let bubble = malus_de_ui::bubble::Bubble::with_arrow_bordered();
    bubble.set_width(width);
    for class in ["malus-popover-menu", "branches-finder-popover", extra_class] {
        bubble.popover.add_css_class(class);
    }
    bubble.body.add_css_class("branches-finder-popover-body");
    FinderPopover { popover: bubble.popover, body: bubble.body }
}

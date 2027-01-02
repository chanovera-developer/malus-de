//! Registro de funciones de refresco por barra de menús.
//!
//! Hay una barra por pantalla y cada una crea sus propios widgets (bandeja, volumen, teclado…).
//! Las funciones de refresco de esos widgets se registran aquí con la barra que se está
//! construyendo (`building_bar`), y al quitar una barra (`unregister_bar`) se sueltan sus
//! funciones, que si no seguirían reteniendo sus widgets.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Tipo de refresco que se reparte a todas las barras.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hook {
    TrayVisibility,
    Battery,
    Volume,
    KeyboardLabel,
    TrayDropSlot,
    Privacy,
}

thread_local! {
    static BUILDING_BAR: Cell<u64> = const { Cell::new(0) };
    static HOOKS: RefCell<Vec<(Hook, u64, Rc<dyn Fn()>)>> = const { RefCell::new(Vec::new()) };
}

/// Construye los widgets de la barra `bar_id`: lo que se registre dentro queda asociado a ella.
pub fn building_bar<R>(bar_id: u64, build: impl FnOnce() -> R) -> R {
    let prev = BUILDING_BAR.with(|c| c.replace(bar_id));
    let out = build();
    BUILDING_BAR.with(|c| c.set(prev));
    out
}

pub fn register(hook: Hook, f: Rc<dyn Fn()>) {
    let bar = BUILDING_BAR.with(|c| c.get());
    HOOKS.with(|h| h.borrow_mut().push((hook, bar, f)));
}

pub fn call(hook: Hook) {
    let fs: Vec<Rc<dyn Fn()>> = HOOKS.with(|h| {
        h.borrow()
            .iter()
            .filter(|(k, _, _)| *k == hook)
            .map(|(_, _, f)| f.clone())
            .collect()
    });
    for f in fs {
        f();
    }
}

pub fn unregister_bar(bar_id: u64) {
    HOOKS.with(|h| h.borrow_mut().retain(|(_, bar, _)| *bar != bar_id));
}

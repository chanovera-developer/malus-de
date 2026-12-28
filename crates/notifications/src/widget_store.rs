//! La lista de widgets, que comparten el centro de notificaciones y el escritorio.

use std::cell::RefCell;

use malus_de_common::widgets::WidgetsConfig;

thread_local! {
    static CONFIG: RefCell<WidgetsConfig> = RefCell::new(WidgetsConfig::load());
}

pub fn read<R>(f: impl FnOnce(&WidgetsConfig) -> R) -> R {
    CONFIG.with(|c| f(&c.borrow()))
}

/// Vuelve a leerla del disco.
pub fn reload() {
    let config = WidgetsConfig::load();
    CONFIG.with(|c| *c.borrow_mut() = config);
}

/// La cambia y la guarda. En pantalla no se nota hasta que cada uno se pone al día (véase [`edit`]).
pub fn change<R>(f: impl FnOnce(&mut WidgetsConfig) -> R) -> R {
    CONFIG.with(|c| {
        let mut config = c.borrow_mut();
        let out = f(&mut config);
        if let Err(err) = config.save() {
            tracing::error!("No se pudieron guardar los widgets: {err}");
        }
        out
    })
}

/// La cambia, la guarda y la pone al día en el centro y en el escritorio.
pub fn edit(f: impl FnOnce(&mut WidgetsConfig)) {
    change(f);
    if let Some(center) = crate::notification_center() {
        center.sync_widgets(None);
    }
    crate::desktop::sync();
}

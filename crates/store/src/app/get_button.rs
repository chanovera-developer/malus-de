//! El botón de una app: «Obtener», «Actualizar», «Abrir», o el anillo de avance mientras se hace.

use super::{AppState, Ui, UiRc};
use gtk4::prelude::*;
use gtk4::Align;
use malus_de_common::i18n::t;
use malus_de_ui::install_button::InstallButton;
use malus_de_ui::progress_ring::Progress;
use malus_de_ui::surface::Pill;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use store_core::catalog::App;
use store_core::process::Step;

pub struct GetButton {
    ui: Weak<Ui>,
    app: Arc<App>,
    button: InstallButton,
}

/// Lo que se coloca. Se pone al día solo.
pub fn new(ui: &UiRc, app: &Arc<App>, look: Pill) -> gtk4::Box {
    let root = gtk4::Box::builder().halign(Align::End).valign(Align::Center).build();
    let button = InstallButton::new(t("store.get"), look, t("store.stop"));
    root.append(button.widget());
    {
        let (ui, app) = (Rc::downgrade(ui), app.clone());
        button.connect_stop(move || {
            if let Some(ui) = ui.upgrade() {
                ui.queue.cancel(app.id());
            }
        });
    }
    {
        let (ui, app) = (Rc::downgrade(ui), app.clone());
        button.button().connect_clicked(move |_| {
            if let Some(ui) = ui.upgrade() {
                ui.primary_action(&app);
            }
        });
    }
    let this = Rc::new(GetButton { ui: Rc::downgrade(ui), app: app.clone(), button });
    this.refresh();
    ui.buttons.borrow_mut().push((app.id().to_string(), Rc::downgrade(&this)));
    // La caja lo mantiene vivo.
    root.connect_destroy(move |_| {
        let _ = &this;
    });
    root
}

/// Lo que enseña el anillo en cada paso.
pub fn progress(step: Step) -> Progress {
    match step {
        Step::Asking | Step::Starting => Progress::Waiting,
        Step::Downloading(f) => Progress::Running(f),
        Step::Installing(f) => Progress::Finishing(f),
    }
}

impl GetButton {
    pub fn refresh(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let state = ui.app_state(&self.app);
        let text = match state {
            AppState::Busy(step) => return self.button.set_progress(progress(step)),
            AppState::Get => t("store.get"),
            AppState::Update => t("store.update"),
            AppState::Open => t("store.open"),
            AppState::Installed => t("store.installed_button"),
        };
        self.button.set_ready(text, state != AppState::Installed, matches!(state, AppState::Open | AppState::Installed));
    }
}

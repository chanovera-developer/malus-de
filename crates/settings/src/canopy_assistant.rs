//! La tarjeta «Asistente» de Ajustes > Canopy: a qué servicio se pregunta y qué le falta para funcionar. Las
//! claves y las sesiones las lleva `malus-de-assistant`: aquí solo se pregunta si están.

use crate::canopy_pane::{change, row_with_note, separator, Shared};
use crate::mac_dialogs::{show_mac_alert, show_mac_confirm};
use crate::notifications_pane::row;
use crate::sharing_sheets::{note, rows, Sheet, INSET};
use crate::users_sheets::field_row;
use gtk4::prelude::*;
use gtk4::{gio, glib, Align, ApplicationWindow, Box as GtkBox, Button, Label, Orientation};
use malus_de_common::assistant::{self, Failure, Model, Problem, Running, Service, Setup};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::{button, surface, switch::MacSwitch};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Pregunta algo al programa sin parar la ventana.
async fn request<T: serde::de::DeserializeOwned + Send + 'static>(order: &'static str, service: Service, input: String) -> Result<T, Failure> {
    gio::spawn_blocking(move || assistant::request(&[order, service.id()], &input))
        .await
        .unwrap_or_else(|_| Err(Failure::other("")))
}

fn open(page: &str) {
    if let Err(err) = gio::AppInfo::launch_default_for_uri(page, gio::AppLaunchContext::NONE) {
        tracing::warn!("no se pudo abrir {page}: {err}");
    }
}

/// Lo que se sabe del servicio elegido.
enum State {
    Checking,
    SigningIn,
    Known(Result<String, Failure>),
}

/// Lo que se puede hacer desde la fila de la cuenta.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    SignIn,
    CancelSignIn,
    SignOut,
    Usage,
    AddKey,
    RemoveKey,
    Install,
}

impl Action {
    fn text(self, service: Service) -> &'static str {
        match self {
            // La que pide OpenAI para su botón.
            Self::SignIn if service == Service::Chatgpt => t("assistant.sign_in_chatgpt"),
            Self::SignIn => t("assistant.sign_in"),
            Self::CancelSignIn => t("assistant.cancel"),
            Self::SignOut => t("assistant.sign_out"),
            Self::Usage => t("assistant.usage"),
            Self::AddKey => t("assistant.add_key"),
            Self::RemoveKey => t("assistant.remove_key"),
            Self::Install => t("assistant.install"),
        }
    }
}

/// Cómo está el servicio, en pocas palabras, y qué se puede hacer.
fn describe(service: Service, state: &State) -> (String, Vec<Action>) {
    let say = |key: &str| t(&format!("assistant.{key}")).to_string();
    match state {
        State::Checking => (say("checking"), Vec::new()),
        State::SigningIn => (say("signing_in"), vec![Action::CancelSignIn]),
        State::Known(Ok(plan)) => match service.setup() {
            Setup::Key => (say("state_key"), vec![Action::RemoveKey]),
            Setup::Running => (say("state_running"), Vec::new()),
            _ if service == Service::Chatgpt => (say("state_ready"), vec![Action::Usage, Action::SignOut]),
            _ if plan.is_empty() => (say("state_ready"), Vec::new()),
            _ => (tf("assistant.state_plan", &[("plan", plan)]), Vec::new()),
        },
        State::Known(Err(failure)) => match failure.problem {
            Problem::NotInstalled => (say("state_not_installed"), vec![Action::Install]),
            Problem::SignedOut => (say("state_signed_out"), vec![Action::SignIn]),
            Problem::NoKey => (say("state_no_key"), vec![Action::AddKey]),
            Problem::NotRunning => (say("state_not_running"), vec![Action::Install]),
            _ => (failure.message(service), Vec::new()),
        },
    }
}

pub(crate) struct Card {
    pub root: GtkBox,
    window: glib::WeakRef<ApplicationWindow>,
    cfg: Shared,
    switch: MacSwitch,
    /// Todo menos el interruptor: solo se ve si está activado.
    details: GtkBox,
    set_service: RefCell<Option<Rc<dyn Fn(usize)>>>,
    about: Label,
    account: GtkBox,
    model: GtkBox,
    signing_in: RefCell<Option<Running>>,
    /// Lo que llegue de una consulta anterior a la última ya no vale.
    turn: Cell<u32>,
}

impl Card {
    pub(crate) fn new(window: &ApplicationWindow, cfg: &Shared) -> Rc<Self> {
        let column = || GtkBox::builder().orientation(Orientation::Vertical).build();
        let now = cfg.borrow().clone();
        let me = Rc::new(Self {
            root: column(),
            window: window.downgrade(),
            cfg: cfg.clone(),
            switch: MacSwitch::new(now.ask_assistant),
            details: column(),
            set_service: RefCell::default(),
            about: Label::builder().css_classes(["card-section-sub"]).wrap(true).xalign(0.0).hexpand(true).build(),
            account: column(),
            model: column(),
            signing_in: RefCell::default(),
            turn: Cell::new(0),
        });
        let header = row_with_note(t("assistant.title"), Some(t("assistant.desc")));
        me.switch.set_valign(Align::Start);
        header.append(me.switch.widget());
        me.root.append(&header);
        me.root.append(&me.details);

        let service = row(t("assistant.service"));
        let names: Vec<&str> = Service::ALL.iter().map(|service| service.label()).collect();
        let weak = Rc::downgrade(&me);
        let (select, set) = crate::select_row::compact(&names, position(now.assistant), move |at| {
            let Some(me) = weak.upgrade() else { return };
            if me.service() != Service::ALL[at] {
                change(&me.cfg, |config| config.assistant = Service::ALL[at]);
                me.signing_in.replace(None);
                me.check();
            }
        });
        me.set_service.replace(Some(set));
        service.append(&select);
        let about = GtkBox::builder().css_classes(["wifi-pref-row"]).build();
        about.append(&me.about);
        for part in [separator(), service, about, me.account.clone(), me.model.clone()] {
            me.details.append(&part);
        }
        let weak = Rc::downgrade(&me);
        me.switch.connect_state_set(move |_, on| {
            if let Some(me) = weak.upgrade().filter(|me| me.cfg.borrow().ask_assistant != on) {
                change(&me.cfg, |config| config.ask_assistant = on);
                me.check();
            }
            glib::Propagation::Proceed
        });
        me.check();
        me
    }

    fn service(&self) -> Service {
        self.cfg.borrow().assistant
    }

    /// Enseña lo que haya en la configuración, que se acaba de leer otra vez.
    pub(crate) fn reload(self: &Rc<Self>) {
        self.switch.set_active(self.cfg.borrow().ask_assistant);
        if let Some(set) = self.set_service.borrow().as_ref() {
            set(position(self.service()));
        }
        // Mientras se espera al navegador, volver a la ventana no lo interrumpe.
        if self.signing_in.borrow().is_none() {
            self.check();
        }
    }

    /// Mira cómo está el servicio elegido. Con el asistente apagado no se mira nada.
    fn check(self: &Rc<Self>) {
        let (on, service) = (self.cfg.borrow().ask_assistant, self.service());
        self.details.set_visible(on);
        self.about.set_label(service.about());
        self.turn.set(self.turn.get() + 1);
        self.show_models(&[]);
        if !on || service.setup() == Setup::Nothing {
            clear(&self.account);
            return;
        }
        self.show(&State::Checking);
        let (weak, turn) = (Rc::downgrade(self), self.turn.get());
        glib::spawn_future_local(async move {
            let known = request::<String>("status", service, String::new()).await;
            let ready = known.is_ok();
            let current = || weak.upgrade().filter(|me| me.turn.get() == turn);
            match current() {
                Some(me) => me.show(&State::Known(known)),
                None => return,
            }
            if ready {
                let models = request::<Vec<Model>>("models", service, String::new()).await;
                if let (Some(me), Ok(models)) = (current(), models) {
                    me.show_models(&models);
                }
            }
        });
    }

    fn show(self: &Rc<Self>, state: &State) {
        let service = self.service();
        clear(&self.account);
        self.account.append(&separator());
        let title = match service.setup() {
            Setup::Key => "assistant.status_key",
            Setup::Running => "assistant.status_program",
            _ => "assistant.status",
        };
        let (text, actions) = describe(service, state);
        let line = row_with_note(t(title), Some(&text));
        for action in actions {
            let (wrap, button) = button::pill(action.text(service), surface::Pill::Soft);
            wrap.set_valign(Align::Center);
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |button| {
                if let Some(me) = weak.upgrade() {
                    me.act(action, button);
                }
            });
            line.append(&wrap);
        }
        self.account.append(&line);
    }

    /// Los modelos entre los que elegir. Sin ninguno, la fila no sale.
    fn show_models(self: &Rc<Self>, models: &[Model]) {
        clear(&self.model);
        if models.is_empty() {
            return;
        }
        let service = self.service();
        let chosen = self.cfg.borrow().model_for(service).to_string();
        let mut names = vec![t("assistant.model_auto").to_string()];
        names.extend(models.iter().map(|model| model.name.clone()));
        let mut ids = vec![String::new()];
        ids.extend(models.iter().map(|model| model.id.clone()));
        // El elegido puede haber desaparecido de la lista; se enseña igual, que es el que se usa.
        if !ids.contains(&chosen) {
            names.push(chosen.clone());
            ids.push(chosen.clone());
        }
        let at = ids.iter().position(|id| *id == chosen).unwrap_or(0);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let cfg = self.cfg.clone();
        let (select, _) = crate::select_row::compact(&names, at, move |at| {
            change(&cfg, |config| {
                if ids[at].is_empty() {
                    config.assistant_models.remove(service.id());
                } else {
                    config.assistant_models.insert(service.id().to_string(), ids[at].clone());
                }
            });
        });
        let line = row(t("assistant.model"));
        line.append(&select);
        self.model.append(&separator());
        self.model.append(&line);
    }

    fn act(self: &Rc<Self>, action: Action, button: &Button) {
        let Some(window) = self.window.upgrade() else { return };
        let service = self.service();
        match action {
            Action::SignIn => self.sign_in(service),
            Action::CancelSignIn => {
                self.signing_in.replace(None);
                self.check();
            }
            Action::Usage | Action::Install => open(service.page().unwrap_or_default()),
            Action::AddKey => self.ask_key(&window, service),
            Action::SignOut => self.forget(
                &window,
                button,
                [t("assistant.sign_out_ask"), t("assistant.sign_out_desc"), t("assistant.sign_out_confirm")],
                "sign-out",
            ),
            Action::RemoveKey => {
                let named = |key: &str| tf(key, &[("service", service.name())]);
                let (ask, desc) = (named("assistant.remove_key_ask"), named("assistant.remove_key_desc"));
                self.forget(&window, button, [&ask, &desc, t("assistant.remove_key_confirm")], "key");
            }
        }
    }

    /// Quita el acceso guardado, después de preguntar.
    fn forget(self: &Rc<Self>, window: &ApplicationWindow, button: &Button, [ask, desc, confirm]: [&str; 3], order: &'static str) {
        let (me, service, button, parent) = (self.clone(), self.service(), button.clone(), window.clone());
        show_mac_confirm(window, ask, desc, confirm, surface::Pill::Destructive, move || {
            button.set_sensitive(false);
            let (me, parent) = (me.clone(), parent.clone());
            glib::spawn_future_local(async move {
                if let Err(failure) = request::<()>(order, service, String::new()).await {
                    show_mac_alert(&parent, t("assistant.failed"), &failure.message(service));
                }
                me.check();
            });
        });
    }

    /// Sigue en el navegador. Hasta que vuelva, se puede cancelar.
    fn sign_in(self: &Rc<Self>, service: Service) {
        let (running, stdin, stdout) = match assistant::spawn(&["sign-in", service.id()]) {
            Ok(started) => started,
            Err(err) => return self.show(&State::Known(Err(Failure::other(err.to_string())))),
        };
        self.signing_in.replace(Some(running));
        self.turn.set(self.turn.get() + 1);
        self.show(&State::SigningIn);
        let (weak, turn) = (Rc::downgrade(self), self.turn.get());
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(move || assistant::answer::<()>("", stdin, stdout)).await;
            // Si se ha cancelado o cambiado de servicio, ya no es cosa suya.
            let Some(me) = weak.upgrade().filter(|me| me.turn.get() == turn) else { return };
            me.signing_in.replace(None);
            me.check();
            let Some(window) = me.window.upgrade() else { return };
            match done.unwrap_or_else(|_| Err(Failure::other(""))) {
                Ok(()) if service == Service::Chatgpt => show_mac_alert(&window, t("assistant.plan_title"), t("assistant.plan_desc")),
                Ok(()) => {}
                Err(failure) => show_mac_alert(&window, t("assistant.failed"), &failure.message(service)),
            }
        });
    }

    fn ask_key(self: &Rc<Self>, window: &ApplicationWindow, service: Service) {
        let title = tf("assistant.key_title", &[("service", service.name())]);
        let sheet = Sheet::new(window, &title, 450);
        let (line, entry) = field_row(t("assistant.status_key"), t("assistant.key_placeholder"), "", true);
        sheet.body.append(&crate::sharing_sheets::heading(&title));
        sheet.body.append(&rows(&[line]));
        let usual = tf("assistant.key_note", &[("service", service.name())]);
        let about = note(&usual);
        about.set_margin_start(INSET);
        about.set_margin_end(INSET);
        sheet.body.append(&about);
        sheet.left_button(t("assistant.key_get")).connect_clicked(move |_| open(service.page().unwrap_or_default()));
        sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
        let save = sheet.button(t("assistant.key_save"), surface::Pill::Accent);
        save.set_sensitive(false);
        let (button, text) = (save.clone(), about.clone());
        entry.connect_changed(move |entry| {
            button.set_sensitive(!entry.text().trim().is_empty());
            text.set_label(&usual);
        });
        let button = save.clone();
        entry.connect_activate(move |_| {
            if button.is_sensitive() {
                button.emit_clicked();
            }
        });
        let (me, dialog, field) = (Rc::downgrade(self), sheet.dialog.downgrade(), entry.clone());
        save.connect_clicked(move |save| {
            save.set_sensitive(false);
            entry.set_sensitive(false);
            about.set_label(t("assistant.key_checking"));
            let (me, dialog, save, entry, about) = (me.clone(), dialog.clone(), save.clone(), entry.clone(), about.clone());
            glib::spawn_future_local(async move {
                let saved = request::<()>("key", service, entry.text().to_string()).await;
                match saved {
                    Ok(()) => {
                        if let Some(dialog) = dialog.upgrade() {
                            crate::close_attached_modal(&dialog);
                        }
                        if let Some(me) = me.upgrade() {
                            me.check();
                        }
                    }
                    Err(failure) => {
                        let wrong = failure.problem == Problem::BadKey;
                        let text = if wrong { tf("assistant.key_wrong", &[("service", service.name())]) } else { failure.message(service) };
                        entry.set_sensitive(true);
                        save.set_sensitive(true);
                        about.set_label(&text);
                        entry.grab_focus();
                    }
                }
            });
        });
        sheet.present();
        field.grab_focus();
    }
}

fn position(service: Service) -> usize {
    Service::ALL.iter().position(|known| *known == service).unwrap_or(0)
}

fn clear(column: &GtkBox) {
    while let Some(child) = column.first_child() {
        column.remove(&child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_state_offers_what_is_missing() {
        let actions = |service, state| describe(service, &state).1;
        let missing = |problem: Problem| State::Known(Err(problem.into()));
        assert_eq!(actions(Service::Claude, missing(Problem::NotInstalled)), [Action::Install]);
        assert_eq!(actions(Service::Claude, missing(Problem::SignedOut)), [Action::SignIn]);
        assert_eq!(actions(Service::Gemini, missing(Problem::NoKey)), [Action::AddKey]);
        assert_eq!(actions(Service::Gemini, State::Known(Ok(String::new()))), [Action::RemoveKey]);
        assert_eq!(actions(Service::Chatgpt, State::Known(Ok(String::new()))), [Action::Usage, Action::SignOut]);
        assert_eq!(actions(Service::Chatgpt, State::SigningIn), [Action::CancelSignIn]);
        // De la cuenta de Claude Code no se dispone: es de ese programa.
        assert_eq!(actions(Service::Claude, State::Known(Ok("Pro".into()))), []);
        assert!(describe(Service::Claude, &State::Known(Ok("Pro".into()))).0.contains("Pro"));
    }
}

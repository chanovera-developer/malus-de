//! Ajustes > General > Compartir, calcado de macOS Tahoe: una fila por servicio con su interruptor
//! y un botón ⓘ que abre su hoja ([`crate::sharing_details`]).
//!
//! ```text
//!  Contenido
//!  ┌───────────────────────────────────────────────┐
//!  │ [▣] Compartir archivos                ( ●)  ⓘ │
//!  │ [▣] Compartir pantalla  por implementar (● ) ⓘ │  interruptor desactivado: no haría nada
//!  └───────────────────────────────────────────────┘
//! ```
//!
//! El interruptor cambia al momento, pero manda el sistema: al terminar se vuelve a leer el estado,
//! así que si se cancela la autorización o algo falla regresa a su sitio. La lógica está en
//! [`crate::sharing`].

use crate::mac_dialogs::{show_mac_alert, show_mac_confirm};
use crate::sharing::{self, Failure, Hotspot, Outcome, Share, Status};
use crate::sharing_sheets::{self as sheets, note, Icon};
use gtk4::prelude::*;
use gtk4::{glib, Align, ApplicationWindow, Box as GtkBox, Label, Orientation};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{button, list, surface};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Files,
    Media,
    Screen,
    Cache,
    Bluetooth,
    Printers,
    Internet,
    Management,
    Login,
    Scripts,
}

impl Kind {
    const SECTIONS: [(&'static str, &'static [Kind]); 3] = [
        ("settings_general.sharing_section_content", &[Kind::Files, Kind::Media, Kind::Screen, Kind::Cache]),
        ("settings_general.sharing_section_accessories", &[Kind::Bluetooth, Kind::Printers, Kind::Internet]),
        ("settings_general.sharing_section_advanced", &[Kind::Management, Kind::Login, Kind::Scripts]),
    ];

    pub(crate) fn title(self) -> &'static str {
        t(match self {
            Kind::Files => "settings_general.sharing_files",
            Kind::Media => "settings_general.sharing_media",
            Kind::Screen => "settings_general.sharing_screen",
            Kind::Cache => "settings_general.sharing_cache",
            Kind::Bluetooth => "settings_general.sharing_bluetooth",
            Kind::Printers => "settings_general.sharing_printer",
            Kind::Internet => "settings_general.sharing_internet",
            Kind::Management => "settings_general.sharing_remote_mgmt",
            Kind::Login => "settings_general.sharing_remote_login",
            Kind::Scripts => "settings_general.sharing_remote_scripts",
        })
    }

    pub(crate) fn icon(self) -> Icon {
        const CYAN: [(f64, f64, f64); 2] = [(0.384, 0.784, 0.933), (0.318, 0.694, 0.863)];
        const ORANGE: [(f64, f64, f64); 2] = [(0.957, 0.639, 0.310), (0.906, 0.545, 0.224)];
        const INDIGO: [(f64, f64, f64); 2] = [(0.431, 0.388, 0.953), (0.345, 0.306, 0.875)];
        const BLUE: [(f64, f64, f64); 2] = [(0.259, 0.565, 0.976), (0.235, 0.518, 0.949)];
        const GRAY: [(f64, f64, f64); 2] = [(0.627, 0.627, 0.647), (0.545, 0.545, 0.565)];
        match self {
            Kind::Files => ("sharing-files-symbolic", CYAN),
            Kind::Media => ("sharing-media-symbolic", ORANGE),
            Kind::Screen => ("sharing-screen-symbolic", INDIGO),
            Kind::Cache => ("sharing-cache-symbolic", GRAY),
            Kind::Bluetooth => ("bluetooth-active-symbolic", BLUE),
            Kind::Printers => ("sharing-printers-symbolic", GRAY),
            Kind::Internet => ("web-browser-symbolic", BLUE),
            Kind::Management => ("sharing-remote-management-symbolic", GRAY),
            Kind::Login => ("sharing-remote-login-symbolic", GRAY),
            Kind::Scripts => ("sharing-remote-scripts-symbolic", GRAY),
        }
    }

    /// Hay algo detrás. Los demás llevan la etiqueta «por implementar».
    fn works(self) -> bool {
        matches!(self, Kind::Files | Kind::Printers | Kind::Internet | Kind::Login)
    }

    pub(crate) fn is_active(self, status: &Status) -> bool {
        match self {
            Kind::Files => status.files.active,
            Kind::Internet => status.internet,
            Kind::Printers => status.printers.active,
            Kind::Login => status.login.active,
            _ => false,
        }
    }

    /// «Sesión remota: desactivada».
    pub(crate) fn state(self, active: bool) -> String {
        let state = match (self, active) {
            (Kind::Management | Kind::Login, true) => "settings_general.sharing_state_on_f",
            (Kind::Management | Kind::Login, false) => "settings_general.sharing_state_off_f",
            (Kind::Scripts, _) => "settings_general.sharing_state_off_pl",
            (_, true) => "settings_general.sharing_state_on",
            (_, false) => "settings_general.sharing_state_off",
        };
        format!("{}: {}", self.title(), t(state))
    }

    /// El paquete que se instalará al activarlo, si falta.
    fn missing_package(self, status: &Status) -> Option<&'static str> {
        let (service, package) = match self {
            Kind::Files => (&status.files, "Samba"),
            Kind::Printers => (&status.printers, "CUPS"),
            Kind::Login => (&status.login, "OpenSSH"),
            _ => return None,
        };
        (!service.installed).then_some(package)
    }
}

struct ServiceRow {
    switch: MacSwitch,
    /// Hay un cambio en curso: la fila no se toca hasta que acabe.
    busy: Cell<bool>,
}

/// La hoja abierta de un servicio que funciona: sigue su estado como la fila.
pub(crate) struct OpenSheet {
    pub kind: Kind,
    pub state: Label,
    pub switch: MacSwitch,
    pub update: Box<dyn Fn(&Status)>,
}

pub(crate) struct Pane {
    pub window: ApplicationWindow,
    rows: Vec<(Kind, ServiceRow)>,
    hostname: Label,
    pub status: RefCell<Status>,
    /// Las carpetas tal como se han dejado en la hoja, si aún no son las que se comparten.
    pub draft: RefCell<Option<Vec<Share>>>,
    /// Nombre y contraseña de la red Wi-Fi que se creará.
    pub wifi: RefCell<Option<(String, String)>>,
    pub open: RefCell<Option<OpenSheet>>,
    on_hostname: Box<dyn Fn(&str)>,
}

/// Rellena `column` y devuelve la función que vuelve a leer el estado al entrar en el panel.
/// `on_hostname` avisa del nombre nuevo del equipo.
pub(crate) fn build(
    window: &ApplicationWindow,
    column: &GtkBox,
    on_hostname: impl Fn(&str) + 'static,
) -> Rc<dyn Fn()> {
    let kinds = || Kind::SECTIONS.iter().flat_map(|(_, kinds)| kinds.iter().copied());
    let pane = Rc::new(Pane {
        window: window.clone(),
        rows: kinds().map(|kind| (kind, ServiceRow { switch: sheets::inert_switch(false), busy: Cell::new(false) })).collect(),
        hostname: Label::builder().css_classes(["mui-row-value"]).ellipsize(gtk4::pango::EllipsizeMode::Middle).build(),
        status: RefCell::default(),
        draft: RefCell::default(),
        wifi: RefCell::default(),
        open: RefCell::default(),
        on_hostname: Box::new(on_hostname),
    });

    // Las tarjetas van a 10 px, y las secciones más separadas.
    let page = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).build();
    for (i, (title, kinds)) in Kind::SECTIONS.iter().enumerate() {
        let title = sheets::heading(t(title));
        title.set_margin_top(if i == 0 { 0 } else { 20 });
        page.append(&title);
        page.append(&sheets::rows(&kinds.iter().map(|kind| pane.service_row(*kind)).collect::<Vec<_>>()));
    }
    page.append(&pane.hostname_card());
    let help = sheets::help(t("settings_general.sharing_help_pane"));
    help.set_halign(Align::End);
    help.set_margin_top(10);
    page.append(&help);
    column.append(&page);

    pane.refresh();
    // El cargador del panel guarda esta función, y con ella el panel entero.
    Rc::new(move || pane.refresh())
}

/// Ejecuta `work` en un hilo y entrega el resultado en el de GTK.
pub(crate) fn in_background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(work());
    });
    glib::spawn_future_local(async move {
        if let Ok(result) = rx.recv().await {
            done(result);
        }
    });
}

pub(crate) fn user() -> String {
    glib::user_name().to_string_lossy().into_owned()
}

impl Pane {
    fn row(&self, kind: Kind) -> &ServiceRow {
        &self.rows.iter().find(|(k, _)| *k == kind).expect("una fila por servicio").1
    }

    fn service_row(self: &Rc<Self>, kind: Kind) -> GtkBox {
        let row = GtkBox::builder().spacing(8).css_classes(["sharing-row"]).build();
        let icon = sheets::service_badge(kind.icon());
        icon.set_valign(Align::Center);
        icon.set_margin_end(5);
        row.append(&icon);
        let title = sheets::title(kind.title());
        title.set_hexpand(true);
        row.append(&title);
        if !kind.works() {
            row.append(&sheets::pending());
        }
        let switch = &self.row(kind).switch;
        switch.set_tooltip_text(Some(kind.title()));
        self.connect_switch(kind, switch);
        row.append(switch.widget());

        let info = button::info(t("settings_general.sharing_info"));
        info.set_margin_start(4);
        let weak = Rc::downgrade(self);
        info.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.open_details(kind);
            }
        });
        row.append(&info);
        row
    }

    /// El interruptor de la fila o el de la hoja: hacen lo mismo.
    pub(crate) fn connect_switch(self: &Rc<Self>, kind: Kind, switch: &MacSwitch) {
        let weak = Rc::downgrade(self);
        switch.connect_state_set(move |_, on| {
            if let Some(pane) = weak.upgrade() {
                pane.toggle(kind, on);
            }
            glib::Propagation::Proceed
        });
    }

    fn hostname_card(self: &Rc<Self>) -> gtk4::Overlay {
        let name = list::row(t("settings_general.sharing_hostname_title"), None, &self.hostname);
        let text = list::empty_row();
        let description = note(t("settings_general.sharing_hostname_desc"));
        description.set_hexpand(true);
        text.append(&description);
        let (wrap, edit) = button::pill(t("settings_general.sharing_edit_btn"), surface::Pill::Soft);
        edit.add_css_class("sharing-button");
        text.append(&wrap);
        let weak = Rc::downgrade(self);
        edit.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.show_hostname();
            }
        });
        sheets::rows(&[name, text])
    }

    /// Los interruptores de `kind` a la vista: el de su fila y el de su hoja si está abierta.
    fn each_switch(&self, kind: Kind, apply: impl Fn(&MacSwitch)) {
        apply(&self.row(kind).switch);
        if let Some(open) = self.open.borrow().as_ref().filter(|open| open.kind == kind) {
            apply(&open.switch);
        }
    }

    fn show_active(&self, kind: Kind, active: bool) {
        self.each_switch(kind, |switch| switch.set_active(active));
    }

    fn set_busy(&self, kind: Kind, busy: bool) {
        self.row(kind).busy.set(busy);
        self.each_switch(kind, |switch| switch.set_sensitive(!busy));
    }

    /// Pone la hoja abierta como está el sistema.
    pub(crate) fn sync_open_sheet(&self) {
        let open = self.open.borrow();
        let Some(open) = open.as_ref() else { return };
        let status = self.status.borrow();
        let active = open.kind.is_active(&status);
        let busy = self.row(open.kind).busy.get();
        if !busy {
            open.switch.set_active(active);
        }
        open.switch.set_sensitive(!busy);
        open.state.set_label(&open.kind.state(active));
        (open.update)(&status);
    }

    fn refresh(self: &Rc<Self>) {
        let pane = self.clone();
        in_background(sharing::load_status, move |status| {
            pane.hostname.set_label(status.local_name.as_ref().unwrap_or(&status.hostname));
            for (kind, row) in &pane.rows {
                if kind.works() && !row.busy.get() {
                    row.switch.set_active(kind.is_active(&status));
                    row.switch.set_sensitive(true);
                }
            }
            *pane.status.borrow_mut() = status;
            pane.sync_open_sheet();
        });
    }

    /// Las carpetas de la hoja: las que se están preparando, las que se comparten o, si nunca se ha
    /// compartido nada, la Carpeta Pública.
    pub(crate) fn shares(&self) -> Vec<Share> {
        if let Some(draft) = self.draft.borrow().as_ref() {
            return draft.clone();
        }
        let saved = self.status.borrow().shares.clone();
        if saved.is_empty() { sharing::default_share(&user()).into_iter().collect() } else { saved }
    }

    /// `hotspot` con el nombre y la contraseña de la hoja de opciones de Wi-Fi.
    fn with_wifi_options(&self, mut hotspot: Hotspot) -> Hotspot {
        if let Some((ssid, password)) = self.wifi.borrow().clone() {
            (hotspot.ssid, hotspot.password) = (ssid, password);
        }
        hotspot
    }

    fn toggle(self: &Rc<Self>, kind: Kind, on: bool) {
        if !on {
            self.apply(kind, false, move || match kind {
                Kind::Files => sharing::stop_files(),
                Kind::Internet => sharing::stop_hotspot(),
                Kind::Printers => sharing::set_printers(false),
                Kind::Login => sharing::set_login(false),
                _ => Ok(()),
            });
            return;
        }
        match kind {
            Kind::Files => {
                let shares = self.shares();
                if shares.is_empty() {
                    // No hay nada que compartir: que elija una carpeta en la hoja.
                    self.show_active(kind, false);
                    if !self.is_open(kind) {
                        self.open_details(kind);
                    }
                } else {
                    self.start_files(shares);
                }
            }
            Kind::Internet => self.start_hotspot(),
            Kind::Printers => self.confirm_install(kind, || sharing::set_printers(true)),
            Kind::Login => self.confirm_install(kind, || sharing::set_login(true)),
            _ => {}
        }
    }

    fn is_open(&self, kind: Kind) -> bool {
        self.open.borrow().as_ref().is_some_and(|open| open.kind == kind)
    }

    pub(crate) fn start_hotspot(self: &Rc<Self>) {
        let pane = self.clone();
        self.set_busy(Kind::Internet, true);
        in_background(sharing::load_hotspot, move |hotspot| {
            pane.set_busy(Kind::Internet, false);
            let hotspot = pane.with_wifi_options(hotspot);
            let Some(block) = &hotspot.block else {
                pane.apply(Kind::Internet, true, move || sharing::start_hotspot(&hotspot, &user()));
                return;
            };
            pane.show_active(Kind::Internet, Kind::Internet.is_active(&pane.status.borrow()));
            show_mac_alert(&pane.window, &pane.error_title(Kind::Internet), t(block.message()));
        });
    }

    /// Activa `kind`, avisando antes si hay que instalar algo.
    fn confirm_install(self: &Rc<Self>, kind: Kind, start: fn() -> Outcome) {
        let Some(package) = kind.missing_package(&self.status.borrow()) else {
            self.apply(kind, true, start);
            return;
        };
        self.show_active(kind, false);
        let weak = Rc::downgrade(self);
        show_mac_confirm(
            &self.window,
            &tf("settings_general.sharing_install_title", &[("package", package)]),
            &tf("settings_general.sharing_install_body", &[("service", kind.title()), ("package", package)]),
            t("settings_general.sharing_install_btn"),
            surface::Pill::Accent,
            move || {
                if let Some(pane) = weak.upgrade() {
                    pane.apply(kind, true, start);
                }
            },
        );
    }

    /// Hay una contraseña de Samba para este usuario: sus carpetas solo se guardan con ella puesta.
    pub(crate) fn has_files_password(&self) -> bool {
        let status = self.status.borrow();
        status.files.installed && status.shares.iter().any(|s| s.owner == user())
    }

    /// Comparte `shares`. La primera vez hay que poner antes una contraseña de acceso.
    pub(crate) fn start_files(self: &Rc<Self>, shares: Vec<Share>) {
        self.draft.replace(Some(shares.clone()));
        if self.has_files_password() {
            self.apply(Kind::Files, true, move || sharing::start_files(&shares, &user(), None));
        } else {
            self.show_active(Kind::Files, Kind::Files.is_active(&self.status.borrow()));
            self.ask_password(shares);
        }
    }

    pub(crate) fn ask_password(self: &Rc<Self>, shares: Vec<Share>) {
        let install = Kind::Files.missing_package(&self.status.borrow()).is_some();
        let pane = self.clone();
        crate::sharing_details::show_password_prompt(&self.window, install, move |password| {
            let shares = shares.clone();
            pane.apply(Kind::Files, true, move || sharing::start_files(&shares, &user(), Some(&password)));
        });
    }

    fn error_title(&self, kind: Kind) -> String {
        tf("settings_general.sharing_err_title", &[("service", kind.title())])
    }

    /// Hace el cambio en un hilo y después vuelve a leer el estado, haya ido bien o no.
    fn apply(self: &Rc<Self>, kind: Kind, on: bool, work: impl FnOnce() -> Outcome + Send + 'static) {
        self.show_active(kind, on);
        self.set_busy(kind, true);
        let pane = self.clone();
        in_background(work, move |outcome| {
            pane.set_busy(kind, false);
            match outcome {
                Ok(()) if kind == Kind::Files && on => drop(pane.draft.take()),
                Ok(()) | Err(Failure::Cancelled | Failure::NotAnnounced) => {}
                Err(Failure::NeedsPassword) => pane.ask_password(pane.shares()),
                Err(Failure::Message(error)) => show_mac_alert(&pane.window, &pane.error_title(kind), &error),
            }
            pane.refresh();
        });
    }

    pub(crate) fn set_hostname(self: &Rc<Self>, name: String) {
        let (pane, new) = (self.clone(), name.clone());
        in_background(move || sharing::set_hostname(&new), move |outcome| {
            match outcome {
                Ok(()) => (pane.on_hostname)(&name),
                Err(Failure::Message(error)) => {
                    show_mac_alert(&pane.window, t("settings_general.sharing_hostname_err"), &error)
                }
                Err(Failure::NotAnnounced) => {
                    (pane.on_hostname)(&name);
                    let message = tf("settings_general.sharing_hostname_quiet_desc", &[("name", &name)]);
                    show_mac_alert(&pane.window, t("settings_general.sharing_hostname_quiet"), &message)
                }
                Err(Failure::Cancelled | Failure::NeedsPassword) => {}
            }
            pane.refresh();
        });
    }
}

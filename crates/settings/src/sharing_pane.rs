//! Ajustes > General > Compartir (`General07.png`): una fila por servicio, con su estado real, un
//! interruptor y un botón de información que abre sus opciones.
//!
//! ```text
//!  Contenido
//!  ┌───────────────────────────────────────────────┐
//!  │ [▣] Compartir archivos                 ⓘ  ( ●)│  hoja: carpetas, dirección y contraseña
//!  │     Activado                                  │
//!  │ [▣] Compartir pantalla      por implementar   │  sin interruptor: no haría nada
//!  └───────────────────────────────────────────────┘
//! ```
//!
//! El interruptor cambia al momento, pero manda el sistema: al terminar se vuelve a leer el estado,
//! así que si se cancela la autorización o algo falla regresa a su sitio. La lógica está en
//! [`crate::sharing`].

use crate::mac_dialogs::{show_mac_alert, show_mac_confirm, show_name_prompt};
use crate::sharing::{self, Failure, Hotspot, HotspotBlock, Outcome, Share, Status};
use crate::vpn_l2tp::field_row;
use crate::wifi_pane::{WIFI_BADGE_SQUIRCLE_RADIUS, WIFI_CARD_SQUIRCLE_RADIUS};
use gtk4::prelude::*;
use gtk4::{glib, Align, ApplicationWindow, Box as GtkBox, Button, Entry, Label, Orientation, Window};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{badge, button, list, surface};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

type Rgb = (f64, f64, f64);
const BLUE: [Rgb; 2] = [(0.259, 0.565, 0.976), (0.235, 0.518, 0.949)];
const GRAY: [Rgb; 2] = [(0.612, 0.620, 0.647), (0.486, 0.494, 0.522)];
const ORANGE: [Rgb; 2] = [(0.99, 0.58, 0.13), (0.94, 0.46, 0.04)];
const PURPLE: [Rgb; 2] = [(0.56, 0.38, 0.94), (0.44, 0.27, 0.84)];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Files,
    Internet,
    Printers,
    Login,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Files, Kind::Internet, Kind::Printers, Kind::Login];

    fn title(self) -> &'static str {
        match self {
            Kind::Files => t("settings_general.sharing_files"),
            Kind::Internet => t("settings_general.sharing_internet"),
            Kind::Printers => t("settings_general.sharing_printer"),
            Kind::Login => t("settings_general.sharing_remote_login"),
        }
    }

    fn icon(self) -> (&'static str, [Rgb; 2]) {
        match self {
            Kind::Files => ("folder-publicshare-symbolic", BLUE),
            Kind::Internet => ("network-workgroup-symbolic", BLUE),
            Kind::Printers => ("printer-symbolic", GRAY),
            Kind::Login => ("utilities-terminal-symbolic", GRAY),
        }
    }

    fn active(self, status: &Status) -> bool {
        match self {
            Kind::Files => status.files.active,
            Kind::Internet => status.internet,
            Kind::Printers => status.printers.active,
            Kind::Login => status.login.active,
        }
    }

    /// El paquete que se instalará al activarlo, si falta.
    fn missing_package(self, status: &Status) -> Option<&'static str> {
        let (service, package) = match self {
            Kind::Files => (&status.files, "Samba"),
            Kind::Printers => (&status.printers, "CUPS"),
            Kind::Login => (&status.login, "OpenSSH"),
            Kind::Internet => return None,
        };
        (!service.installed).then_some(package)
    }
}

struct ServiceRow {
    root: GtkBox,
    state: Label,
    switch: MacSwitch,
    /// Hay un cambio en curso: la fila no se toca hasta que acabe.
    busy: Cell<bool>,
}

struct Pane {
    window: ApplicationWindow,
    rows: Vec<(Kind, ServiceRow)>,
    hostname: Label,
    status: RefCell<Status>,
    /// Las últimas carpetas que se pidió compartir, por si Samba pide antes una contraseña.
    requested: RefCell<Vec<Share>>,
    on_hostname: Box<dyn Fn(&str)>,
}

/// Rellena `column` y devuelve la función que vuelve a leer el estado al entrar en el panel.
/// `on_hostname` avisa del nombre nuevo del equipo.
pub(crate) fn build(
    window: &ApplicationWindow,
    column: &GtkBox,
    on_hostname: impl Fn(&str) + 'static,
) -> Rc<dyn Fn()> {
    let edit = button::pill(t("settings_general.sharing_edit_btn"), surface::Pill::Soft);
    let pane = Rc::new(Pane {
        window: window.clone(),
        rows: Kind::ALL.iter().map(|k| (*k, service_row(*k))).collect(),
        hostname: Label::builder().css_classes(["card-section-sub"]).build(),
        status: RefCell::default(),
        requested: RefCell::default(),
        on_hostname: Box::new(on_hostname),
    });

    use Kind::*;
    let pending = |icon, color, key| pending_row(icon, color, t(key));
    section(column, "settings_general.sharing_section_content", &[
        pane.row(Files).root.clone(),
        pending("folder-music-symbolic", ORANGE, "settings_general.sharing_media"),
        pending("video-display-symbolic", PURPLE, "settings_general.sharing_screen"),
        pending("folder-download-symbolic", GRAY, "settings_general.sharing_cache"),
    ]);
    section(column, "settings_general.sharing_section_accessories", &[
        pending("bluetooth-active-symbolic", BLUE, "settings_general.sharing_bluetooth"),
        pane.row(Printers).root.clone(),
        pane.row(Internet).root.clone(),
    ]);
    section(column, "settings_general.sharing_section_advanced", &[
        pending("preferences-system-symbolic", GRAY, "settings_general.sharing_remote_mgmt"),
        pane.row(Login).root.clone(),
        pending("applications-engineering-symbolic", GRAY, "settings_general.sharing_remote_scripts"),
    ]);
    column.append(&hostname_card(&pane.hostname, &edit.0));

    for (kind, row) in &pane.rows {
        let (kind, weak) = (*kind, Rc::downgrade(&pane));
        row.switch.connect_state_set(move |_, on| {
            if let Some(pane) = weak.upgrade() {
                pane.toggle(kind, on);
            }
            glib::Propagation::Proceed
        });
        let info = button::icon("preferences-system-details-symbolic", t("settings_general.sharing_info"));
        info.set_valign(Align::Center);
        row.root.insert_child_after(&info, row.switch.prev_sibling().as_ref());
        let weak = Rc::downgrade(&pane);
        info.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.open_details(kind);
            }
        });
    }
    let weak = Rc::downgrade(&pane);
    edit.1.connect_clicked(move |_| {
        if let Some(pane) = weak.upgrade() {
            pane.edit_hostname();
        }
    });

    pane.refresh();
    // El cargador del panel guarda esta función, y con ella el panel entero.
    Rc::new(move || pane.refresh())
}

fn section(column: &GtkBox, title: &str, rows: &[GtkBox]) {
    column.append(&Label::builder().label(t(title)).css_classes(["wifi-section-title"]).xalign(0.0).build());
    let card = GtkBox::builder().orientation(Orientation::Vertical).build();
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
        }
        card.append(row);
    }
    column.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));
}

fn row_base(icon: &str, [top, bottom]: [Rgb; 2], title: &str) -> (GtkBox, GtkBox) {
    let row = GtkBox::builder().spacing(12).css_classes(["wifi-pref-row"]).build();
    row.append(&badge::badge(28, icon, 15, WIFI_BADGE_SQUIRCLE_RADIUS, top, bottom));
    let texts = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .valign(Align::Center)
        .build();
    texts.append(&Label::builder().label(title).css_classes(["wifi-row-title"]).xalign(0.0).build());
    row.append(&texts);
    (row, texts)
}

/// Servicio sin nada detrás todavía: la etiqueta, y ningún interruptor que finja funcionar.
fn pending_row(icon: &str, color: [Rgb; 2], title: &str) -> GtkBox {
    let (row, _) = row_base(icon, color, title);
    row.append(&crate::general_pane::make_pending_badge());
    row
}

fn service_row(kind: Kind) -> ServiceRow {
    let (icon, color) = kind.icon();
    let (root, texts) = row_base(icon, color, kind.title());
    let state = Label::builder()
        .label(t("settings_general.sharing_status_checking"))
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .build();
    texts.append(&state);
    let switch = MacSwitch::builder().valign(Align::Center).tooltip_text(kind.title()).build();
    switch.set_sensitive(false);
    root.append(switch.widget());
    ServiceRow { root, state, switch, busy: Cell::new(false) }
}

fn hostname_card(value: &Label, edit: &impl IsA<gtk4::Widget>) -> gtk4::Overlay {
    let title = GtkBox::builder().spacing(12).css_classes(["wifi-pref-row"]).build();
    title.append(
        &Label::builder()
            .label(t("settings_general.sharing_hostname_title"))
            .css_classes(["wifi-row-title"])
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    title.append(value);
    let text = GtkBox::builder().spacing(12).css_classes(["wifi-pref-row"]).build();
    let description = note(t("settings_general.sharing_hostname_desc"));
    description.set_hexpand(true);
    text.append(&description);
    text.append(edit);
    let card = GtkBox::builder().orientation(Orientation::Vertical).build();
    card.append(&title);
    card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
    card.append(&text);
    surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS)
}

/// Ejecuta `work` en un hilo y entrega el resultado en el de GTK.
fn in_background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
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

fn user() -> String {
    glib::user_name().to_string_lossy().into_owned()
}

impl Pane {
    fn row(&self, kind: Kind) -> &ServiceRow {
        &self.rows.iter().find(|(k, _)| *k == kind).expect("una fila por servicio").1
    }

    fn refresh(self: &Rc<Self>) {
        let pane = self.clone();
        in_background(sharing::load_status, move |status| {
            pane.hostname.set_label(&format!("{}.local", status.hostname));
            for (kind, row) in &pane.rows {
                if row.busy.get() {
                    continue;
                }
                let active = kind.active(&status);
                row.switch.set_active(active);
                row.switch.set_sensitive(true);
                row.state.set_label(t(if active {
                    "settings_general.sharing_status_active"
                } else {
                    "settings_general.sharing_status_inactive"
                }));
            }
            *pane.status.borrow_mut() = status;
        });
    }

    fn toggle(self: &Rc<Self>, kind: Kind, on: bool) {
        if !on {
            self.apply(kind, false, move || match kind {
                Kind::Files => sharing::stop_files(),
                Kind::Internet => sharing::stop_hotspot(),
                Kind::Printers => sharing::set_printers(false),
                Kind::Login => sharing::set_login(false),
            });
            return;
        }
        match kind {
            Kind::Files => {
                let shares = self.status.borrow().shares.clone();
                let shares = if shares.is_empty() { sharing::default_share(&user()).into_iter().collect() } else { shares };
                if shares.is_empty() {
                    // Sin Carpeta Pública no hay nada que compartir de entrada: que elija.
                    self.row(kind).switch.set_active(false);
                    self.open_details(kind);
                } else {
                    self.start_files(shares);
                }
            }
            Kind::Internet => {
                let pane = self.clone();
                self.set_busy(kind, true);
                in_background(sharing::load_hotspot, move |hotspot| {
                    pane.set_busy(Kind::Internet, false);
                    if hotspot.block.is_some() {
                        // La hoja explica qué falta.
                        pane.row(Kind::Internet).switch.set_active(false);
                        pane.show_hotspot(hotspot);
                    } else {
                        pane.apply(Kind::Internet, true, move || sharing::start_hotspot(&hotspot, &user()));
                    }
                });
            }
            Kind::Printers => self.confirm_install(kind, || sharing::set_printers(true)),
            Kind::Login => self.confirm_install(kind, || sharing::set_login(true)),
        }
    }

    /// Activa `kind`, avisando antes si hay que instalar algo.
    fn confirm_install(self: &Rc<Self>, kind: Kind, start: fn() -> Outcome) {
        let Some(package) = kind.missing_package(&self.status.borrow()) else {
            self.apply(kind, true, start);
            return;
        };
        self.row(kind).switch.set_active(false);
        let weak = Rc::downgrade(self);
        show_mac_confirm(
            &self.window,
            &tf("settings_general.sharing_install_title", &[("package", package)]),
            &tf("settings_general.sharing_install_body", &[("service", kind.title()), ("package", package)]),
            t("settings_general.sharing_install_btn"),
            move || {
                if let Some(pane) = weak.upgrade() {
                    pane.apply(kind, true, start);
                }
            },
        );
    }

    /// Comparte `shares`. La primera vez hay que poner antes una contraseña de acceso.
    fn start_files(self: &Rc<Self>, shares: Vec<Share>) {
        self.requested.replace(shares.clone());
        // El archivo de carpetas solo existe si ya se guardó una contraseña para sus dueños.
        let known = self.status.borrow().shares.iter().any(|s| s.owner == user());
        if known && self.status.borrow().files.installed {
            self.apply(Kind::Files, true, move || sharing::start_files(&shares, &user(), None));
        } else {
            self.row(Kind::Files).switch.set_active(Kind::Files.active(&self.status.borrow()));
            self.ask_password(shares);
        }
    }

    fn ask_password(self: &Rc<Self>, shares: Vec<Share>) {
        let install = Kind::Files.missing_package(&self.status.borrow()).is_some();
        let pane = self.clone();
        show_password_prompt(&self.window, install, move |password| {
            let shares = shares.clone();
            pane.apply(Kind::Files, true, move || sharing::start_files(&shares, &user(), Some(&password)));
        });
    }

    fn set_busy(&self, kind: Kind, busy: bool) {
        let row = self.row(kind);
        row.busy.set(busy);
        row.switch.set_sensitive(!busy);
    }

    /// Hace el cambio en un hilo y después vuelve a leer el estado, haya ido bien o no.
    fn apply(self: &Rc<Self>, kind: Kind, on: bool, work: impl FnOnce() -> Outcome + Send + 'static) {
        let row = self.row(kind);
        row.switch.set_active(on);
        row.state.set_label(t(if on {
            "settings_general.sharing_status_starting"
        } else {
            "settings_general.sharing_status_stopping"
        }));
        self.set_busy(kind, true);
        let pane = self.clone();
        in_background(work, move |outcome| {
            pane.set_busy(kind, false);
            match outcome {
                Ok(()) | Err(Failure::Cancelled) => {}
                Err(Failure::NeedsPassword) => {
                    let shares = pane.requested.borrow().clone();
                    pane.ask_password(shares);
                }
                Err(Failure::Message(error)) => show_mac_alert(
                    &pane.window,
                    &tf("settings_general.sharing_err_title", &[("service", kind.title())]),
                    &error,
                ),
            }
            pane.refresh();
        });
    }

    fn edit_hostname(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let current = self.status.borrow().hostname.clone();
        show_name_prompt(
            &self.window,
            t("settings_general.sharing_edit_dialog_label"),
            &current,
            sharing::valid_hostname,
            move |name| {
                let Some(pane) = weak.upgrade() else { return };
                let new = name.clone();
                in_background(move || sharing::set_hostname(&new), move |outcome| {
                    match outcome {
                        Ok(()) => (pane.on_hostname)(&name),
                        Err(Failure::Message(error)) => {
                            show_mac_alert(&pane.window, t("settings_general.sharing_hostname_err"), &error)
                        }
                        Err(_) => {}
                    }
                    pane.refresh();
                });
            },
        );
    }

    // ---- Hojas de opciones ----

    fn open_details(self: &Rc<Self>, kind: Kind) {
        match kind {
            Kind::Files => self.show_files(),
            Kind::Printers => {
                let pane = self.clone();
                in_background(sharing::printers, move |names| pane.show_printers(&names));
            }
            Kind::Login => self.show_login(),
            Kind::Internet => {
                let pane = self.clone();
                in_background(sharing::load_hotspot, move |hotspot| pane.show_hotspot(hotspot));
            }
        }
    }

    fn show_login(&self) {
        let sheet = Sheet::new(&self.window, Kind::Login);
        sheet.text(t("settings_general.sharing_login_desc"));
        let status = self.status.borrow();
        if status.login.active {
            let command = format!("ssh {}@{}", user(), status.address);
            sheet.rows(&[copy_row(t("settings_general.sharing_login_command"), &command)]);
        }
        sheet.text(t("settings_general.sharing_login_note"));
        sheet.close_button();
        sheet.present();
    }

    fn show_printers(&self, names: &[String]) {
        let sheet = Sheet::new(&self.window, Kind::Printers);
        sheet.text(t("settings_general.sharing_printers_desc"));
        if names.is_empty() {
            sheet.text(t("settings_general.sharing_printers_empty"));
        } else {
            let rows: Vec<GtkBox> = names.iter().map(|n| list::value_row(n, "").0).collect();
            sheet.rows(&rows);
        }
        sheet.close_button();
        sheet.present();
    }

    fn show_files(self: &Rc<Self>) {
        let sheet = Sheet::new(&self.window, Kind::Files);
        let (active, address, saved) = {
            let status = self.status.borrow();
            (status.files.active, status.address.clone(), status.shares.clone())
        };
        sheet.text(t("settings_general.sharing_files_desc"));
        if active {
            sheet.rows(&[copy_row(t("settings_general.sharing_files_address"), &format!("smb://{address}"))]);
        }

        let initial = if saved.is_empty() { sharing::default_share(&user()).into_iter().collect() } else { saved.clone() };
        let draft = Rc::new(ShareDraft {
            shares: RefCell::new(initial),
            holder: GtkBox::builder().orientation(Orientation::Vertical).build(),
            changed: RefCell::new(Box::new(|| {})),
        });
        sheet.heading(t("settings_general.sharing_files_folders"));
        sheet.body.append(&draft.holder);

        let buttons = GtkBox::builder().spacing(8).build();
        let (add_wrap, add) = button::pill(t("settings_general.sharing_files_add"), surface::Pill::Soft);
        buttons.append(&add_wrap);
        if active {
            let (wrap, change) = button::pill(t("settings_general.sharing_files_change_password"), surface::Pill::Soft);
            buttons.append(&wrap);
            let (pane, dialog, saved) = (Rc::downgrade(self), sheet.dialog.clone(), saved.clone());
            change.connect_clicked(move |_| {
                crate::close_attached_modal(&dialog);
                if let Some(pane) = pane.upgrade() {
                    pane.ask_password(saved.clone());
                }
            });
        }
        sheet.body.append(&buttons);
        let error = note("");
        error.add_css_class("error");
        error.set_visible(false);
        sheet.body.append(&error);

        let apply = sheet.action_button(active);
        // Activo y sin cambios no hay nada que aplicar.
        let sync: Box<dyn Fn()> = {
            let (draft, saved, apply) = (Rc::downgrade(&draft), saved, apply.clone());
            Box::new(move || {
                let Some(draft) = draft.upgrade() else { return };
                let shares = draft.shares.borrow();
                apply.set_sensitive(!shares.is_empty() && !(active && *shares == saved));
            })
        };
        sync();
        *draft.changed.borrow_mut() = sync;
        draft.rebuild();

        {
            let (draft, window, error) = (draft.clone(), self.window.clone(), error.clone());
            add.connect_clicked(move |_| {
                let request = malus_de_common::file_chooser::ChooserRequest::open_folder(t("settings_general.sharing_files_choose"))
                    .accept_label(t("settings_general.sharing_files_choose_btn"))
                    .folder(Some(glib::home_dir()));
                let (draft, error) = (draft.clone(), error.clone());
                malus_de_ui::file_chooser::choose(Some(window.upcast_ref()), request, move |paths| {
                    let Some(path) = paths.into_iter().next() else { return };
                    let share = sharing::new_share(&path, &glib::home_dir(), &user(), &draft.shares.borrow());
                    error.set_visible(share.is_err());
                    match share {
                        Ok(share) => {
                            draft.shares.borrow_mut().push(share);
                            draft.rebuild();
                        }
                        Err(message) => error.set_label(&message),
                    }
                });
            });
        }
        let (pane, dialog) = (Rc::downgrade(self), sheet.dialog.clone());
        apply.connect_clicked(move |_| {
            crate::close_attached_modal(&dialog);
            if let Some(pane) = pane.upgrade() {
                pane.start_files(draft.shares.borrow().clone());
            }
        });
        sheet.present();
    }

    fn show_hotspot(self: &Rc<Self>, hotspot: Hotspot) {
        let sheet = Sheet::new(&self.window, Kind::Internet);
        sheet.text(t("settings_general.sharing_internet_desc"));
        if let Some(block) = &hotspot.block {
            sheet.text(t(match block {
                HotspotBlock::NoWifi => "settings_general.sharing_internet_no_wifi",
                HotspotBlock::NoAccessPointMode => "settings_general.sharing_internet_no_ap",
                HotspotBlock::NoInternet => "settings_general.sharing_internet_no_uplink",
                HotspotBlock::InternetIsWifi => "settings_general.sharing_internet_is_wifi",
                HotspotBlock::NoDnsmasq => "settings_general.sharing_internet_no_dnsmasq",
            }));
            sheet.close_button();
            sheet.present();
            return;
        }
        let active = self.status.borrow().internet;
        let (ssid_row, ssid) = field_row(t("settings_general.sharing_internet_name"), "", &hotspot.ssid, false);
        let (password_row, password) =
            field_row(t("settings_general.sharing_internet_password"), "", &hotspot.password, false);
        password.set_input_purpose(gtk4::InputPurpose::Password);
        sheet.rows(&[
            list::value_row(t("settings_general.sharing_internet_from"), &hotspot.uplink).0,
            ssid_row,
            password_row,
        ]);
        sheet.text(t("settings_general.sharing_internet_note"));

        let apply = sheet.action_button(active);
        let sync = {
            let (ssid, password, apply, saved) = (ssid.clone(), password.clone(), apply.clone(), hotspot.clone());
            move || {
                let (name, key) = (ssid.text(), password.text());
                let changed = name != saved.ssid || key != saved.password;
                apply.set_sensitive(sharing::valid_hotspot(&name, &key) && (changed || !active));
            }
        };
        sync();
        let sync = Rc::new(sync);
        for entry in [&ssid, &password] {
            let sync = sync.clone();
            entry.connect_changed(move |_| sync());
        }
        let (pane, dialog) = (Rc::downgrade(self), sheet.dialog.clone());
        apply.connect_clicked(move |_| {
            let hotspot =
                Hotspot { ssid: ssid.text().into(), password: password.text().into(), ..hotspot.clone() };
            crate::close_attached_modal(&dialog);
            if let Some(pane) = pane.upgrade() {
                pane.apply(Kind::Internet, true, move || sharing::start_hotspot(&hotspot, &user()));
            }
        });
        sheet.present();
    }
}

/// Las carpetas que se están editando en la hoja, antes de aplicarlas.
struct ShareDraft {
    shares: RefCell<Vec<Share>>,
    holder: GtkBox,
    changed: RefCell<Box<dyn Fn()>>,
}

impl ShareDraft {
    fn rebuild(self: &Rc<Self>) {
        while let Some(child) = self.holder.first_child() {
            self.holder.remove(&child);
        }
        let shares = self.shares.borrow().clone();
        if shares.is_empty() {
            self.holder.append(&note(t("settings_general.sharing_files_empty")));
        } else {
            let rows: Vec<GtkBox> = shares.iter().enumerate().map(|(i, s)| self.share_row(i, s)).collect();
            self.holder.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &rows));
        }
        (self.changed.borrow())();
    }

    fn share_row(self: &Rc<Self>, index: usize, share: &Share) -> GtkBox {
        let row = list::empty_row();
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).valign(Align::Center).build();
        let line = |text: &str, class: &str| {
            Label::builder()
                .label(text)
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                .css_classes([class])
                .build()
        };
        texts.append(&line(&share.name, "mui-row-title"));
        texts.append(&line(&short_path(&share.path), "mui-row-subtitle"));
        row.append(&texts);

        let access = Select::new(
            &[t("settings_general.sharing_files_read_write"), t("settings_general.sharing_files_read_only")],
            u32::from(!share.writable),
        );
        // Con el texto al tamaño de la fila, no al de un botón.
        let access_box = GtkBox::builder().valign(Align::Center).css_classes(["wifi-compact-dropdown"]).build();
        access_box.append(access.widget());
        let weak: Weak<Self> = Rc::downgrade(self);
        access.connect_changed(move |choice| {
            let Some(draft) = weak.upgrade() else { return };
            if let Some(share) = draft.shares.borrow_mut().get_mut(index) {
                share.writable = choice == 0;
            }
            (draft.changed.borrow())();
        });
        row.append(&access_box);

        let remove = button::icon("list-remove-symbolic", t("settings_general.sharing_files_remove"));
        remove.set_valign(Align::Center);
        let weak = Rc::downgrade(self);
        remove.connect_clicked(move |_| {
            let Some(draft) = weak.upgrade() else { return };
            draft.shares.borrow_mut().remove(index);
            // La fila contiene este botón: se rehace cuando acabe el clic.
            glib::idle_add_local_once(move || draft.rebuild());
        });
        row.append(&remove);
        row
    }
}

fn short_path(path: &std::path::Path) -> String {
    match path.strip_prefix(glib::home_dir()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

fn note(text: &str) -> Label {
    Label::builder().label(text).css_classes(["card-section-sub"]).wrap(true).xalign(0.0).build()
}

/// «título … valor», donde el valor se copia con un clic.
fn copy_row(title: &str, value: &str) -> GtkBox {
    let label = Label::builder()
        .label(value)
        .css_classes(["mui-row-title"])
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .xalign(1.0)
        .build();
    let text = value.to_string();
    let copy = list::copy_on_click(&label, t("settings_general.sharing_copied"), move || {
        if let Some(display) = gtk4::gdk::Display::default() {
            display.clipboard().set_text(&text);
        }
    });
    copy.set_tooltip_text(Some(t("settings_general.sharing_copy")));
    list::row(title, None, &copy)
}

/// Hoja de opciones de un servicio: icono y título, contenido y pie.
struct Sheet {
    dialog: Window,
    window: ApplicationWindow,
    body: GtkBox,
    footer: GtkBox,
}

impl Sheet {
    fn new(window: &ApplicationWindow, kind: Kind) -> Self {
        let (icon, [top, bottom]) = kind.icon();
        let sheet = Self::with_title(window, kind.title());
        let header = GtkBox::builder().spacing(12).build();
        header.append(&badge::badge(34, icon, 18, WIFI_BADGE_SQUIRCLE_RADIUS, top, bottom));
        header.append(&sheet_title(kind.title()));
        sheet.body.append(&header);
        sheet
    }

    fn with_title(window: &ApplicationWindow, title: &str) -> Self {
        let dialog = Window::builder()
            .transient_for(window)
            .destroy_with_parent(true)
            .modal(true)
            .resizable(false)
            .decorated(false)
            .title(title)
            .default_width(480)
            .build();
        crate::attach_modal_scrim(&dialog, window);
        let body = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .margin_top(22)
            .margin_bottom(16)
            .margin_start(20)
            .margin_end(20)
            .build();
        let footer = GtkBox::builder().spacing(8).halign(Align::End).margin_top(4).build();
        Self { dialog, window: window.clone(), body, footer }
    }

    fn text(&self, text: &str) {
        self.body.append(&note(text));
    }

    fn heading(&self, text: &str) {
        self.body.append(&Label::builder().label(text).css_classes(["wifi-section-title"]).xalign(0.0).build());
    }

    fn rows(&self, rows: &[GtkBox]) {
        self.body.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, rows));
    }

    fn footer_button(&self, text: &str, look: surface::Pill) -> Button {
        let (wrap, button) = button::pill(text, look);
        wrap.set_width_request(88);
        self.footer.append(&wrap);
        button
    }

    fn closing_button(&self, text: &str, look: surface::Pill) {
        let dialog = self.dialog.clone();
        self.footer_button(text, look).connect_clicked(move |_| crate::close_attached_modal(&dialog));
    }

    fn close_button(&self) {
        self.closing_button(t("settings_wifi.ok_short"), surface::Pill::Accent);
    }

    /// «Cancelar» y «Aplicar», o «Activar» si el servicio está apagado.
    fn action_button(&self, active: bool) -> Button {
        self.closing_button(t("common.cancel"), surface::Pill::Soft);
        let text = if active { "settings_general.sharing_apply" } else { "settings_general.sharing_turn_on" };
        self.footer_button(t(text), surface::Pill::Accent)
    }

    fn present(&self) {
        self.body.append(&self.footer);
        self.dialog.set_child(Some(&self.body));
        crate::present_attached_modal(&self.dialog, &self.window);
    }
}

fn sheet_title(text: &str) -> Label {
    Label::builder()
        .label(text)
        .css_classes(["link-privacy-title"])
        .xalign(0.0)
        .valign(Align::Center)
        .wrap(true)
        .build()
}

/// Pide dos veces la contraseña con la que otros equipos abrirán las carpetas.
fn show_password_prompt(window: &ApplicationWindow, install: bool, on_ok: impl Fn(String) + 'static) {
    let sheet = Sheet::with_title(window, t("settings_general.sharing_password_title"));
    sheet.body.append(&sheet_title(t("settings_general.sharing_password_title")));
    sheet.text(&tf("settings_general.sharing_password_body", &[("user", &user())]));
    if install {
        sheet.text(&tf(
            "settings_general.sharing_install_body",
            &[("service", Kind::Files.title()), ("package", "Samba")],
        ));
    }
    let (first_row, first) = field_row(t("settings_general.sharing_password_new"), "", "", true);
    let (second_row, second) = field_row(t("settings_general.sharing_password_repeat"), "", "", true);
    sheet.rows(&[first_row, second_row]);
    let ok = sheet.action_button(false);

    let ready = {
        let (first, second) = (first.clone(), second.clone());
        move || sharing::valid_password(&first.text()) && first.text() == second.text()
    };
    ok.set_sensitive(false);
    for entry in [&first, &second] {
        let (ok, ready) = (ok.clone(), ready.clone());
        entry.connect_changed(move |_| ok.set_sensitive(ready()));
    }
    let dialog = sheet.dialog.clone();
    let password = first.clone();
    let submit = Rc::new(move || {
        if ready() {
            crate::close_attached_modal(&dialog);
            on_ok(password.text().into());
        }
    });
    let on_enter = submit.clone();
    second.connect_activate(move |_: &Entry| on_enter());
    ok.connect_clicked(move |_| submit());
    sheet.present();
    first.grab_focus();
}

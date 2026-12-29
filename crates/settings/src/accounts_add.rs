//! «Agregar cuenta»: se escribe el correo, o se elige el servicio de una lista, y Malus lleva a la forma de
//! entrar que tiene cada uno. Google, Microsoft y Nextcloud, en el navegador; los demás, con una contraseña que
//! se comprueba antes de guardarla.

use crate::accounts_check::{self as check, NextcloudUser};
use crate::accounts_pane::brand_icon;
use crate::goa::{self, Brand, Problem, Security, Server};
use crate::goa_sign_in;
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{note, rows, Sheet};
use crate::vpn_l2tp::field_row;
use gio::prelude::*;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Entry, Image, Label, Orientation, PolicyType, ScrolledWindow, Spinner, Widget};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::{button, field, surface, tokens};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Las medidas de la hoja de macOS, sin su pie.
const WIDTH: i32 = 549;
const HEIGHT: i32 = 312;

const LISTED: [Brand; 10] =
    [Brand::ICloud, Brand::Microsoft, Brand::Google, Brand::Exchange, Brand::Nextcloud, Brand::Yahoo, Brand::Aol, Brand::Fastmail, Brand::Mail, Brand::Dav];

struct Add {
    sheet: Sheet,
    page: GtkBox,
    /// El botón azul del pie, solo en los formularios.
    go: Button,
    back: Button,
    submit: RefCell<Option<Rc<dyn Fn()>>>,
    /// Cambia al pasar de página: lo que estuviera en marcha ya no cuenta.
    turn: Cell<u32>,
    cancel: RefCell<gio::Cancellable>,
    added: Box<dyn Fn()>,
}

pub(crate) fn show(window: &ApplicationWindow, added: impl Fn() + 'static) {
    let sheet = Sheet::new(window, t("settings_accounts.add_title"), WIDTH);
    sheet.body.set_height_request(HEIGHT);
    let page = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).vexpand(true).build();
    sheet.body.append(&page);
    sheet.help(t("settings_accounts.add_help"));
    let back = sheet.left_button(t("settings_accounts.back"));
    sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
    let go = sheet.button(t("settings_accounts.sign_in_short"), surface::Pill::Accent);
    let me = Rc::new(Add {
        sheet,
        page,
        go,
        back,
        submit: RefCell::new(None),
        turn: Cell::new(0),
        cancel: RefCell::new(gio::Cancellable::new()),
        added: Box::new(added),
    });
    let add = me.clone();
    me.go.connect_clicked(move |go| {
        let submit = add.submit.borrow().clone();
        if let Some(submit) = submit.filter(|_| go.is_sensitive()) {
            submit();
        }
    });
    let add = me.clone();
    me.back.connect_clicked(move |_| add.ask_address());
    // Al cerrar se corta lo que estuviera en marcha y se sueltan las referencias de los botones.
    let add = RefCell::new(Some(me.clone()));
    me.sheet.body.connect_unrealize(move |_| {
        if let Some(add) = add.take() {
            add.turn_page();
        }
    });
    me.sheet.present();
    me.ask_address();
}

fn label(text: &str, class: &str) -> Label {
    Label::builder().label(text).css_classes([class]).wrap(true).build()
}

fn row_of(brand: Brand) -> Button {
    let row = GtkBox::builder().spacing(12).build();
    row.append(&brand_icon(brand, 26));
    row.append(&Label::builder().label(brand.name()).css_classes(["wifi-row-title"]).xalign(0.0).hexpand(true).build());
    row.append(&Image::builder().icon_name("go-next-symbolic").pixel_size(13).css_classes(["wifi-chevron"]).build());
    Button::builder().child(&row).css_classes(["wifi-nav-row"]).has_frame(false).hexpand(true).build()
}

/// Lo que se hace con un formulario: comprueba la cuenta y la guarda.
type Work = Box<dyn FnOnce() -> Result<(), Problem> + Send>;

impl Add {
    /// Vacía la hoja y corta lo que estuviera en marcha.
    fn turn_page(&self) -> u32 {
        self.turn.set(self.turn.get() + 1);
        self.cancel.replace(gio::Cancellable::new()).cancel();
        self.submit.take();
        self.go.parent().inspect(|wrap| wrap.set_visible(false));
        self.back.parent().inspect(|wrap| wrap.set_visible(false));
        while let Some(child) = self.page.first_child() {
            self.page.remove(&child);
        }
        self.turn.get()
    }

    fn done(&self) {
        (self.added)();
        crate::close_attached_modal(&self.sheet.dialog);
    }

    // ---- El correo ----

    fn ask_address(self: &Rc<Self>) {
        self.turn_page();
        self.page.append(&label(t("settings_accounts.add_title"), "accounts-title"));
        let prompt = label(t("settings_accounts.enter_email"), "mui-row-title");
        prompt.add_css_class("accounts-prompt");
        prompt.set_xalign(0.0);
        prompt.set_margin_start(10);
        self.page.append(&prompt);
        let entry = Entry::builder().css_classes(["sharing-entry", "accounts-email"]).hexpand(true).placeholder_text(t("settings_accounts.email_example")).build();
        entry.set_input_purpose(gtk4::InputPurpose::Email);
        self.page.append(&field::wrap(&entry, Some(tokens::radius::BUTTON + 3.0)));

        let line = GtkBox::builder().spacing(12).build();
        let link = format!("<a href=\"#\">{}</a>", glib::markup_escape_text(t("settings_accounts.from_list")));
        let hint = note("");
        hint.set_markup(&format!("<span alpha=\"55%\">{}</span> {link}", glib::markup_escape_text(t("settings_accounts.sign_in_hint"))));
        hint.add_css_class("accounts-link");
        hint.set_hexpand(true);
        hint.set_margin_start(10);
        let me = Rc::downgrade(self);
        hint.connect_activate_link(move |_, _| {
            // Fuera de la señal: la etiqueta desaparece.
            let me = me.clone();
            glib::idle_add_local_once(move || {
                if let Some(me) = me.upgrade() {
                    me.choose();
                }
            });
            glib::Propagation::Stop
        });
        line.append(&hint);
        let (wrap, next) = button::pill(t("settings_accounts.continue_btn"), surface::Pill::Soft);
        wrap.set_valign(Align::Center);
        next.set_sensitive(false);
        line.append(&wrap);
        self.page.append(&line);

        let button = next.clone();
        entry.connect_changed(move |entry| button.set_sensitive(check::domain(&entry.text()).is_some()));
        let button = next.clone();
        entry.connect_activate(move |_| button.emit_clicked());
        let (me, text) = (Rc::downgrade(self), entry.clone());
        next.connect_clicked(move |next| {
            let email = text.text().trim().to_string();
            let (Some(me), Some(domain)) = (me.upgrade(), check::domain(&email)) else { return };
            next.set_sensitive(false);
            text.set_sensitive(false);
            let turn = me.turn.get();
            in_background(move || check::brand(&domain), move |brand| {
                if me.turn.get() == turn {
                    me.open(brand, &email);
                }
            });
        });
        entry.grab_focus();
    }

    // ---- La lista ----

    fn choose(self: &Rc<Self>) {
        self.turn_page();
        self.show_back();
        self.page.append(&label(t("settings_accounts.choose_title"), "accounts-title"));
        let list = GtkBox::builder().orientation(Orientation::Vertical).build();
        for (index, brand) in LISTED.into_iter().enumerate() {
            if index > 0 {
                list.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
            }
            let row = row_of(brand);
            let me = Rc::downgrade(self);
            row.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.open(brand, "");
                }
            });
            list.append(&row);
        }
        let card = crate::sharing_sheets::card(&list);
        self.page.append(&ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).child(&card).build());
    }

    fn show_back(&self) {
        self.back.parent().inspect(|wrap| wrap.set_visible(true));
    }

    /// Sigue con un servicio. `email` va vacío si se eligió de la lista.
    fn open(self: &Rc<Self>, brand: Brand, email: &str) {
        match brand {
            Brand::Google => self.sign_in(brand, "google"),
            Brand::Microsoft => self.sign_in(brand, "ms_graph"),
            Brand::Nextcloud => self.nextcloud(),
            Brand::Exchange => self.exchange(email),
            Brand::Dav => self.dav(),
            Brand::Mail | Brand::Other => self.mail(email),
            brand => self.known(brand, email),
        }
    }

    // ---- Con el navegador ----

    fn waiting(self: &Rc<Self>, brand: Brand) -> (u32, gio::Cancellable) {
        let turn = self.turn_page();
        self.show_back();
        let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).halign(Align::Center).valign(Align::Center).vexpand(true).build();
        let icon = brand_icon(brand, 56);
        icon.set_halign(Align::Center);
        column.append(&icon);
        column.append(&label(t("settings_accounts.browser_title"), "accounts-title"));
        let about = label(&tf("settings_accounts.browser_body", &[("name", brand.name())]), "mui-row-subtitle");
        about.set_justify(gtk4::Justification::Center);
        about.set_max_width_chars(48);
        column.append(&about);
        column.append(&Spinner::builder().spinning(true).width_request(20).height_request(20).margin_top(6).build());
        self.page.append(&column);
        (turn, self.cancel.borrow().clone())
    }

    fn failed(self: &Rc<Self>, brand: Brand, problem: &Problem, again: impl Fn(&Rc<Self>) + 'static) {
        self.turn_page();
        self.show_back();
        let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).halign(Align::Center).valign(Align::Center).vexpand(true).build();
        let icon = brand_icon(brand, 56);
        icon.set_halign(Align::Center);
        column.append(&icon);
        column.append(&label(t("settings_accounts.failed_title"), "accounts-title"));
        let about = label(&problem.text(), "mui-row-subtitle");
        about.set_justify(gtk4::Justification::Center);
        about.set_max_width_chars(48);
        column.append(&about);
        self.page.append(&column);
        let me = Rc::downgrade(self);
        self.offer(t("settings_accounts.retry"), move || {
            if let Some(me) = me.upgrade() {
                again(&me);
            }
        });
    }

    /// Enseña el botón azul del pie.
    fn offer(&self, text: &str, submit: impl Fn() + 'static) {
        button::set_text(&self.go, text);
        self.go.set_sensitive(true);
        self.go.parent().inspect(|wrap| wrap.set_visible(true));
        self.submit.replace(Some(Rc::new(submit)));
    }

    fn sign_in(self: &Rc<Self>, brand: Brand, provider: &'static str) {
        let (turn, cancel) = self.waiting(brand);
        let me = self.clone();
        goa_sign_in::sign_in(provider, None, &cancel, move |result| {
            if me.turn.get() != turn {
                // Entró después de cancelar: la cuenta está, así que se enseña.
                return if result.is_ok() { (me.added)() };
            }
            match result {
                Ok(()) => me.done(),
                Err(Problem::Cancelled) => me.ask_address(),
                Err(problem) => me.failed(brand, &problem, move |me| me.sign_in(brand, provider)),
            }
        });
    }

    fn nextcloud(self: &Rc<Self>) {
        self.turn_page();
        let form = Form::new(self, Brand::Nextcloud, t("settings_accounts.nextcloud_note"));
        let server = form.field(t("settings_accounts.server"), "nube.ejemplo.com", "", false);
        let me = Rc::downgrade(self);
        let text = server.clone();
        form.ready(vec![server], t("settings_accounts.continue_btn"), move |form| {
            let (Some(me), Some(server)) = (me.upgrade(), check::web_address(&text.text())) else { return form.complain(&Problem::Unreachable) };
            form.busy(true);
            let (form, turn) = (form.clone(), me.turn.get());
            in_background(move || check::nextcloud_login(&server), move |login| {
                if me.turn.get() != turn {
                    return;
                }
                match login {
                    Ok(login) => me.wait_for_nextcloud(login),
                    Err(problem) => form.complain(&problem),
                }
            });
        });
    }

    fn wait_for_nextcloud(self: &Rc<Self>, login: check::NextcloudLogin) {
        let (turn, cancel) = self.waiting(Brand::Nextcloud);
        if let Err(err) = gio::AppInfo::launch_default_for_uri(&login.page, gio::AppLaunchContext::NONE) {
            return self.failed(Brand::Nextcloud, &Problem::from(err), Self::nextcloud);
        }
        let work = move || {
            let NextcloudUser { server, user, password } = check::wait_for_nextcloud(&login, &cancel)?;
            let host = server.trim_start_matches("https://").split(['/', ':']).next().unwrap_or_default();
            let shown = if user.contains('@') { user.clone() } else { format!("{user}@{host}") };
            goa::add_nextcloud(&server, &user, &shown, &password)
        };
        let me = self.clone();
        in_background(work, move |result| {
            if me.turn.get() != turn {
                return;
            }
            match result {
                Ok(()) => me.done(),
                Err(Problem::Cancelled) => me.ask_address(),
                Err(problem) => me.failed(Brand::Nextcloud, &problem, Self::nextcloud),
            }
        });
    }

    // ---- Con contraseña ----

    /// Comprueba y guarda lo escrito en `form`.
    fn submit(self: &Rc<Self>, form: &Form, work: Work) {
        form.busy(true);
        let (me, form, turn) = (self.clone(), form.clone(), self.turn.get());
        in_background(work, move |result| {
            if me.turn.get() != turn {
                return if result.is_ok() { (me.added)() };
            }
            match result {
                Ok(()) => me.done(),
                Err(problem) => form.complain(&problem),
            }
        });
    }

    /// iCloud, Yahoo!, AOL y Fastmail: solo piden el correo y una contraseña de app.
    fn known(self: &Rc<Self>, brand: Brand, email: &str) {
        let Some(preset) = check::preset(brand) else { return };
        self.turn_page();
        let form = Form::new(self, brand, &tf("settings_accounts.app_password_body", &[("name", brand.name())]));
        let address = form.field(t("settings_accounts.email"), t("settings_accounts.email_example"), email, false);
        let password = form.field(t("settings_accounts.app_password"), t("settings_wallet.required"), "", true);
        form.link(&tf("settings_accounts.create_app_password", &[("name", brand.name())]), preset.app_passwords);
        let me = Rc::downgrade(self);
        let fields = vec![address.clone(), password.clone()];
        form.ready(fields, t("settings_accounts.sign_in_short"), move |form| {
            let Some(me) = me.upgrade() else { return };
            let (email, password) = (address.text().trim().to_string(), password.text().to_string());
            if check::domain(&email).is_none() {
                return form.complain(&Problem::Other(t("settings_accounts.err_email").to_string()));
            }
            me.submit(form, Box::new(move || add_known(brand, &email, &password)));
        });
    }

    fn mail(self: &Rc<Self>, email: &str) {
        self.turn_page();
        let form = Form::new(self, Brand::Mail, t("settings_accounts.mail_note"));
        let name = form.field(t("settings_accounts.your_name"), t("settings_wallet.required"), &real_name(), false);
        let address = form.field(t("settings_accounts.email"), t("settings_accounts.email_example"), email, false);
        let password = form.field(t("settings_accounts.password"), t("settings_wallet.required"), "", true);
        let imap = form.field(t("settings_accounts.imap_server"), "imap.ejemplo.com", "", false);
        let smtp = form.field(t("settings_accounts.smtp_server"), "smtp.ejemplo.com", "", false);
        // Los servidores que anuncia el dominio, mientras no se escriban otros.
        let guess = {
            let (imap, smtp, me) = (imap.clone(), smtp.clone(), Rc::downgrade(self));
            let filled = Rc::new(RefCell::new((String::new(), String::new())));
            move |email: String| {
                let (Some(me), Some(domain)) = (me.upgrade(), check::domain(&email)) else { return };
                let (imap, smtp, filled, turn) = (imap.clone(), smtp.clone(), filled.clone(), me.turn.get());
                in_background(move || check::guess_servers(&email, &domain), move |(in_, out)| {
                    let untouched = imap.text() == filled.borrow().0.as_str() && smtp.text() == filled.borrow().1.as_str();
                    if me.turn.get() == turn && untouched {
                        filled.replace((in_.address.clone(), out.address.clone()));
                        imap.set_text(&in_.address);
                        smtp.set_text(&out.address);
                    }
                });
            }
        };
        guess(email.to_string());
        let focus = gtk4::EventControllerFocus::new();
        let text = address.clone();
        focus.connect_leave(move |_| guess(text.text().trim().to_string()));
        address.add_controller(focus);

        let me = Rc::downgrade(self);
        let fields = vec![name.clone(), address.clone(), password.clone(), imap.clone(), smtp.clone()];
        form.ready(fields, t("settings_accounts.sign_in_short"), move |form| {
            let Some(me) = me.upgrade() else { return };
            let text = |entry: &Entry| entry.text().trim().to_string();
            let (name, email, password, imap, smtp) = (text(&name), text(&address), password.text().to_string(), text(&imap), text(&smtp));
            if check::domain(&email).is_none() {
                return form.complain(&Problem::Other(t("settings_accounts.err_email").to_string()));
            }
            me.submit(
                form,
                Box::new(move || {
                    let server = |address: String, start_tls: &str| {
                        let security = if address.ends_with(start_tls) { Security::StartTls } else { Security::Tls };
                        Server { address, security, user: email.clone() }
                    };
                    let (imap, smtp) = (server(imap, ":143"), server(smtp, ":587"));
                    let (imap, smtp) = check::working_mail(imap, smtp, &password)?;
                    goa::add_mail(&email, &name, &password, &imap, &smtp)
                }),
            );
        });
    }

    fn exchange(self: &Rc<Self>, email: &str) {
        self.turn_page();
        let form = Form::new(self, Brand::Exchange, t("settings_accounts.exchange_note"));
        let address = form.field(t("settings_accounts.email"), t("settings_accounts.email_example"), email, false);
        let user = form.field(t("settings_accounts.user"), t("settings_accounts.same_as_email"), "", false);
        let password = form.field(t("settings_accounts.password"), t("settings_wallet.required"), "", true);
        let server = form.field(t("settings_accounts.server"), "correo.ejemplo.com", "", false);
        let me = Rc::downgrade(self);
        let fields = vec![address.clone(), password.clone(), server.clone()];
        form.ready(fields, t("settings_accounts.sign_in_short"), move |form| {
            let Some(me) = me.upgrade() else { return };
            let text = |entry: &Entry| entry.text().trim().to_string();
            let (email, user, password, server) = (text(&address), text(&user), password.text().to_string(), text(&server));
            if check::domain(&email).is_none() {
                return form.complain(&Problem::Other(t("settings_accounts.err_email").to_string()));
            }
            let user = if user.is_empty() { email.clone() } else { user };
            me.submit(
                form,
                Box::new(move || {
                    check::exchange(&server, &user, &password)?;
                    goa::add_exchange(&email, &user, &password, &server)
                }),
            );
        });
    }

    fn dav(self: &Rc<Self>) {
        self.turn_page();
        let form = Form::new(self, Brand::Dav, t("settings_accounts.dav_note"));
        let server = form.field(t("settings_accounts.server"), "calendario.ejemplo.com", "", false);
        let user = form.field(t("settings_accounts.user"), t("settings_wallet.required"), "", false);
        let password = form.field(t("settings_accounts.password"), t("settings_wallet.required"), "", true);
        let me = Rc::downgrade(self);
        let fields = vec![server.clone(), user.clone(), password.clone()];
        form.ready(fields, t("settings_accounts.sign_in_short"), move |form| {
            let (Some(me), Some(server)) = (me.upgrade(), check::web_address(&server.text())) else { return form.complain(&Problem::Unreachable) };
            let (user, password) = (user.text().trim().to_string(), password.text().to_string());
            me.submit(
                form,
                Box::new(move || {
                    let (calendars, contacts) = check::find_dav(&server, &user, &password)?;
                    let host = server.trim_start_matches("https://").split(['/', ':']).next().unwrap_or_default();
                    let shown = if user.contains('@') { user.clone() } else { format!("{user}@{host}") };
                    goa::add_dav(&user, &shown, &password, calendars.as_deref(), contacts.as_deref())
                }),
            );
        });
    }
}

fn real_name() -> String {
    let name = glib::real_name().to_string_lossy().into_owned();
    if name == "Unknown" { String::new() } else { name }
}

/// Correo y, si los tiene, calendarios y contactos. Una cuenta de iCloud puede no tener correo.
fn add_known(brand: Brand, email: &str, password: &str) -> Result<(), Problem> {
    let preset = check::preset(brand).ok_or(Problem::NotSupported)?;
    let (imap, smtp) = preset.servers(email);
    let name = real_name();
    let Some((calendars, contacts)) = preset.dav else {
        check::mail(&imap, &smtp, password)?;
        return goa::add_mail(email, &name, password, &imap, &smtp);
    };
    check::dav(calendars, email, password)?;
    // Con la contraseña ya comprobada, que el correo no deje entrar es que no lo hay.
    match check::mail(&imap, &smtp, password) {
        Ok(()) => goa::add_mail(email, &name, password, &imap, &smtp)?,
        Err(Problem::Password) => {}
        Err(problem) => return Err(problem),
    }
    goa::add_dav(email, email, password, Some(calendars), Some(contacts))
}

// ---- Formulario ----

/// Los campos de un servicio, con su icono, una explicación y el aviso de lo que falle.
#[derive(Clone)]
struct Form {
    add: std::rc::Weak<Add>,
    lines: Rc<RefCell<Vec<GtkBox>>>,
    entries: Rc<RefCell<Vec<Entry>>>,
    column: GtkBox,
    message: Label,
    link: Rc<RefCell<Option<Widget>>>,
}

impl Form {
    fn new(add: &Rc<Add>, brand: Brand, about: &str) -> Self {
        add.show_back();
        let head = GtkBox::builder().spacing(12).margin_bottom(4).build();
        head.append(&brand_icon(brand, 40));
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).valign(Align::Center).build();
        texts.append(&Label::builder().label(brand.name()).css_classes(["accounts-name"]).xalign(0.0).build());
        texts.append(&note(about));
        head.append(&texts);
        add.page.append(&head);
        let message = note("");
        message.set_margin_start(10);
        Self { add: Rc::downgrade(add), lines: Rc::default(), entries: Rc::default(), column: add.page.clone(), message, link: Rc::default() }
    }

    fn field(&self, name: &str, example: &str, text: &str, secret: bool) -> Entry {
        let (row, entry) = field_row(name, example, text, secret);
        self.lines.borrow_mut().push(row);
        self.entries.borrow_mut().push(entry.clone());
        entry
    }

    /// Un enlace que se abre en el navegador, bajo los campos.
    fn link(&self, text: &str, address: &'static str) {
        let link = note("");
        link.set_markup(&format!("<a href=\"{address}\">{}</a>", glib::markup_escape_text(text)));
        link.add_css_class("accounts-link");
        link.set_margin_start(10);
        self.link.replace(Some(link.upcast()));
    }

    /// Pone los campos y el botón azul, que solo se puede pulsar con los de `required` escritos.
    fn ready(&self, required: Vec<Entry>, action: &str, submit: impl Fn(&Self) + 'static) {
        let Some(add) = self.add.upgrade() else { return };
        self.column.append(&rows(&self.lines.borrow()));
        if let Some(link) = self.link.take() {
            self.column.append(&link);
        }
        self.message.add_css_class("accounts-attention");
        self.message.set_visible(false);
        self.column.append(&self.message);
        let form = self.clone();
        add.offer(action, move || submit(&form));
        let (go, needed) = (add.go.clone(), required.clone());
        let update = Rc::new(move || go.set_sensitive(needed.iter().all(|entry| !entry.text().trim().is_empty())));
        update();
        for entry in self.entries.borrow().iter() {
            let (update, message, go) = (update.clone(), self.message.clone(), add.go.clone());
            entry.connect_changed(move |_| {
                message.set_visible(false);
                update();
            });
            entry.connect_activate(move |_| go.emit_clicked());
        }
        let entries = self.entries.borrow();
        let first = entries.iter().find(|entry| entry.text().is_empty()).or(entries.first());
        first.inspect(|entry| {
            entry.grab_focus();
        });
    }

    fn busy(&self, busy: bool) {
        let Some(add) = self.add.upgrade() else { return };
        for entry in self.entries.borrow().iter() {
            entry.set_sensitive(!busy);
        }
        add.go.set_sensitive(!busy);
        self.message.remove_css_class("accounts-attention");
        self.message.set_label(t("settings_accounts.checking"));
        self.message.set_visible(busy);
    }

    fn complain(&self, problem: &Problem) {
        self.busy(false);
        self.message.add_css_class("accounts-attention");
        self.message.set_label(&problem.text());
        self.message.set_visible(true);
    }
}

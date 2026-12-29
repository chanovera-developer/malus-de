//! La cuenta del pie de la barra lateral y las ventanas que salen de ella: preferencias, orígenes
//! de apps y añadir uno. Y los avisos y lecturas sueltas de la Tienda.

use super::cards::{label, line, lines};
use super::{explain, Prefs, UiRc};
use gtk4::prelude::*;
use gtk4::{gio, glib, Align, Box as GtkBox, Button, Entry, Label, Orientation, Stack, Window};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::list::{self, Grouped};
use malus_de_ui::select::Select;
use malus_de_ui::shelf::Shelf;
use malus_de_ui::surface::Pill;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::tokens::radius;
use malus_de_ui::{avatar, button, field, modal};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use store_core::catalog::App;
use store_core::jobs::{Action, Job};
use store_core::process::Failure;
use store_core::sources::{self, DetectError, Found, Kind, Source, What};
use store_core::{flatpak, system};
use std::sync::Arc;

const WIDTH: i32 = 520;
const HEIGHT: i32 = 560;
pub const MARGIN: i32 = 22;

/// Nombre de usuario, nombre completo y carpeta personal.
pub fn user() -> (String, String, String) {
    let name = glib::user_name().to_string_lossy().into_owned();
    let real = glib::real_name().to_string_lossy().into_owned();
    let real = if real.is_empty() || real == "Unknown" { name.clone() } else { real };
    (name, real, glib::home_dir().to_string_lossy().into_owned())
}

/// La foto y el nombre, al pie de la barra lateral.
pub fn sidebar_button(ui: &UiRc) -> Button {
    let (name, real, home) = user();
    let row = GtkBox::builder().spacing(9).build();
    row.append(&avatar::new(&name, &real, &home, 32));
    let label = line(&real, "store-account-name");
    label.set_max_width_chars(16);
    row.append(&label);
    let b = Button::builder().child(&row).has_frame(false).css_classes(["store-account"]).tooltip_text(t("store.account")).margin_start(12).margin_end(12).margin_bottom(14).margin_top(6).build();
    button::style(&b, button::Look::Icon, 8, 5);
    if let Some(content) = button::content(&b) {
        content.set_halign(Align::Start);
    }
    let weak = Rc::downgrade(ui);
    b.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            open(&ui, Start::Account);
        }
    });
    b
}

/// Por qué página empieza la ventana.
pub enum Start {
    Account,
    Settings,
    Sources,
    /// Añadir un origen, con esto ya escrito.
    Add(String),
}

pub fn window(ui: &UiRc, width: i32, height: i32) -> Window {
    let w = Window::builder()
        .transient_for(ui.win.window())
        .modal(true)
        .decorated(false)
        .resizable(false)
        .default_width(width)
        .default_height(height)
        .css_classes(["store-dialog"])
        .build();
    w.set_application(Some(&ui.app));
    w
}

pub fn footer(buttons: &[&gtk4::Overlay]) -> GtkBox {
    let row = GtkBox::builder().spacing(8).halign(Align::End).margin_end(MARGIN).margin_top(12).margin_bottom(18).build();
    for b in buttons {
        row.append(*b);
    }
    row
}

/// Contenido con «Listo»: el historial de versiones o el detalle de los permisos.
pub fn sheet(ui: &UiRc, title: &str, body: &impl IsA<gtk4::Widget>) {
    let w = window(ui, 520, -1);
    let root = GtkBox::new(Orientation::Vertical, 0);
    let head = lines(title, "store-dialog-title", 3);
    head.set_margin_top(20);
    head.set_margin_bottom(10);
    head.set_margin_start(MARGIN);
    head.set_margin_end(MARGIN);
    root.append(&head);
    body.set_margin_start(MARGIN);
    body.set_margin_end(MARGIN);
    root.append(
        &gtk4::ScrolledWindow::builder().child(body).hscrollbar_policy(gtk4::PolicyType::Never).propagate_natural_height(true).max_content_height(520).build(),
    );
    let (pill, done) = button::pill(t("store.done"), Pill::Accent);
    root.append(&footer(&[&pill]));
    let weak = w.downgrade();
    done.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            w.close();
        }
    });
    w.set_child(Some(&root));
    modal::keys(&w, Some(&done));
    ui.scrim.present(&w);
    done.grab_focus();
}

/// Texto largo con «Listo»: novedades y reseñas.
pub fn read(ui: &UiRc, title: &str, text: &str) {
    let body = Label::builder().label(text).css_classes(["store-body"]).xalign(0.0).yalign(0.0).wrap(true).selectable(true).build();
    body.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    sheet(ui, title, &body);
}

/// Apartados con título y texto, para leer: la ayuda y la privacidad.
pub fn guide(ui: &UiRc, title: &str, parts: &[&str]) {
    let body = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).build();
    for (i, key) in parts.iter().enumerate() {
        let head = lines(t(&format!("store.{key}_title")), "store-guide-title", 2);
        head.set_margin_top(if i == 0 { 0 } else { 12 });
        body.append(&head);
        let key = match *key {
            "help_updates" if !system::updates_on_reboot() => "help_updates_now",
            "help_sources" if system::manager() != Some(system::Manager::Dnf) => "help_sources_flatpak",
            key => key,
        };
        let text = Label::builder().label(tf(&format!("store.{key}"), &[("distro", system::distribution())])).css_classes(["store-body"]).xalign(0.0).wrap(true).build();
        body.append(&text);
    }
    sheet(ui, title, &body);
}

/// Aviso con un botón para aceptar.
pub fn alert(ui: &UiRc, title: &str, text: &str) {
    if ui.win.window().is_visible() {
        read(ui, title, text);
    } else {
        let n = gio::Notification::new(title);
        n.set_body(Some(text));
        ui.app.send_notification(None, &n);
    }
}

/// Pregunta con una acción que no borra nada.
pub fn ask(ui: &UiRc, title: &str, text: &str, confirm: &str, on_confirm: impl FnOnce() + 'static) {
    let w = window(ui, 440, -1);
    let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).build();
    let head = lines(title, "store-dialog-title", 3);
    head.set_margin_top(20);
    let body = lines(text, "store-body", 10);
    for l in [&head, &body] {
        l.set_margin_start(MARGIN);
        l.set_margin_end(MARGIN);
        l.set_max_width_chars(56);
        root.append(l);
    }
    let (no_pill, no) = button::pill(t("common.cancel"), Pill::Soft);
    let (yes_pill, yes) = button::pill(confirm, Pill::Accent);
    root.append(&footer(&[&no_pill, &yes_pill]));
    let weak = w.downgrade();
    no.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            w.close();
        }
    });
    let (weak, f) = (w.downgrade(), Cell::new(Some(on_confirm)));
    yes.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            w.close();
        }
        if let Some(f) = f.take() {
            f();
        }
    });
    w.set_child(Some(&root));
    modal::keys(&w, Some(&yes));
    ui.scrim.present(&w);
    yes.grab_focus();
}

/// Reinicia para instalar las actualizaciones del sistema ya descargadas.
pub fn restart_to_update(ui: &UiRc) {
    let weak = Rc::downgrade(ui);
    ask(ui, t("store.restart_title"), t("store.restart_body"), t("store.restart"), move || {
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(system::reboot_and_update).await.unwrap_or(Ok(()));
            if let (Some(ui), Err(e)) = (weak.upgrade(), result) {
                if e != Failure::Cancelled {
                    alert(&ui, t("store.restart_failed"), &explain(&e));
                }
            }
        });
    });
}

/// Las capturas de una app en grande, empezando por la `first`.
pub fn view_shots(ui: &UiRc, app: &Arc<App>, first: usize) {
    let (width, height) = ((ui.win.window().width() - 120).clamp(520, 1240), (ui.win.window().height() - 60).clamp(360, 800));
    let w = window(ui, width, height);
    let shelf = Shelf::new(1, 5000);
    for shot in &app.info.screenshots {
        let Some(image) = ui.shot_for(shot, width) else { continue };
        let b = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).build();
        let room = if shot.caption.is_empty() { 70 } else { 100 };
        let picture = ui.images.fit(&image.url, width - 2 * super::PADDING, height - room, 14.0);
        b.append(&picture);
        if !shot.caption.is_empty() {
            let caption = line(&shot.caption, "store-note");
            caption.set_xalign(0.5);
            b.append(&caption);
        }
        shelf.append(&b);
    }
    shelf.set_valign(Align::Center);
    let root = GtkBox::builder().orientation(Orientation::Vertical).build();
    let (pill, done) = button::pill(t("store.done"), Pill::Soft);
    shelf.set_vexpand(true);
    root.append(&shelf);
    let foot = footer(&[&pill]);
    foot.set_margin_top(0);
    root.append(&foot);
    let weak = w.downgrade();
    done.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            w.close();
        }
    });
    w.set_child(Some(&root));
    modal::keys(&w, None);
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let s = shelf.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        let step = match key {
            gtk4::gdk::Key::Left => -1,
            gtk4::gdk::Key::Right => 1,
            _ => return glib::Propagation::Proceed,
        };
        if let Some(s) = s.upgrade() {
            s.page(step);
        }
        glib::Propagation::Stop
    });
    w.add_controller(keys);
    ui.scrim.present(&w);
    shelf.show_from(first);
}

/// La ventana de la cuenta, con sus páginas.
struct Account {
    ui: UiRc,
    window: Window,
    stack: Stack,
    title: Label,
    back: gtk4::Overlay,
    /// Página en la que se acaba de volver atrás.
    root: &'static str,
    sources: GtkBox,
    add: GtkBox,
    list: RefCell<Vec<Source>>,
    /// Hubo cambios en los orígenes: al cerrar se vuelve a leer el catálogo.
    changed: Cell<bool>,
    /// Dirección con la que abrir «Añadir», en cuanto se sepa qué orígenes hay ya.
    to_add: RefCell<Option<String>>,
}

pub fn open(ui: &UiRc, start: Start) {
    let w = window(ui, WIDTH, HEIGHT);
    let root = GtkBox::new(Orientation::Vertical, 0);
    let title = label("", "store-dialog-title");
    title.set_xalign(0.5);
    title.set_margin_top(18);
    title.set_margin_bottom(12);
    root.append(&title);
    let stack = Stack::builder().transition_type(gtk4::StackTransitionType::SlideLeftRight).transition_duration(220).vexpand(true).build();
    root.append(&stack);
    let (back, back_button) = button::pill(t("common.back"), Pill::Soft);
    let (done, done_button) = button::pill(t("store.done"), Pill::Accent);
    root.append(&footer(&[&back, &done]));
    w.set_child(Some(&gtk4::WindowHandle::builder().child(&root).build()));

    let body = || GtkBox::builder().orientation(Orientation::Vertical).spacing(8).margin_start(MARGIN).margin_end(MARGIN).margin_bottom(8).build();
    let this = Rc::new(Account {
        ui: ui.clone(),
        window: w.clone(),
        stack,
        title,
        back,
        root: if matches!(start, Start::Account) { "account" } else { "settings" },
        sources: body(),
        add: body(),
        list: RefCell::default(),
        changed: Cell::new(false),
        to_add: RefCell::default(),
    });
    let (account, settings) = (body(), body());
    this.fill_account(&account);
    this.fill_settings(&settings);
    for (name, child) in [("account", &account), ("settings", &settings), ("sources", &this.sources), ("add", &this.add)] {
        let scroll = gtk4::ScrolledWindow::builder().child(child).hscrollbar_policy(gtk4::PolicyType::Never).build();
        this.stack.add_named(&scroll, Some(name));
    }

    {
        let this = Rc::downgrade(&this);
        back_button.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                let at = this.stack.visible_child_name();
                this.show(match at.as_deref() {
                    Some("add") => "sources",
                    Some("sources") => "settings",
                    _ => "account",
                });
            }
        });
    }
    {
        let w = w.downgrade();
        done_button.connect_clicked(move |_| {
            if let Some(w) = w.upgrade() {
                w.close();
            }
        });
    }
    modal::keys(&w, None);
    {
        // La ventana mantiene vivo su estado, y lo suelta al cerrarse.
        let held = RefCell::new(Some(this.clone()));
        w.connect_close_request(move |_| {
            if let Some(this) = held.borrow_mut().take() {
                if this.changed.get() {
                    this.ui.refresh(true);
                }
            }
            glib::Propagation::Proceed
        });
    }
    this.load_sources();
    match start {
        Start::Account => this.show("account"),
        Start::Settings => this.show("settings"),
        Start::Sources => this.show("sources"),
        Start::Add(text) => {
            *this.to_add.borrow_mut() = Some(text);
            this.show("add");
        }
    }
    ui.scrim.present(&w);
    if !matches!(this.stack.visible_child_name().as_deref(), Some("add")) {
        done_button.grab_focus();
    }
}

/// Fila que abre algo: título, dato gris y flecha.
fn chevron_row(title: &str, value: &str, f: impl Fn() + 'static) -> Button {
    let row = list::empty_row();
    let text = line(title, "mui-row-title");
    text.set_hexpand(true);
    row.append(&text);
    if !value.is_empty() {
        row.append(&line(value, "mui-row-value"));
    }
    row.append(&gtk4::Image::builder().icon_name("go-next-symbolic").pixel_size(12).opacity(0.5).build());
    let b = Button::builder().child(&row).has_frame(false).css_classes(["mui-button", "store-row"]).build();
    b.connect_clicked(move |_| f());
    b
}

fn group_title(text: &str) -> Label {
    let l = label(text, "store-group-title");
    l.set_margin_start(12);
    l.set_margin_top(10);
    l
}

impl Account {
    fn show(self: &Rc<Self>, page: &str) {
        self.stack.set_visible_child_name(page);
        self.title.set_label(t(&format!("store.title_{page}")));
        self.back.set_visible(page != self.root);
    }

    fn go(&self, route: &str) {
        self.window.close();
        self.ui.go(route);
    }

    fn fill_account(self: &Rc<Self>, body: &GtkBox) {
        let (name, real, home) = user();
        let head = GtkBox::builder().spacing(14).margin_start(16).margin_end(16).margin_top(14).margin_bottom(14).build();
        head.append(&avatar::new(&name, &real, &home, 56));
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).valign(Align::Center).build();
        texts.append(&line(&real, "store-dialog-name"));
        texts.append(&line(&name, "store-note"));
        head.append(&texts);
        let card = Grouped::section(radius::CARD);
        card.append(&head);
        body.append(&card.root);

        let state = self.ui.installed.borrow();
        let count = self.ui.data.borrow().catalog.apps.iter().filter(|a| state.offer(a).is_some()).count();
        let pending = self.ui.pending.borrow().as_ref().map_or(0, Vec::len);
        let apps = Grouped::section(radius::CARD);
        for (key, n) in [("installed", count), ("updates", pending)] {
            let this = Rc::downgrade(self);
            apps.append(&chevron_row(t(&format!("store.nav_{key}")), &n.to_string(), move || {
                if let Some(this) = this.upgrade() {
                    this.go(key);
                }
            }));
        }
        apps.root.set_margin_top(8);
        body.append(&apps.root);

        let more = Grouped::section(radius::CARD);
        let this = Rc::downgrade(self);
        more.append(&chevron_row(t("store.title_settings"), "", move || {
            if let Some(this) = this.upgrade() {
                this.show("settings");
            }
        }));
        more.root.set_margin_top(8);
        body.append(&more.root);
        let note = lines(t("store.account_note"), "store-fact-note", 4);
        note.set_margin_start(12);
        note.set_margin_top(6);
        body.append(&note);
    }

    fn fill_settings(self: &Rc<Self>, body: &GtkBox) {
        let options = Grouped::section(radius::CARD);
        let this = Rc::downgrade(self);
        options.append(&chevron_row(t("store.title_sources"), "", move || {
            if let Some(this) = this.upgrade() {
                this.show("sources");
            }
        }));
        let values = ["", "flatpak", "rpm"];
        let own = format!("{} ({})", system::distribution(), system::format());
        let names = [t("store.prefer_auto"), t("store.prefer_flatpak"), own.as_str()];
        let at = values.iter().position(|v| *v == self.ui.prefs.borrow().prefer).unwrap_or(0);
        let select = Select::new(&names, at as u32);
        let ui = Rc::downgrade(&self.ui);
        select.connect_changed(move |i| {
            let Some(ui) = ui.upgrade() else { return };
            let prefs = Prefs { prefer: values[i as usize].into() };
            prefs.save();
            *ui.prefs.borrow_mut() = prefs;
        });
        options.append(&list::row(t("store.prefer"), Some(t("store.prefer_text")), select.widget()));
        body.append(&options.root);
    }

    // ---- Orígenes ----

    fn load_sources(self: &Rc<Self>) {
        if self.sources.first_child().is_none() {
            let row = GtkBox::builder().spacing(10).halign(Align::Center).margin_top(60).build();
            row.append(&gtk4::Spinner::builder().spinning(true).build());
            self.sources.append(&row);
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(sources::list).await.unwrap_or_default();
            if let Some(this) = weak.upgrade() {
                *this.list.borrow_mut() = found;
                this.fill_sources();
                let text = this.to_add.borrow_mut().take();
                if let Some(text) = text {
                    this.fill_add(&text);
                }
            }
        });
    }

    fn fill_sources(self: &Rc<Self>) {
        let body = &self.sources;
        while let Some(c) = body.first_child() {
            body.remove(&c);
        }
        let list = self.list.borrow().clone();
        let head = GtkBox::builder().build();
        let note = lines(t("store.sources_note"), "store-note", 4);
        note.set_hexpand(true);
        note.set_margin_end(16);
        note.set_margin_start(12);
        head.append(&note);
        let (pill, add) = button::pill(t("store.add_source"), Pill::Get);
        let this = Rc::downgrade(self);
        add.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.fill_add("");
                this.show("add");
            }
        });
        head.append(&pill);
        body.append(&head);

        let remotes: Vec<&Source> = list.iter().filter(|s| matches!(s.kind, Kind::Flatpak { .. })).collect();
        body.append(&group_title("Flatpak"));
        let group = Grouped::section(radius::CARD);
        for s in &remotes {
            group.append(&self.source_row(s));
        }
        if remotes.is_empty() {
            let text = if flatpak::available() { t("store.no_remotes") } else { t("store.no_flatpak") };
            let row = list::empty_row();
            row.append(&lines(text, "store-note", 3));
            group.append(&row);
        }
        body.append(&group.root);

        body.append(&group_title(t("store.system_repos")));
        let group = Grouped::section(radius::CARD);
        for s in list.iter().filter(|s| !matches!(s.kind, Kind::Flatpak { .. }) && !s.is_technical()) {
            group.append(&self.source_row(s));
        }
        body.append(&group.root);
    }

    fn source_row(self: &Rc<Self>, source: &Source) -> GtkBox {
        let row = list::empty_row();
        row.set_spacing(10);
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).margin_top(4).margin_bottom(4).build();
        texts.append(&line(&source.title, "mui-row-title"));
        let host = source.url.split("://").nth(1).unwrap_or(&source.url).split('/').next().unwrap_or("").to_string();
        let mut sub = if host.is_empty() { source.id.clone() } else { host };
        if matches!(source.kind, Kind::Flatpak { system: true }) {
            sub = format!("{sub} · {}", t("store.all_users"));
        }
        if !source.signed {
            sub = format!("{sub} · {}", t("store.unsigned"));
        }
        texts.append(&line(&sub, "mui-row-subtitle"));
        row.append(&texts);

        if source.removable() {
            let b = button::icon("user-trash-symbolic", t("store.remove_source"));
            let (this, s) = (Rc::downgrade(self), source.clone());
            b.connect_clicked(move |_| {
                let Some(this) = this.upgrade() else { return };
                let (weak, s2) = (Rc::downgrade(&this), s.clone());
                malus_de_dialogs::show_confirmation(
                    &this.ui.app,
                    Some(&this.window),
                    &tf("store.remove_source_title", &[("name", &s.title)]),
                    t("store.remove_source_body"),
                    t("store.remove_source"),
                    move || {
                        if let Some(this) = weak.upgrade() {
                            this.change(move || sources::remove(&s2));
                        }
                    },
                    || {},
                );
            });
            b.set_valign(Align::Center);
            row.append(&b);
        }
        if !source.switchable() {
            return row;
        }
        let switch = MacSwitch::new(source.enabled);
        switch.widget().set_valign(Align::Center);
        let (this, s) = (Rc::downgrade(self), source.clone());
        switch.connect_state_set(move |_, on| {
            if let Some(this) = this.upgrade() {
                let s = s.clone();
                this.change(move || sources::set_enabled(&s, on));
            }
            glib::Propagation::Proceed
        });
        row.append(switch.widget());
        row
    }

    /// Hace un cambio fuera de la interfaz y vuelve a leer la lista, que dice cómo quedó.
    fn change(self: &Rc<Self>, f: impl FnOnce() -> Result<(), Failure> + Send + 'static) {
        self.sources.set_sensitive(false);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(f).await.unwrap_or(Ok(()));
            let Some(this) = weak.upgrade() else { return };
            this.sources.set_sensitive(true);
            match result {
                Ok(()) => this.changed.set(true),
                Err(Failure::Cancelled) => {}
                Err(e) => this.ui.toast.show(&explain(&e)),
            }
            this.load_sources();
        });
    }

    // ---- Añadir ----

    fn fill_add(self: &Rc<Self>, text: &str) {
        let body = &self.add;
        while let Some(c) = body.first_child() {
            body.remove(&c);
        }
        let note = if system::manager() == Some(system::Manager::Dnf) { "store.add_note" } else { "store.add_note_flatpak" };
        body.append(&lines(t(note), "store-note", 5));
        let entry = Entry::builder().placeholder_text(t("store.add_placeholder")).text(text).hexpand(true).build();
        let row = GtkBox::builder().spacing(6).margin_top(4).build();
        let shell = field::wrap(&entry, Some(radius::FIELD));
        shell.set_hexpand(true);
        row.append(&shell);
        let (find_pill, find) = button::pill(t("store.find"), Pill::Get);
        row.append(&find_pill);
        body.append(&row);
        let result = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).build();
        body.append(&result);

        // Cada búsqueda anula a la anterior.
        let turn = Rc::new(Cell::new(0));
        let look = {
            let (this, entry, result) = (Rc::downgrade(self), entry.clone(), result.clone());
            Rc::new(move || {
                let Some(this) = this.upgrade() else { return };
                let input = entry.text().to_string();
                if input.trim().is_empty() {
                    return;
                }
                let mine = turn.get() + 1;
                turn.set(mine);
                show_only(&result, &gtk4::Spinner::builder().spinning(true).margin_top(24).width_request(22).height_request(22).build());
                let (turn, result, weak) = (turn.clone(), result.clone(), Rc::downgrade(&this));
                glib::spawn_future_local(async move {
                    let found = gio::spawn_blocking(move || sources::detect(&input)).await.unwrap_or(Err(DetectError::Damaged));
                    let Some(this) = weak.upgrade() else { return };
                    if turn.get() != mine {
                        return;
                    }
                    match found {
                        Ok(found) => show_only(&result, &this.found_card(&found)),
                        Err(e) => show_only(&result, &lines(&detect_error(&e), "store-error", 4)),
                    }
                });
            })
        };
        {
            let look = look.clone();
            entry.connect_activate(move |_| look());
        }
        {
            let look = look.clone();
            find.connect_clicked(move |_| look());
        }

        let list = self.list.borrow();
        let missing: Vec<_> = sources::SUGGESTED.iter().filter(|(_, url)| !sources::has_suggested(&list, url)).collect();
        if !missing.is_empty() {
            let title = group_title(t("store.suggested"));
            title.set_margin_top(18);
            body.append(&title);
            let group = Grouped::section(radius::CARD);
            for (name, url) in missing {
                let (pill, b) = button::pill(t("store.see"), Pill::Soft);
                let (entry, look) = (entry.clone(), look.clone());
                b.connect_clicked(move |_| {
                    entry.set_text(url);
                    look();
                });
                let key = name.split(' ').map(str::to_lowercase).collect::<Vec<_>>().join("_");
                group.append(&list::row(name, Some(t(&format!("store.suggest_{key}"))), &pill));
            }
            body.append(&group.root);
        }
        if text.is_empty() {
            entry.grab_focus();
        } else {
            look();
        }
    }

    /// Lo encontrado, para confirmar antes de tocar nada.
    fn found_card(self: &Rc<Self>, found: &Found) -> gtk4::Overlay {
        let b = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).margin_start(16).margin_end(16).margin_top(14).margin_bottom(14).build();
        // Una app del catálogo, por su nombre: los `.flatpakref` ponen «org.ejemplo.App from flathub».
        let known = match &found.what {
            What::FlatpakApp { app, .. } => self.ui.data.borrow().catalog.get(app).map(|a| a.info.name.clone()),
            _ => None,
        };
        let title = known.unwrap_or_else(|| found.title.clone()).replace("$basearch", flatpak::arch()).replace("$releasever", "").replace(" - ", " · ");
        b.append(&lines(&title, "store-dialog-name", 2));
        let kind = match &found.what {
            What::FlatpakRepo { .. } | What::FlatpakUrl => "store.kind_flatpak",
            What::RpmRepo { .. } | What::RpmUrl { .. } => "store.kind_rpm",
            What::Copr { .. } => "store.kind_copr",
            What::FlatpakApp { .. } => "store.kind_app",
        };
        b.append(&label(t(kind), "store-note"));
        if !found.detail.is_empty() {
            b.append(&lines(&found.detail, "store-body", 4));
        }
        let url = line(&found.url, "store-fact-note");
        url.set_tooltip_text(Some(&found.url));
        b.append(&url);
        let system = matches!(found.what, What::RpmRepo { .. } | What::RpmUrl { .. } | What::Copr { .. });
        let warning = if !found.signed {
            Some(t("store.warn_unsigned"))
        } else if system {
            Some(t("store.warn_system"))
        } else {
            None
        };
        if let Some(text) = warning {
            let w = lines(text, "store-warning", 4);
            w.set_margin_top(4);
            b.append(&w);
        }
        let app = matches!(found.what, What::FlatpakApp { .. });
        let (pill, add) = button::pill(if app { t("store.install") } else { t("store.add") }, Pill::Accent);
        pill.set_halign(Align::End);
        pill.set_margin_top(6);
        b.append(&pill);
        let (this, found) = (Rc::downgrade(self), found.clone());
        add.connect_clicked(move |button| {
            if let Some(this) = this.upgrade() {
                button.set_sensitive(false);
                this.add_found(&found, button);
            }
        });
        let card = malus_de_ui::surface::section_card(&b, radius::CARD);
        card.set_margin_top(10);
        card
    }

    fn add_found(self: &Rc<Self>, found: &Found, pressed: &Button) {
        if let What::FlatpakApp { file, app } = &found.what {
            let job = Job { keys: vec![app.clone()], action: Action::InstallFrom(file.clone()) };
            let route = format!("app:{app}");
            let listed = self.ui.data.borrow().catalog.get(app).map(|a| a.info.age);
            let known = listed.is_some();
            self.window.close();
            if let Some(why) = super::install::refused(&malus_de_common::screen_time::restrictions(), listed.flatten()) {
                return alert(&self.ui, app, &why);
            }
            if known {
                self.ui.go(&route);
            }
            if flatpak::available() { self.ui.queue.push(job) } else { self.ui.offer_flatpak(job) }
            return;
        }
        let flatpak = matches!(found.what, What::FlatpakRepo { .. } | What::FlatpakUrl);
        let (found, weak, pressed) = (found.clone(), Rc::downgrade(self), pressed.downgrade());
        let title = found.title.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                if flatpak && !flatpak::available() {
                    system::install(&["flatpak".into()], &Default::default(), &mut |_| {})?;
                }
                sources::add(&found)
            });
            let result = result.await.unwrap_or(Ok(()));
            let Some(this) = weak.upgrade() else { return };
            match result {
                Ok(()) => {
                    this.changed.set(true);
                    this.ui.toast.show(&tf("store.source_added", &[("name", &title)]));
                    this.load_sources();
                    this.show("sources");
                }
                Err(e) => {
                    if let Some(b) = pressed.upgrade() {
                        b.set_sensitive(true);
                    }
                    if e != Failure::Cancelled {
                        let text = lines(&explain(&e), "store-error", 4);
                        this.add.append(&text);
                    }
                }
            }
        });
    }
}

fn show_only(slot: &GtkBox, child: &impl IsA<gtk4::Widget>) {
    while let Some(c) = slot.first_child() {
        slot.remove(&c);
    }
    slot.append(child);
}

fn detect_error(e: &DetectError) -> String {
    match e {
        DetectError::NotASource => t("store.detect_not_a_source").into(),
        DetectError::NothingThere => t("store.detect_nothing").into(),
        DetectError::CoprWithoutBuilds => t("store.detect_copr").into(),
        DetectError::OtherSystem => tf("store.detect_other_system", &[("distro", system::distribution())]),
        DetectError::Insecure => t("store.detect_insecure").into(),
        DetectError::Damaged => t("store.detect_damaged").into(),
        DetectError::Network(e) if ["resolve host", "connect", "timed out"].iter().any(|w| e.contains(w)) => t("store.fail_network").into(),
        DetectError::Network(e) => tf("store.detect_network", &[("error", e)]),
    }
}

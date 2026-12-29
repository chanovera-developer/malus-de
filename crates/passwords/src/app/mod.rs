//! Interfaz de Contraseñas: barra lateral con mosaicos (se puede ocultar), lista, detalle con el
//! buscador; bloqueo; menú global.

mod detail;
mod editor;
mod generated;
mod glyphs;
mod lock;
mod menu;
mod qr_scan;
mod shell;
mod widgets;
mod wifi_detail;
mod worker;

use glyphs::Glyph;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use malus_de_common::i18n::{t, tf};
use passwords_core::model::Item;
use passwords_core::totp::Totp;
use passwords_core::vault::{Category, Library, SortOrder, StoreError, Warning};
use shell::{category_label, Shell};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;
use widgets::RowSubtitle;
use worker::{Command, Reply};

pub const APP_ID: &str = "dev.malus.Passwords";

/// Minutos con la ventana en segundo plano antes de bloquear la app.
const IDLE_LOCK: Duration = Duration::from_secs(5 * 60);
/// Lo que dura en el portapapeles una contraseña o un código copiado.
const CLIPBOARD_CLEAR: Duration = Duration::from_secs(90);
/// Lo que se ve el aviso breve («Copiado»).

const CSS: &str = include_str!("style.css");

/// Preferencias de la ventana que sobreviven entre sesiones (sin datos del llavero).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Prefs {
    sidebar_visible: bool,
    share_card_closed: bool,
    /// «Detectar contraseñas vulneradas»: apagado hasta que el usuario lo enciende, porque
    /// contacta con un servicio externo (ADR 0020, punto 5).
    detect_breaches: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { sidebar_visible: true, share_card_closed: false, detect_breaches: false }
    }
}

impl Prefs {
    fn path() -> std::path::PathBuf {
        malus_de_common::config::malus_wallpaper_config_dir().join("passwords-window.json")
    }

    fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    fn save(&self) {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            if let Err(e) = std::fs::write(&path, s) {
                tracing::warn!("No se pudieron guardar las preferencias de la ventana: {e}");
            }
        }
    }
}

/// Estado de la ventana. Se comparte con `Rc` entre las señales.
pub struct Ui {
    me: std::rc::Weak<Ui>,
    app: gtk4::Application,
    shell: Shell,
    lock: lock::LockView,
    locked: Cell<bool>,
    library: RefCell<Library>,
    category: Cell<Category>,
    order: Cell<SortOrder>,
    query: RefCell<String>,
    selected: RefCell<Option<String>>,
    store_error: RefCell<Option<StoreError>>,
    row_ids: RefCell<Vec<String>>,
    prefs: RefCell<Prefs>,
    tx: mpsc::Sender<Command>,
    idle_timer: RefCell<Option<glib::SourceId>>,
    finger: RefCell<Option<malus_de_biometrics::Watch>>,
    /// Demasiadas huellas equivocadas: hasta que se escriba la contraseña no se vuelve a escuchar.
    finger_spent: Cell<bool>,
    totp_timer: RefCell<Option<glib::SourceId>>,
    clipboard_timer: RefCell<Option<glib::SourceId>>,
    menu: menu::MenuExport,
}

pub type UiRc = Rc<Ui>;

pub fn run() -> glib::ExitCode {
    let app = gtk4::Application::builder().application_id(APP_ID).build();
    let ui_slot: Rc<RefCell<Option<UiRc>>> = Rc::new(RefCell::new(None));
    {
        let slot = ui_slot.clone();
        app.connect_activate(move |app| {
            if let Some(ui) = slot.borrow().as_ref() {
                ui.shell.window.present();
                return;
            }
            if let Err(err) = libadwaita::init() {
                tracing::warn!("No se pudo iniciar libadwaita: {err}");
            }
            install_css();
            // Icono de la app (data/icons/passwords-logo.svg, instalado como dev.malus.Passwords).
            gtk4::Window::set_default_icon_name(APP_ID);
            let ui = Ui::build(app);
            ui.shell.window.present();
            ui.lock.focus();
            *slot.borrow_mut() = Some(ui);
        });
    }
    app.run()
}

fn install_css() {
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
    );
}

const SORT_ORDERS: [SortOrder; 5] =
    [SortOrder::Title, SortOrder::Username, SortOrder::Website, SortOrder::DateCreated, SortOrder::DateModified];

/// Nombre del orden en las acciones (`app.sort-…`) y en el menú global.
fn sort_id(order: SortOrder) -> &'static str {
    match order {
        SortOrder::Title => "title",
        SortOrder::Username => "username",
        SortOrder::Website => "website",
        SortOrder::DateCreated => "created",
        SortOrder::DateModified => "modified",
    }
}

pub fn count_label(n: usize) -> String {
    if n == 1 {
        t("passwords.items_one").to_string()
    } else {
        tf("passwords.items_many", &[("n", &n.to_string())])
    }
}

fn networks_label(n: usize) -> String {
    if n == 1 {
        t("passwords.networks_one").to_string()
    } else {
        tf("passwords.networks_many", &[("n", &n.to_string())])
    }
}

fn recommendations_label(n: usize) -> String {
    if n == 1 {
        t("passwords.recommendations_one").to_string()
    } else {
        tf("passwords.recommendations_many", &[("n", &n.to_string())])
    }
}

/// ¿El foco está en un campo de texto? (las órdenes de Edición van a él).
fn text_focus(window: &gtk4::ApplicationWindow) -> Option<gtk4::Widget> {
    let w = gtk4::prelude::GtkWindowExt::focus(window)?;
    (w.is::<gtk4::Text>() || w.is::<gtk4::TextView>()).then_some(w)
}

impl Ui {
    fn build(app: &gtk4::Application) -> UiRc {
        let shell = Shell::new(app);
        let prefs = Prefs::load();
        shell.set_sidebar_visible(prefs.sidebar_visible);
        shell.share_section.set_visible(!prefs.share_card_closed);

        let (tx, rx) = worker::spawn();
        let _ = tx.send(Command::SetBreachDetection(prefs.detect_breaches));
        let ui = Rc::new_cyclic(|me: &std::rc::Weak<Ui>| {
            let weak = me.clone();
            let lock = lock::LockView::new(move |password| {
                if let Some(ui) = weak.upgrade() {
                    ui.try_unlock(password);
                }
            });
            Ui {
                me: me.clone(),
                app: app.clone(),
                shell,
                lock,
                locked: Cell::new(true),
                library: RefCell::new(Library::default()),
                category: Cell::new(Category::All),
                order: Cell::new(SortOrder::Title),
                query: RefCell::new(String::new()),
                selected: RefCell::new(None),
                store_error: RefCell::new(None),
                row_ids: RefCell::new(Vec::new()),
                prefs: RefCell::new(prefs),
                tx,
                idle_timer: RefCell::new(None),
                finger: RefCell::new(None),
                finger_spent: Cell::new(false),
                totp_timer: RefCell::new(None),
                clipboard_timer: RefCell::new(None),
                menu: menu::MenuExport::new(),
            }
        });

        ui.wire();
        ui.wire_replies(rx);
        ui.install_actions();
        ui.wire_lock_triggers();
        {
            // «Una vez al día»: cada hora se pide lo que toque (el hilo salta lo reciente y no
            // hace nada con la detección apagada).
            let weak = Rc::downgrade(&ui);
            glib::timeout_add_seconds_local(3600, move || {
                let Some(ui) = weak.upgrade() else { return glib::ControlFlow::Break };
                if !ui.locked.get() {
                    ui.send(Command::CheckBreaches(false));
                }
                glib::ControlFlow::Continue
            });
        }
        ui.menu.start(app);
        ui.show_locked();
        if worker::memory_mode() {
            // Llavero en memoria sin datos reales: no hay nada que proteger.
            ui.unlock();
        }
        ui
    }

    fn wire(self: &Rc<Self>) {
        let shell = &self.shell;
        for (category, tile) in &shell.tiles {
            let weak = Rc::downgrade(self);
            let category = *category;
            tile.button.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.select_category(category);
                }
            });
        }
        for b in &shell.sidebar_buttons {
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.toggle_sidebar();
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            let card = widgets::share_card(move || {
                let Some(ui) = weak.upgrade() else { return };
                ui.shell.share_section.set_visible(false);
                let mut prefs = ui.prefs.borrow_mut();
                prefs.share_card_closed = true;
                prefs.save();
            });
            shell.share_close_slot.append(&card);
        }
        {
            let weak = Rc::downgrade(self);
            shell.list.connect_row_selected(move |_, row| {
                let Some(ui) = weak.upgrade() else { return };
                let id = row.and_then(|r| ui.row_ids.borrow().get(r.index() as usize).cloned());
                if *ui.selected.borrow() != id {
                    *ui.selected.borrow_mut() = id;
                    ui.refresh_detail();
                    ui.update_menu_state();
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            shell.search.connect_search_changed(move |e| {
                if let Some(ui) = weak.upgrade() {
                    *ui.query.borrow_mut() = e.text().to_string();
                    ui.refresh_list();
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            malus_de_ui::button::set_text(&shell.list_empty.button, t("passwords.retry"));
            shell.list_empty.button.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.send(Command::Load);
                }
            });
        }
        {
            // Las órdenes de Edición dependen de si hay un campo de texto con el foco.
            let weak = Rc::downgrade(self);
            shell.window.connect_focus_widget_notify(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.update_menu_state();
                }
            });
        }
        {
            let weak = Rc::downgrade(self);
            shell.window.connect_fullscreened_notify(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.update_menu_state();
                }
            });
        }

    }

    fn toggle_sidebar(&self) {
        let visible = !self.shell.sidebar_visible();
        self.shell.set_sidebar_visible(visible);
        let mut prefs = self.prefs.borrow_mut();
        prefs.sidebar_visible = visible;
        prefs.save();
        drop(prefs);
        self.update_menu_state();
    }

    fn wire_replies(self: &Rc<Self>, rx: async_channel::Receiver<Reply>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(reply) = rx.recv().await {
                let Some(ui) = weak.upgrade() else { break };
                if ui.locked.get() {
                    continue;
                }
                match reply {
                    Reply::Items { items, focus } => {
                        *ui.store_error.borrow_mut() = None;
                        *ui.library.borrow_mut() = Library::new(items);
                        if let Some(id) = focus {
                            // El elemento recién guardado o recuperado: mostrarlo donde esté.
                            if !ui.category_contains(ui.category.get(), &id) {
                                let deleted = ui.library.borrow().get(&id).is_some_and(|i| i.is_deleted());
                                ui.category.set(if deleted { Category::Deleted } else { Category::All });
                            }
                            *ui.selected.borrow_mut() = Some(id);
                        }
                        ui.refresh_all();
                    }
                    Reply::Error(e) => {
                        tracing::warn!("Llavero: {e}");
                        let loaded = !ui.library.borrow().items().is_empty();
                        if loaded {
                            ui.flash(&tf("passwords.save_error", &[("error", &e.to_string())]));
                        } else {
                            *ui.store_error.borrow_mut() = Some(e);
                            ui.refresh_all();
                        }
                    }
                }
            }
        });
    }

    fn category_contains(&self, category: Category, id: &str) -> bool {
        self.library.borrow().list(category, "", SortOrder::Title).iter().any(|i| i.id == id)
    }

    pub fn send(&self, command: Command) {
        if self.tx.send(command).is_err() {
            tracing::error!("el hilo del llavero terminó");
        }
    }

    fn select_category(&self, category: Category) {
        if self.locked.get() {
            return;
        }
        self.category.set(category);
        *self.selected.borrow_mut() = None;
        self.refresh_all();
        // Las redes pueden haber cambiado en Ajustes > Wi-Fi desde la última carga.
        if category == Category::WiFi {
            self.send(Command::ReloadWifi);
        }
    }

    fn refresh_all(&self) {
        self.refresh_tiles();
        self.refresh_list();
        if let Some(rc) = self.self_rc() {
            generated::refresh(&rc);
        }
    }

    fn refresh_tiles(&self) {
        let lib = self.library.borrow();
        let current = self.category.get();
        for (category, tile) in &self.shell.tiles {
            tile.count.set_label(&lib.count(*category).to_string());
            tile.set_selected(*category == current);
        }
        // Todo siempre; el resto solo si tiene algo (o si es la categoría abierta, para no
        // quitarla de debajo del cursor al vaciarla).
        self.shell.layout_tiles(|c| c == Category::All || c == current || lib.count(c) > 0);
    }

    /// Rehace la lista y deja seleccionado lo que estaba, si sigue visible.
    fn refresh_list(&self) {
        let shell = &self.shell;
        let category = self.category.get();
        shell.title.set_label(category_label(category));
        shell.search.set_placeholder_text(Some(&tf("passwords.search_in", &[("category", category_label(category))])));
        let query = self.query.borrow().clone();
        let lib = self.library.borrow();
        let items = lib.list(category, &query, self.order.get());
        let security = category == Category::Security;
        shell.subtitle.set_label(&if security {
            recommendations_label(items.len())
        } else if category == Category::WiFi {
            networks_label(items.len())
        } else {
            count_label(items.len())
        });
        shell.security_banner.set_visible(security && !items.is_empty());
        shell.breach_banner.set_visible(security && !self.prefs.borrow().detect_breaches);
        // Ordenar, solo con algo que ordenar; «+» se queda siempre.
        shell.sort_button.set_visible(items.len() > 1 && self.store_error.borrow().is_none());
        let current = sort_id(self.order.get());
        for (id, check) in &shell.sort_checks {
            check.set_opacity(if *id == current { 1.0 } else { 0.0 });
        }

        while let Some(row) = shell.list.first_child() {
            shell.list.remove(&row);
        }
        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        for item in &items {
            let subtitle = if security {
                let warnings = lib.warnings(item);
                if warnings.contains(&Warning::Breached) {
                    RowSubtitle::Warning(t("passwords.row_breached"), true)
                } else if warnings.contains(&Warning::Weak) {
                    RowSubtitle::Warning(t("passwords.row_weak"), true)
                } else {
                    RowSubtitle::Warning(t("passwords.row_reused"), false)
                }
            } else {
                RowSubtitle::Username
            };
            malus_de_ui::list::append(&shell.list, &widgets::list_row(item, subtitle));
        }
        *self.row_ids.borrow_mut() = ids.clone();

        let empty = &shell.list_empty;
        if let Some(err) = self.store_error.borrow().as_ref() {
            let body = match err {
                StoreError::Locked => t("passwords.store_locked").to_string(),
                StoreError::Unavailable(e) => tf("passwords.store_unavailable", &[("error", e)]),
                StoreError::Other(e) => e.clone(),
            };
            empty.set(None, t("passwords.store_error_title"), &body);
            empty.button.set_visible(true);
            shell.list_stack.set_visible_child_name("empty");
        } else if items.is_empty() {
            let (title, body) = if !query.trim().is_empty() {
                (t("passwords.empty_search_title").to_string(), tf("passwords.empty_search_body", &[("query", query.trim())]))
            } else {
                let (a, b) = match category {
                    Category::All => ("passwords.empty_all_title", "passwords.empty_all_body"),
                    Category::Passkeys => ("passwords.empty_passkeys_title", "passwords.empty_passkeys_body"),
                    Category::Codes => ("passwords.empty_codes_title", "passwords.empty_codes_body"),
                    Category::WiFi => ("passwords.empty_wifi_title", "passwords.empty_wifi_body"),
                    Category::Security => ("passwords.empty_security_title", "passwords.empty_security_body"),
                    Category::Deleted => ("passwords.empty_deleted_title", "passwords.empty_deleted_body"),
                };
                (t(a).to_string(), t(b).to_string())
            };
            empty.set(None, &title, &body);
            empty.button.set_visible(false);
            shell.list_stack.set_visible_child_name("empty");
        } else {
            shell.list_stack.set_visible_child_name("list");
        }
        drop(lib);

        let keep = self.selected.borrow().clone().and_then(|id| ids.iter().position(|i| *i == id));
        match keep {
            Some(pos) => {
                if let Some(row) = shell.list.row_at_index(pos as i32) {
                    shell.list.select_row(Some(&row));
                }
            }
            None => {
                *self.selected.borrow_mut() = None;
            }
        }
        self.refresh_detail();
        self.update_menu_state();
    }

    pub fn selected_item(&self) -> Option<Item> {
        let id = self.selected.borrow().clone()?;
        self.library.borrow().get(&id).cloned()
    }

    fn refresh_detail(&self) {
        let shell = &self.shell;
        if let Some(id) = self.totp_timer.borrow_mut().take() {
            id.remove();
        }
        while let Some(child) = shell.detail_holder.first_child() {
            shell.detail_holder.remove(&child);
        }
        while let Some(child) = shell.detail_actions.first_child() {
            shell.detail_actions.remove(&child);
        }
        let Some(item) = self.selected_item() else {
            if self.category.get() == Category::Security {
                shell.detail_empty.set(Some(Glyph::Shield), t("passwords.no_recommendation_selected"), t("passwords.security_banner"));
            } else {
                shell.detail_empty.set(Some(Glyph::Keys), t("passwords.no_selection"), "");
            }
            shell.detail_stack.set_visible_child_name("none");
            return;
        };
        let Some(ui) = self.self_rc() else { return };
        let (view, timer) = detail::build(&ui, &item);
        shell.detail_holder.append(&view);
        *self.totp_timer.borrow_mut() = timer;
        shell.detail_stack.set_visible_child_name("item");
    }

    /// `Rc` de sí mismo (las vistas lo necesitan para sus señales).
    fn self_rc(&self) -> Option<UiRc> {
        self.me.upgrade()
    }

    /// Aviso breve sobre el contenido.
    pub fn flash(&self, text: &str) {
        self.shell.toast.show(text);
    }


    /// Copia texto. Los secretos llevan la marca de KDE/KeePassXC para que el historial del
    /// portapapeles no los guarde, y se borran a los 90 s si nadie copió otra cosa.
    pub fn copy(&self, text: &str, secret: bool) {
        self.copy_with_notice(text, secret, true);
    }

    /// Como [`Ui::copy`], sin el aviso al pie: para valores que ya muestran «Copiado» en su sitio.
    pub fn copy_quiet(&self, text: &str, secret: bool) {
        self.copy_with_notice(text, secret, false);
    }

    fn copy_with_notice(&self, text: &str, secret: bool, notice: bool) {
        let Some(display) = gdk::Display::default() else { return };
        let clipboard = display.clipboard();
        if secret {
            let bytes = glib::Bytes::from(text.as_bytes());
            let provider = gdk::ContentProvider::new_union(&[
                gdk::ContentProvider::for_bytes("text/plain;charset=utf-8", &bytes),
                gdk::ContentProvider::for_bytes("text/plain", &bytes),
                gdk::ContentProvider::for_bytes("UTF8_STRING", &bytes),
                gdk::ContentProvider::for_bytes("x-kde-passwordManagerHint", &glib::Bytes::from_static(b"secret")),
            ]);
            if let Err(err) = clipboard.set_content(Some(&provider)) {
                // No degradar a `set_text` sin `x-kde-passwordManagerHint` para no filtrar el
                // secreto al historial del portapapeles (ADR 0024, B6).
                tracing::warn!("No se pudo copiar el secreto con marca sensible: {err}");
                return;
            }
            if let Some(id) = self.clipboard_timer.borrow_mut().take() {
                id.remove();
            }
            let weak = self.me.clone();
            let id = glib::timeout_add_local_once(CLIPBOARD_CLEAR, move || {
                if clipboard.is_local() {
                    clipboard.set_text("");
                }
                if let Some(ui) = weak.upgrade() {
                    ui.clipboard_timer.borrow_mut().take();
                }
            });
            *self.clipboard_timer.borrow_mut() = Some(id);
            if notice {
                self.flash(t("passwords.copied_secret"));
            }
        } else {
            clipboard.set_text(text);
            if notice {
                self.flash(t("passwords.copied"));
            }
        }
    }

    pub fn copy_field(&self, field: CopyField) {
        let Some(item) = self.selected_item() else { return };
        match field {
            CopyField::Username if !item.username.is_empty() => self.copy(&item.username, false),
            CopyField::Password if !item.password.is_empty() => self.copy(&item.password, true),
            CopyField::Website => {
                if let Some(url) = item.urls.first() {
                    self.copy(url, false);
                }
            }
            CopyField::Code => {
                if let Some(totp) = item.totp.as_deref().and_then(|u| Totp::parse_uri(u).ok()) {
                    self.copy(&totp.code_at(passwords_core::now_unix() as u64), true);
                }
            }
            _ => {}
        }
    }

    pub fn trash_selected(&self) {
        let Some(item) = self.selected_item().filter(|i| !i.is_wifi()) else { return };
        let Some(ui) = self.self_rc() else { return };
        let title = item.display_title();
        let window = ui.shell.window.clone().upcast::<gtk4::Window>();
        if item.is_deleted() {
            let id = item.id.clone();
            let weak = Rc::downgrade(&ui);
            malus_de_dialogs::show_confirmation(
                &self.app,
                Some(&window),
                &tf("passwords.delete_now_title", &[("title", &title)]),
                t("passwords.delete_now_body"),
                t("passwords.delete_now"),
                move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.send(Command::DeleteNow(id));
                    }
                },
                || {},
            );
        } else {
            let id = item.id.clone();
            let weak = Rc::downgrade(&ui);
            malus_de_dialogs::show_confirmation(
                &self.app,
                Some(&window),
                &tf("passwords.delete_title", &[("title", &title)]),
                t("passwords.delete_body"),
                t("passwords.delete"),
                move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.send(Command::Trash(id));
                    }
                },
                || {},
            );
        }
    }

    // ---- Bloqueo ----

    fn show_locked(&self) {
        self.shell.window.set_child(Some(self.lock.widget()));
        self.lock.reset();
        self.update_menu_state();
        self.sync_finger();
    }

    pub fn lock_now(&self) {
        if self.locked.get() {
            return;
        }
        self.locked.set(true);
        self.send(Command::Forget);
        *self.library.borrow_mut() = Library::default();
        *self.selected.borrow_mut() = None;
        *self.store_error.borrow_mut() = None;
        self.shell.search.set_text("");
        // Cerrar el editor u otras ventanas de la app que muestren datos.
        for w in self.app.windows() {
            if &w != self.shell.window.upcast_ref::<gtk4::Window>() {
                w.close();
            }
        }
        self.refresh_all();
        self.show_locked();
        self.lock.focus();
    }

    fn try_unlock(&self, password: String) {
        self.lock.set_busy(true);
        let weak = self.me.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                let user = malus_de_common::pam_auth::current_username();
                let mut password = password;
                let r = malus_de_biometrics::verify_password(&user, &password);
                // SAFETY: se escriben ceros (UTF-8 válido) sobre la copia antes de soltarla.
                malus_de_common::pam_auth::zeroize_bytes(unsafe { password.as_bytes_mut() });
                r
            })
            .await;
            let Some(ui) = weak.upgrade() else { return };
            ui.lock.set_busy(false);
            match result {
                Ok(Ok(true)) => ui.unlock(),
                Ok(Ok(false)) => ui.lock.show_error(t("passwords.locked_wrong")),
                Ok(Err(e)) => ui.lock.show_error(&tf("passwords.locked_error", &[("error", &e)])),
                Err(_) => ui.lock.show_error(&tf("passwords.locked_error", &[("error", "PAM")])),
            }
        });
    }

    /// Escucha la huella mientras la app está bloqueada y a la vista: el lector es uno para todos.
    fn sync_finger(&self) {
        if !self.locked.get() || !self.shell.window.is_active() {
            self.finger.take();
            self.lock.offer_finger(false);
            return;
        }
        if self.finger.borrow().is_some() || self.finger_spent.get() {
            return;
        }
        let weak = self.me.clone();
        let watch = malus_de_biometrics::watch(malus_de_biometrics::Purpose::Passwords, move |event| {
            use malus_de_biometrics::Event;
            let Some(ui) = weak.upgrade().filter(|ui| ui.locked.get()) else { return };
            ui.lock.offer_finger(!matches!(event, Event::Away | Event::TooMany));
            match event {
                Event::Match => ui.unlock(),
                Event::NoMatch => ui.lock.show_error(t("passwords.finger_no_match")),
                Event::Retry(_) => ui.lock.show_error(t("passwords.finger_retry")),
                Event::TooMany => {
                    ui.finger_spent.set(true);
                    ui.lock.show_error(t("passwords.finger_too_many"));
                }
                Event::Ready | Event::Away => {}
            }
        });
        *self.finger.borrow_mut() = Some(watch);
    }

    fn unlock(&self) {
        self.locked.set(false);
        self.finger_spent.set(false);
        self.sync_finger();
        self.shell.window.set_child(Some(&self.shell.root));
        self.lock.reset();
        self.refresh_all();
        self.send(Command::Load);
    }

    fn wire_lock_triggers(self: &Rc<Self>) {
        // En segundo plano más de 5 minutos.
        let weak = Rc::downgrade(self);
        self.shell.window.connect_is_active_notify(move |w| {
            let Some(ui) = weak.upgrade() else { return };
            ui.sync_finger();
            if let Some(id) = ui.idle_timer.borrow_mut().take() {
                id.remove();
            }
            if !w.is_active() && !ui.locked.get() {
                let weak = Rc::downgrade(&ui);
                let id = glib::timeout_add_local_once(IDLE_LOCK, move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.idle_timer.borrow_mut().take();
                        ui.lock_now();
                    }
                });
                *ui.idle_timer.borrow_mut() = Some(id);
            }
        });

        // Al bloquear la pantalla o suspender el equipo (logind).
        if let Ok(system) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) {
            for (iface, member) in [("org.freedesktop.login1.Session", "Lock"), ("org.freedesktop.login1.Manager", "PrepareForSleep")] {
                let weak = Rc::downgrade(self);
                #[allow(deprecated)]
                system.signal_subscribe(
                    Some("org.freedesktop.login1"),
                    Some(iface),
                    Some(member),
                    None,
                    None,
                    gio::DBusSignalFlags::NONE,
                    move |_, _, _, _, member, params| {
                        let going = member != "PrepareForSleep" || params.child_value(0).get::<bool>().unwrap_or(false);
                        if going {
                            if let Some(ui) = weak.upgrade() {
                                ui.lock_now();
                            }
                        }
                    },
                );
            }
            // La suscripción vive mientras la conexión del sistema (toda la app).
            std::mem::forget(system);
        }
    }

    // ---- Acciones y menú ----

    fn install_actions(self: &Rc<Self>) {
        let app = &self.app;
        let add = |name: &str, accels: &[&str], f: Box<dyn Fn(&Ui)>| {
            let action = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(ui) = weak.upgrade() {
                    f(&ui);
                }
            });
            app.add_action(&action);
            app.set_accels_for_action(&format!("app.{name}"), accels);
        };
        add("new", &["<Super>n", "<Control>n"], Box::new(|ui| {
            if let Some(rc) = ui.self_rc() {
                editor::open(&rc, None);
            }
        }));
        add("lock", &["<Super>l", "<Control>l"], Box::new(|ui| ui.lock_now()));
        add("close", &["<Super>w", "<Control>w"], Box::new(|ui| ui.shell.window.close()));
        add("quit", &["<Super>q", "<Control>q"], Box::new(|ui| ui.app.quit()));
        add("minimize", &["<Super>m"], Box::new(|ui| ui.shell.window.minimize()));
        add("copy-username", &["<Super><Shift>c", "<Control><Shift>c"], Box::new(|ui| ui.copy_field(CopyField::Username)));
        add("copy-password", &["<Super><Alt>c", "<Control><Alt>c"], Box::new(|ui| ui.copy_field(CopyField::Password)));
        add("copy-code", &["<Control><Super>c"], Box::new(|ui| ui.copy_field(CopyField::Code)));
        add("copy-website", &["<Super><Alt><Shift>c", "<Control><Alt><Shift>c"], Box::new(|ui| ui.copy_field(CopyField::Website)));
        add("edit-item", &["<Super><Shift>e", "<Control><Shift>e"], Box::new(|ui| {
            if let (Some(rc), Some(item)) = (ui.self_rc(), ui.selected_item()) {
                if !item.is_deleted() && !item.is_wifi() {
                    editor::open(&rc, Some(item));
                }
            }
        }));
        add("hide-warning", &["<Super><Shift>h", "<Control><Shift>h"], Box::new(|ui| {
            if let Some(item) = ui.selected_item() {
                ui.send(Command::SetHiddenWarnings(item.id.clone(), !item.hidden_warnings));
            }
        }));
        add("delete", &["<Super>BackSpace"], Box::new(|ui| ui.trash_selected()));
        add("find", &["<Super>f", "<Control>f"], Box::new(|ui| {
            ui.shell.search.grab_focus();
        }));
        add("about", &[], Box::new(|ui| ui.show_about()));
        add("detect-breaches", &[], Box::new(|ui| ui.toggle_breach_detection()));
        add("generated", &[], Box::new(|ui| {
            if let Some(rc) = ui.self_rc() {
                if !ui.locked.get() {
                    generated::show(&rc);
                }
            }
        }));
        add("hide", &["<Super>h"], Box::new(|_| {
            let _ = malus_de_common::ipc::send_ipc_message(&malus_de_common::ipc::IpcMessage::HideActiveWindow);
        }));
        add("hide-others", &["<Super><Alt>h"], Box::new(|_| {
            let _ = malus_de_common::ipc::send_ipc_message(&malus_de_common::ipc::IpcMessage::HideOtherWindows);
        }));
        add("toggle-sidebar", &["<Control><Super>s"], Box::new(|ui| ui.toggle_sidebar()));
        add("fullscreen", &["<Control><Super>f", "F11"], Box::new(|ui| {
            let w = &ui.shell.window;
            if w.is_fullscreen() {
                w.unfullscreen();
            } else {
                w.fullscreen();
            }
        }));
        add("maximize", &[], Box::new(|ui| {
            let w = &ui.shell.window;
            if w.is_maximized() {
                w.unmaximize();
            } else {
                w.maximize();
            }
        }));
        add("bring-front", &[], Box::new(|ui| ui.shell.window.present()));
        // Edición: se reenvía al campo de texto con el foco (Ctrl+… ya lo maneja el propio campo).
        for (name, accel, target) in [
            ("edit-undo", "<Super>z", "text.undo"),
            ("edit-redo", "<Super><Shift>z", "text.redo"),
            ("edit-cut", "<Super>x", "clipboard.cut"),
            ("edit-copy", "<Super>c", "clipboard.copy"),
            ("edit-paste", "<Super>v", "clipboard.paste"),
            ("edit-delete", "", "selection.delete"),
            ("edit-select-all", "<Super>a", "selection.select-all"),
            ("edit-emoji", "<Control><Super>space", "misc.insert-emoji"),
        ] {
            let accels: Vec<&str> = if accel.is_empty() { vec![] } else { vec![accel] };
            add(name, &accels, Box::new(move |ui| {
                if let Some(w) = text_focus(&ui.shell.window) {
                    let _ = w.activate_action(target, None);
                }
            }));
        }
        // Visualización › Ordenar por.
        for order in SORT_ORDERS {
            add(&format!("sort-{}", sort_id(order)), &[], Box::new(move |ui| {
                ui.order.set(order);
                ui.refresh_list();
                ui.update_menu_state();
            }));
        }
        for (i, category) in Category::ALL.into_iter().enumerate() {
            let n = i + 1;
            add(
                &format!("view-{}", category.id()),
                &[&format!("<Super>{n}"), &format!("<Control>{n}")],
                Box::new(move |ui| ui.select_category(category)),
            );
        }
    }

    /// Activa o desactiva las acciones según el bloqueo y la selección (y el menú global).
    fn update_menu_state(&self) {
        let locked = self.locked.get();
        let item = self.selected_item();
        let has = |f: &dyn Fn(&Item) -> bool| item.as_ref().is_some_and(|i| !locked && f(i));
        let states: Vec<(&str, bool)> = vec![
            ("new", !locked),
            ("lock", !locked),
            ("find", !locked),
            ("generated", !locked),
            ("copy-username", has(&|i| !i.username.is_empty())),
            ("copy-password", has(&|i| !i.password.is_empty())),
            ("copy-code", has(&|i| i.totp.is_some())),
            ("copy-website", has(&|i| !i.urls.is_empty())),
            ("edit-item", has(&|i| !i.is_deleted() && !i.is_wifi())),
            ("hide-warning", has(&|i| !i.is_deleted() && !i.is_wifi() && !i.password.is_empty())),
            // Las redes Wi-Fi se borran en Ajustes > Wi-Fi.
            ("delete", has(&|i| !i.is_wifi())),
        ];
        for (name, enabled) in &states {
            if let Some(a) = self.app.lookup_action(name).and_then(|a| a.downcast::<gio::SimpleAction>().ok()) {
                a.set_enabled(*enabled);
            }
        }
        for category in Category::ALL {
            if let Some(a) = self
                .app
                .lookup_action(&format!("view-{}", category.id()))
                .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
            {
                a.set_enabled(!locked);
            }
        }
        let text = text_focus(&self.shell.window).is_some();
        let mut disabled: HashSet<String> = states.iter().filter(|(_, e)| !e).map(|(n, _)| n.to_string()).collect();
        for order in SORT_ORDERS {
            let name = format!("sort-{}", sort_id(order));
            if let Some(a) = self.app.lookup_action(&name).and_then(|a| a.downcast::<gio::SimpleAction>().ok()) {
                a.set_enabled(!locked);
            }
            if locked {
                disabled.insert(name);
            }
        }
        if locked {
            disabled.extend(Category::ALL.into_iter().map(|c| format!("view-{}", c.id())));
            disabled.insert("toggle-sidebar".into());
        }
        for name in ["edit-undo", "edit-redo", "edit-cut", "edit-copy", "edit-paste", "edit-delete", "edit-select-all", "edit-emoji"] {
            if let Some(a) = self.app.lookup_action(name).and_then(|a| a.downcast::<gio::SimpleAction>().ok()) {
                a.set_enabled(text);
            }
            if !text {
                disabled.insert(name.into());
            }
        }
        if let Some(a) = self.app.lookup_action("toggle-sidebar").and_then(|a| a.downcast::<gio::SimpleAction>().ok()) {
            a.set_enabled(!locked);
        }
        let window_title = if locked {
            t("passwords.app_name").to_string()
        } else {
            format!("{} — {}", category_label(self.category.get()), self.shell.subtitle.label())
        };
        self.menu.set_state(menu::MenuState {
            disabled,
            sidebar_visible: self.shell.sidebar_visible(),
            window_title,
            sort: sort_id(self.order.get()),
            detect_breaches: self.prefs.borrow().detect_breaches,
        });
    }

    fn toggle_breach_detection(&self) {
        let on = {
            let mut prefs = self.prefs.borrow_mut();
            prefs.detect_breaches = !prefs.detect_breaches;
            prefs.save();
            prefs.detect_breaches
        };
        self.send(Command::SetBreachDetection(on));
        if on && !self.locked.get() {
            self.flash(t("passwords.breach_checking"));
        }
        self.refresh_list();
    }

    /// Presenta un modal de la app con el velo oscuro detrás, que se quita al cerrarlo.
    pub fn present_modal(&self, dialog: &gtk4::Window) {
        self.shell.scrim.present(dialog);
    }

    fn show_about(&self) {
        malus_de_ui::about::show(
            self.shell.window.upcast_ref(),
            &malus_de_ui::about::About {
                app_id: APP_ID,
                title: &tf("passwords.menu_about_app", &[("app", t("passwords.app_name"))]),
                name: t("passwords.app_name"),
                version: &tf("passwords.about_version", &[("version", env!("CARGO_PKG_VERSION"))]),
                copyright: t("passwords.about_copyright"),
                logo: include_str!("../../../../data/icons/passwords-logo.svg"),
            },
        );
    }
}

#[derive(Debug, Clone, Copy)]
pub enum CopyField {
    Username,
    Password,
    Code,
    Website,
}

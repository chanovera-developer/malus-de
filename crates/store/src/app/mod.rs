//! Interfaz de la Tienda: la ventana, lo que está cargado, a qué página se va y qué se está
//! instalando.

mod account;
mod bar;
mod cards;
mod detail;
mod get_button;
mod images;
mod install;
mod menu;
mod pages;
mod review;
mod search;
#[cfg(feature = "shots")]
mod shots;

use get_button::GetButton;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use images::Images;
use malus_de_common::ipc::IpcMessage;
use malus_de_common::i18n::{current_language, t, tf, Language};
use malus_de_ui::modal::Scrim;
use malus_de_ui::sidebar_window::{SidebarWindow, SidebarWindowSpec, SIDEBAR_WIDTH};
use malus_de_ui::toast::Toast;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use store_core::appstream::{Image, Languages, Screenshot};
use store_core::catalog::{self, App, Catalog, InstalledState, Offer, Package};
use store_core::charts::{self, Charts};
use store_core::jobs::{Action, Event, Job, Queue, Status};
use store_core::process::{Failure, Step};
use store_core::reviews::{self, Ratings};
use store_core::{flatpak, history, now_unix, system, text};

pub const APP_ID: &str = "dev.malus.Store";
const CSS: &str = include_str!("style.css");
/// Las medidas de la ventana del App Store.
const WIDTH: i32 = 1180;
const HEIGHT: i32 = 724;
/// Margen del contenido a cada lado, y separación entre columnas.
pub const PADDING: i32 = 40;
pub const GAP: i32 = 20;
/// Alto de la barra de herramientas, que tapa el principio de la página.
const TOOLBAR: f32 = 54.0;
/// Páginas que se conservan para volver a ellas tal como estaban.
const MAX_PAGES: usize = 10;

/// Clave de la fila de actualizaciones del sistema y la de los componentes compartidos.
pub const SYSTEM: &str = "·system";
pub const RUNTIMES: &str = "·runtimes";

const SECTIONS: [(&str, &str); 8] = [
    ("discover", "store-discover-symbolic"),
    ("create", "store-create-symbolic"),
    ("work", "store-work-symbolic"),
    ("play", "store-play-symbolic"),
    ("develop", "store-develop-symbolic"),
    ("categories", "store-categories-symbolic"),
    ("installed", "store-package-symbolic"),
    ("updates", "store-updates-symbolic"),
];

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// De dónde instalar lo que está en varios sitios: `flatpak`, `rpm` o vacío (según lo que
    /// haya en el equipo).
    prefer: String,
}

impl Prefs {
    fn path() -> std::path::PathBuf {
        malus_de_common::config::malus_wallpaper_config_dir().join("store.json")
    }

    fn load() -> Self {
        std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save(&self) {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = serde_json::to_vec_pretty(self).map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
            tracing::warn!("No se pudieron guardar las preferencias: {e}");
        }
    }
}

/// Lo que se lee del catálogo y de la red.
#[derive(Default, Clone)]
pub struct Data {
    pub catalog: Arc<Catalog>,
    pub charts: Arc<Charts>,
    pub ratings: Arc<Ratings>,
}

/// Una fila de Actualizaciones.
#[derive(Clone)]
pub struct Pending {
    pub key: String,
    pub app: Option<Arc<App>>,
    pub name: String,
    pub version: String,
    pub size: u64,
    pub packages: Vec<Package>,
}

/// Cómo está una app, para su botón.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AppState {
    Get,
    Update,
    Open,
    /// Instalada, pero sin nada que abrir.
    Installed,
    Busy(Step),
}

struct Page {
    id: String,
    title: String,
    scroller: gtk4::ScrolledWindow,
}

pub struct Ui {
    app: gtk4::Application,
    pub win: SidebarWindow,
    toast: Toast,
    scrim: Scrim,
    images: Rc<Images>,
    data: RefCell<Data>,
    /// Ya hay con qué dibujar las páginas.
    ready: Cell<bool>,
    installed: RefCell<InstalledState>,
    /// `None` hasta la primera comprobación.
    pending: RefCell<Option<Vec<Pending>>>,
    /// Las del sistema están descargadas y esperan a reiniciar.
    system_ready: Cell<bool>,
    queue: Queue,
    jobs: RefCell<HashMap<String, Status>>,
    /// La hoja que está confirmando una instalación.
    sheet: RefCell<Option<Rc<install::Sheet>>>,
    buttons: RefCell<Vec<(String, Weak<GetButton>)>>,
    pages: RefCell<Vec<Page>>,
    prefs: RefCell<Prefs>,
    /// Origen elegido en la ficha de una app.
    chosen: RefCell<HashMap<String, usize>>,
    /// Página a la que ir cuando haya catálogo.
    waiting: RefCell<Option<String>>,
    before_search: RefCell<String>,
    filters: RefCell<search::Filters>,
    /// Se está poniendo en el buscador el texto de la página, no lo escribe el usuario.
    syncing: Cell<bool>,
    /// Las reseñas ya leídas de cada app.
    reviews: RefCell<HashMap<String, Rc<Vec<reviews::Review>>>>,
    bar: bar::Bar,
    refreshing: Cell<bool>,
    /// Ancho del contenido para el que se hicieron las páginas.
    built_for: Cell<i32>,
    menu: menu::MenuExport,
    /// Las secciones con «Ver todo» y a dónde lleva.
    see_all: RefCell<Vec<(glib::WeakRef<gtk4::Box>, String)>>,
}

pub type UiRc = Rc<Ui>;

pub fn run() -> glib::ExitCode {
    let app = gtk4::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_OPEN).build();
    let slot: Rc<RefCell<Option<UiRc>>> = Rc::default();
    let get = {
        let slot = slot.clone();
        move |app: &gtk4::Application| -> UiRc {
            let ui = slot.borrow().clone();
            let ui = ui.unwrap_or_else(|| {
                if let Err(e) = libadwaita::init() {
                    tracing::warn!("No se pudo iniciar libadwaita: {e}");
                }
                install_css();
                gtk4::Window::set_default_icon_name(APP_ID);
                let ui = Ui::build(app);
                *slot.borrow_mut() = Some(ui.clone());
                ui
            });
            ui.win.window().present();
            ui
        }
    };
    {
        let get = get.clone();
        app.connect_activate(move |app| {
            get(app);
        });
    }
    app.connect_open(move |app, files, _| {
        let ui = get(app);
        if let Some(file) = files.first() {
            // La ruta tal cual, si es local: en la dirección los espacios van codificados.
            ui.open_uri(&file.path().map_or_else(|| file.uri().to_string(), |p| p.to_string_lossy().into_owned()));
        }
    });
    app.run()
}

fn install_css() {
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(&display, &provider, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 2);
}

pub fn languages() -> Languages {
    let (full, _) = malus_de_common::apps::session_locale_codes();
    Languages::new(if full.is_empty() { "en_US" } else { &full })
}

pub fn lang() -> &'static str {
    if current_language() == Language::Es { "es" } else { "en" }
}

/// Un tamaño, con el separador decimal del país.
pub fn size(bytes: u64) -> String {
    let (locale, _) = malus_de_common::apps::session_locale_codes();
    let point = ["_MX", "_US", "_PR", "_GT", "_HN", "_NI", "_SV", "_PA", "_DO"].iter().any(|c| locale.contains(c));
    text::bytes(bytes, lang() == "es" && !point)
}

/// «Hoy», «Ayer» o «18 dic 2026».
pub fn date(unix: i64) -> String {
    let (Ok(day), Ok(now)) = (glib::DateTime::from_unix_local(unix), glib::DateTime::now_local()) else { return String::new() };
    let days = |d: &glib::DateTime| glib::Date::from_dmy(d.day_of_month() as u8, month(d.month()), d.year() as u16).map_or(0, |d| d.julian() as i64);
    match days(&now) - days(&day) {
        0 => t("store.today").into(),
        1 => t("store.yesterday").into(),
        _ => {
            let name = t("store.months").split(',').nth(day.month() as usize - 1).unwrap_or("");
            tf("store.date", &[("d", &day.day_of_month().to_string()), ("m", name), ("y", &day.year().to_string())])
        }
    }
}

fn month(n: i32) -> glib::DateMonth {
    use glib::DateMonth::*;
    [January, February, March, April, May, June, July, August, September, October, November, December][(n - 1).clamp(0, 11) as usize]
}

/// «Hace 20 horas», «ayer», «hace 2 años».
pub fn ago(unix: i64) -> String {
    use text::Ago::*;
    let (one, many, n) = match text::ago(now_unix(), unix) {
        Now => return t("store.ago_now").into(),
        Days(0) => return t("store.ago_today").into(),
        Days(1) => return t("store.ago_yesterday").into(),
        Days(n) => ("", "store.ago_days", n),
        Hours(n) => ("store.ago_hour", "store.ago_hours", n),
        Months(n) => ("store.ago_month", "store.ago_months", n),
        Years(n) => ("store.ago_year", "store.ago_years", n),
    };
    if n == 1 { t(one).into() } else { tf(many, &[("n", &n.to_string())]) }
}

/// Lo que se le dice al usuario cuando algo falla.
pub fn explain(failure: &Failure) -> String {
    match failure {
        Failure::Cancelled => t("store.fail_cancelled").into(),
        Failure::Denied => t("store.fail_denied").into(),
        Failure::NoNetwork => t("store.fail_network").into(),
        Failure::NoSpace => t("store.fail_space").into(),
        Failure::Outdated => t("store.fail_outdated").into(),
        Failure::Other(text) => text.clone(),
    }
}

/// Las actualizaciones pendientes, agrupadas como se enseñan: cada app, y al final los
/// componentes que comparten y el sistema. `together`: los paquetes no se pueden actualizar por
/// separado, así que van todos con el sistema.
fn group_updates(catalog: &Catalog, installed: &InstalledState, flatpaks: Vec<flatpak::Update>, packages: Vec<system::Package>, together: bool) -> Vec<Pending> {
    let mut out: Vec<Pending> = Vec::new();
    let (mut runtimes, mut runtime_size) = (Vec::new(), 0);
    for u in flatpaks {
        let remote = installed.flatpak.iter().find(|i| i.reference == u.reference).map_or_else(String::new, |i| i.remote.clone());
        let package = Package::Flatpak { remote, system: u.system, reference: u.reference.clone() };
        if !u.app {
            runtimes.push(package);
            runtime_size += u.size;
            continue;
        }
        let app = catalog.get(&u.id).cloned();
        let name = app.as_ref().map(|a| a.info.name.clone()).or_else(|| installed.flatpak.iter().find(|i| i.id == u.id).map(|i| i.name.clone()));
        out.push(Pending {
            key: app.as_ref().map_or(u.id.clone(), |a| a.id().to_string()),
            name: name.unwrap_or(u.id),
            app,
            version: u.version,
            size: u.size,
            packages: vec![package],
        });
    }
    let by_package = catalog.by_package();
    let (mut system, mut system_size) = (Vec::new(), 0);
    for p in packages {
        let package = Package::System { name: p.name.clone() };
        match by_package.get(p.name.as_str()).filter(|_| !together) {
            Some(app) => out.push(Pending {
                key: app.id().to_string(),
                app: Some((*app).clone()),
                name: app.info.name.clone(),
                version: p.version,
                size: p.download,
                packages: vec![package],
            }),
            None => {
                system.push(package);
                system_size += p.download;
            }
        }
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    for (key, title, packages, size) in
        [(RUNTIMES, "store.runtimes", runtimes, runtime_size), (SYSTEM, "store.system_update", system, system_size)]
    {
        if !packages.is_empty() {
            out.push(Pending { key: key.into(), app: None, name: t(title).into(), version: String::new(), size, packages });
        }
    }
    out
}

impl Ui {
    fn build(app: &gtk4::Application) -> UiRc {
        let win = SidebarWindow::new(
            app,
            &SidebarWindowSpec {
                title: t("store.app_name").into(),
                width: WIDTH,
                height: HEIGHT,
                search_placeholder: Some(t("common.search").into()),
                navigation: true,
                search_filters_rows: false,
            },
        );
        win.window().add_css_class("malus-store");
        for (id, icon) in SECTIONS {
            win.add_row(None, id, icon, t(&format!("store.nav_{id}")));
        }
        let (toast, scrim) = (Toast::new(), Scrim::new());
        let (queue, events) = Queue::new();
        let bar = bar::Bar::new(&win);
        let ui = Rc::new(Ui {
            app: app.clone(),
            win,
            toast,
            scrim,
            images: Images::new(),
            data: RefCell::default(),
            ready: Cell::new(false),
            installed: RefCell::default(),
            pending: RefCell::default(),
            system_ready: Cell::new(false),
            queue,
            jobs: RefCell::default(),
            sheet: RefCell::default(),
            buttons: RefCell::default(),
            pages: RefCell::default(),
            prefs: RefCell::new(Prefs::load()),
            chosen: RefCell::default(),
            waiting: RefCell::default(),
            before_search: RefCell::new("discover".into()),
            filters: RefCell::default(),
            syncing: Cell::new(false),
            reviews: RefCell::default(),
            bar,
            refreshing: Cell::new(false),
            built_for: Cell::new(WIDTH - SIDEBAR_WIDTH),
            menu: menu::MenuExport::new(),
            see_all: RefCell::default(),
        });

        // El aviso y el velo van sobre toda la ventana.
        if let Some(content) = ui.win.window().child() {
            ui.win.window().set_child(gtk4::Widget::NONE);
            let overlay = gtk4::Overlay::builder().child(&content).build();
            overlay.add_overlay(ui.toast.widget());
            overlay.add_overlay(ui.scrim.widget());
            ui.win.window().set_child(Some(&overlay));
        }
        ui.win.set_sidebar_footer(&account::sidebar_button(&ui));
        ui.wire(events);
        ui.install_actions();
        ui.update_menu();
        ui.menu.start(app);
        ui.show_loading();
        ui.load();
        #[cfg(feature = "shots")]
        shots::start(&ui);
        ui
    }

    fn wire(self: &Rc<Self>, events: async_channel::Receiver<Event>) {
        {
            let weak = Rc::downgrade(self);
            self.win.connect_selected(move |id| {
                if let Some(ui) = weak.upgrade() {
                    ui.show_page(id);
                }
            });
        }
        search::wire(self);
        self.bar.wire(self);
        {
            let weak = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                while let Ok(event) = events.recv().await {
                    let Some(ui) = weak.upgrade() else { break };
                    ui.on_job(event);
                }
            });
        }
        {
            // Con algo a medias, cerrar solo esconde la ventana.
            let weak = Rc::downgrade(self);
            self.win.window().connect_close_request(move |w| match weak.upgrade() {
                Some(ui) if ui.queue.busy() => {
                    w.set_visible(false);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            });
        }
        {
            // Al cambiar el ancho (maximizar, sobre todo) las imágenes se piden a su nuevo tamaño,
            // cuando la ventana se quede quieta.
            let (weak, turn) = (Rc::downgrade(self), Rc::new(Cell::new(0u32)));
            let resized = move |_: &gtk4::ApplicationWindow| {
                let (weak, turn, mine) = (weak.clone(), turn.clone(), turn.get().wrapping_add(1));
                turn.set(mine);
                glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                    let Some(ui) = weak.upgrade().filter(|_| turn.get() == mine) else { return };
                    let width = ui.content_width();
                    if ui.ready.get() && (width - ui.built_for.replace(width)).abs() > 60 {
                        ui.rebuild_all();
                    }
                });
            };
            let window = self.win.window();
            window.connect_default_width_notify(resized.clone());
            window.connect_maximized_notify(resized.clone());
            window.connect_fullscreened_notify(resized);
        }
        {
            // Los menús cambian con el foco (Edición), las hojas abiertas y la pantalla completa.
            let weak = Rc::downgrade(self);
            let update = move || {
                let weak = weak.clone();
                // Después: al quitar una ventana, GTK aún la tiene en la lista.
                glib::idle_add_local_once(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.update_menu();
                    }
                });
            };
            let watch = {
                let update = update.clone();
                move |w: &gtk4::Window| {
                    let update = update.clone();
                    w.connect_focus_widget_notify(move |_| update());
                }
            };
            watch(self.win.window().upcast_ref());
            self.app.connect_window_added({
                let update = update.clone();
                move |_, w| {
                    watch(w);
                    update();
                }
            });
            self.app.connect_window_removed({
                let update = update.clone();
                move |_, _| update()
            });
            self.win.window().connect_fullscreened_notify(move |_| update());
        }
        {
            let weak = Rc::downgrade(self);
            libadwaita::StyleManager::default().connect_dark_notify(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.images.forget();
                    ui.rebuild_all();
                }
            });
        }
    }

    fn install_actions(self: &Rc<Self>) {
        let add = |name: &str, f: Box<dyn Fn(&UiRc)>| {
            let action = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(ui) = weak.upgrade() {
                    f(&ui);
                }
            });
            self.app.add_action(&action);
        };
        for (id, _) in SECTIONS {
            add(&format!("go-{id}"), Box::new(move |ui| ui.go(id)));
        }
        add("find", Box::new(|ui| {
            if let Some(e) = ui.win.search_entry() {
                e.grab_focus();
            }
        }));
        add("back", Box::new(|ui| ui.win.back()));
        add("refresh", Box::new(|ui| ui.refresh(true)));
        add("see-all", Box::new(|ui| {
            if let Some(route) = ui.see_all_route() {
                ui.go(&route);
            }
        }));
        add("update-all", Box::new(|ui| ui.update_all()));
        add("account", Box::new(|ui| account::open(ui, account::Start::Account)));
        add("settings", Box::new(|ui| account::open(ui, account::Start::Settings)));
        add("sources", Box::new(|ui| account::open(ui, account::Start::Sources)));
        add("add-source", Box::new(|ui| account::open(ui, account::Start::Add(String::new()))));
        add("close", Box::new(|ui| ui.win.window().close()));
        add("minimize", Box::new(|ui| ui.win.window().minimize()));
        add("maximize", Box::new(|ui| {
            let w = ui.win.window();
            if w.is_maximized() { w.unmaximize() } else { w.maximize() }
        }));
        add("fullscreen", Box::new(|ui| {
            let w = ui.win.window();
            if w.is_fullscreen() { w.unfullscreen() } else { w.fullscreen() }
        }));
        add("bring-front", Box::new(|ui| ui.win.window().present()));
        add("hide", Box::new(|_| tell_compositor(IpcMessage::HideActiveWindow)));
        add("hide-others", Box::new(|_| tell_compositor(IpcMessage::HideOtherWindows)));
        for (name, to) in menu::PLACES {
            add(name, Box::new(move |_| tell_compositor(IpcMessage::PlaceActiveWindow { to })));
        }
        // Edición: se reenvía al campo de texto con el foco (Ctrl+… ya lo maneja el propio campo).
        for (name, target) in menu::EDIT {
            add(name, Box::new(move |ui| {
                if let Some(w) = ui.text_focus() {
                    let _ = w.activate_action(target, None);
                }
            }));
        }
        add("about", Box::new(|ui| {
            let app = t("store.app_name");
            malus_de_ui::about::show(
                ui.win.window().upcast_ref(),
                &malus_de_ui::about::About {
                    app_id: APP_ID,
                    title: &tf("store.menu_about", &[("app", app)]),
                    name: app,
                    version: &tf("store.about_version", &[("version", env!("CARGO_PKG_VERSION"))]),
                    copyright: t("store.about_copyright"),
                    logo: include_str!("../../../../data/icons/store-logo.svg"),
                },
            );
        }));
        add("help", Box::new(|ui| {
            account::guide(ui, &tf("store.menu_help_app", &[("app", t("store.app_name"))]), &["help_find", "help_install", "help_updates", "help_sources", "help_remove"]);
        }));
        add("privacy", Box::new(|ui| {
            account::guide(ui, &tf("store.menu_privacy", &[("app", t("store.app_name"))]), &["privacy_account", "privacy_network", "privacy_reviews", "privacy_local", "privacy_apps"]);
        }));
        for (action, keys) in [
            ("find", &["f"][..]),
            ("refresh", &["r"]),
            ("back", &["bracketleft"]),
            ("see-all", &["<Shift>s"]),
            ("quit", &["q"]),
            ("close", &["w"]),
            ("settings", &["comma"]),
            ("account", &["0"]),
            ("maximize", &["<Shift>Return"]),
            ("help", &["question", "<Shift>question"]),
        ] {
            self.set_keys(action, keys);
        }
        for (i, (id, _)) in SECTIONS.iter().enumerate() {
            self.set_keys(&format!("go-{id}"), &[&(i + 1).to_string()]);
        }
        self.app.set_accels_for_action("app.fullscreen", &["<Control><Super>f", "F11"]);
    }

    /// El atajo, con ⌘ y con Ctrl: el compositor traduce uno en otro según el modo de teclado.
    fn set_keys(&self, action: &str, keys: &[&str]) {
        let all: Vec<String> = keys.iter().flat_map(|k| [format!("<Ctrl>{k}"), format!("<Super>{k}")]).collect();
        self.app.set_accels_for_action(&format!("app.{action}"), &all.iter().map(String::as_str).collect::<Vec<_>>());
    }

    // ---- Menús ----

    /// La ventana que está encima: la última hoja abierta o la principal.
    fn sheet_on_top(&self) -> Option<gtk4::Window> {
        self.app.windows().into_iter().find(|w| w.is_visible() && w.is_modal())
    }

    /// El campo de texto con el foco, aunque lo tenga la barra mientras se elige en el menú.
    fn text_focus(&self) -> Option<gtk4::Widget> {
        let window = self.sheet_on_top().unwrap_or_else(|| self.win.window().clone().upcast());
        let w = gtk4::prelude::GtkWindowExt::focus(&window)?;
        (w.is::<gtk4::Text>() || w.is::<gtk4::TextView>()).then_some(w)
    }

    /// A dónde lleva «Ver todo»: el de la primera sección cuyo título se ve.
    fn see_all_route(&self) -> Option<String> {
        let current = self.win.current()?;
        let scroller = self.pages.borrow().iter().find(|p| p.id == current).map(|p| p.scroller.clone())?;
        let mut list = self.see_all.borrow_mut();
        list.retain(|(w, _)| w.upgrade().is_some());
        let here: Vec<_> = list.iter().filter_map(|(w, route)| w.upgrade().filter(|w| w.is_ancestor(&scroller)).map(|w| (w, route))).collect();
        let seen = here.iter().find(|(w, _)| w.compute_point(&scroller, &gtk4::graphene::Point::new(0.0, w.height() as f32)).is_some_and(|p| p.y() > TOOLBAR));
        seen.or(here.last()).map(|(_, route)| route.to_string())
    }

    /// Activa o desactiva cada acción según lo que se puede hacer ahora, y avisa a la barra.
    fn update_menu(&self) {
        let sheet = self.sheet_on_top().is_some();
        let fullscreen = self.win.window().is_fullscreen();
        let (text, ready) = (self.text_focus().is_some(), self.ready.get());
        let pending = self.pending.borrow().iter().flatten().any(|p| p.key != SYSTEM);
        let mut states: Vec<(String, bool)> = SECTIONS.iter().map(|(id, _)| (format!("go-{id}"), !sheet && ready)).collect();
        let mut set = |name: &str, on: bool| states.push((name.to_string(), on));
        set("back", !sheet && ready && self.win.can_go_back());
        set("see-all", !sheet && self.see_all_route().is_some());
        set("update-all", !sheet && pending);
        for name in ["refresh", "find", "settings", "account", "sources", "add-source", "help", "privacy"] {
            set(name, !sheet);
        }
        for (name, _) in menu::EDIT {
            set(name, text);
        }
        for (name, _) in menu::PLACES {
            set(name, !fullscreen);
        }
        let mut disabled = std::collections::HashSet::new();
        for (name, on) in states {
            if let Some(a) = self.app.lookup_action(&name).and_downcast::<gio::SimpleAction>() {
                a.set_enabled(on);
            }
            if !on {
                disabled.insert(name);
            }
        }
        self.menu.set_state(menu::MenuState { disabled, fullscreen });
    }

    // ---- Carga ----

    /// Lee lo que hay en el equipo, enseña la primera página y después busca novedades.
    fn load(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let langs = languages();
            let catalog = gio::spawn_blocking(move || Catalog::load(&langs));
            let charts = gio::spawn_blocking(charts::load);
            let installed = gio::spawn_blocking(InstalledState::read);
            let catalog = catalog.await.unwrap_or_default();
            let installed = installed.await.unwrap_or_default();
            let charts = charts.await.unwrap_or_default();
            {
                let Some(ui) = weak.upgrade() else { return };
                *ui.installed.borrow_mut() = installed;
                let first = !catalog.is_empty();
                *ui.data.borrow_mut() = Data { catalog: Arc::new(catalog), charts: Arc::new(charts), ..Data::default() };
                if first {
                    ui.start();
                }
                ui.refresh(false);
            }
            let ratings = gio::spawn_blocking(reviews::ratings).await.unwrap_or_default();
            if let Some(ui) = weak.upgrade() {
                ui.data.borrow_mut().ratings = Arc::new(ratings);
                // Lo que ya se ve las lleva.
                if let Some(id) = ui.win.current().filter(|id| ui.ready.get() && (id.starts_with("app:") || id.starts_with("search:"))) {
                    ui.rebuild(&id);
                }
            }
        });
    }

    /// Hay catálogo: a la página que toque.
    fn start(self: &Rc<Self>) {
        if self.ready.replace(true) {
            return;
        }
        let to = self.waiting.borrow_mut().take().unwrap_or_else(|| "discover".into());
        self.go(&to);
    }

    /// Trae de la red los catálogos y las actualizaciones. `force`: aunque sean de hoy.
    pub fn refresh(self: &Rc<Self>, force: bool) {
        if self.refreshing.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // Los dos a la vez, y se enseña el primero que llegue.
            let own = gio::spawn_blocking(move || catalog::refresh_system(force));
            let flatpak = gio::spawn_blocking(move || catalog::refresh_flatpak(force));
            // Con `force` puede haberse quitado un origen: se relee aunque no haya nada nuevo.
            for (part, always) in [(flatpak, force), (own, false)] {
                let changed = part.await.unwrap_or(false);
                if !changed && !always && weak.upgrade().is_none_or(|ui| ui.ready.get()) {
                    continue;
                }
                let langs = languages();
                if let Ok(catalog) = gio::spawn_blocking(move || Catalog::load(&langs)).await {
                    let Some(ui) = weak.upgrade() else { return };
                    ui.set_catalog(Arc::new(catalog));
                }
            }
            // Lo de los repositorios sin catálogo tarda más: llega después.
            let Some(base) = weak.upgrade().map(|ui| ui.data.borrow().catalog.clone()) else { return };
            let full = gio::spawn_blocking(move || {
                let loose = catalog::loose_packages();
                let mut full = (*base).clone();
                full.add_packages(&loose);
                Arc::new(full)
            });
            let full = full.await;
            let Some(ui) = weak.upgrade() else { return };
            if let Ok(full) = full {
                ui.set_catalog(full);
            }
            ui.refreshing.set(false);
            if !ui.ready.get() {
                ui.show_offline();
            }
            ui.check_installed(true);
        });
    }

    /// Catálogo nuevo: las páginas guardadas se rehacen al volver a ellas, y la que se ve se queda.
    fn set_catalog(self: &Rc<Self>, catalog: Arc<Catalog>) {
        if catalog.is_empty() {
            return;
        }
        self.data.borrow_mut().catalog = catalog;
        let current = self.win.current();
        let old: Vec<String> = self.pages.borrow().iter().map(|p| p.id.clone()).filter(|id| Some(id) != current.as_ref()).collect();
        for id in old {
            self.drop_page(&id);
        }
        self.start();
    }

    /// Vuelve a mirar qué hay instalado y, si `updates`, qué se puede actualizar.
    pub fn check_installed(self: &Rc<Self>, updates: bool) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let installed = gio::spawn_blocking(InstalledState::read).await.unwrap_or_default();
            {
                let Some(ui) = weak.upgrade() else { return };
                *ui.installed.borrow_mut() = installed.clone();
                malus_de_common::apps::invalidate_icon_path_cache();
                ui.refresh_buttons(None);
                ui.rebuild_if_seen("installed");
            }
            if !updates {
                return;
            }
            let flatpaks = gio::spawn_blocking(flatpak::updates);
            let packages = gio::spawn_blocking(system::updates);
            let (flatpaks, packages) = (flatpaks.await.unwrap_or_default(), packages.await.unwrap_or_default());
            let Some(ui) = weak.upgrade() else { return };
            let catalog = ui.data.borrow().catalog.clone();
            *ui.pending.borrow_mut() = Some(group_updates(&catalog, &installed, flatpaks, packages, system::updates_all_at_once()));
            ui.refresh_badge();
            ui.refresh_buttons(None);
            ui.rebuild_if_seen("updates");
        });
    }

    fn refresh_badge(&self) {
        let n = self.pending.borrow().as_ref().map_or(0, Vec::len);
        self.win.set_row_badge("updates", (n > 0).then(|| n.to_string()).as_deref());
        self.update_menu();
    }

    // ---- Páginas ----

    /// Ancho del contenido, a la derecha de la barra lateral.
    pub fn content_width(&self) -> i32 {
        let w = self.win.window().width();
        (if w > 0 { w } else { WIDTH }) - SIDEBAR_WIDTH
    }

    pub fn go(&self, id: &str) {
        if self.ready.get() {
            self.win.select(id);
        } else {
            *self.waiting.borrow_mut() = Some(id.to_string());
        }
    }

    fn show_page(self: &Rc<Self>, id: &str) {
        if let Some(query) = id.strip_prefix("search:") {
            // El campo dice lo que se ve, también al volver atrás.
            if let Some(entry) = self.win.search_entry().filter(|e| e.text().trim() != query) {
                // Al cambiar el texto pasa por vacío, que sería dejar de buscar.
                self.syncing.set(true);
                entry.set_text(query);
                entry.set_position(-1);
                self.syncing.set(false);
            }
        } else if !id.contains(':') {
            *self.before_search.borrow_mut() = id.into();
        }
        if !self.pages.borrow().iter().any(|p| p.id == id) {
            let (title, body) = pages::build(self, id);
            self.add_page(id, title, &body);
        }
        self.win.stack().set_visible_child_name(id);
        self.sync_title();
        self.update_menu();
        // Las más antiguas, fuera.
        let extra = self.pages.borrow().len().saturating_sub(MAX_PAGES);
        let old: Vec<String> = self.pages.borrow().iter().map(|p| p.id.clone()).filter(|p| p != id).take(extra).collect();
        for id in old {
            self.drop_page(&id);
        }
    }

    fn add_page(self: &Rc<Self>, id: &str, title: String, body: &gtk4::Box) {
        let scroller = SidebarWindow::scrolled_page(body);
        self.win.add_page(id, &scroller);
        scroller.set_hscrollbar_policy(gtk4::PolicyType::Never);
        let weak = Rc::downgrade(self);
        scroller.vadjustment().connect_value_changed(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.sync_title();
            }
        });
        self.pages.borrow_mut().push(Page { id: id.into(), title, scroller });
    }

    /// El título de la barra solo aparece cuando el grande ya no se ve.
    fn sync_title(self: &Rc<Self>) {
        let current = self.win.current().unwrap_or_default();
        let (title, scrolled) = {
            let pages = self.pages.borrow();
            let page = pages.iter().find(|p| p.id == current);
            page.map_or_else(Default::default, |p| (p.title.clone(), p.scroller.vadjustment().value()))
        };
        let app = current.strip_prefix("app:").and_then(|id| self.data.borrow().catalog.get(id).cloned());
        self.win.set_title(if app.is_none() && scrolled > 44.0 { &title } else { "" });
        self.bar.show(self, app, scrolled > 104.0);
    }

    fn drop_page(&self, id: &str) {
        self.win.remove_page(id);
        if self.win.stack().child_by_name(id).is_none() {
            self.pages.borrow_mut().retain(|p| p.id != id);
        }
    }

    /// Rehace una página sin perder por dónde iba.
    pub fn rebuild(self: &Rc<Self>, id: &str) {
        let Some(at) = self.pages.borrow().iter().find(|p| p.id == id).map(|p| p.scroller.clone()) else { return };
        let (title, body) = pages::build(self, id);
        if let Some(viewport) = at.child().and_downcast::<gtk4::Viewport>() {
            if let Some(old) = viewport.child() {
                body.set_margin_top(old.margin_top());
            }
            viewport.set_child(Some(&body));
        }
        if let Some(page) = self.pages.borrow_mut().iter_mut().find(|p| p.id == id) {
            page.title = title;
        }
        self.sync_title();
        self.update_menu();
    }

    /// [`Self::rebuild`] si es la que se ve; si no, se hará de nuevo al ir a ella.
    pub fn rebuild_if_seen(self: &Rc<Self>, id: &str) {
        if self.win.current().as_deref() == Some(id) {
            self.rebuild(id);
        } else {
            self.drop_page(id);
        }
    }

    fn rebuild_all(self: &Rc<Self>) {
        let current = self.win.current();
        let ids: Vec<String> = self.pages.borrow().iter().map(|p| p.id.clone()).collect();
        for id in ids {
            if Some(&id) == current.as_ref() {
                self.rebuild(&id);
            } else {
                self.drop_page(&id);
            }
        }
    }

    fn show_loading(&self) {
        let spinner = gtk4::Spinner::builder().spinning(true).width_request(28).height_request(28).build();
        let label = gtk4::Label::builder().label(t("store.loading")).css_classes(["store-note"]).build();
        self.show_status(&[spinner.upcast(), label.upcast()]);
    }

    fn show_offline(self: &Rc<Self>) {
        let title = gtk4::Label::builder().label(t("store.offline_title")).css_classes(["store-status-title"]).build();
        let body = gtk4::Label::builder().label(t("store.offline_body")).css_classes(["store-note"]).wrap(true).max_width_chars(46).justify(gtk4::Justification::Center).build();
        let (pill, button) = malus_de_ui::button::pill(t("store.retry"), malus_de_ui::surface::Pill::Get);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.show_loading();
                ui.refresh(true);
            }
        });
        self.show_status(&[title.upcast(), body.upcast(), pill.upcast()]);
    }

    /// Un aviso en mitad de la ventana, mientras no hay páginas.
    fn show_status(&self, children: &[gtk4::Widget]) {
        let stack = self.win.stack();
        if let Some(old) = stack.child_by_name("·status") {
            stack.remove(&old);
        }
        let page = gtk4::Box::builder().orientation(gtk4::Orientation::Vertical).spacing(12).halign(gtk4::Align::Center).valign(gtk4::Align::Center).build();
        for child in children {
            page.append(child);
        }
        self.win.add_page("·status", &page);
        stack.set_visible_child_name("·status");
    }

    // ---- Apps ----

    /// Cómo se instalaría: como ya está, como se eligió en su ficha o como diga la preferencia.
    pub fn offer<'a>(&self, app: &'a App) -> &'a Offer {
        if let Some(offer) = self.installed.borrow().offer(app) {
            return offer;
        }
        if let Some(offer) = self.chosen.borrow().get(app.id()).and_then(|i| app.offers.get(*i)) {
            return offer;
        }
        let flatpak = match self.prefs.borrow().prefer.as_str() {
            "flatpak" => true,
            "rpm" => false,
            _ => flatpak::available(),
        };
        app.offers.iter().find(|o| matches!(o.package, Package::Flatpak { .. }) == flatpak).unwrap_or(&app.offers[0])
    }

    /// Las calificaciones de una app, con las de sus otros identificadores.
    pub fn rating(&self, app: &App) -> reviews::Rating {
        let ratings = self.data.borrow().ratings.clone();
        let mut sum = reviews::Rating::default();
        for id in std::iter::once(&app.info.id).chain(&app.info.aliases) {
            if let Some(r) = ratings.get(id) {
                sum.add(*r);
            }
        }
        sum
    }

    pub fn is_installed(&self, app: &App) -> bool {
        self.installed.borrow().offer(app).is_some()
    }

    pub fn app_state(&self, app: &App) -> AppState {
        match self.jobs.borrow().get(app.id()) {
            Some(Status::Waiting) => return AppState::Busy(Step::Asking),
            Some(Status::Running(step)) => return AppState::Busy(*step),
            _ => {}
        }
        if self.sheet.borrow().as_ref().is_some_and(|s| s.key == app.id()) {
            return AppState::Busy(Step::Asking);
        }
        if !self.is_installed(app) {
            AppState::Get
        } else if self.pending.borrow().iter().flatten().any(|p| p.key == app.id()) {
            AppState::Update
        } else if app.info.is_addon() || desktop_file(app).is_none() {
            AppState::Installed
        } else {
            AppState::Open
        }
    }

    /// La versión de una captura que conviene a ese ancho en esta pantalla.
    pub fn shot_for<'a>(&self, shot: &'a Screenshot, width: i32) -> Option<&'a Image> {
        shot.at_least((width * self.win.window().scale_factor()) as u32)
    }

    /// Lo que hace el botón de la app.
    pub fn primary_action(self: &Rc<Self>, app: &Arc<App>) {
        match self.app_state(app) {
            AppState::Get => {
                let offer = self.offer(app).clone();
                install::confirm(self, app, &offer);
            }
            AppState::Update => self.update(app.id()),
            AppState::Open => {
                if let Some(Err(e)) = desktop_file(app).map(|f| malus_de_common::apps::spawn_desktop_entry_path(&f)) {
                    self.toast.show(&e);
                }
            }
            AppState::Installed | AppState::Busy(_) => {}
        }
    }

    /// Sin Flatpak no se puede instalar nada de Flathub: se pide permiso para ponerlo antes.
    pub fn offer_flatpak(self: &Rc<Self>, job: Job) {
        let queue = self.queue.clone();
        account::ask(self, t("store.need_flatpak_title"), &tf("store.need_flatpak_body", &[("distro", system::distribution())]), t("store.need_flatpak_ok"), move || queue.push(job));
    }

    pub fn update(self: &Rc<Self>, key: &str) {
        let packages = self.pending.borrow().iter().flatten().find(|p| p.key == key).map(|p| p.packages.clone());
        if let Some(packages) = packages {
            let action = if key == SYSTEM { Action::UpdateSystem } else { Action::Update(packages) };
            self.queue.push(Job { keys: vec![key.into()], action });
        }
    }

    /// Todas las apps: los paquetes en una sola orden, para que la contraseña se pida una vez, y
    /// los Flatpak de uno en uno. El sistema va aparte, porque se instala al reiniciar.
    pub fn update_all(self: &Rc<Self>) {
        let pending: Vec<Pending> = self.pending.borrow().iter().flatten().filter(|p| p.key != SYSTEM).cloned().collect();
        let (packages, flatpaks): (Vec<_>, Vec<_>) = pending.into_iter().partition(|p| matches!(p.packages[0], Package::System { .. }));
        for p in flatpaks {
            self.queue.push(Job { keys: vec![p.key], action: Action::Update(p.packages) });
        }
        if !packages.is_empty() {
            let keys = packages.iter().map(|p| p.key.clone()).collect();
            self.queue.push(Job { keys, action: Action::Update(packages.into_iter().flat_map(|p| p.packages).collect()) });
        }
    }

    pub fn uninstall(self: &Rc<Self>, app: &Arc<App>) {
        if malus_de_common::screen_time::restrictions().no_remove {
            return account::alert(self, &app.info.name, t("screen_time.restricted_remove"));
        }
        let Some(package) = self.installed.borrow().offer(app).map(|o| o.package.clone()) else { return };
        let package = self.installed.borrow().located(&package);
        let key = app.id().to_string();
        let body = match package {
            Package::Flatpak { .. } => t("store.remove_body"),
            Package::System { .. } if system::manager() == Some(system::Manager::Apt) => t("store.remove_body_package"),
            Package::System { .. } => t("store.remove_body_system"),
        };
        let queue = self.queue.clone();
        malus_de_dialogs::show_confirmation(
            &self.app,
            Some(self.win.window().upcast_ref()),
            &tf("store.remove_title", &[("app", &app.info.name)]),
            body,
            t("store.remove"),
            move || queue.push(Job { keys: vec![key], action: Action::Remove { package, delete_data: false } }),
            || {},
        );
    }

    fn on_job(self: &Rc<Self>, event: Event) {
        let Event { job, status } = event;
        if status == Status::Done {
            // El anillo se queda hasta saber cómo quedó todo: así el botón no pasa por «Obtener».
            let weak = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                let installed = gio::spawn_blocking(InstalledState::read).await.unwrap_or_default();
                if let Some(ui) = weak.upgrade() {
                    *ui.installed.borrow_mut() = installed;
                    malus_de_common::apps::invalidate_icon_path_cache();
                    ui.settle(&job, &Status::Done);
                }
            });
            return;
        }
        self.settle(&job, &status);
    }

    fn settle(self: &Rc<Self>, job: &Job, status: &Status) {
        install::on_status(self, job, status);
        {
            let mut jobs = self.jobs.borrow_mut();
            for key in &job.keys {
                match status {
                    Status::Waiting | Status::Running(_) => drop(jobs.insert(key.clone(), status.clone())),
                    Status::Done | Status::Failed(_) => drop(jobs.remove(key)),
                }
            }
        }
        for key in &job.keys {
            self.refresh_buttons(Some(key));
        }
        self.show_progress_in_dock();
        match status {
            Status::Waiting => {
                // Las filas sin ficha enseñan su anillo al rehacer la página.
                if job.keys.iter().any(|k| k == SYSTEM || k == RUNTIMES) {
                    self.rebuild_if_seen("updates");
                }
                return;
            }
            Status::Running(_) => return,
            Status::Failed(Failure::Cancelled) => {}
            Status::Failed(f) => {
                let name = self.name_of(&job.keys[0]);
                account::alert(self, &tf("store.failed_title", &[("app", &name)]), &explain(f));
            }
            Status::Done => self.finished(job),
        }
        self.rebuild_if_seen("updates");
        if !self.queue.busy() && !self.win.window().is_visible() {
            self.win.window().destroy();
            self.app.quit();
        }
    }

    fn finished(self: &Rc<Self>, job: &Job) {
        let done = |key: &str| {
            let mut pending = self.pending.borrow_mut();
            let list = pending.get_or_insert_default();
            list.iter().position(|p| p.key == key).map(|i| list.remove(i))
        };
        match &job.action {
            Action::Install(_) | Action::InstallFrom(_) | Action::Update(_) => {
                for key in &job.keys {
                    let update = done(key);
                    if key == RUNTIMES {
                        continue;
                    }
                    let app = self.data.borrow().catalog.get(key).cloned();
                    let version = update.map(|p| p.version).or_else(|| app.as_ref().map(|a| self.offer(a).version.clone()));
                    history::record(history::Entry { id: key.clone(), name: self.name_of(key), version: version.unwrap_or_default(), when: now_unix() });
                }
                if !matches!(job.action, Action::Update(_)) {
                    self.toast.show(&tf("store.installed_toast", &[("app", &self.name_of(&job.keys[0]))]));
                }
            }
            Action::Remove { .. } => {
                for key in &job.keys {
                    done(key);
                    history::forget(key);
                }
                self.toast.show(&tf("store.removed_toast", &[("app", &self.name_of(&job.keys[0]))]));
            }
            Action::UpdateSystem if system::updates_on_reboot() => self.system_ready.set(true),
            Action::UpdateSystem => {
                done(SYSTEM);
                self.toast.show(t("store.system_updated"));
                // Con el sistema se habrán actualizado también apps.
                self.check_installed(true);
            }
        }
        self.refresh_badge();
        self.refresh_buttons(None);
        self.rebuild_if_seen("installed");
        // La ficha se rehace cuando su botón ya ha pasado de anillo a «Abrir».
        let (weak, keys) = (Rc::downgrade(self), job.keys.clone());
        glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
            let Some(ui) = weak.upgrade() else { return };
            for key in &keys {
                ui.rebuild_if_seen(&format!("app:{key}"));
            }
        });
    }

    fn name_of(&self, key: &str) -> String {
        match key {
            SYSTEM => t("store.system_update").into(),
            RUNTIMES => t("store.runtimes").into(),
            _ => self.data.borrow().catalog.get(key).map_or_else(|| key.to_string(), |a| a.info.name.clone()),
        }
    }

    /// Pone al día los botones de una app, o todos, y olvida los que ya no están.
    fn refresh_buttons(&self, key: Option<&str>) {
        self.buttons.borrow_mut().retain(|(_, b)| b.strong_count() > 0);
        let list: Vec<Rc<GetButton>> =
            self.buttons.borrow().iter().filter(|(k, _)| key.is_none_or(|key| key == k)).filter_map(|(_, b)| b.upgrade()).collect();
        for b in list {
            b.refresh();
        }
    }

    /// El avance del conjunto sobre el icono del Dock.
    fn show_progress_in_dock(&self) {
        let jobs = self.jobs.borrow();
        let running: Vec<f64> = jobs.values().map(|s| if let Status::Running(step) = s { step.fraction().unwrap_or(0.0) } else { 0.0 }).collect();
        let progress = if running.is_empty() { 0.0 } else { running.iter().sum::<f64>() / running.len() as f64 };
        let Some(bus) = self.app.dbus_connection() else { return };
        let props = glib::VariantDict::new(None);
        props.insert("progress", progress);
        props.insert("progress-visible", !running.is_empty());
        let args = glib::Variant::tuple_from_iter([format!("application://{APP_ID}.desktop").to_variant(), props.end()]);
        let _ = bus.emit_signal(None, "/dev/malus/Store", "com.canonical.Unity.LauncherEntry", "Update", Some(&args));
    }

    // ---- De fuera ----

    /// Un `.flatpakrepo` o `.repo` (origen), un `.flatpakref` (app) o `appstream:id`.
    fn open_uri(self: &Rc<Self>, uri: &str) {
        if let Some(id) = uri.strip_prefix("appstream:") {
            let id = store_core::appstream::strip_desktop(id.trim_start_matches('/'));
            self.go(&format!("app:{id}"));
            return;
        }
        account::open(self, account::Start::Add(uri.to_string()));
    }
}

fn tell_compositor(message: IpcMessage) {
    if let Err(e) = malus_de_common::ipc::send_ipc_message(&message) {
        tracing::warn!("El compositor no contesta: {e}");
    }
}

/// El `.desktop` instalado de una app.
fn desktop_file(app: &App) -> Option<std::path::PathBuf> {
    let dirs = malus_de_common::apps::application_dirs();
    app.desktop_ids().iter().filter(|id| !id.contains('/')).find_map(|id| dirs.iter().map(|d| d.join(id)).find(|p| p.is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_are_grouped() {
        let f = |id: &str, app| flatpak::Update { id: id.into(), reference: format!("{id}/x86_64/stable"), version: "2".into(), size: 10, system: false, app };
        let p = |name: &str| system::Package {
            name: name.into(), version: "3".into(), download: 5, installed: 9, repo: "updates".into(),
            url: String::new(), license: String::new(), summary: String::new(),
        };
        let g = group_updates(&Catalog::default(), &InstalledState::default(), vec![f("org.z.App", true), f("org.x.Platform", false), f("org.x.Sdk", false)], vec![p("kernel"), p("glibc")], false);
        assert_eq!(g.iter().map(|p| (p.key.as_str(), p.size, p.packages.len())).collect::<Vec<_>>(), [("org.z.App", 10, 1), (RUNTIMES, 20, 2), (SYSTEM, 10, 2)]);
    }
}

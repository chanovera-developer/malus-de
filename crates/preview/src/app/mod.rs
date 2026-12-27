//! Interfaz de Vista Previa.
//!
//! Un proceso con varias ventanas; cada una lleva una lista de documentos en su barra lateral.
//! Al abrirse sin archivos enseña directamente el panel de abrir, como en macOS.

mod actions;
mod adjust;
mod autofill;
mod canvas;
mod customize;
mod dialogs;
mod inspector;
mod markup;
mod menu;
mod prefs;
mod print;
mod save;
mod share;
mod side;
mod signature;
mod slideshow;
mod thumbs;
mod toolbar;
mod widgets;
mod window;
mod work;

use gtk4::prelude::*;
use gtk4::{gdk, gio};
use malus_de_common::config::DesktopDockConfig;
use malus_de_common::file_chooser::ChooserRequest;
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::IpcMessage;
use preview_core::document::Document;
use preview_core::raster::Raster;
use preview_core::settings::{OpenIn, Settings};
use preview_core::Error;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use window::Win;

pub const APP_ID: &str = "dev.malus.Preview";
const CSS: &str = include_str!("style.css");
const LOGO: &str = include_str!("../../../../data/icons/preview-logo.svg");

pub struct App {
    pub gtk: gtk4::Application,
    pub settings: RefCell<Settings>,
    pub windows: RefCell<Vec<Rc<Win>>>,
    /// La última que tuvo el foco.
    active: RefCell<std::rc::Weak<Win>>,
    menu: menu::MenuExport,
    menu_due: Cell<bool>,
    /// Perfiles de color instalados.
    pub profiles: RefCell<Vec<(String, PathBuf)>>,
    save_due: Cell<bool>,
}

pub type AppRc = Rc<App>;

pub fn run() -> glib::ExitCode {
    let gtk = gtk4::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_OPEN).build();
    let slot: Rc<RefCell<Option<AppRc>>> = Rc::default();
    let get = {
        let slot = slot.clone();
        move |gtk: &gtk4::Application| -> AppRc { slot.borrow_mut().get_or_insert_with(|| App::start(gtk)).clone() }
    };
    let g = get.clone();
    gtk.connect_activate(move |gtk| {
        let app = g(gtk);
        match app.active() {
            // Volver a lanzarla enseña lo que hay; sin ventanas, pregunta qué abrir.
            Some(w) => w.window.present(),
            None => app.ask_open(None),
        }
    });
    gtk.connect_open(move |gtk, files, _| {
        let app = get(gtk);
        app.open(files.iter().filter_map(|f| f.path()).collect(), None);
    });
    gtk.run()
}

impl App {
    fn start(gtk: &gtk4::Application) -> AppRc {
        if let Err(e) = libadwaita::init() {
            tracing::warn!("No se pudo iniciar libadwaita: {e}");
        }
        malus_de_ui::sidebar_window::install_css();
        if let Some(display) = gdk::Display::default() {
            let css = gtk4::CssProvider::new();
            css.load_from_string(CSS);
            gtk4::style_context_add_provider_for_display(&display, &css, gtk4::STYLE_PROVIDER_PRIORITY_USER + 2);
        }
        gtk4::Window::set_default_icon_name(APP_ID);
        let mut settings = Settings::load();
        if settings.author.is_empty() {
            settings.author = glib::real_name().to_string_lossy().into_owned();
        }
        let app = Rc::new(Self {
            gtk: gtk.clone(),
            settings: RefCell::new(settings),
            windows: RefCell::default(),
            active: RefCell::default(),
            menu: menu::MenuExport::default(),
            menu_due: Cell::new(false),
            profiles: RefCell::default(),
            save_due: Cell::new(false),
        });
        app.add_actions();
        let weak = Rc::downgrade(&app);
        app.menu.start(move |a| {
            if let Some(app) = weak.upgrade() {
                menu::activate(&app.gtk, a);
            }
        });
        let weak = Rc::downgrade(&app);
        work::background(preview_core::icc::installed, move |p| {
            if let Some(app) = weak.upgrade() {
                *app.profiles.borrow_mut() = p;
                app.refresh_menu();
            }
        });
        app
    }

    pub fn active(&self) -> Option<Rc<Win>> {
        self.active.borrow().upgrade().or_else(|| self.windows.borrow().last().cloned())
    }

    pub fn set_active(self: &Rc<Self>, w: &Rc<Win>) {
        *self.active.borrow_mut() = Rc::downgrade(w);
        self.refresh_menu();
    }

    /// Cambia las preferencias y las guarda un poco después (varias seguidas, una vez).
    pub fn set(self: &Rc<Self>, f: impl FnOnce(&mut Settings)) {
        f(&mut self.settings.borrow_mut());
        if self.save_due.replace(true) {
            return;
        }
        let app = self.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
            app.save_due.set(false);
            app.settings.borrow().save();
        });
    }

    fn save_now(&self) {
        if self.save_due.replace(false) {
            self.settings.borrow().save();
        }
    }

    // ---- Abrir ----

    /// Panel de abrir. `then` recibe las rutas; sin él, se abren.
    pub fn ask_open(self: &Rc<Self>, parent: Option<&Rc<Win>>) {
        let hold = self.gtk.hold();
        let app = self.clone();
        let win = parent.map(Rc::downgrade);
        let dir = self.settings.borrow().recents.first().and_then(|p| p.parent().map(Path::to_path_buf)).filter(|p| p.is_dir());
        let req = open_request(t("preview.open_title")).multiple(true).folder(dir);
        malus_de_ui::file_chooser::choose(parent.map(|w| w.window.upcast_ref()), req, move |paths| {
            if !paths.is_empty() {
                app.open(paths, win.and_then(|w| w.upgrade()));
            }
            drop(hold);
        });
    }

    /// Abre archivos según la preferencia: juntos en una ventana o cada uno en la suya.
    pub fn open(self: &Rc<Self>, paths: Vec<PathBuf>, into: Option<Rc<Win>>) {
        let apart = self.settings.borrow().open_in == OpenIn::OwnWindow && into.is_none();
        let mut fresh = Vec::new();
        for p in paths {
            let p = std::path::absolute(&p).unwrap_or(p);
            // Lo que ya está abierto se enseña en vez de abrirse otra vez.
            let there = self.windows.borrow().iter().find_map(|w| Some((w.clone(), w.document_at(&p)?)));
            match there {
                Some((w, id)) => {
                    w.window.present();
                    w.show_document(id, None);
                }
                None => fresh.push(p),
            }
        }
        if fresh.is_empty() {
            return;
        }
        let into = into.or_else(|| if apart { None } else { self.window_for_tabs() });
        let target: Rc<RefCell<Option<Rc<Win>>>> = Rc::new(RefCell::new(into));
        let hold = Rc::new(self.gtk.hold());
        let waiting = Rc::new(Cell::new(fresh.len()));
        let failed: Rc<RefCell<Vec<(PathBuf, String)>>> = Rc::default();
        // Se leen a la vez, pero entran en el orden en que se pidieron.
        let slots: Rc<RefCell<Vec<Option<Document>>>> = Rc::new(RefCell::new(fresh.iter().map(|_| None).collect()));
        for (i, path) in fresh.into_iter().enumerate() {
            let (app, target, slots, waiting, failed, hold) = (self.clone(), target.clone(), slots.clone(), waiting.clone(), failed.clone(), hold.clone());
            let done = Rc::new(move |r: Option<preview_core::Result<Document>>, path: PathBuf| {
                let _ = &hold;
                match r {
                    Some(Ok(d)) => slots.borrow_mut()[i] = Some(d),
                    Some(Err(e)) => failed.borrow_mut().push((path, message(&e))),
                    None => {}
                }
                waiting.set(waiting.get() - 1);
                if waiting.get() > 0 {
                    return;
                }
                let docs: Vec<Document> = slots.borrow_mut().iter_mut().filter_map(Option::take).collect();
                app.set(|s| docs.iter().rev().filter_map(|d| d.path.as_ref()).for_each(|p| s.add_recent(p)));
                if apart {
                    for d in docs {
                        Win::new(&app).add_documents(vec![d]);
                    }
                } else if !docs.is_empty() {
                    let w = target.borrow_mut().take().unwrap_or_else(|| Win::new(&app));
                    w.add_documents(docs);
                    w.window.present();
                }
                let failed = failed.take();
                if !failed.is_empty() {
                    app.explain(&failed);
                }
                app.refresh_menu();
            });
            self.read(path, None, done);
        }
    }

    /// La ventana activa, si en «Escritorio y Dock» se eligió abrir los documentos en ella.
    fn window_for_tabs(&self) -> Option<Rc<Win>> {
        self.active().filter(|w| DesktopDockConfig::load().opens_in_tab(w.window.is_fullscreen()))
    }

    fn read(self: &Rc<Self>, path: PathBuf, password: Option<String>, done: Rc<dyn Fn(Option<preview_core::Result<Document>>, PathBuf)>) {
        let app = self.clone();
        let (p, had) = (path.clone(), password.is_some());
        work::background(
            move || Document::open(&p, password.as_deref()),
            move |r| match r {
                Err(Error::Password) => {
                    let name = file_name(&path);
                    let d = done.clone();
                    let again = app.clone();
                    dialogs::password(app.active().as_ref(), &app, &name, had, move |p| match p {
                        Some(p) => again.read(path.clone(), Some(p), d.clone()),
                        None => d(None, path.clone()),
                    });
                }
                r => done(Some(r), path),
            },
        );
    }

    /// Lee páginas de unos archivos para meterlas en un documento.
    pub fn read_all(self: &Rc<Self>, paths: Vec<PathBuf>, then: impl Fn(Vec<Document>) + 'static) {
        let n = paths.len();
        let slots: Rc<RefCell<Vec<Option<Document>>>> = Rc::new(RefCell::new((0..n).map(|_| None).collect()));
        let (waiting, failed) = (Rc::new(Cell::new(n)), Rc::new(RefCell::new(Vec::new())));
        let then = Rc::new(then);
        for (i, p) in paths.into_iter().enumerate() {
            let (app, slots, waiting, failed, then) = (self.clone(), slots.clone(), waiting.clone(), failed.clone(), then.clone());
            self.read(
                p,
                None,
                Rc::new(move |r, path| {
                    match r {
                        Some(Ok(d)) => slots.borrow_mut()[i] = Some(d),
                        Some(Err(e)) => failed.borrow_mut().push((path, message(&e))),
                        None => {}
                    }
                    waiting.set(waiting.get() - 1);
                    if waiting.get() == 0 {
                        let docs: Vec<Document> = slots.borrow_mut().iter_mut().filter_map(Option::take).collect();
                        if !docs.is_empty() {
                            then(docs);
                        }
                        let f = failed.take();
                        if !f.is_empty() {
                            app.explain(&f);
                        }
                    }
                }),
            );
        }
    }

    fn explain(self: &Rc<Self>, failed: &[(PathBuf, String)]) {
        let (title, body) = match failed {
            [(p, why)] => (tf("preview.open_failed", &[("name", &file_name(p))]), why.clone()),
            many => (
                tf("preview.open_failed_many", &[("n", &many.len().to_string())]),
                many.iter().take(6).map(|(p, w)| format!("{}: {w}", file_name(p))).collect::<Vec<_>>().join("\n"),
            ),
        };
        dialogs::alert(self.active().as_ref(), self, &title, &body);
    }

    pub fn open_image(self: &Rc<Self>, img: Raster, title: &str) {
        Win::new(self).add_documents(vec![Document::from_image(img, title)]);
    }

    /// Nueva ventana con lo que haya en el portapapeles.
    fn from_clipboard(self: &Rc<Self>) {
        let Some(display) = gdk::Display::default() else { return };
        let app = self.clone();
        let hold = self.gtk.hold();
        glib::spawn_future_local(async move {
            let clip = display.clipboard();
            if let Ok(v) = clip.read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT).await {
                let paths: Vec<PathBuf> = v.get::<gdk::FileList>().map(|l| l.files().iter().filter_map(|f| f.path()).collect()).unwrap_or_default();
                if !paths.is_empty() {
                    app.open(paths, None);
                    return;
                }
            }
            match clip.read_texture_future().await {
                Ok(Some(tex)) => app.open_image(widgets::raster_of(&tex), t("preview.untitled")),
                _ => dialogs::alert(app.active().as_ref(), &app, t("preview.clipboard_empty"), t("preview.clipboard_empty_body")),
            }
            drop(hold);
        });
    }

    /// Captura con la herramienta de Malus y abre el resultado.
    fn capture(self: &Rc<Self>, mode: &'static str) {
        let app = self.clone();
        let hold = self.gtk.hold();
        // La herramienta le pone el nombre que quiere: en una carpeta vacía solo puede ser ese.
        let dir = glib::user_cache_dir().join("malus-de").join(format!("captura-{}", glib::real_time()));
        let _ = std::fs::create_dir_all(&dir);
        // La ventana de Vista Previa no debe salir en su propia captura.
        let shown: Vec<Rc<Win>> = self.windows.borrow().iter().filter(|w| w.window.is_visible()).cloned().collect();
        shown.iter().for_each(|w| w.window.set_visible(false));
        glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            let out = dir.clone();
            work::background(
                move || {
                    let _ = std::process::Command::new(malus_de_common::paths::binary("malus-de-screenshot")).args(["--mode", mode, "--save-dir"]).arg(&out).status();
                    let file = std::fs::read_dir(&out).ok().and_then(|mut d| d.find_map(|f| Some(f.ok()?.path())));
                    let img = file.and_then(|f| std::fs::read(f).ok()).and_then(|d| preview_core::raster::decode_bytes(&d).ok());
                    let _ = std::fs::remove_dir_all(&out);
                    img
                },
                move |img| {
                    shown.iter().for_each(|w| w.window.set_visible(true));
                    if let Some(i) = img {
                        app.open_image(i, t("preview.screenshot_name"));
                    }
                    drop(hold);
                },
            );
        });
    }

    // ---- Acciones ----

    fn add_actions(self: &Rc<Self>) {
        for (name, keys) in menu::shortcuts() {
            self.add_action(&name);
            let mut keys = keys;
            match name.as_str() {
                "zoom-in" => keys.extend(["<Control>equal".into(), "<Super>equal".into(), "<Control>KP_Add".into()]),
                "zoom-out" => keys.push("<Control>KP_Subtract".into()),
                "fullscreen" => keys.push("F11".into()),
                // Sola, sin ⌘: el lienzo la atiende para no robarla a los campos de texto.
                "loupe" => keys.clear(),
                _ => {}
            }
            let k: Vec<&str> = keys.iter().map(String::as_str).collect();
            self.gtk.set_accels_for_action(&format!("app.{name}"), &k);
        }
        actions::EXTRA.iter().for_each(|a| self.add_action(a));
        for i in 0..15 {
            self.add_action(&format!("recent-{i}"));
            self.add_action(&format!("signature-{i}"));
        }
        for i in 0..40 {
            self.add_action(&format!("proof-{i}"));
            self.add_action(&format!("window-{i}"));
        }
    }

    fn add_action(self: &Rc<Self>, name: &str) {
        let a = gio::SimpleAction::new(name, None);
        let app = Rc::downgrade(self);
        let id = name.to_string();
        a.connect_activate(move |_, _| {
            if let Some(app) = app.upgrade() {
                app.run_action(&id);
            }
        });
        self.gtk.add_action(&a);
    }

    pub fn run_action(self: &Rc<Self>, name: &str) {
        let win = self.active();
        let index = |prefix: &str| name.strip_prefix(prefix).and_then(|n| n.parse::<usize>().ok());
        if let Some((_, to)) = menu::PLACES.iter().find(|p| p.0 == name) {
            widgets::tell_compositor(IpcMessage::PlaceActiveWindow { to: *to });
            return;
        }
        match name {
            "about" => self.about(),
            "settings" => prefs::show(self),
            "quit" => self.quit(),
            "hide" => widgets::tell_compositor(IpcMessage::HideActiveWindow),
            "hide-others" => widgets::tell_compositor(IpcMessage::HideOtherWindows),
            "open" => self.ask_open(win.as_ref()),
            "new-clipboard" => self.from_clipboard(),
            "clear-recents" => {
                self.set(|s| s.recents.clear());
                self.refresh_menu();
            }
            "shot-selection" => self.capture("area"),
            "shot-window" => self.capture("window"),
            "shot-screen" => self.capture("full"),
            "bring-front" => self.windows.borrow().iter().for_each(|w| w.window.present()),
            "merge-windows" => self.merge(),
            "help" => {
                if let Some(w) = &win {
                    dialogs::help(w);
                }
            }
            _ if index("recent-").is_some() => {
                let p = self.settings.borrow().recents.get(index("recent-").unwrap_or(0)).cloned();
                if let Some(p) = p {
                    if p.exists() {
                        self.open(vec![p], None);
                    } else {
                        self.explain(&[(p.clone(), t("preview.file_gone").into())]);
                        self.set(|s| s.recents.retain(|r| *r != p));
                        self.refresh_menu();
                    }
                }
            }
            _ if index("window-").is_some() => {
                if let Some(w) = self.windows.borrow().get(index("window-").unwrap_or(0)) {
                    w.window.present();
                }
            }
            _ => {
                if let Some(w) = win {
                    w.run(name);
                }
            }
        }
    }

    /// Todos los documentos, a la ventana de delante.
    fn merge(self: &Rc<Self>) {
        let Some(front) = self.active() else { return };
        let others: Vec<Rc<Win>> = self.windows.borrow().iter().filter(|w| !Rc::ptr_eq(w, &front)).cloned().collect();
        for w in others {
            let docs = w.take_documents();
            front.add_documents(docs);
            w.window.destroy();
        }
    }

    /// Cierra las ventanas una a una; si se cancela en alguna, ahí se queda.
    fn quit(self: &Rc<Self>) {
        let Some(w) = self.windows.borrow().last().cloned() else {
            self.save_now();
            self.gtk.quit();
            return;
        };
        let app = self.clone();
        w.close(move |closed| {
            if closed {
                let app = app.clone();
                glib::idle_add_local_once(move || app.quit());
            }
        });
    }

    fn about(self: &Rc<Self>) {
        let Some(w) = self.active() else { return };
        malus_de_ui::about::show(
            w.window.upcast_ref(),
            &malus_de_ui::about::About {
                app_id: APP_ID,
                title: &tf("preview.menu_about", &[("app", t("preview.app_name"))]),
                name: t("preview.app_name"),
                version: &tf("preview.about_version", &[("v", env!("CARGO_PKG_VERSION"))]),
                copyright: t("preview.about_copyright"),
                logo: LOGO,
            },
        );
    }

    /// Una ventana se cerró del todo.
    pub fn forget(self: &Rc<Self>, w: &Rc<Win>) {
        self.windows.borrow_mut().retain(|o| !Rc::ptr_eq(o, w));
        self.refresh_menu();
        if self.windows.borrow().is_empty() {
            self.save_now();
        }
    }

    /// Recalcula menús y acciones, una vez por vuelta aunque se pida muchas.
    pub fn refresh_menu(self: &Rc<Self>) {
        if self.menu_due.replace(true) {
            return;
        }
        let app = self.clone();
        glib::idle_add_local_once(move || {
            app.menu_due.set(false);
            app.update_menu();
        });
    }

    fn update_menu(&self) {
        let mut s = menu::MenuState::default();
        let mut on = |n: &str, v: bool| {
            if v {
                s.enabled.insert(n.into());
            }
        };
        for a in ["about", "settings", "quit", "hide", "hide-others", "open", "new-clipboard", "shot-selection", "shot-window", "shot-screen", "bring-front", "help"] {
            on(a, true);
        }
        let win = self.active();
        let full = win.as_ref().is_some_and(|w| w.window.is_fullscreen());
        on("clear-recents", !self.settings.borrow().recents.is_empty());
        on("merge-windows", self.windows.borrow().len() > 1);
        menu::PLACES.iter().for_each(|(n, _)| on(n, win.is_some() && !full));
        (0..15).for_each(|i| on(&format!("recent-{i}"), true));
        (0..40).for_each(|i| on(&format!("window-{i}"), true));
        s.fullscreen = full;
        s.recents = self.settings.borrow().recents.iter().map(|p| file_name(p)).collect();
        s.profiles = self.profiles.borrow().iter().take(40).map(|p| p.0.clone()).collect();
        s.windows = self.windows.borrow().iter().map(|w| w.menu_title()).collect();
        s.signatures = self.settings.borrow().signatures.iter().take(15).map(|s| s.name.clone()).collect();
        if let Some(w) = &win {
            w.menu_state(&mut s);
            let front = self.windows.borrow().iter().position(|o| Rc::ptr_eq(o, w));
            s.checked.extend(front.map(|i| format!("window-{i}")));
        }
        for name in self.gtk.list_actions() {
            if let Some(a) = self.gtk.lookup_action(&name).and_downcast::<gio::SimpleAction>() {
                a.set_enabled(s.enabled.contains(name.as_str()));
            }
        }
        self.menu.set_state(s);
    }
}

/// Panel de abrir con el filtro de todo lo que se sabe leer.
pub fn open_request(title: &str) -> ChooserRequest {
    let globs: Vec<String> = preview_core::formats::all_extensions().iter().flat_map(|e| [format!("*.{e}"), format!("*.{}", e.to_uppercase())]).collect();
    let rules: Vec<(u32, &str)> = globs.iter().map(|g| (0, g.as_str())).collect();
    ChooserRequest::open(title).accept_label(t("preview.open_accept")).filter(t("preview.filter_supported"), &rules).filter(t("preview.filter_all"), &[(0, "*")])
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

fn message(e: &Error) -> String {
    match e {
        Error::Unsupported => t("preview.error_unsupported").into(),
        Error::Password => t("preview.error_password").into(),
        Error::Other(m) => m.clone(),
    }
}

#[cfg(test)]
mod tests {
    use malus_de_common::i18n::t;

    /// Toda clave escrita entera en el código, y las de las listas, tiene su texto.
    #[test]
    fn every_text_key_exists() {
        let mut dirs = vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/app")];
        let mut missing = Vec::new();
        while let Some(d) = dirs.pop() {
            for f in std::fs::read_dir(d).unwrap().flatten().map(|f| f.path()) {
                if f.is_dir() {
                    dirs.push(f);
                } else if f.extension().is_some_and(|e| e == "rs") {
                    let s = std::fs::read_to_string(&f).unwrap();
                    for k in s.split('"').filter(|k| k.starts_with("preview.") && k[8..].chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') && k.len() > 8) {
                        if t(k) == k {
                            missing.push(k.to_string());
                        }
                    }
                }
            }
        }
        for (id, _) in super::toolbar::ITEMS {
            let k = format!("preview.tool_{}", id.replace('-', "_"));
            if t(&k) == k {
                missing.push(k);
            }
        }
        assert!(missing.is_empty(), "{missing:?}");
    }
}

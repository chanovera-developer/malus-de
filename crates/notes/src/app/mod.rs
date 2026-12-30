//! Notas: la ventana y lo que hace cada orden.

mod actions;
mod audio;
mod browser;
mod dates;
mod draw;
mod editor;
mod find;
mod format;
mod gallery;
mod io;
mod lock;
mod math;
mod media;
mod menu;
mod menus;
mod prefs;
mod rows;
pub mod settings;
mod sheets;
mod shell;
mod widgets;
mod worker;
mod write;

use editor::{look, NoteView};
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::surface::Pill;
use notes_core::crypto::MasterKey;
use notes_core::doc::{Block, Marks, Paragraph};
use notes_core::library::{Order, Place, DEFAULT_FOLDER};
use notes_core::store::{self, Store};
use notes_core::when;
use rows::{FolderRow, FolderWidgets, ListRow, NoteWidgets};
use shell::Shell;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

pub const APP_ID: &str = "dev.malus.Notes";
const CSS: &str = include_str!("style.css");
/// Sin escribir este rato, se guarda.
const SAVE_AFTER: Duration = Duration::from_millis(500);
/// Filas que se hacen de una vez; el resto, al llegar al final de la lista.
const PAGE: usize = 150;

pub(super) struct SharedApp {
    pub main: Option<UiRc>,
    pub quick: Option<UiRc>,
    store: Option<Rc<RefCell<Store>>>,
    writer: Option<Rc<worker::Writer>>,
    menu: Option<Rc<menu::MenuExport>>,
    actions_installed: bool,
    css_installed: bool,
}

impl Default for SharedApp {
    fn default() -> Self {
        Self {
            main: None,
            quick: None,
            store: None,
            writer: None,
            menu: None,
            actions_installed: false,
            css_installed: false,
        }
    }
}

pub(super) fn active_ui(shared: &Rc<RefCell<SharedApp>>) -> Option<UiRc> {
    let s = shared.borrow();
    if let Some(q) = s.quick.as_ref().filter(|u| u.shell.window.is_active()) {
        return Some(q.clone());
    }
    if let Some(m) = s.main.as_ref().filter(|u| u.shell.window.is_active()) {
        return Some(m.clone());
    }
    s.main.clone().or_else(|| s.quick.clone())
}

pub struct Ui {
    me: Weak<Ui>,
    app: gtk4::Application,
    shared: Rc<RefCell<SharedApp>>,
    shell: Shell,
    store: Rc<RefCell<Store>>,
    writer: Rc<worker::Writer>,
    place: RefCell<Place>,
    note: RefCell<Option<String>>,
    query: RefCell<String>,
    folder_rows: RefCell<Vec<(FolderRow, FolderWidgets)>>,
    list_rows: RefCell<Vec<(ListRow, Option<NoteWidgets>)>>,
    limit: Cell<usize>,
    /// La lista se está rehaciendo: lo que elige no lo ha elegido nadie.
    quiet: Cell<bool>,
    dirty: Cell<bool>,
    save_timer: RefCell<Option<glib::SourceId>>,
    /// La fecha de encima de la nota es la de creación.
    show_created: Cell<bool>,
    copied_style: RefCell<Option<Marks>>,
    menu: Rc<menu::MenuExport>,
    find_bar: Rc<find::FindBar>,
    math_bar: Rc<math::MathBar>,
    draw_bar: Rc<draw::DrawBar>,
    browser: Rc<browser::Browser>,
    gallery: Rc<gallery::Gallery>,
    lock_gate: Rc<lock::LockGate>,
    master_key: RefCell<Option<MasterKey>>,
    bio_key: RefCell<Option<MasterKey>>,
    in_browser: Cell<bool>,
    quick_mode: Cell<bool>,
    history: RefCell<Vec<String>>,
    history_pos: Cell<usize>,
    navigating: Cell<bool>,
}

pub type UiRc = Rc<Ui>;

/// Argumentos de línea de órdenes: `--quick` (nota rápida) y `--open <id>` (desde Canopy o widgets).
fn parse_cli(args: &[String]) -> (bool, Option<String>) {
    let quick = args.iter().any(|a| a == "--quick");
    let open = args.windows(2).find(|w| w[0] == "--open").map(|w| w[1].clone());
    (quick, open)
}

pub fn run() -> glib::ExitCode {
    let app = gtk4::Application::builder()
        .application_id(APP_ID)
        .flags(gtk4::gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    let shared: Rc<RefCell<SharedApp>> = Rc::default();
    let s = shared.clone();
    app.connect_command_line(move |app, cmd| {
        let args: Vec<String> = cmd.arguments().iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let (quick, open) = parse_cli(&args);

        if quick {
            let existing_quick = s.borrow().quick.clone();
            if let Some(ui) = existing_quick {
                if ui.note.borrow().is_none() {
                    ui.open_quick_note();
                }
                ui.shell.window.present();
                ui.shell.view.grab_focus();
                return 0.into();
            }
            if let Some(main) = s.borrow().main.clone() {
                main.save();
                main.flush();
            }
        } else {
            let existing_main = s.borrow().main.clone();
            if let Some(ui) = existing_main {
                if let Some(id) = open.as_deref() {
                    ui.reveal(id);
                }
                ui.shell.window.present();
                return 0.into();
            }
            if let Some(q) = s.borrow().quick.clone() {
                q.save();
                q.flush();
            }
        }

        if !s.borrow().css_installed {
            if let Err(e) = libadwaita::init() {
                tracing::warn!("No se pudo iniciar libadwaita: {e}");
            }
            gtk4::Window::set_default_icon_name(APP_ID);
            install_css();
            s.borrow_mut().css_installed = true;
        }
        let ui = Ui::build(app, &s, quick, open.as_deref());
        {
            let mut slot = s.borrow_mut();
            if quick {
                slot.quick = Some(ui.clone());
            } else {
                slot.main = Some(ui.clone());
            }
        }
        if !s.borrow().actions_installed {
            Ui::install_actions(app, &s);
            s.borrow_mut().actions_installed = true;
        }
        ui.refresh_state();
        ui.shell.window.present();
        if quick {
            ui.shell.view.grab_focus();
        }
        0.into()
    });
    let s = shared.clone();
    app.connect_shutdown(move |_| {
        let (main, quick, writer) = {
            let mut slot = s.borrow_mut();
            (slot.main.take(), slot.quick.take(), slot.writer.take())
        };
        for ui in [quick, main].into_iter().flatten() {
            ui.leave_note();
            ui.flush();
        }
        if let Some(writer) = writer {
            writer.finish();
        }
    });
    app.run()
}

/// El amarillo de Notas en todo lo que use el acento, y el aspecto de la app.
fn install_css() {
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk4::CssProvider::new();
    gtk4::style_context_add_provider_for_display(&display, &provider, gtk4::STYLE_PROVIDER_PRIORITY_USER + 5);
    let style = libadwaita::StyleManager::default();
    let paint = move |dark: bool| {
        let c = look::accent(dark);
        malus_de_common::config::set_accent_override(Some((f64::from(c >> 16 & 255) / 255.0, f64::from(c >> 8 & 255) / 255.0, f64::from(c & 255) / 255.0)));
        provider.load_from_string(&format!(
            "@define-color accent_bg_color #{c:06x};\n@define-color accent_color #{c:06x};\n@define-color accent_fg_color #1d1d1f;\n\
             :root {{ --accent-bg-color: #{c:06x}; --accent-color: #{c:06x}; --accent-fg-color: #1d1d1f; }}\n{CSS}"
        ));
        malus_de_ui::paint::accent_changed();
        look::set(look::Look { dark, zoom: settings::get().text_size });
    };
    paint(style.is_dark());
    style.connect_dark_notify(move |s| paint(s.is_dark()));
}

impl Ui {
    fn build(app: &gtk4::Application, shared: &Rc<RefCell<SharedApp>>, quick: bool, open_id: Option<&str>) -> UiRc {
        let shell = Shell::new(app, quick);
        look::start(&shell.window);
        let (store, writer, menu, failures) = {
            let mut slot = shared.borrow_mut();
            let mut rx = None;
            if slot.store.is_none() {
                let (failed, failures) = async_channel::unbounded();
                let dir = store::default_dir();
                let store = Store::load(dir.clone(), when::now()).unwrap_or_else(|e| {
                    tracing::error!("No se pueden leer las notas de {}: {e}", dir.display());
                    let _ = failed.try_send(e.to_string());
                    Store::empty(dir)
                });
                slot.store = Some(Rc::new(RefCell::new(store)));
                slot.writer = Some(Rc::new(worker::Writer::new(failed)));
                let m = Rc::new(menu::MenuExport::new());
                m.start(app);
                slot.menu = Some(m);
                rx = Some(failures);
            }
            (
                slot.store.clone().unwrap(),
                slot.writer.clone().unwrap(),
                slot.menu.clone().unwrap(),
                rx,
            )
        };
        let saved = settings::get();
        let ui = Rc::new_cyclic(|me| {
            let find_bar = find::FindBar::new(me);
            let math_bar = math::MathBar::new(me);
            let draw_bar = draw::DrawBar::new(me);
            let browser = browser::Browser::new(me);
            let gallery = gallery::Gallery::new(me);
            let lock_gate = lock::LockGate::new(me);
            shell.under_bar.append(find_bar.widget());
            shell.under_bar.append(math_bar.widget());
            shell.editor_overlay.add_overlay(draw_bar.widget());
            shell.editor.add_named(browser.widget(), Some("browser"));
            shell.editor.add_named(gallery.widget(), Some("gallery"));
            shell.editor.add_named(lock_gate.widget(), Some("locked"));
            Ui {
                me: me.clone(),
                app: app.clone(),
                shared: shared.clone(),
                shell,
                store,
                writer,
                place: RefCell::new(Place::Folder(DEFAULT_FOLDER.into())),
                note: RefCell::default(),
                query: RefCell::default(),
                folder_rows: RefCell::default(),
                list_rows: RefCell::default(),
                limit: Cell::new(PAGE),
                quiet: Cell::new(false),
                dirty: Cell::new(false),
                save_timer: RefCell::default(),
                show_created: Cell::new(false),
                copied_style: RefCell::default(),
                menu,
                find_bar,
                math_bar,
                draw_bar,
                browser,
                gallery,
                lock_gate,
                master_key: RefCell::default(),
                bio_key: RefCell::default(),
                in_browser: Cell::new(false),
                quick_mode: Cell::new(quick),
                history: RefCell::default(),
                history_pos: Cell::new(0),
                navigating: Cell::new(false),
            }
        });
        if !quick {
            ui.shell.set_sidebar(saved.sidebar);
        }
        *ui.place.borrow_mut() = match saved.folder.as_deref() {
            Some("all") => Place::All,
            Some(id) if ui.store.borrow().folder(id).is_some() => Place::Folder(id.into()),
            _ => Place::Folder(DEFAULT_FOLDER.into()),
        };
        ui.wire();
        ui.wire_folders();
        ui.wire_list();
        ui.refresh_folders();
        ui.refresh_list();
        if quick {
            ui.open_quick_note();
        } else if let Some(id) = open_id {
            ui.reveal(id);
        } else {
            let first = saved.note.filter(|id| ui.rows_have(id)).or_else(|| ui.first_note());
            ui.open_note(first.as_deref());
            if saved.gallery {
                ui.set_gallery(true);
            }
            if !saved.welcomed {
                let u = ui.me.clone();
                glib::idle_add_local_once(move || {
                    if let Some(ui) = u.upgrade() {
                        prefs::show_welcome(&ui);
                    }
                });
            }
        }
        ui.flush();
        if let Some(failures) = failures {
            let shared_err = shared.clone();
            glib::spawn_future_local(async move {
                while let Ok(error) = failures.recv().await {
                    if let Some(ui) = active_ui(&shared_err) {
                        ui.shell.toast.show(&tf("notes.save_failed", &[("error", &error)]));
                    }
                }
            });
        }
        ui
    }

    pub fn files_dir(&self, id: &str) -> PathBuf {
        self.store.borrow().files_dir(id)
    }

    /// Si la nota abierta está bloqueada (no escribir cachés compartidas ni enviarla al asistente).
    pub fn is_private(&self) -> bool {
        self.note.borrow().as_ref().is_some_and(|id| self.store.borrow().note(id).is_some_and(|n| n.locked))
    }

    pub fn target_folder(&self) -> String {
        match &*self.place.borrow() {
            Place::Folder(id) if self.store.borrow().folder(id).is_none_or(|f| f.smart.is_none()) => id.clone(),
            _ => DEFAULT_FOLDER.to_string(),
        }
    }

    pub fn set_browser(&self, on: bool) {
        self.in_browser.set(on);
        if on {
            self.save();
            self.find_bar.close();
            self.browser.refresh();
            self.shell.editor.set_visible_child_name("browser");
        } else if settings::get().gallery {
            self.gallery.refresh();
            self.shell.editor.set_visible_child_name("gallery");
        } else {
            self.load_note();
        }
        self.refresh_state();
    }

    pub fn set_gallery(&self, on: bool) {
        if self.quick_mode.get() {
            return;
        }
        settings::change(|s| s.gallery = on);
        if on {
            self.save();
            self.in_browser.set(false);
            self.find_bar.close();
            self.shell.list_box.set_visible(false);
            self.shell.list_sep.set_visible(false);
            self.gallery.refresh();
            self.shell.editor.set_visible_child_name("gallery");
        } else {
            self.in_browser.set(false);
            if !self.quick_mode.get() {
                self.shell.list_box.set_visible(true);
                self.shell.list_sep.set_visible(true);
            }
            self.load_note();
        }
        self.refresh_state();
    }

    pub fn quick_tool_anchor(&self, primary: &gtk4::Button) -> gtk4::Button {
        if primary.is_visible() { primary.clone() } else { self.shell.tools.overflow.clone() }
    }

    pub fn open_quick_note(&self) {
        let resume = settings::get().resume_quick;
        let existing = if resume {
            let store = self.store.borrow();
            store
                .notes()
                .filter(|n| n.deleted.is_none() && !n.locked)
                .max_by_key(|n| n.modified)
                .map(|n| n.id.clone())
        } else {
            None
        };
        if let Some(id) = existing {
            self.open_note(Some(&id));
        } else {
            self.new_note();
            if let Some(id) = self.note.borrow().clone() {
                self.store.borrow_mut().set_quick(&id);
                self.flush();
            }
        }
        self.refresh_quick_title();
    }

    fn live_title(&self) -> String {
        let buf = self.shell.view.buffer();
        let mut iter = buf.start_iter();
        loop {
            let mut line_end = iter;
            if !line_end.ends_line() {
                line_end.forward_to_line_end();
            }
            let text = buf.text(&iter, &line_end, false);
            let clean = text.replace('\u{FFFC}', "");
            let trimmed = clean.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
            if !iter.forward_line() {
                break;
            }
        }
        t("notes.menu_new").to_string()
    }

    pub fn refresh_quick_title(&self) {
        if !self.quick_mode.get() {
            return;
        }
        let title = if self.note.borrow().as_ref().is_some_and(|id| self.store.borrow().note(id).is_some_and(|n| n.locked))
            && self.master_key.borrow().is_none()
        {
            self.note
                .borrow()
                .as_ref()
                .and_then(|id| self.store.borrow().note(id).map(rows::title_of))
                .unwrap_or_else(|| t("notes.menu_new").to_string())
        } else {
            self.live_title()
        };
        self.shell.quick_title.set_label(&title);
        self.shell.window.set_title(Some(&title));
    }

    /// Lanza una orden con la app: para las señales.
    fn with(self: &Rc<Self>, f: impl Fn(&UiRc) + 'static) -> impl Fn() + 'static {
        let me = self.me.clone();
        move || {
            if let Some(ui) = me.upgrade() {
                f(&ui);
            }
        }
    }

    fn wire(self: &Rc<Self>) {
        let view = &self.shell.view;
        view.on_change(self.with(|ui| ui.touched()));
        view.on_format(self.with(|ui| ui.refresh_state()));
        view.on_date(self.with(|ui| {
            ui.show_created.set(!ui.show_created.get());
            ui.refresh_date();
        }));
        let me = self.me.clone();
        view.on_link(move |url| {
            if let Some(ui) = me.upgrade() {
                gtk4::UriLauncher::new(&url).launch(Some(&ui.shell.window), gtk4::gio::Cancellable::NONE, |_| {});
            }
        });
        view.on_equals(self.with(|ui| ui.math_bar.on_equals()));
        let me = self.me.clone();
        view.on_key(move |key, _| key == gdk::Key::Tab && me.upgrade().is_some_and(|ui| ui.math_bar.accept()));
        let me = self.me.clone();
        view.on_paste(move || me.upgrade().is_some_and(|ui| ui.paste_media()));
        let me = self.me.clone();
        let v_weak = view.downgrade();
        view.on_object(move |block| {
            let (Some(ui), Some(view)) = (me.upgrade(), v_weak.upgrade()) else { return None };
            let id = ui.note.borrow().clone()?;
            match block {
                Block::Attachment(a) => {
                    let path = ui.store.borrow().file(&id, &a.file);
                    Some(media::make(&me, &view, path, a))
                }
                Block::Drawing(d) => {
                    let path = ui.store.borrow().file(&id, &d.file());
                    Some(draw::make(&me, &view, path, d))
                }
                _ => None,
            }
        });
        self.accept_drops();
        let shell = &self.shell;
        let me = self.me.clone();
        shell.search.connect_search_changed(move |e| {
            if let Some(ui) = me.upgrade() {
                ui.search(&e.text());
            }
        });
        let me = self.me.clone();
        shell.search.connect_stop_search(move |_| {
            if let Some(ui) = me.upgrade() {
                ui.close_search();
            }
        });
        let f = self.with(|ui| format::show(&ui.active_view(), &ui.shell.tools.format));
        shell.tools.format.connect_clicked(move |_| f());
        let f = self.with(|ui| ui.attach_menu(&ui.shell.tools.attach));
        shell.tools.attach.connect_clicked(move |_| f());
        let f = self.with(|ui| write::show(ui, &ui.shell.tools.write));
        shell.tools.write.connect_clicked(move |_| f());
        let f = self.with(|ui| ui.share_menu(&ui.shell.tools.share));
        shell.tools.share.connect_clicked(move |_| f());
        let f = self.with(|ui| ui.note_menu(&ui.shell.tools.more));
        shell.tools.more.connect_clicked(move |_| f());
        let f = self.with(|ui| ui.quick_overflow_menu(&ui.shell.tools.overflow));
        shell.tools.overflow.connect_clicked(move |_| f());
        let f = self.with(|ui| ui.list_menu(&ui.shell.list_more));
        shell.list_more.connect_clicked(move |_| f());
        let f = self.with(|ui| ui.refresh_state());
        let window = shell.window.clone();
        window.connect_notify_local(Some("focus-widget"), move |_, _| f());
        let me = self.me.clone();
        // Al pasar a otra app, lo escrito ya está en el disco; al volver, el menú sigue a esta ventana.
        shell.window.connect_is_active_notify(move |w| {
            let Some(ui) = me.upgrade() else { return };
            if w.is_active() {
                ui.refresh_state();
            } else {
                ui.save();
                ui.flush();
            }
        });
        let me = self.me.clone();
        shell.window.connect_close_request(move |_| {
            if let Some(ui) = me.upgrade() {
                let is_quick = ui.quick_mode.get();
                ui.leave_note();
                ui.flush();
                let mut slot = ui.shared.borrow_mut();
                if is_quick {
                    slot.quick = None;
                } else {
                    slot.main = None;
                }
            }
            glib::Propagation::Proceed
        });
        // Los grupos por fecha cambian a medianoche.
        let me = self.me.clone();
        let today = Cell::new(when::day(when::now()));
        glib::timeout_add_seconds_local(60, move || {
            let Some(ui) = me.upgrade() else { return glib::ControlFlow::Break };
            if today.replace(when::day(when::now())) != when::day(when::now()) {
                ui.refresh_folders();
                ui.refresh_list();
            }
            glib::ControlFlow::Continue
        });
    }

    // ---- Guardar ----

    /// Manda al disco lo que haya pendiente y sincroniza la otra ventana si también está abierta.
    fn flush(&self) {
        let ops = self.store.borrow_mut().take_ops();
        let had_ops = !ops.is_empty();
        self.writer.send(ops);
        if had_ops {
            let shared = self.shared.clone();
            let is_quick = self.quick_mode.get();
            let edited_note = self.note.borrow().clone();
            glib::idle_add_local_once(move || {
                let peer = {
                    let slot = shared.borrow();
                    if is_quick { slot.main.clone() } else { slot.quick.clone() }
                };
                if let Some(peer) = peer {
                    peer.refresh_folders();
                    peer.refresh_list();
                    if !peer.dirty.get() && peer.note.borrow().as_ref() == edited_note.as_ref() {
                        peer.load_note();
                    }
                    peer.refresh_quick_title();
                }
            });
        }
    }

    /// La nota ha cambiado: se guarda dentro de un momento.
    fn touched(&self) {
        self.dirty.set(true);
        if let Some(id) = self.save_timer.take() {
            id.remove();
        }
        let me = self.me.clone();
        let id = glib::timeout_add_local_once(SAVE_AFTER, move || {
            if let Some(ui) = me.upgrade() {
                ui.save_timer.take();
                ui.save();
                ui.flush();
            }
        });
        *self.save_timer.borrow_mut() = Some(id);
        self.refresh_quick_title();
        self.refresh_state();
    }

    fn save(&self) {
        if let Some(id) = self.save_timer.take() {
            id.remove();
        }
        if !self.dirty.replace(false) {
            return;
        }
        let Some(id) = self.note.borrow().clone() else { return };
        let blocks = self.shell.view.blocks();
        let locked = self.store.borrow().note(&id).is_some_and(|n| n.locked);
        let changed = if locked {
            if let Some(key) = self.master_key.borrow().as_ref() {
                self.store.borrow_mut().save_locked_blocks(&id, blocks, key, when::now()).is_ok()
            } else {
                false
            }
        } else {
            self.store.borrow_mut().set_blocks(&id, blocks, when::now())
        };
        if changed {
            self.refresh_folders();
            self.refresh_list();
            self.refresh_date();
        }
    }

    /// Guarda la nota abierta y, si no tiene nada, la quita.
    fn leave_note(&self) {
        self.save();
        let Some(id) = self.note.borrow_mut().take() else { return };
        self.store.borrow_mut().drop_if_empty(&id);
    }

    // ---- Carpetas ----

    fn folder_name(&self, id: &str) -> String {
        let store = self.store.borrow();
        store.folder(id).map(|f| f.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| t("notes.app_name").to_string())
    }

    fn place_name(&self, place: &Place) -> String {
        match place {
            Place::All => t("notes.all").to_string(),
            Place::Trash => t("notes.trash").to_string(),
            Place::Folder(id) => self.folder_name(id),
        }
    }

    /// Las carpetas de verdad, con su nombre: la de siempre primero.
    fn real_folders(&self) -> Vec<(String, String)> {
        let ids: Vec<String> = self.store.borrow().folders().iter().filter(|f| f.smart.is_none() && f.id != DEFAULT_FOLDER).map(|f| f.id.clone()).collect();
        std::iter::once(DEFAULT_FOLDER.to_string()).chain(ids).map(|id| (id.clone(), self.folder_name(&id))).collect()
    }

    fn folder_data(&self) -> Vec<FolderRow> {
        let store = self.store.borrow();
        let now = when::now();
        let counts = settings::get().counts;
        let row = |place: Place, icon: &'static str| FolderRow {
            name: self.place_name(&place),
            count: counts.then(|| store.count(&place, now)),
            icon,
            place,
        };
        let others: Vec<_> = store.folders().iter().filter(|f| f.id != DEFAULT_FOLDER).collect();
        let mut out = Vec::new();
        if !others.is_empty() {
            out.push(row(Place::All, "folder"));
        }
        out.push(row(Place::Folder(DEFAULT_FOLDER.into()), "folder"));
        out.extend(others.iter().map(|f| row(Place::Folder(f.id.clone()), if f.smart.is_some() { "smart-folder" } else { "folder" })));
        if store.count(&Place::Trash, now) > 0 || *self.place.borrow() == Place::Trash {
            out.push(row(Place::Trash, "trash"));
        }
        out
    }

    fn refresh_folders(&self) {
        let new = self.folder_data();
        let same = {
            let rows = self.folder_rows.borrow();
            rows.len() == new.len() && rows.iter().zip(&new).all(|((a, _), b)| a.place == b.place && a.name == b.name && a.icon == b.icon)
        };
        if same {
            for ((data, widgets), new) in self.folder_rows.borrow_mut().iter_mut().zip(new) {
                rows::set_count(&widgets.count, new.count);
                *data = new;
            }
            return;
        }
        let was = self.quiet.replace(true);
        let had_focus = self.shell.folders.focus_child().is_some();
        self.shell.folders.remove_all();
        let rows: Vec<_> = new
            .into_iter()
            .map(|data| {
                let widgets = rows::folder(&data);
                self.shell.folders.append(&widgets.row);
                self.wire_folder_row(&data, &widgets);
                (data, widgets)
            })
            .collect();
        *self.folder_rows.borrow_mut() = rows;
        self.mark_place();
        if had_focus {
            self.focus_folders();
        }
        self.quiet.set(was);
        if settings::get().gallery && !self.in_browser.get() {
            self.gallery.refresh();
        }
    }

    fn focus_folders(&self) {
        if let Some(row) = self.shell.folders.selected_row() {
            row.grab_focus();
        }
    }

    /// Marca en la barra lateral la carpeta abierta.
    fn mark_place(&self) {
        let was = self.quiet.replace(true);
        let place = self.place.borrow().clone();
        let at = self.folder_rows.borrow().iter().position(|(d, _)| d.place == place);
        let row = at.and_then(|i| self.shell.folders.row_at_index(i as i32));
        self.shell.folders.select_row(row.as_ref());
        self.quiet.set(was);
        if settings::get().gallery && !self.in_browser.get() {
            self.gallery.refresh();
        }
    }

    fn wire_folders(self: &Rc<Self>) {
        let me = self.me.clone();
        self.shell.folders.connect_row_selected(move |_, row| {
            let Some(ui) = me.upgrade().filter(|ui| !ui.quiet.get()) else { return };
            let place = row.and_then(|r| ui.folder_rows.borrow().get(r.index() as usize).map(|(d, _)| d.place.clone()));
            if let Some(place) = place {
                ui.go(place);
            }
        });
    }

    fn wire_folder_row(&self, data: &FolderRow, widgets: &FolderWidgets) {
        let (me, place) = (self.me.clone(), data.place.clone());
        widgets.more.connect_clicked(move |b| {
            if let Some(ui) = me.upgrade() {
                ui.folder_menu(&place, b, None);
            }
        });
        let (me, place, row) = (self.me.clone(), data.place.clone(), widgets.row.downgrade());
        widgets::on_context(&widgets.row, move |x, y| {
            if let (Some(ui), Some(row)) = (me.upgrade(), row.upgrade()) {
                ui.folder_menu(&place, &row, Some((x, y)));
            }
        });
        // Una nota arrastrada desde la lista.
        let target = match &data.place {
            Place::All => return,
            Place::Folder(id) if self.store.borrow().folder(id).is_some_and(|f| f.smart.is_some()) => return,
            place => place.clone(),
        };
        let drop = gtk4::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
        let row = widgets.row.downgrade();
        let light = move |on: bool| {
            if let Some(r) = row.upgrade() {
                if on { r.add_css_class("nt-drop") } else { r.remove_css_class("nt-drop") }
            }
        };
        let l = light.clone();
        drop.connect_enter(move |_, _, _| {
            l(true);
            gdk::DragAction::MOVE
        });
        let l = light.clone();
        drop.connect_leave(move |_| l(false));
        let me = self.me.clone();
        drop.connect_drop(move |_, value, _, _| {
            light(false);
            let (Some(ui), Ok(id)) = (me.upgrade(), value.get::<String>()) else { return false };
            let Some(id) = id.strip_prefix("note:").map(str::to_string) else { return false };
            let target = target.clone();
            // Fuera del arrastre: la fila de origen desaparece.
            glib::idle_add_local_once(move || match target {
                Place::Trash => ui.trash_note(&id),
                Place::Folder(f) => ui.move_note(&id, &f),
                Place::All => {}
            });
            true
        });
        widgets.row.add_controller(drop);
    }

    /// Abre una carpeta.
    fn go(&self, place: Place) {
        if *self.place.borrow() == place && self.query.borrow().is_empty() {
            return;
        }
        self.leave_note();
        self.flush();
        *self.place.borrow_mut() = place.clone();
        settings::change(|s| {
            s.folder = match &place {
                Place::All => Some("all".into()),
                Place::Folder(id) => Some(id.clone()),
                Place::Trash => None,
            }
        });
        if !self.query.borrow().is_empty() {
            self.shell.search.set_text("");
            self.query.borrow_mut().clear();
            self.shell.set_search(false);
        }
        self.limit.set(PAGE);
        self.refresh_folders();
        self.mark_place();
        self.refresh_list();
        self.shell.list_scroll.vadjustment().set_value(0.0);
        let first = self.first_note();
        self.open_note(first.as_deref());
    }

    /// Orden y grupos de la carpeta abierta: los suyos o los de siempre.
    fn arrangement(&self) -> (Order, bool) {
        let s = settings::get();
        let store = self.store.borrow();
        let own = match &*self.place.borrow() {
            Place::Folder(id) => store.folder(id).map(|f| (f.order, f.by_date)),
            _ => None,
        };
        let (order, by_date) = own.unwrap_or_default();
        (order.unwrap_or(s.order), by_date.unwrap_or(s.by_date))
    }

    // ---- Lista ----

    fn list_data(&self) -> (Vec<ListRow>, usize) {
        let now = when::now();
        let place = self.place.borrow().clone();
        let query = self.query.borrow().clone();
        let (order, by_date) = self.arrangement();
        let store = self.store.borrow();
        let sections = if query.trim().is_empty() {
            store.list(&place, order, by_date, now)
        } else {
            vec![(notes_core::library::Section::Plain, store.search(&query))]
        };
        // Fuera de una carpeta se dice de cuál es cada una.
        let elsewhere = !query.trim().is_empty()
            || match &place {
                Place::All => true,
                Place::Folder(id) => store.folder(id).is_some_and(|f| f.smart.is_some()),
                Place::Trash => false,
            };
        let total = sections.iter().map(|(_, ids)| ids.len()).sum();
        let mut out = Vec::new();
        let mut left = self.limit.get();
        for (section, ids) in sections {
            if left == 0 {
                break;
            }
            if let Some(name) = rows::section_name(section) {
                out.push(ListRow::Heading(name));
            }
            for note in ids.iter().filter_map(|id| store.note(id)).take(left) {
                let time = if order.by == notes_core::library::By::Created { note.created } else { note.modified };
                out.push(ListRow::Note {
                    id: note.id.clone(),
                    title: rows::title_of(note),
                    time: dates::short(time, now),
                    summary: rows::summary_of(note),
                    pinned: note.pinned,
                    locked: note.locked,
                    folder: elsewhere.then(|| self.folder_name(&note.folder)),
                });
            }
            left = left.saturating_sub(ids.len());
        }
        (out, total)
    }

    fn refresh_list(&self) {
        let (new, total) = self.list_data();
        let searching = !self.query.borrow().trim().is_empty();
        let place = self.place.borrow().clone();
        self.shell.title.set_label(&if searching { t("notes.results").to_string() } else { self.place_name(&place) });
        self.shell.subtitle.set_label(&rows::count(total));
        self.shell.list_stack.set_visible_child_name(match (total, searching) {
            (0, true) => "no-results",
            (0, false) => "none",
            _ => "list",
        });
        let note = if place == Place::Trash && !searching { tf("notes.trash_note", &[("days", &store::TRASH_DAYS.to_string())]) } else { String::new() };
        self.shell.list_note.set_visible(!note.is_empty());
        self.shell.list_note.set_label(&note);
        let same = {
            let rows = self.list_rows.borrow();
            rows.len() == new.len() && rows.iter().zip(&new).all(|((a, _), b)| a.same_shape(b))
        };
        if same {
            for ((data, widgets), new) in self.list_rows.borrow_mut().iter_mut().zip(new) {
                if let Some(w) = widgets.as_ref().filter(|_| *data != new) {
                    rows::update(w, &new);
                }
                *data = new;
            }
            self.mark_note();
            return;
        }
        let was = self.quiet.replace(true);
        let had_focus = self.shell.list.focus_child().is_some();
        self.shell.list.remove_all();
        let rows: Vec<_> = new
            .into_iter()
            .map(|data| {
                let widgets = rows::note(&data);
                match &widgets {
                    Some(w) => {
                        self.shell.list.append(&w.row);
                        self.wire_note_row(&data, w);
                    }
                    None => {
                        if let ListRow::Heading(name) = &data {
                            self.shell.list.append(&rows::heading(name));
                        }
                    }
                }
                (data, widgets)
            })
            .collect();
        *self.list_rows.borrow_mut() = rows;
        self.mark_note();
        if had_focus {
            if let Some(row) = self.shell.list.selected_row() {
                row.grab_focus();
            }
        }
        self.quiet.set(was);
        if settings::get().gallery && !self.in_browser.get() {
            self.gallery.refresh();
        }
    }

    /// Marca en la lista la nota abierta.
    fn mark_note(&self) {
        let was = self.quiet.replace(true);
        let id = self.note.borrow().clone();
        let at = id.and_then(|id| self.list_rows.borrow().iter().position(|(r, _)| r.id() == Some(&id)));
        let row = at.and_then(|i| self.shell.list.row_at_index(i as i32));
        if self.shell.list.selected_row() != row {
            self.shell.list.select_row(row.as_ref());
        }
        self.quiet.set(was);
        if settings::get().gallery && !self.in_browser.get() {
            self.gallery.refresh();
        }
    }

    fn rows_have(&self, id: &str) -> bool {
        self.list_rows.borrow().iter().any(|(r, _)| r.id() == Some(id))
    }

    fn first_note(&self) -> Option<String> {
        self.list_rows.borrow().iter().find_map(|(r, _)| r.id().map(str::to_string))
    }

    /// La que queda en su sitio al quitar una de la lista.
    fn neighbour(&self, id: &str) -> Option<String> {
        let rows = self.list_rows.borrow();
        let ids: Vec<&str> = rows.iter().filter_map(|(r, _)| r.id()).collect();
        let at = ids.iter().position(|i| *i == id)?;
        ids.get(at + 1).or_else(|| at.checked_sub(1).and_then(|i| ids.get(i))).map(|s| (*s).to_string())
    }

    fn wire_list(self: &Rc<Self>) {
        let me = self.me.clone();
        self.shell.list.connect_row_selected(move |_, row| {
            let Some(ui) = me.upgrade().filter(|ui| !ui.quiet.get()) else { return };
            let id = row.and_then(|r| ui.list_rows.borrow().get(r.index() as usize).and_then(|(d, _)| d.id().map(str::to_string)));
            if let Some(id) = id {
                ui.open_note(Some(&id));
            }
        });
        let keys = gtk4::EventControllerKey::new();
        let me = self.me.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(ui) = me.upgrade() else { return glib::Propagation::Proceed };
            match key {
                gdk::Key::Delete | gdk::Key::BackSpace => {
                    ui.run("delete");
                    glib::Propagation::Stop
                }
                gdk::Key::Return | gdk::Key::KP_Enter => {
                    ui.shell.view.grab_focus();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        self.shell.list.add_controller(keys);
        let me = self.me.clone();
        self.shell.list_scroll.connect_edge_reached(move |_, edge| {
            let Some(ui) = me.upgrade().filter(|_| edge == gtk4::PositionType::Bottom) else { return };
            if ui.list_rows.borrow().iter().filter(|(r, _)| r.id().is_some()).count() >= ui.limit.get() {
                ui.limit.set(ui.limit.get() + PAGE);
                ui.refresh_list();
            }
        });
    }

    fn wire_note_row(&self, data: &ListRow, widgets: &NoteWidgets) {
        let Some(id) = data.id().map(str::to_string) else { return };
        self.load_row_thumb(&id, &widgets.thumb);
        let (me, note, row) = (self.me.clone(), id.clone(), widgets.row.downgrade());
        widgets::on_context(&widgets.row, move |x, y| {
            if let (Some(ui), Some(row)) = (me.upgrade(), row.upgrade()) {
                ui.row_menu(&note, &row, (x, y));
            }
        });
        let drag = gtk4::DragSource::builder().actions(gdk::DragAction::MOVE).build();
        let text = format!("note:{id}");
        drag.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&text.to_value())));
        let row = widgets.row.downgrade();
        drag.connect_drag_begin(move |s, _| {
            if let Some(row) = row.upgrade() {
                s.set_icon(Some(&gtk4::WidgetPaintable::new(Some(&row))), 20, 20);
            }
        });
        widgets.row.add_controller(drag);
    }

    // ---- La nota ----

    fn open_note(&self, id: Option<&str>) {
        if self.in_browser.get() && id.is_some() {
            self.in_browser.set(false);
        }
        if self.note.borrow().as_deref() == id && id.is_some() {
            self.load_note();
            return;
        }
        let before = self.note.borrow().clone();
        self.leave_note();
        let gone = before.is_some_and(|b| self.store.borrow().note(&b).is_none());
        *self.note.borrow_mut() = id.map(str::to_string);
        if gone {
            self.refresh_folders();
            self.refresh_list();
        }
        self.load_note();
        self.mark_note();
        self.flush();
        if let Some(id) = id {
            self.record_visit(id);
        }
        if !self.quick_mode.get() {
            settings::change(|s| s.note = id.map(str::to_string));
        }
    }

    fn record_visit(&self, id: &str) {
        if self.navigating.get() {
            return;
        }
        let mut h = self.history.borrow_mut();
        let pos = self.history_pos.get();
        if h.get(pos).map(String::as_str) == Some(id) {
            return;
        }
        if !h.is_empty() && pos + 1 < h.len() {
            h.truncate(pos + 1);
        }
        h.push(id.to_string());
        if h.len() > 24 {
            h.remove(0);
        }
        self.history_pos.set(h.len().saturating_sub(1));
    }

    pub fn can_go_back(&self) -> bool {
        self.history_pos.get() > 0 && self.history.borrow().len() > 1
    }

    pub fn can_go_forward(&self) -> bool {
        let len = self.history.borrow().len();
        len > 1 && self.history_pos.get() + 1 < len
    }

    pub fn go_history(&self, delta: isize) {
        let target = {
            let h = self.history.borrow();
            let pos = self.history_pos.get() as isize + delta;
            if pos < 0 || pos as usize >= h.len() {
                return;
            }
            self.history_pos.set(pos as usize);
            h[pos as usize].clone()
        };
        self.navigating.set(true);
        self.reveal(&target);
        self.navigating.set(false);
    }

    pub fn clear_history(&self) {
        let cur = self.note.borrow().clone();
        let mut h = self.history.borrow_mut();
        h.clear();
        if let Some(id) = cur {
            h.push(id);
        }
        self.history_pos.set(0);
    }

    /// Carga una miniatura pequeña (40×40) para la fila de la lista si la nota tiene imagen, video o dibujo.
    fn load_row_thumb(&self, id: &str, holder: &gtk4::Box) {
        while let Some(c) = holder.first_child() {
            holder.remove(&c);
        }
        holder.set_visible(false);
        let target = {
            let store = self.store.borrow();
            let Some(note) = store.note(id).filter(|n| !n.locked) else { return };
            note.blocks().iter().find_map(|b| match b {
                Block::Attachment(a) if matches!(a.kind(), notes_core::doc::Kind::Image | notes_core::doc::Kind::Video) => {
                    let p = store.file(id, &a.file)?;
                    p.exists().then_some((p, a.kind() == notes_core::doc::Kind::Video, false))
                }
                Block::Drawing(d) => {
                    let p = store.file(id, &d.file())?;
                    p.exists().then_some((p, false, true))
                }
                _ => None,
            })
        };
        let Some((path, video, drawing)) = target else { return };
        let da = gtk4::DrawingArea::builder().content_width(40).content_height(40).css_classes(["nt-thumb"]).build();
        holder.append(&da);
        holder.set_visible(true);
        let surf: Rc<RefCell<Option<gtk4::cairo::ImageSurface>>> = Rc::default();
        let s = surf.clone();
        da.set_draw_func(move |_, cr, w, h| {
            if let Some(img) = s.borrow().as_ref() {
                media::cover(cr, img, f64::from(w), f64::from(h), 7.0);
            }
        });
        let da_w = da.downgrade();
        glib::spawn_future_local(async move {
            let res = gtk4::gio::spawn_blocking(move || {
                if drawing {
                    notes_core::ink::load(&path).ok().map(RowThumb::Canvas)
                } else if video {
                    media::Pixels::frame(&path, 120).map(RowThumb::Pixels)
                } else {
                    media::Pixels::load(&path, 120).map(RowThumb::Pixels)
                }
            })
            .await;
            if let (Ok(Some(rt)), Some(da)) = (res, da_w.upgrade()) {
                *surf.borrow_mut() = match rt {
                    RowThumb::Pixels(p) => p.surface(),
                    RowThumb::Canvas(c) => draw::render_thumb(&c, 80, 80),
                };
                da.queue_draw();
            }
        });
    }

    /// Pone en el editor la nota elegida.
    fn load_note(&self) {
        let view = &self.shell.view;
        let note = self.note.borrow().as_ref().and_then(|id| self.store.borrow().note(id).cloned());
        if let Some(n) = &note {
            if n.locked {
                let unlocked = self.master_key.borrow().as_ref().and_then(|k| self.store.borrow().read_locked_blocks(&n.id, k).ok());
                if let Some(blocks) = unlocked {
                    view.load(&blocks);
                    self.dirty.set(false);
                    view.set_editable(n.deleted.is_none());
                    view.set_cursor_visible(view.is_editable());
                    self.shell.editor.set_visible_child_name("note");
                } else {
                    view.load(&[]);
                    self.dirty.set(false);
                    view.set_editable(false);
                    view.set_cursor_visible(false);
                    self.shell.editor.set_visible_child_name("locked");
                    self.lock_gate.prepare(self.cached_bio_key().is_some());
                }
                self.show_created.set(false);
                self.refresh_date();
                self.refresh_quick_title();
                self.refresh_state();
                return;
            }
        }
        let blocks = note.as_ref().map(|n| n.blocks().to_vec()).unwrap_or_default();
        view.load(&blocks);
        self.dirty.set(false);
        view.set_editable(note.as_ref().is_some_and(|n| n.deleted.is_none()));
        view.set_cursor_visible(view.is_editable());
        if self.quick_mode.get() || (!self.in_browser.get() && !settings::get().gallery) {
            self.shell.editor.set_visible_child_name(if note.is_some() { "note" } else { "nothing" });
        }
        if let Some(a) = view.vadjustment() {
            a.set_value(0.0);
        }
        self.show_created.set(false);
        self.math_bar.hide();
        self.find_bar.refresh();
        self.refresh_date();
        self.refresh_quick_title();
        self.refresh_state();
    }

    fn refresh_date(&self) {
        let id = self.note.borrow().clone();
        let text = id.and_then(|id| self.store.borrow().note(&id).map(|n| (n.created, n.modified))).map(|(created, modified)| {
            if self.show_created.get() { tf("notes.created_on", &[("date", &dates::long(created))]) } else { dates::long(modified) }
        });
        self.shell.view.set_date(&text.unwrap_or_default());
    }

    fn new_note(&self) {
        // Desde una inteligente, «Todo» o la papelera, va a la carpeta de siempre.
        let folder = match &*self.place.borrow() {
            Place::Folder(id) if self.store.borrow().folder(id).is_none_or(|f| f.smart.is_none()) => id.clone(),
            _ => DEFAULT_FOLDER.to_string(),
        };
        if !matches!(&*self.place.borrow(), Place::All) && *self.place.borrow() != Place::Folder(folder.clone()) || !self.query.borrow().is_empty() {
            self.go(Place::Folder(folder.clone()));
        }
        self.leave_note();
        let id = self.store.borrow_mut().create(&folder, when::now());
        let first = Paragraph { style: settings::get().new_style, ..Paragraph::default() };
        self.store.borrow_mut().set_blocks(&id, vec![Block::Paragraph(first)], when::now());
        self.refresh_folders();
        *self.note.borrow_mut() = Some(id);
        self.refresh_list();
        self.load_note();
        self.shell.list_scroll.vadjustment().set_value(0.0);
        self.shell.view.grab_focus();
    }

    /// Tras quitar o mover una nota: abre la que ocupa su sitio.
    fn after_leaving(&self, id: &str, next: Option<String>) {
        if self.note.borrow().as_deref() == Some(id) {
            // Ya no está: no hay nada que guardar de ella.
            self.note.borrow_mut().take();
            self.dirty.set(false);
        }
        self.refresh_folders();
        self.refresh_list();
        if self.note.borrow().is_none() {
            let next = next.filter(|n| self.rows_have(n)).or_else(|| self.first_note());
            self.open_note(next.as_deref());
        }
        self.flush();
    }

    fn trash_note(&self, id: &str) {
        self.save();
        let next = self.neighbour(id);
        let deleted = self.store.borrow().note(id).is_some_and(|n| n.deleted.is_some());
        if deleted {
            let (me, id) = (self.me.clone(), id.to_string());
            sheets::confirm(&self.shell.parent(), t("notes.erase_title"), t("notes.erase_body"), t("notes.erase"), Pill::Destructive, move || {
                if let Some(ui) = me.upgrade() {
                    ui.store.borrow_mut().erase(&id);
                    ui.after_leaving(&id, next.clone());
                }
            });
            return;
        }
        // Vacía no hay nada que recuperar.
        if !self.store.borrow_mut().drop_if_empty(id) {
            self.store.borrow_mut().trash(id, when::now());
            if !settings::get().trash_told {
                settings::change(|s| s.trash_told = true);
                sheets::alert(&self.shell.parent(), t("notes.trash_told_title"), &tf("notes.trash_told_body", &[("days", &store::TRASH_DAYS.to_string())]));
            }
        }
        self.after_leaving(id, next);
    }

    fn move_note(&self, id: &str, folder: &str) {
        self.save();
        let next = self.neighbour(id);
        self.store.borrow_mut().move_to(id, folder);
        let visible = self.store.borrow().note(id).is_some_and(|n| self.store.borrow().contains(&self.place.borrow(), n, when::now()));
        if visible {
            self.refresh_folders();
            self.refresh_list();
            self.flush();
        } else {
            self.after_leaving(id, next);
        }
        self.shell.toast.show(&tf("notes.moved", &[("folder", &self.folder_name(folder))]));
    }

    fn duplicate(&self, id: &str) {
        self.save();
        let new = self.store.borrow_mut().duplicate(id, when::now());
        self.refresh_folders();
        self.refresh_list();
        self.open_note(new.as_deref());
    }

    // ---- Buscar ----

    fn search(&self, query: &str) {
        if *self.query.borrow() == query {
            return;
        }
        self.save();
        *self.query.borrow_mut() = query.to_string();
        self.limit.set(PAGE);
        self.refresh_list();
        let keep = self.note.borrow().clone().filter(|id| self.rows_have(id));
        if keep.is_none() {
            let first = self.first_note();
            self.open_note(first.as_deref());
        }
    }

    fn close_search(&self) {
        self.shell.search.set_text("");
        self.search("");
        self.shell.set_search(false);
        self.shell.view.grab_focus();
    }

    /// El texto en el que se está escribiendo: la nota o una celda de una tabla suya.
    fn active_view(&self) -> NoteView {
        gtk4::prelude::GtkWindowExt::focus(&self.shell.window).and_then(|w| w.downcast::<NoteView>().ok()).unwrap_or_else(|| self.shell.view.clone())
    }
}

enum RowThumb {
    Pixels(media::Pixels),
    Canvas(notes_core::ink::Canvas),
}

//! Las hojas de Ajustes > Canopy: qué tipos de archivo salen y en qué ubicaciones no se busca.

use crate::canopy_pane::{change, Shared};
use crate::sharing_sheets::{heading, list_row, note, rows, ListCard, ListOptions, Sheet, INSET};
use gtk4::prelude::*;
use gtk4::{gdk, glib, Align, ApplicationWindow, Box as GtkBox, Entry, Image, Label, Orientation, PolicyType, ScrolledWindow};
use malus_de_common::canopy::{clean_extension, FileKind};
use malus_de_common::i18n::{t, tf};
use malus_de_common::file_chooser::ChooserRequest;
use malus_de_ui::file_chooser;
use malus_de_ui::{list, surface, switch::MacSwitch};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

const WIDTH: i32 = 450;
const LIST_HEIGHT: i32 = 112;
const ROW: i32 = 26;
const BAR: i32 = 14;

fn small(text: &str) -> Label {
    let note = note(text);
    note.set_margin_start(INSET);
    note.set_margin_end(INSET);
    note
}

/// Título de un grupo con su explicación debajo.
fn intro(title: &str, text: &str) -> GtkBox {
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).build();
    column.append(&heading(title));
    column.append(&small(text));
    column
}

/// Pone `column` en la hoja. Lo que no quepa en `height` se desplaza, con la barra en el margen y no sobre el
/// contenido.
fn scrolling(sheet: &Sheet, column: &GtkBox, height: i32) {
    column.set_margin_end(BAR);
    sheet.body.set_margin_end(sheet.body.margin_end() - BAR);
    let scroller = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(height)
        .child(column)
        .build();
    sheet.body.append(&scroller);
}

fn editable_list(empty: &str) -> ListCard {
    let card = ListCard::new(ListOptions { header: None, min_height: LIST_HEIGHT, accent: true, selectable: true, bar: Some(false) });
    let nothing = Label::builder().label(empty).css_classes(["mui-row-subtitle"]).halign(Align::Center).valign(Align::Center).build();
    nothing.set_height_request(LIST_HEIGHT);
    card.list.set_placeholder(Some(&nothing));
    let remove = card.remove.clone();
    card.list.connect_selected_rows_changed(move |list| remove.set_sensitive(list.selected_row().is_some()));
    card
}

fn selected(card: &ListCard) -> Option<usize> {
    card.list.selected_row().map(|row| row.index() as usize)
}

/// Lo que se suelta encima llega a `take`, archivo por archivo.
fn accept_files(card: &ListCard, take: impl Fn(Vec<PathBuf>) + 'static) {
    let target = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    target.connect_drop(move |_, value, _, _| {
        let Ok(files) = value.get::<gdk::FileList>() else { return false };
        take(files.files().iter().filter_map(|file| file.path()).collect());
        true
    });
    card.root.add_controller(target);
}

// ---- Tipos de archivo ----------------------------------------------------------------------

pub(crate) fn file_kinds(window: &ApplicationWindow, cfg: &Shared) {
    let sheet = Sheet::new(window, t("settings_canopy.files_title"), WIDTH);
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).build();
    column.append(&intro(t("settings_canopy.files_title"), t("settings_canopy.files_note")));
    let kinds: Vec<GtkBox> = FileKind::ALL
        .into_iter()
        .map(|kind| {
            let switch = MacSwitch::new(!cfg.borrow().hidden_kinds.contains(&kind));
            let cfg = cfg.clone();
            switch.connect_state_set(move |_, on| {
                change(&cfg, |config| {
                    config.hidden_kinds.retain(|hidden| *hidden != kind);
                    if !on {
                        config.hidden_kinds.push(kind);
                    }
                });
                glib::Propagation::Proceed
            });
            list::row(kind.label(), None, switch.widget())
        })
        .collect();
    column.append(&rows(&kinds));

    let hidden = intro(t("settings_canopy.hidden_title"), t("settings_canopy.hidden_note"));
    hidden.set_margin_top(12);
    column.append(&hidden);
    let extensions = Extensions::new(cfg);
    column.append(&extensions.card.root);

    scrolling(&sheet, &column, 500);
    sheet.closing_button(t("settings_canopy.done"), surface::Pill::Accent);
    // La hoja la mantiene viva hasta que se cierra.
    sheet.dialog.connect_destroy(move |_| {
        let _ = &extensions;
    });
    sheet.present();
}

/// La lista de extensiones ocultas. La última fila puede ser un campo para escribir otra.
struct Extensions {
    card: ListCard,
    cfg: Shared,
}

impl Extensions {
    fn new(cfg: &Shared) -> Rc<Self> {
        let me = Rc::new(Self { card: editable_list(t("settings_canopy.hidden_empty")), cfg: cfg.clone() });
        me.fill(false);
        let weak = Rc::downgrade(&me);
        me.card.add.connect_clicked(move |_| with(&weak, |me| me.fill(true)));
        let weak = Rc::downgrade(&me);
        me.card.remove.connect_clicked(move |_| {
            with(&weak, |me| {
                let Some(at) = selected(&me.card) else { return };
                change(&me.cfg, |config| {
                    if at < config.hidden_extensions.len() {
                        config.hidden_extensions.remove(at);
                    }
                });
                me.fill(false);
            });
        });
        let weak = Rc::downgrade(&me);
        accept_files(&me.card, move |paths| {
            with(&weak, |me| {
                // Un archivo sin extensión no dice qué ocultar: su nombre no lo es.
                paths.iter().filter_map(|path| path.extension()?.to_str()).for_each(|extension| me.hide(extension));
                me.fill(false);
            });
        });
        me
    }

    fn hide(&self, text: &str) {
        let Some(extension) = clean_extension(text) else { return };
        change(&self.cfg, |config| {
            if !config.hidden_extensions.contains(&extension) {
                config.hidden_extensions.push(extension);
                config.hidden_extensions.sort();
            }
        });
    }

    fn fill(self: &Rc<Self>, writing: bool) {
        let known = self.cfg.borrow().hidden_extensions.clone();
        let mut rows: Vec<GtkBox> = known.iter().map(|extension| list_row(None, &format!(".{extension}"), ROW)).collect();
        let entry = writing.then(|| self.entry());
        if let Some(entry) = &entry {
            let row = GtkBox::builder().height_request(ROW).margin_start(10).margin_end(10).build();
            row.append(entry);
            rows.push(row);
        }
        self.card.set_rows(rows);
        self.card.remove.set_sensitive(false);
        if let Some(entry) = entry {
            let last = self.card.list.last_child().and_downcast::<gtk4::ListBoxRow>();
            if let Some(row) = last {
                row.set_selectable(false);
                row.set_activatable(false);
            }
            entry.grab_focus();
        }
    }

    /// Se guarda con Intro o al salir del campo. Escape cierra la hoja sin guardarlo.
    fn entry(self: &Rc<Self>) -> Entry {
        let entry = Entry::builder()
            .has_frame(false)
            .css_classes(["flat", "users-field", "mui-row-title"])
            .placeholder_text(t("settings_canopy.hidden_example"))
            .hexpand(true)
            .valign(Align::Center)
            .build();
        let weak = Rc::downgrade(self);
        entry.connect_activate(move |entry| {
            let text = entry.text();
            with(&weak, |me| {
                me.hide(&text);
                me.fill(false);
            });
        });
        let focus = gtk4::EventControllerFocus::new();
        let (weak, field) = (Rc::downgrade(self), entry.downgrade());
        focus.connect_leave(move |_| {
            let (weak, field) = (weak.clone(), field.clone());
            // Al acabar de perder el foco: cambiar las filas aquí mismo quitaría el campo a medio avisar.
            glib::idle_add_local_once(move || {
                // Si ya no está en la lista, lo ha quitado otra cosa.
                let Some(field) = field.upgrade().filter(|field| field.parent().is_some() && field.root().is_some()) else { return };
                if field.root().and_downcast::<gtk4::Window>().is_some_and(|window| !window.is_active()) {
                    return;
                }
                let text = field.text();
                with(&weak, |me| {
                    me.hide(&text);
                    me.fill(false);
                });
            });
        });
        entry.add_controller(focus);
        entry
    }
}

fn with<T>(weak: &Weak<T>, act: impl FnOnce(&Rc<T>)) {
    if let Some(me) = weak.upgrade() {
        act(&me);
    }
}

// ---- Privacidad ----------------------------------------------------------------------------

pub(crate) fn privacy(window: &ApplicationWindow, cfg: &Shared) {
    let sheet = Sheet::new(window, t("settings_canopy.privacy_title"), 490);
    sheet.body.append(&intro(t("settings_canopy.privacy_title"), t("settings_canopy.privacy_note")));
    let places = Rc::new(Places { card: editable_list(t("settings_canopy.privacy_empty")), cfg: cfg.clone() });
    places.fill();
    sheet.body.append(&places.card.root);
    let weak = Rc::downgrade(&places);
    places.card.remove.connect_clicked(move |_| {
        with(&weak, |places| {
            let Some(at) = selected(&places.card) else { return };
            change(&places.cfg, |config| {
                if at < config.excluded_folders.len() {
                    config.excluded_folders.remove(at);
                }
            });
            places.fill();
        });
    });
    let (weak, dialog) = (Rc::downgrade(&places), sheet.dialog.downgrade());
    places.card.add.connect_clicked(move |_| {
        let request = ChooserRequest::open_folder(t("settings_canopy.privacy_choose"))
            .accept_label(t("settings_canopy.privacy_choose_btn"))
            .multiple(true);
        let weak = weak.clone();
        let Some(dialog) = dialog.upgrade() else { return };
        file_chooser::choose(Some(&dialog), request, move |paths| with(&weak, |places| places.exclude(paths)));
    });
    let weak = Rc::downgrade(&places);
    accept_files(&places.card, move |paths| with(&weak, |places| places.exclude(paths)));

    let about_button = sheet.left_button(t("settings_canopy.about_btn"));
    let parent = window.downgrade();
    about_button.connect_clicked(move |_| {
        if let Some(window) = parent.upgrade() {
            about(&window);
        }
    });
    sheet.closing_button(t("settings_canopy.done"), surface::Pill::Accent);
    sheet.dialog.connect_destroy(move |_| {
        let _ = &places;
    });
    sheet.present();
}

/// Las ubicaciones en las que no se busca.
struct Places {
    card: ListCard,
    cfg: Shared,
}

impl Places {
    fn exclude(self: &Rc<Self>, paths: Vec<PathBuf>) {
        change(&self.cfg, |config| {
            for path in paths.into_iter().filter(|path| path.is_dir()) {
                if !config.excluded_folders.contains(&path) {
                    config.excluded_folders.push(path);
                }
            }
        });
        self.fill();
    }

    fn fill(self: &Rc<Self>) {
        let row = |path: &PathBuf| {
            let icon = Image::builder().icon_name("folder").pixel_size(18).build();
            let row = list_row(Some(&icon), &shown(path), ROW);
            row.set_tooltip_text(Some(&path.display().to_string()));
            row
        };
        let rows = self.cfg.borrow().excluded_folders.iter().map(row).collect();
        self.card.set_rows(rows);
        self.card.remove.set_sensitive(false);
    }
}

fn shown(path: &Path) -> String {
    match path.strip_prefix(glib::home_dir()) {
        Ok(inside) if !inside.as_os_str().is_empty() => format!("~/{}", inside.display()),
        _ => path.display().to_string(),
    }
}

/// Qué hace Canopy con lo que se busca.
fn about(window: &ApplicationWindow) {
    let sheet = Sheet::new(window, t("settings_canopy.about_title"), 490);
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).build();
    column.append(&Label::builder().label(t("settings_canopy.about_title")).css_classes(["card-section-title"]).xalign(0.0).build());
    for part in ["local", "files", "web", "assistant", "rates", "memory", "clipboard", "collect"] {
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).build();
        let title = tf(&format!("settings_canopy.about_{part}_title"), &[]);
        texts.append(&crate::sharing_sheets::title(&title));
        texts.append(&note(t(&format!("settings_canopy.about_{part}"))));
        column.append(&texts);
    }
    scrolling(&sheet, &column, 420);
    sheet.closing_button(t("settings_wifi.ok_short"), surface::Pill::Accent);
    sheet.present();
}

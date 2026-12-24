//! Ajustes > General > Elementos de inicio, calcado de macOS Tahoe.
//!
//! ```text
//!  Abrir al iniciar sesión          ┌ Elemento ─────── Clase ─────┐
//!                                   │ [▣] Terminal     Aplicación │
//!                                   └ + | − ──────────────────────┘
//!  Actividad de apps en segundo plano    [▣] Nextcloud  última vez: hoy  ( ●)
//!  Extensiones                           [ Por app | Por categoría ]
//! ```
//!
//! La lógica está en [`malus_de_common::autostart`]: lo que se añade con `+` son elementos de inicio
//! y lo que ponen las propias apps, actividad en segundo plano. Todavía no hay extensiones.

use crate::mac_dialogs::show_mac_alert;
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{self as sheets, note, ListCard, ListOptions, INSET, TABLE_HEAD};
use gtk4::prelude::*;
use gtk4::{glib, Align, ApplicationWindow, Box as GtkBox, Image, Label, Orientation};
use malus_de_common::apps::resolve_icon_file_path;
use malus_de_common::autostart::{user_processes, AddError, Autostart, Entry, Kind};
use malus_de_common::file_chooser::{ChooserRequest, APPLICATIONS_FOLDER};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{list, segmented};
use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;

struct Pane {
    window: ApplicationWindow,
    items: ListCard,
    login: RefCell<Vec<Entry>>,
    /// Lleva la tarjeta de apps en segundo plano, que se rehace al releer.
    background: GtkBox,
}

/// Una app en segundo plano y los días que hace que se abrió, si se abrió.
type Background = (Entry, Option<i64>);

/// Rellena `column` y devuelve la función que vuelve a leer las entradas al entrar en el panel.
pub(crate) fn build(window: &ApplicationWindow, column: &GtkBox) -> Rc<dyn Fn()> {
    let page = GtkBox::builder().orientation(Orientation::Vertical).build();

    let name = GtkBox::builder().margin_start(8).build();
    name.append(&small(t("settings_general.login_col_item")));
    let head = columns(name, t("settings_general.login_col_kind"));
    head.set_height_request(27);
    head.add_css_class(TABLE_HEAD);
    let items = ListCard::new(ListOptions { header: Some(&head), min_height: 69, accent: true, selectable: true, bar: Some(false) });
    let background = GtkBox::builder().orientation(Orientation::Vertical).build();
    let pane = Rc::new(Pane { window: window.clone(), items, login: RefCell::default(), background });

    section(&page, "settings_general.login_open_section", "settings_general.login_open_desc", None);
    page.append(&pane.items.root);
    section(&page, "settings_general.login_background_section", "settings_general.login_background_desc", None);
    page.append(&pane.background);
    section(&page, "settings_general.ext_section", "settings_general.ext_desc", Some(sheets::pending()));
    let tabs = [t("settings_general.ext_tab_by_app"), t("settings_general.ext_tab_by_cat")];
    let tabs = segmented::new(&tabs, 1, |_| {});
    tabs.set_margin_start(INSET);
    tabs.set_margin_end(INSET);
    tabs.set_margin_top(8);
    tabs.set_margin_bottom(20);
    page.append(&tabs);
    page.append(&empty_card(t("settings_general.ext_empty")));
    let help = sheets::help(t("settings_general.login_help"));
    help.set_halign(Align::End);
    help.set_margin_top(20);
    page.append(&help);
    column.append(&page);

    let (list, remove) = (&pane.items.list, &pane.items.remove);
    let button = remove.clone();
    list.connect_selected_rows_changed(move |list| button.set_sensitive(list.selected_row().is_some()));
    let weak = Rc::downgrade(&pane);
    remove.connect_clicked(move |_| {
        if let Some(pane) = weak.upgrade() {
            pane.remove_selected();
        }
    });
    let weak = Rc::downgrade(&pane);
    pane.items.add.connect_clicked(move |_| {
        if let Some(pane) = weak.upgrade() {
            pane.choose();
        }
    });
    // El cargador del panel guarda esta función, y con ella el panel entero.
    Rc::new(move || pane.refresh())
}

impl Pane {
    fn refresh(self: &Rc<Self>) {
        let pane = Rc::downgrade(self);
        in_background(read, move |(login, background)| {
            if let Some(pane) = pane.upgrade() {
                pane.show(login, background);
            }
        });
    }

    fn show(self: &Rc<Self>, login: Vec<Entry>, background: Vec<Background>) {
        // Al entrar en el panel se vuelve a leer: si nada cambia, la selección se queda.
        if *self.login.borrow() != login {
            self.items.set_rows(login.iter().map(login_row).collect());
            self.items.remove.set_sensitive(false);
            self.login.replace(login);
        }
        while let Some(card) = self.background.first_child() {
            self.background.remove(&card);
        }
        if background.is_empty() {
            self.background.append(&empty_card(t("settings_general.login_background_empty")));
        } else {
            let rows: Vec<_> = background.iter().map(|(entry, days)| self.background_row(entry, *days)).collect();
            self.background.append(&sheets::rows(&rows));
        }
    }

    fn background_row(self: &Rc<Self>, entry: &Entry, days: Option<i64>) -> GtkBox {
        let row = GtkBox::builder().spacing(13).css_classes(["sharing-row"]).build();
        row.append(&icon(entry, 26));
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).build();
        texts.append(&sheets::title(&entry.name));
        texts.append(&note(&last_run(days)));
        row.append(&texts);
        let switch = MacSwitch::new(entry.enabled);
        switch.set_valign(Align::Start);
        switch.set_tooltip_text(Some(&entry.name));
        let (weak, id) = (Rc::downgrade(self), entry.id.clone());
        switch.connect_state_set(move |_, on| {
            if let Some(pane) = weak.upgrade() {
                pane.check(Autostart::session().set_enabled(&id, on));
            }
            glib::Propagation::Proceed
        });
        row.append(switch.widget());
        row
    }

    fn choose(self: &Rc<Self>) {
        let request = ChooserRequest::open(t("settings_general.login_choose_title"))
            .accept_label(t("settings_general.login_choose_btn"))
            .folder(Some(PathBuf::from(APPLICATIONS_FOLDER)));
        let pane = self.clone();
        malus_de_ui::file_chooser::choose(Some(self.window.upcast_ref()), request, move |paths| {
            let Some(path) = paths.into_iter().next() else { return };
            if let Err(error) = Autostart::session().add(&path) {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let reason = match error {
                    AddError::Untrusted => t("settings_general.login_err_untrusted").to_string(),
                    AddError::Unsupported => t("settings_general.login_err_unsupported").to_string(),
                    AddError::Io(kind) => io::Error::from(kind).to_string(),
                };
                show_mac_alert(&pane.window, &tf("settings_general.login_err_title", &[("name", &name)]), &reason);
            }
            pane.refresh();
        });
    }

    fn remove_selected(self: &Rc<Self>) {
        let index = self.items.list.selected_row().map(|row| row.index() as usize);
        let Some(entry) = index.and_then(|i| self.login.borrow().get(i).cloned()) else { return };
        self.check(Autostart::session().remove(&entry));
        self.refresh();
    }

    /// Si un cambio falla, lo dice y vuelve a enseñar lo que hay.
    fn check(self: &Rc<Self>, result: io::Result<()>) {
        if let Err(error) = result {
            show_mac_alert(&self.window, t("settings_general.login_err_change_title"), &error.to_string());
            self.refresh();
        }
    }
}

fn read() -> (Vec<Entry>, Vec<Background>) {
    let autostart = Autostart::session();
    let (login, background): (Vec<_>, Vec<_>) = autostart.entries().into_iter().partition(|e| e.login_item);
    let (runs, processes) = (autostart.last_runs(), user_processes());
    let background = background.into_iter().map(|entry| {
        let days = if entry.is_running(&processes) { Some(0) } else { runs.get(&entry.id).and_then(|at| days_since(*at)) };
        (entry, days)
    });
    (login, background.collect())
}

/// Días de calendario desde `at` (segundos Unix).
fn days_since(at: u64) -> Option<i64> {
    let day = |time: glib::DateTime| glib::DateTime::from_utc(time.year(), time.month(), time.day_of_month(), 0, 0, 0.0).ok();
    let now = day(glib::DateTime::now_local().ok()?)?;
    let then = day(glib::DateTime::from_unix_local(at as i64).ok()?)?;
    Some(now.difference(&then).as_days().max(0))
}

fn last_run(days: Option<i64>) -> String {
    let Some(days) = days else { return t("settings_general.login_never_run").to_string() };
    let (key, n) = match days {
        0 => ("settings_general.login_today", 0),
        1 => ("settings_general.login_yesterday", 1),
        2..7 => ("settings_general.login_days_ago", days),
        7..14 => ("settings_general.login_week_ago", 1),
        14..30 => ("settings_general.login_weeks_ago", days / 7),
        30..60 => ("settings_general.login_month_ago", 1),
        _ => ("settings_general.login_months_ago", days / 30),
    };
    tf("settings_general.login_last_run", &[("when", &tf(key, &[("n", &n.to_string())]))])
}

/// Título y explicación de una sección.
fn section(page: &GtkBox, title: &str, description: &str, badge: Option<Label>) {
    let head = GtkBox::builder().spacing(8).margin_top(if page.first_child().is_some() { 29 } else { 0 }).build();
    head.append(&sheets::heading(t(title)));
    if let Some(badge) = badge {
        // Lo que `wifi-section-title` baja el título.
        badge.set_margin_top(4);
        head.append(&badge);
    }
    page.append(&head);
    let description = note(t(description));
    description.set_margin_start(INSET);
    description.set_margin_end(INSET);
    description.set_margin_top(2);
    description.set_margin_bottom(12);
    page.append(&description);
}

fn empty_card(text: &str) -> gtk4::Overlay {
    let row = list::empty_row();
    row.append(&note(text));
    sheets::rows(&[row])
}

fn small(text: &str) -> Label {
    Label::builder().label(text).css_classes(["login-kind"]).xalign(0.0).build()
}

/// Las dos columnas de la tabla, a mitades.
fn columns(first: GtkBox, kind: &str) -> GtkBox {
    let row = GtkBox::builder().homogeneous(true).build();
    let kind = small(kind);
    kind.set_margin_start(INSET);
    row.append(&first);
    row.append(&kind);
    row
}

fn login_row(entry: &Entry) -> GtkBox {
    let kind = match entry.kind {
        Kind::App => "settings_general.login_kind_app",
        Kind::Executable => "settings_general.login_kind_executable",
        Kind::Document => "settings_general.login_kind_document",
    };
    let name = sheets::list_row(Some(&icon(entry, 16)), &entry.name, 23);
    name.set_margin_start(8);
    columns(name, t(kind))
}

fn icon(entry: &Entry, size: i32) -> Image {
    let image = match resolve_icon_file_path(&entry.icon) {
        Some(path) => Image::from_file(path),
        None => Image::from_icon_name(&entry.icon),
    };
    image.set_pixel_size(size);
    image.set_valign(Align::Center);
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_when_an_app_last_ran() {
        malus_de_common::i18n::set_language(malus_de_common::i18n::Language::Es);
        assert_eq!(last_run(None), "No se ejecuta en segundo plano");
        for (days, when) in [
            (0, "hoy"),
            (1, "ayer"),
            (6, "hace 6 días"),
            (7, "hace 1 semana"),
            (20, "hace 2 semanas"),
            (31, "hace 1 mes"),
            (90, "hace 3 meses"),
        ] {
            assert_eq!(last_run(Some(days)), format!("Última ejecución en segundo plano: {when}"));
        }
        let now = glib::DateTime::now_local().unwrap().to_unix() as u64;
        assert_eq!(days_since(now), Some(0));
        assert_eq!(days_since(now - 8 * 86_400), Some(8));
    }
}

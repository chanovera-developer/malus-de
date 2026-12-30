//! Filas de las dos listas: carpetas y notas.

use super::{dates, widgets};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Label, ListBoxRow, Orientation};
use malus_de_common::i18n::{t, tf};
use notes_core::doc::Summary;
use notes_core::library::{Place, Section};
use notes_core::store::Note;

#[derive(Debug, Clone, PartialEq)]
pub struct FolderRow {
    pub place: Place,
    pub name: String,
    pub icon: &'static str,
    pub count: Option<usize>,
}

pub struct FolderWidgets {
    pub row: ListBoxRow,
    pub count: Label,
    pub more: Button,
}

pub fn folder(data: &FolderRow) -> FolderWidgets {
    let line = GtkBox::builder().spacing(7).css_classes(["nt-folder"]).build();
    let icon = widgets::image(data.icon, 16);
    icon.add_css_class("nt-folder-icon");
    line.append(&icon);
    let name = widgets::line(&data.name, "nt-folder-name");
    name.set_hexpand(true);
    line.append(&name);
    let more = Button::builder().child(&widgets::image("more", 13)).has_frame(false).valign(Align::Center).css_classes(["nt-row-more"]).visible(false).build();
    line.append(&more);
    let count = widgets::label("", "nt-folder-count");
    line.append(&count);
    let row = malus_de_ui::list::selectable_row(&line);
    let hover = gtk4::EventControllerMotion::new();
    let (m, c) = (more.clone(), count.clone());
    hover.connect_enter(move |_, _, _| {
        m.set_visible(true);
        c.set_visible(false);
    });
    let (m, c) = (more.clone(), count.clone());
    hover.connect_leave(move |_| {
        m.set_visible(false);
        c.set_visible(true);
    });
    row.add_controller(hover);
    set_count(&count, data.count);
    FolderWidgets { row, count, more }
}

pub fn set_count(label: &Label, count: Option<usize>) {
    label.set_label(&count.map_or_else(String::new, |n| n.to_string()));
}

/// Lo que se ve de una nota en la lista.
#[derive(Debug, Clone, PartialEq)]
pub enum ListRow {
    Heading(String),
    Note { id: String, title: String, time: String, summary: String, pinned: bool, locked: bool, folder: Option<String> },
}

impl ListRow {
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Note { id, .. } => Some(id),
            Self::Heading(_) => None,
        }
    }

    /// Si basta con cambiar los textos de su fila.
    pub fn same_shape(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Heading(a), Self::Heading(b)) => a == b,
            (Self::Note { id: a, pinned: p, locked: l, folder: f, .. }, Self::Note { id: b, pinned: q, locked: m, folder: g, .. }) => {
                a == b && p == q && l == m && f.is_some() == g.is_some()
            }
            _ => false,
        }
    }
}

pub fn section_name(section: Section) -> Option<String> {
    match section {
        Section::Pinned => Some(t("notes.pinned").into()),
        Section::Date(group) => Some(dates::group_name(group)),
        Section::Rest => Some(t("notes.app_name").into()),
        Section::Plain => None,
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { t(one).to_string() } else { tf(many, &[("n", &n.to_string())]) }
}

pub fn count(n: usize) -> String {
    match n {
        0 => t("notes.none").to_string(),
        n => plural(n, "notes.count_one", "notes.count_many"),
    }
}

pub fn title_of(note: &Note) -> String {
    if note.title().is_empty() { t("notes.menu_new").to_string() } else { note.title().to_string() }
}

pub fn summary_of(note: &Note) -> String {
    if note.locked {
        return t("notes.locked").to_string();
    }
    match note.summary() {
        Summary::Text(text) => text.clone(),
        Summary::Handwritten => t("notes.handwritten").to_string(),
        Summary::Tables(n) => plural(*n, "notes.tables_one", "notes.tables_many"),
        Summary::Images(n) => plural(*n, "notes.images_one", "notes.images_many"),
        Summary::Files(n) => plural(*n, "notes.attached_one", "notes.attached_many"),
        Summary::Empty => t("notes.no_more_text").to_string(),
    }
}

pub fn heading(text: &str) -> ListBoxRow {
    let l = widgets::label(text, "nt-group");
    ListBoxRow::builder().child(&l).selectable(false).activatable(false).css_classes(["nt-group-row"]).build()
}

/// Las etiquetas de la fila que cambian: título, hora, resumen y carpeta.
pub struct NoteWidgets {
    pub row: ListBoxRow,
    pub labels: [Label; 4],
    /// Sitio de la miniatura.
    pub thumb: GtkBox,
}

pub fn note(data: &ListRow) -> Option<NoteWidgets> {
    let ListRow::Note { pinned, locked, folder, .. } = data else { return None };
    let line = GtkBox::builder().spacing(8).css_classes(["nt-note"]).build();
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).build();
    let top = GtkBox::new(Orientation::Horizontal, 4);
    let title = widgets::line("", "nt-note-title");
    title.set_hexpand(true);
    top.append(&title);
    for (on, icon) in [(*locked, "locked"), (*pinned, "pinned")] {
        if on {
            let i = widgets::image(icon, 12);
            i.add_css_class("nt-note-badge");
            top.append(&i);
        }
    }
    texts.append(&top);
    let below = GtkBox::new(Orientation::Horizontal, 6);
    let time = widgets::label("", "nt-note-time");
    let summary = widgets::line("", "nt-note-summary");
    summary.set_hexpand(true);
    below.append(&time);
    below.append(&summary);
    texts.append(&below);
    let place = GtkBox::new(Orientation::Horizontal, 4);
    let name = widgets::line("", "nt-note-summary");
    if folder.is_some() {
        let i = widgets::image("folder", 12);
        i.add_css_class("nt-note-badge");
        place.append(&i);
        place.append(&name);
        texts.append(&place);
    }
    line.append(&texts);
    let thumb = GtkBox::builder().valign(Align::Center).visible(false).build();
    line.append(&thumb);
    let row = malus_de_ui::list::selectable_row(&line);
    let out = NoteWidgets { row, labels: [title, time, summary, name], thumb };
    update(&out, data);
    Some(out)
}

pub fn update(widgets: &NoteWidgets, data: &ListRow) {
    if let ListRow::Note { title, time, summary, folder, .. } = data {
        let texts = [title.as_str(), time, summary, folder.as_deref().unwrap_or("")];
        for (label, text) in widgets.labels.iter().zip(texts) {
            if label.label() != text {
                label.set_label(text);
            }
        }
    }
}

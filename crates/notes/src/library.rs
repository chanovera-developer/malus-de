//! Carpetas, carpetas inteligentes, orden y búsqueda.

use crate::doc::{Block, Drawing, Kind, Style};
use crate::store::{Note, Store};
use crate::when::{self, Rule};
use crate::fold;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// La carpeta que siempre existe. Su nombre lo pone la app, en el idioma de cada uno.
pub const DEFAULT_FOLDER: &str = "notes";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum By {
    #[default]
    Edited,
    Created,
    Title,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    pub by: By,
    /// Lo más nuevo primero o, por título, de la A a la Z.
    pub forward: bool,
}

impl Default for Order {
    fn default() -> Self {
        Self { by: By::Edited, forward: true }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smart: Option<Smart>,
    /// Sin poner, lo de Configuración.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<Order>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by_date: Option<bool>,
}

/// Carpeta inteligente: las notas que cumplen sus filtros.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Smart {
    /// Basta con que cumpla uno.
    pub any: bool,
    pub filters: Vec<Filter>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TagMode {
    /// Todas las elegidas.
    #[default]
    All,
    /// Alguna de las elegidas.
    Any,
    /// Alguna etiqueta, la que sea.
    Tagged,
    Untagged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Checks {
    #[default]
    Any,
    Pending,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Files {
    #[default]
    Any,
    Images,
    Videos,
    Audio,
    Documents,
    Drawings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "kebab-case")]
pub enum Filter {
    Tags { mode: TagMode, tags: Vec<String> },
    Created { rule: Rule },
    Edited { rule: Rule },
    Checklists { checks: Checks },
    Attachments { files: Files },
    Folders { folders: Vec<String>, exclude: bool },
    Quick { yes: bool },
    Pinned { yes: bool },
    Locked { yes: bool },
}

impl Filter {
    /// Si le falta elegir algo para poder usarse.
    pub fn is_incomplete(&self) -> bool {
        match self {
            Self::Tags { mode, tags } => matches!(mode, TagMode::All | TagMode::Any) && tags.is_empty(),
            Self::Folders { folders, .. } => folders.is_empty(),
            _ => false,
        }
    }

    pub fn matches(&self, note: &Note, now: i64) -> bool {
        match self {
            Self::Tags { mode, tags } => {
                let has = |tag: &String| note.tags().iter().any(|t| t.to_lowercase() == tag.to_lowercase());
                match mode {
                    TagMode::All => !tags.is_empty() && tags.iter().all(has),
                    TagMode::Any => tags.iter().any(has),
                    TagMode::Tagged => !note.tags().is_empty(),
                    TagMode::Untagged => note.tags().is_empty(),
                }
            }
            Self::Created { rule } => rule.matches(note.created, now),
            Self::Edited { rule } => rule.matches(note.modified, now),
            Self::Checklists { checks } => {
                let mut boxes = note.blocks().iter().filter_map(Block::as_paragraph).filter(|p| p.style == Style::Check).peekable();
                boxes.peek().is_some()
                    && match checks {
                        Checks::Any => true,
                        Checks::Pending => boxes.any(|p| !p.checked),
                        Checks::Done => boxes.all(|p| p.checked),
                    }
            }
            Self::Attachments { files } => note.blocks().iter().any(|block| match block {
                Block::Drawing(Drawing { .. }) => matches!(files, Files::Any | Files::Drawings),
                Block::Attachment(a) => match files {
                    Files::Any => true,
                    Files::Images => a.kind() == Kind::Image,
                    Files::Videos => a.kind() == Kind::Video,
                    Files::Audio => a.kind() == Kind::Audio,
                    Files::Documents => a.kind() == Kind::Document,
                    Files::Drawings => false,
                },
                _ => false,
            }),
            Self::Folders { folders, exclude } => folders.contains(&note.folder) != *exclude,
            Self::Quick { yes } => note.quick == *yes,
            Self::Pinned { yes } => note.pinned == *yes,
            Self::Locked { yes } => note.locked == *yes,
        }
    }
}

impl Smart {
    pub fn matches(&self, note: &Note, now: i64) -> bool {
        if self.any {
            self.filters.iter().any(|f| f.matches(note, now))
        } else {
            !self.filters.is_empty() && self.filters.iter().all(|f| f.matches(note, now))
        }
    }
}

/// Lo que se puede elegir en la barra lateral.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    All,
    Folder(String),
    Trash,
}

/// Título de un grupo de la lista.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Pinned,
    Date(when::Group),
    /// Las demás, cuando hay ancladas y no se agrupa por fecha.
    Rest,
    /// Sin título.
    Plain,
}

fn compare(a: &Note, b: &Note, order: Order) -> Ordering {
    let ordering = match order.by {
        By::Edited => b.modified.cmp(&a.modified),
        By::Created => b.created.cmp(&a.created),
        By::Title => fold(a.title()).cmp(&fold(b.title())),
    };
    let ordering = if order.forward { ordering } else { ordering.reverse() };
    // Con el mismo valor, siempre en el mismo sitio.
    ordering.then_with(|| a.id.cmp(&b.id))
}

impl Store {
    pub fn contains(&self, place: &Place, note: &Note, now: i64) -> bool {
        if note.deleted.is_some() {
            return *place == Place::Trash;
        }
        match place {
            Place::All => true,
            Place::Trash => false,
            Place::Folder(id) => match self.folder(id).and_then(|f| f.smart.as_ref()) {
                Some(smart) => smart.matches(note, now),
                None => note.folder == *id,
            },
        }
    }

    pub fn count(&self, place: &Place, now: i64) -> usize {
        self.notes().filter(|n| self.contains(place, n, now)).count()
    }

    /// Las notas de un sitio, por grupos.
    pub fn list(&self, place: &Place, order: Order, by_date: bool, now: i64) -> Vec<(Section, Vec<String>)> {
        let mut notes: Vec<&Note> = self.notes().filter(|n| self.contains(place, n, now)).collect();
        notes.sort_by(|a, b| compare(a, b, order));
        let pins = *place != Place::Trash;
        let any_pinned = pins && notes.iter().any(|n| n.pinned);
        let mut out: Vec<(Section, Vec<String>)> = Vec::new();
        if any_pinned {
            out.push((Section::Pinned, notes.iter().filter(|n| n.pinned).map(|n| n.id.clone()).collect()));
        }
        for note in notes.into_iter().filter(|n| !pins || !n.pinned) {
            let section = match order.by {
                By::Edited if by_date => Section::Date(when::group(note.modified, now)),
                By::Created if by_date => Section::Date(when::group(note.created, now)),
                _ if any_pinned => Section::Rest,
                _ => Section::Plain,
            };
            match out.last_mut() {
                Some((last, ids)) if *last == section => ids.push(note.id.clone()),
                _ => out.push((section, vec![note.id.clone()])),
            }
        }
        out
    }

    /// Notas con todas las palabras, primero las que las tienen en el título. No mira en «Eliminadas».
    pub fn search(&self, query: &str) -> Vec<String> {
        let query = fold(query);
        let words: Vec<&str> = query.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<(bool, &Note)> = self
            .notes()
            .filter(|n| n.deleted.is_none() && words.iter().all(|w| n.folded().contains(w)))
            .map(|n| {
                let title = fold(n.title());
                (words.iter().all(|w| title.contains(w)), n)
            })
            .collect();
        found.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| compare(x, y, Order::default())));
        found.into_iter().map(|(_, n)| n.id.clone()).collect()
    }

    /// Todas las etiquetas en uso, por orden alfabético.
    pub fn all_tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = self.notes().filter(|n| n.deleted.is_none()).flat_map(|n| n.tags().iter().cloned()).collect();
        tags.sort_by_key(|t| (fold(t), t.clone()));
        tags.dedup_by_key(|t| t.to_lowercase());
        tags
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Attachment, Paragraph};

    const DAY: i64 = 86_400;

    fn store() -> Store {
        Store::empty(std::path::PathBuf::from("/nada"))
    }

    fn add(store: &mut Store, title: &str, body: &str, modified: i64) -> String {
        let id = store.create(DEFAULT_FOLDER, modified);
        store.set_blocks(&id, vec![Block::paragraph(Style::Title, title), Block::paragraph(Style::Body, body)], modified);
        id
    }

    #[test]
    fn groups_by_date_with_the_pinned_ones_first() {
        let now = when::now();
        let mut s = store();
        let old = add(&mut s, "Vieja", "", now - 2 * 366 * DAY);
        let a = add(&mut s, "Ana", "", now - 2);
        let b = add(&mut s, "Beto", "", now);
        let list = s.list(&Place::All, Order::default(), true, now);
        assert_eq!(list[0], (Section::Date(when::Group::Today), vec![b.clone(), a.clone()]));
        assert!(matches!(list[1].0, Section::Date(when::Group::Year(_))));

        s.set_pinned(&old, true);
        let list = s.list(&Place::All, Order { by: By::Title, forward: false }, true, now);
        assert_eq!(list, [(Section::Pinned, vec![old]), (Section::Rest, vec![b, a])]);
    }

    #[test]
    fn smart_folders() {
        let now = when::now();
        let mut s = store();
        let a = add(&mut s, "Obra", "#Casa #urgente", now - 40 * DAY);
        let b = add(&mut s, "Pan", "nada", now);
        s.set_blocks(
            &b,
            vec![Block::Paragraph(Paragraph { checked: true, ..Paragraph::new(Style::Check, "harina") }), Block::Attachment(Attachment { mime: "audio/wav".into(), ..Default::default() })],
            now,
        );
        let mut found = |any: bool, filters: Vec<Filter>| {
            let id = s.add_folder("x", Some(Smart { any, filters }));
            let list = s.list(&Place::Folder(id), Order::default(), false, now);
            list.into_iter().flat_map(|(_, ids)| ids).collect::<Vec<_>>()
        };
        let tag = |mode, tags: &[&str]| Filter::Tags { mode, tags: tags.iter().map(|t| t.to_string()).collect() };
        assert_eq!(found(false, vec![tag(TagMode::All, &["casa", "urgente"])]), [a.clone()]);
        assert!(found(false, vec![tag(TagMode::All, &["casa", "otra"])]).is_empty());
        assert_eq!(found(false, vec![tag(TagMode::Any, &["casa", "otra"])]), [a.clone()]);
        assert_eq!(found(false, vec![tag(TagMode::Untagged, &[])]), [b.clone()]);
        assert_eq!(found(false, vec![Filter::Checklists { checks: Checks::Done }, Filter::Attachments { files: Files::Audio }]), [b.clone()]);
        assert!(found(false, vec![Filter::Checklists { checks: Checks::Pending }]).is_empty());
        assert_eq!(found(true, vec![Filter::Edited { rule: Rule::Today }, tag(TagMode::Tagged, &[])]), [b.clone(), a.clone()]);
        assert_eq!(found(false, vec![Filter::Folders { folders: vec![DEFAULT_FOLDER.into()], exclude: true }]), [""; 0]);
        // Sin filtros no entra todo: no entra nada.
        assert!(found(false, vec![]).is_empty());
        assert!(tag(TagMode::Any, &[]).is_incomplete() && !tag(TagMode::Tagged, &[]).is_incomplete());
    }

    #[test]
    fn search_puts_titles_first_and_skips_the_trash() {
        let now = when::now();
        let mut s = store();
        let body = add(&mut s, "Viaje", "comprar un camión de juguete", now);
        let title = add(&mut s, "Camión rojo", "", now - 5 * DAY);
        let gone = add(&mut s, "Camión viejo", "", now);
        s.trash(&gone, now);
        assert_eq!(s.search("CAMION"), [title, body.clone()]);
        assert_eq!(s.search("jug viaj"), [body]);
        assert!(s.search("  ").is_empty());
        assert_eq!(s.list(&Place::Trash, Order::default(), false, now), [(Section::Plain, vec![gone])]);
    }

    #[test]
    fn all_tags_are_sorted_and_unique() {
        let mut s = store();
        add(&mut s, "a", "#zeta #Ábaco", 1);
        add(&mut s, "b", "#ábaco #beta", 2);
        let tags = s.all_tags();
        assert_eq!(tags.len(), 3);
        assert_eq!((tags[1].as_str(), tags[2].as_str()), ("beta", "zeta"));
    }
}

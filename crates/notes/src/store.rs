//! Las notas en disco: una carpeta por nota (ADR 0029, punto 2).
//!
//! [`Store`] trabaja en memoria y apunta lo que hay que escribir en [`Op`]; quien lo usa lo hace en otro
//! hilo, en orden.

use crate::doc::{self, Block, Summary};
use crate::library::{Folder, Smart, DEFAULT_FOLDER};
use crate::{fold, new_id};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// Lo que dura una nota en «Eliminadas».
pub const TRASH_DAYS: i64 = 30;
const DAY: i64 = 86_400;

/// Lo que se calcula del contenido, para no hacerlo con cada búsqueda.
#[derive(Debug, Clone, PartialEq)]
struct Index {
    summary: Summary,
    tags: Vec<String>,
    folded: String,
}

impl Default for Index {
    fn default() -> Self {
        Self { summary: Summary::Empty, tags: Vec::new(), folded: String::new() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub id: String,
    pub folder: String,
    title: String,
    pub created: i64,
    pub modified: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted: Option<i64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub quick: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    blocks: Vec<Block>,
    /// Campos de una versión más nueva.
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
    #[serde(skip)]
    index: Index,
}

impl Note {
    /// Vacío si no tiene texto: la app pone «Nueva nota».
    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn summary(&self) -> &Summary {
        &self.index.summary
    }

    pub fn tags(&self) -> &[String] {
        &self.index.tags
    }

    pub(crate) fn folded(&self) -> &str {
        &self.index.folded
    }

    fn reindex(&mut self) {
        // De una bloqueada solo se sabe lo que tiene a la vista.
        if self.locked && self.blocks.is_empty() {
            self.index = Index { folded: fold(&self.title), ..Index::default() };
            return;
        }
        self.title = doc::title(&self.blocks).unwrap_or_default();
        self.index = Index {
            summary: doc::summary(&self.blocks),
            tags: doc::tags(&self.blocks),
            folded: fold(&doc::plain_text(&self.blocks)),
        };
    }
}

/// Algo que hacer en el disco.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Write { path: PathBuf, bytes: Vec<u8> },
    Remove(PathBuf),
    /// Copia los adjuntos de una nota a otra.
    CopyFiles { from: PathBuf, to: PathBuf },
}

/// Crea la carpeta, con las de encima, a la vista solo de su dueño.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

fn make_dir(dir: &Path) -> io::Result<()> {
    private_dir(dir)
}

/// Escribe en un archivo aparte y lo pone en su sitio de una vez: un corte deja lo que había.
pub fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        make_dir(dir)?;
    }
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".tmp");
    let temporary = path.with_file_name(name);
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_data()?;
    std::fs::rename(&temporary, path)
}

impl Op {
    pub fn run(&self) -> io::Result<()> {
        match self {
            Self::Write { path, bytes } => write_file(path, bytes),
            Self::Remove(path) => {
                let gone = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
                match gone {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                    _ => Ok(()),
                }
            }
            Self::CopyFiles { from, to } => {
                let entries = match std::fs::read_dir(from) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                    entries => entries?,
                };
                make_dir(to)?;
                for entry in entries {
                    let entry = entry?;
                    if entry.file_type()?.is_file() {
                        std::fs::copy(entry.path(), to.join(entry.file_name()))?;
                    }
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct LibraryFile {
    folders: Vec<Folder>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Default)]
pub struct Store {
    dir: PathBuf,
    notes: HashMap<String, Note>,
    library: LibraryFile,
    ops: Vec<Op>,
    /// Notas que no se han podido leer. Se dejan como están.
    pub broken: Vec<PathBuf>,
}

/// La carpeta de las notas: `MALUS_NOTES_DIR` o la de datos del usuario.
pub fn default_dir() -> PathBuf {
    std::env::var_os("MALUS_NOTES_DIR").map_or_else(|| glib::user_data_dir().join("malus-de/notes"), PathBuf::from)
}

/// Un identificador es una carpeta nuestra: nada de rutas.
fn is_id(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Un adjunto está siempre dentro de la carpeta de su nota.
fn is_file_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

/// Un nombre que no esté en la carpeta: «foto.png», «foto 2.png»…
pub fn free_name(dir: &Path, name: &str) -> String {
    let clean: String = name.chars().map(|c| if c == '/' || c.is_control() { '-' } else { c }).collect();
    let clean = clean.trim_start_matches('.').trim();
    let clean = if clean.is_empty() { "archivo" } else { clean };
    let (stem, extension) = match clean.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (clean, String::new()),
    };
    // El sistema admite 255 bytes por nombre.
    let mut end = stem.len().min(180);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let stem = &stem[..end];
    (1..)
        .map(|n| if n == 1 { format!("{stem}{extension}") } else { format!("{stem} {n}{extension}") })
        .find(|name| !dir.join(name).exists())
        .expect("algún número está libre")
}

impl Store {
    /// Sin leer nada.
    pub fn empty(dir: PathBuf) -> Self {
        Self { dir, ..Self::default() }
    }

    /// Lee todas las notas. Las que llevan más de 30 días eliminadas y los adjuntos que ya no usa ninguna
    /// quedan apuntados para borrarse.
    pub fn load(dir: PathBuf, now: i64) -> io::Result<Self> {
        let mut store = Self::empty(dir);
        match std::fs::read(store.dir.join("library.json")) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(library) => store.library = library,
                Err(e) => {
                    tracing::warn!("No se entiende la lista de carpetas: {e}");
                    store.broken.push(store.dir.join("library.json"));
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let entries = match std::fs::read_dir(store.dir.join("notes")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(store),
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            let id = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path().join("note.json");
            if !is_id(&id) || !path.is_file() {
                continue;
            }
            let note = std::fs::read(&path).and_then(|bytes| serde_json::from_slice::<Note>(&bytes).map_err(io::Error::from));
            match note {
                Ok(note) if note.deleted.is_some_and(|t| now - t > TRASH_DAYS * DAY) => store.ops.push(Op::Remove(entry.path())),
                Ok(mut note) => {
                    note.id.clone_from(&id);
                    note.reindex();
                    store.find_orphans(&note);
                    store.notes.insert(id, note);
                }
                Err(e) => {
                    tracing::warn!("No se puede leer la nota {id}: {e}");
                    store.broken.push(path);
                }
            }
        }
        // Una nota nunca se queda sin sitio donde verla.
        let folders: HashSet<String> = store.library.folders.iter().filter(|f| f.smart.is_none()).map(|f| f.id.clone()).collect();
        for note in store.notes.values_mut().filter(|n| !folders.contains(&n.folder)) {
            note.folder = DEFAULT_FOLDER.into();
        }
        Ok(store)
    }

    fn find_orphans(&mut self, note: &Note) {
        if note.locked || note.blocks.iter().any(|b| matches!(b, Block::Unknown(_))) {
            return;
        }
        let used: HashSet<String> = note
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Attachment(a) => Some(a.file.clone()),
                Block::Drawing(d) => Some(d.file()),
                _ => None,
            })
            .collect();
        let Ok(files) = std::fs::read_dir(self.files_dir(&note.id)) else { return };
        for file in files.flatten() {
            if file.file_name().to_str().is_some_and(|name| !used.contains(name)) {
                self.ops.push(Op::Remove(file.path()));
            }
        }
    }

    /// Lo que falta por escribir, en orden.
    pub fn take_ops(&mut self) -> Vec<Op> {
        std::mem::take(&mut self.ops)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn note_dir(&self, id: &str) -> PathBuf {
        self.dir.join("notes").join(id)
    }

    pub fn body_enc(&self, id: &str) -> PathBuf {
        self.note_dir(id).join("body.enc")
    }

    pub fn files_dir(&self, id: &str) -> PathBuf {
        self.note_dir(id).join("files")
    }

    /// Ruta de un adjunto. `None` si el nombre se sale de la carpeta de la nota.
    pub fn file(&self, id: &str, name: &str) -> Option<PathBuf> {
        (is_id(id) && is_file_name(name)).then(|| self.files_dir(id).join(name))
    }

    pub fn notes(&self) -> impl Iterator<Item = &Note> {
        self.notes.values()
    }

    pub fn note(&self, id: &str) -> Option<&Note> {
        self.notes.get(id)
    }

    fn save_note(&mut self, id: &str) {
        let Some(note) = self.notes.get(id) else { return };
        let path = self.note_dir(id).join("note.json");
        match serde_json::to_vec(note) {
            Ok(bytes) => {
                // De una misma nota basta con lo último.
                self.ops.retain(|op| !matches!(op, Op::Write { path: p, .. } if *p == path));
                self.ops.push(Op::Write { path, bytes });
            }
            Err(e) => tracing::error!("No se puede guardar la nota {id}: {e}"),
        }
    }

    fn save_library(&mut self) {
        let path = self.dir.join("library.json");
        // Uno ilegible se aparta antes de escribir encima.
        if let Some(at) = self.broken.iter().position(|p| *p == path) {
            self.broken.remove(at);
            let _ = std::fs::rename(&path, path.with_extension("json.old"));
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.library) {
            self.ops.retain(|op| !matches!(op, Op::Write { path: p, .. } if *p == path));
            self.ops.push(Op::Write { path, bytes });
        }
    }

    fn edit(&mut self, id: &str, f: impl FnOnce(&mut Note)) -> bool {
        let Some(note) = self.notes.get_mut(id) else { return false };
        let before = note.clone();
        f(note);
        if *note == before {
            return false;
        }
        self.save_note(id);
        true
    }

    /// Una nota vacía. No se escribe hasta que tenga algo.
    pub fn create(&mut self, folder: &str, now: i64) -> String {
        let folder = self.folder(folder).filter(|f| f.smart.is_none()).map_or(DEFAULT_FOLDER, |f| &f.id).to_string();
        let id = new_id();
        self.notes.insert(id.clone(), Note { id: id.clone(), folder, created: now, modified: now, ..Note::default() });
        id
    }

    /// Cambia el contenido. Dice si era distinto; si no, la fecha no se toca.
    pub fn set_blocks(&mut self, id: &str, blocks: Vec<Block>, now: i64) -> bool {
        self.edit(id, |note| {
            if note.blocks != blocks {
                note.blocks = blocks;
                note.modified = now;
                note.reindex();
            }
        })
    }

    /// Para cambios en un dibujo, que está en su propio archivo.
    pub fn touch(&mut self, id: &str, now: i64) {
        self.edit(id, |note| note.modified = now);
    }

    /// Quita la nota si no tiene nada. Dice si la ha quitado.
    pub fn drop_if_empty(&mut self, id: &str) -> bool {
        let empty = self.notes.get(id).is_some_and(|n| !n.locked && doc::is_empty(&n.blocks));
        if empty {
            self.erase(id);
        }
        empty
    }

    pub fn set_pinned(&mut self, id: &str, pinned: bool) {
        self.edit(id, |note| note.pinned = pinned);
    }

    pub fn set_quick(&mut self, id: &str) {
        self.edit(id, |note| note.quick = true);
    }

    pub fn move_to(&mut self, id: &str, folder: &str) {
        let real = folder == DEFAULT_FOLDER || self.folder(folder).is_some_and(|f| f.smart.is_none());
        if real {
            self.edit(id, |note| {
                note.folder = folder.into();
                note.deleted = None;
            });
        }
    }

    pub fn duplicate(&mut self, id: &str, now: i64) -> Option<String> {
        let mut copy = self.notes.get(id)?.clone();
        copy.id = new_id();
        copy.pinned = false;
        copy.deleted = None;
        copy.created = now;
        copy.modified = now;
        let new = copy.id.clone();
        self.ops.push(Op::CopyFiles { from: self.files_dir(id), to: self.files_dir(&new) });
        self.notes.insert(new.clone(), copy);
        self.save_note(&new);
        Some(new)
    }

    /// A «Eliminadas».
    pub fn trash(&mut self, id: &str, now: i64) {
        self.edit(id, |note| note.deleted = Some(now));
    }

    /// Bloquea una nota cifrando sus bloques en `body.enc` y vaciando los bloques en claro de `note.json`.
    pub fn lock_note(&mut self, id: &str, master: &crate::crypto::MasterKey, now: i64) -> io::Result<()> {
        let blocks = self.notes.get(id).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, id))?.blocks.clone();
        let enc = crate::crypto::encrypt_blocks(master, id, &blocks)?;
        let enc_path = self.body_enc(id);
        self.ops.retain(|op| !matches!(op, Op::Write { path, .. } if *path == enc_path));
        self.ops.push(Op::Write { path: enc_path, bytes: enc });
        self.edit(id, |note| {
            if note.title.is_empty() {
                note.title = doc::title(&note.blocks).unwrap_or_default();
            }
            note.locked = true;
            note.blocks.clear();
            note.modified = now;
            note.reindex();
        });
        Ok(())
    }

    /// Guarda cambios en una nota bloqueada (solo se escribe en `body.enc`, nunca en claro).
    pub fn save_locked_blocks(&mut self, id: &str, blocks: Vec<Block>, master: &crate::crypto::MasterKey, now: i64) -> io::Result<()> {
        let enc = crate::crypto::encrypt_blocks(master, id, &blocks)?;
        let enc_path = self.body_enc(id);
        self.ops.retain(|op| !matches!(op, Op::Write { path, .. } if *path == enc_path));
        self.ops.push(Op::Write { path: enc_path, bytes: enc });
        let title = doc::title(&blocks).unwrap_or_default();
        self.edit(id, |note| {
            note.title = title;
            note.modified = now;
            note.reindex();
        });
        Ok(())
    }

    /// Lee los bloques cifrados de una nota bloqueada.
    pub fn read_locked_blocks(&self, id: &str, master: &crate::crypto::MasterKey) -> io::Result<Vec<Block>> {
        let enc_path = self.body_enc(id);
        // Si todavía hay una escritura pendiente en la cola, leerla de memoria.
        if let Some(Op::Write { bytes, .. }) = self.ops.iter().rev().find(|op| matches!(op, Op::Write { path, .. } if *path == enc_path)) {
            return crate::crypto::decrypt_blocks(master, id, bytes);
        }
        let raw = std::fs::read(&enc_path)?;
        crate::crypto::decrypt_blocks(master, id, &raw)
    }

    /// Quita el bloqueo de una nota: descifra `body.enc`, vuelve a guardar en `note.json` y borra `body.enc`.
    pub fn unlock_note(&mut self, id: &str, master: &crate::crypto::MasterKey, now: i64) -> io::Result<()> {
        let blocks = self.read_locked_blocks(id, master)?;
        let enc_path = self.body_enc(id);
        self.ops.retain(|op| !matches!(op, Op::Write { path, .. } if *path == enc_path));
        self.ops.push(Op::Remove(enc_path));
        self.edit(id, |note| {
            note.locked = false;
            note.blocks = blocks;
            note.modified = now;
            note.reindex();
        });
        Ok(())
    }

    /// De vuelta a su carpeta, si todavía existe.
    pub fn restore(&mut self, id: &str) {
        let folder = self.notes.get(id).map(|n| n.folder.clone()).filter(|f| self.folder(f).is_some());
        self.move_to(id, &folder.unwrap_or_else(|| DEFAULT_FOLDER.into()));
    }

    /// Para siempre.
    pub fn erase(&mut self, id: &str) {
        if self.notes.remove(id).is_some() {
            let dir = self.note_dir(id);
            self.ops.retain(|op| !matches!(op, Op::Write { path, .. } if path.starts_with(&dir)));
            self.ops.push(Op::Remove(dir));
        }
    }

    pub fn folders(&self) -> &[Folder] {
        &self.library.folders
    }

    pub fn folder(&self, id: &str) -> Option<&Folder> {
        self.library.folders.iter().find(|f| f.id == id)
    }

    pub fn add_folder(&mut self, name: &str, smart: Option<Smart>) -> String {
        let id = new_id();
        self.library.folders.push(Folder { id: id.clone(), name: name.trim().into(), smart, ..Folder::default() });
        self.save_library();
        id
    }

    /// Cambia una carpeta. La de siempre se apunta la primera vez que se le cambia algo.
    pub fn edit_folder(&mut self, id: &str, f: impl FnOnce(&mut Folder)) {
        if self.folder(id).is_none() && id == DEFAULT_FOLDER {
            self.library.folders.insert(0, Folder { id: id.into(), ..Folder::default() });
        }
        if let Some(folder) = self.library.folders.iter_mut().find(|f| f.id == id) {
            f(folder);
            self.save_library();
        }
    }

    /// Pone la carpeta en otro lugar de la lista.
    pub fn move_folder(&mut self, id: &str, to: usize) {
        if let Some(from) = self.library.folders.iter().position(|f| f.id == id) {
            let folder = self.library.folders.remove(from);
            let to = to.min(self.library.folders.len());
            self.library.folders.insert(to, folder);
            self.save_library();
        }
    }

    /// Quita la carpeta; sus notas van a «Eliminadas». La de siempre no se puede quitar.
    pub fn remove_folder(&mut self, id: &str, now: i64) {
        let Some(at) = self.library.folders.iter().position(|f| f.id == id).filter(|_| id != DEFAULT_FOLDER) else { return };
        let folder = self.library.folders.remove(at);
        self.save_library();
        if folder.smart.is_some() {
            return;
        }
        let inside: Vec<String> = self.notes.values().filter(|n| n.folder == id).map(|n| n.id.clone()).collect();
        for note in inside {
            self.edit(&note, |n| {
                n.folder = DEFAULT_FOLDER.into();
                n.deleted = n.deleted.or(Some(now));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Attachment, Style};

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("malus-notas-{}", new_id())))
        }

        fn load(&self, now: i64) -> Store {
            Store::load(self.0.clone(), now).unwrap()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn flush(store: &mut Store) {
        for op in store.take_ops() {
            op.run().unwrap();
        }
    }

    fn write(store: &mut Store, text: &str) -> String {
        let id = store.create(DEFAULT_FOLDER, 100);
        store.set_blocks(&id, vec![Block::paragraph(Style::Title, text)], 200);
        id
    }

    #[test]
    fn what_is_written_is_read_back() {
        let dir = Dir::new();
        let mut store = dir.load(0);
        let folder = store.add_folder(" Obra ", None);
        let id = write(&mut store, "Hola");
        store.move_to(&id, &folder);
        store.set_pinned(&id, true);
        flush(&mut store);

        let again = dir.load(0);
        let note = again.note(&id).unwrap();
        assert_eq!((note.title(), note.folder.as_str(), note.pinned, note.created, note.modified), ("Hola", folder.as_str(), true, 100, 200));
        assert_eq!(again.folder(&folder).unwrap().name, "Obra");
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(dir.0.clone()), mode(store.note_dir(&id).join("note.json"))), (0o700, 0o600));
    }

    #[test]
    fn an_unreadable_note_does_not_stop_the_others() {
        let dir = Dir::new();
        let mut store = dir.load(0);
        let (good, bad) = (write(&mut store, "Bien"), write(&mut store, "Mal"));
        flush(&mut store);
        let path = store.note_dir(&bad).join("note.json");
        std::fs::write(&path, "{").unwrap();
        let again = dir.load(0);
        assert!(again.note(&good).is_some() && again.note(&bad).is_none());
        assert_eq!(again.broken, [path.clone()]);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{");
    }

    #[test]
    fn fields_of_a_newer_version_survive() {
        let dir = Dir::new();
        let path = dir.0.join("notes/abc/note.json");
        write_file(&path, br#"{"id":"abc","folder":"notes","shared":{"with":2},"blocks":[]}"#).unwrap();
        let mut store = dir.load(0);
        store.set_pinned("abc", true);
        flush(&mut store);
        assert!(std::fs::read_to_string(path).unwrap().contains(r#""shared":{"with":2}"#));
    }

    #[test]
    fn the_trash_empties_itself_after_thirty_days() {
        let dir = Dir::new();
        let mut store = dir.load(0);
        let (old, new) = (write(&mut store, "Vieja"), write(&mut store, "Nueva"));
        store.trash(&old, 0);
        store.trash(&new, 2 * DAY);
        flush(&mut store);
        let mut again = dir.load(31 * DAY);
        assert!(again.note(&old).is_none() && again.note(&new).is_some());
        flush(&mut again);
        assert!(!store.note_dir(&old).exists() && store.note_dir(&new).exists());
        again.restore(&new);
        assert_eq!(again.note(&new).unwrap().deleted, None);
    }

    #[test]
    fn empty_notes_leave_no_trace() {
        let dir = Dir::new();
        let mut store = dir.load(0);
        let id = store.create("otra", 0);
        assert_eq!(store.note(&id).unwrap().folder, DEFAULT_FOLDER);
        store.set_blocks(&id, vec![Block::paragraph(Style::Title, " ")], 1);
        assert!(store.drop_if_empty(&id));
        flush(&mut store);
        assert!(!store.note_dir(&id).exists());
        let kept = write(&mut store, "algo");
        assert!(!store.drop_if_empty(&kept));
    }

    #[test]
    fn the_same_content_does_not_change_the_date() {
        let mut store = Store::empty("/nada".into());
        let id = write(&mut store, "a");
        assert!(!store.set_blocks(&id, vec![Block::paragraph(Style::Title, "a")], 999));
        assert_eq!(store.note(&id).unwrap().modified, 200);
        store.set_blocks(&id, vec![Block::paragraph(Style::Title, "b")], 300);
        // Dos cambios seguidos se escriben una vez.
        assert_eq!(store.take_ops().len(), 1);
    }

    #[test]
    fn removing_a_folder_sends_its_notes_to_the_trash() {
        let mut store = Store::empty("/nada".into());
        let folder = store.add_folder("x", None);
        let id = write(&mut store, "a");
        store.move_to(&id, &folder);
        store.remove_folder(&folder, 50);
        assert!(store.folder(&folder).is_none());
        assert_eq!((store.note(&id).unwrap().deleted, store.note(&id).unwrap().folder.as_str()), (Some(50), DEFAULT_FOLDER));
        store.remove_folder(DEFAULT_FOLDER, 50);
        store.edit_folder(DEFAULT_FOLDER, |f| f.by_date = Some(false));
        store.remove_folder(DEFAULT_FOLDER, 50);
        assert_eq!(store.folder(DEFAULT_FOLDER).unwrap().by_date, Some(false));
    }

    #[test]
    fn copies_have_their_own_files_and_unused_ones_go() {
        let dir = Dir::new();
        let mut store = dir.load(0);
        let id = write(&mut store, "a");
        store.set_blocks(&id, vec![Block::Attachment(Attachment { file: "a.txt".into(), name: "a.txt".into(), ..Default::default() })], 1);
        flush(&mut store);
        for name in ["a.txt", "sobra.txt"] {
            write_file(&store.file(&id, name).unwrap(), b"x").unwrap();
        }
        let copy = store.duplicate(&id, 5).unwrap();
        flush(&mut store);
        assert!(store.file(&copy, "a.txt").unwrap().exists());
        let mut again = dir.load(0);
        flush(&mut again);
        let exists = |name: &str| store.file(&id, name).unwrap().exists();
        assert!(exists("a.txt") && !exists("sobra.txt"));
    }

    #[test]
    fn file_names_stay_inside_the_note() {
        let store = Store::empty("/n".into());
        assert!(store.file("a", "../b").is_none() && store.file("../a", "b").is_none() && store.file("a", "..").is_none());
        let dir = Dir::new();
        assert_eq!(free_name(&dir.0, "../../x/y.png"), "-..-x-y.png");
        write_file(&dir.0.join("foto.png"), b"").unwrap();
        assert_eq!(free_name(&dir.0, "foto.png"), "foto 2.png");
        assert_eq!(free_name(&dir.0, "..."), "archivo");
        assert!(free_name(&dir.0, &format!("{}.txt", "ñ".repeat(300))).len() < 200);
    }
}

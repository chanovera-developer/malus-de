//! La bandeja de paso: archivos, enlaces y textos que se sueltan ahí un momento para sacarlos después
//! todos juntos. La enseñan el estante flotante, su widget y la app Portapapeles.
//!
//! Los archivos no se copian: se guarda dónde están. Lo que llega sin archivo (una imagen de una página,
//! un ZIP hecho aquí) vive en `~/.local/share/malus-de/shelf/files`, y el índice, al lado, en `shelf.json`.
//! Las preferencias están en `~/.config/malus-de/shelf.toml`.

use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Formato que marca lo que sale de la bandeja, para que no vuelva a entrar en ella.
pub const DRAG_MIME: &str = "application/x-malus-shelf";
/// Más que estos no caben: los nuevos no entran.
pub const MAX_ITEMS: usize = 200;
/// Un texto más largo se corta.
const MAX_TEXT: usize = 256 * 1024;
/// Lo que sigue en el disco un archivo propio después de salir de la bandeja: la app que lo recibe puede
/// tardar en leerlo.
const LEFTOVER_LIFETIME: Duration = Duration::from_secs(60 * 60);

/// Lo que se guarda de un elemento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ShelfContent {
    File(PathBuf),
    Link(String),
    Text(String),
}

impl ShelfContent {
    /// Un texto suelto: enlace, si es solo eso.
    pub fn from_text(text: &str) -> Option<Self> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        let link = !trimmed.contains(char::is_whitespace)
            && ["http://", "https://"].iter().any(|p| lower.len() > p.len() && lower.starts_with(p));
        if link {
            return Some(Self::Link(trimmed.to_string()));
        }
        let mut end = text.len().min(MAX_TEXT);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Some(Self::Text(text[..end].to_string()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShelfItem {
    pub id: u64,
    /// Cuándo entró (Unix).
    pub added: i64,
    #[serde(flatten)]
    pub content: ShelfContent,
}

impl ShelfItem {
    pub fn path(&self) -> Option<&Path> {
        match &self.content {
            ShelfContent::File(path) => Some(path),
            _ => None,
        }
    }

    /// Cómo se llama en la bandeja: el nombre del archivo, el sitio del enlace o el principio del texto.
    pub fn title(&self) -> String {
        match &self.content {
            ShelfContent::File(path) => path
                .file_name()
                .map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned()),
            ShelfContent::Link(url) => {
                let host = url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or(url);
                host.rsplit('@').next().unwrap_or(host).trim_start_matches("www.").to_string()
            }
            ShelfContent::Text(text) => text.split_whitespace().take(12).collect::<Vec<_>>().join(" ").chars().take(80).collect(),
        }
    }

    /// Se puede usar ahora: un archivo movido, borrado o en un disco sin montar no.
    pub fn is_available(&self) -> bool {
        self.path().is_none_or(|p| p.symlink_metadata().is_ok())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shelf {
    pub items: Vec<ShelfItem>,
}

impl Shelf {
    /// La añade al final si no estaba. Devuelve su número.
    pub fn add(&mut self, content: ShelfContent, now: i64) -> Option<u64> {
        if let Some(old) = self.items.iter().find(|i| i.content == content) {
            return Some(old.id);
        }
        if self.items.len() >= MAX_ITEMS {
            return None;
        }
        let id = self.items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        self.items.push(ShelfItem { id, added: now, content });
        Some(id)
    }

    pub fn remove(&mut self, ids: &[u64]) {
        self.items.retain(|i| !ids.contains(&i.id));
    }

    /// Quita lo que entró antes de `midnight` (Unix). Devuelve si había algo.
    pub fn drop_older(&mut self, midnight: i64) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.added >= midnight);
        self.items.len() != before
    }
}

/// Dónde se guarda. Las pruebas usan otra carpeta.
#[derive(Debug, Clone)]
pub struct ShelfStore {
    dir: PathBuf,
}

impl ShelfStore {
    pub fn new() -> Self {
        let data = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into())).join(".local/share")
        });
        Self::at(data.join("malus-de/shelf"))
    }

    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn index(&self) -> PathBuf {
        self.dir.join("shelf.json")
    }

    /// Carpeta de los archivos propios, creada y solo del usuario.
    pub fn files_dir(&self) -> io::Result<PathBuf> {
        let dir = self.dir.join("files");
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        Ok(dir)
    }

    /// Todo lo guardado, esté disponible o no.
    fn read(&self) -> Shelf {
        let raw = fs::read_to_string(self.index()).unwrap_or_default();
        serde_json::from_str(&raw).unwrap_or_default()
    }

    /// Lo que se puede enseñar.
    pub fn load(&self) -> Shelf {
        let mut shelf = self.read();
        shelf.items.retain(ShelfItem::is_available);
        shelf
    }

    /// Lo cambia y lo guarda. La bandeja la tocan varios procesos: mientras uno escribe, los demás esperan.
    pub fn edit<R>(&self, change: impl FnOnce(&mut Shelf) -> R) -> io::Result<R> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.dir)?;
        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(self.dir.join(".lock"))?;
        // SAFETY: el descriptor sigue abierto hasta el final de la función, que es cuando se suelta.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let before = self.read();
        let mut shelf = before.clone();
        let out = change(&mut shelf);
        // Un archivo que ya no está se olvida; si falta su carpeta, puede ser un disco sin montar.
        shelf.items.retain(|i| i.is_available() || i.path().and_then(Path::parent).is_some_and(|dir| !dir.exists()));
        if shelf != before {
            let raw = serde_json::to_string_pretty(&shelf).map_err(io::Error::other)?;
            crate::config::write_file_atomic_if_changed(&self.index(), &raw)?;
        }
        self.sweep(&shelf);
        Ok(out)
    }

    /// Borra los archivos propios que ya no están en la bandeja, pasado un rato.
    fn sweep(&self, shelf: &Shelf) {
        for entry in fs::read_dir(self.dir.join("files")).into_iter().flatten().flatten() {
            let path = entry.path();
            let kept = shelf.items.iter().any(|i| i.path() == Some(&path));
            let recent = entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|at| at.elapsed().map_or(true, |age| age < LEFTOVER_LIFETIME));
            if !kept && !recent {
                let _ = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
            }
        }
    }

    /// Quita `ids`. Los archivos propios empiezan ahora su última hora.
    pub fn remove(&self, ids: &[u64]) -> io::Result<()> {
        let own = self.dir.join("files");
        self.edit(|shelf| {
            for item in shelf.items.iter().filter(|i| ids.contains(&i.id)) {
                if let Some(path) = item.path().filter(|p| p.starts_with(&own)) {
                    let _ = fs::File::options().append(true).open(path).and_then(|f| f.set_modified(SystemTime::now()));
                }
            }
            shelf.remove(ids);
        })
    }

    pub fn add_all(&self, contents: Vec<ShelfContent>) -> io::Result<Vec<u64>> {
        self.edit(|shelf| contents.into_iter().filter_map(|c| shelf.add(c, now())).collect())
    }

    /// Un nombre libre en la carpeta de archivos propios: `name`, o con un número si ya hay uno.
    pub fn free_path(&self, name: &str) -> io::Result<PathBuf> {
        let dir = self.files_dir()?;
        let name: String = name.chars().map(|c| if c == '/' || c.is_control() { '-' } else { c }).collect();
        let (stem, ext) = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
            _ => (name.clone(), String::new()),
        };
        let free = std::iter::once(dir.join(&name))
            .chain((2..).map(|n| dir.join(format!("{stem} {n}{ext}"))))
            .find(|p| p.symlink_metadata().is_err());
        free.ok_or_else(|| io::Error::from(io::ErrorKind::AlreadyExists))
    }
}

impl Default for ShelfStore {
    fn default() -> Self {
        Self::new()
    }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Cuándo sale sola al arrastrar algo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShelfReveal {
    /// Al agitar el puntero con lo que se arrastra.
    #[default]
    Shake,
    /// Con cualquier arrastre, en el borde de la pantalla.
    Drag,
    Never,
}

/// Dónde se dejó el estante: pantalla y esquina (px lógicos).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShelfPlace {
    pub display: String,
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShelfConfig {
    pub reveal: ShelfReveal,
    /// Lo que se saca arrastrando se queda también en la bandeja.
    pub keep_dragged: bool,
    /// Cada día empieza vacía.
    pub empty_daily: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<ShelfPlace>,
}

impl Default for ShelfConfig {
    fn default() -> Self {
        Self { reveal: ShelfReveal::Shake, keep_dragged: false, empty_daily: false, place: None }
    }
}

impl ShelfConfig {
    pub fn path() -> PathBuf {
        crate::widgets::WidgetsConfig::path().with_file_name("shelf.toml")
    }

    pub fn load() -> Self {
        fs::read_to_string(Self::path()).ok().and_then(|raw| toml::from_str(&raw).ok()).unwrap_or_default()
    }

    /// Cambia lo guardado, sin pisar lo que haya cambiado otro proceso.
    pub fn edit(change: impl FnOnce(&mut Self)) -> io::Result<()> {
        let mut cfg = Self::load();
        change(&mut cfg);
        let raw = toml::to_string_pretty(&cfg).map_err(io::Error::other)?;
        crate::config::write_file_atomic_if_changed(&Self::path(), &raw).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> (ShelfStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!("malus-shelf-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        (ShelfStore::at(dir.join("shelf")), dir)
    }

    fn age(path: &Path) {
        let old = SystemTime::now() - LEFTOVER_LIFETIME * 2;
        fs::File::options().append(true).open(path).unwrap().set_modified(old).unwrap();
    }

    #[test]
    fn a_dropped_text_is_a_link_only_when_it_is_nothing_else() {
        assert_eq!(ShelfContent::from_text(" https://malus.test/a \n"), Some(ShelfContent::Link("https://malus.test/a".into())));
        assert!(matches!(ShelfContent::from_text("mira https://malus.test"), Some(ShelfContent::Text(_))));
        assert_eq!(ShelfContent::from_text(" \n "), None);
        let long = "ñ".repeat(MAX_TEXT);
        assert!(matches!(ShelfContent::from_text(&long), Some(ShelfContent::Text(t)) if t.len() == MAX_TEXT));
    }

    #[test]
    fn items_are_named_after_what_they_are() {
        let name = |content| ShelfItem { id: 1, added: 0, content }.title();
        assert_eq!(name(ShelfContent::File("/a/Mi foto.png".into())), "Mi foto.png");
        assert_eq!(name(ShelfContent::Link("https://www.malus.test/uno?a=b".into())), "malus.test");
        assert_eq!(name(ShelfContent::Link("https://ana:clave@malus.test:80".into())), "malus.test:80");
        assert_eq!(name(ShelfContent::Text("  uno\n\ndos ".into())), "uno dos");
    }

    #[test]
    fn it_remembers_things_once_and_only_while_they_exist() {
        let (store, dir) = store("once");
        let file = dir.join("a.txt");
        fs::write(&file, "a").unwrap();
        let away = ShelfContent::File(dir.join("sin-montar/b.txt"));
        let ids = store.add_all(vec![ShelfContent::File(file.clone()), ShelfContent::Text("hola".into()), away]).unwrap();
        assert_eq!(ids, [1, 2, 3]);
        assert_eq!(store.add_all(vec![ShelfContent::Text("hola".into())]).unwrap(), [2]);
        // El del disco que falta no se enseña, pero vuelve con él.
        assert_eq!(store.load().items.iter().map(|i| i.id).collect::<Vec<_>>(), [1, 2]);
        fs::create_dir_all(dir.join("sin-montar")).unwrap();
        fs::write(dir.join("sin-montar/b.txt"), "b").unwrap();
        assert_eq!(store.load().items.len(), 3);
        fs::remove_file(&file).unwrap();
        store.remove(&[2]).unwrap();
        assert_eq!(store.read().items.iter().map(|i| i.id).collect::<Vec<_>>(), [3]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn it_never_deletes_the_files_of_the_user() {
        let (store, dir) = store("user");
        let file = dir.join("mío.txt");
        fs::write(&file, "a").unwrap();
        age(&file);
        let ids = store.add_all(vec![ShelfContent::File(file.clone())]).unwrap();
        store.remove(&ids).unwrap();
        store.edit(|_| ()).unwrap();
        assert!(file.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn its_own_files_go_away_a_while_after_leaving() {
        let (store, dir) = store("own");
        let kept = store.free_path("a.png").unwrap();
        fs::write(&kept, "1").unwrap();
        let left = store.free_path("a.png").unwrap();
        assert_eq!(left.file_name().unwrap(), "a 2.png");
        fs::write(&left, "2").unwrap();
        assert!(store.free_path("../../x").unwrap().starts_with(&dir));
        let ids = store.add_all(vec![ShelfContent::File(kept.clone()), ShelfContent::File(left.clone())]).unwrap();
        age(&kept);
        age(&left);
        // Recién sacado, alguien puede estar leyéndolo aún.
        store.remove(&ids[1..]).unwrap();
        assert!(left.exists());
        age(&left);
        store.edit(|_| ()).unwrap();
        assert!(kept.exists() && !left.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_day_takes_away_what_is_from_before() {
        let mut shelf = Shelf::default();
        shelf.add(ShelfContent::Text("ayer".into()), 100);
        shelf.add(ShelfContent::Text("hoy".into()), 200);
        assert!(shelf.drop_older(150) && !shelf.drop_older(150));
        assert_eq!(shelf.items.len(), 1);
        for n in 0..MAX_ITEMS * 2 {
            shelf.add(ShelfContent::Text(n.to_string()), 300);
        }
        assert_eq!(shelf.items.len(), MAX_ITEMS);
    }

    #[test]
    fn damaged_files_are_an_empty_shelf() {
        let (store, dir) = store("bad");
        fs::create_dir_all(dir.join("shelf")).unwrap();
        fs::write(store.index(), "{ no").unwrap();
        assert_eq!(store.load(), Shelf::default());
        let cfg: ShelfConfig = toml::from_str("reveal = \"drag\"").unwrap();
        assert!(cfg.reveal == ShelfReveal::Drag && !cfg.empty_daily);
        fs::remove_dir_all(&dir).unwrap();
    }
}

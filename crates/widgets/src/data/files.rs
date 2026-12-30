//! Archivos recientes, notas y apps del Dock.

use std::path::{Path, PathBuf};

use malus_de_common::config::DockConfig;
use malus_de_common::i18n::t;

const MAX: usize = 12;

#[derive(Debug, Clone, PartialEq)]
pub struct RecentFile {
    pub path: PathBuf,
    /// Icono de su tipo.
    pub icon: String,
    /// Cuándo se usó (Unix).
    pub at: i64,
}

/// Los de `recently-used.xbel`, del último usado al primero. Solo los que siguen en el equipo.
pub fn recent() -> Vec<RecentFile> {
    let raw = std::fs::read_to_string(glib::user_data_dir().join("recently-used.xbel")).unwrap_or_default();
    let mut seen = parse_recent(&raw);
    seen.sort_by_key(|(_, at)| -at);
    seen.into_iter()
        .filter(|(path, _)| path.is_file() && !hidden(path))
        .take(MAX)
        .map(|(path, at)| RecentFile { icon: icon_of(&path), path, at })
        .collect()
}

fn hidden(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
}

fn icon_of(path: &Path) -> String {
    let kind = malus_de_ui::file_thumb::type_by_name(path);
    gio::content_type_get_generic_icon_name(&kind).map_or_else(|| "text-x-generic".into(), Into::into)
}

fn parse_recent(raw: &str) -> Vec<(PathBuf, i64)> {
    let attr = |tag: &str, name: &str| {
        let from = tag.find(&format!("{name}=\""))? + name.len() + 2;
        Some(tag[from..].split('"').next()?.replace("&amp;", "&").replace("&apos;", "'"))
    };
    raw.split("<bookmark ")
        .skip(1)
        .filter_map(|tag| {
            let tag = tag.split('>').next()?;
            let (path, _) = glib::filename_from_uri(&attr(tag, "href")?).ok()?;
            let at = attr(tag, "visited").or_else(|| attr(tag, "modified"))?;
            Some((path, glib::DateTime::from_iso8601(&at, None).ok()?.to_unix()))
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub path: PathBuf,
    /// Identificador en la app Notas de Malus DE (`None` si es un archivo suelto de `Documentos/Notas`).
    pub note_id: Option<String>,
    /// Primera línea.
    pub title: String,
    /// Lo que sigue, en una sola línea (vacío o aviso si está bloqueada).
    pub text: String,
    pub modified: i64,
}

/// Carpeta en la que la app Notas guarda sus notas.
pub fn malus_notes_dir() -> PathBuf {
    std::env::var_os("MALUS_NOTES_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| glib::user_data_dir().join("malus-de").join("notes"))
}

/// Carpeta heredada de notas rápidas en texto plano.
pub fn notes_dir() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Documents)
        .unwrap_or_else(glib::home_dir)
        .join(t("control_center.notes_folder"))
}

pub fn notes() -> Vec<Note> {
    let native = malus_notes_in(&malus_notes_dir());
    if !native.is_empty() {
        return native;
    }
    notes_in(&notes_dir())
}

#[derive(serde::Deserialize)]
struct MalusRun {
    #[serde(default)]
    text: String,
}

#[derive(serde::Deserialize)]
struct MalusBlock {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    runs: Vec<MalusRun>,
}

#[derive(serde::Deserialize)]
struct MalusNoteFile {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    modified: i64,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    deleted: Option<i64>,
    #[serde(default)]
    blocks: Vec<MalusBlock>,
}

fn malus_notes_in(dir: &Path) -> Vec<Note> {
    let notes_root = dir.join("notes");
    let entries = std::fs::read_dir(&notes_root).into_iter().flatten().flatten();
    let mut found: Vec<(bool, i64, Note)> = entries
        .filter_map(|e| {
            let folder = e.path();
            if !folder.is_dir() {
                return None;
            }
            let raw = std::fs::read_to_string(folder.join("note.json")).ok()?;
            let data: MalusNoteFile = serde_json::from_str(&raw).ok()?;
            if data.deleted.is_some() {
                return None;
            }
            let id = if data.id.is_empty() {
                folder.file_name()?.to_string_lossy().into_owned()
            } else {
                data.id
            };
            let mut lines = data
                .blocks
                .iter()
                .filter(|b| b.kind == "paragraph")
                .map(|b| {
                    b.runs
                        .iter()
                        .map(|r| r.text.as_str())
                        .collect::<String>()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .filter(|l| !l.is_empty());
            let first = lines.next().unwrap_or_default();
            let title = if data.title.is_empty() { first } else { data.title };
            // Las notas bloqueadas nunca muestran su contenido en widgets.
            let text = if data.locked {
                t("notes.locked").to_string()
            } else {
                lines.collect::<Vec<_>>().join(" ").chars().take(160).collect()
            };
            let note = Note {
                path: folder,
                note_id: Some(id),
                title,
                text,
                modified: data.modified,
            };
            Some((data.pinned, data.modified, note))
        })
        .collect();
    found.sort_by_key(|(pinned, modified, _)| (!*pinned, -*modified));
    found.truncate(MAX);
    found.into_iter().map(|(_, _, note)| note).collect()
}

fn notes_in(dir: &Path) -> Vec<Note> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut found: Vec<(PathBuf, i64)> = entries
        .filter_map(|e| {
            let path = e.path();
            let text = path.extension().is_some_and(|x| x == "txt" || x == "md");
            let meta = e.metadata().ok().filter(|m| text && m.is_file())?;
            let at = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
            Some((path, at.as_secs() as i64))
        })
        .collect();
    found.sort_by_key(|(_, at)| -at);
    found.truncate(MAX);
    found.into_iter().map(|(path, modified)| {
        let (title, text) = first_lines(&path);
        Note { path, note_id: None, title, text, modified }
    }).collect()
}

fn first_lines(path: &Path) -> (String, String) {
    use std::io::Read;
    let mut raw = Vec::new();
    if let Ok(file) = std::fs::File::open(path) {
        let _ = file.take(2048).read_to_end(&mut raw);
    }
    let raw = String::from_utf8_lossy(&raw);
    let mut lines = raw.lines().map(|l| l.trim_start_matches('#').trim()).filter(|l| !l.is_empty());
    let title = lines.next().unwrap_or_default().to_string();
    (title, lines.collect::<Vec<_>>().join(" "))
}

#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub name: String,
    pub icon: String,
    pub command: String,
}

pub fn dock_apps() -> Vec<App> {
    let apps = DockConfig::load_or_create_default().apps.into_iter();
    apps.map(|a| App {
        name: if a.opens_canopy() { t("dock.app_canopy_apps").into() } else { a.name },
        icon: a.icon,
        command: a.command,
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_files_are_read_with_their_last_use() {
        let raw = r#"<xbel><bookmark href="file:///home/yo/Mi%20foto.png" added="2026-01-01T00:00:00Z" modified="2026-01-02T00:00:00Z" visited="1970-01-02T00:00:00.5Z"><info/></bookmark>
            <bookmark href="https://x.y/z" visited="2026-01-01T00:00:00Z"/><bookmark href="file:///a&amp;b" modified="1970-01-01T00:01:00Z"></bookmark></xbel>"#;
        let got = parse_recent(raw);
        assert_eq!(got, [(PathBuf::from("/home/yo/Mi foto.png"), 86_400), (PathBuf::from("/a&b"), 60)]);
        assert!(hidden(Path::new("/home/yo/.cache/x.png")) && !hidden(Path::new("/home/yo/x.png")));
    }

    #[test]
    fn a_note_is_its_first_line_and_the_rest() {
        let dir = std::env::temp_dir().join(format!("malus-notes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "\n# Compra\n\npan\nleche\n").unwrap();
        std::fs::write(dir.join("foto.png"), "x").unwrap();
        let got = notes_in(&dir);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].title.as_str(), got[0].text.as_str()), ("Compra", "pan leche"));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(notes_in(&dir).is_empty());
    }

    #[test]
    fn malus_notes_skip_deleted_and_hide_locked_content() {
        let dir = std::env::temp_dir().join(format!("malus-native-notes-{}", std::process::id()));
        let n1 = dir.join("notes").join("n1");
        let n2 = dir.join("notes").join("n2");
        let n3 = dir.join("notes").join("n3");
        std::fs::create_dir_all(&n1).unwrap();
        std::fs::create_dir_all(&n2).unwrap();
        std::fs::create_dir_all(&n3).unwrap();
        std::fs::write(
            n1.join("note.json"),
            r#"{"id":"n1","title":"Ideas","modified":100,"pinned":true,"blocks":[{"type":"paragraph","runs":[{"text":"Ideas"}]},{"type":"paragraph","runs":[{"text":"Diseño limpio"}]}]}"#,
        ).unwrap();
        std::fs::write(
            n2.join("note.json"),
            r#"{"id":"n2","title":"Claves","modified":200,"locked":true,"blocks":[]}"#,
        ).unwrap();
        std::fs::write(
            n3.join("note.json"),
            r#"{"id":"n3","title":"Vieja","modified":300,"deleted":250,"blocks":[]}"#,
        ).unwrap();
        let got = malus_notes_in(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].note_id.as_deref(), Some("n1"));
        assert_eq!((got[0].title.as_str(), got[0].text.as_str()), ("Ideas", "Diseño limpio"));
        assert_eq!(got[1].note_id.as_deref(), Some("n2"));
        assert_eq!(got[1].title, "Claves");
        assert_eq!(got[1].text, t("notes.locked"));
    }
}

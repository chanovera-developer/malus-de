//! Historial del portapapeles compartido entre el gestor (`malus-de-clipboard`), la barra de
//! menús y el Centro de Control.
//!
//! - **Comandos:** el gestor escucha en un socket local por pantalla Wayland. Una línea JSON
//!   `{"command":"restore","id":7}` le pide copiar un elemento, fijarlo, quitarlo, vaciar el
//!   historial o mostrar su ventana ([`send`]).
//! - **Historial:** `~/.local/share/malus-de/clipboard-history.dat` es una línea JSON con el
//!   índice (id, MIME, fijado y tamaño de cada elemento, del más reciente al más antiguo) seguida
//!   de los datos de cada elemento uno tras otro. [`read_history`] lo lee sin el gestor.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use crate::i18n::{t, tf};

/// Más elementos de los que guarda el gestor: un índice mayor está dañado.
const MAX_INDEX_ITEMS: usize = 512;
/// Bytes leídos de un texto para su vista previa.
const PREVIEW_BYTES: usize = 4096;

/// Petición al gestor del portapapeles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum ClipboardCommand {
    /// Muestra la ventana del historial (y la trae al frente).
    Show,
    /// Muestra u oculta la ventana del historial.
    Toggle,
    /// Copia otra vez el elemento `id` y lo sube al principio.
    Restore { id: u64 },
    /// Como `Restore` y, ya en el portapapeles, pide al compositor que lo pegue en la
    /// ventana activa (Ctrl+V, o Ctrl+Mayús+V en una terminal).
    Paste { id: u64 },
    /// Fija o suelta el elemento `id`.
    TogglePin { id: u64 },
    /// Quita el elemento `id` del historial.
    Remove { id: u64 },
    /// Vacía el historial (los elementos fijados también).
    Clear,
}

/// Socket del gestor para la pantalla Wayland actual.
pub fn socket_path() -> Option<PathBuf> {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)?;
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "default".to_string());
    let key: String = display
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
        .collect();
    Some(runtime_dir.join(format!("malus-de-clipboard-{key}.sock")))
}

/// Archivo del historial persistente.
pub fn history_path() -> Option<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))?;
    Some(data_home.join("malus-de/clipboard-history.dat"))
}

/// Envía `command` al gestor. Falla si el gestor no está en marcha o pertenece a otro UID.
pub fn send(command: &ClipboardCommand) -> std::io::Result<()> {
    let path = socket_path()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "XDG_RUNTIME_DIR"))?;
    let mut stream = crate::ipc::connect_verified_unix_socket(&path)?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut line = serde_json::to_string(command).map_err(std::io::Error::other)?;
    line.push('\n');
    stream.write_all(line.as_bytes())
}

/// Inyecta en `malus-de-clipboard` un contenido recibido desde otro equipo por Graft
/// (Portapapeles Universal, ADR 0018 Fase 5) marcándolo `remote_origin: true` para evitar
/// bucles de replicación.
pub fn inject_remote(mime_type: &str, data: &[u8]) -> std::io::Result<()> {
    #[derive(Serialize)]
    struct RemoteCaptureHeader<'a> {
        mime_type: &'a str,
        size: usize,
        primary_selection: bool,
        sensitive_hint: bool,
        remote_origin: bool,
    }
    let path = socket_path()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "XDG_RUNTIME_DIR"))?;
    let mut stream = crate::ipc::connect_verified_unix_socket(&path)?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut header = serde_json::to_string(&RemoteCaptureHeader {
        mime_type,
        size: data.len(),
        primary_selection: false,
        sensitive_hint: false,
        remote_origin: true,
    })
    .map_err(std::io::Error::other)?;
    header.push('\n');
    stream.write_all(header.as_bytes())?;
    stream.write_all(data)
}

/// Tipo de contenido de un elemento (filtros de la barra lateral e iconos).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClipKind {
    Text,
    Link,
    Image,
    Files,
    Other,
}

impl ClipKind {
    /// Clasifica por MIME y, en el texto, por su contenido (un enlace suelto es `Link`).
    pub fn classify(mime_type: &str, data: &[u8]) -> Self {
        let mime = mime_type.to_ascii_lowercase();
        if mime.starts_with("image/") {
            return Self::Image;
        }
        if mime == "text/uri-list" || mime == "x-special/gnome-copied-files" {
            let first = String::from_utf8_lossy(&data[..data.len().min(PREVIEW_BYTES)])
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with('#') && *l != "copy" && *l != "cut")
                .map(str::to_string);
            return match first {
                Some(uri) if uri.starts_with("file://") => Self::Files,
                Some(_) => Self::Link,
                None => Self::Files,
            };
        }
        if is_text_mime(&mime) {
            let text = String::from_utf8_lossy(&data[..data.len().min(PREVIEW_BYTES)]);
            let text = text.trim();
            if !text.contains(char::is_whitespace) && looks_like_url(text) {
                return Self::Link;
            }
            return Self::Text;
        }
        Self::Other
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            Self::Text => "text-x-generic-symbolic",
            Self::Link => "insert-link-symbolic",
            Self::Image => "image-x-generic-symbolic",
            Self::Files => "folder-symbolic",
            Self::Other => "package-x-generic-symbolic",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => t("clipboard.kind_text"),
            Self::Link => t("clipboard.kind_link"),
            Self::Image => t("clipboard.kind_image"),
            Self::Files => t("clipboard.kind_files"),
            Self::Other => t("clipboard.kind_other"),
        }
    }
}

fn is_text_mime(mime: &str) -> bool {
    mime.starts_with("text/")
        || matches!(mime, "utf8_string" | "text" | "string" | "application/rtf" | "application/json")
}

fn looks_like_url(text: &str) -> bool {
    ["http://", "https://", "ftp://", "mailto:", "www."]
        .iter()
        .any(|p| text.len() > p.len() && text.to_ascii_lowercase().starts_with(p))
}

/// Primera línea legible de un elemento, para listas y menús.
pub fn preview(mime_type: &str, data: &[u8]) -> String {
    let size_kib = data.len().div_ceil(1024).to_string();
    let mime = mime_type.to_ascii_lowercase();
    if mime.starts_with("image/") {
        return tf(
            "clipboard.preview_image",
            &[("format", &mime["image/".len()..].to_uppercase()), ("size_kib", &size_kib)],
        );
    }
    if mime == "application/pdf" {
        return tf("clipboard.preview_pdf", &[("size_kib", &size_kib)]);
    }
    let head = String::from_utf8_lossy(&data[..data.len().min(PREVIEW_BYTES)]).into_owned();
    if mime == "text/uri-list" || mime == "x-special/gnome-copied-files" {
        let uris: Vec<&str> = head
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#') && *l != "copy" && *l != "cut")
            .collect();
        let Some(first) = uris.first() else {
            return t("clipboard.preview_empty_file_list").to_string();
        };
        let name = first
            .strip_prefix("file://")
            .map(|p| {
                let p = percent_decode(p);
                std::path::Path::new(&p)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(p)
            })
            .unwrap_or_else(|| first.to_string());
        return if uris.len() > 1 {
            tf("clipboard.preview_files_more", &[("name", &name), ("count", &(uris.len() - 1).to_string())])
        } else {
            name
        };
    }
    if !is_text_mime(&mime) {
        return format!("{mime_type} ({size_kib} KiB)");
    }
    let line: String = head
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect();
    if line.is_empty() {
        t("clipboard.preview_empty_content").to_string()
    } else {
        line
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Elemento del historial tal como lo ven la barra de menús y el Centro de Control.
#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub id: u64,
    pub mime_type: String,
    pub pinned: bool,
    pub size: usize,
    pub kind: ClipKind,
    pub preview: String,
}

#[derive(Deserialize)]
struct IndexItem {
    id: u64,
    mime_type: String,
    #[serde(default)]
    pinned: bool,
    size: usize,
}

#[derive(Deserialize)]
struct Index {
    items: Vec<IndexItem>,
}

/// Lee los primeros `limit` elementos del historial (del más reciente al más antiguo) sin
/// cargar sus datos completos. Devuelve una lista vacía si no hay historial o está dañado.
pub fn read_history(limit: usize) -> Vec<HistoryEntry> {
    let Some(path) = history_path() else { return Vec::new() };
    let Ok(file) = std::fs::File::open(path) else { return Vec::new() };
    let mut reader = BufReader::new(file);
    let mut header = String::new();
    if (&mut reader).take(1024 * 1024).read_line(&mut header).is_err() {
        return Vec::new();
    }
    let Ok(index) = serde_json::from_str::<Index>(&header) else { return Vec::new() };
    if index.items.len() > MAX_INDEX_ITEMS {
        return Vec::new();
    }
    let mut out = Vec::new();
    for item in index.items.into_iter().take(limit) {
        let head_len = item.size.min(PREVIEW_BYTES);
        let mut head = vec![0; head_len];
        if reader.read_exact(&mut head).is_err() {
            break;
        }
        let rest = (item.size - head_len) as u64;
        if rest > 0 && std::io::copy(&mut (&mut reader).take(rest), &mut std::io::sink()).ok() != Some(rest) {
            break;
        }
        out.push(HistoryEntry {
            id: item.id,
            kind: ClipKind::classify(&item.mime_type, &head),
            preview: preview(&item.mime_type, &head),
            mime_type: item.mime_type,
            pinned: item.pinned,
            size: item.size,
        });
    }
    out
}

/// Contenido completo del elemento `id` (tipo MIME y datos), para arrastrarlo fuera.
pub fn read_item(id: u64) -> Option<(String, Vec<u8>)> {
    read_item_from(&history_path()?, id)
}

fn read_item_from(path: &std::path::Path, id: u64) -> Option<(String, Vec<u8>)> {
    let file = std::fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut header = String::new();
    (&mut reader).take(1024 * 1024).read_line(&mut header).ok()?;
    let index = serde_json::from_str::<Index>(&header).ok()?;
    if index.items.len() > MAX_INDEX_ITEMS {
        return None;
    }
    for item in index.items {
        if item.id == id {
            let mut data = vec![0; item.size];
            reader.read_exact(&mut data).ok()?;
            return Some((item.mime_type, data));
        }
        let skip = item.size as u64;
        if std::io::copy(&mut (&mut reader).take(skip), &mut std::io::sink()).ok()? != skip {
            return None;
        }
    }
    None
}

/// Arrastrar elementos del historial a otras apps (menú de la barra, Centro de Control y
/// ventana del portapapeles).
#[cfg(feature = "gtk-ui")]
pub mod drag {
    use gtk4::prelude::*;
    use gtk4::{gdk, gio, glib};
    use std::rc::Rc;

    /// Contenido del elemento `id` en los formatos que entienden las apps de destino: archivos
    /// como lista de archivos, imágenes como textura además de sus bytes, y texto como texto.
    pub fn content_provider(id: u64) -> Option<gdk::ContentProvider> {
        let (mime, data) = super::read_item(id)?;
        let raw = gdk::ContentProvider::for_bytes(&mime, &glib::Bytes::from_owned(data.clone()));
        let base = mime.split(';').next().unwrap_or(&mime).trim().to_ascii_lowercase();
        let extra = if base == "text/uri-list" {
            let files: Vec<gio::File> = String::from_utf8_lossy(&data)
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(gio::File::for_uri)
                .collect();
            (!files.is_empty())
                .then(|| gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value()))
        } else if base.starts_with("image/") {
            gdk::Texture::from_bytes(&glib::Bytes::from_owned(data))
                .ok()
                .map(|tex| gdk::ContentProvider::for_value(&tex.to_value()))
        } else if super::is_text_mime(&base) {
            Some(gdk::ContentProvider::for_value(
                &String::from_utf8_lossy(&data).into_owned().to_value(),
            ))
        } else {
            None
        };
        Some(match extra {
            Some(extra) => gdk::ContentProvider::new_union(&[extra, raw]),
            None => raw,
        })
    }

    /// Hace arrastrable `widget` con el elemento `id`. `on_begin` se llama al empezar
    /// (p. ej. para apartar el menú y dejar ver la ventana de destino).
    pub fn attach(widget: &impl IsA<gtk4::Widget>, id: u64, on_begin: Option<Rc<dyn Fn()>>) {
        let source = gtk4::DragSource::builder()
            .actions(gdk::DragAction::COPY)
            .build();
        source.connect_prepare(move |_, _, _| content_provider(id));
        let widget_weak = widget.as_ref().downgrade();
        source.connect_drag_begin(move |source, _| {
            // Instantánea fija: el icono sigue viéndose aunque el menú se cierre.
            if let Some(w) = widget_weak.upgrade() {
                let icon = gtk4::WidgetPaintable::new(Some(&w)).current_image();
                source.set_icon(Some(&icon), w.width() / 2, w.height() / 2);
            }
            if let Some(cb) = on_begin.clone() {
                glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || cb());
            }
        });
        widget.add_controller(source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_round_trip_as_tagged_json() {
        let json = serde_json::to_string(&ClipboardCommand::Restore { id: 7 }).unwrap();
        assert_eq!(json, r#"{"command":"restore","id":7}"#);
        assert_eq!(
            serde_json::from_str::<ClipboardCommand>(r#"{"command":"show"}"#).unwrap(),
            ClipboardCommand::Show
        );
        // Un encabezado de captura no es un comando.
        assert!(serde_json::from_str::<ClipboardCommand>(r#"{"mime_type":"text/plain","size":3}"#).is_err());
    }

    #[test]
    fn classifies_links_files_and_text() {
        assert_eq!(ClipKind::classify("text/plain", b"https://malus.dev/x"), ClipKind::Link);
        assert_eq!(ClipKind::classify("text/plain", b"ver https://malus.dev"), ClipKind::Text);
        assert_eq!(ClipKind::classify("text/uri-list", b"file:///home/a/b.txt\n"), ClipKind::Files);
        assert_eq!(ClipKind::classify("text/uri-list", b"https://a.b/\n"), ClipKind::Link);
        assert_eq!(ClipKind::classify("image/png", &[0x89]), ClipKind::Image);
        assert_eq!(ClipKind::classify("application/pdf", b"%PDF"), ClipKind::Other);
    }

    #[test]
    fn reads_one_item_whole_skipping_the_others() {
        let dir = std::env::temp_dir().join(format!("malus-clip-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.dat");
        let index = r#"{"items":[{"id":3,"mime_type":"text/plain","size":5},{"id":9,"mime_type":"image/png","size":4}]}"#;
        let mut bytes = format!("{index}\n").into_bytes();
        bytes.extend_from_slice(b"hola!");
        bytes.extend_from_slice(&[1, 2, 3, 4]);
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(read_item_from(&path, 9), Some(("image/png".into(), vec![1, 2, 3, 4])));
        assert_eq!(read_item_from(&path, 3), Some(("text/plain".into(), b"hola!".to_vec())));
        assert_eq!(read_item_from(&path, 4), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn file_previews_show_the_name() {
        assert_eq!(preview("text/uri-list", b"file:///home/a/Mi%20foto.png\n"), "Mi foto.png");
        assert_eq!(preview("text/plain", b"\n\n  hola mundo  \nadios"), "hola mundo");
    }
}

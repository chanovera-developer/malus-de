//! Lecturas de disco de Canopy, fuera del hilo que dibuja.
//!
//! Decodificar un icono cuesta varios milisegundos y la cuadrícula enseña más de quince a la vez: hecho
//! dentro del fotograma, detenía todo el escritorio. Aquí lo hace un hilo aparte, y Canopy recoge lo que
//! haya llegado en cada fotograma ([`CanopyLoader::poll`]).

use cairo::{Format, ImageSurface};
use malus_de_common::canopy::{History, QuickKeys};
use malus_de_common::clipboard::{read_history, HistoryEntry};
use malus_de_common::config::CanopyConfig;
use malus_de_common::icon_tile::Paper;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::warn;

/// Tamaños a los que Canopy pide iconos: cuadrícula, filas, arrastre y «puff» del Dock.
const ICON_SIZES: [i32; 4] = [50, 52, 44, 34];

/// Un icono decodificado. `ImageSurface` no puede pasar de un hilo a otro; sus píxeles, sí.
pub(crate) struct IconPixels {
    pub data: Vec<u8>,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
}

impl IconPixels {
    pub(crate) fn into_surface(self) -> Option<ImageSurface> {
        ImageSurface::create_for_data(self.data, Format::ARgb32, self.width, self.height, self.stride)
            .ok()
    }
}

enum Request {
    Icon { name: String, size: i32, dark: bool, theme_gen: u64 },
    Settings,
    /// Apunta en el historial que buscando algo se eligió un resultado.
    Remember { query: String, target: Option<String> },
    /// Da unas teclas rápidas a un resultado, o se las quita.
    QuickKeys { target: String, title: String, keys: String },
}

enum Loaded {
    Icon { name: String, size: i32, theme_gen: u64, pixels: Option<IconPixels> },
    Settings(Box<Settings>),
    Saved,
}

#[derive(Clone)]
pub(crate) enum Icon {
    Ready(ImageSurface),
    /// Todavía no ha llegado.
    Pending,
    /// No existe o no se puede leer.
    Missing,
}

struct Slot {
    icon: Icon,
    /// Pedido al hilo y sin respuesta.
    loading: bool,
    /// Hay que releerlo, pero mientras tanto sirve.
    stale: bool,
}

/// Una nota de la app Notas indexada para buscarla desde Canopy.
#[derive(Clone, Debug)]
pub(crate) struct CanopyNote {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub folder: String,
    pub locked: bool,
    pub folded_title: String,
    pub folded_summary: String,
}

/// Lo que Canopy vuelve a leer cada vez que se abre.
#[derive(Default)]
pub(crate) struct Settings {
    pub config: CanopyConfig,
    /// Lo copiado que aún se puede enseñar, de lo más reciente a lo más antiguo.
    pub clips: Vec<HistoryEntry>,
    pub history: History,
    pub quick_keys: QuickKeys,
    pub notes: Vec<CanopyNote>,
}

impl Settings {
    pub(crate) fn load() -> Self {
        let config = CanopyConfig::load();
        let mut clips = if config.show_clipboard { read_history(usize::MAX) } else { Vec::new() };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs());
        clips.retain(|clip| !clip.preview.trim().is_empty() && is_available(clip.copied_at, now, &config));
        let mut quick_keys = QuickKeys::load();
        // Las de un archivo que ya no está no llevan a ninguna parte; se guardan por si vuelve.
        quick_keys.quick_keys.retain(|known| match known.target.strip_prefix("file:") {
            Some(path) => std::path::Path::new(path).exists(),
            None => true,
        });
        let notes = load_malus_notes();
        Self { config, clips, history: History::load(), quick_keys, notes }
    }
}

pub(crate) fn malus_notes_dir() -> std::path::PathBuf {
    if let Some(dir) = std::env::var_os("MALUS_NOTES_DIR").filter(|v| !v.is_empty()) {
        return std::path::PathBuf::from(dir);
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return std::path::PathBuf::from(xdg).join("malus-de").join("notes");
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    home.join(".local/share/malus-de/notes")
}

#[derive(serde::Deserialize)]
struct NoteRun {
    #[serde(default)]
    text: String,
}

#[derive(serde::Deserialize)]
struct NoteBlock {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    runs: Vec<NoteRun>,
}

#[derive(serde::Deserialize)]
struct NoteFile {
    #[serde(default)]
    id: String,
    #[serde(default)]
    folder: String,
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
    blocks: Vec<NoteBlock>,
}

#[derive(serde::Deserialize)]
struct FolderEntry {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
}

#[derive(serde::Deserialize, Default)]
struct LibraryIndex {
    #[serde(default)]
    folders: Vec<FolderEntry>,
}

fn load_malus_notes() -> Vec<CanopyNote> {
    load_malus_notes_in(&malus_notes_dir())
}

fn load_malus_notes_in(dir: &std::path::Path) -> Vec<CanopyNote> {
    let folders: HashMap<String, String> = std::fs::read_to_string(dir.join("library.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<LibraryIndex>(&raw).ok())
        .map(|lib| lib.folders.into_iter().map(|f| (f.id, f.name)).collect())
        .unwrap_or_default();
    let entries = std::fs::read_dir(dir.join("notes")).into_iter().flatten().flatten();
    let mut found: Vec<(bool, i64, CanopyNote)> = entries
        .filter_map(|e| {
            let path = e.path();
            if !path.is_dir() {
                return None;
            }
            let raw = std::fs::read_to_string(path.join("note.json")).ok()?;
            let data: NoteFile = serde_json::from_str(&raw).ok()?;
            if data.deleted.is_some() {
                return None;
            }
            let id = if data.id.is_empty() {
                path.file_name()?.to_string_lossy().into_owned()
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
            // Las notas bloqueadas nunca indexan ni muestran su cuerpo en Canopy.
            let summary = if data.locked {
                String::new()
            } else {
                lines.collect::<Vec<_>>().join(" ").chars().take(160).collect()
            };
            let folder = folders
                .get(&data.folder)
                .cloned()
                .unwrap_or_else(|| malus_de_common::i18n::t("notes.app_name").to_string());
            let folded_title = malus_de_common::canopy::fold(&title);
            let folded_summary = if data.locked { String::new() } else { malus_de_common::canopy::fold(&summary) };
            Some((
                data.pinned,
                data.modified,
                CanopyNote { id, title, summary, folder, locked: data.locked, folded_title, folded_summary },
            ))
        })
        .collect();
    found.sort_by_key(|(pinned, modified, _)| (!*pinned, -*modified));
    found.into_iter().map(|(_, _, n)| n).collect()
}

/// Si algo copiado en `copied_at` se puede enseñar todavía. Lo que no consta, sí.
fn is_available(copied_at: u64, now: u64, config: &CanopyConfig) -> bool {
    let keep = config.clipboard_retention_minutes.saturating_mul(60);
    keep == 0 || copied_at == 0 || now.saturating_sub(copied_at) <= keep
}

pub(crate) struct CanopyLoader {
    requests: Sender<Request>,
    loaded: Receiver<Loaded>,
    icons: HashMap<(String, i32), Slot>,
    /// Cambia cada vez que llega algo que se ve.
    version: u64,
    dark: bool,
    last_paper: Option<Paper>,
    theme_gen: u64,
}

impl CanopyLoader {
    pub(crate) fn new() -> Self {
        let (requests, inbox) = channel();
        let (outbox, loaded) = channel();
        let spawned = std::thread::Builder::new()
            .name("malus-canopy-io".to_string())
            .spawn(move || {
                // Termina al soltar `CanopyLoader`, que cierra los dos canales.
                while let Ok(request) = inbox.recv() {
                    if outbox.send(load(request)).is_err() {
                        break;
                    }
                }
            });
        if let Err(err) = spawned {
            warn!("⚠️ [Canopy] No se pudo iniciar el hilo de lecturas: {err}");
        }
        Self {
            requests,
            loaded,
            icons: HashMap::new(),
            version: 0,
            dark: false,
            last_paper: None,
            theme_gen: 0,
        }
    }

    /// Si cambia el tema claro/oscuro o el estilo de iconos en Ajustes › Aspecto,
    /// invalida las baldosas en caché para regenerarlas con el nuevo contenedor.
    pub(crate) fn sync_theme(&mut self, dark: bool) {
        let paper = Paper::current(dark);
        if self.last_paper != Some(paper) || self.dark != dark {
            self.dark = dark;
            self.last_paper = Some(paper);
            self.theme_gen = self.theme_gen.wrapping_add(1);
            self.mark_stale(|_, _| true);
        }
    }

    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    /// Pide releer la configuración y el portapapeles. Llegan por [`Self::poll`], salvo que no haya
    /// hilo: entonces se leen aquí mismo.
    pub(crate) fn request_settings(&mut self) -> Option<Settings> {
        self.request(Request::Settings)
    }

    pub(crate) fn remember(&mut self, query: String, target: Option<String>) {
        let _ = self.request(Request::Remember { query, target });
    }

    pub(crate) fn set_quick_keys(&mut self, target: String, title: String, keys: String) {
        let _ = self.request(Request::QuickKeys { target, title, keys });
    }

    /// Los iconos que cumplan `which` se releen la próxima vez que hagan falta.
    pub(crate) fn mark_stale(&mut self, which: impl Fn(&str, &Icon) -> bool) {
        for ((name, _), slot) in &mut self.icons {
            slot.stale |= which(name, &slot.icon);
        }
    }

    /// El icono, si ya está. Si no, lo pide.
    pub(crate) fn icon(&mut self, name: &str, size: i32) -> Icon {
        if name.is_empty() {
            return Icon::Missing;
        }
        let key = (name.to_string(), size);
        let slot = self.icons.entry(key.clone()).or_insert(Slot {
            icon: Icon::Pending,
            loading: false,
            stale: true,
        });
        if slot.stale && !slot.loading {
            slot.stale = false;
            slot.loading = true;
            let _ = self.request(Request::Icon {
                name: key.0.clone(),
                size,
                dark: self.dark,
                theme_gen: self.theme_gen,
            });
        }
        let icon = self.icons[&key].icon.clone();
        if !matches!(icon, Icon::Pending) {
            return icon;
        }
        // Mientras llega este tamaño vale cualquier otro que ya esté.
        ICON_SIZES
            .iter()
            .filter_map(|other| self.icons.get(&(key.0.clone(), *other)))
            .find(|slot| matches!(slot.icon, Icon::Ready(_)))
            .map_or(Icon::Pending, |slot| slot.icon.clone())
    }

    /// Recoge lo que haya llegado, sin esperar.
    pub(crate) fn poll(&mut self) -> Option<Settings> {
        let mut settings = None;
        while let Ok(loaded) = self.loaded.try_recv() {
            settings = self.accept(loaded).or(settings);
        }
        settings
    }

    fn request(&mut self, request: Request) -> Option<Settings> {
        let unsent = self.requests.send(request).err()?;
        self.accept(load(unsent.0))
    }

    fn accept(&mut self, loaded: Loaded) -> Option<Settings> {
        self.version += 1;
        match loaded {
            Loaded::Icon { name, size, theme_gen, pixels } => {
                if let Some(slot) = self.icons.get_mut(&(name, size)) {
                    slot.loading = false;
                    if theme_gen == self.theme_gen {
                        slot.icon = pixels
                            .and_then(IconPixels::into_surface)
                            .map_or(Icon::Missing, Icon::Ready);
                    } else {
                        slot.stale = true;
                    }
                }
                None
            }
            Loaded::Settings(settings) => Some(*settings),
            Loaded::Saved => None,
        }
    }
}

fn load(request: Request) -> Loaded {
    match request {
        Request::Icon { name, size, dark, theme_gen } => {
            let pixels = crate::canopy_visual::load_icon_pixels_themed(&name, size, dark);
            Loaded::Icon { name, size, theme_gen, pixels }
        }
        Request::Settings => Loaded::Settings(Box::new(Settings::load())),
        // Se lee antes de guardar: Ajustes puede haberlo vaciado.
        Request::Remember { query, target } => {
            let mut history = History::load();
            history.remember(&query, target.as_deref());
            if let Err(err) = history.save() {
                warn!("⚠️ [Canopy] No se pudo guardar el historial: {err}");
            }
            Loaded::Saved
        }
        Request::QuickKeys { target, title, keys } => {
            let mut known = QuickKeys::load();
            known.set(&target, &title, &keys);
            if let Err(err) = known.save() {
                warn!("⚠️ [Canopy] No se pudieron guardar las teclas rápidas: {err}");
            }
            Loaded::Saved
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait(loader: &mut CanopyLoader) {
        let version = loader.version();
        let limit = Instant::now() + Duration::from_secs(20);
        while loader.version() == version {
            assert!(Instant::now() < limit, "el hilo no respondió");
            std::thread::sleep(Duration::from_millis(2));
            loader.poll();
        }
    }

    fn malus_icon() -> String {
        format!("{}/../../data/icons/terminal-logo.svg", env!("CARGO_MANIFEST_DIR"))
    }

    #[test]
    fn icons_arrive_later_and_another_size_fills_in_meanwhile() {
        let mut loader = CanopyLoader::new();
        let icon = malus_icon();
        assert!(matches!(loader.icon(&icon, 48), Icon::Pending));
        // Pedirlo otra vez no lo encola de nuevo.
        assert!(matches!(loader.icon(&icon, 48), Icon::Pending));
        wait(&mut loader);
        let Icon::Ready(surface) = loader.icon(&icon, 48) else { panic!("no llegó") };
        assert_eq!((surface.width(), surface.height()), (48, 48));

        let Icon::Ready(other) = loader.icon(&icon, 44) else { panic!("sin sustituto") };
        assert_eq!(other.width(), 48);
        wait(&mut loader);
        let Icon::Ready(own) = loader.icon(&icon, 44) else { panic!("no llegó") };
        assert_eq!(own.width(), 44);
        assert_eq!(loader.version(), 2);
    }

    #[test]
    fn a_stale_icon_stays_visible_while_it_is_read_again() {
        let mut loader = CanopyLoader::new();
        let icon = malus_icon();
        loader.icon(&icon, 34);
        wait(&mut loader);
        loader.mark_stale(|name, _| name == icon);
        assert!(matches!(loader.icon(&icon, 34), Icon::Ready(_)));
        wait(&mut loader);
        assert!(matches!(loader.icon(&icon, 34), Icon::Ready(_)));
        assert_eq!(loader.version(), 2);
    }

    #[test]
    fn what_was_copied_too_long_ago_is_not_shown() {
        let config = CanopyConfig { clipboard_retention_minutes: 30, ..CanopyConfig::default() };
        assert!(is_available(10_000, 10_000 + 30 * 60, &config));
        assert!(!is_available(10_000, 10_001 + 30 * 60, &config));
        assert!(is_available(0, 10_000_000, &config), "lo guardado antes de apuntar la hora");
    }

    #[test]
    fn missing_icons_are_not_asked_for_again_until_marked() {
        let mut loader = CanopyLoader::new();
        assert!(matches!(loader.icon("", 48), Icon::Missing));
        assert!(matches!(loader.icon("malus-no-existe", 48), Icon::Pending));
        wait(&mut loader);
        assert!(matches!(loader.icon("malus-no-existe", 48), Icon::Missing));
        assert!(!loader.icons[&("malus-no-existe".to_string(), 48)].loading);
        loader.mark_stale(|_, icon| matches!(icon, Icon::Missing));
        assert!(matches!(loader.icon("malus-no-existe", 48), Icon::Missing));
        assert!(loader.icons[&("malus-no-existe".to_string(), 48)].loading);
    }

    #[test]
    fn without_the_thread_it_reads_on_the_spot() {
        let mut loader = CanopyLoader::new();
        let (requests, inbox) = channel();
        drop(inbox);
        loader.requests = requests;
        assert!(matches!(loader.icon(&malus_icon(), 48), Icon::Ready(_)));
        assert!(loader.request_settings().is_some());
    }
}

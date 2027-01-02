use gtk4::gdk;
use gtk4::gio;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, EventControllerKey, EventControllerMotion, FlowBox,
    GestureClick, GestureDrag, Image, Label, Orientation, Overlay, PolicyType, Popover,
    ScrolledWindow, SelectionMode,
};
use malus_de_common::alert_sound::{play_effect, Effect};
use malus_de_common::config::{
    DockConfig, DockFolderConfig, DockFolderDisplayAs, DockFolderSortBy, DockFolderViewAs,
    DockPosition,
};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tracing::info;

static STACK_ANIM_ID: AtomicU64 = AtomicU64::new(1);
const STACK_ANIM_MS: u64 = 210;
/// Espera tras cerrar la burbuja antes de soltar su contenido, por si se reabre enseguida.
const STACK_RELEASE_DELAY_MS: u64 = 1000;

thread_local! {
    static ACTIVE_OPEN_FOLDER: RefCell<Option<(u64, Rc<dyn Fn()>)>> = const { RefCell::new(None) };
}

/// Cierra con animación inversa la burbuja de carpeta actualmente abierta (si existe).
pub(crate) fn close_open_folder_stack_animated() {
    let cb = ACTIVE_OPEN_FOLDER.with(|cell| cell.borrow().as_ref().map(|(_, f)| f.clone()));
    if let Some(close_fn) = cb {
        close_fn();
    }
}

const MAX_STACK_PREVIEW_ITEMS: usize = 3;
const MAX_BUBBLE_ENTRIES: usize = 120;
const MAX_FAN_ENTRIES: usize = 9;
const MAX_THUMB_CACHE_ENTRIES: usize = 384;
const PREWARM_THUMB_LIMIT: usize = 36;
const GRID_THUMB_W: i32 = 82;
const GRID_THUMB_H: i32 = 66;
const LIST_THUMB_PX: i32 = 16;
const FAN_THUMB_W: i32 = 48;
const FAN_THUMB_H: i32 = 44;
const FAN_CANVAS_W: i32 = 468;
const FAN_BASE_ICON_X: f64 = 382.0;
const FAN_STEP_Y: f64 = 51.0;
const FAN_ARC_SWEEP_X: f64 = 44.0;
const FAN_MAX_ANGLE_DEG: f64 = 14.0;

const IMAGE_THUMB_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "tif", "tiff", "ico",
];

#[derive(Debug, Clone)]
pub(crate) struct FolderEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub modified: u64,
    pub created: u64,
    pub added: u64,
    pub ext_lower: String,
}

fn system_time_secs(t: Option<SystemTime>) -> u64 {
    t.and_then(|st| st.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(unix)]
fn metadata_ctime_secs(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.ctime().max(0) as u64
}

#[cfg(not(unix))]
fn metadata_ctime_secs(meta: &fs::Metadata) -> u64 {
    system_time_secs(meta.modified().ok())
}

fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            IMAGE_THUMB_EXTENSIONS
                .iter()
                .any(|cand| ext.eq_ignore_ascii_case(cand))
        })
}

pub(crate) fn extract_dropped_folders(file_list: &gdk::FileList) -> Vec<PathBuf> {
    file_list
        .files()
        .into_iter()
        .filter_map(|file| file.path())
        .filter(|path| path.is_dir())
        .collect()
}

pub(crate) fn drop_has_folder(target: &gtk4::DropTarget) -> Option<bool> {
    let value = target.value()?;
    let file_list = value.get::<gdk::FileList>().ok()?;
    Some(!extract_dropped_folders(&file_list).is_empty())
}

fn percent_decode_uri_path(raw: &str) -> Option<PathBuf> {
    let stripped = raw.strip_prefix("file://")?;
    let bytes = stripped.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok().map(PathBuf::from)
}

/// Detecta si un comando `malus-de-branches ...` apunta a una carpeta real del sistema
/// (p. ej. al elegir «Añadir al Dock» sobre una carpeta en la barra lateral de Branches).
pub(crate) fn extract_branches_folder_path(command: &str) -> Option<PathBuf> {
    let trimmed = command.trim();
    // Por su nombre o por la ruta completa de donde esté instalado.
    let (program, rest) = trimmed.split_once(' ')?;
    if program != "malus-de-branches"
        && !(program.starts_with('/') && program.ends_with("/malus-de-branches"))
    {
        return None;
    }
    let rest = rest.trim();
    if rest.is_empty() || rest.starts_with("--") {
        return None;
    }
    let unquoted = rest
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| rest.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(rest);
    let candidate = if unquoted.starts_with("file://") {
        percent_decode_uri_path(unquoted)?
    } else {
        PathBuf::from(unquoted)
    };
    if candidate.is_dir() {
        Some(candidate)
    } else {
        None
    }
}

pub(crate) fn folder_icon_name_for_path(path: &Path) -> &'static str {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match name.as_str() {
        "downloads" | "descargas" => "folder-download",
        "documents" | "documentos" => "folder-documents",
        "desktop" | "escritorio" => "user-desktop",
        "pictures" | "imágenes" | "imagenes" => "folder-pictures",
        "music" | "música" | "musica" => "folder-music",
        "videos" | "vídeos" => "folder-videos",
        "public" | "público" | "publico" => "folder-publicshare",
        "templates" | "plantillas" => "folder-templates",
        "projects" | "proyectos" => "folder-projects",
        _ => "folder",
    }
}

pub(crate) fn build_directory_tree_segments(root: &Path, current: &Path) -> Vec<(String, PathBuf)> {
    let root_label = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| root.to_string_lossy().into_owned());
    let mut segments = vec![(root_label, root.to_path_buf())];

    if let Ok(rel) = current.strip_prefix(root) {
        let mut acc = root.to_path_buf();
        for comp in rel.components() {
            let part = comp.as_os_str().to_string_lossy().into_owned();
            if part.is_empty() || part == "." {
                continue;
            }
            acc.push(&part);
            segments.push((part, acc.clone()));
        }
    }
    segments
}

pub(crate) fn sort_folder_entries(entries: &mut [FolderEntry], sort_by: DockFolderSortBy) {
    entries.sort_by(|a, b| match sort_by {
        DockFolderSortBy::Name => cmp_ascii_ci(&a.name, &b.name),
        DockFolderSortBy::DateAdded => b
            .added
            .cmp(&a.added)
            .then_with(|| cmp_ascii_ci(&a.name, &b.name)),
        DockFolderSortBy::DateModified => b
            .modified
            .cmp(&a.modified)
            .then_with(|| cmp_ascii_ci(&a.name, &b.name)),
        DockFolderSortBy::DateCreated => b
            .created
            .cmp(&a.created)
            .then_with(|| cmp_ascii_ci(&a.name, &b.name)),
        DockFolderSortBy::Kind => b
            .is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.ext_lower.cmp(&b.ext_lower))
            .then_with(|| cmp_ascii_ci(&a.name, &b.name)),
    });
}

fn cmp_ascii_ci(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().flat_map(char::to_lowercase);
    let mut bi = b.chars().flat_map(char::to_lowercase);
    loop {
        match (ai.next(), bi.next()) {
            (Some(ac), Some(bc)) => match ac.cmp(&bc) {
                Ordering::Equal => continue,
                ord => return ord,
            },
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return a.cmp(b),
        }
    }
}

pub(crate) fn load_folder_entries(
    dir: &Path,
    sort_by: DockFolderSortBy,
    max_items: usize,
) -> (Vec<FolderEntry>, usize) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return (Vec::new(), 0);
    };
    let mut entries = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let meta = fs::metadata(&path).or_else(|_| fs::symlink_metadata(&path));
        let Ok(meta) = meta else {
            continue;
        };
        let is_dir = meta.is_dir();
        let modified = system_time_secs(meta.modified().ok());
        let created = system_time_secs(meta.created().ok()).max(modified);
        let added = metadata_ctime_secs(&meta).max(modified);
        let ext_lower = if is_dir {
            String::new()
        } else {
            path.extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default()
        };
        entries.push(FolderEntry {
            name,
            path,
            is_dir,
            modified,
            created,
            added,
            ext_lower,
        });
    }
    sort_folder_entries(&mut entries, sort_by);
    let total = entries.len();
    if entries.len() > max_items {
        entries.truncate(max_items);
    }
    (entries, total)
}

pub(crate) fn resolve_effective_view(
    view_as: DockFolderViewAs,
    item_count: usize,
    is_at_root: bool,
) -> DockFolderViewAs {
    // El abanico solo tiene sentido con el Dock abajo (se despliega hacia arriba desde el icono):
    // con el Dock a un lado, «Abanico» y «Automático» se muestran como cuadrícula.
    if crate::DOCK_CURRENT_POSITION.get() != DockPosition::Bottom {
        return match view_as {
            DockFolderViewAs::Fan | DockFolderViewAs::Automatic => DockFolderViewAs::Grid,
            other => other,
        };
    }
    match view_as {
        DockFolderViewAs::Automatic => {
            if is_at_root && item_count <= MAX_FAN_ENTRIES {
                DockFolderViewAs::Fan
            } else {
                DockFolderViewAs::Grid
            }
        }
        other => other,
    }
}

type ThumbCacheKey = (PathBuf, u64, i32);

struct DecodedThumbBytes {
    pixels: Vec<u8>,
    has_alpha: bool,
    bits_per_sample: i32,
    width: i32,
    height: i32,
    rowstride: i32,
}

impl DecodedThumbBytes {
    fn into_pixbuf(self) -> gdk_pixbuf::Pixbuf {
        gdk_pixbuf::Pixbuf::from_bytes(
            &glib::Bytes::from_owned(self.pixels),
            gdk_pixbuf::Colorspace::Rgb,
            self.has_alpha,
            self.bits_per_sample,
            self.width,
            self.height,
            self.rowstride,
        )
    }
}

fn decode_thumb_bytes(path: &Path, target_px: i32) -> Option<DecodedThumbBytes> {
    // Decodificación rasterizada acotada en tamaño y dimensiones; excluye SVG/XML no confiable
    // y dispositivos especiales (ADR 0024, M8).
    let (pb, _, _) = malus_de_ui::image_decode::decode_untrusted_image_file(
        path,
        target_px * 2,
        malus_de_common::sandbox::MAX_UNTRUSTED_IMAGE_BYTES,
        malus_de_ui::image_decode::ThumbnailFit::FitInside,
    )?;
    if pb.colorspace() != gdk_pixbuf::Colorspace::Rgb {
        return None;
    }
    let bytes = pb.read_pixel_bytes();
    Some(DecodedThumbBytes {
        pixels: bytes.as_ref().to_vec(),
        has_alpha: pb.has_alpha(),
        bits_per_sample: pb.bits_per_sample(),
        width: pb.width(),
        height: pb.height(),
        rowstride: pb.rowstride(),
    })
}

fn thumb_target_px_for_view(view: DockFolderViewAs) -> i32 {
    match view {
        DockFolderViewAs::List => LIST_THUMB_PX,
        DockFolderViewAs::Fan => FAN_THUMB_W,
        DockFolderViewAs::Grid | DockFolderViewAs::Automatic => GRID_THUMB_W,
    }
}

struct BoundedThumbCache<T> {
    entries: HashMap<ThumbCacheKey, (u64, T)>,
    tick: u64,
    max_entries: usize,
}

impl<T: Clone> BoundedThumbCache<T> {
    fn new(max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            tick: 0,
            max_entries,
        }
    }

    fn get(&mut self, key: &ThumbCacheKey) -> Option<T> {
        self.tick = self.tick.wrapping_add(1);
        let now = self.tick;
        if let Some((last_used, value)) = self.entries.get_mut(key) {
            *last_used = now;
            return Some(value.clone());
        }
        None
    }

    fn insert(&mut self, key: ThumbCacheKey, value: T) {
        self.tick = self.tick.wrapping_add(1);
        let now = self.tick;
        self.entries.insert(key, (now, value));
        if self.entries.len() > self.max_entries {
            let evict_count = (self.max_entries / 4).max(1);
            let mut order: Vec<(u64, ThumbCacheKey)> = self
                .entries
                .iter()
                .map(|(k, (t, _))| (*t, k.clone()))
                .collect();
            order.sort_unstable_by_key(|(t, _)| *t);
            for (_, old_key) in order.into_iter().take(evict_count) {
                self.entries.remove(&old_key);
            }
        }
    }
}

enum ThumbWorkerTask {
    Decode {
        key: ThumbCacheKey,
        generation: u64,
    },
    PrewarmDir {
        dir: PathBuf,
        sort_by: DockFolderSortBy,
        view_as: DockFolderViewAs,
        limit: usize,
    },
}

struct ThumbWorkerQueue {
    high: VecDeque<ThumbWorkerTask>,
    low: VecDeque<ThumbWorkerTask>,
    high_keys: HashSet<ThumbCacheKey>,
    low_keys: HashSet<ThumbCacheKey>,
}

struct ThumbDecodedMessage {
    key: ThumbCacheKey,
    decoded: Option<DecodedThumbBytes>,
}

struct ThumbWorker {
    queue: Arc<(Mutex<ThumbWorkerQueue>, Condvar)>,
    active_gen: Arc<AtomicU64>,
}

static THUMB_WORKER: OnceLock<ThumbWorker> = OnceLock::new();

type ThumbReadyCallback = Box<dyn FnOnce(Option<gdk_pixbuf::Pixbuf>)>;

fn dock_thumb_cache_limit() -> usize {
    malus_de_common::memory::MemoryProfile::current().thumb_cache_capacity(MAX_THUMB_CACHE_ENTRIES)
}

fn dock_prewarm_limit() -> usize {
    if malus_de_common::memory::MemoryProfile::current().is_tight() {
        PREWARM_THUMB_LIMIT / 2
    } else {
        PREWARM_THUMB_LIMIT
    }
}

thread_local! {
    static STACK_THUMB_CACHE: RefCell<BoundedThumbCache<Option<gdk::Texture>>> =
        RefCell::new(BoundedThumbCache::new(dock_thumb_cache_limit()));
    static STACK_PIXBUF_CACHE: RefCell<BoundedThumbCache<Option<gdk_pixbuf::Pixbuf>>> =
        RefCell::new(BoundedThumbCache::new(dock_thumb_cache_limit()));
    static FAN_ICON_PIXBUF_CACHE: RefCell<HashMap<(String, i32), Option<gdk_pixbuf::Pixbuf>>> =
        RefCell::new(HashMap::new());
    static PENDING_THUMB_CALLBACKS: RefCell<HashMap<ThumbCacheKey, Vec<(u64, ThumbReadyCallback)>>> =
        RefCell::new(HashMap::new());
}

fn ensure_thumb_worker() -> &'static ThumbWorker {
    THUMB_WORKER.get_or_init(|| {
        let queue = Arc::new((
            Mutex::new(ThumbWorkerQueue {
                high: VecDeque::new(),
                low: VecDeque::new(),
                high_keys: HashSet::new(),
                low_keys: HashSet::new(),
            }),
            Condvar::new(),
        ));
        let active_gen = Arc::new(AtomicU64::new(1));
        let (tx, rx) = async_channel::unbounded::<ThumbDecodedMessage>();

        // Bucle en el hilo principal de GTK que integra cada miniatura decodificada en la caché
        // y notifica en el acto a los widgets visibles que la esperaban.
        glib::spawn_future_local(async move {
            while let Ok(msg) = rx.recv().await {
                let pb = msg.decoded.map(DecodedThumbBytes::into_pixbuf);
                STACK_PIXBUF_CACHE.with(|c| {
                    c.borrow_mut().insert(msg.key.clone(), pb.clone());
                });
                let callbacks = PENDING_THUMB_CALLBACKS
                    .with(|pending| pending.borrow_mut().remove(&msg.key));
                if let Some(cbs) = callbacks {
                    for (_, cb) in cbs {
                        cb(pb.clone());
                    }
                }
            }
        });

        let queue_bg = queue.clone();
        let gen_bg = active_gen.clone();
        let _ = std::thread::Builder::new()
            .name("dock-thumb-worker".to_string())
            .spawn(move || {
                let mut prewarmed_keys: HashSet<ThumbCacheKey> = HashSet::new();
                loop {
                    let next_task = {
                        let (lock, cvar) = &*queue_bg;
                        let mut q = match lock.lock() {
                            Ok(guard) => guard,
                            Err(_) => return,
                        };
                        while q.high.is_empty() && q.low.is_empty() {
                            q = match cvar.wait(q) {
                                Ok(guard) => guard,
                                Err(_) => return,
                            };
                        }
                        if let Some(task) = q.high.pop_front() {
                            if let ThumbWorkerTask::Decode { ref key, .. } = task {
                                q.high_keys.remove(key);
                            }
                            task
                        } else if let Some(task) = q.low.pop_front() {
                            if let ThumbWorkerTask::Decode { ref key, .. } = task {
                                q.low_keys.remove(key);
                            }
                            task
                        } else {
                            continue;
                        }
                    };

                    match next_task {
                        ThumbWorkerTask::Decode { key, generation } => {
                            if generation != 0
                                && generation != gen_bg.load(AtomicOrdering::Relaxed)
                            {
                                continue;
                            }
                            let decoded = decode_thumb_bytes(&key.0, key.2);
                            if prewarmed_keys.len() > dock_thumb_cache_limit() * 2 {
                                prewarmed_keys.clear();
                            }
                            prewarmed_keys.insert(key.clone());
                            if tx.send_blocking(ThumbDecodedMessage { key, decoded }).is_err() {
                                return;
                            }
                        }
                        ThumbWorkerTask::PrewarmDir {
                            dir,
                            sort_by,
                            view_as,
                            limit,
                        } => {
                            // Lectura del directorio fuera del hilo de UI: también calienta la caché
                            // de dentries/inodes del kernel para que el primer clic lea en <1 ms.
                            let (entries, total_count) =
                                load_folder_entries(&dir, sort_by, MAX_BUBBLE_ENTRIES);
                            let effective = resolve_effective_view(view_as, total_count, true);
                            let target_px = thumb_target_px_for_view(effective);

                            let mut jobs: Vec<ThumbCacheKey> = Vec::new();
                            for entry in entries.iter().filter(|e| is_image_path(&e.path)).take(limit) {
                                let key = (entry.path.clone(), entry.modified, target_px);
                                if !prewarmed_keys.contains(&key) {
                                    jobs.push(key);
                                }
                            }
                            if !jobs.is_empty() {
                                let (lock, cvar) = &*queue_bg;
                                if let Ok(mut q) = lock.lock() {
                                    for key in jobs {
                                        if !q.high_keys.contains(&key) && q.low_keys.insert(key.clone()) {
                                            q.low.push_back(ThumbWorkerTask::Decode {
                                                key,
                                                generation: 0,
                                            });
                                        }
                                    }
                                    cvar.notify_one();
                                }
                            }
                        }
                    }
                }
            });

        ThumbWorker { queue, active_gen }
    })
}

fn begin_active_popup_thumb_generation() -> u64 {
    let worker = ensure_thumb_worker();
    let next_gen = worker.active_gen.fetch_add(1, AtomicOrdering::Relaxed) + 1;
    let (lock, _) = &*worker.queue;
    if let Ok(mut guard) = lock.lock() {
        let q = &mut *guard;
        // Conserva trabajos con generation == 0 (miniaturas cerradas del propio Dock)
        // y descarta trabajos obsoletos de popovers anteriores.
        q.high.retain(|task| {
            matches!(task, ThumbWorkerTask::Decode { generation: 0, .. })
        });
        q.high_keys.clear();
        for task in &q.high {
            if let ThumbWorkerTask::Decode { key, .. } = task {
                q.high_keys.insert(key.clone());
            }
        }
    }
    PENDING_THUMB_CALLBACKS.with(|pending| {
        let mut map = pending.borrow_mut();
        map.retain(|_, cbs| {
            cbs.retain(|(g, _)| *g == 0);
            !cbs.is_empty()
        });
    });
    next_gen
}

fn get_cached_image_pixbuf(
    path: &Path,
    modified: u64,
    target_px: i32,
) -> Option<Option<gdk_pixbuf::Pixbuf>> {
    if !is_image_path(path) {
        return Some(None);
    }
    let key = (path.to_path_buf(), modified, target_px);
    STACK_PIXBUF_CACHE.with(|c| c.borrow_mut().get(&key))
}

fn get_cached_image_texture(
    path: &Path,
    modified: u64,
    target_px: i32,
) -> Option<Option<gdk::Texture>> {
    if !is_image_path(path) {
        return Some(None);
    }
    let key = (path.to_path_buf(), modified, target_px);
    if let Some(hit) = STACK_THUMB_CACHE.with(|c| c.borrow_mut().get(&key)) {
        return Some(hit);
    }
    if let Some(pb_opt) = STACK_PIXBUF_CACHE.with(|c| c.borrow_mut().get(&key)) {
        let tex = pb_opt.map(|pb| gdk::Texture::for_pixbuf(&pb));
        STACK_THUMB_CACHE.with(|c| c.borrow_mut().insert(key, tex.clone()));
        return Some(tex);
    }
    None
}

fn request_image_pixbuf_async<F>(
    path: &Path,
    modified: u64,
    target_px: i32,
    generation: u64,
    on_ready: F,
) where
    F: FnOnce(Option<gdk_pixbuf::Pixbuf>) + 'static,
{
    if !is_image_path(path) {
        return;
    }
    let key = (path.to_path_buf(), modified, target_px);
    if let Some(hit) = STACK_PIXBUF_CACHE.with(|c| c.borrow_mut().get(&key)) {
        on_ready(hit);
        return;
    }
    PENDING_THUMB_CALLBACKS.with(|pending| {
        pending
            .borrow_mut()
            .entry(key.clone())
            .or_default()
            .push((generation, Box::new(on_ready)));
    });
    let worker = ensure_thumb_worker();
    let (lock, cvar) = &*worker.queue;
    if let Ok(mut q) = lock.lock() {
        if q.high_keys.insert(key.clone()) {
            q.high.push_back(ThumbWorkerTask::Decode { key, generation });
            cvar.notify_one();
        }
    }
}

fn prewarm_pinned_folders_async(folders: Vec<DockFolderConfig>) {
    if folders.is_empty() {
        return;
    }
    let worker = ensure_thumb_worker();
    let (lock, cvar) = &*worker.queue;
    if let Ok(mut q) = lock.lock() {
        for folder in folders {
            let dir = PathBuf::from(&folder.path);
            if dir.is_dir() {
                q.low.push_back(ThumbWorkerTask::PrewarmDir {
                    dir,
                    sort_by: folder.sort_by,
                    view_as: folder.view_as,
                    limit: dock_prewarm_limit(),
                });
            }
        }
        cvar.notify_one();
    }
}

fn unique_destination_path(dest_dir: &Path, file_name: &std::ffi::OsStr) -> PathBuf {
    let candidate = dest_dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let name_path = Path::new(file_name);
    let stem = name_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("archivo");
    let ext = name_path.extension().and_then(|e| e.to_str());
    for n in 2..=9999u32 {
        let numbered = match ext {
            Some(ext) if !ext.is_empty() => format!("{stem} ({n}).{ext}"),
            _ => format!("{stem} ({n})"),
        };
        let next = dest_dir.join(numbered);
        if !next.exists() {
            return next;
        }
    }
    candidate
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let child_src = entry.path();
        let child_dst = dst.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_dir_recursive(&child_src, &child_dst)?;
        } else {
            fs::copy(&child_src, &child_dst)?;
        }
    }
    Ok(())
}

/// Mueve o copia los archivos/carpetas soltados sobre una carpeta fijada en el Dock.
/// Protege frente a auto-anidamiento (`dest_dir` dentro de `src`) y colisiones de nombre.
pub(crate) fn transfer_dropped_paths_into_folder(
    sources: &[PathBuf],
    dest_dir: &Path,
    copy_only: bool,
) -> usize {
    if !dest_dir.is_dir() {
        return 0;
    }
    let canonical_dest = fs::canonicalize(dest_dir).unwrap_or_else(|_| dest_dir.to_path_buf());
    let mut transferred = 0usize;

    for src in sources {
        if !src.exists() {
            continue;
        }
        let canonical_src = fs::canonicalize(src).unwrap_or_else(|_| src.clone());
        if canonical_src == canonical_dest || canonical_dest.starts_with(&canonical_src) {
            continue;
        }
        if !copy_only
            && canonical_src
                .parent()
                .is_some_and(|parent| parent == canonical_dest)
        {
            continue;
        }
        let Some(file_name) = src.file_name() else {
            continue;
        };
        let target = unique_destination_path(dest_dir, file_name);
        let ok = if copy_only {
            if src.is_dir() {
                copy_dir_recursive(src, &target).is_ok()
            } else {
                fs::copy(src, &target).is_ok()
            }
        } else if fs::rename(src, &target).is_ok() {
            true
        } else if src.is_dir() {
            copy_dir_recursive(src, &target).is_ok() && fs::remove_dir_all(src).is_ok()
        } else {
            fs::copy(src, &target).is_ok() && fs::remove_file(src).is_ok()
        };
        if ok {
            transferred += 1;
        }
    }

    transferred
}

fn load_entry_icon_pixbuf(entry: &FolderEntry, size_px: i32) -> Option<gdk_pixbuf::Pixbuf> {
    let cache_key = if entry.is_dir {
        (format!("dir:{}", folder_icon_name_for_path(&entry.path)), size_px)
    } else {
        (format!("ext:{}", entry.ext_lower), size_px)
    };
    if let Some(hit) = FAN_ICON_PIXBUF_CACHE.with(|c| c.borrow().get(&cache_key).cloned()) {
        return hit;
    }
    let display = gdk::Display::default()?;
    let theme = gtk4::IconTheme::for_display(&display);
    let gicon = resolve_entry_gicon(entry);
    let paintable = theme.lookup_by_gicon(
        &gicon,
        size_px,
        2,
        gtk4::TextDirection::Ltr,
        gtk4::IconLookupFlags::empty(),
    );
    let pb = paintable
        .file()
        .and_then(|f| f.path())
        .and_then(|path| {
            gdk_pixbuf::Pixbuf::from_file_at_scale(&path, size_px * 2, size_px * 2, true).ok()
        });
    let fan_limit = malus_de_common::memory::MemoryProfile::current().thumb_cache_capacity(128);
    FAN_ICON_PIXBUF_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() > fan_limit {
            map.clear();
        }
        map.insert(cache_key, pb.clone());
    });
    pb
}

fn rounded_rect_path(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -pi * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, pi * 0.5);
    cr.arc(x + r, y + h - r, r, pi * 0.5, pi);
    cr.arc(x + r, y + r, r, pi, pi * 1.5);
    cr.close_path();
}

/// Dibuja una miniatura de imagen respetando su relación de aspecto original (panorámica o vertical)
/// con marco blanco nítido y sombra suave de elevación al estilo macOS Tahoe.
fn draw_framed_thumbnail_cairo(
    cr: &gtk4::cairo::Context,
    pb: &gdk_pixbuf::Pixbuf,
    cx: f64,
    cy: f64,
    max_w: f64,
    max_h: f64,
    frame_px: f64,
    corner_r: f64,
) {
    let pw = f64::from(pb.width().max(1));
    let ph = f64::from(pb.height().max(1));
    let inner_max_w = (max_w - frame_px * 2.0 - 4.0).max(12.0);
    let inner_max_h = (max_h - frame_px * 2.0 - 4.0).max(12.0);
    let scale = (inner_max_w / pw).min(inner_max_h / ph);
    let draw_w = (pw * scale).max(12.0);
    let draw_h = (ph * scale).max(12.0);
    let frame_w = draw_w + frame_px * 2.0;
    let frame_h = draw_h + frame_px * 2.0;
    let fx = cx - frame_w * 0.5;
    let fy = cy - frame_h * 0.5;

    let _ = cr.save();
    for (dy, alpha, exp) in [(2.5, 0.14, 2.0), (1.2, 0.22, 0.6)] {
        rounded_rect_path(
            cr,
            fx - exp * 0.5,
            fy + dy - exp * 0.5,
            frame_w + exp,
            frame_h + exp,
            corner_r + 1.0,
        );
        cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
        let _ = cr.fill();
    }

    rounded_rect_path(cr, fx, fy, frame_w, frame_h, corner_r);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
    let _ = cr.fill();

    let ix = fx + frame_px;
    let iy = fy + frame_px;
    rounded_rect_path(cr, ix, iy, draw_w, draw_h, (corner_r - frame_px * 0.6).max(1.5));
    cr.clip();
    cr.translate(ix, iy);
    cr.scale(draw_w / pw, draw_h / ph);
    gtk4::prelude::GdkCairoContextExt::set_source_pixbuf(cr, pb, 0.0, 0.0);
    let _ = cr.paint();
    let _ = cr.restore();
}

/// Dibuja el icono vectorial de la flecha curva «Abrir en Branches» centrado en `(cx, cy)`.
fn draw_open_arrow_glyph(cr: &gtk4::cairo::Context, cx: f64, cy: f64, radius: f64) {
    let s = radius * 0.54;
    cr.new_path();
    cr.move_to(cx - s * 0.72, cy + s * 0.62);
    cr.curve_to(
        cx - s * 0.72,
        cy - s * 0.15,
        cx - s * 0.25,
        cy - s * 0.30,
        cx + s * 0.16,
        cy - s * 0.30,
    );
    cr.line_to(cx + s * 0.16, cy - s * 0.72);
    cr.line_to(cx + s * 0.82, cy - s * 0.06);
    cr.line_to(cx + s * 0.16, cy + s * 0.56);
    cr.line_to(cx + s * 0.16, cy + s * 0.14);
    cr.curve_to(
        cx - s * 0.24,
        cy + s * 0.14,
        cx - s * 0.52,
        cy + s * 0.30,
        cx - s * 0.72,
        cy + s * 0.62,
    );
    cr.close_path();
    let _ = cr.fill();
}

fn grid_columns_for_count(total_tiles: usize) -> u32 {
    if total_tiles <= 4 {
        total_tiles.max(3) as u32
    } else if total_tiles <= 10 {
        5
    } else if total_tiles <= 18 {
        6
    } else {
        7
    }
}

/// Calcula `(icon_cx, icon_cy, angle_rad)` para el elemento `idx` (`0` = base junto al Dock,
/// `count - 1` = cima del abanico) siguiendo el arco suave estilo macOS Tahoe.
pub(crate) fn fan_item_layout(idx: usize, count: usize, canvas_h: f64) -> (f64, f64, f64) {
    let denom = count.saturating_sub(1).max(1) as f64;
    let t = (idx as f64 / denom).clamp(0.0, 1.0);
    let icon_cy = canvas_h - 36.0 - (idx as f64) * FAN_STEP_Y;
    let icon_cx = FAN_BASE_ICON_X + t * t * FAN_ARC_SWEEP_X;
    let angle_rad = (t * FAN_MAX_ANGLE_DEG).to_radians();
    (icon_cx, icon_cy, angle_rad)
}

fn middle_truncate_label(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 5 {
        return text.to_string();
    }
    let keep_head = (max_chars - 1) * 58 / 100;
    let keep_tail = max_chars - 1 - keep_head;
    let mut out = String::with_capacity(text.len());
    for &c in &chars[..keep_head] {
        out.push(c);
    }
    out.push('…');
    for &c in &chars[chars.len() - keep_tail..] {
        out.push(c);
    }
    out
}

fn build_framed_grid_thumb_area(pb: gdk_pixbuf::Pixbuf) -> DrawingArea {
    let area = DrawingArea::builder()
        .content_width(GRID_THUMB_W)
        .content_height(GRID_THUMB_H)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    area.set_size_request(GRID_THUMB_W, GRID_THUMB_H);
    area.set_draw_func(move |_, cr, w, h| {
        draw_framed_thumbnail_cairo(
            cr,
            &pb,
            f64::from(w) * 0.5,
            f64::from(h) * 0.5,
            f64::from(w),
            f64::from(h),
            2.0,
            5.0,
        );
    });
    area
}

fn create_grid_entry_visual(entry: &FolderEntry, thumb_gen: u64) -> gtk4::Widget {
    if is_image_path(&entry.path) {
        if let Some(cached) = get_cached_image_pixbuf(&entry.path, entry.modified, GRID_THUMB_W) {
            if let Some(pb) = cached {
                return build_framed_grid_thumb_area(pb).upcast();
            }
        } else {
            // Apertura instantánea sin bloquear el hilo de UI: muestra el icono temático ligero
            // y sustituye la celda en vivo cuando termina la decodificación en segundo plano.
            let holder = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .halign(Align::Center)
                .valign(Align::Center)
                .width_request(GRID_THUMB_W)
                .height_request(GRID_THUMB_H)
                .build();
            let icon = resolve_entry_gicon(entry);
            let placeholder = Image::builder()
                .gicon(&icon)
                .pixel_size(58)
                .halign(Align::Center)
                .valign(Align::Center)
                .css_classes(["dock-stack-entry-icon"])
                .build();
            placeholder.set_size_request(GRID_THUMB_W, GRID_THUMB_H);
            holder.append(&placeholder);

            let weak_holder = holder.downgrade();
            request_image_pixbuf_async(
                &entry.path,
                entry.modified,
                GRID_THUMB_W,
                thumb_gen,
                move |maybe_pb| {
                    let Some(pb) = maybe_pb else {
                        return;
                    };
                    let Some(box_ref) = weak_holder.upgrade() else {
                        return;
                    };
                    while let Some(child) = box_ref.first_child() {
                        box_ref.remove(&child);
                    }
                    box_ref.append(&build_framed_grid_thumb_area(pb));
                },
            );
            return holder.upcast();
        }
    }
    let icon = resolve_entry_gicon(entry);
    let img = Image::builder()
        .gicon(&icon)
        .pixel_size(58)
        .halign(Align::Center)
        .valign(Align::Center)
        .css_classes(["dock-stack-entry-icon"])
        .build();
    img.set_size_request(GRID_THUMB_W, GRID_THUMB_H);
    img.upcast()
}

fn resolve_entry_gicon(entry: &FolderEntry) -> gio::Icon {
    if entry.is_dir {
        return gio::ThemedIcon::new(folder_icon_name_for_path(&entry.path)).upcast();
    }
    if !entry.ext_lower.is_empty() {
        let sample = format!("file.{}", entry.ext_lower);
        let (guessed, uncertain) = gio::content_type_guess(Some(Path::new(&sample)), &[]);
        if !uncertain
            && guessed.as_str() != "application/octet-stream"
            && guessed.as_str() != "application/x-zerosize"
        {
            return gio::content_type_get_icon(guessed.as_str());
        }
    }
    gio::ThemedIcon::new("text-x-generic").upcast()
}

fn create_entry_visual_widget(entry: &FolderEntry, size_px: i32, thumb_gen: u64) -> gtk4::Widget {
    if is_image_path(&entry.path) {
        if let Some(cached) = get_cached_image_texture(&entry.path, entry.modified, size_px) {
            if let Some(tex) = cached {
                let img = Image::builder()
                    .paintable(&tex)
                    .pixel_size(size_px)
                    .halign(Align::Center)
                    .valign(Align::Center)
                    .css_classes(["dock-stack-entry-thumb"])
                    .build();
                img.set_size_request(size_px, size_px);
                return img.upcast();
            }
        } else {
            let icon = resolve_entry_gicon(entry);
            let img = Image::builder()
                .gicon(&icon)
                .pixel_size(size_px)
                .halign(Align::Center)
                .valign(Align::Center)
                .css_classes(["dock-stack-entry-icon"])
                .build();
            img.set_size_request(size_px, size_px);

            let weak_img = img.downgrade();
            let key = (entry.path.clone(), entry.modified, size_px);
            request_image_pixbuf_async(
                &entry.path,
                entry.modified,
                size_px,
                thumb_gen,
                move |maybe_pb| {
                    let Some(pb) = maybe_pb else {
                        return;
                    };
                    let tex = gdk::Texture::for_pixbuf(&pb);
                    STACK_THUMB_CACHE.with(|c| {
                        c.borrow_mut().insert(key, Some(tex.clone()));
                    });
                    if let Some(img_ref) = weak_img.upgrade() {
                        img_ref.remove_css_class("dock-stack-entry-icon");
                        img_ref.add_css_class("dock-stack-entry-thumb");
                        img_ref.set_paintable(Some(&tex));
                    }
                },
            );
            return img.upcast();
        }
    }
    let icon = resolve_entry_gicon(entry);
    let img = Image::builder()
        .gicon(&icon)
        .pixel_size(size_px)
        .halign(Align::Center)
        .valign(Align::Center)
        .css_classes(["dock-stack-entry-icon"])
        .build();
    img.set_size_request(size_px, size_px);
    img.upcast()
}

fn open_path_with_default_app(path: &Path) {
    if path.is_dir() {
        let arg = path.to_string_lossy().into_owned();
        crate::spawn_dock_app("Branches", "malus-de-branches", &[arg.as_str()]);
        return;
    }
    let gfile = gio::File::for_path(path);
    if let Ok(handler) = gfile.query_default_handler(gio::Cancellable::NONE) {
        if handler
            .launch(&[gfile], None::<&gio::AppLaunchContext>)
            .is_ok()
        {
            return;
        }
    }
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

/// Crea los widgets visuales cerrados (icono de carpeta o pila de miniaturas) y los agrega al
/// `Overlay` padre, devolviendo sus referencias para alternar visibilidad o recargarlos en vivo.
fn build_folder_closed_visual_widgets(
    overlay: &Overlay,
    folder_cfg: &DockFolderConfig,
    icon_size: i32,
) -> Vec<gtk4::Widget> {
    let dir_path = Path::new(&folder_cfg.path);
    let mut closed_widgets: Vec<gtk4::Widget> = Vec::new();

    let entries = if folder_cfg.display_as == DockFolderDisplayAs::Folder {
        Vec::new()
    } else {
        load_folder_entries(dir_path, folder_cfg.sort_by, MAX_STACK_PREVIEW_ITEMS).0
    };

    if folder_cfg.display_as == DockFolderDisplayAs::Folder || entries.is_empty() {
        let img = Image::builder()
            .icon_name(folder_icon_name_for_path(dir_path))
            .pixel_size(icon_size)
            .css_classes(["dock-primary-icon", "dock-folder-visual"])
            .halign(Align::Center)
            .valign(Align::End)
            .build();
        img.set_overflow(gtk4::Overflow::Visible);
        overlay.add_overlay(&img);
        overlay.set_measure_overlay(&img, false);
        overlay.set_clip_overlay(&img, false);
        closed_widgets.push(img.upcast());
    } else {
        let mut initial_pixbufs: Vec<Option<gdk_pixbuf::Pixbuf>> = Vec::with_capacity(entries.len());
        let mut pending_layers: Vec<(usize, PathBuf, u64)> = Vec::new();
        for (layer_idx, entry) in entries.iter().enumerate() {
            if is_image_path(&entry.path) {
                match get_cached_image_pixbuf(&entry.path, entry.modified, GRID_THUMB_W) {
                    Some(hit) => initial_pixbufs.push(hit),
                    None => {
                        initial_pixbufs.push(None);
                        pending_layers.push((layer_idx, entry.path.clone(), entry.modified));
                    }
                }
            } else {
                initial_pixbufs.push(None);
            }
        }
        let preview_pixbufs = Rc::new(RefCell::new(initial_pixbufs));
        let front_icon = resolve_entry_gicon(&entries[0]);

        let stack_area = DrawingArea::builder()
            .width_request(icon_size)
            .height_request(icon_size)
            .halign(Align::Center)
            .valign(Align::End)
            .can_target(false)
            .css_classes(["dock-icon-shadow", "dock-folder-stack-canvas", "dock-folder-visual"])
            .build();
        stack_area.set_overflow(gtk4::Overflow::Visible);

        let front_has_image = preview_pixbufs
            .borrow()
            .first()
            .and_then(|o| o.as_ref())
            .is_some();
        let count = entries.len().min(MAX_STACK_PREVIEW_ITEMS);
        let pixbufs_draw = preview_pixbufs.clone();
        stack_area.set_draw_func(move |_area, cr, w, h| {
            let wf = f64::from(w).max(1.0);
            let hf = f64::from(h).max(1.0);
            let is_dark = libadwaita::StyleManager::default().is_dark();
            let pbs = pixbufs_draw.borrow();

            // Dibujar tarjetas de atrás hacia adelante (índice count-1 ..= 0)
            for layer in (0..count).rev() {
                let depth = layer as f64;
                let scale = 1.0 - depth * 0.085;
                let card_w = (wf * 0.84 * scale).max(12.0);
                let card_h = (hf * 0.80 * scale).max(12.0);
                let cx = (wf - card_w) * 0.5;
                let cy = (hf - card_h - 2.0 - depth * (hf * 0.085)).max(1.0);
                let radius = (card_w * 0.16).clamp(4.0, 12.0);

                let _ = cr.save();
                crate::build_tahoe_bubble_path(cr, cx, cy + 1.4, card_w, card_h, radius, None);
                cr.set_source_rgba(0.0, 0.0, 0.0, if layer == 0 { 0.28 } else { 0.18 });
                let _ = cr.fill();

                crate::build_tahoe_bubble_path(cr, cx, cy, card_w, card_h, radius, None);
                if let Some(Some(pb)) = pbs.get(layer) {
                    let _ = cr.save();
                    crate::build_tahoe_bubble_path(cr, cx, cy, card_w, card_h, radius, None);
                    let _ = cr.clip();
                    let pw = f64::from(pb.width().max(1));
                    let ph = f64::from(pb.height().max(1));
                    let sx = card_w / pw;
                    let sy = card_h / ph;
                    let cover = sx.max(sy);
                    let dx = cx + (card_w - pw * cover) * 0.5;
                    let dy = cy + (card_h - ph * cover) * 0.5;
                    cr.translate(dx, dy);
                    cr.scale(cover, cover);
                    gtk4::prelude::GdkCairoContextExt::set_source_pixbuf(cr, pb, 0.0, 0.0);
                    let _ = cr.paint();
                    if layer > 0 {
                        cr.set_source_rgba(0.0, 0.0, 0.0, 0.14 * depth);
                        let _ = cr.paint();
                    }
                    let _ = cr.restore();
                } else {
                    let shade = if is_dark {
                        0.24 - depth * 0.04
                    } else {
                        0.96 - depth * 0.07
                    };
                    cr.set_source_rgba(shade, shade, shade + 0.015, 0.96);
                    let _ = cr.fill();
                }

                crate::build_tahoe_bubble_path(
                    cr,
                    cx + 0.5,
                    cy + 0.5,
                    card_w - 1.0,
                    card_h - 1.0,
                    radius,
                    None,
                );
                cr.set_line_width(1.0);
                if is_dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
                } else {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.72);
                }
                let _ = cr.stroke();
                let _ = cr.restore();
            }
        });

        overlay.add_overlay(&stack_area);
        overlay.set_measure_overlay(&stack_area, false);
        overlay.set_clip_overlay(&stack_area, false);
        closed_widgets.push(stack_area.clone().upcast());

        let front_img_weak = if !front_has_image {
            let front_img = Image::builder()
                .gicon(&front_icon)
                .pixel_size(((icon_size as f64) * 0.56).round().max(20.0) as i32)
                .halign(Align::Center)
                .valign(Align::End)
                .margin_bottom(((icon_size as f64) * 0.12).round() as i32)
                .css_classes(["dock-folder-stack-front-icon", "dock-folder-visual"])
                .build();
            front_img.set_overflow(gtk4::Overflow::Visible);
            overlay.add_overlay(&front_img);
            overlay.set_measure_overlay(&front_img, false);
            overlay.set_clip_overlay(&front_img, false);
            let weak = front_img.downgrade();
            closed_widgets.push(front_img.upcast());
            Some(weak)
        } else {
            None
        };

        for (layer_idx, path, modified) in pending_layers {
            let pbs_cb = preview_pixbufs.clone();
            let weak_area = stack_area.downgrade();
            let weak_front = if layer_idx == 0 {
                front_img_weak.clone()
            } else {
                None
            };
            request_image_pixbuf_async(&path, modified, GRID_THUMB_W, 0, move |maybe_pb| {
                let Some(pb) = maybe_pb else {
                    return;
                };
                if let Some(slot) = pbs_cb.borrow_mut().get_mut(layer_idx) {
                    *slot = Some(pb);
                }
                if let Some(front_w) = weak_front.and_then(|w| w.upgrade()) {
                    front_w.set_visible(false);
                }
                if let Some(area_ref) = weak_area.upgrade() {
                    area_ref.queue_draw();
                }
            });
        }
    }

    closed_widgets
}

/// Construye un único `Overlay` directamente compatible con la magnificación del Dock (sin `GtkStack`,
/// evitando cualquier recorte superior al hacer zoom) que contiene el visual cerrado (carpeta o pila)
/// y el chevron abierto (`⌄`), devolviendo `(overlay, closed_widgets, open_chevron_widget)`.
fn create_folder_icon_overlay(
    folder_cfg: &DockFolderConfig,
    icon_size: i32,
) -> (Overlay, Vec<gtk4::Widget>, gtk4::Widget) {
    let placeholder = GtkBox::new(Orientation::Horizontal, 0);
    placeholder.add_css_class("dock-icon-placeholder");
    placeholder.set_size_request(icon_size, icon_size);

    let overlay = Overlay::builder()
        .halign(Align::Center)
        .valign(Align::End)
        .build();
    overlay.set_overflow(gtk4::Overflow::Visible);
    overlay.set_child(Some(&placeholder));

    let closed_widgets = build_folder_closed_visual_widgets(&overlay, folder_cfg, icon_size);

    let open_chevron = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .halign(Align::Center)
        .valign(Align::End)
        .width_request(icon_size)
        .height_request(icon_size)
        .can_target(false)
        .css_classes(["dock-folder-open-chevron", "dock-folder-visual"])
        .build();
    open_chevron.set_overflow(gtk4::Overflow::Visible);
    let chevron = Image::builder()
        .icon_name("pan-down-symbolic")
        .pixel_size(((icon_size as f64) * 0.44).round().max(18.0) as i32)
        .halign(Align::Center)
        .valign(Align::Center)
        .vexpand(true)
        .hexpand(true)
        .build();
    open_chevron.append(&chevron);
    open_chevron.set_opacity(0.0);
    open_chevron.set_visible(false);

    overlay.add_overlay(&open_chevron);
    overlay.set_measure_overlay(&open_chevron, false);
    overlay.set_clip_overlay(&open_chevron, false);

    (overlay, closed_widgets, open_chevron.upcast())
}

/// Dibuja el círculo con flecha curva estilo macOS Tahoe para el botón «Abrir en Branches».
fn create_open_in_branches_circle_icon(size_px: i32) -> DrawingArea {
    let area = DrawingArea::builder()
        .content_width(size_px)
        .content_height(size_px)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    area.set_draw_func(move |w, cr, width, height| {
        let wf = f64::from(width);
        let hf = f64::from(height);
        let cx = wf * 0.5;
        let cy = hf * 0.5;
        let r = (wf.min(hf) * 0.44).max(8.0);
        let fg = w.color();

        let _ = cr.save();
        cr.set_source_rgba(
            f64::from(fg.red()),
            f64::from(fg.green()),
            f64::from(fg.blue()),
            0.78,
        );
        cr.set_line_width(2.0);
        cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();

        // Flecha curva interior apuntando hacia arriba-derecha (estilo macOS)
        let s = r * 0.52;
        cr.new_path();
        cr.move_to(cx - s * 0.72, cy + s * 0.62);
        cr.curve_to(
            cx - s * 0.72,
            cy - s * 0.15,
            cx - s * 0.25,
            cy - s * 0.30,
            cx + s * 0.16,
            cy - s * 0.30,
        );
        cr.line_to(cx + s * 0.16, cy - s * 0.72);
        cr.line_to(cx + s * 0.82, cy - s * 0.06);
        cr.line_to(cx + s * 0.16, cy + s * 0.56);
        cr.line_to(cx + s * 0.16, cy + s * 0.14);
        cr.curve_to(
            cx - s * 0.24,
            cy + s * 0.14,
            cx - s * 0.52,
            cy + s * 0.30,
            cx - s * 0.72,
            cy + s * 0.62,
        );
        cr.close_path();
        let _ = cr.fill();
        let _ = cr.restore();
    });
    area
}

/// Construye la cabecera con el árbol de directorios en la parte superior de la burbuja.
/// Permite navegar hacia atrás y saltar directamente a cualquier carpeta ancestro dentro de la burbuja.
fn build_directory_tree_header(
    root_path: &Path,
    current_path: &Path,
    on_navigate: Rc<dyn Fn(PathBuf)>,
) -> GtkBox {
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .halign(Align::Fill)
        .hexpand(true)
        .css_classes(["dock-stack-tree-bar"])
        .build();

    let segments = build_directory_tree_segments(root_path, current_path);
    let is_nested = segments.len() > 1;

    if is_nested {
        let back_btn = Button::builder()
            .icon_name("go-previous-symbolic")
            .has_frame(false)
            .valign(Align::Center)
            .css_classes(["dock-stack-tree-back"])
            .build();
        let parent_target = segments[segments.len() - 2].1.clone();
        let nav_back = on_navigate.clone();
        back_btn.connect_clicked(move |_| {
            nav_back(parent_target.clone());
        });
        header.append(&back_btn);
    }

    let crumb_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(3)
        .halign(if is_nested {
            Align::Start
        } else {
            Align::Center
        })
        .valign(Align::Center)
        .hexpand(true)
        .build();

    for (idx, (label, seg_path)) in segments.iter().enumerate() {
        if idx > 0 {
            let sep = Label::builder()
                .label("›")
                .css_classes(["dock-stack-tree-sep"])
                .build();
            crumb_row.append(&sep);
        }
        let is_last = idx + 1 == segments.len();
        let lbl = Label::builder()
            .label(label)
            .ellipsize(pango::EllipsizeMode::Middle)
            .max_width_chars(24)
            .build();

        let crumb_btn = Button::builder()
            .has_frame(false)
            .child(&lbl)
            .css_classes(if is_last {
                &["dock-stack-tree-crumb", "dock-stack-tree-crumb-active"][..]
            } else {
                &["dock-stack-tree-crumb"][..]
            })
            .build();
        if !is_last {
            let target = seg_path.clone();
            let nav_cb = on_navigate.clone();
            crumb_btn.connect_clicked(move |_| {
                nav_cb(target.clone());
            });
        } else {
            crumb_btn.set_can_target(false);
        }
        crumb_row.append(&crumb_btn);
    }

    if is_nested {
        let scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Automatic)
            .vscrollbar_policy(PolicyType::Never)
            .propagate_natural_height(true)
            .hexpand(true)
            .child(&crumb_row)
            .build();
        header.append(&scroll);
    } else {
        header.append(&crumb_row);
    }

    header
}

#[derive(Clone)]
struct FanSlotData {
    label: String,
    target_path: PathBuf,
    is_dir: bool,
    is_open_branches: bool,
    thumb_pb: Option<gdk_pixbuf::Pixbuf>,
    icon_pb: Option<gdk_pixbuf::Pixbuf>,
}

/// Separación vertical entre hijos de la burbuja (`spacing` de `bubble_box`).
const STACK_BUBBLE_SPACING: i32 = 4;

/// Píxeles que el degradado de desenfoque de la barra de título se extiende por debajo de ella.
const STACK_HEADER_FADE_BELOW: f32 = 18.0;

/// Alto de los indicadores de desplazamiento ▲/▼ de la vista de lista.
const STACK_SCROLL_INDICATOR_H: i32 = 24;

/// En la vista de lista sin barra de título (carpeta raíz): cuánto baja el degradado por debajo
/// del indicador ▲ (más corto que con barra de título).
const STACK_LIST_INDICATOR_FADE_BELOW: f32 = 24.0;

/// Desplazamiento automático al dejar el cursor sobre un indicador: px por paso y paso (ms).
const STACK_AUTOSCROLL_STEP_PX: f64 = 5.0;
const STACK_AUTOSCROLL_TICK_MS: u64 = 16;

/// Margen entre el borde del cuerpo de la burbuja y `bubble_box` (`create_popover_surface_with_kind`).
const STACK_BUBBLE_INSET: i32 = 5;

/// Pone la cabecera de ruta de la burbuja flotando sobre `scroll` con el mismo esmerilado de la
/// barra lateral de Branches: desenfoque lineal progresivo en GPU más velo lineal del color del
/// tema, ambos invisibles en reposo y revelados al desplazar el contenido por debajo.
///
/// `inner` (hijo de `scroll`) recibe como margen superior la altura de la cabecera, de modo que
/// en reposo la disposición es idéntica a la de la cabecera apilada encima. Devuelve la altura
/// que tapa la cabecera, para que la navegación por teclado no deje elementos debajo de ella.
/// Pone `bubble_box` a ras de los bordes superior y laterales del cuerpo de la burbuja
/// (`flush = true`) o con el margen interior habitual de `STACK_BUBBLE_INSET` px.
/// Con `flush`, cada vista compensa ese margen en sus propios hijos (`flush_side_extra`).
fn set_bubble_box_flush(bubble_box: &GtkBox, flush: bool) {
    let inset = if flush { 0 } else { STACK_BUBBLE_INSET };
    let g = crate::POPOVER_SHADOW_GUTTER;
    bubble_box.set_margin_start(inset + g);
    bubble_box.set_margin_end(inset + g);
    bubble_box.set_margin_top(inset + g);
    // Abajo, el cuerpo termina `POPOVER_BODY_BOTTOM_INSET` (34,5 px) sobre el borde de la superficie.
    bubble_box.set_margin_bottom(if flush { 35 } else { 40 } + g);
}

/// Margen lateral que deben añadir los hijos de `bubble_box` cuando está a ras (`flush`).
fn flush_side_extra(flush: bool) -> i32 {
    if flush { STACK_BUBBLE_INSET } else { 0 }
}

/// Tinte del degradado lineal (velo) de las barras esmeriladas de la burbuja de carpetas.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StackVeilTint {
    /// Vista de lista: sobre el cristal de la burbuja, el velo deja el color del menú contextual.
    ContextMenu,
    /// Vista de cuadrícula: el velo usa el mismo color y opacidad que el fondo de la burbuja.
    Bubble,
}

thread_local! {
    static STACK_VEIL_CSS: gtk4::CssProvider = {
        let provider = gtk4::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
        provider
    };
}

/// Regenera los velos de las barras esmeriladas con el tema (claro/oscuro) y la escala de
/// transparencia actuales, para que coincidan con el relleno real de las burbujas.
///
/// Cada velo es un degradado lineal que empieza transparente en el extremo interior de la franja
/// (abajo en la cabecera, arriba en el pie) y llega al color completo en el borde de la burbuja.
///
/// Sobre el cristal del compositor va a la mitad: ya no hay un relleno con el que coincidir, y entero se
/// vería como una banda de otro color.
pub(crate) fn refresh_stack_veil_css() {
    let is_dark = libadwaita::StyleManager::default().is_dark();
    let scale = malus_de_common::config::current_liquid_glass_scale();
    let stack = crate::tahoe_bubble_glass_fill(true, is_dark, scale);
    let menu = crate::tahoe_bubble_glass_fill(false, is_dark, scale);

    // Alfa que, compuesto sobre el cristal de la burbuja (alfa `under`), da el del menú (`over`).
    let over_alpha = |under: f64, over: f64| {
        if 1.0 - under < 1e-3 {
            0.0
        } else {
            (1.0 - (1.0 - over) / (1.0 - under)).clamp(0.0, 1.0)
        }
    };
    let strength = if crate::bubbles_use_compositor_glass() { 0.5 } else { 1.0 };
    let rgba = |(r, g, b, _): (f64, f64, f64, f64), a: f64| {
        let a = a * strength;
        format!(
            "rgba({}, {}, {}, {:.3})",
            (r * 255.0).round(),
            (g * 255.0).round(),
            (b * 255.0).round(),
            a
        )
    };
    let rule = |sel: &str, dir: &str, color: String, transparent: String| {
        format!(
            ".dock-stack-frosted.{sel} {{ background-image: linear-gradient(to {dir}, {color} 0%, {transparent} 100%); }}\n"
        )
    };
    let mut css = String::new();
    for (tint_class, top, bot) in [
        (
            "dock-stack-veil-menu",
            (menu[0], over_alpha(stack[0].3, menu[0].3)),
            (menu[1], over_alpha(stack[1].3, menu[1].3)),
        ),
        ("dock-stack-veil-bubble", (stack[0], stack[0].3), (stack[1], stack[1].3)),
    ] {
        css.push_str(&rule(
            &format!("{tint_class} .malus-frosted-header-veil-sidebar"),
            "bottom",
            rgba(top.0, top.1),
            rgba(top.0, 0.0),
        ));
        css.push_str(&rule(
            &format!("{tint_class} .malus-frosted-footer-veil-content"),
            "top",
            rgba(bot.0, bot.1),
            rgba(bot.0, 0.0),
        ));
    }
    STACK_VEIL_CSS.with(|p| p.load_from_string(&css));
}

/// `reserve_header = false` deja la cabecera flotando sobre el contenido sin apartarlo (indicador
/// ▲ de desplazamiento, que sólo aparece con contenido por encima). `footer` añade un pie flotante
/// (indicador ▼) con el mismo degradado en espejo.
#[allow(clippy::too_many_arguments)]
fn attach_frosted_tree_header(
    bubble_box: &GtkBox,
    scroll: &ScrolledWindow,
    inner: &gtk4::Widget,
    header: &GtkBox,
    reserve_header: bool,
    footer: Option<&GtkBox>,
    base_margin_top: i32,
    base_max_content_height: i32,
    fade_below: f32,
    tint: StackVeilTint,
) -> Rc<Cell<i32>> {
    use malus_de_ui::frosted_header::{FrostedHeaderKind, FrostedHeaderOverlay};

    // La barra de título va pegada al borde superior y a los laterales de la burbuja.
    set_bubble_box_flush(bubble_box, true);

    // El degradado de desenfoque baja `fade_below` px por debajo de la barra, para que el
    // contenido ya esté desvanecido al llegar a la altura del nombre de la carpeta. Sin velo de
    // color, esa franja no se distingue del cristal de la burbuja.
    let frosted =
        FrostedHeaderOverlay::new(scroll, header, 20.0, fade_below, FrostedHeaderKind::Sidebar);
    frosted.set_vexpand(false);
    frosted.add_css_class("dock-stack-frosted");
    refresh_stack_veil_css();
    frosted.add_css_class(match tint {
        StackVeilTint::ContextMenu => "dock-stack-veil-menu",
        StackVeilTint::Bubble => "dock-stack-veil-bubble",
    });
    // A ras del cuerpo: mismas esquinas superiores squircle que la burbuja.
    frosted.set_top_squircle_radius(|w| crate::folder_stack_bubble_radius(f64::from(w)) as f32);
    // A ras también por abajo: mismas esquinas inferiores que la burbuja.
    frosted.set_bottom_squircle(true);
    if let Some(footer) = footer {
        frosted.set_footer(footer);
    }
    bubble_box.append(&frosted);

    if !reserve_header {
        inner.set_margin_top(base_margin_top);
        scroll.set_max_content_height(base_max_content_height);
        return Rc::new(Cell::new(STACK_SCROLL_INDICATOR_H));
    }

    let inset = Rc::new(Cell::new(-1));
    let apply = {
        let inset = inset.clone();
        let inner = inner.clone();
        let scroll = scroll.clone();
        move |header_h: i32| {
            let gap = header_h.max(0) + STACK_BUBBLE_SPACING;
            if inset.replace(gap) != gap {
                inner.set_margin_top(base_margin_top + gap);
                scroll.set_max_content_height(base_max_content_height + gap);
            }
        }
    };
    // Medida inicial (la burbuja ya está en su ventana) para no saltar de tamaño al abrir.
    let (_, header_nat, _, _) = header.measure(Orientation::Vertical, -1);
    apply(header_nat);
    frosted.connect_header_height_changed(apply);
    inset
}

/// Indicador de desplazamiento de la lista (chevron ▲ o ▼ centrado), estilo menús de macOS.
fn build_scroll_indicator(up: bool) -> GtkBox {
    let indicator = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .halign(Align::Fill)
        .height_request(STACK_SCROLL_INDICATOR_H)
        .css_classes(["dock-stack-scroll-indicator"])
        .visible(false)
        .build();
    let icon = Image::builder()
        .icon_name(if up { "pan-up-symbolic" } else { "pan-down-symbolic" })
        .pixel_size(14)
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(true)
        .build();
    indicator.append(&icon);
    indicator
}

/// Muestra `up`/`down` sólo cuando hay contenido por encima/debajo de `scroll`, y al dejar el
/// cursor sobre ellos desplaza la lista de forma continua (como los menús largos de macOS).
fn bind_scroll_indicators(scroll: &ScrolledWindow, up: Option<&GtkBox>, down: Option<&GtkBox>) {
    let adj = scroll.vadjustment();
    let sync = {
        let up = up.cloned();
        let down = down.cloned();
        move |adj: &gtk4::Adjustment| {
            let above = adj.value() > adj.lower() + 0.5;
            let below = adj.upper() - adj.value() - adj.page_size() > 0.5;
            if let Some(up) = &up {
                if up.is_visible() != above {
                    up.set_visible(above);
                }
            }
            if let Some(down) = &down {
                if down.is_visible() != below {
                    down.set_visible(below);
                }
            }
        }
    };
    sync(&adj);
    let sync = Rc::new(sync);
    for signal in ["value-changed", "changed"] {
        let sync = sync.clone();
        adj.connect_local(signal, false, move |args| {
            if let Ok(a) = args[0].get::<gtk4::Adjustment>() {
                sync(&a);
            }
            None
        });
    }

    for (indicator, dir) in [(up, -1.0_f64), (down, 1.0_f64)] {
        let Some(indicator) = indicator else { continue };
        let timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let stop = {
            let timer = timer.clone();
            move || {
                if let Some(id) = timer.borrow_mut().take() {
                    id.remove();
                }
            }
        };
        let motion = EventControllerMotion::new();
        {
            let timer = timer.clone();
            let scroll_weak = scroll.downgrade();
            motion.connect_enter(move |_, _, _| {
                if timer.borrow().is_some() {
                    return;
                }
                let scroll_weak = scroll_weak.clone();
                let timer_tick = timer.clone();
                let id = glib::timeout_add_local(
                    Duration::from_millis(STACK_AUTOSCROLL_TICK_MS),
                    move || {
                        let Some(sw) = scroll_weak.upgrade() else {
                            timer_tick.borrow_mut().take();
                            return glib::ControlFlow::Break;
                        };
                        let a = sw.vadjustment();
                        let max = (a.upper() - a.page_size()).max(a.lower());
                        let next = (a.value() + dir * STACK_AUTOSCROLL_STEP_PX).clamp(a.lower(), max);
                        a.set_value(next);
                        if next <= a.lower() || next >= max {
                            timer_tick.borrow_mut().take();
                            return glib::ControlFlow::Break;
                        }
                        glib::ControlFlow::Continue
                    },
                );
                *timer.borrow_mut() = Some(id);
            });
        }
        {
            let stop = stop.clone();
            motion.connect_leave(move |_| stop());
        }
        indicator.add_controller(motion);
        indicator.connect_unmap(move |_| stop());
    }
}

fn scroll_widget_into_view(
    scroll: &ScrolledWindow,
    target: &gtk4::Widget,
    top_inset: i32,
    bottom_inset: i32,
) {
    let Some(content) = scroll.child() else {
        return;
    };
    let Some(bounds) = target.compute_bounds(&content) else {
        return;
    };
    let vadj = scroll.vadjustment();
    let top = f64::from(bounds.y());
    let bottom = f64::from(bounds.y() + bounds.height());
    let cur = vadj.value();
    let page = vadj.page_size();
    let inset = f64::from(top_inset.max(0));
    let inset_b = f64::from(bottom_inset.max(0));
    if top < cur + inset + 4.0 {
        vadj.set_value((top - inset - 6.0).max(vadj.lower()));
    } else if bottom > cur + page - inset_b - 4.0 {
        let max_val = (vadj.upper() - page).max(vadj.lower());
        vadj.set_value((bottom - page + inset_b + 6.0).min(max_val));
    }
}

/// Suelta el contenido y la superficie de la burbuja un momento después de cerrarla y devuelve la
/// memoria al sistema. Cada apertura reconstruye el contenido, así que conservarlo no ahorra nada;
/// las miniaturas sí se conservan, porque volver a decodificarlas se notaría al reabrir.
fn release_stack_content_later(
    popover: &Popover,
    bubble_box: &GtkBox,
    key_slot: &Rc<RefCell<Option<crate::StackKeyHandler>>>,
    close_gen: &Rc<Cell<u64>>,
) {
    let (popover, bubble_box) = (popover.downgrade(), bubble_box.downgrade());
    let (key_slot, close_gen) = (key_slot.clone(), close_gen.clone());
    let closed_gen = close_gen.get();
    glib::timeout_add_local_once(Duration::from_millis(STACK_RELEASE_DELAY_MS), move || {
        // Abrir o cerrar de nuevo cambia la generación: ese cierre tendrá su propia espera.
        if close_gen.get() != closed_gen {
            return;
        }
        let (Some(popover), Some(bubble_box)) = (popover.upgrade(), bubble_box.upgrade()) else {
            return;
        };
        *key_slot.borrow_mut() = None;
        while let Some(child) = bubble_box.first_child() {
            bubble_box.remove(&child);
        }
        gtk4::prelude::WidgetExt::unrealize(&popover);
        malus_de_common::memory::release_free_heap();
    });
}

/// Lienzo interactivo Cairo para la vista de **Abanico (Fan)** sin marco estilo macOS Tahoe:
/// elementos dispuestos en arco ascendente con leve inclinación progresiva (`0° → 14°`),
/// píldoras translúcidas de cristal a la izquierda y miniaturas/iconos a la derecha.
fn build_tahoe_fan_canvas(
    entries: &[FolderEntry],
    total_count: usize,
    current_path: &Path,
    open_branches_label: &str,
    es: bool,
    thumb_gen: u64,
    on_close: Rc<dyn Fn()>,
    on_navigate: Rc<dyn Fn(PathBuf)>,
) -> (DrawingArea, crate::StackKeyHandler) {
    let mut slots: Vec<FanSlotData> = Vec::new();
    let mut pending_thumbs: Vec<(usize, PathBuf, u64)> = Vec::new();
    for (slot_idx, entry) in entries.iter().take(MAX_FAN_ENTRIES).enumerate() {
        let thumb_pb = if is_image_path(&entry.path) {
            match get_cached_image_pixbuf(&entry.path, entry.modified, FAN_THUMB_W) {
                Some(hit) => hit,
                None => {
                    pending_thumbs.push((slot_idx, entry.path.clone(), entry.modified));
                    None
                }
            }
        } else {
            None
        };
        let icon_pb = if thumb_pb.is_none() {
            load_entry_icon_pixbuf(entry, FAN_THUMB_H)
        } else {
            None
        };
        slots.push(FanSlotData {
            label: middle_truncate_label(&entry.name, 38),
            target_path: entry.path.clone(),
            is_dir: entry.is_dir,
            is_open_branches: false,
            thumb_pb,
            icon_pb,
        });
    }

    let top_label = if total_count > MAX_FAN_ENTRIES {
        let extra = total_count - MAX_FAN_ENTRIES;
        if es {
            format!("{extra} más en Branches")
        } else {
            format!("{extra} more in Branches")
        }
    } else {
        open_branches_label.to_string()
    };
    slots.push(FanSlotData {
        label: top_label,
        target_path: current_path.to_path_buf(),
        is_dir: false,
        is_open_branches: true,
        thumb_pb: None,
        icon_pb: None,
    });

    let count = slots.len();
    let canvas_h = ((count as f64) * FAN_STEP_Y + 58.0).max(120.0) as i32;
    let slots_rc = Rc::new(RefCell::new(slots));
    let pill_widths = Rc::new(RefCell::new(vec![160.0_f64; count]));
    let hovered_idx = Rc::new(Cell::new(None::<usize>));

    let area = DrawingArea::builder()
        .content_width(FAN_CANVAS_W)
        .content_height(canvas_h)
        .halign(Align::Center)
        .valign(Align::End)
        .build();
    area.set_size_request(FAN_CANVAS_W, canvas_h);

    for (slot_idx, path, modified) in pending_thumbs {
        let slots_cb = slots_rc.clone();
        let weak_area = area.downgrade();
        request_image_pixbuf_async(&path, modified, FAN_THUMB_W, thumb_gen, move |maybe_pb| {
            let Some(pb) = maybe_pb else {
                return;
            };
            if let Some(slot) = slots_cb.borrow_mut().get_mut(slot_idx) {
                slot.thumb_pb = Some(pb);
            }
            if let Some(area_ref) = weak_area.upgrade() {
                area_ref.queue_draw();
            }
        });
    }

    {
        let slots_d = slots_rc.clone();
        let widths_d = pill_widths.clone();
        let hov_d = hovered_idx.clone();
        area.set_draw_func(move |_, cr, _w, h| {
            let hf = f64::from(h);
            let is_dark = malus_de_common::config::is_dark_mode_active();
            let opacity = malus_de_common::config::load_liquid_glass_opacity();
            let glass_scale = malus_de_common::config::liquid_glass_scale_for(opacity);
            let active_hov = hov_d.get();
            let slots_guard = slots_d.borrow();
            let n = slots_guard.len();
            let mut measured = widths_d.borrow_mut();

            cr.select_font_face(
                "SF Pro Display",
                gtk4::cairo::FontSlant::Normal,
                gtk4::cairo::FontWeight::Normal,
            );
            cr.set_font_size(12.0);

            for (idx, slot) in slots_guard.iter().enumerate() {
                let (cx, cy, angle) = fan_item_layout(idx, n, hf);
                let is_hov = active_hov == Some(idx);

                let text_w = cr
                    .text_extents(&slot.label)
                    .map(|e| e.x_advance())
                    .unwrap_or(110.0);
                let pill_w = (text_w + 24.0).clamp(64.0, 296.0);
                let pill_h = 25.0;
                if idx < measured.len() {
                    measured[idx] = pill_w;
                }

                let _ = cr.save();
                cr.translate(cx, cy);
                cr.rotate(angle);

                // 1. Píldora translúcida Liquid Glass a la izquierda del icono
                let pill_right = -34.0;
                let pill_x = pill_right - pill_w;
                let pill_y = -pill_h * 0.5;
                let pill_r = pill_h * 0.5;

                for (dy, alpha, exp) in [(2.4, 0.13, 1.8), (1.0, 0.18, 0.6)] {
                    rounded_rect_path(
                        cr,
                        pill_x - exp * 0.5,
                        pill_y + dy - exp * 0.5,
                        pill_w + exp,
                        pill_h + exp,
                        pill_r + 0.5,
                    );
                    cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
                    let _ = cr.fill();
                }

                rounded_rect_path(cr, pill_x, pill_y, pill_w, pill_h, pill_r);
                if is_dark {
                    let base = if is_hov { 0.88 } else { 0.74 };
                    let a = malus_de_common::config::scaled_liquid_glass_alpha(
                        base,
                        glass_scale,
                        0.36,
                        0.95,
                    );
                    cr.set_source_rgba(40.0 / 255.0, 45.0 / 255.0, 56.0 / 255.0, a);
                } else {
                    let base = if is_hov { 0.88 } else { 0.72 };
                    let a = malus_de_common::config::scaled_liquid_glass_alpha(
                        base,
                        glass_scale,
                        0.36,
                        0.95,
                    );
                    cr.set_source_rgba(232.0 / 255.0, 242.0 / 255.0, 255.0 / 255.0, a);
                }
                let _ = cr.fill();

                rounded_rect_path(
                    cr,
                    pill_x + 0.5,
                    pill_y + 0.5,
                    pill_w - 1.0,
                    pill_h - 1.0,
                    (pill_r - 0.5).max(1.0),
                );
                cr.set_line_width(1.0);
                if is_dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, if is_hov { 0.40 } else { 0.24 });
                } else {
                    cr.set_source_rgba(1.0, 1.0, 1.0, if is_hov { 0.84 } else { 0.62 });
                }
                let _ = cr.stroke();

                if is_dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
                } else {
                    cr.set_source_rgba(16.0 / 255.0, 20.0 / 255.0, 28.0 / 255.0, 0.94);
                }
                let tx = pill_x + (pill_w - text_w) * 0.5;
                let ty = 4.2;
                cr.move_to(tx, ty);
                let _ = cr.show_text(&slot.label);

                // 2. Miniatura / icono / botón circular en la derecha del arco
                if is_hov {
                    cr.scale(1.07, 1.07);
                }
                if slot.is_open_branches {
                    let r = 21.0;
                    for (dy, alpha, exp) in [(2.5, 0.14, 1.8), (1.0, 0.20, 0.6)] {
                        cr.new_sub_path();
                        cr.arc(0.0, dy, r + exp * 0.5, 0.0, std::f64::consts::TAU);
                        cr.set_source_rgba(0.0, 0.0, 0.0, alpha);
                        let _ = cr.fill();
                    }
                    cr.new_sub_path();
                    cr.arc(0.0, 0.0, r, 0.0, std::f64::consts::TAU);
                    if is_dark {
                        let a = malus_de_common::config::scaled_liquid_glass_alpha(
                            if is_hov { 0.88 } else { 0.74 },
                            glass_scale,
                            0.36,
                            0.95,
                        );
                        cr.set_source_rgba(44.0 / 255.0, 50.0 / 255.0, 62.0 / 255.0, a);
                    } else {
                        let a = malus_de_common::config::scaled_liquid_glass_alpha(
                            if is_hov { 0.88 } else { 0.72 },
                            glass_scale,
                            0.36,
                            0.95,
                        );
                        cr.set_source_rgba(232.0 / 255.0, 242.0 / 255.0, 255.0 / 255.0, a);
                    }
                    let _ = cr.fill();

                    cr.new_sub_path();
                    cr.arc(0.0, 0.0, r - 0.5, 0.0, std::f64::consts::TAU);
                    cr.set_line_width(1.0);
                    if is_dark {
                        cr.set_source_rgba(1.0, 1.0, 1.0, if is_hov { 0.42 } else { 0.26 });
                    } else {
                        cr.set_source_rgba(1.0, 1.0, 1.0, if is_hov { 0.86 } else { 0.64 });
                    }
                    let _ = cr.stroke();

                    if is_dark {
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.94);
                    } else {
                        cr.set_source_rgba(18.0 / 255.0, 22.0 / 255.0, 30.0 / 255.0, 0.90);
                    }
                    draw_open_arrow_glyph(cr, 0.0, 0.0, r);
                } else if let Some(ref pb) = slot.thumb_pb {
                    draw_framed_thumbnail_cairo(
                        cr,
                        pb,
                        0.0,
                        0.0,
                        f64::from(FAN_THUMB_W),
                        f64::from(FAN_THUMB_H),
                        1.8,
                        4.0,
                    );
                } else if let Some(ref pb) = slot.icon_pb {
                    let pw = f64::from(pb.width().max(1));
                    let ph = f64::from(pb.height().max(1));
                    let s = (42.0 / pw).min(42.0 / ph);
                    let dw = pw * s;
                    let dh = ph * s;
                    cr.translate(-dw * 0.5, -dh * 0.5);
                    cr.scale(s, s);
                    gtk4::prelude::GdkCairoContextExt::set_source_pixbuf(cr, pb, 0.0, 0.0);
                    let _ = cr.paint();
                } else {
                    // Respaldo vectorial limpio (carpeta azul Tahoe o documento)
                    rounded_rect_path(cr, -18.0, -16.0, 36.0, 32.0, 6.0);
                    if slot.is_dir {
                        cr.set_source_rgba(0.28, 0.72, 0.98, 0.96);
                    } else {
                        cr.set_source_rgba(0.95, 0.96, 0.98, 0.96);
                    }
                    let _ = cr.fill();
                }

                let _ = cr.restore();
            }
        });
    }

    let hit_test = {
        let slots_h = slots_rc.clone();
        let widths_h = pill_widths.clone();
        move |px: f64, py: f64, h: f64| -> Option<usize> {
            let n = slots_h.borrow().len();
            let widths = widths_h.borrow();
            for idx in (0..n).rev() {
                let (cx, cy, angle) = fan_item_layout(idx, n, h);
                let dx = px - cx;
                let dy = py - cy;
                let cos_a = angle.cos();
                let sin_a = angle.sin();
                let lx = dx * cos_a + dy * sin_a;
                let ly = -dx * sin_a + dy * cos_a;
                let pw = widths.get(idx).copied().unwrap_or(160.0);
                let in_pill = lx >= (-34.0 - pw - 4.0) && lx <= -30.0 && ly.abs() <= 16.0;
                let in_icon = lx >= -28.0 && lx <= 28.0 && ly.abs() <= 24.0;
                if in_pill || in_icon {
                    return Some(idx);
                }
            }
            None
        }
    };

    let motion = EventControllerMotion::new();
    {
        let ht = hit_test.clone();
        let hov = hovered_idx.clone();
        let area_c = area.clone();
        motion.connect_motion(move |_, x, y| {
            let next = ht(x, y, f64::from(area_c.height().max(1)));
            if hov.get() != next {
                hov.set(next);
                area_c.set_cursor_from_name(if next.is_some() { Some("pointer") } else { None });
                area_c.queue_draw();
            }
        });
    }
    {
        let hov = hovered_idx.clone();
        let area_c = area.clone();
        motion.connect_leave(move |_| {
            if hov.get().is_some() {
                hov.set(None);
                area_c.set_cursor_from_name(None);
                area_c.queue_draw();
            }
        });
    }
    area.add_controller(motion);

    let click = GestureClick::new();
    click.set_button(1);
    {
        let ht = hit_test;
        let slots_c = slots_rc.clone();
        let area_c = area.clone();
        let close_click = on_close.clone();
        let nav_click = on_navigate.clone();
        click.connect_released(move |_, _, x, y| {
            if let Some(idx) = ht(x, y, f64::from(area_c.height().max(1))) {
                let action = slots_c.borrow().get(idx).map(|slot| {
                    (slot.is_open_branches, slot.is_dir, slot.target_path.clone())
                });
                if let Some((is_open_branches, is_dir, target_path)) = action {
                    if is_open_branches {
                        close_click();
                        open_path_with_default_app(&target_path);
                    } else if is_dir {
                        nav_click(target_path);
                    } else {
                        close_click();
                        open_path_with_default_app(&target_path);
                    }
                }
            }
        });
    }
    area.add_controller(click);

    // Manejador de teclado completo para el Abanico (↑/↓/Tab/Home/End/Enter/Espacio/type-ahead/Esc)
    let typeahead: Rc<RefCell<(String, Option<Instant>)>> =
        Rc::new(RefCell::new((String::new(), None)));
    let key_handler: crate::StackKeyHandler = {
        let slots_k = slots_rc;
        let hov_k = hovered_idx;
        let area_k = area.clone();
        let close_k = on_close;
        let nav_k = on_navigate;
        let ta_k = typeahead;
        Rc::new(move |key, mods| {
            let n = slots_k.borrow().len();
            if n == 0 {
                return false;
            }
            let cur = hov_k.get();
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            match key {
                gdk::Key::Escape => {
                    close_k();
                    true
                }
                gdk::Key::Up | gdk::Key::Left => {
                    if let Some(next) = crate::step_linear_index(cur, n, 1) {
                        hov_k.set(Some(next));
                        area_k.queue_draw();
                    }
                    true
                }
                gdk::Key::Down | gdk::Key::Right => {
                    if let Some(next) = crate::step_linear_index(cur, n, -1) {
                        hov_k.set(Some(next));
                        area_k.queue_draw();
                    }
                    true
                }
                gdk::Key::Tab if !shift => {
                    if let Some(next) = crate::step_linear_index(cur, n, 1) {
                        hov_k.set(Some(next));
                        area_k.queue_draw();
                    }
                    true
                }
                gdk::Key::Tab if shift => {
                    if let Some(next) = crate::step_linear_index(cur, n, -1) {
                        hov_k.set(Some(next));
                        area_k.queue_draw();
                    }
                    true
                }
                gdk::Key::ISO_Left_Tab => {
                    if let Some(next) = crate::step_linear_index(cur, n, -1) {
                        hov_k.set(Some(next));
                        area_k.queue_draw();
                    }
                    true
                }
                gdk::Key::Home => {
                    hov_k.set(Some(0));
                    area_k.queue_draw();
                    true
                }
                gdk::Key::End => {
                    hov_k.set(Some(n - 1));
                    area_k.queue_draw();
                    true
                }
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => {
                    let target_idx = cur.unwrap_or(0);
                    let action = slots_k.borrow().get(target_idx).map(|slot| {
                        (slot.is_open_branches, slot.is_dir, slot.target_path.clone())
                    });
                    if let Some((is_open_branches, is_dir, target_path)) = action {
                        if is_open_branches {
                            close_k();
                            open_path_with_default_app(&target_path);
                        } else if is_dir {
                            nav_k(target_path);
                        } else {
                            close_k();
                            open_path_with_default_app(&target_path);
                        }
                    }
                    true
                }
                _ => {
                    if !mods.intersects(
                        gdk::ModifierType::CONTROL_MASK
                            | gdk::ModifierType::ALT_MASK
                            | gdk::ModifierType::SUPER_MASK,
                    ) {
                        if let Some(ch) = key.to_unicode() {
                            if !ch.is_control() && !ch.is_whitespace() {
                                let query = {
                                    let mut buf = ta_k.borrow_mut();
                                    let expired = buf
                                        .1
                                        .is_none_or(|t| t.elapsed() > Duration::from_millis(750));
                                    if expired {
                                        buf.0.clear();
                                    }
                                    buf.0.push(ch);
                                    buf.1 = Some(Instant::now());
                                    buf.0.clone()
                                };
                                let labels: Vec<String> = slots_k
                                    .borrow()
                                    .iter()
                                    .map(|s| s.label.clone())
                                    .collect();
                                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                                let start_after = if query.chars().count() == 1 { cur } else { None };
                                if let Some(found) =
                                    crate::find_typeahead_index(&refs, &query, start_after)
                                {
                                    hov_k.set(Some(found));
                                    area_k.queue_draw();
                                    return true;
                                }
                            }
                        }
                    }
                    false
                }
            }
        })
    };

    (area, key_handler)
}

fn populate_stack_bubble_content(
    bubble_box: &GtkBox,
    on_close: Rc<dyn Fn()>,
    attach_options_submenu: StackOptionsSubmenuFn,
    root_path: &Path,
    current_path: &Path,
    folder_cfg: &DockFolderConfig,
    on_navigate: Rc<dyn Fn(PathBuf)>,
) -> (DockFolderViewAs, crate::StackKeyHandler) {
    while let Some(child) = bubble_box.first_child() {
        bubble_box.remove(&child);
    }
    // Cada vista decide si la barra de título va a ras del borde superior de la burbuja.
    set_bubble_box_flush(bubble_box, false);

    let es = malus_de_common::is_spanish_locale();
    let is_at_root = current_path == root_path;
    let parent_dir_opt = if !is_at_root {
        current_path.parent().map(Path::to_path_buf)
    } else {
        None
    };
    let thumb_gen = begin_active_popup_thumb_generation();
    let (entries, total_count) =
        load_folder_entries(current_path, folder_cfg.sort_by, MAX_BUBBLE_ENTRIES);
    let effective_view = resolve_effective_view(folder_cfg.view_as, total_count, is_at_root);

    let open_branches_label = if es {
        "Abrir en Branches"
    } else {
        "Open in Branches"
    };

    let key_handler: crate::StackKeyHandler = match effective_view {
        DockFolderViewAs::List => {
            // En la raíz no hay barra de título: el indicador ▲ hace de cabecera flotante (sólo
            // visible con contenido por encima) con el mismo degradado lineal. Abajo, el ▼.
            let up_indicator = is_at_root.then(|| build_scroll_indicator(true));
            let down_indicator = build_scroll_indicator(false);
            let (tree_header, fade_below) = if let Some(up) = &up_indicator {
                (up.clone(), STACK_LIST_INDICATOR_FADE_BELOW)
            } else {
                (
                    build_directory_tree_header(root_path, current_path, on_navigate.clone()),
                    STACK_HEADER_FADE_BELOW,
                )
            };
            let side = 4 + flush_side_extra(true);
            // A ras, `bubble_box` ocupa también los márgenes interiores: mismo ancho de burbuja.
            bubble_box.set_size_request(316 + 2 * flush_side_extra(true), -1);

            let list_box = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(1)
                .margin_bottom(2 + flush_side_extra(true))
                .margin_start(side)
                .margin_end(side)
                .build();

            // (botón, etiqueta para type-ahead, es_en_scroll, es_dir_o_opciones)
            let mut list_items: Vec<(Button, String, bool, bool)> = Vec::new();

            if entries.is_empty() {
                let empty_lbl = Label::builder()
                    .label(if es { "Carpeta vacía" } else { "Empty folder" })
                    .css_classes(["dock-stack-empty-label"])
                    .margin_top(16)
                    .margin_bottom(16)
                    .build();
                list_box.append(&empty_lbl);
            } else {
                for entry in &entries {
                    let row = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .spacing(8)
                        .valign(Align::Center)
                        .build();
                    row.append(&create_entry_visual_widget(entry, LIST_THUMB_PX, thumb_gen));
                    let lbl = Label::builder()
                        .label(&entry.name)
                        .xalign(0.0)
                        .hexpand(true)
                        .ellipsize(pango::EllipsizeMode::Middle)
                        .max_width_chars(38)
                        .build();
                    row.append(&lbl);
                    if entry.is_dir {
                        let chev = Label::builder()
                            .label("›")
                            .css_classes(["dock-stack-list-chevron"])
                            .build();
                        row.append(&chev);
                    }
                    let btn = Button::builder()
                        .has_frame(false)
                        .child(&row)
                        .css_classes(["dock-stack-list-item"])
                        .build();
                    let target = entry.path.clone();
                    let is_dir = entry.is_dir;
                    let close_c = on_close.clone();
                    let nav_c = on_navigate.clone();
                    btn.connect_clicked(move |_| {
                        if is_dir {
                            nav_c(target.clone());
                        } else {
                            close_c();
                            open_path_with_default_app(&target);
                        }
                    });
                    list_items.push((btn.clone(), entry.name.clone(), true, entry.is_dir));
                    list_box.append(&btn);
                }
            }


            // «Opciones» y «Abrir en…» van al final de la lista desplazable (como en macOS). La
            // lista se abre desplazada hasta abajo: con el Dock debajo, lo primero que se ve junto
            // al icono es «Abrir en Branches», luego «Opciones ›» y, hacia arriba, los archivos.
            let sep = GtkBox::builder()
                .css_classes(["dock-stack-list-sep", "dock-stack-list-sep-inline"])
                .hexpand(true)
                .build();
            list_box.append(&sep);

            let footer_box = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(1)
                .margin_bottom(2)
                .build();

            // Fila «Opciones ›» estilo macOS Tahoe
            let opt_label_str = if es { "Opciones" } else { "Options" };
            let opt_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(8)
                .valign(Align::Center)
                .build();
            let opt_lbl = Label::builder()
                .label(opt_label_str)
                .xalign(0.0)
                .hexpand(true)
                .build();
            let opt_chev = Label::builder()
                .label("›")
                .css_classes(["dock-stack-list-chevron"])
                .build();
            opt_row.append(&opt_lbl);
            opt_row.append(&opt_chev);
            let opt_btn = Button::builder()
                .has_frame(false)
                .child(&opt_row)
                .css_classes(["dock-stack-list-item"])
                .build();
            // «Opciones ›» abre un submenú lateral (al pasar el cursor o al pulsar), como en macOS.
            let close_options_submenu = attach_options_submenu(&opt_btn);
            list_items.push((opt_btn.clone(), opt_label_str.to_string(), true, true));
            footer_box.append(&opt_btn);

            let open_lbl = Label::builder()
                .label(open_branches_label)
                .xalign(0.0)
                .hexpand(true)
                .build();
            let open_btn = Button::builder()
                .has_frame(false)
                .child(&open_lbl)
                .css_classes(["dock-stack-list-item"])
                .build();
            let close_open = on_close.clone();
            let curr_open = current_path.to_path_buf();
            open_btn.connect_clicked(move |_| {
                close_open();
                open_path_with_default_app(&curr_open);
            });
            list_items.push((open_btn.clone(), open_branches_label.to_string(), true, false));
            footer_box.append(&open_btn);
            list_box.append(&footer_box);

            // La lista ya incluye el pie (separador + 2 filas, ~75 px): misma altura máxima de
            // burbuja que con el pie fijo debajo, salvo que no quepa en el monitor. Si la burbuja
            // fuera más alta que el hueco entre la barra superior y el Dock, el compositor la
            // recortaría por abajo y el final de la lista («Opciones», «Abrir en Branches») quedaría
            // oculto aunque la lista esté desplazada hasta el fondo.
            let header_reserve = if is_at_root { 0 } else { STACK_LIST_HEADER_RESERVE };
            let list_max_h = stack_bubble_available_body_height(bubble_box)
                .map_or(520 + 75, |avail| (avail - header_reserve).clamp(160, 520 + 75));
            let scroll = ScrolledWindow::builder()
                .hscrollbar_policy(PolicyType::Never)
                .vscrollbar_policy(PolicyType::Automatic)
                .propagate_natural_height(true)
                .max_content_height(list_max_h)
                .child(&list_box)
                .build();
            // Margen superior en reposo igual que antes: en la raíz, 6 px más los 5 px de margen
            // interior que ya no tiene `bubble_box` a ras; bajo la barra, 2 px.
            let base_margin_top = if is_at_root { 6 + STACK_BUBBLE_INSET } else { 2 };
            let top_inset = attach_frosted_tree_header(
                bubble_box,
                &scroll,
                list_box.upcast_ref(),
                &tree_header,
                !is_at_root,
                Some(&down_indicator),
                base_margin_top,
                list_max_h,
                fade_below,
                StackVeilTint::ContextMenu,
            );
            bind_scroll_indicators(&scroll, up_indicator.as_ref(), Some(&down_indicator));
            let autoscroll_indicators: Vec<&GtkBox> =
                up_indicator.iter().chain(std::iter::once(&down_indicator)).collect();
            let scroll_pinned =
                pin_scroll_to_bottom_until_user_scrolls(&scroll, &autoscroll_indicators);

            // Cerrar el submenú de opciones al pasar el cursor por cualquier otra fila.
            for (btn, _, _, _) in &list_items {
                if *btn == opt_btn {
                    continue;
                }
                let close_sub = close_options_submenu.clone();
                let motion = EventControllerMotion::new();
                motion.connect_enter(move |_, _, _| close_sub());
                btn.add_controller(motion);
            }

            let items_rc = Rc::new(list_items);
            let sel_idx = Rc::new(Cell::new(None::<usize>));
            let ta: Rc<RefCell<(String, Option<Instant>)>> =
                Rc::new(RefCell::new((String::new(), None)));

            // Limpiar selección por teclado si el ratón entra sobre la lista
            {
                let items_m = items_rc.clone();
                let sel_m = sel_idx.clone();
                let motion = EventControllerMotion::new();
                motion.connect_motion(move |_, _, _| {
                    if let Some(prev) = sel_m.replace(None) {
                        if let Some((btn, _, _, _)) = items_m.get(prev) {
                            btn.remove_css_class("dock-stack-list-kbd-selected");
                        }
                    }
                });
                bubble_box.add_controller(motion);
            }

            let select_row = {
                let items_s = items_rc.clone();
                let sel_s = sel_idx.clone();
                let scroll_s = scroll;
                Rc::new(move |next: usize| {
                    scroll_pinned.set(false);
                    if let Some(prev) = sel_s.get() {
                        if let Some((b, _, _, _)) = items_s.get(prev) {
                            b.remove_css_class("dock-stack-list-kbd-selected");
                        }
                    }
                    if let Some((b, _, in_scroll, _)) = items_s.get(next) {
                        b.add_css_class("dock-stack-list-kbd-selected");
                        sel_s.set(Some(next));
                        if *in_scroll {
                            scroll_widget_into_view(
                                &scroll_s,
                                b.upcast_ref(),
                                top_inset.get(),
                                STACK_SCROLL_INDICATOR_H,
                            );
                        }
                    }
                })
            };

            let close_k = on_close;
            let nav_k = on_navigate;
            let parent_k = parent_dir_opt;
            Rc::new(move |key, mods| {
                let n = items_rc.len();
                let cur = sel_idx.get();
                let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
                let alt = mods.contains(gdk::ModifierType::ALT_MASK);
                match key {
                    gdk::Key::Escape => {
                        close_k();
                        true
                    }
                    gdk::Key::BackSpace => {
                        if let Some(ref parent) = parent_k {
                            nav_k(parent.clone());
                            return true;
                        }
                        false
                    }
                    gdk::Key::Left => {
                        if let Some(ref parent) = parent_k {
                            nav_k(parent.clone());
                            return true;
                        }
                        alt
                    }
                    gdk::Key::Down | gdk::Key::Tab if !shift => {
                        if let Some(next) = crate::step_linear_index(cur, n, 1) {
                            select_row(next);
                        }
                        true
                    }
                    gdk::Key::Up | gdk::Key::ISO_Left_Tab => {
                        if let Some(next) = crate::step_linear_index(cur, n, -1) {
                            select_row(next);
                        }
                        true
                    }
                    gdk::Key::Tab if shift => {
                        if let Some(next) = crate::step_linear_index(cur, n, -1) {
                            select_row(next);
                        }
                        true
                    }
                    gdk::Key::Home => {
                        if n > 0 {
                            select_row(0);
                        }
                        true
                    }
                    gdk::Key::End => {
                        if n > 0 {
                            select_row(n - 1);
                        }
                        true
                    }
                    gdk::Key::Right => {
                        if let Some((btn, _, _, can_enter)) = cur.and_then(|i| items_rc.get(i)) {
                            if *can_enter {
                                btn.emit_clicked();
                                return true;
                            }
                        }
                        true
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => {
                        let target = cur.unwrap_or(0);
                        if let Some((btn, _, _, _)) = items_rc.get(target) {
                            btn.emit_clicked();
                        }
                        true
                    }
                    _ => {
                        if !mods.intersects(
                            gdk::ModifierType::CONTROL_MASK
                                | gdk::ModifierType::ALT_MASK
                                | gdk::ModifierType::SUPER_MASK,
                        ) {
                            if let Some(ch) = key.to_unicode() {
                                if !ch.is_control() && !ch.is_whitespace() {
                                    let query = {
                                        let mut buf = ta.borrow_mut();
                                        let expired = buf
                                            .1
                                            .is_none_or(|t| t.elapsed() > Duration::from_millis(750));
                                        if expired {
                                            buf.0.clear();
                                        }
                                        buf.0.push(ch);
                                        buf.1 = Some(Instant::now());
                                        buf.0.clone()
                                    };
                                    let refs: Vec<&str> =
                                        items_rc.iter().map(|(_, l, _, _)| l.as_str()).collect();
                                    let start_after =
                                        if query.chars().count() == 1 { cur } else { None };
                                    if let Some(found) =
                                        crate::find_typeahead_index(&refs, &query, start_after)
                                    {
                                        select_row(found);
                                        return true;
                                    }
                                }
                            }
                        }
                        false
                    }
                }
            })
        }
        DockFolderViewAs::Fan => {
            bubble_box.set_size_request(FAN_CANVAS_W, -1);
            let (canvas, fan_key_handler) = build_tahoe_fan_canvas(
                &entries,
                total_count,
                current_path,
                open_branches_label,
                es,
                thumb_gen,
                on_close,
                on_navigate,
            );
            bubble_box.append(&canvas);
            fan_key_handler
        }
        DockFolderViewAs::Grid | DockFolderViewAs::Automatic => {
            let tree_header =
                build_directory_tree_header(root_path, current_path, on_navigate.clone());

            let total_tiles = entries.len() + 1;
            let cols = grid_columns_for_count(total_tiles);
            let target_w = (cols as i32) * 106 + 34;
            bubble_box.set_size_request(target_w + 2 * flush_side_extra(true), -1);

            let flow = FlowBox::builder()
                .homogeneous(true)
                .min_children_per_line(cols)
                .max_children_per_line(cols)
                .column_spacing(6)
                .row_spacing(10)
                .selection_mode(SelectionMode::None)
                .margin_top(6)
                .margin_bottom(14 + flush_side_extra(true))
                .margin_start(14 + flush_side_extra(true))
                .margin_end(14 + flush_side_extra(true))
                .build();

            let mut grid_tiles: Vec<(Button, String)> = Vec::with_capacity(total_tiles);

            for entry in &entries {
                let tile_box = GtkBox::builder()
                    .orientation(Orientation::Vertical)
                    .spacing(4)
                    .halign(Align::Center)
                    .valign(Align::Start)
                    .width_request(92)
                    .build();
                tile_box.append(&create_grid_entry_visual(entry, thumb_gen));
                let lbl = Label::builder()
                    .label(&entry.name)
                    .ellipsize(pango::EllipsizeMode::Middle)
                    .max_width_chars(15)
                    .single_line_mode(true)
                    .halign(Align::Center)
                    .css_classes(["dock-stack-grid-label"])
                    .build();
                tile_box.append(&lbl);

                let btn = Button::builder()
                    .has_frame(false)
                    .child(&tile_box)
                    .css_classes(["dock-stack-grid-item"])
                    .build();
                let target = entry.path.clone();
                let is_dir = entry.is_dir;
                let close_c = on_close.clone();
                let nav_c = on_navigate.clone();
                btn.connect_clicked(move |_| {
                    if is_dir {
                        nav_c(target.clone());
                    } else {
                        close_c();
                        open_path_with_default_app(&target);
                    }
                });
                grid_tiles.push((btn.clone(), entry.name.clone()));
                flow.insert(&btn, -1);
            }

            // Tarjeta final «Abrir en Branches» con círculo y flecha curva estilo macOS Tahoe
            let open_tile = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(4)
                .halign(Align::Center)
                .valign(Align::Start)
                .width_request(92)
                .build();
            let circle_holder = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .halign(Align::Center)
                .valign(Align::Center)
                .width_request(GRID_THUMB_W)
                .height_request(GRID_THUMB_H)
                .build();
            circle_holder.append(&create_open_in_branches_circle_icon(50));
            open_tile.append(&circle_holder);
            let open_lbl = Label::builder()
                .label(open_branches_label)
                .ellipsize(pango::EllipsizeMode::End)
                .max_width_chars(16)
                .single_line_mode(true)
                .halign(Align::Center)
                .css_classes(["dock-stack-grid-label"])
                .build();
            open_tile.append(&open_lbl);
            let open_btn = Button::builder()
                .has_frame(false)
                .child(&open_tile)
                .css_classes(["dock-stack-grid-item"])
                .build();
            let close_open = on_close.clone();
            let curr_open = current_path.to_path_buf();
            open_btn.connect_clicked(move |_| {
                close_open();
                open_path_with_default_app(&curr_open);
            });
            grid_tiles.push((open_btn.clone(), open_branches_label.to_string()));
            flow.insert(&open_btn, -1);

            let scroll = ScrolledWindow::builder()
                .hscrollbar_policy(PolicyType::Never)
                .vscrollbar_policy(PolicyType::Automatic)
                .propagate_natural_height(true)
                .max_content_height(460)
                .child(&flow)
                .build();
            let top_inset = attach_frosted_tree_header(
                bubble_box,
                &scroll,
                flow.upcast_ref(),
                &tree_header,
                true,
                None,
                6,
                460,
                STACK_HEADER_FADE_BELOW,
                StackVeilTint::Bubble,
            );

            let tiles_rc = Rc::new(grid_tiles);
            let sel_idx = Rc::new(Cell::new(None::<usize>));
            let ta: Rc<RefCell<(String, Option<Instant>)>> =
                Rc::new(RefCell::new((String::new(), None)));

            // Al mover el ratón en cuadrícula, quitar el marco de teclado para mantener la vista limpia
            {
                let tiles_m = tiles_rc.clone();
                let sel_m = sel_idx.clone();
                let motion = EventControllerMotion::new();
                motion.connect_motion(move |_, _, _| {
                    if let Some(prev) = sel_m.replace(None) {
                        if let Some((btn, _)) = tiles_m.get(prev) {
                            btn.remove_css_class("dock-stack-grid-kbd-selected");
                        }
                    }
                });
                flow.add_controller(motion);
            }

            let select_tile = {
                let tiles_s = tiles_rc.clone();
                let sel_s = sel_idx.clone();
                let scroll_s = scroll;
                Rc::new(move |next: usize| {
                    if let Some(prev) = sel_s.get() {
                        if let Some((b, _)) = tiles_s.get(prev) {
                            b.remove_css_class("dock-stack-grid-kbd-selected");
                        }
                    }
                    if let Some((b, _)) = tiles_s.get(next) {
                        b.add_css_class("dock-stack-grid-kbd-selected");
                        sel_s.set(Some(next));
                        scroll_widget_into_view(&scroll_s, b.upcast_ref(), top_inset.get(), 0);
                    }
                })
            };

            let cols_usize = (cols as usize).max(1);
            let close_k = on_close;
            let nav_k = on_navigate;
            let parent_k = parent_dir_opt;
            Rc::new(move |key, mods| {
                let n = tiles_rc.len();
                let cur = sel_idx.get();
                let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
                let alt = mods.contains(gdk::ModifierType::ALT_MASK);
                match key {
                    gdk::Key::Escape => {
                        close_k();
                        true
                    }
                    gdk::Key::BackSpace => {
                        if let Some(ref parent) = parent_k {
                            nav_k(parent.clone());
                            return true;
                        }
                        false
                    }
                    gdk::Key::Left if alt => {
                        if let Some(ref parent) = parent_k {
                            nav_k(parent.clone());
                            return true;
                        }
                        false
                    }
                    gdk::Key::Left => {
                        if let Some(next) = crate::step_grid_index(cur, n, cols_usize, -1, 0) {
                            select_tile(next);
                        }
                        true
                    }
                    gdk::Key::Right => {
                        if let Some(next) = crate::step_grid_index(cur, n, cols_usize, 1, 0) {
                            select_tile(next);
                        }
                        true
                    }
                    gdk::Key::Up => {
                        if let Some(next) = crate::step_grid_index(cur, n, cols_usize, 0, -1) {
                            select_tile(next);
                        }
                        true
                    }
                    gdk::Key::Down => {
                        if let Some(next) = crate::step_grid_index(cur, n, cols_usize, 0, 1) {
                            select_tile(next);
                        }
                        true
                    }
                    gdk::Key::Tab if !shift => {
                        if let Some(next) = crate::step_linear_index(cur, n, 1) {
                            select_tile(next);
                        }
                        true
                    }
                    gdk::Key::Tab if shift => {
                        if let Some(next) = crate::step_linear_index(cur, n, -1) {
                            select_tile(next);
                        }
                        true
                    }
                    gdk::Key::ISO_Left_Tab => {
                        if let Some(next) = crate::step_linear_index(cur, n, -1) {
                            select_tile(next);
                        }
                        true
                    }
                    gdk::Key::Home => {
                        if n > 0 {
                            select_tile(0);
                        }
                        true
                    }
                    gdk::Key::End => {
                        if n > 0 {
                            select_tile(n - 1);
                        }
                        true
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => {
                        let target = cur.unwrap_or(0);
                        if let Some((btn, _)) = tiles_rc.get(target) {
                            btn.emit_clicked();
                        }
                        true
                    }
                    _ => {
                        if !mods.intersects(
                            gdk::ModifierType::CONTROL_MASK
                                | gdk::ModifierType::ALT_MASK
                                | gdk::ModifierType::SUPER_MASK,
                        ) {
                            if let Some(ch) = key.to_unicode() {
                                if !ch.is_control() && !ch.is_whitespace() {
                                    let query = {
                                        let mut buf = ta.borrow_mut();
                                        let expired = buf
                                            .1
                                            .is_none_or(|t| t.elapsed() > Duration::from_millis(750));
                                        if expired {
                                            buf.0.clear();
                                        }
                                        buf.0.push(ch);
                                        buf.1 = Some(Instant::now());
                                        buf.0.clone()
                                    };
                                    let refs: Vec<&str> =
                                        tiles_rc.iter().map(|(_, l)| l.as_str()).collect();
                                    let start_after =
                                        if query.chars().count() == 1 { cur } else { None };
                                    if let Some(found) =
                                        crate::find_typeahead_index(&refs, &query, start_after)
                                    {
                                        select_tile(found);
                                        return true;
                                    }
                                }
                            }
                        }
                        false
                    }
                }
            })
        }
    };

    (effective_view, key_handler)
}

/// Alto aproximado que añade la barra de ruta (subcarpetas) encima de la lista desplazable.
const STACK_LIST_HEADER_RESERVE: i32 = 44;

/// Alto máximo del cuerpo de la burbuja de carpeta para que quepa entera en el monitor: entre la
/// barra superior y el Dock (con el Dock abajo) o la altura útil del monitor (Dock a un lado).
/// `None` si la burbuja aún no está dentro del Dock o no se conoce el monitor.
fn stack_bubble_available_body_height(bubble_box: &GtkBox) -> Option<i32> {
    // Margen libre bajo la barra superior y, con el Dock abajo, entre el borde superior del
    // botón y el cuerpo de la burbuja (cola y separación).
    const TOP_GAP: i32 = 10;
    const DOCK_GAP: i32 = 26;
    let popover = bubble_box.ancestor(Popover::static_type())?;
    let anchor = popover.parent()?;
    let root = anchor.root()?;
    let root_w = root.upcast_ref::<gtk4::Widget>();
    let surface = root.native()?.surface()?;
    let monitor = gdk::Display::default()?.monitor_at_surface(&surface)?;
    let monitor_h = monitor.geometry().height();
    let below = if crate::DOCK_CURRENT_POSITION.get() == DockPosition::Bottom {
        let origin = anchor.compute_point(root_w, &gtk4::graphene::Point::new(0.0, 0.0))?;
        (root_w.height() - origin.y().round() as i32).max(0) + DOCK_GAP
    } else {
        0
    };
    Some(monitor_h - malus_de_common::config::TOP_BAR_HEIGHT - TOP_GAP - below)
}

/// Abre la lista desplazada hasta abajo («Abrir en Branches» y «Opciones ›» junto al Dock) y la
/// mantiene ahí mientras su altura cambia al maquetarse, al cargar miniaturas o cuando GTK la
/// desplaza solo (p. ej. para mostrar la fila que recibe el foco al abrir la burbuja). Deja de
/// forzarla sólo con entrada real del usuario: rueda o panel táctil, la barra de desplazamiento
/// el desplazamiento automático al pasar por los indicadores ▲/▼ (`autoscroll_indicators`) o la
/// navegación por teclado (que pone a `false` la celda devuelta).
fn pin_scroll_to_bottom_until_user_scrolls(
    scroll: &ScrolledWindow,
    autoscroll_indicators: &[&GtkBox],
) -> Rc<Cell<bool>> {
    let adj = scroll.vadjustment();
    let pinned = Rc::new(Cell::new(true));
    // El ajuste emite `changed` en mitad de la maquetación del viewport: si se mueve el valor ahí,
    // GTK lo acepta pero sigue dibujando la lista en la posición anterior hasta el siguiente
    // desplazamiento (el pie con «Opciones» y «Abrir en Branches» quedaba oculto aunque el valor
    // ya estuviera al fondo). Por eso el salto se hace justo después, en un idle, y se fuerza a
    // recolocar el contenido.
    let snap_queued = Rc::new(Cell::new(false));
    let snap = {
        let pinned = pinned.clone();
        let scroll_w = scroll.downgrade();
        move |_: &gtk4::Adjustment| {
            if !pinned.get() || snap_queued.replace(true) {
                return;
            }
            let pinned = pinned.clone();
            let scroll_w = scroll_w.clone();
            let snap_queued = snap_queued.clone();
            glib::idle_add_local_once(move || {
                snap_queued.set(false);
                let Some(scroll) = scroll_w.upgrade() else {
                    return;
                };
                if !pinned.get() {
                    return;
                }
                let adj = scroll.vadjustment();
                let bottom = (adj.upper() - adj.page_size()).max(adj.lower());
                if (adj.value() - bottom).abs() > 0.5 {
                    adj.set_value(bottom);
                }
                if let Some(child) = scroll.child() {
                    child.queue_allocate();
                }
                scroll.queue_draw();
            });
        }
    };
    snap(&adj);
    adj.connect_changed(snap.clone());
    adj.connect_value_changed(snap.clone());
    // Al mostrarse la burbuja, otra pasada ya con la maquetación definitiva.
    scroll.connect_map(move |s| snap(&s.vadjustment()));

    let unpin = {
        let pinned = pinned.clone();
        move || pinned.set(false)
    };
    let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
    wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let unpin = unpin.clone();
        wheel.connect_scroll_begin(move |_| unpin());
    }
    {
        let unpin = unpin.clone();
        wheel.connect_scroll(move |_, _, dy| {
            if dy != 0.0 {
                unpin();
            }
            glib::Propagation::Proceed
        });
    }
    scroll.add_controller(wheel);
    for indicator in autoscroll_indicators {
        let unpin = unpin.clone();
        let hover = EventControllerMotion::new();
        hover.connect_enter(move |_, _, _| unpin());
        indicator.add_controller(hover);
    }
    let bar_press = GestureClick::new();
    bar_press.set_propagation_phase(gtk4::PropagationPhase::Capture);
    bar_press.connect_pressed(move |_, _, _, _| unpin());
    scroll.vscrollbar().add_controller(bar_press);
    pinned
}

fn create_context_section_header(title: &str) -> Label {
    Label::builder()
        .label(title)
        .xalign(0.0)
        .margin_start(25)
        .margin_end(12)
        .margin_top(4)
        .margin_bottom(2)
        .css_classes(["dock-folder-menu-section-header"])
        .build()
}

/// Crea el submenú «Opciones ›» de la vista de lista para la fila dada y devuelve cómo cerrarlo.
type StackOptionsSubmenuFn = Rc<dyn Fn(&Button) -> Rc<dyn Fn()>>;

/// Submenú lateral Liquid Glass «Opciones ›» de la burbuja de carpeta en vista de lista, con las
/// mismas secciones que el menú contextual. Se abre al pasar el cursor por `trigger` o al pulsarlo,
/// a la derecha salvo que no quepa (ver `place_side_submenu`). Elegir una opción
/// cierra el submenú y la burbuja (`close_stack`) y aplica el cambio.
fn attach_stack_options_submenu(
    trigger: &Button,
    folder_cfg: &DockFolderConfig,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
    stack_popover: &Popover,
    close_stack: Rc<dyn Fn()>,
) -> Rc<dyn Fn()> {
    let sub_popover = Popover::builder()
        .css_classes(["malus-popover-menu", "malus-dock-popover"])
        .has_arrow(false)
        .autohide(false)
        .position(gtk4::PositionType::Right)
        .build();
    let sub_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .build();
    sub_box.set_size_request(214, -1);

    let close_sub: Rc<dyn Fn()> = {
        let sp = sub_popover.downgrade();
        Rc::new(move || {
            if let Some(sp) = sp.upgrade() {
                if sp.is_visible() {
                    sp.popdown();
                }
            }
        })
    };
    {
        let close_sub = close_sub.clone();
        append_folder_view_option_sections(
            &sub_box,
            folder_cfg,
            dock_config,
            on_refresh,
            Rc::new(move || {
                close_sub();
                close_stack();
            }),
        );
    }

    let sub_surface = create_submenu_surface(&sub_box);
    sub_popover.set_child(Some(&sub_surface));
    crate::attach_popover_to_anchor(trigger, &sub_popover);
    crate::apply_dock_popover_input_region(&sub_popover, 18, 0);
    crate::register_dock_submenu_for_trigger(trigger, &sub_popover, &sub_box);

    let open_sub = {
        let sp = sub_popover.clone();
        let surf = sub_surface.clone();
        let trig = trigger.clone();
        let parent_weak = stack_popover.downgrade();
        Rc::new(move || {
            let Some(parent) = parent_weak.upgrade() else {
                return;
            };
            place_side_submenu(&sp, trig.upcast_ref(), &surf, &parent);
            if !sp.is_visible() {
                sp.popup();
                surf.queue_draw();
            }
        })
    };
    {
        let open_c = open_sub.clone();
        trigger.connect_clicked(move |_| open_c());
        let motion = EventControllerMotion::new();
        motion.connect_enter(move |_, _, _| open_sub());
        trigger.add_controller(motion);
    }

    // Cerrar con la burbuja, y al rehacer su contenido (navegar a otra carpeta).
    let closed_handler = {
        let close_sub = close_sub.clone();
        stack_popover.connect_closed(move |_| close_sub())
    };
    {
        let close_sub = close_sub.clone();
        trigger.connect_unmap(move |_| close_sub());
    }
    {
        let stack_weak = stack_popover.downgrade();
        let handler = RefCell::new(Some(closed_handler));
        trigger.connect_unrealize(move |_| {
            if let (Some(stack), Some(id)) = (stack_weak.upgrade(), handler.borrow_mut().take()) {
                stack.disconnect(id);
            }
        });
    }

    close_sub
}

/// Coloca un submenú lateral (`create_submenu_surface`) junto al menú padre (`parent`, el popover
/// que contiene a `trigger`), separado `SUBMENU_GAP` px de su cuerpo (negativo: solapado) y con su
/// borde inferior bajo el del padre esa misma distancia de solape: crece hacia arriba y no se mete
/// bajo el Dock.
///
/// Va a la derecha; si no cabe, el compositor lo voltea a la izquierda (`FLIP_X` del
/// `xdg_positioner`). Por eso la separación va en el rectángulo de anclaje, simétrico respecto
/// al cuerpo del padre, y no en el desplazamiento X, que el volteo no invierte.
fn place_side_submenu(sub: &Popover, trigger: &gtk4::Widget, surface: &Overlay, parent: &Popover) {
    // Margen de sombra del submenú (`create_submenu_surface`): su cuerpo empieza 18 px dentro.
    const SUB_GUTTER: i32 = 18;
    // Separación visible entre el cuerpo del padre y el del submenú (negativa: se solapan).
    const SUBMENU_GAP: i32 = -9;

    let (_, sub_h, _, _) = surface.measure(Orientation::Vertical, -1);

    // Cuerpo del padre en coordenadas de `trigger`: la superficie del popover padre deja
    // `POPOVER_SHADOW_GUTTER` px a los lados y, abajo, además la franja de la cola.
    let g = crate::POPOVER_SHADOW_GUTTER;
    let (body_left, body_right, body_bottom) = parent
        .child()
        .and_then(|child| {
            let origin = trigger.compute_point(&child, &gtk4::graphene::Point::new(0.0, 0.0))?;
            let ox = origin.x().round() as i32;
            let oy = origin.y().round() as i32;
            let bottom_inset = g + crate::POPOVER_BODY_BOTTOM_INSET.round() as i32;
            Some((g - ox, child.width() - g - ox, child.height() - bottom_inset - oy))
        })
        .unwrap_or((0, trigger.width(), trigger.height()));

    // A la derecha la superficie del submenú empieza en el borde derecho del anclaje y, volteado,
    // acaba en el izquierdo: se recorta el margen de sombra para que el cuerpo quede a
    // `SUBMENU_GAP` px del padre en ambos casos.
    let rect_left = body_left - SUBMENU_GAP + SUB_GUTTER;
    let rect_right = (body_right + SUBMENU_GAP - SUB_GUTTER).max(rect_left + 1);
    sub.set_pointing_to(Some(&gdk::Rectangle::new(
        rect_left,
        body_bottom,
        rect_right - rect_left,
        1,
    )));
    sub.set_position(gtk4::PositionType::Right);
    // El popover lateral se centra verticalmente en el anclaje (dentro de la superficie del padre,
    // como pide `xdg_positioner`): se sube media altura para que el borde inferior de su cuerpo
    // quede en el del padre, y luego se baja tanto como se solapa hacia dentro, para que el
    // submenú sobresalga por abajo lo mismo que se mete sobre el padre por el lado.
    sub.set_offset(0, SUB_GUTTER - sub_h / 2 + (-SUBMENU_GAP).max(0));
}

/// Añade a `menu_box` las secciones «Ordenar por», «Mostrar como» y «Ver contenido como» de una
/// carpeta del Dock (menú contextual y submenú «Opciones ›» de la vista de lista).
/// `on_chosen` cierra el menú o los menús abiertos antes de aplicar la opción.
fn append_folder_view_option_sections(
    menu_box: &GtkBox,
    folder_cfg: &DockFolderConfig,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
    on_chosen: Rc<dyn Fn()>,
) {
    let es = malus_de_common::is_spanish_locale();
    let folder_path_str = folder_cfg.path.clone();

    // 1. Ordenar por
    menu_box.append(&create_context_section_header(if es {
        "Ordenar por"
    } else {
        "Sort by"
    }));
    let sort_options = [
        (
            DockFolderSortBy::Name,
            if es { "Nombre" } else { "Name" },
        ),
        (
            DockFolderSortBy::DateAdded,
            if es {
                "Fecha en que se agregó"
            } else {
                "Date Added"
            },
        ),
        (
            DockFolderSortBy::DateModified,
            if es {
                "Fecha de modificación"
            } else {
                "Date Modified"
            },
        ),
        (
            DockFolderSortBy::DateCreated,
            if es {
                "Fecha de creación"
            } else {
                "Date Created"
            },
        ),
        (DockFolderSortBy::Kind, if es { "Clase" } else { "Kind" }),
    ];
    for (mode, label) in sort_options {
        let checked = if folder_cfg.sort_by == mode {
            Some("✓")
        } else {
            None
        };
        let btn = crate::make_dock_menu_button_with_gutter(checked, label, false, true);
        let chosen = on_chosen.clone();
        let cfg_rc = dock_config.clone();
        let path_c = folder_path_str.clone();
        let rf = on_refresh.clone();
        btn.connect_clicked(move |_| {
            chosen();
            let mut cfg = cfg_rc.borrow_mut();
            if cfg.update_folder(&path_c, |f| f.sort_by = mode) {
                let _ = cfg.save();
                drop(cfg);
                rf();
            }
        });
        menu_box.append(&btn);
    }

    crate::append_dock_menu_separator(menu_box);

    // 2. Mostrar como
    menu_box.append(&create_context_section_header(if es {
        "Mostrar como"
    } else {
        "Display as"
    }));
    for (mode, label) in [
        (
            DockFolderDisplayAs::Folder,
            if es { "Carpeta" } else { "Folder" },
        ),
        (
            DockFolderDisplayAs::Stack,
            if es { "Pila" } else { "Stack" },
        ),
    ] {
        let checked = if folder_cfg.display_as == mode {
            Some("✓")
        } else {
            None
        };
        let btn = crate::make_dock_menu_button_with_gutter(checked, label, false, true);
        let chosen = on_chosen.clone();
        let cfg_rc = dock_config.clone();
        let path_c = folder_path_str.clone();
        let rf = on_refresh.clone();
        btn.connect_clicked(move |_| {
            chosen();
            let mut cfg = cfg_rc.borrow_mut();
            if cfg.update_folder(&path_c, |f| f.display_as = mode) {
                let _ = cfg.save();
                drop(cfg);
                rf();
            }
        });
        menu_box.append(&btn);
    }

    crate::append_dock_menu_separator(menu_box);

    // 3. Ver contenido como
    menu_box.append(&create_context_section_header(if es {
        "Ver contenido como"
    } else {
        "View content as"
    }));
    let mut view_buttons: Vec<(DockFolderViewAs, Button)> = Vec::new();
    for (mode, label) in [
        (DockFolderViewAs::Fan, if es { "Abanico" } else { "Fan" }),
        (
            DockFolderViewAs::Grid,
            if es { "Cuadrícula" } else { "Grid" },
        ),
        (DockFolderViewAs::List, if es { "Lista" } else { "List" }),
        (
            DockFolderViewAs::Automatic,
            if es { "Automático" } else { "Automatic" },
        ),
    ] {
        let btn = crate::make_dock_menu_button_with_gutter(None, label, false, true);
        let chosen = on_chosen.clone();
        let cfg_rc = dock_config.clone();
        let path_c = folder_path_str.clone();
        let rf = on_refresh.clone();
        btn.connect_clicked(move |_| {
            chosen();
            let mut cfg = cfg_rc.borrow_mut();
            if cfg.update_folder(&path_c, |f| f.view_as = mode) {
                let _ = cfg.save();
                drop(cfg);
                rf();
            }
        });
        menu_box.append(&btn);
        view_buttons.push((mode, btn));
    }
    // El menú se construye una vez y el Dock puede cambiar de lado después: al mostrarlo, ocultar
    // «Abanico» si el Dock no está abajo y marcar la vista que se usará de verdad (un «Abanico»
    // guardado se ve como cuadrícula en un Dock lateral).
    let saved_view = folder_cfg.view_as;
    let sync_view_buttons = move || {
        let at_bottom = crate::DOCK_CURRENT_POSITION.get() == DockPosition::Bottom;
        let marked = if !at_bottom && saved_view == DockFolderViewAs::Fan {
            DockFolderViewAs::Grid
        } else {
            saved_view
        };
        for (mode, btn) in &view_buttons {
            if *mode == DockFolderViewAs::Fan {
                btn.set_visible(at_bottom);
            }
            let glyph = btn
                .child()
                .and_then(|row| row.first_child())
                .and_then(|w| w.downcast::<Label>().ok());
            if let Some(glyph) = glyph {
                glyph.set_label(if *mode == marked { "✓" } else { "" });
            }
        }
    };
    sync_view_buttons();
    menu_box.connect_map(move |_| sync_view_buttons());

}

fn build_folder_context_menu(
    anchor_btn: &Button,
    folder_cfg: &DockFolderConfig,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
) -> (Popover, Rc<Cell<crate::DockPopoverTailAnchor>>) {
    let es = malus_de_common::is_spanish_locale();
    let popover = Popover::builder()
        .css_classes(["malus-popover-menu", "malus-dock-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Top)
        .build();
    crate::apply_popover_dock_placement(&popover, crate::DOCK_CURRENT_POSITION.get());

    let menu_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .build();
    menu_box.set_size_request(214, -1);

    let folder_path_str = folder_cfg.path.clone();
    let display_name = folder_cfg.display_name();

    {
        let p = popover.clone();
        append_folder_view_option_sections(
            &menu_box,
            folder_cfg,
            dock_config,
            on_refresh,
            Rc::new(move || p.popdown()),
        );
    }

    crate::append_dock_menu_separator(&menu_box);

    // 4. Submenú «Opciones ›» con burbuja lateral Liquid Glass
    let options_btn = Button::builder()
        .has_frame(false)
        .css_classes(["popover-menu-item", "malus-squircle-menu-item"])
        .build();
    let opt_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(5)
        .margin_top(3)
        .margin_bottom(3)
        .margin_start(6)
        .margin_end(10)
        .build();
    let opt_gutter = Label::builder().label("").width_request(14).build();
    let opt_lbl = Label::builder()
        .label(if es { "Opciones" } else { "Options" })
        .xalign(0.0)
        .hexpand(true)
        .build();
    let opt_chev = Image::builder()
        .icon_name("go-next-symbolic")
        .pixel_size(12)
        .valign(Align::Center)
        .build();
    opt_row.append(&opt_gutter);
    opt_row.append(&opt_lbl);
    opt_row.append(&opt_chev);
    options_btn.set_child(Some(&opt_row));
    crate::attach_squircle_menu_hover_for_folder(&options_btn);

    let sub_popover = Popover::builder()
        .css_classes(["malus-popover-menu", "malus-dock-popover"])
        .has_arrow(false)
        .autohide(false)
        .position(gtk4::PositionType::Right)
        .build();
    let sub_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .build();
    sub_box.set_size_request(178, -1);

    let btn_remove = crate::make_dock_menu_button(
        if es {
            "Eliminar del Dock"
        } else {
            "Remove from Dock"
        },
        false,
    );
    {
        let sub_p = sub_popover.clone();
        let main_p = popover.clone();
        let cfg_rc = dock_config.clone();
        let path_c = folder_path_str.clone();
        let rf = on_refresh.clone();
        btn_remove.connect_clicked(move |_| {
            sub_p.popdown();
            main_p.popdown();
            let mut cfg = cfg_rc.borrow_mut();
            if cfg.unpin_folder(&path_c) {
                let _ = cfg.save();
                drop(cfg);
                play_effect(Effect::RemoveFromDock);
                rf();
            }
        });
    }
    sub_box.append(&btn_remove);

    let btn_show_branches = crate::make_dock_menu_button(
        if es {
            "Mostrar en Branches"
        } else {
            "Show in Branches"
        },
        false,
    );
    {
        let sub_p = sub_popover.clone();
        let main_p = popover.clone();
        let parent_dir = Path::new(&folder_path_str)
            .parent()
            .unwrap_or_else(|| Path::new("/"))
            .to_path_buf();
        btn_show_branches.connect_clicked(move |_| {
            sub_p.popdown();
            main_p.popdown();
            open_path_with_default_app(&parent_dir);
        });
    }
    sub_box.append(&btn_show_branches);

    let sub_surface = create_submenu_surface(&sub_box);
    sub_popover.set_child(Some(&sub_surface));
    crate::attach_popover_to_anchor(&options_btn, &sub_popover);
    crate::apply_dock_popover_input_region(&sub_popover, 18, 0);
    crate::register_dock_submenu_for_trigger(&options_btn, &sub_popover, &sub_box);

    let open_sub = {
        let sp = sub_popover.clone();
        let surf = sub_surface.clone();
        let trig = options_btn.clone();
        let parent_weak = popover.downgrade();
        Rc::new(move || {
            let Some(parent) = parent_weak.upgrade() else {
                return;
            };
            place_side_submenu(&sp, trig.upcast_ref(), &surf, &parent);
            if !sp.is_visible() {
                sp.popup();
                surf.queue_draw();
            }
        })
    };
    {
        let open_c = open_sub.clone();
        options_btn.connect_clicked(move |_| open_c());
        let motion = EventControllerMotion::new();
        let open_h = open_sub;
        motion.connect_enter(move |_, _, _| open_h());
        options_btn.add_controller(motion);
    }
    {
        let sp_close = sub_popover.clone();
        popover.connect_closed(move |_| {
            if sp_close.is_visible() {
                sp_close.popdown();
            }
        });
    }

    menu_box.append(&options_btn);
    crate::append_dock_menu_separator(&menu_box);

    // 5. Abrir «Nombre»
    let open_label = if es {
        format!("Abrir “{display_name}”")
    } else {
        format!("Open “{display_name}”")
    };
    let btn_open = crate::make_dock_menu_button_with_gutter(None, &open_label, false, true);
    {
        let sub_p = sub_popover.clone();
        let main_p = popover.clone();
        let target = PathBuf::from(&folder_path_str);
        btn_open.connect_clicked(move |_| {
            sub_p.popdown();
            main_p.popdown();
            open_path_with_default_app(&target);
        });
    }
    menu_box.append(&btn_open);

    // Cerrar submenú si el puntero entra a cualquier otra fila del menú
    let mut row_child = menu_box.first_child();
    while let Some(c) = row_child {
        if c != *options_btn.upcast_ref::<gtk4::Widget>() {
            let sp_c = sub_popover.clone();
            let motion = EventControllerMotion::new();
            motion.connect_enter(move |_, _, _| {
                if sp_c.is_visible() {
                    sp_c.popdown();
                }
            });
            c.add_controller(motion);
        }
        row_child = c.next_sibling();
    }

    // Rabillo estrictamente centrado en el menú contextual (DockPopoverTailAnchor::ExactCenter)
    let tail_anchor_cell = Rc::new(Cell::new(crate::DockPopoverTailAnchor::ExactCenter));
    let popover_surface = crate::create_popover_surface(
        &menu_box,
        Some(anchor_btn.upcast_ref()),
        Some(tail_anchor_cell.clone()),
    );
    popover.set_child(Some(&popover_surface));
    crate::attach_popover_to_anchor(anchor_btn, &popover);
    crate::apply_dock_popover_body_input_region(&popover);
    crate::attach_dock_menu_keyboard_nav(&popover, &menu_box);

    let btn_show = anchor_btn.clone();
    let surf_show = popover_surface.clone();
    let menu_box_show = menu_box.clone();
    popover.connect_show(move |_| {
        crate::DOCK_CONTEXT_MENU_OPEN.set(true);
        crate::hide_active_hover_tooltip();
        btn_show.add_css_class("dock-menu-open");
        if crate::is_dock_keyboard_nav_active() {
            crate::focus_first_item_in_menu_box(&menu_box_show);
        }
        let surf_idle = surf_show.clone();
        glib::idle_add_local_once(move || {
            crate::queue_dock_icon_backgrounds(surf_idle.upcast_ref());
            surf_idle.queue_draw();
        });
    });
    let btn_closed = anchor_btn.clone();
    popover.connect_closed(move |_| {
        crate::DOCK_CONTEXT_MENU_OPEN.set(false);
        btn_closed.remove_css_class("dock-menu-open");
        crate::notify_dock_context_menu_closed();
    });

    (popover, tail_anchor_cell)
}

/// Superficie Liquid Glass sin cola para el submenú lateral «Opciones ›».
fn create_submenu_surface(menu_box: &GtkBox) -> Overlay {
    let overlay = Overlay::new();
    overlay.add_css_class("popover-surface");
    overlay.set_vexpand(false);
    overlay.set_valign(Align::Start);
    menu_box.add_css_class("popover-menu-content");
    menu_box.set_vexpand(false);

    let bg = DrawingArea::new();
    bg.add_css_class("popover-surface");
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(false);
    let glass = crate::delegate_bubble_glass(&bg, crate::SUBMENU_RADIUS, None);
    bg.set_draw_func(move |_area, cr, width, height| {
        if width <= 4 || height <= 4 || glass.get() {
            return;
        }
        let g = 18.0_f64;
        let bw = (f64::from(width) - g * 2.0).max(24.0);
        let bh = (f64::from(height) - g * 2.0).max(24.0);
        let radius = crate::SUBMENU_RADIUS.min(bw * 0.5).min(bh * 0.5);
        let is_dark = libadwaita::StyleManager::default().is_dark();
        let glass_scale = malus_de_common::config::current_liquid_glass_scale();

        let _ = cr.save();
        for (dy, alpha_mul, expand) in [(4.0, 0.08, 2.0), (1.8, 0.13, 0.8)] {
            let _ = cr.save();
            cr.translate(0.0, dy);
            crate::build_tahoe_bubble_path(
                cr,
                g - expand * 0.5,
                g - expand * 0.5,
                bw + expand,
                bh + expand,
                radius + expand * 0.3,
                None,
            );
            cr.set_source_rgba(0.0, 0.0, 0.0, if is_dark { alpha_mul * 1.4 } else { alpha_mul });
            let _ = cr.fill();
            let _ = cr.restore();
        }
        crate::build_tahoe_bubble_path(cr, g, g, bw, bh, radius, None);
        let fill_grad = gtk4::cairo::LinearGradient::new(0.0, g, 0.0, g + bh);
        if is_dark {
            let top_a =
                malus_de_common::config::scaled_liquid_glass_alpha(0.76, glass_scale, 0.28, 0.94);
            let bot_a =
                malus_de_common::config::scaled_liquid_glass_alpha(0.82, glass_scale, 0.34, 0.96);
            fill_grad.add_color_stop_rgba(0.0, 0.19, 0.20, 0.24, top_a);
            fill_grad.add_color_stop_rgba(1.0, 0.13, 0.14, 0.17, bot_a);
        } else {
            let top_a =
                malus_de_common::config::scaled_liquid_glass_alpha(0.80, glass_scale, 0.30, 0.95);
            let bot_a =
                malus_de_common::config::scaled_liquid_glass_alpha(0.74, glass_scale, 0.26, 0.93);
            fill_grad.add_color_stop_rgba(0.0, 0.97, 0.96, 0.98, top_a);
            fill_grad.add_color_stop_rgba(1.0, 0.92, 0.91, 0.94, bot_a);
        }
        let _ = cr.set_source(&fill_grad);
        let _ = cr.fill();

        crate::build_tahoe_bubble_path(
            cr,
            g + 0.5,
            g + 0.5,
            bw - 1.0,
            bh - 1.0,
            (radius - 0.5).max(1.0),
            None,
        );
        cr.set_line_width(1.0);
        if is_dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.18);
        } else {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.65);
        }
        let _ = cr.stroke();
        let _ = cr.restore();
    });

    overlay.set_child(Some(&bg));
    overlay.add_overlay(menu_box);
    overlay.set_measure_overlay(menu_box, true);
    overlay.set_clip_overlay(menu_box, false);

    menu_box.set_halign(Align::Fill);
    menu_box.set_valign(Align::Start);
    menu_box.set_margin_start(22);
    menu_box.set_margin_end(22);
    menu_box.set_margin_top(22);
    menu_box.set_margin_bottom(22);

    overlay
}

/// Crea un icono de carpeta/pila anclada en el Dock con burbuja navegable y menú contextual centrado.
pub(crate) fn create_folder_dock_item(
    folder_cfg: &DockFolderConfig,
    icon_size: i32,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
) -> GtkBox {
    let item_container = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["dock-item-box", "dock-folder-item-box"])
        .spacing(0)
        .valign(Align::End)
        .build();
    item_container.set_overflow(gtk4::Overflow::Visible);
    item_container.set_widget_name(&format!("dock-folder:{}", folder_cfg.path));

    let btn = Button::builder()
        .css_classes(["dock-item-btn", "dock-folder-btn"])
        .focusable(false)
        .valign(Align::End)
        .build();
    btn.set_overflow(gtk4::Overflow::Visible);

    let my_folder_id = STACK_ANIM_ID.fetch_add(1, AtomicOrdering::Relaxed);
    let (icon_overlay, closed_widgets_initial, open_chevron) =
        create_folder_icon_overlay(folder_cfg, icon_size);
    btn.set_child(Some(&icon_overlay));

    let closed_widgets = Rc::new(RefCell::new(closed_widgets_initial));
    let is_icon_open = Rc::new(Cell::new(false));
    let set_icon_open: Rc<dyn Fn(bool)> = {
        let closed_c = closed_widgets.clone();
        let open_c = open_chevron;
        let open_flag = is_icon_open.clone();
        Rc::new(move |is_open: bool| {
            open_flag.set(is_open);
            for w in closed_c.borrow().iter() {
                w.set_visible(!is_open);
                w.set_opacity(if is_open { 0.0 } else { 1.0 });
            }
            open_c.set_visible(is_open);
            open_c.set_opacity(if is_open { 1.0 } else { 0.0 });
        })
    };

    let refresh_folder_visual: Rc<dyn Fn()> = {
        let overlay_c = icon_overlay.clone();
        let closed_c = closed_widgets.clone();
        let open_flag = is_icon_open.clone();
        let cfg_vis = folder_cfg.clone();
        Rc::new(move || {
            for old in closed_c.borrow().iter() {
                overlay_c.remove_overlay(old);
            }
            let new_widgets = build_folder_closed_visual_widgets(&overlay_c, &cfg_vis, icon_size);
            let currently_open = open_flag.get();
            for w in &new_widgets {
                w.set_visible(!currently_open);
                w.set_opacity(if currently_open { 0.0 } else { 1.0 });
            }
            *closed_c.borrow_mut() = new_widgets;
            overlay_c.queue_draw();
            prewarm_pinned_folders_async(vec![cfg_vis.clone()]);
        })
    };

    let display_name = folder_cfg.display_name();
    let tooltip = crate::attach_dock_hover_tooltip(&btn, &display_name);

    // 1. Burbuja interactiva de contenido de carpeta (clic izquierdo) con árbol de directorios arriba
    // `autohide(false)` evita que GTK4 cierre de golpe antes de la animación inversa; el cierre al
    // hacer clic fuera lo coordina el compositor vía `DismissDockFolderPopup`.
    let stack_popover = Popover::builder()
        .css_classes(["malus-popover-menu", "malus-dock-popover", "dock-folder-stack-popover"])
        .has_arrow(false)
        .autohide(false)
        .position(gtk4::PositionType::Top)
        .build();
    crate::apply_popover_dock_placement(&stack_popover, crate::DOCK_CURRENT_POSITION.get());

    let bubble_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .build();
    let stack_tail_cell = Rc::new(Cell::new(crate::DockPopoverTailAnchor::ExactCenter));
    let stack_surface = crate::create_folder_stack_surface(
        &bubble_box,
        Some(btn.upcast_ref()),
        Some(stack_tail_cell.clone()),
    );
    stack_popover.set_child(Some(&stack_surface));
    crate::attach_popover_to_anchor(&btn, &stack_popover);
    crate::apply_dock_popover_body_input_region(&stack_popover);

    // La animación de escala/traslación de apertura y cierre la ejecuta en un solo pase GPU el
    // compositor (`drm.rs`) sobre el popup Wayland + blur + sombra simultáneamente, garantizando
    // sincronización exacta sin desfase entre el cristal y el fondo difuminado.
    let close_gen = Rc::new(Cell::new(0u64));
    let is_closing = Rc::new(Cell::new(false));
    let press_started_while_open = Rc::new(Cell::new(false));
    let closed_by_dismiss_at: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));

    let close_stack_animated: Rc<dyn Fn()> = {
        let pop_c = stack_popover.clone();
        let set_open_c = set_icon_open.clone();
        let gen_c = close_gen.clone();
        let closing_c = is_closing.clone();
        let dismissed_at_c = closed_by_dismiss_at.clone();
        Rc::new(move || {
            // info!(
                // "🫧 [dock-stack] cierre animado pedido: visible={} cerrando={}",
                // pop_c.is_visible(),
                // closing_c.get()
            // );
            if !pop_c.is_visible() || closing_c.get() {
                return;
            }
            dismissed_at_c.set(Some(Instant::now()));
            closing_c.set(true);
            crate::set_active_stack_key_handler(None);
            let my_gen = gen_c.get().wrapping_add(1);
            gen_c.set(my_gen);
            set_open_c(false);
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::DockFolderPopupClosing {
                    duration_ms: STACK_ANIM_MS as u32,
                },
            );

            let gen_done = gen_c.clone();
            let closing_done = closing_c.clone();
            let pop_done = pop_c.clone();
            glib::timeout_add_local_once(Duration::from_millis(STACK_ANIM_MS), move || {
                if gen_done.get() != my_gen {
                    return;
                }
                closing_done.set(false);
                if pop_done.is_visible() {
                    pop_done.popdown();
                }
            });
        })
    };

    let current_dir = Rc::new(RefCell::new(PathBuf::from(&folder_cfg.path)));
    let root_dir = PathBuf::from(&folder_cfg.path);
    let cfg_for_nav = folder_cfg.clone();
    let is_frameless_fan = Rc::new(Cell::new(false));
    let attach_options_submenu: StackOptionsSubmenuFn = {
        let cfg = folder_cfg.clone();
        let dock_cfg = dock_config.clone();
        let rf = on_refresh.clone();
        let stack_p = stack_popover.clone();
        let close = close_stack_animated.clone();
        Rc::new(move |trigger: &Button| {
            attach_stack_options_submenu(trigger, &cfg, &dock_cfg, &rf, &stack_p, close.clone())
        })
    };
    let active_stack_key_slot: Rc<RefCell<Option<crate::StackKeyHandler>>> =
        Rc::new(RefCell::new(None));

    // También capturar teclas si el popover de pila recibe foco GTK directo
    {
        let key_ctrl = EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let handler_slot = active_stack_key_slot.clone();
        let close_esc = close_stack_animated.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            let handler = handler_slot.borrow().clone();
            if let Some(h) = handler {
                if h(key, mods) {
                    return glib::Propagation::Stop;
                }
            }
            if key == gdk::Key::Escape {
                close_esc();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        stack_popover.add_controller(key_ctrl);
    }

    let render_dir_slot: Rc<RefCell<Option<Rc<dyn Fn(PathBuf)>>>> = Rc::new(RefCell::new(None));
    {
        let slot_c = render_dir_slot.clone();
        let attach_opts_c = attach_options_submenu.clone();
        let key_slot_c = active_stack_key_slot.clone();
        let bubble_c = bubble_box.clone();
        let close_c = close_stack_animated.clone();
        let surf_c = stack_surface.clone();
        let pop_nav = stack_popover.clone();
        let root_c = root_dir.clone();
        let curr_c = current_dir.clone();
        let cfg_c = cfg_for_nav.clone();
        let frameless_c = is_frameless_fan.clone();
        let render_fn: Rc<dyn Fn(PathBuf)> = Rc::new(move |next_dir: PathBuf| {
            *curr_c.borrow_mut() = next_dir.clone();
            let nav_cb = slot_c
                .borrow()
                .as_ref()
                .cloned()
                .unwrap_or_else(|| Rc::new(|_| {}));
            let (effective, key_handler) = populate_stack_bubble_content(
                &bubble_c,
                close_c.clone(),
                attach_opts_c.clone(),
                &root_c,
                &next_dir,
                &cfg_c,
                nav_cb,
            );
            *key_slot_c.borrow_mut() = Some(key_handler.clone());
            let fan_mode = effective == DockFolderViewAs::Fan;
            let was_fan = frameless_c.replace(fan_mode);
            if let Some(bg_widget) = surf_c.child() {
                if fan_mode {
                    bg_widget.add_css_class("dock-stack-frameless");
                } else {
                    bg_widget.remove_css_class("dock-stack-frameless");
                }
            }
            if pop_nav.is_visible() {
                crate::set_active_stack_key_handler(Some(key_handler));
                if was_fan != fan_mode && crate::DOCK_CURRENT_POSITION.get() == DockPosition::Bottom
                {
                    let (ox, oy) = pop_nav.offset();
                    let fan_shift =
                        (FAN_BASE_ICON_X - f64::from(FAN_CANVAS_W) * 0.5).round() as i32;
                    let next_ox = if fan_mode {
                        ox - fan_shift
                    } else {
                        ox + fan_shift
                    };
                    pop_nav.set_offset(next_ox, oy);
                }
                let _ = malus_de_common::ipc::send_ipc_message(
                    &malus_de_common::ipc::IpcMessage::DockFolderPopupState {
                        open: true,
                        frameless: fan_mode,
                    },
                );
            }
            surf_c.queue_draw();
        });
        *render_dir_slot.borrow_mut() = Some(render_fn);
    }

    {
        let set_open_show = set_icon_open.clone();
        let surf_show = stack_surface.clone();
        let btn_show = btn.clone();
        let gen_show = close_gen.clone();
        let closing_show = is_closing.clone();
        let close_reg = close_stack_animated.clone();
        let frameless_show = is_frameless_fan.clone();
        let key_slot_show = active_stack_key_slot.clone();
        stack_popover.connect_show(move |_| {
            gen_show.set(gen_show.get().wrapping_add(1));
            closing_show.set(false);
            crate::DOCK_CONTEXT_MENU_OPEN.set(true);
            crate::hide_active_hover_tooltip();
            btn_show.add_css_class("dock-menu-open");
            set_open_show(true);
            crate::set_active_stack_key_handler(key_slot_show.borrow().clone());
            ACTIVE_OPEN_FOLDER.with(|cell| {
                *cell.borrow_mut() = Some((my_folder_id, close_reg.clone()));
            });
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::DockFolderPopupState {
                    open: true,
                    frameless: frameless_show.get(),
                },
            );
            let surf_idle = surf_show.clone();
            glib::idle_add_local_once(move || {
                crate::queue_dock_icon_backgrounds(surf_idle.upcast_ref());
                surf_idle.queue_draw();
            });
        });
    }
    {
        let set_open_close = set_icon_open.clone();
        let btn_close = btn.clone();
        let gen_close = close_gen.clone();
        let closing_reset = is_closing.clone();
        let bubble_close = bubble_box.clone();
        let key_slot_close = active_stack_key_slot.clone();
        stack_popover.connect_closed(move |pop| {
            // info!("🫧 [dock-stack] burbuja cerrada (closed)");
            gen_close.set(gen_close.get().wrapping_add(1));
            closing_reset.set(false);
            btn_close.remove_css_class("dock-menu-open");
            set_open_close(false);
            release_stack_content_later(pop, &bubble_close, &key_slot_close, &gen_close);
            let was_active = ACTIVE_OPEN_FOLDER.with(|cell| {
                let is_mine = cell
                    .borrow()
                    .as_ref()
                    .is_some_and(|(id, _)| *id == my_folder_id);
                if is_mine {
                    *cell.borrow_mut() = None;
                }
                is_mine
            });
            if was_active {
                crate::set_active_stack_key_handler(None);
                let _ = malus_de_common::ipc::send_ipc_message(
                    &malus_de_common::ipc::IpcMessage::DockFolderPopupState {
                        open: false,
                        frameless: false,
                    },
                );
                crate::DOCK_CONTEXT_MENU_OPEN.set(false);
                crate::notify_dock_context_menu_closed();
            }
        });
    }
    let folder_monitor_slot: Rc<RefCell<Option<gio::FileMonitor>>> = Rc::new(RefCell::new(None));
    // Se detiene al salir el botón de la ventana y se reanuda si esta se recrea (cambio de pantalla).
    let start_folder_monitor: Rc<dyn Fn()> = {
        let slot = folder_monitor_slot.clone();
        let folder = gio::File::for_path(&folder_cfg.path);
        let debounce_gen = Rc::new(Cell::new(0u64));
        let refresh_vis = refresh_folder_visual.clone();
        let pop_mon = stack_popover.clone();
        let render_mon = render_dir_slot.clone();
        let curr_mon = current_dir.clone();
        let root_mon = root_dir.clone();
        Rc::new(move || {
            if slot.borrow().is_some() {
                return;
            }
            let Ok(monitor) =
                folder.monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            else {
                return;
            };
            let debounce_gen = debounce_gen.clone();
            let refresh_vis = refresh_vis.clone();
            let pop_mon = pop_mon.clone();
            let render_mon = render_mon.clone();
            let curr_mon = curr_mon.clone();
            let root_mon = root_mon.clone();
            monitor.connect_changed(move |_, _, _, event| {
                let relevant = matches!(
                    event,
                    gio::FileMonitorEvent::Changed
                        | gio::FileMonitorEvent::ChangesDoneHint
                        | gio::FileMonitorEvent::Deleted
                        | gio::FileMonitorEvent::Created
                        | gio::FileMonitorEvent::MovedIn
                        | gio::FileMonitorEvent::MovedOut
                        | gio::FileMonitorEvent::Renamed
                );
                if !relevant {
                    return;
                }
                let my_gen = debounce_gen.get().wrapping_add(1);
                debounce_gen.set(my_gen);
                let gen_check = debounce_gen.clone();
                let refresh_cb = refresh_vis.clone();
                let pop_cb = pop_mon.clone();
                let render_cb = render_mon.clone();
                let curr_cb = curr_mon.clone();
                let root_cb = root_mon.clone();
                glib::timeout_add_local_once(Duration::from_millis(220), move || {
                    if gen_check.get() != my_gen {
                        return;
                    }
                    refresh_cb();
                    if pop_cb.is_visible() {
                        let target_dir = {
                            let cur = curr_cb.borrow().clone();
                            if cur.is_dir() { cur } else { root_cb.clone() }
                        };
                        if let Some(render) = render_cb.borrow().as_ref() {
                            render(target_dir);
                        }
                    }
                });
            });
            *slot.borrow_mut() = Some(monitor);
        })
    };
    start_folder_monitor();

    // Registrar la carpeta fijada como destino de drop centralizado en dock_root:
    // soltar archivos o subcarpetas los mueve/copia dentro.
    {
        let refresh_drop = refresh_folder_visual.clone();
        let pop_drop = stack_popover.clone();
        let render_drop = render_dir_slot.clone();
        let curr_drop = current_dir.clone();
        crate::register_dock_button_drop_target(
            &btn,
            crate::DockButtonDropTarget::Folder {
                dest_dir: root_dir.clone(),
                on_transferred: Rc::new(move || {
                    refresh_drop();
                    if pop_drop.is_visible() {
                        let target_dir = curr_drop.borrow().clone();
                        if let Some(render) = render_drop.borrow().as_ref() {
                            render(target_dir);
                        }
                    }
                }),
            },
        );
    }

    {
        let mon_unroot = folder_monitor_slot.clone();
        btn.connect_unrealize(move |_| {
            if let Some(mon) = mon_unroot.borrow_mut().take() {
                mon.cancel();
            }
            ACTIVE_OPEN_FOLDER.with(|cell| {
                if cell
                    .borrow()
                    .as_ref()
                    .is_some_and(|(id, _)| *id == my_folder_id)
                {
                    *cell.borrow_mut() = None;
                }
            });
        });
        btn.connect_realize(move |_| start_folder_monitor());
    }

    // 2. Menú contextual (clic derecho) con el rabillo centrado
    let (ctx_popover, ctx_tail_cell) =
        build_folder_context_menu(&btn, folder_cfg, dock_config, on_refresh);

    // Clic izquierdo: registrar en press si ya estaba abierta para cerrar de inmediato y jamás
    // reabrir al soltar un clic largo sobre el botón ⌄.
    {
        let press_guard = GestureClick::new();
        press_guard.set_button(1);
        press_guard.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let stack_p = stack_popover.clone();
        let closing_p = is_closing.clone();
        let press_open_flag = press_started_while_open.clone();
        let close_now = close_stack_animated.clone();
        press_guard.connect_pressed(move |_, _, _, _| {
            let was_open = stack_p.is_visible() || closing_p.get();
            press_open_flag.set(was_open);
            if stack_p.is_visible() {
                close_now();
            }
        });
        btn.add_controller(press_guard);
    }

    // Clic izquierdo: alternar apertura y cierre animado de la burbuja de carpeta
    {
        let stack_p = stack_popover.clone();
        let ctx_p = ctx_popover.clone();
        let tip_c = tooltip.clone();
        let btn_c = btn.clone();
        let tail_c = stack_tail_cell.clone();
        let root_open = root_dir.clone();
        let slot_open = render_dir_slot.clone();
        let close_toggle = close_stack_animated.clone();
        let press_open_flag = press_started_while_open.clone();
        let dismissed_at_chk = closed_by_dismiss_at.clone();
        let frameless_open = is_frameless_fan.clone();
        btn.connect_clicked(move |_| {
            tip_c.popdown();
            if ctx_p.is_visible() {
                ctx_p.popdown();
            }
            if stack_p.is_visible() {
                press_open_flag.set(false);
                close_toggle();
                return;
            }
            if press_open_flag.replace(false) {
                return;
            }
            if dismissed_at_chk
                .get()
                .is_some_and(|t| t.elapsed() < Duration::from_millis(350))
            {
                dismissed_at_chk.set(None);
                return;
            }
            dismissed_at_chk.set(None);
            // Cerrar cualquier otra carpeta abierta antes de abrir esta
            close_open_folder_stack_animated();
            if let Some(render) = slot_open.borrow().as_ref() {
                render(root_open.clone());
            }
            crate::hide_active_hover_tooltip();
            crate::DOCK_CONTEXT_MENU_OPEN.set(true);
            let pos = crate::DOCK_CURRENT_POSITION.get();
            let extra_px = crate::dock_button_zoom_extra_px(&btn_c, pos);
            crate::apply_dock_popover_placement(
                &stack_p,
                &tail_c,
                pos,
                crate::DockPopoverEdgeAlign::Center,
                extra_px,
                &btn_c,
            );
            if frameless_open.get() && pos == DockPosition::Bottom {
                let (ox, oy) = stack_p.offset();
                let fan_shift = (FAN_BASE_ICON_X - f64::from(FAN_CANVAS_W) * 0.5).round() as i32;
                stack_p.set_offset(ox - fan_shift, oy);
            }
            tail_c.set(crate::DockPopoverTailAnchor::ExactCenter);
            stack_p.popup();
        });
    }

    // Clic derecho: abrir menú contextual con rabillo al centro
    let open_ctx_menu: Rc<dyn Fn()> = {
        let ctx_p = ctx_popover.clone();
        let stack_p = stack_popover.clone();
        let tip_c = tooltip.clone();
        let btn_c = btn.clone();
        let tail_c = ctx_tail_cell.clone();
        Rc::new(move || {
            tip_c.popdown();
            if stack_p.is_visible() {
                stack_p.popdown();
            } else {
                close_open_folder_stack_animated();
            }
            crate::hide_active_hover_tooltip();
            crate::DOCK_CONTEXT_MENU_OPEN.set(true);
            let pos = crate::DOCK_CURRENT_POSITION.get();
            let extra_px = crate::dock_button_zoom_extra_px(&btn_c, pos);
            crate::apply_dock_popover_placement(
                &ctx_p,
                &tail_c,
                pos,
                crate::DockPopoverEdgeAlign::Center,
                extra_px,
                &btn_c,
            );
            tail_c.set(crate::DockPopoverTailAnchor::ExactCenter);
            ctx_p.popup();
        })
    };
    crate::register_dock_context_menu_opener(&btn, open_ctx_menu.clone());

    let right_click = GestureClick::new();
    right_click.set_button(3);
    let open_ctx_rc = open_ctx_menu;
    right_click.connect_pressed(move |_, _, _, _| {
        open_ctx_rc();
    });
    btn.add_controller(right_click);

    item_container.append(&btn);

    let spacer = Label::builder()
        .label("●")
        .css_classes(["dock-indicator"])
        .opacity(0.0)
        .valign(Align::End)
        .build();
    item_container.append(&spacer);

    crate::apply_dock_item_geometry(&item_container, crate::DOCK_CURRENT_POSITION.get());
    item_container
}

pub(crate) fn render_dock_folders(
    folders_box: &GtkBox,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
) {
    while let Some(child) = folders_box.first_child() {
        folders_box.remove(&child);
    }
    let (folders, icon_size) = {
        let cfg = dock_config.borrow();
        (cfg.folders.clone(), cfg.icon_size as i32)
    };
    for folder_cfg in &folders {
        let item = create_folder_dock_item(folder_cfg, icon_size, dock_config, on_refresh);
        folders_box.append(&item);
    }
    folders_box.set_visible(!folders.is_empty());

    // Precalentar en segundo plano las primeras miniaturas y dentries de cada carpeta anclada
    // poco después del arranque para que incluso el primer clic abra instantáneamente.
    if !folders.is_empty() {
        let folders_prewarm = folders;
        glib::timeout_add_local_once(Duration::from_millis(350), move || {
            prewarm_pinned_folders_async(folders_prewarm);
        });
    }
}

struct FolderDragState {
    widget: gtk4::Widget,
    folder_path: String,
    current_idx: usize,
    total_folders: usize,
    start_x: f64,
    start_y: f64,
    active: bool,
    will_remove: bool,
    order_changed: bool,
}

/// Permite reordenar carpetas dentro del Dock arrastrándolas, o quitarlas arrastrándolas fuera.
pub(crate) fn setup_dock_folders_drag_controller(
    folders_box: &GtkBox,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
) {
    let drag = GestureDrag::new();
    drag.set_button(1);
    let drag_state: Rc<RefCell<Option<FolderDragState>>> = Rc::new(RefCell::new(None));

    {
        let fb = folders_box.clone();
        let cfg_rc = dock_config.clone();
        let st_rc = drag_state.clone();
        drag.connect_drag_begin(move |_, start_x, start_y| {
            let mut idx = 0usize;
            let mut child = fb.first_child();
            let folders_len = cfg_rc.borrow().folders.len();
            while let Some(w) = child {
                if let Some(bounds) = w.compute_bounds(&fb) {
                    let hit = start_x >= f64::from(bounds.x())
                        && start_x <= f64::from(bounds.x() + bounds.width())
                        && start_y >= f64::from(bounds.y())
                        && start_y <= f64::from(bounds.y() + bounds.height());
                    if hit {
                        if let Some(folder_cfg) = cfg_rc.borrow().folders.get(idx) {
                            *st_rc.borrow_mut() = Some(FolderDragState {
                                widget: w,
                                folder_path: folder_cfg.path.clone(),
                                current_idx: idx,
                                total_folders: folders_len,
                                start_x,
                                start_y,
                                active: false,
                                will_remove: false,
                                order_changed: false,
                            });
                        }
                        break;
                    }
                }
                idx += 1;
                child = w.next_sibling();
            }
        });
    }

    {
        let fb = folders_box.clone();
        let cfg_rc = dock_config.clone();
        let st_rc = drag_state.clone();
        drag.connect_drag_update(move |_, offset_x, offset_y| {
            let mut guard = st_rc.borrow_mut();
            let Some(st) = guard.as_mut() else {
                return;
            };
            let is_horizontal = fb.orientation() == Orientation::Horizontal;
            let dist = (offset_x * offset_x + offset_y * offset_y).sqrt();
            if !st.active && dist < 10.0 {
                return;
            }
            if !st.active {
                st.active = true;
                crate::hide_active_hover_tooltip();
                st.widget.add_css_class("dock-item-dragging");
            }
            let cross = if is_horizontal {
                offset_y.abs()
            } else {
                offset_x.abs()
            };
            st.will_remove = cross > 88.0;
            if st.will_remove {
                st.widget.add_css_class("dock-item-removing");
                return;
            }
            st.widget.remove_css_class("dock-item-removing");
            let pointer_main = if is_horizontal {
                st.start_x + offset_x
            } else {
                st.start_y + offset_y
            };
            let target_idx = crate::compute_pinned_insert_index(
                &fb,
                Some(&st.widget),
                st.total_folders,
                pointer_main,
            )
            .min(st.total_folders.saturating_sub(1));
            if target_idx != st.current_idx {
                let mut cfg = cfg_rc.borrow_mut();
                if cfg.move_folder(st.current_idx, target_idx) {
                    crate::reorder_box_child_to_index(&fb, &st.widget, target_idx);
                    st.current_idx = target_idx;
                    st.order_changed = true;
                }
            }
        });
    }

    {
        let cfg_rc = dock_config.clone();
        let st_rc = drag_state;
        let rf = on_refresh.clone();
        drag.connect_drag_end(move |_, _, _| {
            let Some(st) = st_rc.borrow_mut().take() else {
                return;
            };
            st.widget.remove_css_class("dock-item-dragging");
            st.widget.remove_css_class("dock-item-removing");
            if !st.active {
                return;
            }
            if st.will_remove {
                let mut cfg = cfg_rc.borrow_mut();
                if cfg.unpin_folder(&st.folder_path) {
                    let _ = cfg.save();
                    info!("📁 Carpeta eliminada del Dock por arrastre: {}", st.folder_path);
                    drop(cfg);
                    play_effect(Effect::RemoveFromDock);
                    rf();
                }
            } else if st.order_changed {
                let _ = cfg_rc.borrow().save();
                rf();
            }
        });
    }

    folders_box.add_controller(drag);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_directory_tree_segments_from_root_to_nested_subfolders() {
        let root = Path::new("/home/cristian/Descargas");
        let root_segs = build_directory_tree_segments(root, root);
        assert_eq!(
            root_segs,
            vec![("Descargas".to_string(), PathBuf::from("/home/cristian/Descargas"))]
        );

        let nested = Path::new("/home/cristian/Descargas/Proyectos/malus-de");
        let nested_segs = build_directory_tree_segments(root, nested);
        assert_eq!(
            nested_segs,
            vec![
                ("Descargas".to_string(), PathBuf::from("/home/cristian/Descargas")),
                (
                    "Proyectos".to_string(),
                    PathBuf::from("/home/cristian/Descargas/Proyectos")
                ),
                (
                    "malus-de".to_string(),
                    PathBuf::from("/home/cristian/Descargas/Proyectos/malus-de")
                ),
            ]
        );
    }

    #[test]
    fn sorts_folder_entries_across_all_macos_modes() {
        let mk = |name: &str, is_dir: bool, ext: &str, added: u64, modified: u64| FolderEntry {
            name: name.to_string(),
            path: PathBuf::from(format!("/tmp/{name}")),
            is_dir,
            modified,
            created: modified,
            added,
            ext_lower: ext.to_string(),
        };
        let mut entries = vec![
            mk("zeta.png", false, "png", 10, 100),
            mk("Alfa", true, "", 50, 20),
            mk("beta.dmg", false, "dmg", 30, 200),
        ];

        sort_folder_entries(&mut entries, DockFolderSortBy::Name);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["Alfa", "beta.dmg", "zeta.png"]
        );

        sort_folder_entries(&mut entries, DockFolderSortBy::DateAdded);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["Alfa", "beta.dmg", "zeta.png"]
        );

        sort_folder_entries(&mut entries, DockFolderSortBy::DateModified);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["beta.dmg", "zeta.png", "Alfa"]
        );

        sort_folder_entries(&mut entries, DockFolderSortBy::Kind);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["Alfa", "beta.dmg", "zeta.png"]
        );
    }

    #[test]
    fn automatic_view_uses_fan_for_small_root_and_grid_otherwise() {
        assert_eq!(
            resolve_effective_view(DockFolderViewAs::Automatic, 5, true),
            DockFolderViewAs::Fan
        );
        assert_eq!(
            resolve_effective_view(DockFolderViewAs::Automatic, 11, true),
            DockFolderViewAs::Grid
        );
        assert_eq!(
            resolve_effective_view(DockFolderViewAs::Automatic, 3, false),
            DockFolderViewAs::Grid
        );
        assert_eq!(
            resolve_effective_view(DockFolderViewAs::List, 3, true),
            DockFolderViewAs::List
        );
    }

    #[test]
    fn extracts_branches_folder_path_from_uri_and_plain_path() {
        let tmp = std::env::temp_dir().join("malus_dock_folder_uri_test dir");
        let _ = fs::create_dir_all(&tmp);
        let uri = format!(
            "malus-de-branches file://{}",
            tmp.to_string_lossy().replace(' ', "%20")
        );
        assert_eq!(extract_branches_folder_path(&uri), Some(tmp.clone()));
        let plain = format!("malus-de-branches \"{}\"", tmp.to_string_lossy());
        assert_eq!(extract_branches_folder_path(&plain), Some(tmp.clone()));
        for prefix in ["/usr/local", "/usr", "/nix/store/abc-malus-de"] {
            let installed = format!("{prefix}/bin/{plain}");
            assert_eq!(extract_branches_folder_path(&installed), Some(tmp.clone()));
        }
        assert_eq!(extract_branches_folder_path(&format!("bin/{plain}")), None);
        assert_eq!(extract_branches_folder_path(&format!("/usr/bin/otro-{plain}")), None);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn grid_columns_and_fan_arc_match_tahoe_geometry() {
        assert_eq!(grid_columns_for_count(4), 4);
        assert_eq!(grid_columns_for_count(8), 5);
        assert_eq!(grid_columns_for_count(14), 6);
        assert_eq!(grid_columns_for_count(26), 7);

        let (x0, y0, a0) = fan_item_layout(0, 10, 560.0);
        let (x9, y9, a9) = fan_item_layout(9, 10, 560.0);
        assert!((x0 - FAN_BASE_ICON_X).abs() < 1e-6);
        assert!(x9 > x0 + 40.0);
        assert!(y9 < y0);
        assert!(a0.abs() < 1e-6);
        assert!(a9 > 0.20 && a9 < 0.30);
    }

    #[test]
    fn transfers_dropped_files_safely_with_collision_and_cycle_guards() {
        let base = std::env::temp_dir().join(format!(
            "malus_dock_folder_drop_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let src_dir = base.join("src");
        let dst_dir = base.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        let file_a = src_dir.join("nota.txt");
        fs::write(&file_a, "primero").unwrap();
        let existing = dst_dir.join("nota.txt");
        fs::write(&existing, "ya existe").unwrap();

        // Copiar resuelve colisión creando `nota (2).txt` y conserva origen
        let copied = transfer_dropped_paths_into_folder(&[file_a.clone()], &dst_dir, true);
        assert_eq!(copied, 1);
        assert!(file_a.exists());
        assert!(dst_dir.join("nota (2).txt").exists());

        // Mover sobre sí mismo o ancestro se ignora sin error
        assert_eq!(
            transfer_dropped_paths_into_folder(&[dst_dir.clone(), base.clone()], &dst_dir, false),
            0
        );

        // Mover un archivo desde otro directorio crea `nota (3).txt` y remueve origen
        let moved = transfer_dropped_paths_into_folder(&[file_a.clone()], &dst_dir, false);
        assert_eq!(moved, 1);
        assert!(!file_a.exists());
        assert!(dst_dir.join("nota (3).txt").exists());

        // Mover un archivo que ya vive en `dst_dir` hacia `dst_dir` es no-op
        assert_eq!(
            transfer_dropped_paths_into_folder(&[existing.clone()], &dst_dir, false),
            0
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn bounded_thumb_cache_evicts_oldest_entries_preserving_hot_keys() {
        let mut cache = BoundedThumbCache::new(4);
        let k1 = (PathBuf::from("/tmp/a.png"), 1, 82);
        let k2 = (PathBuf::from("/tmp/b.png"), 2, 82);
        let k3 = (PathBuf::from("/tmp/c.png"), 3, 82);
        let k4 = (PathBuf::from("/tmp/d.png"), 4, 82);
        let k5 = (PathBuf::from("/tmp/e.png"), 5, 82);

        cache.insert(k1.clone(), 10u32);
        cache.insert(k2.clone(), 20u32);
        cache.insert(k3.clone(), 30u32);
        cache.insert(k4.clone(), 40u32);

        // Refresca k1 para que k2 pase a ser la entrada más antigua
        assert_eq!(cache.get(&k1), Some(10u32));

        // Insertar k5 supera el máximo (4) y desaloja solo la más antigua (k2), sin vaciar todo
        cache.insert(k5.clone(), 50u32);
        assert_eq!(cache.get(&k2), None);
        assert_eq!(cache.get(&k1), Some(10u32));
        assert_eq!(cache.get(&k3), Some(30u32));
        assert_eq!(cache.get(&k4), Some(40u32));
        assert_eq!(cache.get(&k5), Some(50u32));
    }

    #[test]
    fn thumb_target_px_matches_folder_view_modes() {
        assert_eq!(thumb_target_px_for_view(DockFolderViewAs::Grid), GRID_THUMB_W);
        assert_eq!(thumb_target_px_for_view(DockFolderViewAs::Fan), FAN_THUMB_W);
        assert_eq!(thumb_target_px_for_view(DockFolderViewAs::List), LIST_THUMB_PX);
        assert_eq!(
            thumb_target_px_for_view(DockFolderViewAs::Automatic),
            GRID_THUMB_W
        );
    }

    #[test]
    fn decode_thumb_bytes_returns_none_for_missing_file() {
        let missing = std::env::temp_dir().join("malus_nonexistent_thumb_987654.png");
        assert!(decode_thumb_bytes(&missing, GRID_THUMB_W).is_none());
    }
}

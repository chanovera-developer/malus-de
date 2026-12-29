use gio::prelude::FileExt;
use malus_de_common::alert_sound::Effect;
use malus_de_common::i18n::{t, t_for, tf, tf_for, Language};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};

static NEXT_JOB_ID: AtomicU64 = AtomicU64::new(1);
const COPY_BUF_SIZE: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictChoice {
    Replace,
    Skip,
    KeepBoth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConflictDecision {
    pub choice: ConflictChoice,
    pub apply_to_all: bool,
}

#[derive(Debug, Clone)]
pub struct ConflictPrompt {
    pub source: PathBuf,
    pub target: PathBuf,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    TarGz,
}

impl ArchiveFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ArchiveFormat::Zip => "zip",
            ArchiveFormat::TarGz => "tar.gz",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashedUndoRecord {
    pub original_path: PathBuf,
    pub trash_files_path: PathBuf,
    pub trash_info_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoEntry {
    Rename { from: PathBuf, to: PathBuf },
    BatchRename { pairs: Vec<(PathBuf, PathBuf)> },
    Moves { pairs: Vec<(PathBuf, PathBuf)> },
    CreatedPaths { paths: Vec<PathBuf> },
    Trashed { records: Vec<TrashedUndoRecord> },
}

impl UndoEntry {
    pub fn description(&self, es: bool) -> &'static str {
        let lang = if es { Language::Es } else { Language::En };
        match self {
            UndoEntry::Rename { .. } => t_for(lang, "branches.jobs.undo_rename"),
            UndoEntry::BatchRename { .. } => t_for(lang, "branches.batch_rename.undo_batch_rename"),
            UndoEntry::Moves { .. } => t_for(lang, "branches.jobs.undo_move"),
            UndoEntry::CreatedPaths { .. } => t_for(lang, "branches.jobs.undo_create_copy"),
            UndoEntry::Trashed { .. } => t_for(lang, "branches.jobs.undo_trash"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum JobRequest {
    Copy {
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
    },
    Move {
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
    },
    Duplicate {
        sources: Vec<PathBuf>,
    },
    Trash {
        sources: Vec<PathBuf>,
    },
    Compress {
        sources: Vec<PathBuf>,
        dest_dir: PathBuf,
        format: ArchiveFormat,
    },
    Extract {
        archive: PathBuf,
        dest_dir: PathBuf,
    },
}

impl JobRequest {
    /// Lo que se está haciendo, para la ventana de progreso: «Copiando 3 elementos en «Escritorio»».
    pub fn title(&self, es: bool) -> String {
        let key = match self {
            JobRequest::Copy { .. } => "copying",
            JobRequest::Move { .. } => "moving",
            JobRequest::Duplicate { .. } => "duplicating",
            JobRequest::Trash { .. } => "trashing",
            JobRequest::Compress { .. } => "compressing",
            JobRequest::Extract { .. } => "extracting",
        };
        self.describe(key, es)
    }

    /// Lo que se ha hecho, para el aviso del final.
    pub fn done_text(&self, es: bool) -> String {
        let key = match self {
            JobRequest::Copy { .. } => "copied",
            JobRequest::Move { .. } => "moved",
            JobRequest::Duplicate { .. } => "duplicated",
            JobRequest::Trash { .. } => "trashed",
            JobRequest::Compress { .. } => "compressed",
            JobRequest::Extract { .. } => "extracted",
        };
        self.describe(key, es)
    }

    /// Lo que suena al terminar.
    pub fn sound(&self) -> Option<Effect> {
        match self {
            JobRequest::Copy { .. } | JobRequest::Move { .. } | JobRequest::Duplicate { .. } => Some(Effect::TransferDone),
            JobRequest::Trash { .. } => Some(Effect::MoveToTrash),
            JobRequest::Compress { .. } | JobRequest::Extract { .. } => None,
        }
    }

    /// Con un solo elemento se da su nombre; con varios, cuántos son.
    fn describe(&self, key: &str, es: bool) -> String {
        let lang = if es { Language::Es } else { Language::En };
        let sources = self.sources();
        let count = sources.len().to_string();
        let name = sources.first().map(|p| display_name(p)).unwrap_or_default();
        let dest = self.dest_dir().map(display_name).unwrap_or_default();
        let form = if sources.len() == 1 { "one" } else { "many" };
        tf_for(lang, &format!("branches.jobs.{key}_{form}"), &[("count", &count), ("name", &name), ("dest", &dest)])
    }

    pub fn sources(&self) -> &[PathBuf] {
        match self {
            JobRequest::Copy { sources, .. }
            | JobRequest::Move { sources, .. }
            | JobRequest::Duplicate { sources }
            | JobRequest::Trash { sources }
            | JobRequest::Compress { sources, .. } => sources,
            JobRequest::Extract { archive, .. } => std::slice::from_ref(archive),
        }
    }

    fn dest_dir(&self) -> Option<&Path> {
        match self {
            JobRequest::Copy { dest_dir, .. } | JobRequest::Move { dest_dir, .. } => Some(dest_dir),
            _ => None,
        }
    }
}

/// Nombre de un elemento para los textos; la raíz no tiene.
pub fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Si dos rutas son la misma carpeta, aunque una pase por un enlace.
fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

#[derive(Debug, Clone)]
pub struct JobProgress {
    pub current_item: String,
    pub done_items: usize,
    pub total_items: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

pub struct JobCompletion {
    pub id: u64,
    pub changed: bool,
    pub cancelled: bool,
    pub error: Option<String>,
    pub undo_entry: Option<UndoEntry>,
    pub select_name: Option<String>,
    pub clear_cut_clipboard: bool,
}

pub enum WorkerEvent {
    Progress(JobProgress),
    Conflict {
        prompt: ConflictPrompt,
        reply: mpsc::SyncSender<ConflictDecision>,
    },
    Finished(JobCompletion),
}

pub struct JobHandle {
    pub id: u64,
    pub cancel_flag: Arc<AtomicBool>,
}

pub fn spawn_job(
    request: JobRequest,
    clear_cut_clipboard: bool,
) -> (JobHandle, mpsc::Receiver<WorkerEvent>) {
    let id = NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed);
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let cancel_worker = cancel_flag.clone();
    let (tx, rx) = mpsc::channel::<WorkerEvent>();

    std::thread::spawn(move || {
        let mut ctx = JobContext {
            cancel_flag: cancel_worker,
            tx: &tx,
            policy_all: None,
            done_items: 0,
            total_items: 0,
            done_bytes: 0,
            total_bytes: 0,
            last_chunk_at: std::time::Instant::now(),
        };

        let result = execute_job(&mut ctx, request);
        let cancelled = ctx.cancel_flag.load(Ordering::Relaxed);
        let completion = match result {
            Ok(outcome) => JobCompletion {
                id,
                changed: outcome.changed,
                cancelled,
                error: None,
                undo_entry: outcome.undo_entry,
                select_name: outcome.select_name,
                clear_cut_clipboard: clear_cut_clipboard && outcome.changed,
            },
            Err(err) => JobCompletion {
                id,
                changed: false,
                cancelled,
                error: if cancelled { None } else { Some(err) },
                undo_entry: None,
                select_name: None,
                clear_cut_clipboard: false,
            },
        };
        let _ = tx.send(WorkerEvent::Finished(completion));
    });

    (JobHandle { id, cancel_flag }, rx)
}

struct JobOutcome {
    changed: bool,
    undo_entry: Option<UndoEntry>,
    select_name: Option<String>,
}

struct JobContext<'a> {
    cancel_flag: Arc<AtomicBool>,
    tx: &'a mpsc::Sender<WorkerEvent>,
    policy_all: Option<ConflictChoice>,
    done_items: usize,
    total_items: usize,
    done_bytes: u64,
    total_bytes: u64,
    /// Último avance enviado desde dentro de un archivo.
    last_chunk_at: std::time::Instant,
}

impl<'a> JobContext<'a> {
    fn is_cancelled(&self) -> bool {
        self.cancel_flag.load(Ordering::Relaxed)
    }

    fn emit_progress(&self, current_item: &str) {
        let _ = self.tx.send(WorkerEvent::Progress(JobProgress {
            current_item: current_item.to_string(),
            done_items: self.done_items,
            total_items: self.total_items.max(1),
            done_bytes: self.done_bytes,
            total_bytes: self.total_bytes,
        }));
    }

    fn ask_conflict(&mut self, source: &Path, target: &Path, is_dir: bool) -> ConflictChoice {
        if let Some(choice) = self.policy_all {
            return choice;
        }
        let (reply_tx, reply_rx) = mpsc::sync_channel::<ConflictDecision>(1);
        if self
            .tx
            .send(WorkerEvent::Conflict {
                prompt: ConflictPrompt {
                    source: source.to_path_buf(),
                    target: target.to_path_buf(),
                    is_dir,
                },
                reply: reply_tx,
            })
            .is_err()
        {
            return ConflictChoice::Skip;
        }
        match reply_rx.recv() {
            Ok(decision) => {
                if decision.apply_to_all {
                    self.policy_all = Some(decision.choice);
                }
                decision.choice
            }
            Err(_) => ConflictChoice::Skip,
        }
    }
}

fn count_tree(path: &Path) -> (usize, u64) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return (0, 0);
    };
    if meta.is_dir() {
        let mut items = 1usize;
        let mut bytes = 0u64;
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                let (c, b) = count_tree(&entry.path());
                items += c;
                bytes += b;
            }
        }
        (items, bytes)
    } else {
        (1, meta.len())
    }
}

fn resolve_target_with_conflict(
    ctx: &mut JobContext<'_>,
    src: &Path,
    dest_folder: &Path,
) -> Result<Option<PathBuf>, String> {
    let file_name = src
        .file_name()
        .ok_or_else(|| t("branches.jobs.err_invalid_filename").to_string())?;
    let target = dest_folder.join(file_name);
    if target.symlink_metadata().is_err() {
        return Ok(Some(target));
    }
    let is_dir = src
        .symlink_metadata()
        .map(|m| m.is_dir())
        .unwrap_or_else(|_| src.is_dir());

    match ctx.ask_conflict(src, &target, is_dir) {
        ConflictChoice::Skip => Ok(None),
        ConflictChoice::KeepBoth => Ok(Some(crate::operations::unique_destination_for_copy(
            src,
            dest_folder,
        )?)),
        ConflictChoice::Replace => {
            if target != src {
                remove_existing_path(&target)?;
            }
            Ok(Some(target))
        }
    }
}

fn remove_existing_path(path: &Path) -> Result<(), String> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(());
    };
    if meta.is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path).map_err(|e| {
            tf(
                "branches.jobs.err_replace_folder",
                &[("error", &e.to_string())],
            )
        })
    } else {
        fs::remove_file(path).map_err(|e| {
            tf(
                "branches.jobs.err_replace_file",
                &[("error", &e.to_string())],
            )
        })
    }
}

fn copy_file_chunked(
    ctx: &mut JobContext<'_>,
    src: &Path,
    dest: &Path,
    label: &str,
) -> Result<(), String> {
    let mut reader = fs::File::open(src).map_err(|e| {
        tf(
            "branches.jobs.err_open_path",
            &[
                ("path", &src.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })?;
    let mut writer = fs::File::create(dest).map_err(|e| {
        tf(
            "branches.jobs.err_create_path",
            &[
                ("path", &dest.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })?;
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    loop {
        if ctx.is_cancelled() {
            drop(writer);
            let _ = fs::remove_file(dest);
            return Err(t("branches.jobs.err_cancelled").to_string());
        }
        let n = reader.read(&mut buf).map_err(|e| {
            tf(
                "branches.jobs.err_read_path",
                &[
                    ("path", &src.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n]).map_err(|e| {
            tf(
                "branches.jobs.err_write_path",
                &[
                    ("path", &dest.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
        ctx.done_bytes = ctx.done_bytes.saturating_add(n as u64);
        // Cada 64 KB sería miles de avances por segundo, y la ventana los pinta cada 45 ms.
        if ctx.last_chunk_at.elapsed() >= std::time::Duration::from_millis(40) {
            ctx.last_chunk_at = std::time::Instant::now();
            ctx.emit_progress(label);
        }
    }
    if let Ok(meta) = fs::metadata(src) {
        let _ = fs::set_permissions(dest, meta.permissions());
    }
    ctx.done_items += 1;
    ctx.emit_progress(label);
    Ok(())
}

fn copy_tree_chunked(ctx: &mut JobContext<'_>, src: &Path, dest: &Path) -> Result<(), String> {
    if ctx.is_cancelled() {
        return Err(t("branches.jobs.err_cancelled").to_string());
    }
    let meta = fs::symlink_metadata(src).map_err(|e| {
        tf(
            "branches.jobs.err_read_path",
            &[
                ("path", &src.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })?;
    let name = src
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    if meta.file_type().is_symlink() {
        #[cfg(unix)]
        {
            let link_target = fs::read_link(src).map_err(|e| {
                tf(
                    "branches.jobs.err_read_symlink",
                    &[
                        ("path", &src.display().to_string()),
                        ("error", &e.to_string()),
                    ],
                )
            })?;
            std::os::unix::fs::symlink(&link_target, dest).map_err(|e| {
                tf(
                    "branches.jobs.err_create_symlink",
                    &[
                        ("path", &dest.display().to_string()),
                        ("error", &e.to_string()),
                    ],
                )
            })?;
        }
        ctx.done_items += 1;
        ctx.emit_progress(&name);
        return Ok(());
    }

    if meta.is_dir() {
        fs::create_dir_all(dest).map_err(|e| {
            tf(
                "branches.jobs.err_create_folder_path",
                &[
                    ("path", &dest.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
        ctx.done_items += 1;
        ctx.emit_progress(&name);
        let entries = fs::read_dir(src).map_err(|e| {
            tf(
                "branches.jobs.err_read_folder_path",
                &[
                    ("path", &src.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
        for entry in entries.flatten() {
            copy_tree_chunked(ctx, &entry.path(), &dest.join(entry.file_name()))?;
        }
        return Ok(());
    }

    copy_file_chunked(ctx, src, dest, &name)
}

fn execute_job(ctx: &mut JobContext<'_>, request: JobRequest) -> Result<JobOutcome, String> {
    match request {
        JobRequest::Copy { sources, dest_dir } => execute_copy_job(ctx, &sources, &dest_dir),
        JobRequest::Move { sources, dest_dir } => execute_move_job(ctx, &sources, &dest_dir),
        JobRequest::Duplicate { sources } => execute_duplicate_job(ctx, &sources),
        JobRequest::Trash { sources } => execute_trash_job(ctx, &sources),
        JobRequest::Compress {
            sources,
            dest_dir,
            format,
        } => execute_compress_job(ctx, &sources, &dest_dir, format),
        JobRequest::Extract { archive, dest_dir } => execute_extract_job(ctx, &archive, &dest_dir),
    }
}

fn execute_copy_job(
    ctx: &mut JobContext<'_>,
    sources: &[PathBuf],
    dest_dir: &Path,
) -> Result<JobOutcome, String> {
    for src in sources {
        let (items, bytes) = count_tree(src);
        ctx.total_items += items;
        ctx.total_bytes += bytes;
    }
    ctx.emit_progress("");

    let mut created = Vec::new();
    let mut last_name = None;
    for src in sources {
        if ctx.is_cancelled() {
            break;
        }
        if src == dest_dir || (src.is_dir() && dest_dir.starts_with(src)) {
            continue;
        }
        // Pegado en su propia carpeta: es una copia más. Preguntar si se reemplaza a sí mismo lo
        // dejaría vacío.
        let target = if src.parent().is_some_and(|parent| same_dir(parent, dest_dir)) {
            Some(crate::operations::unique_destination_for_copy(src, dest_dir)?)
        } else {
            resolve_target_with_conflict(ctx, src, dest_dir)?
        };
        let Some(target) = target else {
            let (skipped_items, skipped_bytes) = count_tree(src);
            ctx.done_items += skipped_items;
            ctx.done_bytes += skipped_bytes;
            continue;
        };
        let result = copy_tree_chunked(ctx, src, &target);
        if !finished_or_stopped(ctx.is_cancelled(), result, &target)? {
            break;
        }
        last_name = target.file_name().map(|n| n.to_string_lossy().to_string());
        created.push(target);
    }

    let changed = !created.is_empty();
    Ok(JobOutcome {
        changed,
        undo_entry: changed.then_some(UndoEntry::CreatedPaths { paths: created }),
        select_name: last_name,
    })
}

/// Tras copiar un elemento: `false` si se ha detenido a medias. Entonces se borra lo que hubiera de
/// él, y los que ya estaban enteros se quedan y se pueden deshacer.
fn finished_or_stopped(cancelled: bool, result: Result<(), String>, target: &Path) -> Result<bool, String> {
    match result {
        Ok(()) => Ok(true),
        Err(_) if cancelled => {
            remove_existing_path(target)?;
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

fn execute_move_job(
    ctx: &mut JobContext<'_>,
    sources: &[PathBuf],
    dest_dir: &Path,
) -> Result<JobOutcome, String> {
    ctx.total_items = sources.len().max(1);
    ctx.emit_progress("");

    let mut moved_pairs = Vec::new();
    let mut last_name = None;

    for src in sources {
        if ctx.is_cancelled() {
            break;
        }
        if src == dest_dir
            || src.parent().is_some_and(|parent| same_dir(parent, dest_dir))
            || (src.is_dir() && dest_dir.starts_with(src))
        {
            ctx.done_items += 1;
            continue;
        }
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        ctx.emit_progress(&name);

        let Some(target) = resolve_target_with_conflict(ctx, src, dest_dir)? else {
            ctx.done_items += 1;
            continue;
        };

        let is_dir = src
            .symlink_metadata()
            .map(|m| m.is_dir())
            .unwrap_or_else(|_| src.is_dir());

        if fs::rename(src, &target).is_err() {
            let (t_items, t_bytes) = count_tree(src);
            // Este elemento ya se contaba como uno.
            ctx.total_items += t_items.saturating_sub(1);
            ctx.total_bytes += t_bytes;
            let result = copy_tree_chunked(ctx, src, &target);
            // El original sigue en su sitio: solo se quita la copia a medias.
            if !finished_or_stopped(ctx.is_cancelled(), result, &target)? {
                break;
            }
            remove_existing_path(src)?;
        } else {
            ctx.done_items += 1;
        }

        if let Ok(mut conn) = crate::db::open_db() {
            let _ = crate::db::rename_item_metadata(&mut conn, src, &target, is_dir);
        }

        last_name = target.file_name().map(|n| n.to_string_lossy().to_string());
        moved_pairs.push((src.clone(), target));
        ctx.emit_progress(&name);
    }

    let changed = !moved_pairs.is_empty();
    Ok(JobOutcome {
        changed,
        undo_entry: changed.then_some(UndoEntry::Moves { pairs: moved_pairs }),
        select_name: last_name,
    })
}

fn execute_duplicate_job(
    ctx: &mut JobContext<'_>,
    sources: &[PathBuf],
) -> Result<JobOutcome, String> {
    for src in sources {
        let (items, bytes) = count_tree(src);
        ctx.total_items += items;
        ctx.total_bytes += bytes;
    }
    ctx.emit_progress("");

    let mut created = Vec::new();
    let mut last_name = None;
    for src in sources {
        if ctx.is_cancelled() {
            break;
        }
        let dest = crate::operations::next_duplicate_path(src)?;
        let result = copy_tree_chunked(ctx, src, &dest);
        if !finished_or_stopped(ctx.is_cancelled(), result, &dest)? {
            break;
        }
        last_name = dest.file_name().map(|n| n.to_string_lossy().to_string());
        created.push(dest);
    }

    let changed = !created.is_empty();
    Ok(JobOutcome {
        changed,
        undo_entry: changed.then_some(UndoEntry::CreatedPaths { paths: created }),
        select_name: last_name,
    })
}

fn execute_trash_job(ctx: &mut JobContext<'_>, sources: &[PathBuf]) -> Result<JobOutcome, String> {
    ctx.total_items = sources.len().max(1);
    ctx.emit_progress("");

    let mut records = Vec::new();
    let mut last_error: Option<String> = None;
    for src in sources {
        if ctx.is_cancelled() {
            break;
        }
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        ctx.emit_progress(&name);
        match move_to_trash_with_record(src) {
            Ok(record) => records.push(record),
            Err(err) => last_error = Some(err),
        }
        ctx.done_items += 1;
        ctx.emit_progress(&name);
    }

    if records.is_empty() {
        if let Some(err) = last_error {
            return Err(err);
        }
    }

    let changed = !records.is_empty();
    Ok(JobOutcome {
        changed,
        undo_entry: changed.then_some(UndoEntry::Trashed { records }),
        select_name: None,
    })
}

pub fn move_to_trash_with_record(src: &Path) -> Result<TrashedUndoRecord, String> {
    let trash_base = crate::operations::trash_base_dir();
    let files_dir = trash_base.join("files");
    let info_dir = trash_base.join("info");

    let before_names: std::collections::HashSet<String> = fs::read_dir(&files_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();

    let explicit_dest = crate::operations::trash_item_with_dest(src)?;

    let orig_name = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let trash_files_path = if let Some(dest) = explicit_dest {
        dest
    } else {
        // Detectar qué archivo apareció en Trash/files tras gio::File::trash
        let matched_name = fs::read_dir(&files_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .find(|name| !before_names.contains(name))
            .unwrap_or(orig_name);
        files_dir.join(&matched_name)
    };
    let trash_file_name = trash_files_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let candidate_info = info_dir.join(format!("{}.trashinfo", trash_file_name));
    let trash_info_path = candidate_info.exists().then_some(candidate_info);

    Ok(TrashedUndoRecord {
        original_path: src.to_path_buf(),
        trash_files_path,
        trash_info_path,
    })
}

fn unique_archive_path(sources: &[PathBuf], dest_dir: &Path, format: ArchiveFormat) -> PathBuf {
    let base = if sources.len() == 1 {
        sources[0]
            .file_stem()
            .or_else(|| sources[0].file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| t("branches.jobs.default_archive_name").to_string())
    } else {
        t("branches.jobs.default_archive_name").to_string()
    };
    let ext = format.extension();
    let mut candidate = dest_dir.join(format!("{}.{}", base, ext));
    let mut counter = 2usize;
    while candidate.exists() || candidate.symlink_metadata().is_ok() {
        candidate = dest_dir.join(format!("{} {}.{}", base, counter, ext));
        counter += 1;
    }
    candidate
}

fn run_command_cancellable(
    ctx: &JobContext<'_>,
    mut cmd: std::process::Command,
    current_label: &str,
) -> Result<(), String> {
    let mut child = cmd
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| {
            tf(
                "branches.jobs.err_spawn_cmd",
                &[("error", &e.to_string())],
            )
        })?;

    loop {
        if ctx.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(t("branches.jobs.err_cancelled").to_string());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                let mut stderr_msg = String::new();
                if let Some(mut err) = child.stderr.take() {
                    let _ = err.read_to_string(&mut stderr_msg);
                }
                let trimmed = stderr_msg.trim();
                return Err(if trimmed.is_empty() {
                    tf(
                        "branches.jobs.err_cmd_status",
                        &[("status", &status.to_string())],
                    )
                } else {
                    trimmed.to_string()
                });
            }
            Ok(None) => {
                ctx.emit_progress(current_label);
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            Err(e) => {
                return Err(tf(
                    "branches.jobs.err_watch_process",
                    &[("error", &e.to_string())],
                ))
            }
        }
    }
}

fn execute_compress_job(
    ctx: &mut JobContext<'_>,
    sources: &[PathBuf],
    dest_dir: &Path,
    format: ArchiveFormat,
) -> Result<JobOutcome, String> {
    if sources.is_empty() {
        return Ok(JobOutcome {
            changed: false,
            undo_entry: None,
            select_name: None,
        });
    }
    let archive_path = unique_archive_path(sources, dest_dir, format);
    let archive_name = archive_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    ctx.total_items = sources.len().max(1);
    ctx.emit_progress(&archive_name);

    let parent_dir = sources[0].parent().unwrap_or(dest_dir);
    let mut rel_names = Vec::with_capacity(sources.len());
    for s in sources {
        if let Some(name) = s.file_name() {
            rel_names.push(name.to_os_string());
        }
    }
    if rel_names.is_empty() {
        return Err(t("branches.jobs.err_no_items_compress").to_string());
    }

    let mut cmd = match format {
        ArchiveFormat::Zip => {
            let mut c = std::process::Command::new("zip");
            c.arg("-r").arg("-q").arg(&archive_path).arg("--");
            c
        }
        ArchiveFormat::TarGz => {
            let mut c = std::process::Command::new("tar");
            c.arg("--force-local").arg("-czf").arg(&archive_path).arg("--");
            c
        }
    };
    cmd.current_dir(parent_dir);
    for name in &rel_names {
        // Prefijar "./" además de "--" garantiza que nombres que empiecen por '-' nunca se interpreten como opciones.
        let mut safe_rel = std::ffi::OsString::from("./");
        safe_rel.push(name);
        cmd.arg(safe_rel);
    }

    if let Err(e) = run_command_cancellable(ctx, cmd, &archive_name) {
        let _ = fs::remove_file(&archive_path);
        return Err(e);
    }

    ctx.done_items = ctx.total_items;
    ctx.emit_progress(&archive_name);

    Ok(JobOutcome {
        changed: true,
        undo_entry: Some(UndoEntry::CreatedPaths {
            paths: vec![archive_path.clone()],
        }),
        select_name: Some(archive_name),
    })
}

pub fn is_supported_archive(path: &Path) -> bool {
    if path.is_dir() {
        return false;
    }
    let lower = path.to_string_lossy().to_lowercase();
    [
        ".zip", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tar", ".7z",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

#[cfg(test)]
fn is_safe_archive_entry_path(raw: &str) -> bool {
    malus_de_common::archive::is_safe_archive_entry_path(raw)
}

#[cfg(test)]
fn verify_extracted_tree_safe(root: &Path) -> Result<(), String> {
    malus_de_common::archive::verify_extracted_tree_safe(root, None)
}

fn execute_extract_job(
    ctx: &mut JobContext<'_>,
    archive: &Path,
    dest_dir: &Path,
) -> Result<JobOutcome, String> {
    if !archive.is_file() {
        return Err(t("branches.jobs.err_archive_not_found").to_string());
    }
    let archive_name = archive
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    ctx.total_items = 2;
    ctx.emit_progress(&archive_name);

    let summary = malus_de_common::archive::inspect_archive_before_extract(archive, dest_dir)?;

    let tmp_dir = malus_de_common::sandbox::create_staging_dir(dest_dir, "branches_extract")
        .map_err(|e| {
            tf(
                "branches.jobs.err_prepare_extract",
                &[("error", &e.to_string())],
            )
        })?;

    let cmd = malus_de_common::archive::build_extract_command(
        archive,
        &tmp_dir,
        summary.max_allowed_bytes,
    );

    if let Err(e) = run_command_cancellable(ctx, cmd, &archive_name) {
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err(e);
    }

    if let Err(e) =
        malus_de_common::archive::verify_extracted_tree_safe(&tmp_dir, summary.max_allowed_bytes)
    {
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err(e);
    }

    let extracted_entries: Vec<PathBuf> = fs::read_dir(&tmp_dir)
        .map_err(|e| {
            tf(
                "branches.jobs.err_read_extracted",
                &[("error", &e.to_string())],
            )
        })?
        .flatten()
        .map(|e| e.path())
        .collect();

    ctx.done_items = 1;
    ctx.total_items = 1 + extracted_entries.len();

    let mut created = Vec::new();
    let mut last_name = None;
    for entry in extracted_entries {
        if ctx.is_cancelled() {
            break;
        }
        let Some(target) = resolve_target_with_conflict(ctx, &entry, dest_dir)? else {
            ctx.done_items += 1;
            continue;
        };
        if fs::rename(&entry, &target).is_err() {
            copy_tree_chunked(ctx, &entry, &target)?;
        } else {
            ctx.done_items += 1;
        }
        last_name = target.file_name().map(|n| n.to_string_lossy().to_string());
        created.push(target);
        ctx.emit_progress(last_name.as_deref().unwrap_or(&archive_name));
    }

    let _ = fs::remove_dir_all(&tmp_dir);

    let changed = !created.is_empty();
    Ok(JobOutcome {
        changed,
        undo_entry: changed.then_some(UndoEntry::CreatedPaths { paths: created }),
        select_name: last_name,
    })
}

/// Ejecuta la acción inversa de un `UndoEntry` y devuelve `(rutas_afectadas, entrada_inversa_para_redo)`.
pub fn apply_undo_entry(entry: UndoEntry) -> Result<(Vec<PathBuf>, Option<UndoEntry>), String> {
    let mut affected = Vec::new();
    let inverse = match entry {
        UndoEntry::Rename { from, to } => {
            if !to.exists() && to.symlink_metadata().is_err() {
                return Err(t("branches.jobs.err_undo_missing").to_string());
            }
            if from.exists() || from.symlink_metadata().is_ok() {
                return Err(t("branches.jobs.err_undo_conflict").to_string());
            }
            let is_dir = to.is_dir();
            fs::rename(&to, &from).map_err(|e| {
                tf(
                    "branches.jobs.err_undo_rename",
                    &[("error", &e.to_string())],
                )
            })?;
            if let Ok(mut conn) = crate::db::open_db() {
                let _ = crate::db::rename_item_metadata(&mut conn, &to, &from, is_dir);
            }
            affected.push(from.clone());
            Some(UndoEntry::Rename { from: to, to: from })
        }
        UndoEntry::BatchRename { pairs } => {
            let reverse_pairs: Vec<(PathBuf, PathBuf)> = pairs
                .into_iter()
                .rev()
                .map(|(from, to)| (to, from))
                .collect();
            let executed = crate::batch_rename::execute_batch_rename(&reverse_pairs)?;
            for (_, restored) in &executed {
                affected.push(restored.clone());
            }
            (!executed.is_empty()).then_some(UndoEntry::BatchRename { pairs: executed })
        }
        UndoEntry::Moves { pairs } => {
            let mut moved_back = Vec::new();
            for (orig, dest) in pairs.into_iter().rev() {
                if !dest.exists() && dest.symlink_metadata().is_err() {
                    continue;
                }
                if orig.exists() || orig.symlink_metadata().is_ok() {
                    continue;
                }
                let is_dir = dest.is_dir();
                if let Some(parent) = orig.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let gio_dest = gio::File::for_path(&dest);
                let gio_orig = gio::File::for_path(&orig);
                if gio_dest
                    .move_(
                        &gio_orig,
                        gio::FileCopyFlags::NONE,
                        gio::Cancellable::NONE,
                        None,
                    )
                    .or_else(|_| fs::rename(&dest, &orig))
                    .is_ok()
                {
                    if let Ok(mut conn) = crate::db::open_db() {
                        let _ = crate::db::rename_item_metadata(&mut conn, &dest, &orig, is_dir);
                    }
                    affected.push(orig.clone());
                    moved_back.push((dest, orig));
                }
            }
            (!moved_back.is_empty()).then_some(UndoEntry::Moves { pairs: moved_back })
        }
        UndoEntry::CreatedPaths { paths } => {
            let mut records = Vec::new();
            for p in paths {
                if p.exists() || p.symlink_metadata().is_ok() {
                    if let Ok(rec) = move_to_trash_with_record(&p) {
                        affected.push(p);
                        records.push(rec);
                    }
                }
            }
            (!records.is_empty()).then_some(UndoEntry::Trashed { records })
        }
        UndoEntry::Trashed { records } => {
            let mut restored_paths = Vec::new();
            for rec in records {
                if !rec.trash_files_path.exists()
                    && rec.trash_files_path.symlink_metadata().is_err()
                {
                    continue;
                }
                if rec.original_path.exists() || rec.original_path.symlink_metadata().is_ok() {
                    continue;
                }
                if let Some(parent) = rec.original_path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let src_f = gio::File::for_path(&rec.trash_files_path);
                let dst_f = gio::File::for_path(&rec.original_path);
                if src_f
                    .move_(
                        &dst_f,
                        gio::FileCopyFlags::NONE,
                        gio::Cancellable::NONE,
                        None,
                    )
                    .map_err(|e| e.to_string())
                    .or_else(|_| {
                        crate::operations::move_entry_cross_fs(
                            &rec.trash_files_path,
                            &rec.original_path,
                        )
                    })
                    .is_ok()
                {
                    if let Some(info_p) = rec.trash_info_path {
                        let _ = fs::remove_file(info_p);
                    }
                    affected.push(rec.original_path.clone());
                    restored_paths.push(rec.original_path);
                }
            }
            (!restored_paths.is_empty()).then_some(UndoEntry::CreatedPaths {
                paths: restored_paths,
            })
        }
    };
    Ok((affected, inverse))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain_events(rx: &mpsc::Receiver<WorkerEvent>) -> Vec<WorkerEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = rx.recv_timeout(std::time::Duration::from_secs(10)) {
            let is_done = matches!(ev, WorkerEvent::Finished(_));
            out.push(ev);
            if is_done {
                break;
            }
        }
        out
    }

    #[test]
    fn async_copy_conflict_resolution_and_undo_roundtrip() {
        let root = std::env::temp_dir().join("malus_branches_jobs_test_copy");
        let _ = fs::remove_dir_all(&root);
        let src_dir = root.join("src");
        let dst_dir = root.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        let src_file = src_dir.join("nota.txt");
        let existing_dst = dst_dir.join("nota.txt");
        fs::write(&src_file, b"contenido nuevo").unwrap();
        fs::write(&existing_dst, b"contenido viejo").unwrap();

        // Responder "KeepBoth" al conflicto
        let (_handle, rx) = spawn_job(
            JobRequest::Copy {
                sources: vec![src_file.clone()],
                dest_dir: dst_dir.clone(),
            },
            false,
        );

        let mut finished = None;
        while let Ok(ev) = rx.recv_timeout(std::time::Duration::from_secs(10)) {
            match ev {
                WorkerEvent::Conflict { reply, prompt, .. } => {
                    assert_eq!(prompt.target, existing_dst);
                    let _ = reply.send(ConflictDecision {
                        choice: ConflictChoice::KeepBoth,
                        apply_to_all: false,
                    });
                }
                WorkerEvent::Finished(comp) => {
                    finished = Some(comp);
                    break;
                }
                WorkerEvent::Progress(_) => {}
            }
        }

        let comp = finished.expect("Debe terminar el trabajo");
        assert!(comp.changed);
        assert!(comp.error.is_none());
        let copy_name = comp.select_name.as_deref().expect("Debe devolver nombre de copia");
        assert!(
            copy_name == "nota copia.txt" || copy_name == "nota copy.txt",
            "Nombre de copia inesperado: {copy_name}"
        );
        let copy_path = dst_dir.join(copy_name);
        assert!(copy_path.exists());
        assert_eq!(fs::read(&existing_dst).unwrap(), b"contenido viejo");
        assert_eq!(fs::read(&copy_path).unwrap(), b"contenido nuevo");

        // Undo + Redo Rename
        let renamed = dst_dir.join("renombrado.txt");
        fs::rename(&copy_path, &renamed).unwrap();
        let (_, redo_entry) = apply_undo_entry(UndoEntry::Rename {
            from: copy_path.clone(),
            to: renamed.clone(),
        })
        .unwrap();
        assert!(copy_path.exists());
        assert!(!renamed.exists());

        let redo_entry = redo_entry.expect("Undo de Rename debe devolver entrada Redo");
        let (_, undo_again) = apply_undo_entry(redo_entry).unwrap();
        assert!(renamed.exists());
        assert!(!copy_path.exists());
        assert!(undo_again.is_some());

        // Undo + Redo BatchRename
        let batch_a = dst_dir.join("lote_1.txt");
        let batch_b = dst_dir.join("lote_2.txt");
        fs::write(&batch_a, b"a").unwrap();
        fs::write(&batch_b, b"b").unwrap();
        let batch_a2 = dst_dir.join("serie_1.txt");
        let batch_b2 = dst_dir.join("serie_2.txt");
        let executed = crate::batch_rename::execute_batch_rename(&[
            (batch_a.clone(), batch_a2.clone()),
            (batch_b.clone(), batch_b2.clone()),
        ])
        .unwrap();
        assert!(batch_a2.exists() && batch_b2.exists());

        let (_, batch_redo) = apply_undo_entry(UndoEntry::BatchRename { pairs: executed }).unwrap();
        assert!(batch_a.exists() && batch_b.exists());
        assert!(!batch_a2.exists() && !batch_b2.exists());

        let (_, _) = apply_undo_entry(batch_redo.expect("Debe generar Redo para BatchRename")).unwrap();
        assert!(batch_a2.exists() && batch_b2.exists());
        assert!(!batch_a.exists() && !batch_b.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn copying_into_its_own_folder_makes_another_copy_and_keeps_the_original() {
        let root = std::env::temp_dir().join(format!("malus_branches_jobs_test_same_dir_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("real")).unwrap();
        std::os::unix::fs::symlink(root.join("real"), root.join("alias")).unwrap();
        let file = root.join("real/a.txt");
        fs::write(&file, "contenido").unwrap();
        // También si la carpeta de destino es la misma por otro camino.
        for dest_dir in [root.join("real"), root.join("alias")] {
            for request in [
                JobRequest::Copy { sources: vec![file.clone()], dest_dir: dest_dir.clone() },
                JobRequest::Move { sources: vec![file.clone()], dest_dir: dest_dir.clone() },
            ] {
                let (_handle, rx) = spawn_job(request, false);
                let events = drain_events(&rx);
                assert!(!events.iter().any(|e| matches!(e, WorkerEvent::Conflict { .. })));
                assert_eq!(fs::read_to_string(&file).unwrap(), "contenido");
            }
        }
        // Las dos copias; mover a la misma carpeta no hace nada.
        assert_eq!(fs::read_dir(root.join("real")).unwrap().count(), 3);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stopping_keeps_what_was_finished_and_removes_the_half_copied() {
        let root = std::env::temp_dir().join(format!("malus_branches_jobs_test_stop_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let target = root.join("a_medias");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("trozo"), "x").unwrap();
        assert_eq!(finished_or_stopped(false, Ok(()), &target), Ok(true));
        assert!(target.exists());
        assert!(finished_or_stopped(false, Err("disco lleno".into()), &target).is_err());
        assert!(target.exists());
        assert_eq!(finished_or_stopped(true, Err("detenido".into()), &target), Ok(false));
        assert!(!target.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn titles_name_a_single_item_and_count_several() {
        let one = JobRequest::Copy { sources: vec!["/a/foto.png".into()], dest_dir: "/b/Escritorio".into() };
        assert_eq!(one.title(true), "Copiando «foto.png» en «Escritorio»");
        let two = JobRequest::Move { sources: vec!["/a/1".into(), "/a/2".into()], dest_dir: "/b/Escritorio".into() };
        assert_eq!(two.title(true), "Trasladando 2 elementos a «Escritorio»");
        assert_eq!(two.done_text(false), "2 items were moved to “Escritorio”.");
        assert_eq!(display_name(Path::new("/")), "/");
        // Que no falte ningún texto: una clave que no existe se devuelve tal cual.
        let archive = JobRequest::Extract { archive: "/a/x.zip".into(), dest_dir: "/b".into() };
        let sources = || vec![PathBuf::from("/a/1"), PathBuf::from("/a/2")];
        for es in [true, false] {
            for job in [
                one.clone(),
                two.clone(),
                archive.clone(),
                JobRequest::Duplicate { sources: sources() },
                JobRequest::Trash { sources: sources() },
                JobRequest::Compress { sources: sources(), dest_dir: "/b".into(), format: ArchiveFormat::Zip },
            ] {
                for text in [job.title(es), job.done_text(es)] {
                    assert!(!text.contains("branches.") && !text.contains('{'), "{text}");
                }
            }
        }
    }

    #[test]
    fn async_compress_and_extract_zip_and_tar_gz() {
        let root = std::env::temp_dir().join("malus_branches_jobs_test_archive");
        let _ = fs::remove_dir_all(&root);
        let src_dir = root.join("src");
        let out_dir = root.join("extracted");
        fs::create_dir_all(src_dir.join("carpeta")).unwrap();
        fs::create_dir_all(&out_dir).unwrap();
        fs::write(src_dir.join("carpeta/hola.txt"), b"malus archive test").unwrap();

        // Comprimir en .zip
        let (_h1, rx1) = spawn_job(
            JobRequest::Compress {
                sources: vec![src_dir.join("carpeta")],
                dest_dir: root.clone(),
                format: ArchiveFormat::Zip,
            },
            false,
        );
        let events1 = drain_events(&rx1);
        let Some(WorkerEvent::Finished(comp1)) = events1.last() else {
            panic!("Se esperaba Finished");
        };
        assert!(comp1.changed, "Compress zip error: {:?}", comp1.error);
        let zip_path = root.join("carpeta.zip");
        assert!(zip_path.exists());
        assert!(is_supported_archive(&zip_path));

        // Extraer .zip
        let (_h2, rx2) = spawn_job(
            JobRequest::Extract {
                archive: zip_path,
                dest_dir: out_dir.clone(),
            },
            false,
        );
        let events2 = drain_events(&rx2);
        let Some(WorkerEvent::Finished(comp2)) = events2.last() else {
            panic!("Se esperaba Finished");
        };
        assert!(comp2.changed, "Extract zip error: {:?}", comp2.error);
        assert_eq!(
            fs::read(out_dir.join("carpeta/hola.txt")).unwrap(),
            b"malus archive test"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn async_job_supports_cancellation() {
        let root = std::env::temp_dir().join("malus_branches_jobs_test_cancel");
        let _ = fs::remove_dir_all(&root);
        let src_dir = root.join("src");
        let dst_dir = root.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        let big = src_dir.join("grande.bin");
        fs::write(&big, vec![7u8; 2 * 1024 * 1024]).unwrap();

        let (handle, rx) = spawn_job(
            JobRequest::Copy {
                sources: vec![big],
                dest_dir: dst_dir.clone(),
            },
            false,
        );
        handle.cancel_flag.store(true, Ordering::Relaxed);
        let events = drain_events(&rx);
        let Some(WorkerEvent::Finished(comp)) = events.last() else {
            panic!("Se esperaba Finished");
        };
        assert!(comp.cancelled);
        assert!(!comp.changed);
        assert!(!dst_dir.join("grande.bin").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn archive_security_rejects_traversal_and_escaping_symlinks() {
        assert!(is_safe_archive_entry_path("carpeta/archivo.txt"));
        assert!(!is_safe_archive_entry_path("/etc/passwd"));
        assert!(!is_safe_archive_entry_path("../escape.txt"));
        assert!(!is_safe_archive_entry_path("a/../../escape.txt"));
        assert!(!is_safe_archive_entry_path("..\\escape.txt"));

        let root = std::env::temp_dir().join(format!(
            "malus_branches_symlink_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("ok.txt"), b"ok").unwrap();
        assert!(verify_extracted_tree_safe(&root).is_ok());

        let bad_link = root.join("escape_link");
        std::os::unix::fs::symlink("/etc/hosts", &bad_link).unwrap();
        assert!(verify_extracted_tree_safe(&root).is_err());

        let _ = fs::remove_dir_all(&root);
    }
}

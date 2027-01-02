mod data_control;

use anyhow::{bail, Context, Result};
use async_channel::{Receiver, Sender};
use data_control::{try_start_data_control, CapturedSelection, DataControlHandle};
use malus_de_common::clipboard::ClipboardCommand;
use malus_de_common::{
    i18n::{t, tf},
    ipc::{
        connect_ipc_socket, connect_verified_unix_socket, peer_matches_current_uid, IpcMessage,
    },
    logging::init_logging,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{FileTypeExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tracing::{debug, error, info, warn};

const MAX_HISTORY_ITEMS: usize = 50;
pub(crate) const MAX_CLIPBOARD_BYTES: usize = 10 * 1024 * 1024;
const MAX_HISTORY_STORAGE_BYTES: usize = 50 * 1024 * 1024;
const MAX_SENSITIVE_SCAN_BYTES: usize = 256 * 1024;
/// Límite de encabezado JSON y conexiones concurrentes en el socket Unix (ADR 0024, B14).
const MAX_CLIPBOARD_HEADER_BYTES: usize = 8 * 1024;
const MAX_CLIPBOARD_IPC_CLIENTS: usize = 16;
const CLIPBOARD_IPC_READ_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
struct ClipboardItem {
    id: u64,
    mime_type: String,
    data: Vec<u8>,
    pinned: bool,
    /// Cuándo se copió por última vez (segundos Unix).
    copied_at: u64,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

#[derive(Deserialize, Serialize)]
struct PersistedItem {
    id: u64,
    mime_type: String,
    pinned: bool,
    #[serde(default)]
    copied_at: u64,
    size: usize,
}

#[derive(Deserialize, Serialize)]
struct PersistedHistory {
    items: Vec<PersistedItem>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default)]
struct ClipboardSettings {
    sync_primary_selection: bool,
    filter_sensitive_content: bool,
}

impl Default for ClipboardSettings {
    fn default() -> Self {
        Self {
            sync_primary_selection: false,
            filter_sensitive_content: true,
        }
    }
}

#[derive(Default)]
struct ClipboardHistory {
    items: VecDeque<ClipboardItem>,
    next_id: u64,
    manager_copy: Option<(String, Vec<u8>, Instant)>,
}

impl ClipboardHistory {
    fn capture(&mut self, mime_type: String, data: Vec<u8>) -> Option<ClipboardItem> {
        if let Some((owned_mime, owned_data, expires)) = &self.manager_copy {
            if *expires > Instant::now() && *owned_mime == mime_type && *owned_data == data {
                self.manager_copy = None;
                return None;
            }
        }
        self.manager_copy = None;

        if let Some(existing) = self
            .items
            .iter()
            .find(|item| item.mime_type == mime_type && item.data == data)
            .cloned()
        {
            let existing = ClipboardItem { copied_at: unix_now(), ..existing };
            self.items.retain(|item| item.id != existing.id);
            self.items.push_front(existing.clone());
            return Some(existing);
        }

        self.next_id = self.next_id.wrapping_add(1).max(1);
        let item = ClipboardItem {
            id: self.next_id,
            mime_type,
            data,
            pinned: false,
            copied_at: unix_now(),
        };
        self.items.push_front(item.clone());
        self.enforce_limits();
        Some(item)
    }

    fn enforce_limits(&mut self) {
        while self.items.len() > MAX_HISTORY_ITEMS
            || self.items.iter().map(|item| item.data.len()).sum::<usize>()
                > MAX_HISTORY_STORAGE_BYTES
        {
            let oldest = self
                .items
                .iter()
                .rposition(|item| !item.pinned)
                .unwrap_or_else(|| {
                    warn!("Historial lleno: se quitará el elemento fijado más antiguo");
                    self.items.len() - 1
                });
            self.items.remove(oldest);
        }
    }
}

#[derive(Deserialize, Serialize)]
struct CaptureHeader {
    mime_type: String,
    size: usize,
    primary_selection: bool,
    sensitive_hint: bool,
    #[serde(default)]
    remote_origin: bool,
}

pub(crate) enum UiEvent {
    Refresh,
    ShowWindow,
    ToggleWindow,
    ToggleEmoji,
    /// Pegar un texto en una app que no admite que se le escriba.
    PasteText(String),
    SensitiveSkipped,
    Copied,
    LanguageChanged,
}

/// Estado del gestor que comparten el servicio, el socket de comandos y la ventana.
#[derive(Clone)]
pub(crate) struct Manager {
    pub history: Arc<Mutex<ClipboardHistory>>,
    pub history_path: PathBuf,
    pub settings_path: PathBuf,
    pub sync_primary_selection: Arc<AtomicBool>,
    pub filter_sensitive_content: Arc<AtomicBool>,
    pub data_control: Option<DataControlHandle>,
    pub event_tx: Sender<UiEvent>,
}

impl Manager {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, ClipboardHistory>> {
        self.history
            .lock()
            .map_err(|_| anyhow::anyhow!("El historial del portapapeles está bloqueado"))
    }

    fn save(&self, history: &ClipboardHistory) -> Result<()> {
        save_history(&self.history_path, history)
    }

    fn refresh(&self) {
        let _ = self.event_tx.send_blocking(UiEvent::Refresh);
    }

    /// Copia otra vez el elemento `id` y lo sube al principio del historial.
    pub fn restore(&self, id: u64) -> Result<()> {
        let item = self
            .lock()?
            .items
            .iter()
            .find(|it| it.id == id)
            .cloned()
            .context("El elemento ya no está en el historial")?;
        mark_manager_copy(&self.history, &item)?;
        if let Err(error) = self.save(&*self.lock()?) {
            error!("No se pudo persistir el historial al restaurar: {error:#}");
        }
        copy_to_selection(self.data_control.as_ref(), &item.mime_type, &item.data, false)?;
        info!("Elemento del historial copiado al portapapeles");
        self.refresh();
        let _ = self.event_tx.send_blocking(UiEvent::Copied);
        Ok(())
    }

    pub fn toggle_pin(&self, id: u64) -> Result<()> {
        let mut history = self.lock()?;
        if let Some(item) = history.items.iter_mut().find(|it| it.id == id) {
            item.pinned = !item.pinned;
        }
        let result = self.save(&history);
        drop(history);
        self.refresh();
        result
    }

    pub fn remove(&self, id: u64) -> Result<()> {
        let mut history = self.lock()?;
        history.items.retain(|it| it.id != id);
        let result = self.save(&history);
        drop(history);
        self.refresh();
        result
    }

    pub fn clear(&self) -> Result<()> {
        let mut history = self.lock()?;
        history.items.clear();
        history.manager_copy = None;
        let result = self.save(&history);
        drop(history);
        self.refresh();
        result
    }

    pub fn save_settings(&self) -> Result<()> {
        save_settings(
            &self.settings_path,
            ClipboardSettings {
                sync_primary_selection: self.sync_primary_selection.load(Ordering::Relaxed),
                filter_sensitive_content: self.filter_sensitive_content.load(Ordering::Relaxed),
            },
        )
    }

    fn apply(&self, command: ClipboardCommand) -> Result<()> {
        match command {
            ClipboardCommand::Show => {
                let _ = self.event_tx.send_blocking(UiEvent::ShowWindow);
                Ok(())
            }
            ClipboardCommand::Toggle => {
                let _ = self.event_tx.send_blocking(UiEvent::ToggleWindow);
                Ok(())
            }
            ClipboardCommand::Restore { id } => self.restore(id),
            ClipboardCommand::Paste { id } => {
                self.restore(id)?;
                // El elemento ya es la selección: el compositor espera a que la ventana
                // de destino recupere el foco y le manda la pulsación de pegar.
                malus_de_common::ipc::send_ipc_message(
                    &malus_de_common::ipc::IpcMessage::PasteIntoFocusedWindow,
                )
                .context("No se pudo pedir al compositor que pegue")
            }
            ClipboardCommand::TogglePin { id } => self.toggle_pin(id),
            ClipboardCommand::Remove { id } => self.remove(id),
            ClipboardCommand::Clear => self.clear(),
            ClipboardCommand::SetSettings {
                sync_primary_selection,
                filter_sensitive_content,
            } => {
                self.sync_primary_selection
                    .store(sync_primary_selection, Ordering::Relaxed);
                self.filter_sensitive_content
                    .store(filter_sensitive_content, Ordering::Relaxed);
                self.save_settings()
            }
        }
    }
}

fn main() -> Result<()> {
    malus_de_common::memory::configure_allocator();
    init_logging("malus_de_clipboard");
    let _ = malus_de_common::i18n::init();

    match std::env::args().nth(1).as_deref() {
        Some("--capture") => {
            let primary_selection = std::env::args().any(|argument| argument == "--primary");
            capture_clipboard_change(primary_selection)
        }
        // Desde el lanzador o la barra de menús: si el gestor no está en marcha, arrancarlo.
        Some("--show") if !manager_is_running() => run_manager(true),
        Some("--show") => send_to_manager(ClipboardCommand::Show),
        Some("--toggle") => send_to_manager(ClipboardCommand::Toggle),
        Some("--help") => {
            println!("{}", t("clipboard.cli_help"));
            Ok(())
        }
        Some(argument) => bail!("{}", tf("clipboard.cli_unknown_arg", &[("arg", argument)])),
        None => {
            // Abierto desde el lanzador con el gestor ya en marcha: mostrar su ventana.
            if manager_is_running() {
                return send_to_manager(ClipboardCommand::Show);
            }
            run_manager(false)
        }
    }
}

fn manager_is_running() -> bool {
    clipboard_socket_path().is_ok_and(|path| connect_verified_unix_socket(&path).is_ok())
}

fn send_to_manager(command: ClipboardCommand) -> Result<()> {
    malus_de_common::clipboard::send(&command)
        .context("El gestor de portapapeles no está en marcha")
}

fn resolve_ui_binary() -> PathBuf {
    malus_de_common::paths::binary("malus-de-clipboard-ui")
}

fn reap_ui(slot: &mut Option<Child>) -> bool {
    if let Some(child) = slot.as_mut() {
        match child.try_wait() {
            Ok(Some(_)) => {
                *slot = None;
                false
            }
            Ok(None) => true,
            Err(_) => {
                *slot = None;
                false
            }
        }
    } else {
        false
    }
}

fn show_ui(slot: &mut Option<Child>) {
    let bin = resolve_ui_binary();
    if reap_ui(slot) {
        // La instancia única `dev.malus.Clipboard` trae al frente la ventana ya abierta.
        let _ = Command::new(&bin)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        return;
    }
    match Command::new(&bin)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
    {
        Ok(child) => *slot = Some(child),
        Err(err) => error!("No se pudo abrir {:?}: {err}", bin),
    }
}

fn toggle_ui(slot: &mut Option<Child>) {
    if reap_ui(slot) {
        if let Some(mut child) = slot.take() {
            unsafe {
                libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
            }
            let _ = child.wait();
        }
    } else {
        show_ui(slot);
    }
}

fn run_manager(show_on_start: bool) -> Result<()> {
    let history_path = history_path()?;
    let history = Arc::new(Mutex::new(load_history(&history_path)?));
    let settings_path = settings_path()?;
    let settings = load_settings(&settings_path)?;
    let sync_primary_selection = Arc::new(AtomicBool::new(settings.sync_primary_selection));
    let filter_sensitive_content = Arc::new(AtomicBool::new(settings.filter_sensitive_content));
    let (event_tx, event_rx) = async_channel::unbounded();

    let manager_slot: Arc<Mutex<Option<Manager>>> = Arc::new(Mutex::new(None));
    let data_control = start_clipboard_service(
        history.clone(),
        history_path.clone(),
        event_tx.clone(),
        sync_primary_selection.clone(),
        filter_sensitive_content.clone(),
        manager_slot.clone(),
    )?;
    let paste_control = data_control.clone();
    let manager = Manager {
        history,
        history_path,
        settings_path,
        sync_primary_selection,
        filter_sensitive_content,
        data_control,
        event_tx: event_tx.clone(),
    };
    *manager_slot.lock().unwrap() = Some(manager);

    start_compositor_listener(event_tx)?;
    info!("Gestor de portapapeles headless iniciado; historial persistente de hasta {MAX_HISTORY_ITEMS} elementos.");

    let mut ui_child: Option<Child> = None;
    if show_on_start {
        show_ui(&mut ui_child);
    }
    run_headless_event_loop(event_rx, &mut ui_child, paste_control.as_ref());
    Ok(())
}

fn app_config_dir() -> Result<PathBuf> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .context("No se pudo determinar el directorio de configuración del usuario")?;
    if config_home
        .file_name()
        .is_some_and(|name| name == "malus-de")
    {
        Ok(config_home)
    } else {
        Ok(config_home.join("malus-de"))
    }
}

fn settings_path() -> Result<PathBuf> {
    Ok(app_config_dir()?.join("clipboard.toml"))
}

fn history_path() -> Result<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("No se pudo determinar el directorio de datos del usuario")?;
    Ok(data_home.join("malus-de/clipboard-history.dat"))
}

fn load_settings(path: &Path) -> Result<ClipboardSettings> {
    match fs::read_to_string(path) {
        Ok(contents) => toml::from_str(&contents)
            .with_context(|| format!("No se pudo leer la configuración {}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(ClipboardSettings::default())
        }
        Err(error) => Err(error).with_context(|| format!("No se pudo leer {}", path.display())),
    }
}

fn save_settings(path: &Path, settings: ClipboardSettings) -> Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let parent = path
        .parent()
        .context("La ruta de configuración no tiene directorio padre")?;
    fs::create_dir_all(parent).with_context(|| format!("No se pudo crear {}", parent.display()))?;
    let temporary_path = path.with_extension("toml.tmp");
    let contents = toml::to_string_pretty(&settings)
        .context("No se pudo serializar la configuración del portapapeles")?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary_path)
        .with_context(|| format!("No se pudo abrir {}", temporary_path.display()))?;
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .with_context(|| {
            format!(
                "No se pudieron proteger los permisos de {}",
                temporary_path.display()
            )
        })?;
    file.write_all(contents.as_bytes())
        .with_context(|| format!("No se pudo escribir {}", temporary_path.display()))?;
    file.sync_all()
        .with_context(|| format!("No se pudo sincronizar {}", temporary_path.display()))?;
    fs::rename(&temporary_path, path)
        .with_context(|| format!("No se pudo guardar {}", path.display()))
}

fn load_history(path: &Path) -> Result<ClipboardHistory> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ClipboardHistory::default())
        }
        Err(error) => {
            return Err(error).with_context(|| format!("No se pudo abrir {}", path.display()))
        }
    };
    let mut reader = BufReader::new(file);
    let mut header_line = String::new();
    (&mut reader)
        .take(1024 * 1024)
        .read_line(&mut header_line)
        .with_context(|| format!("No se pudo leer {}", path.display()))?;
    let persisted: PersistedHistory = serde_json::from_str(&header_line)
        .with_context(|| format!("El índice del historial {} no es válido", path.display()))?;
    if persisted.items.len() > MAX_HISTORY_ITEMS {
        bail!("El historial persistido excede el límite de {MAX_HISTORY_ITEMS} elementos");
    }

    let mut history = ClipboardHistory::default();
    let mut total_bytes = 0usize;
    for entry in persisted.items {
        if entry.size > MAX_CLIPBOARD_BYTES || entry.mime_type.len() > 256 {
            bail!("Un elemento del historial persistido excede los límites permitidos");
        }
        total_bytes = total_bytes
            .checked_add(entry.size)
            .context("El tamaño del historial persistido excede el límite")?;
        if total_bytes > MAX_HISTORY_STORAGE_BYTES {
            bail!("El historial persistido excede el límite de almacenamiento");
        }
        let mut data = vec![0; entry.size];
        reader.read_exact(&mut data).with_context(|| {
            format!(
                "Un elemento del historial {} está incompleto",
                path.display()
            )
        })?;
        history.next_id = history.next_id.max(entry.id);
        history.items.push_back(ClipboardItem {
            id: entry.id,
            mime_type: entry.mime_type,
            data,
            pinned: entry.pinned,
            // Los de antes no lo decían: cuentan desde ahora.
            copied_at: if entry.copied_at == 0 { unix_now() } else { entry.copied_at },
        });
    }
    Ok(history)
}

fn save_history(path: &Path, history: &ClipboardHistory) -> Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let parent = path
        .parent()
        .context("La ruta del historial no tiene directorio padre")?;
    fs::create_dir_all(parent).with_context(|| format!("No se pudo crear {}", parent.display()))?;
    let temporary_path = path.with_extension("dat.tmp");
    let persisted = PersistedHistory {
        items: history
            .items
            .iter()
            .map(|item| PersistedItem {
                id: item.id,
                mime_type: item.mime_type.clone(),
                pinned: item.pinned,
                copied_at: item.copied_at,
                size: item.data.len(),
            })
            .collect(),
    };
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary_path)
        .with_context(|| format!("No se pudo abrir {}", temporary_path.display()))?;
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .with_context(|| {
            format!(
                "No se pudieron proteger los permisos de {}",
                temporary_path.display()
            )
        })?;
    let mut writer = std::io::BufWriter::with_capacity(64 * 1024, file);
    serde_json::to_writer(&mut writer, &persisted)
        .context("No se pudo serializar el índice del historial")?;
    writer
        .write_all(b"\n")
        .context("No se pudo terminar el índice del historial")?;
    for item in &history.items {
        writer
            .write_all(&item.data)
            .context("No se pudo guardar un elemento del historial")?;
    }
    let file = writer
        .into_inner()
        .map_err(|e| e.into_error())
        .context("No se pudo vaciar el búfer del historial")?;
    file.sync_all()
        .with_context(|| format!("No se pudo sincronizar {}", temporary_path.display()))?;
    fs::rename(&temporary_path, path)
        .with_context(|| format!("No se pudo guardar {}", path.display()))
}

fn clipboard_socket_path() -> Result<PathBuf> {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .context("XDG_RUNTIME_DIR no está definido")?;
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "default".to_string());
    let display_key: String = display
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    Ok(runtime_dir.join(format!("malus-de-clipboard-{display_key}.sock")))
}

fn start_clipboard_service(
    history: Arc<Mutex<ClipboardHistory>>,
    history_path: PathBuf,
    event_tx: Sender<UiEvent>,
    sync_primary_selection: Arc<AtomicBool>,
    filter_sensitive_content: Arc<AtomicBool>,
    manager: Arc<Mutex<Option<Manager>>>,
) -> Result<Option<DataControlHandle>> {
    let socket_path = clipboard_socket_path()?;
    if let Ok(metadata) = fs::symlink_metadata(&socket_path) {
        if !metadata.file_type().is_socket() {
            bail!(
                "No se reemplazará la ruta no-socket del portapapeles: {}",
                socket_path.display()
            );
        }
        match UnixStream::connect(&socket_path) {
            Ok(_) => bail!(
                "Ya hay un gestor de portapapeles activo en {}",
                socket_path.display()
            ),
            Err(_) => fs::remove_file(&socket_path).with_context(|| {
                format!(
                    "No se pudo limpiar el socket obsoleto {}",
                    socket_path.display()
                )
            })?,
        }
    }
    let listener = UnixListener::bind(&socket_path)
        .with_context(|| format!("No se pudo abrir el socket {}", socket_path.display()))?;
    fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600)).with_context(|| {
        format!(
            "No se pudieron ajustar los permisos 0600 de {}",
            socket_path.display()
        )
    })?;
    info!("Socket local del historial: {}", socket_path.display());

    // Prefer native in-process Wayland zwlr_data_control_manager_v1 (zero wl-paste/wl-copy
    // subprocesses and zero 250 ms polling). Fall back to wl-paste --watch only if the
    // compositor does not advertise the protocol.
    let history_for_wayland = history.clone();
    let history_path_for_wayland = history_path.clone();
    let event_tx_for_wayland = event_tx.clone();
    let sync_primary_for_wayland = sync_primary_selection.clone();
    let filter_sensitive_for_wayland = filter_sensitive_content.clone();
    let data_control = try_start_data_control(
        sync_primary_selection.clone(),
        filter_sensitive_content.clone(),
        move |captured: CapturedSelection, handle: DataControlHandle| {
            if let Err(error) = process_captured_payload(
                captured.mime_type,
                captured.data,
                captured.primary_selection,
                captured.sensitive_hint,
                false,
                &history_for_wayland,
                &history_path_for_wayland,
                &event_tx_for_wayland,
                &sync_primary_for_wayland,
                &filter_sensitive_for_wayland,
                Some(&handle),
            ) {
                warn!("No se pudo procesar un cambio del portapapeles Wayland: {error:#}");
            }
        },
    )?;

    let history_for_listener = history.clone();
    let history_path_for_listener = history_path;
    let sync_primary_for_listener = sync_primary_selection.clone();
    let filter_sensitive_for_listener = filter_sensitive_content.clone();
    let data_control_for_listener = data_control.clone();
    let active_clients = Arc::new(AtomicUsize::new(0));
    thread::Builder::new()
        .name("clipboard-history-ipc".to_string())
        .spawn(move || {
            for incoming in listener.incoming() {
                match incoming {
                    Ok(stream) => {
                        if !peer_matches_current_uid(&stream) {
                            warn!("🔒 Conexión rechazada en socket del portapapeles: UID de par distinto");
                            continue;
                        }
                        if active_clients.fetch_add(1, Ordering::SeqCst) >= MAX_CLIPBOARD_IPC_CLIENTS
                        {
                            active_clients.fetch_sub(1, Ordering::SeqCst);
                            warn!("Límite de conexiones concurrentes en socket del portapapeles alcanzado");
                            continue;
                        }
                        let active_guard_counter = active_clients.clone();
                        let history = history_for_listener.clone();
                        let history_path = history_path_for_listener.clone();
                        let event_tx = event_tx.clone();
                        let sync_primary_selection = sync_primary_for_listener.clone();
                        let filter_sensitive_content = filter_sensitive_for_listener.clone();
                        let data_control = data_control_for_listener.clone();
                        let manager = manager.lock().ok().and_then(|m| m.clone());
                        thread::spawn(move || {
                            struct ClientSlot(Arc<AtomicUsize>);
                            impl Drop for ClientSlot {
                                fn drop(&mut self) {
                                    self.0.fetch_sub(1, Ordering::SeqCst);
                                }
                            }
                            let _slot = ClientSlot(active_guard_counter);
                            if let Err(error) = handle_capture(
                                stream,
                                manager,
                                history,
                                history_path,
                                event_tx,
                                sync_primary_selection,
                                filter_sensitive_content,
                                data_control,
                            ) {
                                warn!("No se pudo procesar un cambio del portapapeles: {error:#}");
                            }
                        });
                    }
                    Err(error) => error!("Error al aceptar cliente del historial: {error}"),
                }
            }
        })
        .context("No se pudo iniciar el servidor IPC del historial")?;

    if data_control.is_none() {
        start_clipboard_watcher(sync_primary_selection)?;
    }
    Ok(data_control)
}

fn start_clipboard_watcher(sync_primary_selection: Arc<AtomicBool>) -> Result<()> {
    let executable = std::env::current_exe()
        .context("No se pudo localizar el binario del gestor de portapapeles")?;
    thread::Builder::new()
        .name("clipboard-watcher".to_string())
        .spawn(move || {
            let mut clipboard_watcher: Option<std::process::Child> = None;
            let mut primary_watcher: Option<std::process::Child> = None;
            let mut clipboard_retry_at = Instant::now();
            let mut primary_retry_at = Instant::now();
            loop {
                let now = Instant::now();
                if clipboard_watcher.is_none() && now >= clipboard_retry_at {
                    clipboard_watcher = spawn_watcher(&executable, false);
                    clipboard_retry_at = now + Duration::from_secs(10);
                }
                match primary_watcher.as_mut() {
                    Some(child) if !sync_primary_selection.load(Ordering::Relaxed) => {
                        if let Err(error) = child.kill() {
                            warn!("No se pudo detener el monitor de selección primaria: {error}");
                        }
                        if let Err(error) = child.wait() {
                            warn!("No se pudo esperar al monitor de selección primaria: {error}");
                        }
                        primary_watcher = None;
                    }
                    None if sync_primary_selection.load(Ordering::Relaxed)
                        && now >= primary_retry_at =>
                    {
                        primary_watcher = spawn_watcher(&executable, true);
                        primary_retry_at = now + Duration::from_secs(10);
                    }
                    _ => {}
                }
                if reap_watcher(&mut clipboard_watcher, "portapapeles") {
                    clipboard_retry_at = Instant::now() + Duration::from_secs(10);
                }
                if reap_watcher(&mut primary_watcher, "selección primaria") {
                    primary_retry_at = Instant::now() + Duration::from_secs(10);
                }
                thread::sleep(Duration::from_millis(250));
            }
        })
        .context("No se pudo iniciar el monitor del portapapeles")?;
    Ok(())
}

fn spawn_watcher(executable: &Path, primary_selection: bool) -> Option<std::process::Child> {
    let mut command = Command::new("wl-paste");
    if primary_selection {
        command.arg("--primary");
    }
    match command
        .args(["--watch"])
        .arg(executable)
        .arg("--capture")
        .args(if primary_selection {
            &["--primary"][..]
        } else {
            &[][..]
        })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => Some(child),
        Err(error) => {
            error!("No se pudo iniciar wl-paste --watch; instala wl-clipboard: {error}");
            None
        }
    }
}

fn reap_watcher(watcher: &mut Option<std::process::Child>, name: &str) -> bool {
    let Some(child) = watcher.as_mut() else {
        return false;
    };
    match child.try_wait() {
        Ok(Some(status)) => {
            warn!("El monitor de {name} terminó ({status}); se reintentará");
            *watcher = None;
            true
        }
        Ok(None) => false,
        Err(error) => {
            warn!("No se pudo comprobar el monitor de {name}: {error}");
            *watcher = None;
            true
        }
    }
}

fn capture_clipboard_change(primary_selection: bool) -> Result<()> {
    if std::env::var("CLIPBOARD_STATE").as_deref() != Ok("data") {
        return Ok(());
    }

    let mut watched_data = Vec::new();
    std::io::stdin()
        .take((MAX_CLIPBOARD_BYTES + 1) as u64)
        .read_to_end(&mut watched_data)
        .context("No se pudo leer el contenido del portapapeles observado")?;
    if watched_data.len() > MAX_CLIPBOARD_BYTES {
        warn!("Se omitió contenido del portapapeles mayor a 10 MiB");
        return Ok(());
    }

    let mut selection_args = Vec::new();
    if primary_selection {
        selection_args.push("--primary");
    }
    selection_args.push("--list-types");
    let mime_types = run_bounded("wl-paste", &selection_args, 64 * 1024)?;
    let mime_types = String::from_utf8_lossy(&mime_types);
    let sensitive_hint = mime_types.lines().any(is_sensitive_mime_hint);
    let mime_type = match select_mime_type(&mime_types) {
        Some(mime_type) => mime_type,
        None if sensitive_hint => {
            let hint = mime_types
                .lines()
                .find(|mime_type| is_sensitive_mime_hint(mime_type))
                .unwrap_or("application/x-secret")
                .trim();
            send_capture(hint, &[], primary_selection, true)?;
            return Ok(());
        }
        None => {
            warn!("Se omitió un formato MIME no compatible del portapapeles");
            return Ok(());
        }
    };
    let mut data_args = Vec::new();
    if primary_selection {
        data_args.push("--primary");
    }
    data_args.extend(["--no-newline", "--type", &mime_type]);
    let data = match run_bounded("wl-paste", &data_args, MAX_CLIPBOARD_BYTES) {
        Ok(data) => data,
        Err(error) if !watched_data.is_empty() => {
            warn!("No se pudo volver a leer el MIME {mime_type}; se conservará el flujo del monitor: {error:#}");
            watched_data
        }
        Err(error) => return Err(error),
    };
    send_capture(&mime_type, &data, primary_selection, sensitive_hint)?;
    Ok(())
}

fn select_mime_type(types: &str) -> Option<String> {
    let offered: Vec<&str> = types.lines().map(str::trim).collect();
    select_mime_type_from_slice(&offered)
}

pub(crate) fn select_mime_type_from_slice(offered: &[&str]) -> Option<String> {
    let preferred = [
        "image/png",
        "image/jpeg",
        "image/webp",
        "image/gif",
        "image/bmp",
        "image/tiff",
        "image/avif",
        "image/heic",
        "image/heif",
        "text/uri-list",
        "text/plain;charset=utf-8",
        "text/plain;charset=UTF-8",
        "text/plain",
        "UTF8_STRING",
        "TEXT",
        "STRING",
        "text/markdown",
        "text/csv",
        "text/xml",
        "text/html",
        "application/rtf",
        "text/rtf",
        "application/pdf",
        "application/vnd.oasis.opendocument.text",
        "application/vnd.oasis.opendocument.spreadsheet",
        "application/vnd.oasis.opendocument.presentation",
        "application/msword",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "application/vnd.ms-excel",
        "application/vnd.ms-powerpoint",
        "application/epub+zip",
    ];
    preferred
        .into_iter()
        .find_map(|candidate| {
            offered
                .iter()
                .map(|mime| mime.trim())
                .find(|mime| mime.eq_ignore_ascii_case(candidate))
                .map(str::to_string)
        })
        .or_else(|| {
            offered
                .iter()
                .map(|mime| mime.trim())
                .find(|mime| {
                    !is_sensitive_mime_hint(mime)
                        && (mime.len() >= 5 && mime[..5].eq_ignore_ascii_case("text/")
                            || mime.len() >= 6 && mime[..6].eq_ignore_ascii_case("image/"))
                })
                .map(str::to_string)
        })
}

pub(crate) fn is_sensitive_mime_hint(mime_type: &str) -> bool {
    let mime_type = mime_type.to_ascii_lowercase();
    mime_type.contains("passwordmanagerhint")
        || mime_type.contains("password-manager-hint")
        || mime_type.contains("keepass")
        || mime_type.contains("password-manager")
        || mime_type == "application/x-secret"
        || mime_type == "application/x-clipboard-manager-secret"
}

fn is_sensitive_content(mime_type: &str, data: &[u8]) -> bool {
    if is_sensitive_mime_hint(mime_type) {
        return true;
    }
    let scan_slice = if data.len() > MAX_SENSITIVE_SCAN_BYTES {
        &data[..MAX_SENSITIVE_SCAN_BYTES]
    } else {
        data
    };
    let text = match std::str::from_utf8(scan_slice) {
        Ok(text) => text,
        Err(err) if err.error_len().is_none() && err.valid_up_to() > 0 => {
            // Truncated mid-codepoint at MAX_SENSITIVE_SCAN_BYTES.
            match std::str::from_utf8(&scan_slice[..err.valid_up_to()]) {
                Ok(text) => text,
                Err(_) => return false,
            }
        }
        Err(_) => return false,
    };
    let lowercase = text.to_ascii_lowercase();
    if lowercase.contains("-----begin") && lowercase.contains("private key")
        || [
            "ghp_",
            "github_pat_",
            "glpat-",
            "xoxb-",
            "xoxp-",
            "sk_live_",
        ]
        .iter()
        .any(|prefix| lowercase.contains(prefix))
    {
        return true;
    }
    if let Some(credentials) = lowercase.split_once("://").map(|(_, rest)| rest) {
        if let Some(authority) = credentials.split('/').next() {
            if authority
                .split_once(':')
                .is_some_and(|(_, password)| password.contains('@') && password.len() >= 10)
            {
                return true;
            }
        }
    }

    for assignment in text.lines().flat_map(|line| line.split(',')) {
        let line = assignment.trim();
        if line.starts_with("export ") {
            let Some((key, value)) = line[7..].split_once('=') else {
                continue;
            };
            if is_secret_assignment(key, value) {
                return true;
            }
            continue;
        }
        let Some(separator) = line.find(['=', ':']) else {
            continue;
        };
        if is_secret_assignment(&line[..separator], &line[separator + 1..]) {
            return true;
        }
    }
    false
}

fn is_secret_assignment(key: &str, value: &str) -> bool {
    let key = key
        .trim()
        .trim_matches(|character: char| matches!(character, '"' | '\'' | '`' | '{' | '}' | ','))
        .to_ascii_lowercase()
        .replace('-', "_");
    let key = key.rsplit('.').next().unwrap_or(&key);
    let secret_key = [
        "password",
        "passwd",
        "pwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "access_key",
        "client_secret",
        "credential",
        "authorization",
    ]
    .iter()
    .any(|name| key == *name || key.ends_with(name));
    if !secret_key {
        return false;
    }
    let value = value
        .trim()
        .trim_matches(['"', '\'', '`'])
        .trim_end_matches(',');
    let normalized = value.to_ascii_lowercase();
    let placeholder = [
        "placeholder",
        "example",
        "changeme",
        "change_me",
        "redacted",
        "null",
        "none",
        "password",
        "secret",
    ]
    .iter()
    .any(|placeholder| normalized == *placeholder)
        || normalized.starts_with("your_")
        || normalized.starts_with("your-");
    value
        .chars()
        .filter(|character| character.is_alphanumeric())
        .count()
        >= 8
        && !placeholder
}

fn run_bounded(program: &str, args: &[&str], max_bytes: usize) -> Result<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("No se pudo iniciar {program}"))?;
    let stdout = child
        .stdout
        .take()
        .context("El comando no abrió su salida estándar")?;
    let mut output = Vec::new();
    stdout
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut output)
        .with_context(|| format!("No se pudo leer la salida de {program}"))?;
    if output.len() > max_bytes {
        let _ = child.kill();
        let _ = child.wait();
        bail!("La salida de {program} excede el límite de {max_bytes} bytes");
    }
    let status = child
        .wait()
        .with_context(|| format!("No se pudo esperar a {program}"))?;
    if !status.success() {
        bail!("{program} terminó con error: {status}");
    }
    Ok(output)
}

fn send_capture(
    mime_type: &str,
    data: &[u8],
    primary_selection: bool,
    sensitive_hint: bool,
) -> Result<()> {
    let mut stream = connect_verified_unix_socket(&clipboard_socket_path()?)
        .context("El gestor de portapapeles no está disponible")?;
    serde_json::to_writer(
        &mut stream,
        &CaptureHeader {
            mime_type: mime_type.to_string(),
            size: data.len(),
            primary_selection,
            sensitive_hint,
            remote_origin: false,
        },
    )
    .context("No se pudo serializar el cambio del portapapeles")?;
    stream
        .write_all(b"\n")
        .context("No se pudo enviar el encabezado")?;
    stream
        .write_all(data)
        .context("No se pudo enviar el contenido copiado")?;
    Ok(())
}

fn read_bounded_header_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> Result<String> {
    let mut buf = Vec::with_capacity(256);
    let n = reader
        .take((max_bytes + 1) as u64)
        .read_until(b'\n', &mut buf)
        .context("No se pudo leer el encabezado del portapapeles")?;
    if n == 0 {
        bail!("Conexión IPC cerrada sin encabezado");
    }
    if buf.len() > max_bytes || !buf.ends_with(b"\n") {
        bail!("El encabezado del portapapeles excede el límite de {max_bytes} bytes");
    }
    String::from_utf8(buf).context("El encabezado del portapapeles no es UTF-8 válido")
}

#[allow(clippy::too_many_arguments)]
fn handle_capture(
    stream: UnixStream,
    manager: Option<Manager>,
    history: Arc<Mutex<ClipboardHistory>>,
    history_path: PathBuf,
    event_tx: Sender<UiEvent>,
    sync_primary_selection: Arc<AtomicBool>,
    filter_sensitive_content: Arc<AtomicBool>,
    data_control: Option<DataControlHandle>,
) -> Result<()> {
    let _ = stream.set_read_timeout(Some(CLIPBOARD_IPC_READ_TIMEOUT));
    let mut reader = BufReader::new(stream);
    let line = read_bounded_header_line(&mut reader, MAX_CLIPBOARD_HEADER_BYTES)?;
    // Comandos de la barra de menús, el Centro de Control o `--show`.
    if let Ok(command) = serde_json::from_str::<ClipboardCommand>(&line) {
        let manager = manager.context("El gestor aún no está listo")?;
        return manager.apply(command);
    }
    let header: CaptureHeader =
        serde_json::from_str(&line).context("El encabezado del portapapeles no es válido")?;
    if header.size > MAX_CLIPBOARD_BYTES || header.mime_type.len() > 256 {
        bail!("El contenido del portapapeles excede los límites permitidos");
    }
    let mut data = vec![0; header.size];
    reader
        .read_exact(&mut data)
        .context("El contenido del portapapeles llegó incompleto")?;

    process_captured_payload(
        header.mime_type,
        data,
        header.primary_selection,
        header.sensitive_hint,
        header.remote_origin,
        &history,
        &history_path,
        &event_tx,
        &sync_primary_selection,
        &filter_sensitive_content,
        data_control.as_ref(),
    )
}

fn should_publish_to_universal_clipboard(
    remote_origin: bool,
    primary_selection: bool,
    sensitive_hint: bool,
    mime_type: &str,
    data: &[u8],
) -> bool {
    if remote_origin || primary_selection || sensitive_hint {
        return false;
    }
    if data.is_empty() || data.len() > malus_de_common::graft::MAX_UNIVERSAL_CLIPBOARD_BYTES {
        return false;
    }
    let mime_lower = mime_type.trim().to_ascii_lowercase();
    if mime_lower.is_empty() || mime_lower.contains("svg") {
        return false;
    }
    !is_sensitive_content(mime_type, data)
}

#[allow(dead_code)]
fn publish_universal_clipboard_async(mime_type: String, data: Vec<u8>) {
    std::thread::spawn(move || {
        let _: Option<bool> = malus_de_common::link::call_if_running_blocking(
            "PublishUniversalClipboard",
            &(mime_type, data),
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn process_captured_payload(
    mime_type: String,
    data: Vec<u8>,
    primary_selection: bool,
    sensitive_hint: bool,
    remote_origin: bool,
    history: &Arc<Mutex<ClipboardHistory>>,
    history_path: &Path,
    event_tx: &Sender<UiEvent>,
    sync_primary_selection: &Arc<AtomicBool>,
    filter_sensitive_content: &Arc<AtomicBool>,
    data_control: Option<&DataControlHandle>,
) -> Result<()> {
    let sync_primary = sync_primary_selection.load(Ordering::Relaxed);
    if primary_selection && !sync_primary {
        return Ok(());
    }

    if remote_origin && mime_type.to_ascii_lowercase().contains("svg") {
        return Ok(());
    }

    if sensitive_hint && data.is_empty() {
        event_tx
            .send_blocking(UiEvent::SensitiveSkipped)
            .map_err(|_| anyhow::anyhow!("La interfaz del historial ya no está disponible"))?;
        return Ok(());
    }

    if filter_sensitive_content.load(Ordering::Relaxed)
        && (sensitive_hint || is_sensitive_content(&mime_type, &data))
    {
        // Nunca replicar secretos hacia PRIMARY ni guardarlos en el historial (ADR 0024, M11).
        event_tx
            .send_blocking(UiEvent::SensitiveSkipped)
            .map_err(|_| anyhow::anyhow!("La interfaz del historial ya no está disponible"))?;
        return Ok(());
    }

    let eligible_for_graft = should_publish_to_universal_clipboard(
        remote_origin,
        primary_selection,
        sensitive_hint,
        &mime_type,
        &data,
    );

    let item = history
        .lock()
        .map_err(|_| anyhow::anyhow!("El historial del portapapeles está bloqueado"))?
        .capture(mime_type, data);
    if let Some(item) = item {
        let save_result = {
            let history = history
                .lock()
                .map_err(|_| anyhow::anyhow!("El historial del portapapeles está bloqueado"))?;
            save_history(history_path, &history)
        };
        if let Err(error) = save_result {
            error!("No se pudo persistir el historial: {error:#}");
        }
        event_tx
            .send_blocking(UiEvent::Refresh)
            .map_err(|_| anyhow::anyhow!("La interfaz del historial ya no está disponible"))?;

        if remote_origin {
            // Inyección de Portapapeles Universal (Graft, ADR 0018 Fase 5):
            // se ofrece en la selección CLIPBOARD local sin re-publicar de vuelta a malus-de-link.
            mark_manager_copy(history, &item)?;
            if data_control.is_some() {
                if let Err(error) =
                    copy_to_selection(data_control, &item.mime_type, &item.data, false)
                {
                    error!("No se pudo activar el portapapeles universal recibido: {error:#}");
                }
            }
            return Ok(());
        }

        let target_selection = if sync_primary {
            Some(!primary_selection)
        } else if primary_selection {
            Some(false)
        } else {
            None
        };
        if let Some(target_primary) = target_selection {
            mark_manager_copy(history, &item)?;
            if let Err(error) =
                copy_to_selection(data_control, &item.mime_type, &item.data, target_primary)
            {
                error!("No se pudo sincronizar la selección capturada: {error:#}");
            }
        }

        #[cfg(not(test))]
        if eligible_for_graft {
            publish_universal_clipboard_async(item.mime_type.clone(), item.data.clone());
        }
        #[cfg(test)]
        let _ = eligible_for_graft;
    }
    Ok(())
}

fn mark_manager_copy(history: &Arc<Mutex<ClipboardHistory>>, item: &ClipboardItem) -> Result<()> {
    let mut state = history
        .lock()
        .map_err(|_| anyhow::anyhow!("El historial del portapapeles está bloqueado"))?;
    if let Some(index) = state
        .items
        .iter()
        .position(|existing| existing.id == item.id)
    {
        let mut recent = state
            .items
            .remove(index)
            .expect("El elemento se encontró arriba");
        recent.copied_at = unix_now();
        state.items.push_front(recent);
    }
    mark_manager_payload(&mut state, &item.mime_type, &item.data);
    Ok(())
}

fn mark_manager_payload(history: &mut ClipboardHistory, mime_type: &str, data: &[u8]) {
    history.manager_copy = Some((
        mime_type.to_string(),
        data.to_vec(),
        Instant::now() + Duration::from_secs(10),
    ));
}

/// Deja `text` en el portapapeles y pide que se pegue en la ventana activa.
fn paste_text(data_control: Option<&DataControlHandle>, text: &str) -> Result<()> {
    copy_to_selection(data_control, "text/plain;charset=utf-8", text.as_bytes(), false)?;
    malus_de_common::ipc::send_ipc_message(&malus_de_common::ipc::IpcMessage::PasteIntoFocusedWindow)
        .context("No se pudo pedir al compositor que pegue")
}

fn copy_to_selection(
    data_control: Option<&DataControlHandle>,
    mime_type: &str,
    data: &[u8],
    primary_selection: bool,
) -> Result<()> {
    if let Some(handle) = data_control {
        return handle.set_selection(mime_type, data, primary_selection);
    }
    copy_to_selection_wl_copy(mime_type, data, primary_selection)
}

fn copy_to_selection_wl_copy(mime_type: &str, data: &[u8], primary_selection: bool) -> Result<()> {
    let mut command = Command::new("wl-copy");
    if primary_selection {
        command.arg("--primary");
    }
    let mut child = command
        .args(["--type", mime_type])
        .stdin(Stdio::piped())
        .spawn()
        .context("No se pudo iniciar wl-copy; instala wl-clipboard")?;
    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        bail!("wl-copy no abrió la entrada de datos");
    };
    stdin
        .write_all(data)
        .context("No se pudo enviar el contenido a wl-copy")?;
    drop(stdin);
    let status = child.wait().context("No se pudo esperar a wl-copy")?;
    if !status.success() {
        bail!("wl-copy terminó con error: {status}");
    }
    Ok(())
}

fn start_compositor_listener(event_tx: Sender<UiEvent>) -> Result<()> {
    thread::Builder::new()
        .name("clipboard-compositor-ipc".to_string())
        .spawn(move || {
            let mut backoff_secs: u64 = 1;
            let mut warned_disconnected = false;
            loop {
                match connect_ipc_socket() {
                    Ok(stream) => {
                        backoff_secs = 1;
                        warned_disconnected = false;
                        let reader = BufReader::new(stream);
                        for line in reader.lines() {
                            let Ok(line) = line else {
                                break;
                            };
                            match serde_json::from_str::<IpcMessage>(&line) {
                                Ok(IpcMessage::ToggleClipboardHistory) => {
                                    if event_tx.send_blocking(UiEvent::ToggleWindow).is_err() {
                                        return;
                                    }
                                }
                                Ok(IpcMessage::ToggleEmojiPicker) => {
                                    if event_tx.send_blocking(UiEvent::ToggleEmoji).is_err() {
                                        return;
                                    }
                                }
                                Ok(IpcMessage::PasteText { text }) => {
                                    if event_tx.send_blocking(UiEvent::PasteText(text)).is_err() {
                                        return;
                                    }
                                }
                                Ok(IpcMessage::LanguageChanged { .. }) => {
                                    malus_de_common::i18n::reload_from_disk();
                                    let _ = event_tx.send_blocking(UiEvent::LanguageChanged);
                                    return;
                                }
                                _ => {}
                            }
                        }
                        warn!("Se desconectó el canal IPC del compositor");
                    }
                    Err(error) => {
                        if !warned_disconnected {
                            warn!("No se pudo conectar con el compositor: {error}");
                            warned_disconnected = true;
                        } else {
                            debug!("Reintento IPC del compositor fallido: {error}");
                        }
                    }
                }
                thread::sleep(Duration::from_secs(backoff_secs));
                backoff_secs = (backoff_secs * 2).min(30);
            }
        })
        .context("No se pudo iniciar el receptor de atajos")?;
    Ok(())
}

fn run_headless_event_loop(
    receiver: Receiver<UiEvent>,
    ui_child: &mut Option<Child>,
    data_control: Option<&DataControlHandle>,
) {
    while let Ok(event) = receiver.recv_blocking() {
        match event {
            UiEvent::ShowWindow => show_ui(ui_child),
            UiEvent::ToggleWindow => toggle_ui(ui_child),
            // Una segunda orden lo cierra: es una aplicación única.
            UiEvent::ToggleEmoji => match Command::new(resolve_ui_binary()).arg("--emoji").spawn() {
                Ok(mut child) => drop(thread::spawn(move || child.wait())),
                Err(err) => warn!("No se pudo abrir el selector de emojis: {err}"),
            },
            UiEvent::PasteText(text) => {
                if let Err(err) = paste_text(data_control, &text) {
                    error!("No se pudo pegar el texto: {err:#}");
                }
            }
            UiEvent::LanguageChanged => {
                malus_de_common::i18n::reload_from_disk();
                if reap_ui(ui_child) {
                    if let Some(mut child) = ui_child.take() {
                        unsafe {
                            libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
                        }
                        let _ = child.wait();
                    }
                    show_ui(ui_child);
                }
            }
            UiEvent::Refresh | UiEvent::SensitiveSkipped | UiEvent::Copied => {
                let _ = reap_ui(ui_child);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        is_sensitive_content, is_sensitive_mime_hint, load_history, mark_manager_copy,
        save_history, select_mime_type, ClipboardHistory, ClipboardSettings, MAX_HISTORY_ITEMS,
    };
    use std::{
        sync::{Arc, Mutex},
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn picks_supported_types_in_priority_order() {
        let types = "text/plain\nimage/png\ntext/uri-list\n";
        assert_eq!(select_mime_type(types).as_deref(), Some("image/png"));
    }

    #[test]
    fn supports_additional_image_and_text_mime_types() {
        assert_eq!(
            select_mime_type("image/jpeg\ntext/plain").as_deref(),
            Some("image/jpeg")
        );
        assert_eq!(
            select_mime_type("text/calendar\n").as_deref(),
            Some("text/calendar")
        );
    }

    #[test]
    fn old_settings_keep_sensitive_filter_enabled_by_default() {
        let settings: ClipboardSettings = toml::from_str("sync_primary_selection = true").unwrap();
        assert!(settings.sync_primary_selection);
        assert!(settings.filter_sensitive_content);
    }

    #[test]
    fn detects_sensitive_mime_hints_and_common_credential_text() {
        assert!(is_sensitive_mime_hint(
            "application/x-kde-passwordManagerHint"
        ));
        assert!(is_sensitive_content(
            "text/plain",
            b"password = \"correct-horse-battery-staple\""
        ));
        assert!(is_sensitive_content(
            "text/plain",
            b"-----BEGIN OPENSSH PRIVATE KEY-----"
        ));
        assert!(is_sensitive_content(
            "text/plain",
            br#"{"username":"alice","userPassword":"high-entropy-secret"}"#
        ));
        assert!(is_sensitive_content(
            "text/plain",
            b"https://alice:very-secret-pass@example.test/"
        ));
        assert!(!is_sensitive_content(
            "text/plain",
            b"Remember to update your password settings."
        ));
        assert!(!is_sensitive_content("image/png", &[0, 159, 146, 150]));
    }

    #[test]
    fn history_deduplicates_and_caps_unpinned_items() {
        let mut history = ClipboardHistory::default();
        history.capture("text/plain".to_string(), b"first".to_vec());
        history.capture("text/plain".to_string(), b"first".to_vec());
        assert_eq!(history.items.len(), 1);

        for index in 0..=MAX_HISTORY_ITEMS {
            history.capture("text/plain".to_string(), index.to_string().into_bytes());
        }
        assert_eq!(history.items.len(), MAX_HISTORY_ITEMS);
    }

    #[test]
    fn restored_item_moves_to_front_without_creating_a_copy_loop() {
        let history = Arc::new(Mutex::new(ClipboardHistory::default()));
        let first = history
            .lock()
            .unwrap()
            .capture("text/plain".to_string(), b"first".to_vec())
            .unwrap();
        history
            .lock()
            .unwrap()
            .capture("text/plain".to_string(), b"second".to_vec());

        mark_manager_copy(&history, &first).unwrap();
        let mut history = history.lock().unwrap();
        assert_eq!(history.items.front().unwrap().data, b"first");
        assert!(history
            .capture("text/plain".to_string(), b"first".to_vec())
            .is_none());
    }

    #[test]
    fn persisted_history_round_trips_items_and_pins() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "malus-de-clipboard-test-{}-{unique}",
            std::process::id()
        ));
        let path = directory.join("history.dat");
        let mut history = ClipboardHistory::default();
        let item = history
            .capture("text/plain".to_string(), b"persisted entry".to_vec())
            .unwrap();
        history.items.front_mut().unwrap().pinned = true;

        save_history(&path, &history).unwrap();
        let loaded = load_history(&path).unwrap();
        assert_eq!(loaded.items.len(), 1);
        assert_eq!(loaded.items.front().unwrap().data, item.data);
        assert!(loaded.items.front().unwrap().pinned);
        assert_eq!(loaded.next_id, item.id);

        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn data_control_pipe_helpers_enforce_bounds_and_roundtrip() {
        use crate::data_control::{expanded_offer_mimes, read_fd_bounded, write_fd_with_timeout};
        use std::{
            os::fd::{FromRawFd, OwnedFd},
            time::Duration,
        };

        let mimes = expanded_offer_mimes("text/plain");
        assert!(mimes.contains(&"text/plain".to_string()));
        assert!(mimes.contains(&"text/plain;charset=utf-8".to_string()));
        assert!(mimes.contains(&"UTF8_STRING".to_string()));
        assert_eq!(expanded_offer_mimes("image/png"), vec!["image/png"]);

        let mut fds = [0 as libc::c_int; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (rfd, wfd) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        write_fd_with_timeout(wfd, b"hello wayland clipboard", Duration::from_secs(1)).unwrap();
        let read = read_fd_bounded(rfd, 1024, Duration::from_secs(1)).unwrap();
        assert_eq!(read.as_deref(), Some(&b"hello wayland clipboard"[..]));

        // Over-limit payload returns Ok(None) instead of allocating unbounded memory.
        let mut fds2 = [0 as libc::c_int; 2];
        assert_eq!(unsafe { libc::pipe2(fds2.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let (rfd2, wfd2) =
            unsafe { (OwnedFd::from_raw_fd(fds2[0]), OwnedFd::from_raw_fd(fds2[1])) };
        write_fd_with_timeout(wfd2, &[b'a'; 64], Duration::from_secs(1)).unwrap();
        let oversized = read_fd_bounded(rfd2, 32, Duration::from_secs(1)).unwrap();
        assert!(oversized.is_none());
    }

    #[test]
    fn process_captured_payload_skips_unnecessary_manager_copy_and_handles_large_utf8() {
        use super::{process_captured_payload, UiEvent, MAX_SENSITIVE_SCAN_BYTES};
        use std::sync::atomic::AtomicBool;

        // Large UTF-8 payload with a multi-byte character straddling MAX_SENSITIVE_SCAN_BYTES.
        let mut big_utf8 = vec![b'x'; MAX_SENSITIVE_SCAN_BYTES - 1];
        big_utf8.extend_from_slice("é".as_bytes());
        big_utf8.extend_from_slice(b" trailing text");
        assert!(!is_sensitive_content("text/plain", &big_utf8));

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "malus-de-clipboard-proc-{}-{unique}",
            std::process::id()
        ));
        let path = dir.join("history.dat");
        let history = Arc::new(Mutex::new(ClipboardHistory::default()));
        let (tx, rx) = async_channel::unbounded();
        let sync_primary = Arc::new(AtomicBool::new(false));
        let filter_sensitive = Arc::new(AtomicBool::new(true));

        process_captured_payload(
            "text/plain".to_string(),
            b"normal note".to_vec(),
            false,
            false,
            false,
            &history,
            &path,
            &tx,
            &sync_primary,
            &filter_sensitive,
            None,
        )
        .unwrap();

        assert!(matches!(rx.try_recv(), Ok(UiEvent::Refresh)));
        let guard = history.lock().unwrap();
        assert_eq!(guard.items.len(), 1);
        assert!(
            guard.manager_copy.is_none(),
            "manager_copy should not be populated when sync_primary is disabled"
        );
        drop(guard);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn sensitive_payload_is_never_stored_or_synced_to_primary() {
        use super::{process_captured_payload, UiEvent};
        use std::sync::atomic::AtomicBool;

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "malus-de-clipboard-sens-{}-{unique}",
            std::process::id()
        ));
        let path = dir.join("history.dat");
        let history = Arc::new(Mutex::new(ClipboardHistory::default()));
        let (tx, rx) = async_channel::unbounded();
        let sync_primary = Arc::new(AtomicBool::new(true));
        let filter_sensitive = Arc::new(AtomicBool::new(true));

        // Incluso con sync_primary=true y data_control=None (donde intentar copiar lanzaría
        // wl-copy), un secreto marcado o detectado por heurística debe omitirse sin replicar.
        process_captured_payload(
            "text/plain".to_string(),
            b"password = \"super-secret-value\"".to_vec(),
            false,
            true,
            false,
            &history,
            &path,
            &tx,
            &sync_primary,
            &filter_sensitive,
            None,
        )
        .unwrap();

        assert!(matches!(rx.try_recv(), Ok(UiEvent::SensitiveSkipped)));
        let guard = history.lock().unwrap();
        assert!(guard.items.is_empty());
        assert!(guard.manager_copy.is_none());
        drop(guard);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn universal_clipboard_anti_loop_and_filters_work() {
        use super::{
            process_captured_payload, should_publish_to_universal_clipboard, UiEvent,
        };
        use std::sync::atomic::AtomicBool;

        assert!(should_publish_to_universal_clipboard(
            false,
            false,
            false,
            "text/plain",
            b"hola mundo"
        ));
        assert!(!should_publish_to_universal_clipboard(
            true,
            false,
            false,
            "text/plain",
            b"hola desde otro equipo"
        ));
        assert!(!should_publish_to_universal_clipboard(
            false,
            true,
            false,
            "text/plain",
            b"seleccion primaria"
        ));
        assert!(!should_publish_to_universal_clipboard(
            false,
            false,
            true,
            "text/plain",
            b"clave"
        ));
        assert!(!should_publish_to_universal_clipboard(
            false,
            false,
            false,
            "image/svg+xml",
            b"<svg/>"
        ));
        assert!(!should_publish_to_universal_clipboard(
            false,
            false,
            false,
            "text/plain",
            b"ghp_1234567890abcdef1234567890abcdef1234"
        ));

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "malus-de-clipboard-graft-{}-{unique}",
            std::process::id()
        ));
        let path = dir.join("history.dat");
        let history = Arc::new(Mutex::new(ClipboardHistory::default()));
        let (tx, rx) = async_channel::unbounded();
        let sync_primary = Arc::new(AtomicBool::new(false));
        let filter_sensitive = Arc::new(AtomicBool::new(true));

        // SVG remoto se descarta sin entrar al historial.
        process_captured_payload(
            "image/svg+xml".to_string(),
            b"<svg><script/></svg>".to_vec(),
            false,
            false,
            true,
            &history,
            &path,
            &tx,
            &sync_primary,
            &filter_sensitive,
            None,
        )
        .unwrap();
        assert!(history.lock().unwrap().items.is_empty());

        // Texto remoto normal entra al historial y marca manager_copy para cortar bucles.
        process_captured_payload(
            "text/plain".to_string(),
            b"copiado en equipo A".to_vec(),
            false,
            false,
            true,
            &history,
            &path,
            &tx,
            &sync_primary,
            &filter_sensitive,
            None,
        )
        .unwrap();
        assert!(matches!(rx.try_recv(), Ok(UiEvent::Refresh)));
        let guard = history.lock().unwrap();
        assert_eq!(guard.items.len(), 1);
        assert!(guard.manager_copy.is_some());
        drop(guard);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn svg_is_not_auto_selected_over_text_and_oversized_ipc_header_is_rejected() {
        use super::{read_bounded_header_line, MAX_CLIPBOARD_HEADER_BYTES};
        use std::io::Cursor;

        // image/svg+xml ya no se captura como imagen automática (ADR 0024, M8).
        assert_eq!(
            select_mime_type("image/svg+xml\ntext/plain\n").as_deref(),
            Some("text/plain")
        );

        let mut ok_reader = Cursor::new(b"{\"command\":\"show\"}\n".to_vec());
        assert_eq!(
            read_bounded_header_line(&mut ok_reader, MAX_CLIPBOARD_HEADER_BYTES).unwrap(),
            "{\"command\":\"show\"}\n"
        );

        let mut huge = vec![b'a'; MAX_CLIPBOARD_HEADER_BYTES + 32];
        huge.push(b'\n');
        let mut huge_reader = Cursor::new(huge);
        assert!(read_bounded_header_line(&mut huge_reader, MAX_CLIPBOARD_HEADER_BYTES).is_err());
    }
}

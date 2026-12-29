//! Ventana bajo demanda del historial del portapapeles de Malus DE (ADR 0026).
//!
//! Se lanza desde el demonio headless `malus-de-clipboard` (o desde el Dock/lanzador)
//! únicamente cuando el usuario abre el historial y sale por completo al cerrarse,
//! liberando toda la memoria de GTK4, Libadwaita y miniaturas de imágenes.

mod emoji;
mod shelf_page;
mod window;

use anyhow::Result;
use gtk4::prelude::*;
use gtk4::{gio, glib, Application};
use malus_de_common::clipboard::{ClipboardCommand, ClipKind};
use malus_de_common::logging::init_logging;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::rc::Rc;
use tracing::warn;

const MAX_HISTORY_ITEMS: usize = 50;
const MAX_CLIPBOARD_BYTES: usize = 10 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct ClipboardItem {
    pub id: u64,
    pub mime_type: String,
    pub data: Vec<u8>,
    pub pinned: bool,
}

#[derive(Deserialize)]
struct PersistedItem {
    id: u64,
    mime_type: String,
    pinned: bool,
    size: usize,
}

#[derive(Deserialize)]
struct PersistedHistory {
    items: Vec<PersistedItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ClipboardSettings {
    #[serde(default)]
    pub sync_primary_selection: bool,
    #[serde(default = "default_true")]
    pub filter_sensitive_content: bool,
}

fn default_true() -> bool {
    true
}

impl Default for ClipboardSettings {
    fn default() -> Self {
        Self {
            sync_primary_selection: false,
            filter_sensitive_content: true,
        }
    }
}

fn settings_path() -> Option<PathBuf> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    let dir = if config_home.file_name().is_some_and(|n| n == "malus-de") {
        config_home
    } else {
        config_home.join("malus-de")
    };
    Some(dir.join("clipboard.toml"))
}

pub(crate) fn load_settings() -> ClipboardSettings {
    settings_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|raw| toml::from_str(&raw).ok())
        .unwrap_or_default()
}

pub(crate) fn load_full_history() -> Vec<ClipboardItem> {
    let Some(path) = malus_de_common::clipboard::history_path() else {
        return Vec::new();
    };
    let Ok(file) = fs::File::open(&path) else {
        return Vec::new();
    };
    let mut reader = BufReader::new(file);
    let mut header = String::new();
    if reader.read_line(&mut header).unwrap_or(0) == 0 {
        return Vec::new();
    }
    let Ok(persisted) = serde_json::from_str::<PersistedHistory>(&header) else {
        return Vec::new();
    };
    let mut items = Vec::with_capacity(persisted.items.len().min(MAX_HISTORY_ITEMS));
    for meta in persisted.items.into_iter().take(MAX_HISTORY_ITEMS) {
        if meta.size > MAX_CLIPBOARD_BYTES {
            break;
        }
        let mut data = vec![0u8; meta.size];
        if reader.read_exact(&mut data).is_err() {
            break;
        }
        items.push(ClipboardItem {
            id: meta.id,
            mime_type: meta.mime_type,
            data,
            pinned: meta.pinned,
        });
    }
    items
}

#[derive(Clone)]
pub(crate) struct ClipboardClient;

impl ClipboardClient {
    pub fn restore(&self, id: u64) -> Result<()> {
        malus_de_common::clipboard::send(&ClipboardCommand::Restore { id })
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    pub fn toggle_pin(&self, id: u64) -> Result<()> {
        malus_de_common::clipboard::send(&ClipboardCommand::TogglePin { id })
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    pub fn remove(&self, id: u64) -> Result<()> {
        malus_de_common::clipboard::send(&ClipboardCommand::Remove { id })
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    pub fn clear(&self) -> Result<()> {
        malus_de_common::clipboard::send(&ClipboardCommand::Clear)
            .map_err(|e| anyhow::anyhow!("{e}"))
    }

    pub fn update_settings(&self, settings: &ClipboardSettings) -> Result<()> {
        malus_de_common::clipboard::send(&ClipboardCommand::SetSettings {
            sync_primary_selection: settings.sync_primary_selection,
            filter_sensitive_content: settings.filter_sensitive_content,
        })
        .map_err(|e| anyhow::anyhow!("{e}"))
    }
}

#[allow(dead_code)]
fn _keep_clipkind(_: ClipKind) {}

fn main() {
    init_logging("malus_de_clipboard_ui");
    let _ = malus_de_common::i18n::init();
    if std::env::args().any(|arg| arg == "--shelf") {
        // Lo saca el shell: aquí no hay que abrir nada.
        if let Err(err) = malus_de_common::ipc::send_ipc_message(&malus_de_common::ipc::IpcMessage::ToggleShelf) {
            warn!("No se pudo sacar el estante: {err}");
        }
        return;
    }
    if std::env::args().any(|arg| arg == "--emoji") {
        emoji::run();
        return;
    }

    // Aplicación única (`dev.malus.Clipboard`): si ya está abierta, volver a lanzarla la trae al frente.
    let app = Application::builder()
        .application_id(window::APP_ID)
        .flags(gio::ApplicationFlags::FLAGS_NONE)
        .build();

    let win_slot: Rc<RefCell<Option<window::HistoryWindow>>> = Rc::new(RefCell::new(None));
    let monitor_slot: Rc<RefCell<Option<gio::FileMonitor>>> = Rc::new(RefCell::new(None));

    app.connect_activate(move |application| {
        if let Some(existing) = win_slot.borrow().as_ref() {
            existing.show();
            return;
        }
        if let Err(err) = libadwaita::init() {
            warn!("No se pudo iniciar libadwaita: {err}");
        }
        gtk4::Window::set_default_icon_name(window::APP_ID);

        let win = window::HistoryWindow::new(application, ClipboardClient);
        win.show();

        // Vigilar clipboard-history.dat para refrescar en vivo mientras la ventana esté abierta.
        if let Some(path) = malus_de_common::clipboard::history_path() {
            let file = gio::File::for_path(&path);
            if let Ok(mon) = file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
                let win_ref = win.clone();
                mon.connect_changed(move |_, _, _, ev| {
                    if matches!(
                        ev,
                        gio::FileMonitorEvent::Changed
                            | gio::FileMonitorEvent::ChangesDoneHint
                            | gio::FileMonitorEvent::Created
                            | gio::FileMonitorEvent::MovedIn
                    ) {
                        win_ref.refresh();
                    }
                });
                *monitor_slot.borrow_mut() = Some(mon);
            }
        }

        // SIGTERM (enviado por el demonio en --toggle) cierra limpiamente el proceso.
        let app_sig = application.clone();
        glib::unix_signal_add_local(libc::SIGTERM, move || {
            app_sig.quit();
            glib::ControlFlow::Break
        });

        *win_slot.borrow_mut() = Some(win);
    });

    app.run_with_args::<&str>(&[]);
}

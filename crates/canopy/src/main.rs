use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_common::logging::init_logging;
use tracing::info;

pub mod calculator;
pub mod indexer;

fn main() {
    init_logging("malus_de_canopy");
    let _ = malus_de_common::i18n::init();
    let apps = std::env::args().skip(1).any(|arg| arg == "--apps");
    let message = if apps { IpcMessage::ToggleCanopyApps } else { IpcMessage::ToggleCanopy };
    info!("Alternando Canopy nativo del compositor vía IPC: {message:?}");
    if let Err(error) = IpcClient::send_command(message) {
        tracing::error!("No se pudo avisar al compositor para abrir Canopy: {error}");
    }
}

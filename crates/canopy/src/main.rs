use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_common::logging::init_logging;
use tracing::info;

pub mod calculator;
pub mod indexer;

fn main() {
    init_logging("malus_de_canopy");
    let _ = malus_de_common::i18n::init();
    info!("Alternando Canopy nativo del compositor vía IPC...");
    if let Err(error) = IpcClient::send_command(IpcMessage::ToggleCanopy) {
        tracing::error!("No se pudo enviar ToggleCanopy al compositor: {error}");
    }
}

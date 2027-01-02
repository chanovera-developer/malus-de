use malus_de_common::config::{set_global_and_outputs_brightness, DisplaysConfig, SOFTWARE_BRIGHTNESS_MIN};
use malus_de_common::night_shift::NightShiftConfig;

/// Brillo de la pantalla y Night Shift
pub struct BrightnessService;

impl BrightnessService {
    /// Mínimo y valor actual del panel activo. Al desconectar la integrada vuelve
    /// a usarse el intervalo del compositor para el escritorio externo.
    pub async fn get_brightness() -> (f64, f64) {
        let (sender, receiver) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let cfg = DisplaysConfig::load();
            let _ = sender.send_blocking((cfg.brightness_min_pct(), cfg.current_brightness_pct()));
        });
        receiver.recv().await.unwrap_or((SOFTWARE_BRIGHTNESS_MIN, 80.0))
    }

    pub fn set_brightness(pct: f64) {
        set_global_and_outputs_brightness(pct);
        let _ = malus_de_common::ipc::IpcClient::send_command(
            malus_de_common::ipc::IpcMessage::ReloadDisplayBrightness,
        );
    }

    /// Enciende o apaga Night Shift; lo aplica el compositor.
    pub fn set_night_shift(enabled: bool) {
        let mut cfg = NightShiftConfig::load();
        cfg.set_active(enabled);
        if let Err(err) = cfg.save() {
            tracing::error!("No se pudo guardar Night Shift: {err}");
        }
        let _ = malus_de_common::ipc::IpcClient::send_command(
            malus_de_common::ipc::IpcMessage::ReloadDisplayBrightness,
        );
    }
}

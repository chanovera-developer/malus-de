use malus_de_common::config::DisplaysConfig;
use malus_de_common::night_shift::NightShiftConfig;

/// Brillo de la pantalla y Night Shift
pub struct BrightnessService;

impl BrightnessService {
    /// Obtiene de forma asíncrona el nivel de brillo de pantalla actual (5.0 a 100.0)
    pub async fn get_brightness() -> f64 {
        let (sender, receiver) = async_channel::bounded::<f64>(1);
        std::thread::spawn(move || {
            // 1. Intentar leer desde /sys/class/backlight (laptops o paneles con controlador sysfs)
            if let Ok(entries) = std::fs::read_dir("/sys/class/backlight") {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let cur_path = path.join("brightness");
                    let max_path = path.join("max_brightness");
                    if cur_path.exists() && max_path.exists() {
                        if let (Ok(cur_str), Ok(max_str)) = (
                            std::fs::read_to_string(&cur_path),
                            std::fs::read_to_string(&max_path),
                        ) {
                            if let (Ok(cur), Ok(max)) =
                                (cur_str.trim().parse::<f64>(), max_str.trim().parse::<f64>())
                            {
                                if max > 0.0 {
                                    let pct = (cur / max * 100.0).clamp(5.0, 100.0);
                                    let _ = sender.send_blocking(pct);
                                    return;
                                }
                            }
                        }
                    }
                }
            }

            // 2. Fallback persistente: cargar desde DisplaysConfig (~/.config/malus-de/monitors.toml)
            let cfg = DisplaysConfig::load();
            let _ = sender.send_blocking(cfg.brightness.clamp(5.0, 100.0));
        });

        receiver.recv().await.unwrap_or(80.0)
    }

    /// Establece el nivel de brillo de pantalla (5.0 a 100.0)
    pub fn set_brightness(pct: f64) {
        let clamped = pct.clamp(5.0, 100.0);

        // 1. Guardar en DisplaysConfig y notificar al compositor (brillo hardware o software)
        let mut cfg = DisplaysConfig::load();
        cfg.brightness = clamped;
        for out in &mut cfg.outputs {
            out.brightness = clamped;
        }
        let _ = cfg.save();
        let _ = malus_de_common::ipc::IpcClient::send_command(
            malus_de_common::ipc::IpcMessage::ReloadDisplayBrightness,
        );

        // 2. Intentar escribir en /sys/class/backlight, systemd-logind SetBrightness o brightnessctl
        std::thread::spawn(move || {
            malus_de_common::config::apply_hardware_backlight_pct(clamped);
        });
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

//! Retroiluminación del teclado (`/sys/class/leds/*kbd_backlight`). Escribir ahí es solo de root:
//! el cambio lo hace logind para la sesión activa.

use std::path::PathBuf;

/// `None` si el equipo no tiene teclado retroiluminado.
pub fn device() -> Option<PathBuf> {
    std::fs::read_dir("/sys/class/leds")
        .ok()?
        .flatten()
        .find(|led| led.file_name().to_string_lossy().contains("kbd_backlight"))
        .map(|led| led.path())
}

fn read(name: &str) -> Option<f64> {
    std::fs::read_to_string(device()?.join(name)).ok()?.trim().parse().ok()
}

/// Porcentaje, de 0 a 100.
pub fn level() -> f64 {
    let (now, max) = (read("brightness").unwrap_or(0.0), read("max_brightness").unwrap_or(1.0));
    (now / max.max(1.0) * 100.0).clamp(0.0, 100.0)
}

pub fn set_level(percent: f64) {
    let (Some(device), Some(max)) = (device(), read("max_brightness")) else {
        return;
    };
    let value = (percent.clamp(0.0, 100.0) / 100.0 * max).round() as u32;
    let Some(name) = device.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return;
    };
    glib::MainContext::default().spawn_local(async move {
        let set = async {
            malus_de_common::dbus::system()
                .await?
                .call_method(
                    Some("org.freedesktop.login1"),
                    "/org/freedesktop/login1/session/auto",
                    Some("org.freedesktop.login1.Session"),
                    "SetBrightness",
                    &("leds", name.as_str(), value),
                )
                .await
        };
        if let Err(err) = set.await {
            tracing::warn!("No se pudo cambiar el brillo del teclado: {err}");
        }
    });
}

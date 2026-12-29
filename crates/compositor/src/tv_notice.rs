//! Al conectar una televisión por primera vez, un aviso para elegir si amplía o duplica el
//! escritorio.

use std::process::{Command, Stdio};
use std::time::Duration;

use malus_de_common::config::DisplaysConfig;
use malus_de_common::edid::Edid;
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{IpcClient, IpcMessage};

/// Al arrancar, el centro de notificaciones aún no está: se le espera.
const TRIES: u32 = 10;

pub fn ask(connector: String) {
    std::thread::spawn(move || {
        let name = Edid::of_connector(&connector).and_then(|edid| edid.name).unwrap_or_else(|| connector.clone());
        for _ in 0..TRIES {
            let answer = Command::new("notify-send")
                .args(["-a", "Malus DE", "-i", "video-display", "-t", "0"])
                .args(["--action", &format!("mirror={}", t("compositor.tv.mirror"))])
                .args(["--action", &format!("extend={}", t("compositor.tv.extend"))])
                .args(["--", &tf("compositor.tv.title", &[("name", &name)]), t("compositor.tv.body")])
                .stderr(Stdio::null())
                .output();
            match answer {
                Ok(out) if out.status.success() => {
                    if String::from_utf8_lossy(&out.stdout).trim() == "mirror" {
                        mirror(&connector);
                    }
                    return;
                }
                _ => std::thread::sleep(Duration::from_secs(3)),
            }
        }
    });
}

fn mirror(connector: &str) {
    let mut cfg = DisplaysConfig::load();
    let own = cfg.outputs.iter().position(|o| o.connector == connector);
    let main = cfg.outputs.iter().position(|o| o.primary);
    let (Some(own), Some(main)) = (own, main) else { return };
    cfg.set_mirror(own, Some(main));
    if let Err(err) = cfg.save() {
        tracing::warn!("No se pudo guardar que {connector} duplica a la principal: {err}");
        return;
    }
    let _ = IpcClient::send_command(IpcMessage::ReloadDisplaysConfig);
}

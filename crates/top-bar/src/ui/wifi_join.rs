//! Unirse a una red Wi-Fi desde la barra o el Centro de Control.

use crate::services::network::WifiApInfo;
use gtk4::{gio, glib};
use malus_de_common::i18n::{t, tf};
use malus_de_common::wifi::{join, JoinError};
use malus_de_dialogs::wifi::ask;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

/// Se une a `net`. Si hace falta la contraseña, cierra el panel con `hide` y la pide. `after` se llama
/// al terminar, haya entrado o no.
pub fn connect(net: &WifiApInfo, hide: impl Fn() + 'static, after: impl Fn() + 'static) {
    let ssid = net.ssid.clone();
    let after = Rc::new(after);
    if net.is_encrypted && !net.known {
        hide();
        ask(&ssid, None, move || after());
        return;
    }
    glib::spawn_future_local(async move {
        let target = ssid.clone();
        let result = gio::spawn_blocking(move || join(&target, None, false, &AtomicBool::new(false))).await;
        match result {
            Ok(Err(why)) if why.asks_password() => {
                hide();
                let after = after.clone();
                ask(&ssid, Some(&why), move || after());
            }
            Ok(Err(why)) => notify_failure(&ssid, &why),
            Ok(Ok(())) | Err(_) => {}
        }
        after();
    });
}

fn notify_failure(ssid: &str, why: &JoinError) {
    tracing::warn!("Wi-Fi: no se pudo entrar en la red: {why:?}");
    let _ = Command::new("notify-send")
        .args(["--app-name", t("tray.wifi"), "--icon", "network-wireless-offline-symbolic"])
        .args(["--", &tf("dialogs.wifi_not_joined", &[("ssid", ssid)]), &why.message()])
        .spawn()
        .map(|mut child| std::thread::spawn(move || child.wait()));
}

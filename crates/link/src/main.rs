use anyhow::Result;
use malus_de_common::graft::GraftActivity;
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{connect_ipc_socket, IpcMessage};
use malus_de_common::logging::init_logging;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::{info, warn};
use zbus::interface;

mod airdrop;
mod firewall;
mod graft;
mod graft_pairing;
mod kdeconnect;
mod localsend;
mod on_demand;
mod phone_camera;
mod phone_mirror;
mod protocol;
mod spatial;

use airdrop::{
    scan_airdrop_peers, send_airdrop_file, send_airdrop_url, set_airdrop_mode, AirDropEngine,
    AirDropMode, AirDropPeer,
};
use kdeconnect::KdeConnectEngine;
use localsend::{LocalSendEngine, LOCALSEND_PEER_PREFIX};
use malus_de_common::phone::{PhoneCameraFacing, PhoneContinuityPrefs};
use on_demand::{Launch, Sending};
use phone_camera::PhoneCameraManager;
use phone_mirror::PhoneMirrorManager;
use spatial::SpatialManager;

#[derive(Clone)]
pub struct LinkServer {
    pub airdrop: Arc<Mutex<AirDropEngine>>,
    pub localsend: Arc<LocalSendEngine>,
    pub spatial: Arc<SpatialManager>,
    pub phone_mirror: Arc<PhoneMirrorManager>,
    pub phone_camera: Arc<PhoneCameraManager>,
    pub kdeconnect: Arc<KdeConnectEngine>,
    pub awdl_enabled: Arc<AtomicBool>,
    #[allow(dead_code)]
    pub is_running: Arc<AtomicBool>,
}

impl LinkServer {
    /// Si tiene que seguir en marcha aunque nadie lo use.
    fn needs_to_run(&self) -> bool {
        Sending::any()
            || self.awdl_enabled.load(Ordering::SeqCst)
            || self.localsend.needs_to_run()
            || self.kdeconnect.needs_to_run()
            || self.spatial.is_active()
            || self.phone_mirror.is_busy()
            || self.phone_camera.active_serial().is_some()
    }
}

/// No se recibe ningún archivo: en modo hermético o con PollenDrop bloqueado en Tiempo en pantalla.
fn nothing_gets_in() -> bool {
    malus_de_common::privacy::lockdown() || malus_de_common::screen_time::restrictions().no_sharing
}

/// Con PollenDrop bloqueado en Tiempo en pantalla tampoco se envía nada.
fn sending_refused() -> Option<String> {
    malus_de_common::screen_time::restrictions().no_sharing.then(|| t("screen_time.restricted_sharing").to_string())
}

/// En modo hermético no se añade ningún dispositivo; los que ya estaban siguen.
fn pairing_refused() -> Option<String> {
    malus_de_common::privacy::lockdown().then(|| t("link.err_lockdown").to_string())
}

#[interface(name = "org.malus_de.Link")]
impl LinkServer {
    #[zbus(name = "GetAirDropMode")]
    async fn get_airdrop_mode(&self) -> String {
        if self.awdl_enabled.load(Ordering::SeqCst) {
            let mut st = self.airdrop.lock().unwrap();
            st.refresh_expiration_if_needed();
        }
        self.localsend.mode().as_str().to_string()
    }

    #[zbus(name = "SetAirDropMode")]
    async fn set_airdrop_mode(&self, mode: String) -> bool {
        let parsed = AirDropMode::from_str(&mode);
        // 1. Siempre aplicar en LocalSend (Wi-Fi/LAN sin cortar nunca la conexión)
        self.localsend.set_mode(parsed);
        if parsed != AirDropMode::Off {
            firewall::check_when_receiving(Arc::clone(&self.localsend));
        }

        // 2. Solo tocar el radio AWDL/owly si el usuario activó compatibilidad Apple AirDrop
        let use_awdl = self.awdl_enabled.load(Ordering::SeqCst);
        let engine = Arc::clone(&self.airdrop);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let ok = if use_awdl {
                set_airdrop_mode(&engine, parsed)
            } else {
                let st = engine.lock().unwrap();
                if st.radio_state != "off" || st.mode != AirDropMode::Off {
                    drop(st);
                    let _ = set_airdrop_mode(&engine, AirDropMode::Off);
                }
                true
            };
            let _ = tx.send_blocking(ok);
        });
        rx.recv().await.unwrap_or(true)
    }

    #[zbus(name = "GetAwdlEnabled")]
    async fn get_awdl_enabled(&self) -> bool {
        self.awdl_enabled.load(Ordering::SeqCst)
    }

    #[zbus(name = "SetAwdlEnabled")]
    async fn set_awdl_enabled(&self, enabled: bool) -> bool {
        let prev = self.awdl_enabled.swap(enabled, Ordering::SeqCst);
        let current_mode = self.localsend.mode();
        let engine = Arc::clone(&self.airdrop);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let ok = if enabled {
                if current_mode == AirDropMode::Everyone {
                    set_airdrop_mode(&engine, AirDropMode::Everyone)
                } else {
                    true
                }
            } else if prev {
                set_airdrop_mode(&engine, AirDropMode::Off)
            } else {
                true
            };
            let _ = tx.send_blocking(ok);
        });
        rx.recv().await.unwrap_or(true)
    }

    #[zbus(name = "GetAirDropRemainingSeconds")]
    async fn get_airdrop_remaining_seconds(&self) -> u32 {
        if !self.awdl_enabled.load(Ordering::SeqCst) {
            return 0;
        }
        let mut st = self.airdrop.lock().unwrap();
        st.refresh_expiration_if_needed();
        st.remaining_seconds()
    }

    #[zbus(name = "GetAirDropStatusJson")]
    async fn get_airdrop_status_json(&self) -> String {
        let engine = Arc::clone(&self.airdrop);
        let ls = Arc::clone(&self.localsend);
        let awdl_on = self.awdl_enabled.load(Ordering::SeqCst);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let ls_mode = ls.mode();
            let ls_peers = ls.peers();
            let ls_received = ls.last_received_files();

            let mut snapshot = {
                let mut st = engine.lock().unwrap();
                st.status_snapshot(false)
            };

            // Unificar estado: LocalSend es el motor principal (Wi-Fi intacto)
            snapshot.mode = ls_mode.as_str().to_string();
            if !awdl_on {
                snapshot.hardware_ready = true;
                snapshot.remaining_seconds = 0;
                snapshot.last_error = ls.last_error();
                snapshot.radio_state = match ls_mode {
                    AirDropMode::Off => "localsend_off".to_string(),
                    AirDropMode::ContactsOnly => "localsend_contacts".to_string(),
                    AirDropMode::Everyone => "localsend_active".to_string(),
                };
            }

            // Combinar pares LocalSend primero + pares AWDL
            let mut merged_peers: Vec<AirDropPeer> = ls_peers
                .into_iter()
                .map(|p| AirDropPeer {
                    id: p.id.clone(),
                    name: p.alias.clone(),
                    model: p.device_model.clone(),
                    address: p.display_subtitle(),
                    via_discover: true,
                })
                .collect();
            if awdl_on {
                merged_peers.extend(snapshot.peers.into_iter());
            }
            snapshot.peers = merged_peers;

            let mut merged_received = ls_received;
            merged_received.extend(snapshot.last_received_files.into_iter());
            merged_received.truncate(16);
            snapshot.last_received_files = merged_received;

            let mut val = serde_json::to_value(&snapshot).unwrap_or_else(|_| serde_json::json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert("localsend_active".to_string(), serde_json::json!(ls.is_running()));
                obj.insert("localsend_port".to_string(), serde_json::json!(ls.port()));
                obj.insert("localsend_protocol".to_string(), serde_json::json!(ls.protocol()));
                obj.insert("awdl_enabled".to_string(), serde_json::json!(awdl_on));
            }
            let json = serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string());
            let _ = tx.send_blocking(json);
        });
        rx.recv().await.unwrap_or_else(|_| "{}".to_string())
    }

    #[zbus(name = "ScanAirDropPeers")]
    async fn scan_airdrop_peers(&self, seconds: u32) -> Vec<(String, String, String)> {
        let engine = Arc::clone(&self.airdrop);
        let ls = Arc::clone(&self.localsend);
        let awdl_on = self.awdl_enabled.load(Ordering::SeqCst);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let mut list: Vec<(String, String, String)> = ls
                .scan_peers(seconds)
                .into_iter()
                .map(|p| {
                    let sub = p.display_subtitle();
                    (p.id, p.alias, sub)
                })
                .collect();
            if awdl_on {
                if let Ok(awdl_peers) = scan_airdrop_peers(&engine, seconds) {
                    for p in awdl_peers {
                        list.push((p.id, p.name, p.address));
                    }
                }
            }
            let _ = tx.send_blocking(list);
        });
        rx.recv().await.unwrap_or_default()
    }

    #[zbus(name = "SendAirDropFile")]
    async fn send_airdrop_file(&self, target: String, path: String) -> (bool, String) {
        if let Some(why) = sending_refused() {
            return (false, why);
        }
        let engine = Arc::clone(&self.airdrop);
        let ls = Arc::clone(&self.localsend);
        let awdl_on = self.awdl_enabled.load(Ordering::SeqCst);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _sending = Sending::start();
            let use_localsend = target.starts_with(LOCALSEND_PEER_PREFIX)
                || ls.has_peer(&target)
                || ((target.trim().is_empty() || target.trim() == "auto") && !ls.peers().is_empty())
                || !awdl_on;
            let result = if use_localsend {
                match ls.send_file(&target, &path) {
                    Ok(msg) => (true, msg),
                    Err(err) => (false, err),
                }
            } else {
                match send_airdrop_file(&engine, &target, &path) {
                    Ok(msg) => (true, msg),
                    Err(err) => (false, err),
                }
            };
            let _ = tx.send_blocking(result);
        });
        rx.recv()
            .await
            .unwrap_or_else(|_| (false, t("link.internal_channel_closed").to_string()))
    }

    #[zbus(name = "SendAirDropUrl")]
    async fn send_airdrop_url(&self, target: String, url: String) -> (bool, String) {
        if let Some(why) = sending_refused() {
            return (false, why);
        }
        let engine = Arc::clone(&self.airdrop);
        let ls = Arc::clone(&self.localsend);
        let awdl_on = self.awdl_enabled.load(Ordering::SeqCst);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _sending = Sending::start();
            let use_localsend = target.starts_with(LOCALSEND_PEER_PREFIX)
                || ls.has_peer(&target)
                || ((target.trim().is_empty() || target.trim() == "auto") && !ls.peers().is_empty())
                || !awdl_on;
            let result = if use_localsend {
                match ls.send_text_or_url(&target, &url) {
                    Ok(msg) => (true, msg),
                    Err(err) => (false, err),
                }
            } else {
                match send_airdrop_url(&engine, &target, &url) {
                    Ok(msg) => (true, msg),
                    Err(err) => (false, err),
                }
            };
            let _ = tx.send_blocking(result);
        });
        rx.recv()
            .await
            .unwrap_or_else(|_| (false, t("link.internal_channel_closed").to_string()))
    }

    /// Contactos de «Sólo contactos» como lista JSON de `LinkContact`, por nombre.
    #[zbus(name = "GetContactsJson")]
    async fn get_contacts_json(&self) -> String {
        serde_json::to_string(&self.localsend.contacts()).unwrap_or_else(|_| "[]".to_string())
    }

    /// Quita el contacto con esa huella; `false` si no estaba.
    #[zbus(name = "RemoveContact")]
    async fn remove_contact(&self, fingerprint: String) -> bool {
        self.localsend.remove_contact(&fingerprint)
    }

    #[zbus(name = "SimulateAirDropReceive")]
    async fn simulate_airdrop_receive(&self, sender_name: String, file_name: String) -> bool {
        info!(
            "📲 [Link] Notificación de prueba '{}' desde '{}'...",
            file_name, sender_name
        );
        let summary = tf("link.simulate_summary", &[("sender", &sender_name)]);
        let body = tf("link.simulate_body", &[("file", &file_name)]);
        airdrop::notify_airdrop(&summary, &body);
        true
    }

    async fn get_connected_devices(&self) -> Vec<(String, String, u32)> {
        let mut out: Vec<(String, String, u32)> = self
            .localsend
            .peers()
            .into_iter()
            .map(|p| {
                let display = if p.device_model.is_empty() {
                    format!("{} (LocalSend)", p.alias)
                } else {
                    format!("{} ({})", p.alias, p.device_model)
                };
                (p.id, display, 0)
            })
            .collect();

        if self.awdl_enabled.load(Ordering::SeqCst) {
            let mut st = self.airdrop.lock().unwrap();
            st.refresh_expiration_if_needed();
            for p in &st.discovered_peers {
                let display = if p.model.is_empty() {
                    p.name.clone()
                } else {
                    format!("{} ({})", p.name, p.model)
                };
                out.push((p.id.clone(), display, 0));
            }
        }
        for (id, name, bat) in self.kdeconnect.paired_connected_devices() {
            out.push((id, format!("{name} (Android)"), bat));
        }
        out
    }

    async fn ring_device(&self, device_id: String) {
        let kdc = Arc::clone(&self.kdeconnect);
        std::thread::spawn(move || {
            if let Err(err) = kdc.ring_device(&device_id) {
                warn!("⚠️ [KDE Connect] RingDevice('{}') falló: {}", device_id, err);
            }
        });
    }

    async fn share_file(&self, device_id: String, path: String) {
        let ls = Arc::clone(&self.localsend);
        let engine = Arc::clone(&self.airdrop);
        let kdc = Arc::clone(&self.kdeconnect);
        let awdl_on = self.awdl_enabled.load(Ordering::SeqCst);
        std::thread::spawn(move || {
            let _sending = Sending::start();
            if !device_id.starts_with(LOCALSEND_PEER_PREFIX)
                && !ls.has_peer(&device_id)
                && !kdc.paired_connected_devices().is_empty()
            {
                if let Err(err) = kdc.share_file(&device_id, &path) {
                    warn!("⚠️ [KDE Connect] ShareFile('{}', '{}') falló: {}", device_id, path, err);
                }
                return;
            }
            let use_localsend = device_id.starts_with(LOCALSEND_PEER_PREFIX)
                || ls.has_peer(&device_id)
                || ((device_id.trim().is_empty() || device_id.trim() == "auto")
                    && !ls.peers().is_empty())
                || !awdl_on;
            if use_localsend {
                if let Err(err) = ls.send_file(&device_id, &path) {
                    warn!(
                        "⚠️ [LocalSend] Fallo en ShareFile('{}', '{}'): {}",
                        device_id, path, err
                    );
                }
            } else if let Err(err) = send_airdrop_file(&engine, &device_id, &path) {
                warn!(
                    "⚠️ [AirDrop] Fallo en ShareFile('{}', '{}'): {}",
                    device_id, path, err
                );
            }
        });
    }

    async fn sync_clipboard(&self, content: String) {
        let ls = Arc::clone(&self.localsend);
        let kdc = Arc::clone(&self.kdeconnect);
        std::thread::spawn(move || {
            kdc.publish_clipboard(&content);
            let _ = ls.publish_universal_clipboard("text/plain".to_string(), content.into_bytes());
        });
    }

    // =====================================================================
    // Graft (ADR 0018, Fases 1–5): emparejamiento, «Mis equipos», actividad y portapapeles
    // =====================================================================

    #[zbus(name = "StartPairing")]
    async fn start_pairing(&self) -> (String, u32) {
        if malus_de_common::privacy::lockdown() {
            return (String::new(), 0);
        }
        self.localsend.start_pairing()
    }

    #[zbus(name = "CancelPairing")]
    async fn cancel_pairing(&self) -> bool {
        self.localsend.cancel_pairing()
    }

    #[zbus(name = "JoinPairing")]
    async fn join_pairing(&self, target: String, code: String) -> (bool, String) {
        if let Some(refusal) = pairing_refused() {
            return (false, refusal);
        }
        let ls = Arc::clone(&self.localsend);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let res = match ls.join_pairing(&target, &code) {
                Ok(dev) => (true, dev.alias),
                Err(err) => (false, err),
            };
            let _ = tx.send_blocking(res);
        });
        rx.recv()
            .await
            .unwrap_or_else(|_| (false, t("link.internal_channel_closed").to_string()))
    }

    #[zbus(name = "ListMyDevicesJson")]
    async fn list_my_devices_json(&self) -> String {
        serde_json::to_string(&self.localsend.my_devices()).unwrap_or_else(|_| "[]".to_string())
    }

    #[zbus(name = "RemoveMyDevice")]
    async fn remove_my_device(&self, fingerprint: String) -> bool {
        self.localsend.remove_my_device(&fingerprint)
    }

    #[zbus(name = "GetGraftEnabled")]
    async fn get_graft_enabled(&self) -> bool {
        self.localsend.graft_enabled()
    }

    #[zbus(name = "SetGraftEnabled")]
    async fn set_graft_enabled(&self, enabled: bool) -> bool {
        self.localsend.set_graft_enabled(enabled);
        true
    }

    #[zbus(name = "GetUniversalClipboardEnabled")]
    async fn get_universal_clipboard_enabled(&self) -> bool {
        self.localsend.universal_clipboard_enabled()
    }

    #[zbus(name = "SetUniversalClipboardEnabled")]
    async fn set_universal_clipboard_enabled(&self, enabled: bool) -> bool {
        self.localsend.set_universal_clipboard_enabled(enabled);
        true
    }

    #[zbus(name = "PublishGraftActivity")]
    async fn publish_graft_activity(&self, app_id: String, json: String) -> (bool, String) {
        let Ok(mut activity) = serde_json::from_str::<GraftActivity>(&json) else {
            return (false, "JSON de GraftActivity inválido".to_string());
        };
        if activity.app_id.trim().is_empty() {
            activity.app_id = app_id;
        }
        match self.localsend.publish_graft_activity(activity) {
            Ok(()) => (true, String::new()),
            Err(err) => (false, err),
        }
    }

    #[zbus(name = "ClearGraftActivity")]
    async fn clear_graft_activity(&self, app_id: String) -> bool {
        self.localsend.clear_graft_activity(&app_id);
        true
    }

    #[zbus(name = "GetRemoteGraftOfferJson")]
    async fn get_remote_graft_offer_json(&self) -> String {
        self.localsend
            .remote_graft_offer()
            .and_then(|o| serde_json::to_string(&o).ok())
            .unwrap_or_default()
    }

    #[zbus(name = "ActivateRemoteGraft")]
    async fn activate_remote_graft(&self, fingerprint: String) -> (bool, String) {
        let ls = Arc::clone(&self.localsend);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let res = match ls.activate_remote_graft(&fingerprint) {
                Ok(msg) => (true, msg),
                Err(err) => (false, err),
            };
            let _ = tx.send_blocking(res);
        });
        rx.recv()
            .await
            .unwrap_or_else(|_| (false, t("link.internal_channel_closed").to_string()))
    }

    #[zbus(name = "PublishUniversalClipboard")]
    async fn publish_universal_clipboard(&self, mime_type: String, data: Vec<u8>) -> bool {
        let ls = Arc::clone(&self.localsend);
        let kdc = Arc::clone(&self.kdeconnect);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            if mime_type.starts_with("text/") {
                if let Ok(text) = std::str::from_utf8(&data) {
                    kdc.publish_clipboard(text);
                }
            }
            let ok = ls
                .publish_universal_clipboard(mime_type, data)
                .unwrap_or(false);
            let _ = tx.send_blocking(ok);
        });
        rx.recv().await.unwrap_or(false)
    }

    #[zbus(signal, name = "GraftOfferChanged")]
    async fn graft_offer_changed(
        signal_ctxt: &zbus::SignalContext<'_>,
        offer_json: &str,
    ) -> zbus::Result<()>;

    // =====================================================================
    // Continuidad Espacial (ADR 0025): Control Universal, Pantalla Virtual y Ventana Remota
    // =====================================================================

    #[zbus(name = "GetSpatialStatusJson")]
    async fn get_spatial_status_json(&self) -> String {
        serde_json::to_string(&self.spatial.status_snapshot()).unwrap_or_else(|_| "{}".to_string())
    }

    #[zbus(name = "SetUniversalControlConfig")]
    async fn set_universal_control_config(
        &self,
        enabled: bool,
        push_through_edge: bool,
        auto_reconnect: bool,
        left_edge_device: String,
        right_edge_device: String,
    ) -> bool {
        self.spatial.set_universal_control_config(
            enabled,
            push_through_edge,
            auto_reconnect,
            left_edge_device,
            right_edge_device,
        )
    }

    #[zbus(name = "StartVirtualDisplay")]
    async fn start_virtual_display(
        &self,
        target: String,
        width: u32,
        height: u32,
        fps: u32,
        side: String,
    ) -> (bool, String) {
        let sp = Arc::clone(&self.spatial);
        let edge = malus_de_common::spatial::SpatialEdge::from_str_opt(&side)
            .unwrap_or(malus_de_common::spatial::SpatialEdge::Right);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let res = match sp.start_virtual_display(&target, width, height, fps, edge) {
                Ok(sid) => (true, sid),
                Err(err) => (false, err),
            };
            let _ = tx.send_blocking(res);
        });
        rx.recv()
            .await
            .unwrap_or_else(|_| (false, t("link.internal_channel_closed").to_string()))
    }

    #[zbus(name = "StopVirtualDisplay")]
    async fn stop_virtual_display(&self) -> bool {
        self.spatial.stop_virtual_display()
    }

    #[zbus(name = "StartRemoteWindow")]
    async fn start_remote_window(
        &self,
        target: String,
        window_id: u64,
        fps: u32,
    ) -> (bool, String) {
        let sp = Arc::clone(&self.spatial);
        let win_opt = (window_id > 0).then_some(window_id);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let res = match sp.start_remote_window(&target, win_opt, fps) {
                Ok(sid) => (true, sid),
                Err(err) => (false, err),
            };
            let _ = tx.send_blocking(res);
        });
        rx.recv()
            .await
            .unwrap_or_else(|_| (false, t("link.internal_channel_closed").to_string()))
    }

    #[zbus(name = "StopRemoteWindow")]
    async fn stop_remote_window(&self) -> bool {
        self.spatial.stop_remote_window()
    }

    // =====================================================================
    // Teléfono Android (ADR 0019): Duplicación, Cámara como webcam y KDE Connect
    // =====================================================================

    #[zbus(name = "GetAndroidStatusJson")]
    async fn get_android_status_json(&self) -> String {
        let cam_serial = self.phone_camera.active_serial();
        let status = self.phone_mirror.status(cam_serial.as_deref());
        serde_json::to_string(&status).unwrap_or_else(|_| "{}".to_string())
    }

    #[zbus(name = "StartWirelessQrPairing")]
    async fn start_wireless_qr_pairing(&self) -> (bool, String, u32) {
        if let Some(refusal) = pairing_refused() {
            return (false, refusal, 0);
        }
        match self.phone_mirror.start_wireless_qr_pairing() {
            Ok((qr, secs)) => (true, qr, secs),
            Err(err) => (false, err, 0),
        }
    }

    #[zbus(name = "CancelWirelessPairing")]
    async fn cancel_wireless_pairing(&self) -> bool {
        self.phone_mirror.cancel_wireless_pairing()
    }

    #[zbus(name = "PairAndroidWithCode")]
    async fn pair_android_with_code(&self, host_port: String, code: String) -> (bool, String) {
        if let Some(refusal) = pairing_refused() {
            return (false, refusal);
        }
        let pm = Arc::clone(&self.phone_mirror);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let res = match pm.pair_with_code(&host_port, &code) {
                Ok(msg) => (true, msg),
                Err(err) => (false, err),
            };
            let _ = tx.send_blocking(res);
        });
        rx.recv()
            .await
            .unwrap_or_else(|_| (false, t("link.internal_channel_closed").to_string()))
    }

    #[zbus(name = "MirrorAndroidDevice")]
    async fn mirror_android_device(&self, serial: String, turn_off_screen: bool) -> (bool, String) {
        match self.phone_mirror.mirror_device(&serial, turn_off_screen) {
            Ok(msg) => (true, msg),
            Err(err) => (false, err),
        }
    }

    #[zbus(name = "StopAndroidMirror")]
    async fn stop_android_mirror(&self, serial: String) -> bool {
        self.phone_mirror.stop_mirror(&serial)
    }

    #[zbus(name = "ForgetAndroidDevice")]
    async fn forget_android_device(&self, serial: String) -> (bool, String) {
        match self.phone_mirror.forget_device(&serial) {
            Ok(ok) => (ok, String::new()),
            Err(err) => (false, err),
        }
    }

    #[zbus(name = "GetPhoneCameraStatusJson")]
    async fn get_phone_camera_status_json(&self) -> String {
        serde_json::to_string(&self.phone_camera.status()).unwrap_or_else(|_| "{}".to_string())
    }

    #[zbus(name = "StartPhoneCamera")]
    async fn start_phone_camera(
        &self,
        serial: String,
        facing: String,
        width: u32,
        height: u32,
        fps: u32,
        use_mic: bool,
    ) -> (bool, String) {
        let target = if serial.trim().is_empty() {
            match self.phone_mirror.first_ready_serial() {
                Some(s) => s,
                None => {
                    return (
                        false,
                        "No hay ningún teléfono Android autorizado conectado.".to_string(),
                    )
                }
            }
        } else {
            serial
        };
        let facing_enum = PhoneCameraFacing::from_str_lossy(&facing);
        match self
            .phone_camera
            .start_camera(&target, facing_enum, width, height, fps, use_mic)
        {
            Ok(st) => (
                true,
                serde_json::to_string(&st).unwrap_or_else(|_| "{}".to_string()),
            ),
            Err(err) => (false, err),
        }
    }

    #[zbus(name = "StopPhoneCamera")]
    async fn stop_phone_camera(&self) -> bool {
        self.phone_camera.stop_camera()
    }

    #[zbus(name = "SetupPhoneCameraModule")]
    async fn setup_phone_camera_module(&self) -> (bool, String) {
        let pc = Arc::clone(&self.phone_camera);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let res = match pc.setup_v4l2loopback_module() {
                Ok(msg) => (true, msg),
                Err(err) => (false, err),
            };
            let _ = tx.send_blocking(res);
        });
        rx.recv()
            .await
            .unwrap_or_else(|_| (false, t("link.internal_channel_closed").to_string()))
    }

    #[zbus(name = "GetPhonePrefsJson")]
    async fn get_phone_prefs_json(&self) -> String {
        serde_json::to_string(&self.kdeconnect.prefs()).unwrap_or_else(|_| "{}".to_string())
    }

    #[zbus(name = "SetPhonePrefsJson")]
    async fn set_phone_prefs_json(&self, json: String) -> bool {
        let Ok(prefs) = serde_json::from_str::<PhoneContinuityPrefs>(&json) else {
            return false;
        };
        self.kdeconnect.set_prefs(prefs)
    }

    #[zbus(name = "ListKdeConnectDevicesJson")]
    async fn list_kdeconnect_devices_json(&self) -> String {
        serde_json::to_string(&self.kdeconnect.status()).unwrap_or_else(|_| "{}".to_string())
    }

    #[zbus(name = "ScanKdeConnect")]
    async fn scan_kdeconnect(&self) -> bool {
        self.kdeconnect.broadcast_identity();
        true
    }

    #[zbus(name = "RequestKdeConnectPair")]
    async fn request_kdeconnect_pair(&self, device_id: String) -> (bool, String) {
        if let Some(refusal) = pairing_refused() {
            return (false, refusal);
        }
        match self.kdeconnect.request_pair(&device_id) {
            Ok(msg) => (true, msg),
            Err(err) => (false, err),
        }
    }

    #[zbus(name = "AcceptKdeConnectPair")]
    async fn accept_kdeconnect_pair(&self, device_id: String) -> (bool, String) {
        if let Some(refusal) = pairing_refused() {
            return (false, refusal);
        }
        match self.kdeconnect.accept_pair(&device_id) {
            Ok(ok) => (ok, String::new()),
            Err(err) => (false, err),
        }
    }

    #[zbus(name = "UnpairKdeConnectDevice")]
    async fn unpair_kdeconnect_device(&self, device_id: String) -> bool {
        self.kdeconnect.unpair_device(&device_id)
    }

    #[zbus(name = "SendKdeConnectMediaAction")]
    async fn send_kdeconnect_media_action(&self, device_id: String, action: String) -> (bool, String) {
        match self.kdeconnect.send_media_action(&device_id, &action) {
            Ok(ok) => (ok, String::new()),
            Err(err) => (false, err),
        }
    }

    #[zbus(name = "ShareKdeConnectUrl")]
    async fn share_kdeconnect_url(&self, device_id: String, url: String) -> (bool, String) {
        match self.kdeconnect.share_url(&device_id, &url) {
            Ok(msg) => (true, msg),
            Err(err) => (false, err),
        }
    }
}

/// Al arrancarlo D-Bus, el `PATH` no es el de la sesión: puede faltar la carpeta de Malus DE, y de
/// ahí salen Branches y la Terminal que se abren al continuar algo de otro equipo.
fn add_own_folder_to_path() {
    let Some(dir) = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_path_buf())) else {
        return;
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<_> = std::env::split_paths(&path).collect();
    if !dirs.contains(&dir) {
        if let Ok(joined) = std::env::join_paths(std::iter::once(dir).chain(dirs)) {
            std::env::set_var("PATH", joined);
        }
    }
}

fn main() -> Result<()> {
    malus_de_common::memory::configure_allocator();
    init_logging("malus_de_link");
    let _ = malus_de_common::i18n::init();
    let on_demand = match Launch::from_args(std::env::args()) {
        Launch::Resident => false,
        Launch::OnDemand => true,
        Launch::SessionStart => {
            let registered = on_demand::register();
            let data_dir = localsend::resolve_link_data_dir();
            if registered && !on_demand::wanted_at_startup(&data_dir, &PhoneContinuityPrefs::load()) {
                info!("PollenDrop arrancará cuando haga falta: no hay equipos ni teléfonos enlazados");
                return Ok(());
            }
            registered
        }
        Launch::SessionEnd => {
            on_demand::unregister();
            return Ok(());
        }
    };
    add_own_folder_to_path();
    info!("Iniciando PollenDrop Daemon (LocalSend v2.1 Wi-Fi/LAN + Graft + AirDrop AWDL opcional)...");

    let is_running = Arc::new(AtomicBool::new(true));
    let airdrop_engine = Arc::new(Mutex::new(AirDropEngine::new()));
    let (device_name, downloads_dir) = {
        let st = airdrop_engine.lock().unwrap();
        (st.device_name.clone(), st.downloads_dir.clone())
    };

    // Motor LocalSend v2.1 + Graft siempre listo sobre Wi-Fi/Ethernet (sin desconectar el Wi-Fi)
    let localsend_engine =
        LocalSendEngine::start(device_name.clone(), downloads_dir.clone(), is_running.clone());

    let (offer_tx, offer_rx) = async_channel::bounded::<String>(32);
    localsend_engine.set_graft_offer_notifier(offer_tx);

    let spatial_manager = SpatialManager::new(Arc::clone(&localsend_engine));
    {
        let sp_handler = Arc::clone(&spatial_manager);
        localsend_engine.set_spatial_tunnel_handler(Arc::new(move |stream, leftover, client_fp| {
            sp_handler.handle_incoming_tunnel(stream, leftover, client_fp);
        }));
    }

    // Subsistemas de Teléfono Android (ADR 0019): Duplicación ADB/scrcpy, Webcam y KDE Connect.
    let phone_mirror = PhoneMirrorManager::start(is_running.clone());
    let phone_camera = PhoneCameraManager::new();
    let kdeconnect = KdeConnectEngine::start(
        device_name.clone(),
        downloads_dir.clone(),
        is_running.clone(),
    );

    // Suscribirse al IPC del compositor para idioma, foco de ventanas (Graft), bloqueo y bordes de Control Universal.
    let ls_ipc = Arc::clone(&localsend_engine);
    let sp_ipc = Arc::clone(&spatial_manager);
    let kdc_ipc = Arc::clone(&kdeconnect);
    std::thread::spawn(move || loop {
        if let Ok(stream) = connect_ipc_socket() {
            sp_ipc.push_universal_control_config_to_compositor();
            let reader = BufReader::new(stream);
            for line in reader.lines().map_while(Result::ok) {
                match serde_json::from_str::<IpcMessage>(&line) {
                    Ok(IpcMessage::LanguageChanged { .. }) => {
                        malus_de_common::i18n::reload_from_disk();
                    }
                    Ok(IpcMessage::ActiveAppChanged { app_id, .. }) => {
                        let focused = app_id.filter(|s| !s.trim().is_empty());
                        ls_ipc.set_focused_app(focused);
                    }
                    Ok(IpcMessage::SessionLockChanged { locked }) => {
                        ls_ipc.set_session_locked(locked);
                        sp_ipc.set_session_locked(locked);
                        kdc_ipc.set_session_locked(locked);
                    }
                    Ok(IpcMessage::UniversalControlEdgeTriggered {
                        edge,
                        target_fingerprint,
                        normalized_y,
                    }) => {
                        sp_ipc.trigger_universal_control_edge(
                            edge,
                            target_fingerprint,
                            normalized_y,
                        );
                    }
                    Ok(IpcMessage::UniversalControlReleased) => {
                        sp_ipc.release_universal_control();
                    }
                    _ => {}
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    });

    // Publicar servicio D-Bus org.malus_de.Link
    let s_server = LinkServer {
        airdrop: airdrop_engine.clone(),
        localsend: Arc::clone(&localsend_engine),
        spatial: Arc::clone(&spatial_manager),
        phone_mirror: Arc::clone(&phone_mirror),
        phone_camera: Arc::clone(&phone_camera),
        kdeconnect: Arc::clone(&kdeconnect),
        awdl_enabled: Arc::new(AtomicBool::new(false)),
        is_running: is_running.clone(),
    };

    // Escuchar suspensión del sistema (`PrepareForSleep`) en segundo plano para pausar Graft, Continuidad Espacial y KDE Connect al dormir.
    let ls_sleep = Arc::clone(&localsend_engine);
    let sp_sleep = Arc::clone(&spatial_manager);
    let kdc_sleep = Arc::clone(&kdeconnect);
    let cam_sleep = Arc::clone(&phone_camera);
    std::thread::spawn(move || {
        let Ok(sys_conn) = malus_de_common::dbus::system_blocking() else {
            return;
        };
        let Ok(proxy) = zbus::blocking::Proxy::new(
            &sys_conn,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        ) else {
            return;
        };
        let Ok(stream) = proxy.receive_signal("PrepareForSleep") else {
            return;
        };
        for msg in stream {
            if let Ok(going_to_sleep) = msg.body().deserialize::<bool>() {
                if going_to_sleep {
                    ls_sleep.set_session_locked(true);
                    sp_sleep.set_session_locked(true);
                    kdc_sleep.set_session_locked(true);
                    let _ = cam_sleep.stop_camera();
                }
            }
        }
    });

    let for_idle = s_server.clone();
    zbus::block_on(async {
        let connection = malus_de_common::dbus::session().await?;
        connection
            .object_server()
            .at("/org/malus_de/Link", s_server)
            .await?;
        connection.request_name("org.malus_de.Link").await?;

        info!("Servicio D-Bus org.malus_de.Link listo (LocalSend v2.1 + Graft activos).");
        if on_demand {
            let spatial = Arc::clone(&for_idle.spatial);
            on_demand::exit_when_idle(
                connection.clone(),
                move || for_idle.needs_to_run(),
                move || spatial.disable_universal_control_in_compositor(),
            );
        }
        while let Ok(offer_json) = offer_rx.recv().await {
            if let Ok(iface_ref) = connection
                .object_server()
                .interface::<_, LinkServer>("/org/malus_de/Link")
                .await
            {
                let _ = LinkServer::graft_offer_changed(
                    iface_ref.signal_context(),
                    &offer_json,
                )
                .await;
            }
        }
        Ok::<(), zbus::Error>(())
    })?;

    Ok(())
}

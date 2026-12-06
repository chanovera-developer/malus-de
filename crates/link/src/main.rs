use anyhow::Result;
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{ipc_socket_path, IpcMessage};
use malus_de_common::logging::init_logging;
use std::io::{BufRead, BufReader};
use std::net::UdpSocket;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::{info, warn};
use zbus::interface;

mod airdrop;
mod localsend;
mod protocol;

use airdrop::{
    scan_airdrop_peers, send_airdrop_file, send_airdrop_url, set_airdrop_mode, AirDropEngine,
    AirDropMode, AirDropPeer,
};
use localsend::{LocalSendEngine, LOCALSEND_PEER_PREFIX};
use protocol::NetworkPacket;

const KDE_CONNECT_PORT: u16 = 1716;

#[derive(Clone)]
pub struct LinkServer {
    pub airdrop: Arc<Mutex<AirDropEngine>>,
    pub localsend: Arc<LocalSendEngine>,
    pub awdl_enabled: Arc<AtomicBool>,
    #[allow(dead_code)]
    pub is_running: Arc<AtomicBool>,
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
        let engine = Arc::clone(&self.airdrop);
        let ls = Arc::clone(&self.localsend);
        let awdl_on = self.awdl_enabled.load(Ordering::SeqCst);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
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
        let engine = Arc::clone(&self.airdrop);
        let ls = Arc::clone(&self.localsend);
        let awdl_on = self.awdl_enabled.load(Ordering::SeqCst);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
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
        out
    }

    async fn ring_device(&self, device_id: String) {
        info!("Enviando solicitud de llamada a dispositivo: {}", device_id);
    }

    async fn share_file(&self, device_id: String, path: String) {
        let ls = Arc::clone(&self.localsend);
        let engine = Arc::clone(&self.airdrop);
        let awdl_on = self.awdl_enabled.load(Ordering::SeqCst);
        std::thread::spawn(move || {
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
        info!(
            "Sincronizando portapapeles hacia dispositivo móvil (longitud: {})",
            content.len()
        );
    }
}

fn main() -> Result<()> {
    init_logging("malus_de_link");
    let _ = malus_de_common::i18n::init();
    info!("Iniciando Malus Link Daemon (LocalSend v2.1 Wi-Fi/LAN + AirDrop AWDL opcional)...");

    std::thread::spawn(|| loop {
        if let Ok(stream) = UnixStream::connect(ipc_socket_path()) {
            let reader = BufReader::new(stream);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(IpcMessage::LanguageChanged { .. }) =
                    serde_json::from_str::<IpcMessage>(&line)
                {
                    malus_de_common::i18n::reload_from_disk();
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    });

    let is_running = Arc::new(AtomicBool::new(true));
    let airdrop_engine = Arc::new(Mutex::new(AirDropEngine::new()));
    let (device_name, downloads_dir) = {
        let st = airdrop_engine.lock().unwrap();
        (st.device_name.clone(), st.downloads_dir.clone())
    };

    // Motor LocalSend v2.1 siempre listo sobre Wi-Fi/Ethernet (sin desconectar el Wi-Fi)
    let localsend_engine =
        LocalSendEngine::start(device_name.clone(), downloads_dir.clone(), is_running.clone());

    // Descubrimiento UDP en puerto 1716 (KDE Connect)
    let run_udp = is_running.clone();
    std::thread::spawn(
        move || match UdpSocket::bind(("0.0.0.0", KDE_CONNECT_PORT)) {
            Ok(socket) => {
                info!(
                    "Socket UDP KDE Connect escuchando en 0.0.0.0:{}",
                    KDE_CONNECT_PORT
                );
                let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0u8; 4096];
                while run_udp.load(Ordering::SeqCst) {
                    if let Ok((len, src)) = socket.recv_from(&mut buf) {
                        if let Ok(text) = std::str::from_utf8(&buf[..len]) {
                            if let Ok(packet) = serde_json::from_str::<NetworkPacket>(text) {
                                info!("Paquete recibido de {}: {}", src, packet.packet_type);
                            }
                        }
                    }
                }
            }
            Err(err) => {
                warn!(
                    "Puerto UDP {} no disponible ({:?}). Modo pasivo activado.",
                    KDE_CONNECT_PORT, err
                );
            }
        },
    );

    // Publicar servicio D-Bus org.malus_de.Link
    let s_server = LinkServer {
        airdrop: airdrop_engine.clone(),
        localsend: localsend_engine,
        awdl_enabled: Arc::new(AtomicBool::new(false)),
        is_running: is_running.clone(),
    };

    zbus::block_on(async {
        let _connection = zbus::connection::Builder::session()?
            .name("org.malus_de.Link")?
            .serve_at("/org/malus_de/Link", s_server)?
            .build()
            .await?;

        info!("Servicio D-Bus org.malus_de.Link listo (LocalSend v2.1 activo, AWDL opcional).");
        std::future::pending::<()>().await;
        Ok::<(), zbus::Error>(())
    })?;

    Ok(())
}

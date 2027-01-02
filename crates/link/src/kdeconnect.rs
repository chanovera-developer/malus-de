//! Motor nativo en Rust del protocolo **KDE Connect** dentro de `malus-de-link` (ADR 0019, Fases 3 y 4).
//!
//! - Identidad dedicada (`kdeconnect_id`, `kdeconnect_cert.pem` / `kdeconnect_key.pem`, `0600`) con `CN=<deviceId>`.
//! - Almacén `kdeconnect_devices.json` (`0600`) separado de LocalSend y Graft; cada conexión TLS
//!   comprueba la huella SHA-256 del certificado remoto contra el dispositivo emparejado.
//! - Detección de convivencia: si `kdeconnectd` o GSConnect ocupan el puerto 1716 o `org.kde.kdeconnect`,
//!   se retira limpiamente sin conflictuar.
//! - Plugins: batería, Buscar mi teléfono, portapapeles (con filtro anti-bucle/secretos),
//!   notificaciones con descarte y respuesta rápida (`NotificationReplied`), llamadas, archivos y MPRIS.

use crate::airdrop::notify_phone;
use crate::graft::sha256_hex;
use crate::protocol::NetworkPacket;
use gio::prelude::*;
use malus_de_common::i18n::{t, tf};
use malus_de_common::phone::{
    is_valid_kdeconnect_id, KdeConnectDeviceInfo, KdeConnectStatus, PhoneContinuityPrefs,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::fd::IntoRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

pub const KDECONNECT_UDP_PORT: u16 = 1716;
pub const KDECONNECT_TCP_PORT_MIN: u16 = 1714;
pub const KDECONNECT_TCP_PORT_MAX: u16 = 1764;
const KDECONNECT_DEVICES_FILE: &str = "kdeconnect_devices.json";
const MAX_PACKET_LINE_BYTES: usize = 256 * 1024;
const MAX_SHARE_PAYLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredKdeConnectDevice {
    pub device_id: String,
    pub name: String,
    pub device_type: String,
    pub cert_fingerprint: String,
    pub added: i64,
}

struct LiveLink {
    tx: SyncSender<NetworkPacket>,
    peer_ip: IpAddr,
    cert_fingerprint: String,
    cert_der: Vec<u8>,
}

struct DiscoveredPhone {
    device_id: String,
    name: String,
    device_type: String,
    ip: IpAddr,
    tcp_port: u16,
    last_seen: Instant,
    battery_charge: i32,
    battery_charging: bool,
    low_battery_notified: bool,
    pending_incoming_pair: bool,
    now_playing_title: Option<String>,
    now_playing_artist: Option<String>,
    now_playing_playing: bool,
    live: Option<LiveLink>,
}

struct NotificationMapping {
    device_id: String,
    phone_notif_id: String,
    reply_id: Option<String>,
}

struct KdeConnectShared {
    data_dir: PathBuf,
    downloads_dir: PathBuf,
    our_device_id: String,
    our_device_name: String,
    our_tcp_port: u16,
    cert_path: Option<PathBuf>,
    key_path: Option<PathBuf>,
    our_cert_der: Vec<u8>,
    prefs: PhoneContinuityPrefs,
    session_locked: bool,
    running_transport: bool,
    conflict_detected: bool,
    conflict_reason: Option<String>,
    paired: HashMap<String, StoredKdeConnectDevice>,
    phones: HashMap<String, DiscoveredPhone>,
    notif_map: HashMap<u32, NotificationMapping>,
    /// El aviso de la llamada que está sonando en cada teléfono.
    ringing: HashMap<String, u32>,
    last_injected_clip: Option<(String, Instant)>,
}

pub struct KdeConnectEngine {
    shared: Arc<Mutex<KdeConnectShared>>,
    running: Arc<AtomicBool>,
}

impl KdeConnectEngine {
    pub fn start(
        device_name: String,
        downloads_dir: PathBuf,
        running: Arc<AtomicBool>,
    ) -> Arc<Self> {
        let data_dir = default_link_data_dir();
        Self::start_with_data_dir(device_name, downloads_dir, data_dir, running, true)
    }

    pub fn start_with_data_dir(
        device_name: String,
        downloads_dir: PathBuf,
        data_dir: PathBuf,
        running: Arc<AtomicBool>,
        bind_udp: bool,
    ) -> Arc<Self> {
        let prefs = PhoneContinuityPrefs::load();
        let (our_device_id, cert_path, key_path, our_cert_der) =
            ensure_kdeconnect_identity(&data_dir);
        let paired = load_paired_devices(&data_dir);

        let shared = Arc::new(Mutex::new(KdeConnectShared {
            data_dir,
            downloads_dir,
            our_device_id,
            our_device_name: device_name,
            our_tcp_port: 0,
            cert_path,
            key_path,
            our_cert_der,
            prefs: prefs.clone(),
            session_locked: false,
            running_transport: false,
            conflict_detected: false,
            conflict_reason: None,
            paired,
            phones: HashMap::new(),
            notif_map: HashMap::new(),
            ringing: HashMap::new(),
            last_injected_clip: None,
        }));

        let engine = Arc::new(Self {
            shared: Arc::clone(&shared),
            running: Arc::clone(&running),
        });

        if prefs.kdeconnect_enabled && bind_udp {
            engine.start_transport_if_needed();
        }
        start_notification_signal_listener(Arc::clone(&shared), Arc::clone(&running));

        engine
    }

    fn start_transport_if_needed(&self) {
        {
            let st = self.shared.lock().unwrap();
            if st.running_transport || st.cert_path.is_none() {
                return;
            }
        }
        if let Some(conflict) = detect_kdeconnect_conflict() {
            let mut st = self.shared.lock().unwrap();
            st.conflict_detected = true;
            st.conflict_reason = Some(conflict.clone());
            warn!("⚠️ [KDE Connect] {}", conflict);
            return;
        }

        let Some((listener, tcp_port)) = bind_kdeconnect_tcp_port() else {
            let mut st = self.shared.lock().unwrap();
            st.conflict_detected = true;
            st.conflict_reason = Some(
                "No hay ningún puerto TCP libre en el rango 1714–1764 (otro servicio KDE Connect activo)."
                    .to_string(),
            );
            return;
        };
        let udp_sock = match UdpSocket::bind(("0.0.0.0", KDECONNECT_UDP_PORT)) {
            Ok(s) => s,
            Err(err) => {
                let mut st = self.shared.lock().unwrap();
                st.conflict_detected = true;
                st.conflict_reason = Some(format!(
                    "El puerto UDP 1716 está en uso (kdeconnectd o GSConnect activo): {err}"
                ));
                return;
            }
        };
        let _ = udp_sock.set_broadcast(true);
        let _ = udp_sock.set_read_timeout(Some(Duration::from_secs(1)));

        {
            let mut st = self.shared.lock().unwrap();
            st.our_tcp_port = tcp_port;
            st.running_transport = true;
            st.conflict_detected = false;
            st.conflict_reason = None;
        }
        info!(
            "📱 [KDE Connect] Motor nativo activo (UDP :{}, TCP :{})",
            KDECONNECT_UDP_PORT, tcp_port
        );

        // Hilo servidor TCP (1714..=1764)
        let sh_tcp = Arc::clone(&self.shared);
        let run_tcp = Arc::clone(&self.running);
        let _ = listener.set_nonblocking(true);
        std::thread::spawn(move || {
            while run_tcp.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((tcp, addr)) => {
                        let sh = Arc::clone(&sh_tcp);
                        std::thread::spawn(move || {
                            handle_incoming_tcp_connection(sh, tcp, addr.ip());
                        });
                    }
                    Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(120)),
                }
            }
        });

        // Hilo escucha UDP 1716
        let sh_udp = Arc::clone(&self.shared);
        let run_udp = Arc::clone(&self.running);
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while run_udp.load(Ordering::SeqCst) {
                if !sh_udp.lock().unwrap().prefs.kdeconnect_enabled {
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
                match udp_sock.recv_from(&mut buf) {
                    Ok((len, addr)) if len > 0 => {
                        if let Ok(pkt) = serde_json::from_slice::<NetworkPacket>(&buf[..len]) {
                            if pkt.packet_type == "kdeconnect.identity" {
                                handle_udp_identity(&sh_udp, pkt, addr.ip());
                            }
                        }
                    }
                    _ => {}
                }
            }
        });

        self.broadcast_identity();
    }

    pub fn prefs(&self) -> PhoneContinuityPrefs {
        self.shared.lock().unwrap().prefs.clone()
    }

    /// Si hay un teléfono enlazado, que espera encontrar este equipo.
    pub fn needs_to_run(&self) -> bool {
        let st = self.shared.lock().unwrap();
        st.prefs.kdeconnect_enabled
            && (!st.paired.is_empty() || st.phones.values().any(|p| p.pending_incoming_pair))
    }

    pub fn set_prefs(&self, prefs: PhoneContinuityPrefs) -> bool {
        let should_start = {
            let mut st = self.shared.lock().unwrap();
            let _ = prefs.save();
            let start = prefs.kdeconnect_enabled && !st.running_transport;
            st.prefs = prefs;
            start
        };
        if should_start {
            self.start_transport_if_needed();
        }
        true
    }

    pub fn set_session_locked(&self, locked: bool) {
        self.shared.lock().unwrap().session_locked = locked;
    }

    pub fn status(&self) -> KdeConnectStatus {
        let st = self.shared.lock().unwrap();
        let mut devices: Vec<KdeConnectDeviceInfo> = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for (id, phone) in &st.phones {
            seen_ids.insert(id.clone());
            let paired = st.paired.contains_key(id);
            let fp = phone
                .live
                .as_ref()
                .map(|l| l.cert_fingerprint.clone())
                .or_else(|| st.paired.get(id).map(|p| p.cert_fingerprint.clone()))
                .unwrap_or_default();
            let ver_key = phone
                .live
                .as_ref()
                .map(|l| compute_verification_key(&st.our_cert_der, &l.cert_der))
                .unwrap_or_default();
            devices.push(KdeConnectDeviceInfo {
                device_id: phone.device_id.clone(),
                name: phone.name.clone(),
                device_type: phone.device_type.clone(),
                paired,
                reachable: phone.live.is_some() || phone.last_seen.elapsed() < Duration::from_secs(60),
                pending_incoming_pair: phone.pending_incoming_pair,
                cert_fingerprint: fp,
                verification_key: ver_key,
                battery_charge: phone.battery_charge,
                battery_charging: phone.battery_charging,
                now_playing_title: phone.now_playing_title.clone(),
                now_playing_artist: phone.now_playing_artist.clone(),
                now_playing_playing: phone.now_playing_playing,
            });
        }
        for (id, stored) in &st.paired {
            if !seen_ids.contains(id) {
                devices.push(KdeConnectDeviceInfo {
                    device_id: stored.device_id.clone(),
                    name: stored.name.clone(),
                    device_type: stored.device_type.clone(),
                    paired: true,
                    reachable: false,
                    pending_incoming_pair: false,
                    cert_fingerprint: stored.cert_fingerprint.clone(),
                    verification_key: String::new(),
                    battery_charge: -1,
                    battery_charging: false,
                    now_playing_title: None,
                    now_playing_artist: None,
                    now_playing_playing: false,
                });
            }
        }
        devices.sort_by(|a, b| {
            b.reachable
                .cmp(&a.reachable)
                .then(b.paired.cmp(&a.paired))
                .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        KdeConnectStatus {
            enabled: st.prefs.kdeconnect_enabled,
            running: st.running_transport,
            conflict_detected: st.conflict_detected,
            conflict_reason: st.conflict_reason.clone(),
            our_device_id: st.our_device_id.clone(),
            our_device_name: st.our_device_name.clone(),
            devices,
        }
    }

    pub fn broadcast_identity(&self) {
        let pkt = {
            let st = self.shared.lock().unwrap();
            if !st.prefs.kdeconnect_enabled || !st.running_transport {
                return;
            }
            NetworkPacket::new_identity(
                &st.our_device_id,
                &st.our_device_name,
                Some(st.our_tcp_port),
            )
        };
        let Ok(wire) = pkt.to_wire_line() else {
            return;
        };
        if let Ok(sock) = UdpSocket::bind(("0.0.0.0", 0)) {
            let _ = sock.set_broadcast(true);
            let _ = sock.send_to(&wire, ("255.255.255.255", KDECONNECT_UDP_PORT));
        }
    }

    pub fn request_pair(&self, device_id: &str) -> Result<String, String> {
        let tx = self.live_tx_for(device_id)?;
        tx.try_send(NetworkPacket::new_pair(true))
            .map_err(|_| "No se pudo enviar la solicitud de emparejamiento".to_string())?;
        Ok("Solicitud de emparejamiento enviada al teléfono".to_string())
    }

    pub fn accept_pair(&self, device_id: &str) -> Result<bool, String> {
        let tx = {
            let mut st = self.shared.lock().unwrap();
            let Some(phone) = st.phones.get_mut(device_id) else {
                return Err("Teléfono no encontrado".to_string());
            };
            let Some(live) = phone.live.as_ref() else {
                return Err("El teléfono no está conectado actualmente".to_string());
            };
            let stored = StoredKdeConnectDevice {
                device_id: phone.device_id.clone(),
                name: phone.name.clone(),
                device_type: phone.device_type.clone(),
                cert_fingerprint: live.cert_fingerprint.clone(),
                added: unix_now_i64(),
            };
            let tx = live.tx.clone();
            phone.pending_incoming_pair = false;
            st.paired.insert(stored.device_id.clone(), stored);
            save_paired_devices(&st.data_dir, &st.paired);
            tx
        };
        let _ = tx.try_send(NetworkPacket::new_pair(true));
        Ok(true)
    }

    pub fn unpair_device(&self, device_id: &str) -> bool {
        let mut st = self.shared.lock().unwrap();
        let removed = st.paired.remove(device_id).is_some();
        if let Some(phone) = st.phones.get_mut(device_id) {
            phone.pending_incoming_pair = false;
            if let Some(live) = &phone.live {
                let _ = live.tx.try_send(NetworkPacket::new_pair(false));
            }
        }
        if removed {
            save_paired_devices(&st.data_dir, &st.paired);
        }
        removed
    }

    pub fn ring_device(&self, device_id: &str) -> Result<bool, String> {
        let target = self.resolve_paired_live_id(device_id)?;
        let tx = self.live_tx_for(&target)?;
        tx.try_send(NetworkPacket::new_ring_phone())
            .map_err(|_| "No se pudo enviar señal de timbre".to_string())?;
        Ok(true)
    }

    pub fn send_media_action(&self, device_id: &str, action: &str) -> Result<bool, String> {
        if !matches!(action, "PlayPause" | "Play" | "Pause" | "Next" | "Previous" | "Stop") {
            return Err("Acción multimedia no permitida".to_string());
        }
        let target = self.resolve_paired_live_id(device_id)?;
        let tx = self.live_tx_for(&target)?;
        tx.try_send(NetworkPacket::new_mpris_action(action))
            .map_err(|_| "No se pudo enviar acción multimedia".to_string())?;
        Ok(true)
    }

    pub fn publish_clipboard(&self, text: &str) {
        if text.is_empty() || text.len() > 4 * 1024 * 1024 {
            return;
        }
        let hash = sha256_hex(text.as_bytes());
        let targets: Vec<SyncSender<NetworkPacket>> = {
            let st = self.shared.lock().unwrap();
            if !st.prefs.kdeconnect_enabled || !st.prefs.share_clipboard || st.session_locked {
                return;
            }
            if st
                .last_injected_clip
                .as_ref()
                .is_some_and(|(h, at)| h == &hash && at.elapsed() < Duration::from_secs(15))
            {
                return;
            }
            st.phones
                .iter()
                .filter(|(id, _)| st.paired.contains_key(*id))
                .filter_map(|(_, p)| p.live.as_ref().map(|l| l.tx.clone()))
                .collect()
        };
        let pkt = NetworkPacket::new_clipboard(text);
        for tx in targets {
            let _ = tx.try_send(pkt.clone());
        }
    }

    pub fn share_file(&self, device_id: &str, file_path: &str) -> Result<String, String> {
        let path = PathBuf::from(file_path);
        if !path.is_file() {
            return Err(format!("Archivo no encontrado: {file_path}"));
        }
        let target_id = self.resolve_paired_live_id(device_id)?;
        let (tx, expected_fp, cert_paths) = {
            let st = self.shared.lock().unwrap();
            let phone = st
                .phones
                .get(&target_id)
                .ok_or_else(|| "Teléfono no conectado".to_string())?;
            let live = phone
                .live
                .as_ref()
                .ok_or_else(|| "Teléfono sin conexión activa".to_string())?;
            let certs = st
                .cert_path
                .clone()
                .zip(st.key_path.clone())
                .ok_or_else(|| "Certificado KDE Connect no disponible".to_string())?;
            (live.tx.clone(), live.cert_fingerprint.clone(), certs)
        };

        let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
        let file_size = meta.len() as i64;
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("archivo")
            .to_string();

        // Abrir puerto efímero TLS para la transferencia de carga útil de KDE Connect.
        let listener = TcpListener::bind(("0.0.0.0", 0)).map_err(|e| e.to_string())?;
        let transfer_port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let path_send = path.clone();
        std::thread::spawn(move || {
            let _ = listener.set_nonblocking(false);
            if let Ok((tcp, _)) = listener.accept() {
                if let Ok(mut tls) = wrap_tls_server_verified(tcp, &cert_paths, Some(&expected_fp)) {
                    if let Ok(mut f) = File::open(&path_send) {
                        let mut buf = [0u8; 64 * 1024];
                        loop {
                            match f.read(&mut buf) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    if tls.write_all(&buf[..n]).is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                        let _ = tls.flush();
                    }
                }
            }
        });

        let pkt = NetworkPacket::new_share_file(&filename, file_size, transfer_port);
        tx.try_send(pkt)
            .map_err(|_| "No se pudo anunciar el archivo al teléfono".to_string())?;
        Ok(format!("Enviando '{filename}' al teléfono…"))
    }

    pub fn share_url(&self, device_id: &str, url: &str) -> Result<String, String> {
        if !malus_de_common::graft::is_valid_graft_url(url) {
            return Err("URL inválida (solo http:// o https://)".to_string());
        }
        let target_id = self.resolve_paired_live_id(device_id)?;
        let tx = self.live_tx_for(&target_id)?;
        tx.try_send(NetworkPacket::new_share_url(url))
            .map_err(|_| "No se pudo enviar la URL al teléfono".to_string())?;
        Ok("URL enviada al teléfono".to_string())
    }

    pub fn paired_connected_devices(&self) -> Vec<(String, String, u32)> {
        let st = self.shared.lock().unwrap();
        st.phones
            .iter()
            .filter(|(id, p)| st.paired.contains_key(*id) && p.live.is_some())
            .map(|(id, p)| {
                let bat = if p.battery_charge >= 0 {
                    p.battery_charge as u32
                } else {
                    0
                };
                (id.clone(), p.name.clone(), bat)
            })
            .collect()
    }

    fn resolve_paired_live_id(&self, requested: &str) -> Result<String, String> {
        let req = requested.trim();
        let st = self.shared.lock().unwrap();
        if !req.is_empty() && req != "auto" {
            if let Some(p) = st.phones.get(req) {
                if st.paired.contains_key(req) && p.live.is_some() {
                    return Ok(req.to_string());
                }
            }
        }
        st.phones
            .iter()
            .find(|(id, p)| st.paired.contains_key(*id) && p.live.is_some())
            .map(|(id, _)| id.clone())
            .ok_or_else(|| "No hay ningún teléfono Android emparejado y conectado".to_string())
    }

    fn live_tx_for(&self, device_id: &str) -> Result<SyncSender<NetworkPacket>, String> {
        let st = self.shared.lock().unwrap();
        st.phones
            .get(device_id)
            .and_then(|p| p.live.as_ref().map(|l| l.tx.clone()))
            .ok_or_else(|| "El teléfono no está conectado actualmente".to_string())
    }
}

// =========================================================================
// Transporte TLS de KDE Connect y manejadores de paquetes
// =========================================================================

fn handle_udp_identity(shared: &Arc<Mutex<KdeConnectShared>>, pkt: NetworkPacket, src_ip: IpAddr) {
    let Some(dev_id) = pkt.body.get("deviceId").and_then(|v| v.as_str()) else {
        return;
    };
    if !is_valid_kdeconnect_id(dev_id) {
        return;
    }
    let name = pkt
        .body
        .get("deviceName")
        .and_then(|v| v.as_str())
        .unwrap_or("Android")
        .chars()
        .take(80)
        .collect::<String>();
    let dtype = pkt
        .body
        .get("deviceType")
        .and_then(|v| v.as_str())
        .unwrap_or("phone")
        .to_string();
    let tcp_port = pkt
        .body
        .get("tcpPort")
        .and_then(|v| v.as_u64())
        .unwrap_or(1716) as u16;
    if !(KDECONNECT_TCP_PORT_MIN..=KDECONNECT_TCP_PORT_MAX).contains(&tcp_port) {
        return;
    }

    let should_connect = {
        let mut st = shared.lock().unwrap();
        if dev_id == st.our_device_id {
            return;
        }
        let entry = st
            .phones
            .entry(dev_id.to_string())
            .or_insert_with(|| DiscoveredPhone {
                device_id: dev_id.to_string(),
                name: name.clone(),
                device_type: dtype.clone(),
                ip: src_ip,
                tcp_port,
                last_seen: Instant::now(),
                battery_charge: -1,
                battery_charging: false,
                low_battery_notified: false,
                pending_incoming_pair: false,
                now_playing_title: None,
                now_playing_artist: None,
                now_playing_playing: false,
                live: None,
            });
        entry.name = name;
        entry.device_type = dtype;
        entry.ip = src_ip;
        entry.tcp_port = tcp_port;
        entry.last_seen = Instant::now();
        entry.live.is_none()
    };

    if should_connect {
        let sh = Arc::clone(shared);
        let target_id = dev_id.to_string();
        std::thread::spawn(move || {
            connect_outbound_kdeconnect(&sh, &target_id, src_ip, tcp_port);
        });
    }
}

/// Conexión saliente TCP hacia un teléfono descubierto por UDP (en KDE Connect, quien conecta
/// por TCP hace de servidor TLS y exige el certificado del teléfono).
fn connect_outbound_kdeconnect(
    shared: &Arc<Mutex<KdeConnectShared>>,
    expected_id: &str,
    ip: IpAddr,
    port: u16,
) {
    let (our_id, our_name, cert_paths, expected_fp) = {
        let st = shared.lock().unwrap();
        let Some(certs) = st.cert_path.clone().zip(st.key_path.clone()) else {
            return;
        };
        let exp_fp = st.paired.get(expected_id).map(|p| p.cert_fingerprint.clone());
        (
            st.our_device_id.clone(),
            st.our_device_name.clone(),
            certs,
            exp_fp,
        )
    };

    let Ok(mut tcp) = TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(5))
    else {
        return;
    };
    let ident = NetworkPacket::new_identity(&our_id, &our_name, None);
    let Ok(wire) = ident.to_wire_line() else {
        return;
    };
    if tcp.write_all(&wire).is_err() || tcp.flush().is_err() {
        return;
    }

    let Ok((tls, peer_fp, peer_der)) =
        upgrade_tls_server(tcp, &cert_paths, expected_fp.as_deref())
    else {
        return;
    };

    run_authenticated_kdeconnect_session(shared, expected_id.to_string(), ip, tls, peer_fp, peer_der);
}

/// Conexión entrante en nuestro puerto TCP `1714..=1764` (quien acepta TCP actúa como cliente TLS
/// presentando nuestro certificado y verificando el certificado del teléfono).
fn handle_incoming_tcp_connection(
    shared: Arc<Mutex<KdeConnectShared>>,
    tcp: TcpStream,
    peer_ip: IpAddr,
) {
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(tcp);
    let mut line = Vec::new();
    if reader
        .by_ref()
        .take(MAX_PACKET_LINE_BYTES as u64)
        .read_until(b'\n', &mut line)
        .is_err()
        || line.is_empty()
    {
        return;
    }
    let Ok(pkt) = serde_json::from_slice::<NetworkPacket>(&line) else {
        return;
    };
    if pkt.packet_type != "kdeconnect.identity" {
        return;
    }
    let Some(dev_id) = pkt.body.get("deviceId").and_then(|v| v.as_str()) else {
        return;
    };
    if !is_valid_kdeconnect_id(dev_id) {
        return;
    }
    let name = pkt
        .body
        .get("deviceName")
        .and_then(|v| v.as_str())
        .unwrap_or("Android")
        .chars()
        .take(80)
        .collect::<String>();
    let dtype = pkt
        .body
        .get("deviceType")
        .and_then(|v| v.as_str())
        .unwrap_or("phone")
        .to_string();

    let (cert_paths, expected_fp) = {
        let mut st = shared.lock().unwrap();
        if dev_id == st.our_device_id {
            return;
        }
        let Some(certs) = st.cert_path.clone().zip(st.key_path.clone()) else {
            return;
        };
        let entry = st
            .phones
            .entry(dev_id.to_string())
            .or_insert_with(|| DiscoveredPhone {
                device_id: dev_id.to_string(),
                name: name.clone(),
                device_type: dtype.clone(),
                ip: peer_ip,
                tcp_port: KDECONNECT_UDP_PORT,
                last_seen: Instant::now(),
                battery_charge: -1,
                battery_charging: false,
                low_battery_notified: false,
                pending_incoming_pair: false,
                now_playing_title: None,
                now_playing_artist: None,
                now_playing_playing: false,
                live: None,
            });
        entry.name = name;
        entry.device_type = dtype;
        entry.ip = peer_ip;
        entry.last_seen = Instant::now();
        let exp_fp = st.paired.get(dev_id).map(|p| p.cert_fingerprint.clone());
        (certs, exp_fp)
    };

    let tcp = reader.into_inner();
    let Ok((tls, peer_fp, peer_der)) =
        upgrade_tls_client(tcp, &cert_paths, expected_fp.as_deref())
    else {
        return;
    };

    run_authenticated_kdeconnect_session(&shared, dev_id.to_string(), peer_ip, tls, peer_fp, peer_der);
}

fn run_authenticated_kdeconnect_session(
    shared: &Arc<Mutex<KdeConnectShared>>,
    device_id: String,
    peer_ip: IpAddr,
    tls: gio::TlsConnection,
    peer_fp: String,
    peer_der: Vec<u8>,
) {
    let (tx, rx) = mpsc::sync_channel::<NetworkPacket>(64);
    {
        let mut st = shared.lock().unwrap();
        // Verificar nuevamente contra `paired` para evitar carreras de emparejamiento.
        if let Some(stored) = st.paired.get(&device_id) {
            if !stored.cert_fingerprint.eq_ignore_ascii_case(&peer_fp) {
                warn!(
                    "🔒 [KDE Connect] Certificado de '{}' no coincide con la huella emparejada",
                    device_id
                );
                return;
            }
        }
        let entry = st
            .phones
            .entry(device_id.clone())
            .or_insert_with(|| DiscoveredPhone {
                device_id: device_id.clone(),
                name: "Android".to_string(),
                device_type: "phone".to_string(),
                ip: peer_ip,
                tcp_port: KDECONNECT_UDP_PORT,
                last_seen: Instant::now(),
                battery_charge: -1,
                battery_charging: false,
                low_battery_notified: false,
                pending_incoming_pair: false,
                now_playing_title: None,
                now_playing_artist: None,
                now_playing_playing: false,
                live: None,
            });
        entry.live = Some(LiveLink {
            tx: tx.clone(),
            peer_ip,
            cert_fingerprint: peer_fp.clone(),
            cert_der: peer_der,
        });
    }

    let in_stream = SendGioInput(tls.input_stream(), tls.clone());
    let mut out_stream = SendGioOutput(tls.output_stream(), tls.clone());

    let writer = std::thread::spawn(move || {
        while let Ok(pkt) = rx.recv() {
            if let Ok(wire) = pkt.to_wire_line() {
                if out_stream.write_all(&wire).is_err() || out_stream.flush().is_err() {
                    break;
                }
            }
        }
    });

    let mut reader = BufReader::new(in_stream);
    loop {
        let mut line = Vec::new();
        match reader
            .by_ref()
            .take((MAX_PACKET_LINE_BYTES as u64) + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if line.len() > MAX_PACKET_LINE_BYTES {
                    break;
                }
                if let Ok(pkt) = serde_json::from_slice::<NetworkPacket>(&line) {
                    handle_kdeconnect_packet(shared, &device_id, &peer_fp, pkt);
                }
            }
        }
    }

    {
        let mut st = shared.lock().unwrap();
        if let Some(p) = st.phones.get_mut(&device_id) {
            p.live = None;
        }
    }
    drop(tx);
    let _ = writer.join();
}

fn handle_kdeconnect_packet(
    shared: &Arc<Mutex<KdeConnectShared>>,
    device_id: &str,
    peer_fp: &str,
    pkt: NetworkPacket,
) {
    match pkt.packet_type.as_str() {
        "kdeconnect.pair" => {
            let want_pair = pkt
                .body
                .get("pair")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mut st = shared.lock().unwrap();
            if want_pair {
                let already_paired = st.paired.contains_key(device_id);
                if !already_paired {
                    if let Some(p) = st.phones.get_mut(device_id) {
                        p.pending_incoming_pair = true;
                        let name = p.name.clone();
                        drop(st);
                        notify_phone(
                            "Solicitud de emparejamiento KDE Connect",
                            &format!(
                                "«{name}» quiere emparejarse con este equipo. Ábrelo en Ajustes › Teléfono Android para confirmar."
                            ),
                        );
                    }
                }
            } else {
                st.paired.remove(device_id);
                save_paired_devices(&st.data_dir, &st.paired);
                if let Some(p) = st.phones.get_mut(device_id) {
                    p.pending_incoming_pair = false;
                }
            }
        }
        "kdeconnect.battery" => {
            let is_paired = shared.lock().unwrap().paired.contains_key(device_id);
            if !is_paired {
                return;
            }
            let charge = pkt
                .body
                .get("currentCharge")
                .and_then(|v| v.as_i64())
                .unwrap_or(-1) as i32;
            let charging = pkt
                .body
                .get("isCharging")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mut low_alert: Option<(String, i32)> = None;
            {
                let mut st = shared.lock().unwrap();
                if let Some(p) = st.phones.get_mut(device_id) {
                    p.battery_charge = charge;
                    p.battery_charging = charging;
                    if !charging && (1..=15).contains(&charge) && !p.low_battery_notified {
                        p.low_battery_notified = true;
                        low_alert = Some((p.name.clone(), charge));
                    } else if charging || charge > 20 {
                        p.low_battery_notified = false;
                    }
                }
            }
            if let Some((name, pct)) = low_alert {
                notify_phone(
                    "Batería baja en el teléfono",
                    &format!("{name} tiene {pct} % de batería."),
                );
            }
        }
        "kdeconnect.clipboard" => {
            let Some(content) = pkt.body.get("content").and_then(|v| v.as_str()) else {
                return;
            };
            if content.is_empty() || content.len() > 4 * 1024 * 1024 {
                return;
            }
            let hash = sha256_hex(content.as_bytes());
            {
                let mut st = shared.lock().unwrap();
                if !st.paired.contains_key(device_id)
                    || !st.prefs.share_clipboard
                    || st.session_locked
                {
                    return;
                }
                st.last_injected_clip = Some((hash, Instant::now()));
            }
            let _ = malus_de_common::clipboard::inject_remote("text/plain", content.as_bytes());
        }
        "kdeconnect.notification" => {
            let (allowed, phone_name) = {
                let st = shared.lock().unwrap();
                let ok = st.paired.contains_key(device_id)
                    && st.prefs.sync_notifications
                    && !st.session_locked;
                let name = st
                    .phones
                    .get(device_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "Android".to_string());
                (ok, name)
            };
            if !allowed {
                return;
            }
            let is_cancel = pkt
                .body
                .get("isCancel")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let is_silent = pkt
                .body
                .get("silent")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if is_cancel || is_silent {
                return;
            }
            let phone_notif_id = pkt
                .body
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let app_name = pkt
                .body
                .get("appName")
                .and_then(|v| v.as_str())
                .unwrap_or(&phone_name);
            let title = pkt.body.get("title").and_then(|v| v.as_str()).unwrap_or(app_name);
            let text = pkt
                .body
                .get("text")
                .or_else(|| pkt.body.get("ticker"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let reply_id = pkt
                .body
                .get("requestReplyId")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            let sh = Arc::clone(shared);
            let dev_id = device_id.to_string();
            let summary = format!("{app_name} ({phone_name}) — {title}");
            let body = text.to_string();
            std::thread::spawn(move || {
                if let Some(dbus_id) =
                    post_desktop_notification(&summary, &body, reply_id.is_some(), reply_id.as_ref().map(|_| "im.received"), 6000)
                {
                    sh.lock().unwrap().notif_map.insert(
                        dbus_id,
                        NotificationMapping {
                            device_id: dev_id,
                            phone_notif_id,
                            reply_id,
                        },
                    );
                }
            });
        }
        "kdeconnect.telephony" => {
            let phone = {
                let mut st = shared.lock().unwrap();
                if !st.paired.contains_key(device_id) || !st.prefs.sync_notifications {
                    return;
                }
                // Otra novedad de la llamada (contestada, colgada): deja de sonar.
                if let Some(id) = st.ringing.remove(device_id) {
                    std::thread::spawn(move || close_desktop_notification(id));
                }
                if st.session_locked {
                    return;
                }
                st.phones.get(device_id).map(|p| p.name.clone()).unwrap_or_else(|| "Android".to_string())
            };
            let Some(call) = Call::read(&pkt.body) else { return };
            let (sh, device) = (Arc::clone(shared), device_id.to_string());
            std::thread::spawn(move || {
                let (body, category, timeout) = match call.missed {
                    true => ("focus.call_missed", "call.unanswered", 6000),
                    false => ("focus.call_incoming", "call.incoming", 30_000),
                };
                let id = post_desktop_notification(&call.who, &tf(body, &[("phone", &phone)]), false, Some(category), timeout);
                if let Some(id) = id.filter(|_| !call.missed) {
                    sh.lock().unwrap().ringing.insert(device, id);
                }
            });
        }
        "kdeconnect.mpris" => {
            let mut st = shared.lock().unwrap();
            if !st.paired.contains_key(device_id) || !st.prefs.sync_media {
                return;
            }
            if let Some(p) = st.phones.get_mut(device_id) {
                if let Some(t) = pkt.body.get("title").and_then(|v| v.as_str()) {
                    p.now_playing_title = Some(t.to_string());
                }
                if let Some(a) = pkt.body.get("artist").and_then(|v| v.as_str()) {
                    p.now_playing_artist = Some(a.to_string());
                }
                if let Some(pl) = pkt.body.get("isPlaying").and_then(|v| v.as_bool()) {
                    p.now_playing_playing = pl;
                }
            }
        }
        "kdeconnect.share.request" => {
            let (allowed, downloads_dir, peer_ip, cert_paths) = {
                let st = shared.lock().unwrap();
                let ok = st.paired.contains_key(device_id);
                let ip = st.phones.get(device_id).and_then(|p| p.live.as_ref().map(|l| l.peer_ip));
                (
                    ok,
                    st.downloads_dir.clone(),
                    ip,
                    st.cert_path.clone().zip(st.key_path.clone()),
                )
            };
            if !allowed {
                return;
            }
            if let Some(url) = pkt.body.get("url").and_then(|v| v.as_str()) {
                if malus_de_common::graft::is_valid_graft_url(url) {
                    notify_phone("Enlace recibido del teléfono", url);
                    let _ = Command::new("xdg-open")
                        .arg(url)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn();
                }
                return;
            }
            if let (Some(filename), Some(size), Some(port), Some(ip), Some(certs)) = (
                pkt.body.get("filename").and_then(|v| v.as_str()),
                pkt.payload_size.filter(|&s| s > 0 && (s as u64) <= MAX_SHARE_PAYLOAD_BYTES),
                pkt.payload_transfer_info
                    .as_ref()
                    .and_then(|v| v.get("port"))
                    .and_then(|v| v.as_u64())
                    .map(|p| p as u16),
                peer_ip,
                cert_paths,
            ) {
                let fname = sanitize_filename_flat(filename);
                let fp = peer_fp.to_string();
                std::thread::spawn(move || {
                    if let Ok(saved) =
                        receive_kdeconnect_payload(ip, port, &certs, &fp, &downloads_dir, &fname, size as u64)
                    {
                        notify_phone(
                            "Archivo recibido del teléfono",
                            &format!("Guardado en {}", saved.display()),
                        );
                    }
                });
            }
        }
        _ => {}
    }
}

/// Una llamada que suena en el teléfono o que se ha perdido.
#[derive(Debug, PartialEq, Eq)]
struct Call {
    who: String,
    missed: bool,
}

impl Call {
    fn read(body: &serde_json::Value) -> Option<Self> {
        let text = |key: &str| body.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty());
        if body.get("isCancel").and_then(|v| v.as_bool()).unwrap_or(false) {
            return None;
        }
        let missed = match text("event")? {
            "ringing" => false,
            "missedCall" => true,
            _ => return None,
        };
        let who = text("contactName").or_else(|| text("phoneNumber")).unwrap_or(t("focus.call_unknown"));
        Some(Self { who: who.chars().take(120).collect(), missed })
    }
}

fn close_desktop_notification(id: u32) {
    let Ok(conn) = malus_de_common::dbus::session_blocking() else { return };
    let name = "org.freedesktop.Notifications";
    let _ = conn.call_method(Some(name), "/org/freedesktop/Notifications", Some(name), "CloseNotification", &id);
}

fn post_desktop_notification(summary: &str, body: &str, with_reply: bool, category: Option<&str>, timeout: i32) -> Option<u32> {
    let conn = malus_de_common::dbus::session_blocking().ok()?;
    let actions: Vec<&str> = if with_reply {
        vec!["inline-reply", "Responder"]
    } else {
        Vec::new()
    };
    let hints: HashMap<&str, zbus::zvariant::Value<'_>> = category.map(|c| ("category", c.into())).into_iter().collect();
    let reply = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "Teléfono Android",
                0u32,
                "phone-symbolic",
                summary,
                body,
                actions,
                hints,
                timeout,
            ),
        )
        .ok()?;
    reply.body().deserialize::<u32>().ok()
}

fn start_notification_signal_listener(
    shared: Arc<Mutex<KdeConnectShared>>,
    running: Arc<AtomicBool>,
) {
    // Suscriptor a `NotificationReplied` (inline-reply de crates/notifications)
    let sh_rep = Arc::clone(&shared);
    let run_rep = Arc::clone(&running);
    std::thread::spawn(move || {
        let Ok(conn) = malus_de_common::dbus::session_blocking() else {
            return;
        };
        let Ok(proxy) = zbus::blocking::Proxy::new(
            &conn,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        ) else {
            return;
        };
        let Ok(stream) = proxy.receive_signal("NotificationReplied") else {
            return;
        };
        for msg in stream {
            if !run_rep.load(Ordering::SeqCst) {
                break;
            }
            if let Ok((id, text)) = msg.body().deserialize::<(u32, String)>() {
                let maybe = {
                    let st = sh_rep.lock().unwrap();
                    st.notif_map.get(&id).and_then(|m| {
                        let reply_id = m.reply_id.clone()?;
                        let tx = st.phones.get(&m.device_id)?.live.as_ref()?.tx.clone();
                        Some((tx, reply_id))
                    })
                };
                if let Some((tx, reply_id)) = maybe {
                    let _ = tx.try_send(NetworkPacket::new_notification_reply(&reply_id, &text));
                }
            }
        }
    });

    // Suscriptor a `NotificationClosed` para descartar la notificación también en el teléfono.
    let sh_cls = Arc::clone(&shared);
    let run_cls = Arc::clone(&running);
    std::thread::spawn(move || {
        let Ok(conn) = malus_de_common::dbus::session_blocking() else {
            return;
        };
        let Ok(proxy) = zbus::blocking::Proxy::new(
            &conn,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        ) else {
            return;
        };
        let Ok(stream) = proxy.receive_signal("NotificationClosed") else {
            return;
        };
        for msg in stream {
            if !run_cls.load(Ordering::SeqCst) {
                break;
            }
            if let Ok((id, reason)) = msg.body().deserialize::<(u32, u32)>() {
                // reason == 2: descartada explícitamente por el usuario.
                let mapping = sh_cls.lock().unwrap().notif_map.remove(&id);
                if reason == 2 {
                    if let Some(m) = mapping {
                        if !m.phone_notif_id.is_empty() {
                            let tx = sh_cls
                                .lock()
                                .unwrap()
                                .phones
                                .get(&m.device_id)
                                .and_then(|p| p.live.as_ref().map(|l| l.tx.clone()));
                            if let Some(tx) = tx {
                                let _ = tx.try_send(NetworkPacket::new_notification_cancel(
                                    &m.phone_notif_id,
                                ));
                            }
                        }
                    }
                }
            }
        }
    });
}

fn receive_kdeconnect_payload(
    ip: IpAddr,
    port: u16,
    cert_paths: &(PathBuf, PathBuf),
    expected_fp: &str,
    downloads_dir: &Path,
    filename: &str,
    size: u64,
) -> Result<PathBuf, String> {
    let tcp = TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(8))
        .map_err(|e| e.to_string())?;
    let (tls, _, _) = upgrade_tls_client(tcp, cert_paths, Some(expected_fp))?;
    let mut reader = SendGioInput(tls.input_stream(), tls.clone());
    fs::create_dir_all(downloads_dir).map_err(|e| e.to_string())?;
    let dest = unique_flat_path(downloads_dir, filename);
    let tmp = downloads_dir.join(format!(".kdeconnect-{}.part", unix_now_i64()));
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    let mut remaining = size;
    let mut buf = [0u8; 64 * 1024];
    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        match reader.read(&mut buf[..want]) {
            Ok(0) => {
                let _ = fs::remove_file(&tmp);
                return Err("Transferencia incompleta".to_string());
            }
            Ok(n) => {
                if out.write_all(&buf[..n]).is_err() {
                    let _ = fs::remove_file(&tmp);
                    return Err("Error escribiendo archivo".to_string());
                }
                remaining -= n as u64;
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e.to_string());
            }
        }
    }
    let _ = out.flush();
    fs::rename(&tmp, &dest).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })?;
    Ok(dest)
}

// =========================================================================
// TLS, identidad, persistencia 0600 y helpers
// =========================================================================

#[allow(dead_code)]
struct SendGioInput(gio::InputStream, gio::TlsConnection);
unsafe impl Send for SendGioInput {}

impl Read for SendGioInput {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0
            .read(buf, gio::Cancellable::NONE)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))
    }
}

#[allow(dead_code)]
struct SendGioOutput(gio::OutputStream, gio::TlsConnection);
unsafe impl Send for SendGioOutput {}

impl Write for SendGioOutput {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .write(buf, gio::Cancellable::NONE)
            .map(|n| n.max(0) as usize)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0
            .flush(gio::Cancellable::NONE)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))
    }
}

fn cert_der_and_sha256(cert: &gio::TlsCertificate) -> Option<(Vec<u8>, String)> {
    let der = cert.certificate()?.to_vec();
    let fp = sha256_hex(&der).to_uppercase();
    Some((der, fp))
}

/// Clave de verificación humana compartida entre dos certificados (simétrica en orden).
pub fn compute_verification_key(der_a: &[u8], der_b: &[u8]) -> String {
    let mut hasher = Sha256::new();
    if der_a <= der_b {
        hasher.update(der_a);
        hasher.update(der_b);
    } else {
        hasher.update(der_b);
        hasher.update(der_a);
    }
    let digest = hasher.finalize();
    format!(
        "{:02X}{:02X} {:02X}{:02X}",
        digest[0], digest[1], digest[2], digest[3]
    )
}

fn upgrade_tls_server(
    tcp: TcpStream,
    cert_paths: &(PathBuf, PathBuf),
    expected_fp: Option<&str>,
) -> Result<(gio::TlsConnection, String, Vec<u8>), String> {
    let cert = gio::TlsCertificate::from_files(&cert_paths.0, &cert_paths.1)
        .map_err(|e| e.to_string())?;
    let raw_fd = tcp.into_raw_fd();
    let socket = unsafe { gio::Socket::from_fd(raw_fd).map_err(|e| e.to_string())? };
    socket.set_timeout(15);
    let conn = socket.connection_factory_create_connection();
    let tls = gio::TlsServerConnection::new(&conn, Some(&cert)).map_err(|e| e.to_string())?;
    tls.set_authentication_mode(gio::TlsAuthenticationMode::Required);
    tls.connect_accept_certificate(|_, _, _| true);
    tls.handshake(gio::Cancellable::NONE)
        .map_err(|e| e.to_string())?;
    let (der, fp) = tls
        .peer_certificate()
        .as_ref()
        .and_then(cert_der_and_sha256)
        .ok_or_else(|| "El teléfono no presentó certificado TLS".to_string())?;
    if let Some(exp) = expected_fp {
        if !fp.eq_ignore_ascii_case(exp) {
            return Err("Huella TLS de KDE Connect no coincide".to_string());
        }
    }
    Ok((tls.upcast(), fp, der))
}

fn wrap_tls_server_verified(
    tcp: TcpStream,
    cert_paths: &(PathBuf, PathBuf),
    expected_fp: Option<&str>,
) -> Result<SendGioOutput, String> {
    let (tls, _, _) = upgrade_tls_server(tcp, cert_paths, expected_fp)?;
    Ok(SendGioOutput(tls.output_stream(), tls))
}

fn upgrade_tls_client(
    tcp: TcpStream,
    cert_paths: &(PathBuf, PathBuf),
    expected_fp: Option<&str>,
) -> Result<(gio::TlsConnection, String, Vec<u8>), String> {
    let cert = gio::TlsCertificate::from_files(&cert_paths.0, &cert_paths.1)
        .map_err(|e| e.to_string())?;
    let raw_fd = tcp.into_raw_fd();
    let socket = unsafe { gio::Socket::from_fd(raw_fd).map_err(|e| e.to_string())? };
    socket.set_timeout(15);
    let conn = socket.connection_factory_create_connection();
    let tls = gio::TlsClientConnection::new(&conn, None::<&gio::SocketConnectable>)
        .map_err(|e| e.to_string())?;
    tls.set_certificate(&cert);
    tls.connect_accept_certificate(|_, _, _| true);
    tls.handshake(gio::Cancellable::NONE)
        .map_err(|e| e.to_string())?;
    let (der, fp) = tls
        .peer_certificate()
        .as_ref()
        .and_then(cert_der_and_sha256)
        .ok_or_else(|| "El teléfono no presentó certificado TLS".to_string())?;
    if let Some(exp) = expected_fp {
        if !fp.eq_ignore_ascii_case(exp) {
            return Err("Huella TLS de KDE Connect no coincide".to_string());
        }
    }
    Ok((tls.upcast(), fp, der))
}

fn detect_kdeconnect_conflict() -> Option<String> {
    let Ok(conn) = malus_de_common::dbus::session_blocking() else {
        return None;
    };
    let reply = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &("org.kde.kdeconnect",),
        )
        .ok()?;
    if reply.body().deserialize::<bool>().unwrap_or(false) {
        Some(
            "Se detectó kdeconnectd o GSConnect en ejecución (`org.kde.kdeconnect`). Malus DE desactivó su motor KDE Connect para no conflictuar por el puerto 1716."
                .to_string(),
        )
    } else {
        None
    }
}

fn bind_kdeconnect_tcp_port() -> Option<(TcpListener, u16)> {
    for port in KDECONNECT_TCP_PORT_MIN..=KDECONNECT_TCP_PORT_MAX {
        if let Ok(listener) = TcpListener::bind(("0.0.0.0", port)) {
            return Some((listener, port));
        }
    }
    None
}

fn ensure_kdeconnect_identity(
    data_dir: &Path,
) -> (String, Option<PathBuf>, Option<PathBuf>, Vec<u8>) {
    let _ = fs::create_dir_all(data_dir);
    let id_path = data_dir.join("kdeconnect_id");
    let device_id = fs::read_to_string(&id_path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| is_valid_kdeconnect_id(s))
        .unwrap_or_else(|| {
            let mut b = [0u8; 16];
            let _ = getrandom::getrandom(&mut b);
            let id = format!(
                "{:02x}{:02x}{:02x}{:02x}_{:02x}{:02x}_{:02x}{:02x}_{:02x}{:02x}_{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
                b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
            );
            let _ = fs::write(&id_path, &id);
            id
        });

    let cert_path = data_dir.join("kdeconnect_cert.pem");
    let key_path = data_dir.join("kdeconnect_key.pem");
    if !cert_path.is_file() || !key_path.is_file() {
        let subj = format!("/CN={device_id}");
        let ok = Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-sha256",
                "-nodes",
                "-days",
                "3650",
                "-subj",
                &subj,
                "-keyout",
                &key_path.to_string_lossy(),
                "-out",
                &cert_path.to_string_lossy(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            let _ = fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600));
            let _ = fs::set_permissions(&cert_path, fs::Permissions::from_mode(0o600));
        }
    }

    if let Ok(cert) = gio::TlsCertificate::from_files(&cert_path, &key_path) {
        if let Some((der, _)) = cert_der_and_sha256(&cert) {
            return (device_id, Some(cert_path), Some(key_path), der);
        }
    }
    (device_id, None, None, Vec::new())
}

pub fn load_paired_devices(data_dir: &Path) -> HashMap<String, StoredKdeConnectDevice> {
    let path = data_dir.join(KDECONNECT_DEVICES_FILE);
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str::<Vec<StoredKdeConnectDevice>>(&raw)
        .unwrap_or_default()
        .into_iter()
        .filter(|d| is_valid_kdeconnect_id(&d.device_id) && !d.cert_fingerprint.is_empty())
        .map(|d| (d.device_id.clone(), d))
        .collect()
}

pub fn save_paired_devices(
    data_dir: &Path,
    map: &HashMap<String, StoredKdeConnectDevice>,
) {
    let _ = fs::create_dir_all(data_dir);
    let mut list: Vec<&StoredKdeConnectDevice> = map.values().collect();
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    let Ok(json) = serde_json::to_vec_pretty(&list) else {
        return;
    };
    let path = data_dir.join(KDECONNECT_DEVICES_FILE);
    let tmp = path.with_extension("json.tmp");
    if let Ok(mut f) = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
    {
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
        if f.write_all(&json).is_ok() && f.sync_all().is_ok() {
            let _ = fs::rename(&tmp, &path);
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }
}

fn default_link_data_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        PathBuf::from(xdg).join("malus-de/link")
    } else {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".local/share/malus-de/link")
    }
}

fn unix_now_i64() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn sanitize_filename_flat(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archivo");
    let clean: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\')
        .take(160)
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "archivo-telefono".to_string()
    } else {
        clean
    }
}

fn unique_flat_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("archivo");
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    for i in 2..=999 {
        let cand = if ext.is_empty() {
            dir.join(format!("{stem} ({i})"))
        } else {
            dir.join(format!("{stem} ({i}).{ext}"))
        };
        if !cand.exists() {
            return cand;
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_that_rings_is_read() {
        let read = |body: serde_json::Value| Call::read(&body);
        let ringing = serde_json::json!({ "event": "ringing", "contactName": "Ana", "phoneNumber": "555-0100" });
        assert_eq!(read(ringing), Some(Call { who: "Ana".into(), missed: false }));
        let missed = serde_json::json!({ "event": "missedCall", "contactName": "", "phoneNumber": "555-0100" });
        assert_eq!(read(missed), Some(Call { who: "555-0100".into(), missed: true }));
        assert_eq!(read(serde_json::json!({ "event": "ringing", "contactName": "Ana", "isCancel": true })), None);
        assert_eq!(read(serde_json::json!({ "event": "talking", "contactName": "Ana" })), None);
        assert!(!read(serde_json::json!({ "event": "ringing" })).unwrap().who.is_empty());
    }

    #[test]
    fn verification_key_is_symmetric_and_paired_storage_uses_0600() {
        let a = b"cert-der-alpha";
        let b = b"cert-der-beta";
        assert_eq!(compute_verification_key(a, b), compute_verification_key(b, a));
        assert_eq!(compute_verification_key(a, b).len(), 9);

        let dir = std::env::temp_dir().join(format!("malus-kdc-store-{}", std::process::id()));
        let mut map = HashMap::new();
        map.insert(
            "pixel_device_1".to_string(),
            StoredKdeConnectDevice {
                device_id: "pixel_device_1".into(),
                name: "Pixel 9".into(),
                device_type: "phone".into(),
                cert_fingerprint: "AABBCCDD".into(),
                added: 12345,
            },
        );
        save_paired_devices(&dir, &map);
        let mode = fs::metadata(dir.join(KDECONNECT_DEVICES_FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(load_paired_devices(&dir), map);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kdeconnect_tls_loopback_pairing_battery_and_spoof_rejection() {
        let dir = std::env::temp_dir().join(format!("malus-kdc-e2e-{}", std::process::id()));
        let desk_dir = dir.join("desk");
        let phone_dir = dir.join("phone");
        let rogue_dir = dir.join("rogue");
        let dl = dir.join("dl");
        fs::create_dir_all(&dl).unwrap();

        let running = Arc::new(AtomicBool::new(true));
        let desk = KdeConnectEngine::start_with_data_dir(
            "Escritorio".into(),
            dl.clone(),
            desk_dir.clone(),
            Arc::clone(&running),
            false,
        );

        let (phone_id, p_cert, p_key, p_der) = ensure_kdeconnect_identity(&phone_dir);
        let p_certs = (p_cert.unwrap(), p_key.unwrap());
        let p_fp = sha256_hex(&p_der).to_uppercase();

        let (_, r_cert, r_key, _) = ensure_kdeconnect_identity(&rogue_dir);
        let r_certs = (r_cert.unwrap(), r_key.unwrap());

        // Levantar listener TCP efímero para `desk` simulando conexión entrante del teléfono.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let sh_srv = Arc::clone(&desk.shared);
        let srv = std::thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((tcp, addr)) = listener.accept() {
                    let sh = Arc::clone(&sh_srv);
                    std::thread::spawn(move || handle_incoming_tcp_connection(sh, tcp, addr.ip()));
                }
            }
        });

        // 1. Teléfono real se conecta, envía identidad, sube a TLS, pide emparejamiento y manda batería.
        let mut tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let ident = NetworkPacket::new_identity(&phone_id, "Pixel Test", Some(1716));
        tcp.write_all(&ident.to_wire_line().unwrap()).unwrap();
        tcp.flush().unwrap();

        let (tls, _, _) = upgrade_tls_server(tcp, &p_certs, None).unwrap();
        let mut phone_out = SendGioOutput(tls.output_stream(), tls.clone());
        let pair_req = NetworkPacket::new_pair(true);
        phone_out.write_all(&pair_req.to_wire_line().unwrap()).unwrap();
        phone_out.flush().unwrap();

        // Esperar brevemente a que desk registre la solicitud pendiente y la acepte.
        std::thread::sleep(Duration::from_millis(120));
        assert!(desk.accept_pair(&phone_id).unwrap());

        let bat_pkt = NetworkPacket::new(
            "kdeconnect.battery",
            serde_json::json!({ "currentCharge": 82, "isCharging": true }),
        );
        phone_out.write_all(&bat_pkt.to_wire_line().unwrap()).unwrap();
        phone_out.flush().unwrap();
        std::thread::sleep(Duration::from_millis(100));

        let st = desk.status();
        let dev = st
            .devices
            .iter()
            .find(|d| d.device_id == phone_id)
            .expect("teléfono debe aparecer");
        assert!(dev.paired);
        assert_eq!(dev.cert_fingerprint, p_fp);
        assert_eq!(dev.battery_charge, 82);
        assert!(dev.battery_charging);

        drop(phone_out);
        drop(tls);
        std::thread::sleep(Duration::from_millis(80));

        // 2. Un atacante con otro certificado anuncia el mismo `phone_id`: el handshake TLS debe fallar.
        let mut rogue_tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        rogue_tcp.write_all(&ident.to_wire_line().unwrap()).unwrap();
        rogue_tcp.flush().unwrap();
        let _ = upgrade_tls_server(rogue_tcp, &r_certs, None);
        std::thread::sleep(Duration::from_millis(120));
        assert!(desk.paired_connected_devices().is_empty());

        running.store(false, Ordering::SeqCst);
        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }
}

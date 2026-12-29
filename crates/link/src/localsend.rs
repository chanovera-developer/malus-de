use crate::airdrop::{ask_airdrop, notify_airdrop, AirDropMode};
use crate::graft::{
    sha256_hex, unix_now_secs, GraftClipboardDto, GraftFileRequest, GraftState,
};
use crate::graft_pairing::{
    decode_hex, encode_hex, load_my_devices, normalize_code, save_my_devices, sorted_my_devices,
    ClientPairingState, PairFinishRequest, PairFinishResponse, PairStartRequest,
    PairStartResponse, PairingWindow,
};
use gio::prelude::*;
use malus_de_common::graft::{
    is_desktop_entry_path, is_valid_graft_url, resolve_portable_path, write_graft_handoff_file,
    GraftActivity, GraftTarget, MyDevice, RemoteGraftOffer, MAX_UNIVERSAL_CLIPBOARD_BYTES,
};
use malus_de_common::i18n::{t, tf};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::fd::IntoRawFd;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

pub const LOCALSEND_MULTICAST_V4: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
pub const LOCALSEND_DEFAULT_PORT: u16 = 53317;
pub const LOCALSEND_PROTOCOL_VERSION: &str = "2.1";
pub const LOCALSEND_PEER_PREFIX: &str = "localsend:";
const PEER_TTL_SECS: u64 = 55;
const SESSION_TTL_SECS: u64 = 1800;
/// Límites de recepción (ADR 0024, M2).
const MAX_INCOMING_SESSIONS: usize = 4;
const MAX_FILES_PER_SESSION: usize = 1000;
/// Espacio que se deja libre en el disco de Descargas.
const FREE_SPACE_MARGIN_BYTES: u64 = 1 << 30;
/// Tiempo para aceptar una transferencia en «Todos»; después se rechaza.
const ACCEPT_PROMPT_TIMEOUT: Duration = Duration::from_secs(60);
/// Nombres de archivo que se enseñan en la pregunta.
const PROMPT_LISTED_FILES: usize = 3;
/// Búsqueda equipo por equipo, para redes que no dejan pasar el multicast (puntos de acceso de
/// móvil): conexiones a la vez, espera por equipo y descanso mínimo entre dos búsquedas.
const SWEEP_THREADS: usize = 128;
const SWEEP_CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
const SWEEP_MIN_INTERVAL: Duration = Duration::from_secs(20);
/// Un equipo que lleva este tiempo callado se consulta directamente antes de olvidarlo.
const PEER_QUIET_SECS: u64 = 20;
/// Tamaño máximo permitido para descargar un archivo ofrecido por Graft al pulsar el icono.
const MAX_GRAFT_FILE_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;

fn default_version() -> String {
    LOCALSEND_PROTOCOL_VERSION.to_string()
}

fn default_port() -> u16 {
    LOCALSEND_DEFAULT_PORT
}

fn default_protocol() -> String {
    "https".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnouncementDto {
    pub alias: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_type: Option<String>,
    pub fingerprint: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_protocol")]
    pub protocol: String,
    #[serde(default)]
    pub download: bool,
    #[serde(default)]
    pub announce: bool,
    /// Contador monótono de actividad de Graft (nunca incluye títulos, rutas ni URLs; ADR 0018 §5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graft_seq: Option<u64>,
    /// Contador monótono del Portapapeles Universal (nunca incluye datos; ADR 0018 §7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_seq: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InfoResponseDto {
    pub alias: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_type: Option<String>,
    pub fingerprint: String,
    #[serde(default)]
    pub download: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDto {
    pub id: String,
    pub file_name: String,
    pub size: u64,
    pub file_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareUploadRequest {
    pub info: AnnouncementDto,
    pub files: HashMap<String, FileDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareUploadResponse {
    pub session_id: String,
    pub files: HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct LocalSendPeer {
    pub id: String,
    pub fingerprint: String,
    pub alias: String,
    pub device_model: String,
    pub device_type: String,
    pub ip: IpAddr,
    pub port: u16,
    pub protocol: String,
    pub last_seen: Instant,
}

impl LocalSendPeer {
    pub fn display_subtitle(&self) -> String {
        let model = if !self.device_model.is_empty() {
            self.device_model.as_str()
        } else if !self.device_type.is_empty() {
            self.device_type.as_str()
        } else {
            "LocalSend"
        };
        format!("LocalSend · {}", model)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UploadState {
    Pending,
    InProgress,
    Completed,
    Failed,
}

#[derive(Debug, Clone)]
struct PendingFile {
    file_name: String,
    /// Tamaño declarado en `prepare-upload`: no se acepta ni un byte más (ADR 0024, M2).
    size: u64,
    token: String,
    state: UploadState,
}

#[derive(Debug, Clone)]
struct IncomingSession {
    sender_alias: String,
    created_at: Instant,
    files: HashMap<String, PendingFile>,
}

type SpatialTunnelHandler = Arc<dyn Fn(LinkStream, Vec<u8>, &str) + Send + Sync>;

struct LocalSendShared {
    mode: AirDropMode,
    /// Expiración automática de 10 minutos del modo «Todos» (ADR 0024, A7).
    everyone_until: Option<Instant>,
    /// Ventana breve durante un escaneo iniciado por el usuario para aceptar respuestas `/register`.
    scan_active_until: Option<Instant>,
    /// Inicio de la última búsqueda equipo por equipo ([`sweep_local_network`]).
    last_sweep: Option<Instant>,
    alias: String,
    device_model: String,
    fingerprint: String,
    port: u16,
    protocol: String,
    downloads_dir: PathBuf,
    cert_path: Option<PathBuf>,
    key_path: Option<PathBuf>,
    peers: HashMap<String, LocalSendPeer>,
    sessions: HashMap<String, IncomingSession>,
    /// Hay una pregunta «¿Aceptar?» en pantalla: otra oferta espera su turno con 409.
    prompt_active: bool,
    /// Pregunta al usuario: [`ask_airdrop`] (notificación con botones); las pruebas ponen
    /// una que responde sola.
    ask_user: AskUserFn,
    /// Carpeta de `trusted_peers.json`. Las pruebas usan una propia: con la del usuario le
    /// borraban los contactos.
    data_dir: PathBuf,
    /// Contactos por huella.
    contacts: HashMap<String, LinkContact>,
    /// Equipos propios emparejados por SPAKE2 (`my_devices.json`, separado de `contacts`).
    my_devices: HashMap<String, MyDevice>,
    /// Ventana efímera de emparejamiento de 6 dígitos (solo activa cuando el usuario lo pide).
    pairing: Option<PairingWindow>,
    /// Estado de actividad y Portapapeles Universal de Graft (ADR 0018).
    graft: GraftState,
    /// Manejador de túneles de Continuidad Espacial (`/api/malus/v1/graft/spatial`, ADR 0025).
    spatial_handler: Option<SpatialTunnelHandler>,
    last_received_files: Vec<String>,
    last_error: Option<String>,
}

impl LocalSendShared {
    /// Devuelve el modo activo aplicando la caducidad de 10 minutos de `Everyone` (ADR 0024, A7).
    /// En modo hermético, o con PollenDrop bloqueado en Tiempo en pantalla, no se recibe nada, sin cambiar lo que eligió el usuario.
    fn effective_mode(&mut self) -> AirDropMode {
        if crate::nothing_gets_in() {
            return AirDropMode::Off;
        }
        if self.mode == AirDropMode::Everyone {
            if let Some(until) = self.everyone_until {
                if Instant::now() >= until {
                    info!("🔒 [LocalSend] Modo 'Todos' expirado automáticamente tras 10 minutos");
                    self.mode = AirDropMode::Off;
                    self.everyone_until = None;
                }
            }
        }
        self.mode
    }

    fn allows_register(&mut self) -> bool {
        if self.effective_mode() != AirDropMode::Off {
            return true;
        }
        self.scan_active_until
            .is_some_and(|until| Instant::now() < until)
    }

    /// Apunta como contacto a un equipo que aceptó un envío, o actualiza su nombre. Sin HTTPS no
    /// hay certificado con el que reconocerlo después, así que no se apunta.
    fn remember_contact(&mut self, peer: &LocalSendPeer) {
        if peer.fingerprint.is_empty() || !peer.protocol.eq_ignore_ascii_case("https") {
            return;
        }
        let added = match self.contacts.get(&peer.fingerprint) {
            Some(known) if known.added > 0 => known.added,
            _ => SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
        };
        self.store_contact(peer, added);
    }

    /// Pone al día el nombre de un contacto al que se acaba de ver con su certificado.
    fn refresh_contact(&mut self, peer: &LocalSendPeer) {
        if let Some(added) = self.contacts.get(&peer.fingerprint).map(|c| c.added) {
            self.store_contact(peer, added);
        }
    }

    fn store_contact(&mut self, peer: &LocalSendPeer, added: u64) {
        let contact = LinkContact {
            fingerprint: peer.fingerprint.clone(),
            alias: peer.alias.clone(),
            device_model: peer.device_model.clone(),
            device_type: peer.device_type.clone(),
            added,
        };
        if self.contacts.get(&peer.fingerprint) != Some(&contact) {
            self.contacts.insert(contact.fingerprint.clone(), contact);
            self.save_contacts();
        }
    }

    fn save_contacts(&self) {
        if let Err(err) = save_contacts(&self.data_dir, &sorted_contacts(&self.contacts)) {
            warn!("⚠️ [LocalSend] No se pudo guardar la lista de contactos: {}", err);
        }
    }

    fn is_my_device(&self, fingerprint: &str) -> bool {
        self.my_devices
            .keys()
            .any(|fp| fingerprints_match(fp, fingerprint))
    }

    fn my_device_by_fp(&self, fingerprint: &str) -> Option<&MyDevice> {
        self.my_devices
            .iter()
            .find(|(fp, _)| fingerprints_match(fp, fingerprint))
            .map(|(_, dev)| dev)
    }

    fn store_my_device(&mut self, device: MyDevice) {
        self.my_devices.insert(device.fingerprint.clone(), device);
        self.save_my_devices();
    }

    fn save_my_devices(&self) {
        if let Err(err) = save_my_devices(&self.data_dir, &sorted_my_devices(&self.my_devices)) {
            warn!("⚠️ [Graft] No se pudo guardar my_devices.json: {}", err);
        }
    }

    fn allows_graft_multicast(&self) -> bool {
        (self.graft.enabled && !self.my_devices.is_empty())
            || self.pairing.as_ref().is_some_and(|w| w.is_active())
    }
}

/// Equipo al que se puede recibir en «Sólo contactos»: aceptó algo que le enviamos por HTTPS, así
/// que su huella es la de su certificado. Se guarda en `trusted_peers.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkContact {
    pub fingerprint: String,
    /// Vacío en los contactos guardados antes de apuntar el nombre, hasta que se les vuelva a ver.
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub device_model: String,
    #[serde(default)]
    pub device_type: String,
    /// Fecha en segundos Unix; `0` si no se sabe.
    #[serde(default)]
    pub added: u64,
}

/// Tope de conexiones HTTP simultáneas en el servidor LocalSend (ADR 0024, M7).
const MAX_CONCURRENT_HTTP: usize = 16;
/// Tope de respuestas salientes simultáneas a anuncios UDP multicast (ADR 0024, M7).
const MAX_CONCURRENT_MCAST_REPLIES: usize = 8;
/// Máximo de pares almacenados en memoria para evitar agotamiento por UDP spoofing (ADR 0024, M7).
const MAX_PEERS: usize = 256;
/// Tiempo máximo permitido para recibir las cabeceras HTTP completas (anti-Slowloris).
const MAX_HEADER_DURATION: Duration = Duration::from_secs(10);
/// Máximo de líneas vacías seguidas en transfer-encoding chunked.
const MAX_EMPTY_CHUNK_LINES: usize = 8;

static ACTIVE_HTTP_CONNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static ACTIVE_MCAST_REPLIES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

struct SlotGuard {
    counter: &'static std::sync::atomic::AtomicUsize,
}

impl SlotGuard {
    fn try_acquire(
        counter: &'static std::sync::atomic::AtomicUsize,
        limit: usize,
    ) -> Option<Self> {
        let mut cur = counter.load(Ordering::Relaxed);
        loop {
            if cur >= limit {
                return None;
            }
            match counter.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(Self { counter }),
                Err(next) => cur = next,
            }
        }
    }
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct LocalSendEngine {
    shared: Arc<Mutex<LocalSendShared>>,
    running: Arc<AtomicBool>,
}

impl LocalSendEngine {
    pub fn start(
        alias: String,
        downloads_dir: PathBuf,
        running: Arc<AtomicBool>,
    ) -> Arc<Self> {
        let _ = fs::create_dir_all(&downloads_dir);
        let data_dir = resolve_link_data_dir();
        let _ = fs::create_dir_all(&data_dir);

        let (fingerprint, cert_path, key_path, protocol) = ensure_tls_identity(&data_dir);
        let contacts = load_contacts(&data_dir);
        let my_devices = load_my_devices(&data_dir);

        // Bind del servidor TCP LocalSend (53317 o puerto efímero si ya está ocupado). Se insiste un
        // momento: puede tenerlo aún el proceso anterior, que se estaba cerrando por falta de uso.
        let listener = (0..4)
            .find_map(|attempt| {
                if attempt > 0 {
                    std::thread::sleep(Duration::from_millis(40));
                }
                TcpListener::bind(("0.0.0.0", LOCALSEND_DEFAULT_PORT)).ok()
            })
            .map_or_else(|| TcpListener::bind(("0.0.0.0", 0)), Ok);
        let (listener_opt, bound_port) = match listener {
            Ok(l) => {
                let p = l
                    .local_addr()
                    .map(|a| a.port())
                    .unwrap_or(LOCALSEND_DEFAULT_PORT);
                let _ = l.set_nonblocking(true);
                (Some(l), p)
            }
            Err(err) => {
                warn!("⚠️ [LocalSend] No se pudo abrir servidor TCP: {}", err);
                (None, LOCALSEND_DEFAULT_PORT)
            }
        };

        let shared = Arc::new(Mutex::new(LocalSendShared {
            mode: AirDropMode::Off,
            everyone_until: None,
            scan_active_until: None,
            last_sweep: None,
            alias,
            device_model: "Malus DE".to_string(),
            fingerprint: fingerprint.clone(),
            port: bound_port,
            protocol: protocol.clone(),
            downloads_dir,
            cert_path,
            key_path,
            peers: HashMap::new(),
            sessions: HashMap::new(),
            prompt_active: false,
            ask_user: ask_airdrop,
            data_dir,
            contacts,
            my_devices,
            pairing: None,
            graft: GraftState::default(),
            spatial_handler: None,
            last_received_files: Vec::new(),
            last_error: None,
        }));

        let engine = Arc::new(Self {
            shared: Arc::clone(&shared),
            running: Arc::clone(&running),
        });

        info!(
            "📡 [LocalSend] Motor v{} iniciado en {}://0.0.0.0:{} (fingerprint={}…)",
            LOCALSEND_PROTOCOL_VERSION,
            protocol,
            bound_port,
            &fingerprint[..fingerprint.len().min(12)]
        );

        // 1. Hilo servidor HTTP/HTTPS (acepta ambos protocolos en el mismo puerto)
        if let Some(tcp_listener) = listener_opt {
            let shared_srv = Arc::clone(&shared);
            let run_srv = Arc::clone(&running);
            std::thread::spawn(move || {
                run_http_server(tcp_listener, shared_srv, run_srv);
            });
        }

        // 2. Hilo escucha UDP Multicast 224.0.0.167:53317
        {
            let shared_mcast = Arc::clone(&shared);
            let run_mcast = Arc::clone(&running);
            std::thread::spawn(move || {
                run_multicast_listener(shared_mcast, run_mcast);
            });
        }

        // 3. Hilo anunciador periódico y limpieza de pares expirados
        {
            let shared_ann = Arc::clone(&shared);
            let run_ann = Arc::clone(&running);
            std::thread::spawn(move || {
                // Anuncio inicial rápido
                std::thread::sleep(Duration::from_millis(350));
                send_multicast_announcement(&shared_ann, true, false);
                let mut tick: u64 = 0;
                while run_ann.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_secs(2));
                    tick = tick.wrapping_add(1);
                    prune_stale_state(&shared_ann);
                    if tick % 6 == 0 {
                        let visible = {
                            let mut st = shared_ann.lock().unwrap();
                            st.effective_mode() != AirDropMode::Off || st.allows_graft_multicast()
                        };
                        if visible {
                            send_multicast_announcement(&shared_ann, true, false);
                            refresh_quiet_peers(&shared_ann);
                        }
                    }
                }
            });
        }

        engine
    }

    pub fn mode(&self) -> AirDropMode {
        self.shared.lock().unwrap().effective_mode()
    }

    pub fn set_mode(&self, mode: AirDropMode) {
        {
            let mut st = self.shared.lock().unwrap();
            st.mode = mode;
            st.everyone_until = if mode == AirDropMode::Everyone {
                Some(Instant::now() + Duration::from_secs(crate::airdrop::EVERYONE_DURATION_SECS))
            } else {
                None
            };
            st.last_error = None;
        }
        if mode != AirDropMode::Off {
            let shared_ref = Arc::clone(&self.shared);
            std::thread::spawn(move || {
                send_multicast_announcement(&shared_ref, true, false);
                // Presentarse también uno por uno: así aparecemos en los equipos a los que no
                // les llega el multicast.
                sweep_local_network(&shared_ref);
            });
        }
    }

    /// Si tiene que seguir en marcha aunque nadie lo use: visible para otros, con equipos propios
    /// enlazados, o a medias de emparejar, preguntar o recibir.
    pub fn needs_to_run(&self) -> bool {
        prune_stale_state(&self.shared);
        let mut st = self.shared.lock().unwrap();
        st.effective_mode() != AirDropMode::Off
            || !st.my_devices.is_empty()
            || st.pairing.as_ref().is_some_and(|w| w.is_active())
            || st.prompt_active
            || !st.sessions.is_empty()
            || ACTIVE_HTTP_CONNS.load(Ordering::Relaxed) > 0
    }

    pub fn port(&self) -> u16 {
        self.shared.lock().unwrap().port
    }

    pub fn protocol(&self) -> String {
        self.shared.lock().unwrap().protocol.clone()
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn peers(&self) -> Vec<LocalSendPeer> {
        prune_stale_state(&self.shared);
        let st = self.shared.lock().unwrap();
        let mut list: Vec<LocalSendPeer> = st.peers.values().cloned().collect();
        list.sort_by(|a, b| a.alias.to_lowercase().cmp(&b.alias.to_lowercase()));
        list
    }

    pub fn last_received_files(&self) -> Vec<String> {
        self.shared.lock().unwrap().last_received_files.clone()
    }

    pub fn last_error(&self) -> Option<String> {
        self.shared.lock().unwrap().last_error.clone()
    }

    pub fn set_last_error(&self, error: Option<String>) {
        self.shared.lock().unwrap().last_error = error;
    }

    /// Envía un anuncio multicast de descubrimiento (incluso si estamos en modo Off,
    /// para descubrir otros equipos que sí están visibles) y espera brevemente respuestas.
    /// Si nadie contesta, pregunta a cada equipo de la red ([`sweep_local_network`]).
    pub fn scan_peers(&self, wait_seconds: u32) -> Vec<LocalSendPeer> {
        let clamped = wait_seconds.clamp(1, 5);
        {
            let mut st = self.shared.lock().unwrap();
            st.scan_active_until = Some(Instant::now() + Duration::from_secs(clamped as u64 + 6));
        }
        send_multicast_announcement(&self.shared, true, true);
        refresh_quiet_peers(&self.shared);
        let wait_ms = (clamped as u64) * 450;
        let step = 150;
        let mut waited = 0;
        while waited < wait_ms && self.running.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(step));
            waited += step;
            if waited == 450 {
                send_multicast_announcement(&self.shared, true, true);
            }
        }
        let found = self.peers();
        if !found.is_empty() {
            return found;
        }
        sweep_local_network(&self.shared);
        self.peers()
    }

    pub fn has_peer(&self, target_id: &str) -> bool {
        let st = self.shared.lock().unwrap();
        st.peers.contains_key(target_id)
    }

    // ---------------------------------------------------------------------
    // Graft: emparejamiento SPAKE2, «Mis equipos», actividad y portapapeles
    // ---------------------------------------------------------------------

    pub fn start_pairing(&self) -> (String, u32) {
        let (code, remaining) = {
            let mut st = self.shared.lock().unwrap();
            let window = PairingWindow::start_new();
            let code = window.code().to_string();
            let rem = window.remaining_seconds();
            st.pairing = Some(window);
            (code, rem)
        };
        send_multicast_announcement(&self.shared, true, true);
        (code, remaining)
    }

    pub fn cancel_pairing(&self) -> bool {
        let mut st = self.shared.lock().unwrap();
        st.pairing.take().is_some()
    }

    pub fn my_devices(&self) -> Vec<MyDevice> {
        let st = self.shared.lock().unwrap();
        sorted_my_devices(&st.my_devices)
    }

    pub fn remove_my_device(&self, fingerprint: &str) -> bool {
        let mut st = self.shared.lock().unwrap();
        let target_key = st
            .my_devices
            .keys()
            .find(|fp| fingerprints_match(fp, fingerprint))
            .cloned();
        let Some(key) = target_key else {
            return false;
        };
        st.my_devices.remove(&key);
        st.graft.remove_device_state(&key);
        st.save_my_devices();
        true
    }

    pub fn graft_enabled(&self) -> bool {
        self.shared.lock().unwrap().graft.enabled
    }

    pub fn set_graft_enabled(&self, enabled: bool) {
        {
            let mut st = self.shared.lock().unwrap();
            st.graft.set_enabled(enabled);
        }
        send_multicast_announcement(&self.shared, false, false);
    }

    pub fn universal_clipboard_enabled(&self) -> bool {
        self.shared.lock().unwrap().graft.universal_clipboard_enabled
    }

    pub fn set_universal_clipboard_enabled(&self, enabled: bool) {
        let mut st = self.shared.lock().unwrap();
        st.graft.universal_clipboard_enabled = enabled;
        if !enabled {
            st.graft.local_clipboard = None;
        }
    }

    pub fn set_graft_offer_notifier(&self, tx: async_channel::Sender<String>) {
        let mut st = self.shared.lock().unwrap();
        st.graft.offer_changed_tx = Some(tx);
    }

    pub(crate) fn set_spatial_tunnel_handler(&self, handler: SpatialTunnelHandler) {
        self.shared.lock().unwrap().spatial_handler = Some(handler);
    }

    pub fn our_alias(&self) -> String {
        self.shared.lock().unwrap().alias.clone()
    }

    /// Abre un túnel mTLS autenticado (`POST /api/malus/v1/graft/spatial` -> `101 Switching Protocols`)
    /// hacia un equipo que pertenezca a «Mis equipos» (`my_devices.json`).
    pub(crate) fn open_spatial_tunnel(&self, target: &str) -> Result<(String, LinkStream), String> {
        let peer = self.resolve_target_peer(target)?;
        if !peer.protocol.eq_ignore_ascii_case("https") {
            return Err("La continuidad espacial requiere HTTPS (TLS mutuo)".to_string());
        }
        {
            let st = self.shared.lock().unwrap();
            if !st.is_my_device(&peer.fingerprint) {
                return Err("El equipo destino no está emparejado en «Mis equipos»".to_string());
            }
        }
        let auth = PeerAuth::for_peer(&self.shared, &peer);
        let mut stream = connect_peer_stream(peer.ip, peer.port, "https", &auth)?;
        let req = format!(
            "POST /api/malus/v1/graft/spatial HTTP/1.1\r\nHost: {}:{}\r\nConnection: Upgrade\r\nUpgrade: {}\r\nContent-Length: 0\r\n\r\n",
            peer.ip,
            peer.port,
            malus_de_common::spatial::SPATIAL_UPGRADE_PROTOCOL,
        );
        stream
            .write_all(req.as_bytes())
            .map_err(|e| format!("Error enviando upgrade espacial: {}", e))?;
        stream.flush().ok();

        let mut reader = BufReader::new(stream);
        let status_line = read_line_limited(&mut reader, MAX_HTTP_LINE_BYTES)
            .map_err(|e| format!("Error leyendo respuesta espacial: {}", e))?
            .ok_or_else(|| "Respuesta vacía al abrir túnel espacial".to_string())?;
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(500);
        while let Some(line) = read_line_limited(&mut reader, MAX_HTTP_LINE_BYTES)
            .map_err(|e| format!("Error leyendo cabeceras espaciales: {}", e))?
        {
            if line.trim().is_empty() {
                break;
            }
        }
        if status != 101 {
            return Err(format!(
                "El equipo remoto rechazó el túnel espacial (HTTP {})",
                status
            ));
        }
        Ok((peer.fingerprint, reader.into_inner()))
    }

    pub fn publish_graft_activity(&self, activity: GraftActivity) -> Result<(), String> {
        let should_announce = {
            let mut st = self.shared.lock().unwrap();
            st.graft.publish_local_activity(activity)? && !st.my_devices.is_empty()
        };
        if should_announce {
            send_multicast_announcement(&self.shared, false, false);
        }
        Ok(())
    }

    pub fn clear_graft_activity(&self, app_id: &str) {
        let should_announce = {
            let mut st = self.shared.lock().unwrap();
            st.graft.clear_local_activity(app_id);
            st.allows_graft_multicast()
        };
        if should_announce {
            send_multicast_announcement(&self.shared, false, false);
        }
    }

    pub fn set_focused_app(&self, app_id: Option<String>) {
        let should_announce = {
            let mut st = self.shared.lock().unwrap();
            st.graft.set_focused_app(app_id) && st.allows_graft_multicast()
        };
        if should_announce {
            send_multicast_announcement(&self.shared, false, false);
        }
    }

    pub fn set_session_locked(&self, locked: bool) {
        let should_announce = {
            let mut st = self.shared.lock().unwrap();
            st.graft.set_session_locked(locked) && !st.my_devices.is_empty()
        };
        if should_announce {
            send_multicast_announcement(&self.shared, false, true);
        }
    }

    pub fn remote_graft_offer(&self) -> Option<RemoteGraftOffer> {
        let mut st = self.shared.lock().unwrap();
        st.graft.freshest_remote_offer(unix_now_secs())
    }

    pub fn publish_universal_clipboard(
        &self,
        mime_type: String,
        data: Vec<u8>,
    ) -> Result<bool, String> {
        let changed = {
            let mut st = self.shared.lock().unwrap();
            if st.my_devices.is_empty() {
                return Ok(false);
            }
            st.graft.publish_local_clipboard(mime_type, data)?
        };
        if changed {
            send_multicast_announcement(&self.shared, false, false);
        }
        Ok(changed)
    }

    /// Une este equipo (Equipo B) con otro equipo Malus DE (Equipo A) mediante SPAKE2 sobre mTLS.
    /// `target` puede ser un `peer.id`, una huella o una dirección `IP` / `IP:puerto`.
    pub fn join_pairing(&self, target: &str, code: &str) -> Result<MyDevice, String> {
        let trimmed = target.trim();
        let (ip, port, known_fp) = if let Ok(peer) = self.resolve_target_peer(trimmed) {
            if !peer.protocol.eq_ignore_ascii_case("https") {
                return Err("El emparejamiento de Graft requiere HTTPS (TLS mutuo)".to_string());
            }
            (peer.ip, peer.port, Some(peer.fingerprint))
        } else if let Ok(sock) = trimmed.parse::<SocketAddr>() {
            (sock.ip(), sock.port(), None)
        } else if let Ok(ip_only) = trimmed.parse::<IpAddr>() {
            (ip_only, LOCALSEND_DEFAULT_PORT, None)
        } else {
            return Err("No se encontró el equipo destino ni es una dirección IP válida".to_string());
        };
        join_pairing_with_endpoint(&self.shared, ip, port, known_fp.as_deref(), code)
    }

    /// Activa la oferta de Graft remota de `device_fp` (abre URL, carpeta local, archivo local o
    /// descarga el archivo remoto a Descargas y lanza la app destino).
    pub fn activate_remote_graft(&self, device_fp: &str) -> Result<String, String> {
        let (offer, peer_opt, downloads_dir) = {
            let mut st = self.shared.lock().unwrap();
            let now = unix_now_secs();
            st.graft.prune_expired(now);
            let offer = if device_fp.trim().is_empty() {
                st.graft.freshest_remote_offer(now)
            } else {
                st.graft
                    .remote_offers
                    .iter()
                    .find(|(fp, _)| fingerprints_match(fp, device_fp))
                    .map(|(_, o)| o.clone())
            }
            .ok_or_else(|| "No hay ninguna actividad de Graft activa".to_string())?;
            let peer = st
                .peers
                .values()
                .find(|p| fingerprints_match(&p.fingerprint, &offer.device_fingerprint))
                .cloned();
            (offer, peer, st.downloads_dir.clone())
        };
        offer.activity.validate()?;
        activate_graft_offer(&self.shared, &offer, peer_opt.as_ref(), &downloads_dir)
    }

    pub fn send_file(&self, target_id: &str, file_path: &str) -> Result<String, String> {
        let path = PathBuf::from(file_path);
        if !path.is_file() {
            return Err(tf("link.err_file_missing", &[("path", file_path)]));
        }

        let peer = self.find_target_peer(target_id)?;
        // Un contacto ya confiable nunca puede degradarse a HTTP en claro (ADR 0024, M7).
        if !peer.protocol.eq_ignore_ascii_case("https")
            && self
                .shared
                .lock()
                .unwrap()
                .contacts
                .contains_key(&peer.fingerprint)
        {
            warn!(
                "🔒 [LocalSend] Envío abortado: el contacto '{}' no anuncia HTTPS",
                peer.alias
            );
            return Err(t("link.localsend_err_identity").to_string());
        }
        let our_info = build_our_announcement(&self.shared, false);
        let auth = PeerAuth::for_peer(&self.shared, &peer);

        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
        let file_size = meta.len();
        let mime = guess_mime_type(&path);
        let file_id = random_hex(12);

        let mut files_map = HashMap::new();
        files_map.insert(
            file_id.clone(),
            FileDto {
                id: file_id.clone(),
                file_name: file_name.clone(),
                size: file_size,
                file_type: mime,
                sha256: None,
                preview: None,
            },
        );

        let prep_req = PrepareUploadRequest {
            info: our_info,
            files: files_map,
        };
        let prep_body = serde_json::to_vec(&prep_req).map_err(|e| e.to_string())?;

        info!(
            "📤 [LocalSend] Preparando envío de '{}' ({} B) hacia '{}' ({}://{}:{})",
            file_name, file_size, peer.alias, peer.protocol, peer.ip, peer.port
        );
        notify_airdrop(
            t("link.localsend_sending_title"),
            &tf(
                "link.localsend_sending_body",
                &[("label", &file_name), ("target", &peer.alias)],
            ),
        );

        let (status, resp_body) = http_post_json(
            peer.ip,
            peer.port,
            &peer.protocol,
            &auth,
            "/api/localsend/v2/prepare-upload",
            &prep_body,
        )?;
        // Si acepta el envío (con su identidad ya comprobada por HTTPS), pasa a ser un contacto
        // para «Sólo contactos».
        if (200..300).contains(&status) {
            self.shared.lock().unwrap().remember_contact(&peer);
        }

        if status == 204 {
            let msg = tf(
                "link.localsend_sent_ok",
                &[("label", &file_name), ("target", &peer.alias)],
            );
            notify_airdrop(t("link.localsend_sent_title"), &msg);
            return Ok(msg);
        }
        if status == 403 {
            return Err(tf(
                "link.localsend_err_rejected",
                &[("target", &peer.alias)],
            ));
        }
        if status == 409 {
            return Err(tf("link.localsend_err_busy", &[("target", &peer.alias)]));
        }
        if status < 200 || status >= 300 {
            return Err(format!(
                "LocalSend prepare-upload HTTP {} ({})",
                status,
                String::from_utf8_lossy(&resp_body).trim()
            ));
        }

        let prep_resp: PrepareUploadResponse =
            serde_json::from_slice(&resp_body).map_err(|e| {
                format!("Respuesta prepare-upload inválida: {}", e)
            })?;

        let Some(token) = prep_resp.files.get(&file_id) else {
            // El receptor omitió este archivo (por ejemplo ya aceptado/saltado)
            let msg = tf(
                "link.localsend_sent_ok",
                &[("label", &file_name), ("target", &peer.alias)],
            );
            return Ok(msg);
        };

        let upload_path = format!(
            "/api/localsend/v2/upload?sessionId={}&fileId={}&token={}",
            url_encode(&prep_resp.session_id),
            url_encode(&file_id),
            url_encode(token),
        );

        let (up_status, up_body) = http_post_file_stream(
            peer.ip,
            peer.port,
            &peer.protocol,
            &auth,
            &upload_path,
            &path,
            file_size,
        )?;

        if (200..300).contains(&up_status) {
            let msg = tf(
                "link.localsend_sent_ok",
                &[("label", &file_name), ("target", &peer.alias)],
            );
            info!("✅ [LocalSend] {}", msg);
            notify_airdrop(t("link.localsend_sent_title"), &msg);
            Ok(msg)
        } else {
            let err = format!(
                "LocalSend upload HTTP {} ({})",
                up_status,
                String::from_utf8_lossy(&up_body).trim()
            );
            warn!("⚠️ [LocalSend] {}", err);
            Err(err)
        }
    }

    pub fn send_text_or_url(&self, target_id: &str, text: &str) -> Result<String, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(t("link.err_empty_url").to_string());
        }
        let peer = self.find_target_peer(target_id)?;
        // Un contacto ya confiable nunca puede degradarse a HTTP en claro (ADR 0024, M7).
        if !peer.protocol.eq_ignore_ascii_case("https")
            && self
                .shared
                .lock()
                .unwrap()
                .contacts
                .contains_key(&peer.fingerprint)
        {
            warn!(
                "🔒 [LocalSend] Envío abortado: el contacto '{}' no anuncia HTTPS",
                peer.alias
            );
            return Err(t("link.localsend_err_identity").to_string());
        }
        let our_info = build_our_announcement(&self.shared, false);
        let auth = PeerAuth::for_peer(&self.shared, &peer);

        let file_id = random_hex(12);
        let bytes = trimmed.as_bytes();
        let mut files_map = HashMap::new();
        files_map.insert(
            file_id.clone(),
            FileDto {
                id: file_id.clone(),
                file_name: "message.txt".to_string(),
                size: bytes.len() as u64,
                file_type: "text/plain".to_string(),
                sha256: None,
                preview: Some(trimmed.to_string()),
            },
        );
        let prep_req = PrepareUploadRequest {
            info: our_info,
            files: files_map,
        };
        let prep_body = serde_json::to_vec(&prep_req).map_err(|e| e.to_string())?;
        let (status, resp_body) = http_post_json(
            peer.ip,
            peer.port,
            &peer.protocol,
            &auth,
            "/api/localsend/v2/prepare-upload",
            &prep_body,
        )?;
        if (200..300).contains(&status) {
            self.shared.lock().unwrap().remember_contact(&peer);
        }

        if status == 204 {
            let msg = tf(
                "link.localsend_sent_ok",
                &[("label", trimmed), ("target", &peer.alias)],
            );
            notify_airdrop(t("link.localsend_sent_title"), &msg);
            return Ok(msg);
        }
        if status == 403 {
            return Err(tf(
                "link.localsend_err_rejected",
                &[("target", &peer.alias)],
            ));
        }
        if !(200..300).contains(&status) {
            return Err(format!("LocalSend prepare-upload HTTP {}", status));
        }
        if let Ok(prep_resp) = serde_json::from_slice::<PrepareUploadResponse>(&resp_body) {
            if let Some(token) = prep_resp.files.get(&file_id) {
                let upload_path = format!(
                    "/api/localsend/v2/upload?sessionId={}&fileId={}&token={}",
                    url_encode(&prep_resp.session_id),
                    url_encode(&file_id),
                    url_encode(token),
                );
                let _ = http_post_bytes(
                    peer.ip,
                    peer.port,
                    &peer.protocol,
                    &auth,
                    &upload_path,
                    "text/plain; charset=utf-8",
                    bytes,
                )?;
            }
        }
        let msg = tf(
            "link.localsend_sent_ok",
            &[("label", trimmed), ("target", &peer.alias)],
        );
        notify_airdrop(t("link.localsend_sent_title"), &msg);
        Ok(msg)
    }

    /// Como [`Self::resolve_target_peer`], pero recién arrancado, sin haber visto aún a nadie,
    /// busca antes en la red.
    fn find_target_peer(&self, target_id: &str) -> Result<LocalSendPeer, String> {
        if self.shared.lock().unwrap().peers.is_empty() {
            self.scan_peers(2);
        }
        self.resolve_target_peer(target_id)
    }

    fn resolve_target_peer(&self, target_id: &str) -> Result<LocalSendPeer, String> {
        let trimmed = target_id.trim();
        let st = self.shared.lock().unwrap();
        if let Some(p) = st.peers.get(trimmed) {
            return Ok(p.clone());
        }
        if trimmed.is_empty() || trimmed == "auto" {
            if let Some(p) = st.peers.values().next() {
                return Ok(p.clone());
            }
        }
        // Coincidencia por fingerprint directo o alias
        if let Some(p) = st
            .peers
            .values()
            .find(|p| p.fingerprint == trimmed || p.alias.eq_ignore_ascii_case(trimmed))
        {
            return Ok(p.clone());
        }
        Err(t("link.localsend_err_peer_not_found").to_string())
    }

    /// Contactos de «Sólo contactos», por nombre.
    pub fn contacts(&self) -> Vec<LinkContact> {
        sorted_contacts(&self.shared.lock().unwrap().contacts)
    }

    /// Quita un contacto: en «Sólo contactos» deja de poder enviarnos nada hasta que le volvamos
    /// a enviar algo. `false` si no estaba.
    pub fn remove_contact(&self, fingerprint: &str) -> bool {
        let mut st = self.shared.lock().unwrap();
        let removed = st.contacts.remove(fingerprint).is_some();
        if removed {
            st.save_contacts();
        }
        removed
    }
}

// =========================================================================
// Capa de transporte dual (HTTP plano + HTTPS vía GIO/GnuTLS)
// =========================================================================

pub(crate) enum LinkStream {
    Plain(TcpStream),
    Tls(gio::TlsConnection),
}

// SAFETY: `LinkStream` se transfiere con propiedad exclusiva a un único hilo (o se divide en
// `GioReadHalf` y `GioWriteHalf`, cuyos `GInputStream`/`GOutputStream` son independientes en GIO).
unsafe impl Send for LinkStream {}

struct GioReadHalf {
    input: gio::InputStream,
    _conn: gio::TlsConnection,
}

unsafe impl Send for GioReadHalf {}

impl Read for GioReadHalf {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.input
            .read(buf, gio::Cancellable::NONE)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))
    }
}

struct GioWriteHalf {
    output: gio::OutputStream,
    _conn: gio::TlsConnection,
}

unsafe impl Send for GioWriteHalf {}

impl Write for GioWriteHalf {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.output
            .write(buf, gio::Cancellable::NONE)
            .map(|n| n.max(0) as usize)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output
            .flush(gio::Cancellable::NONE)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))
    }
}

impl LinkStream {
    pub(crate) fn split_io(
        self,
    ) -> io::Result<(Box<dyn Read + Send>, Box<dyn Write + Send>)> {
        match self {
            LinkStream::Plain(s) => {
                let r = s.try_clone()?;
                Ok((Box::new(r), Box::new(s)))
            }
            LinkStream::Tls(t) => {
                let input = t.input_stream();
                let output = t.output_stream();
                Ok((
                    Box::new(GioReadHalf {
                        input,
                        _conn: t.clone(),
                    }),
                    Box::new(GioWriteHalf { output, _conn: t }),
                ))
            }
        }
    }
}

impl Read for LinkStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            LinkStream::Plain(s) => s.read(buf),
            LinkStream::Tls(t) => t
                .input_stream()
                .read(buf, gio::Cancellable::NONE)
                .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string())),
        }
    }
}

impl Write for LinkStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            LinkStream::Plain(s) => s.write(buf),
            LinkStream::Tls(t) => t
                .output_stream()
                .write(buf, gio::Cancellable::NONE)
                .map(|n| n.max(0) as usize)
                .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string())),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            LinkStream::Plain(s) => s.flush(),
            LinkStream::Tls(t) => t
                .output_stream()
                .flush(gio::Cancellable::NONE)
                .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string())),
        }
    }
}

/// Huella de un certificado TLS: SHA-256 de su DER en hexadecimal (mayúsculas), la misma que
/// LocalSend anuncia como `fingerprint` en modo HTTPS.
fn certificate_sha256(cert: &gio::TlsCertificate) -> Option<String> {
    let der = cert.certificate()?;
    glib::compute_checksum_for_data(glib::ChecksumType::Sha256, der.as_ref())
        .map(|hex| hex.to_uppercase())
}

fn fingerprints_match(a: &str, b: &str) -> bool {
    !a.is_empty() && a.eq_ignore_ascii_case(b)
}

/// Cómo se autentica una conexión saliente: la huella que debe tener el certificado del otro
/// equipo y, si la hay, nuestra identidad TLS para presentarla como certificado de cliente.
#[derive(Debug, Clone, Default)]
struct PeerAuth {
    expected_fingerprint: Option<String>,
    client_identity: Option<(PathBuf, PathBuf)>,
}

impl PeerAuth {
    fn our_identity(shared: &Arc<Mutex<LocalSendShared>>) -> Option<(PathBuf, PathBuf)> {
        let st = shared.lock().unwrap();
        st.cert_path.clone().zip(st.key_path.clone())
    }

    /// Para hablar con `peer`: exige su huella si va por HTTPS (por HTTP no hay certificado
    /// que comprobar).
    fn for_peer(shared: &Arc<Mutex<LocalSendShared>>, peer: &LocalSendPeer) -> Self {
        Self::for_fingerprint(shared, &peer.protocol, &peer.fingerprint)
    }

    fn for_fingerprint(
        shared: &Arc<Mutex<LocalSendShared>>,
        protocol: &str,
        fingerprint: &str,
    ) -> Self {
        Self {
            expected_fingerprint: protocol
                .eq_ignore_ascii_case("https")
                .then(|| fingerprint.to_string()),
            client_identity: Self::our_identity(shared),
        }
    }
}

fn connect_peer_stream(
    ip: IpAddr,
    port: u16,
    protocol: &str,
    auth: &PeerAuth,
) -> Result<LinkStream, String> {
    if protocol.eq_ignore_ascii_case("https") {
        let client = gio::SocketClient::new();
        client.set_timeout(12);
        let target = format!("{}:{}", ip, port);
        let conn = client
            .connect_to_host(&target, port, gio::Cancellable::NONE)
            .map_err(|e| format!("Conexión TLS a {} falló: {}", target, e))?;
        let tls = gio::TlsClientConnection::new(&conn, None::<&gio::SocketConnectable>)
            .map_err(|e| format!("No se pudo crear cliente TLS: {}", e))?;
        if let Some((cert_path, key_path)) = &auth.client_identity {
            if let Ok(cert) = gio::TlsCertificate::from_files(cert_path, key_path) {
                tls.set_certificate(&cert);
            }
        }
        // LocalSend usa certificados autofirmados por dispositivo: no hay autoridad que los
        // valide, así que la identidad se comprueba después por la huella.
        tls.connect_accept_certificate(|_, _, _| true);
        tls.handshake(gio::Cancellable::NONE)
            .map_err(|e| format!("Handshake TLS con {} falló: {}", target, e))?;
        if let Some(expected) = &auth.expected_fingerprint {
            let actual = tls.peer_certificate().as_ref().and_then(certificate_sha256);
            if !actual.is_some_and(|fp| fingerprints_match(&fp, expected)) {
                let _ = tls.close(gio::Cancellable::NONE);
                warn!(
                    "🔒 [LocalSend] {} presentó un certificado que no corresponde a su huella",
                    target
                );
                return Err(t("link.localsend_err_identity").to_string());
            }
        }
        Ok(LinkStream::Tls(tls.upcast()))
    } else {
        let addr = SocketAddr::new(ip, port);
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(6))
            .map_err(|e| format!("Conexión HTTP a {} falló: {}", addr, e))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
        Ok(LinkStream::Plain(stream))
    }
}

/// Envuelve una conexión entrante (TLS o HTTP plano, según su primer byte). Devuelve además la
/// huella del certificado de cliente si el emisor presentó uno (equipos con Malus DE; las apps
/// LocalSend no lo hacen).
fn wrap_incoming_stream(
    tcp: TcpStream,
    cert_paths: Option<(PathBuf, PathBuf)>,
) -> Result<(LinkStream, Option<String>), String> {
    let _ = tcp.set_nonblocking(false);
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(30)));

    let mut first = [0u8; 1];
    let n = tcp
        .peek(&mut first)
        .map_err(|e| format!("Error leyendo inicio de conexión: {}", e))?;
    if n == 1 && first[0] == 0x16 {
        let Some((cert_path, key_path)) = cert_paths else {
            return Err("Cliente TLS recibido sin certificado configurado".to_string());
        };
        let cert = gio::TlsCertificate::from_files(&cert_path, &key_path)
            .map_err(|e| format!("Error cargando certificado TLS: {}", e))?;
        let raw_fd = tcp.into_raw_fd();
        let socket = unsafe {
            gio::Socket::from_fd(raw_fd)
                .map_err(|e| format!("Error envolviendo socket TCP: {}", e))?
        };
        socket.set_timeout(30);
        let conn = socket.connection_factory_create_connection();
        let tls = gio::TlsServerConnection::new(&conn, Some(&cert))
            .map_err(|e| format!("Error creando servidor TLS: {}", e))?;
        tls.set_authentication_mode(gio::TlsAuthenticationMode::Requested);
        tls.connect_accept_certificate(|_, _, _| true);
        tls.handshake(gio::Cancellable::NONE)
            .map_err(|e| format!("Handshake TLS entrante falló: {}", e))?;
        let client_fp = tls.peer_certificate().as_ref().and_then(certificate_sha256);
        Ok((LinkStream::Tls(tls.upcast()), client_fp))
    } else {
        Ok((LinkStream::Plain(tcp), None))
    }
}

// =========================================================================
// Descubrimiento UDP Multicast (224.0.0.167:53317)
// =========================================================================

fn run_multicast_listener(shared: Arc<Mutex<LocalSendShared>>, running: Arc<AtomicBool>) {
    let socket = match gio::Socket::new(
        gio::SocketFamily::Ipv4,
        gio::SocketType::Datagram,
        gio::SocketProtocol::Udp,
    ) {
        Ok(s) => s,
        Err(err) => {
            warn!("⚠️ [LocalSend] No se pudo crear socket UDP multicast: {}", err);
            return;
        }
    };

    let any_addr = gio::InetAddress::new_any(gio::SocketFamily::Ipv4);
    let bind_addr = gio::InetSocketAddress::new(&any_addr, LOCALSEND_DEFAULT_PORT);
    if let Err(err) = socket.bind(&bind_addr, true) {
        warn!(
            "⚠️ [LocalSend] No se pudo enlazar UDP :{}: {}",
            LOCALSEND_DEFAULT_PORT, err
        );
        return;
    }

    let mcast_addr = gio::InetAddress::from_string(&LOCALSEND_MULTICAST_V4.to_string())
        .expect("multicast IPv4 válida");
    if let Err(err) = socket.join_multicast_group(&mcast_addr, false, None) {
        warn!(
            "⚠️ [LocalSend] No se pudo unir al grupo multicast {}: {}",
            LOCALSEND_MULTICAST_V4, err
        );
    }
    socket.set_timeout(1);

    let mut buf = [0u8; 8192];
    while running.load(Ordering::SeqCst) {
        match socket.receive_from(&mut buf, gio::Cancellable::NONE) {
            Ok((len, src_addr)) => {
                if len == 0 {
                    continue;
                }
                let Some(inet_sock) = src_addr.downcast_ref::<gio::InetSocketAddress>() else {
                    continue;
                };
                let ip_str = inet_sock.address().to_string();
                let Ok(src_ip) = ip_str.parse::<IpAddr>() else {
                    continue;
                };
                if let Ok(dto) = serde_json::from_slice::<AnnouncementDto>(&buf[..len]) {
                    handle_discovered_announcement(&shared, dto, src_ip, false);
                }
            }
            Err(_) => {
                // Timeout normal de 1s para revisar `running`
            }
        }
    }
}

fn handle_discovered_announcement(
    shared: &Arc<Mutex<LocalSendShared>>,
    dto: AnnouncementDto,
    src_ip: IpAddr,
    authenticated: bool,
) {
    let (
        is_self,
        should_respond,
        our_info,
        should_fetch_activity,
        should_fetch_clipboard,
        peer_for_graft,
    ) = {
        let mut st = shared.lock().unwrap();
        if dto.fingerprint.is_empty() || dto.fingerprint == st.fingerprint {
            return;
        }
        let peer_id = format!("{}{}", LOCALSEND_PEER_PREFIX, dto.fingerprint);
        let incoming_protocol = if dto.protocol.eq_ignore_ascii_case("http") {
            "http"
        } else {
            "https"
        };
        // Los contactos confiables y «Mis equipos» requieren HTTPS siempre, incluso tras expirar `PEER_TTL_SECS` (M7).
        if (st.contacts.contains_key(&dto.fingerprint) || st.is_my_device(&dto.fingerprint))
            && incoming_protocol != "https"
        {
            warn!(
                "🔒 [LocalSend] Ignorando anuncio HTTP para equipo confiable '{}'",
                dto.alias
            );
            return;
        }
        if let Some(existing) = st.peers.get(&peer_id) {
            if existing.protocol == "https" {
                if incoming_protocol != "https" {
                    warn!(
                        "🔒 [LocalSend] Ignorando intento de degradación https->http para '{}'",
                        existing.alias
                    );
                    return;
                }
                if !authenticated && (existing.ip != src_ip || existing.port != dto.port) {
                    warn!(
                        "🔒 [LocalSend] Ignorando cambio no autenticado de dirección para '{}' ({}:{} -> {}:{})",
                        existing.alias, existing.ip, existing.port, src_ip, dto.port
                    );
                    return;
                }
            }
        }
        let is_new = !st.peers.contains_key(&peer_id);
        if is_new && st.peers.len() >= MAX_PEERS {
            let peer_ttl = Duration::from_secs(PEER_TTL_SECS);
            st.peers.retain(|_, p| p.last_seen.elapsed() < peer_ttl);
            if st.peers.len() >= MAX_PEERS {
                return;
            }
        }
        let peer = LocalSendPeer {
            id: peer_id.clone(),
            fingerprint: dto.fingerprint.clone(),
            alias: dto.alias.clone(),
            device_model: dto.device_model.clone().unwrap_or_default(),
            device_type: dto.device_type.clone().unwrap_or_default(),
            ip: src_ip,
            port: dto.port,
            protocol: incoming_protocol.to_string(),
            last_seen: Instant::now(),
        };
        if is_new {
            info!(
                "📡 [LocalSend] Equipo descubierto: '{}' ({}) en {}://{}:{}",
                peer.alias, peer.device_model, peer.protocol, peer.ip, peer.port
            );
        }
        let is_my_dev = st.is_my_device(&peer.fingerprint);
        let peer_for_graft = peer.clone();
        let should_fetch_activity = if is_my_dev && st.graft.enabled {
            match dto.graft_seq {
                Some(seq) => {
                    let prev = st
                        .graft
                        .remote_seen_graft_seq
                        .get(&peer.fingerprint)
                        .copied()
                        .unwrap_or(0);
                    if seq != prev {
                        st.graft
                            .remote_seen_graft_seq
                            .insert(peer.fingerprint.clone(), seq);
                        true
                    } else {
                        false
                    }
                }
                None => st.graft.remote_offers.contains_key(&peer.fingerprint),
            }
        } else {
            false
        };
        let should_fetch_clipboard = if is_my_dev
            && st.graft.enabled
            && st.graft.universal_clipboard_enabled
            && !st.graft.session_locked
        {
            match dto.clip_seq {
                Some(seq) if seq > 0 => {
                    let prev = st
                        .graft
                        .remote_seen_clip_seq
                        .get(&peer.fingerprint)
                        .copied()
                        .unwrap_or(0);
                    if seq != prev {
                        st.graft
                            .remote_seen_clip_seq
                            .insert(peer.fingerprint.clone(), seq);
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            }
        } else {
            false
        };
        if authenticated {
            st.refresh_contact(&peer);
            if let Some(dev) = st.my_devices.get_mut(&peer.fingerprint) {
                if !peer.alias.is_empty() && dev.alias != peer.alias {
                    dev.alias = peer.alias.clone();
                    st.save_my_devices();
                }
            }
        }
        st.peers.insert(peer_id, peer);
        let respond = dto.announce && st.effective_mode() != AirDropMode::Off;
        let now_secs = unix_now_secs();
        let include_graft = st.allows_graft_multicast();
        let info_dto = AnnouncementDto {
            alias: st.alias.clone(),
            version: LOCALSEND_PROTOCOL_VERSION.to_string(),
            device_model: Some(st.device_model.clone()),
            device_type: Some("desktop".to_string()),
            fingerprint: st.fingerprint.clone(),
            port: st.port,
            protocol: st.protocol.clone(),
            download: false,
            announce: false,
            graft_seq: include_graft
                .then(|| st.graft.advertised_graft_seq(now_secs))
                .flatten(),
            clip_seq: include_graft
                .then(|| st.graft.advertised_clip_seq(now_secs))
                .flatten(),
        };
        (
            false,
            respond,
            info_dto,
            should_fetch_activity,
            should_fetch_clipboard,
            peer_for_graft,
        )
    };

    if should_fetch_activity {
        if let Some(slot) =
            SlotGuard::try_acquire(&ACTIVE_MCAST_REPLIES, MAX_CONCURRENT_MCAST_REPLIES)
        {
            let shared_g = Arc::clone(shared);
            let peer_g = peer_for_graft.clone();
            std::thread::spawn(move || {
                let _guard = slot;
                fetch_remote_graft_activity(&shared_g, &peer_g);
            });
        }
    }

    if should_fetch_clipboard {
        if let Some(slot) =
            SlotGuard::try_acquire(&ACTIVE_MCAST_REPLIES, MAX_CONCURRENT_MCAST_REPLIES)
        {
            let shared_c = Arc::clone(shared);
            let peer_c = peer_for_graft;
            std::thread::spawn(move || {
                let _guard = slot;
                fetch_remote_graft_clipboard(&shared_c, &peer_c);
            });
        }
    }

    if is_self || !should_respond {
        return;
    }

    let Some(mcast_slot) = SlotGuard::try_acquire(&ACTIVE_MCAST_REPLIES, MAX_CONCURRENT_MCAST_REPLIES) else {
        return;
    };

    // Responder por HTTP/HTTPS /api/localsend/v2/register + respaldo UDP multicast (spec v2.1 §3.1)
    let peer_port = dto.port;
    let auth = PeerAuth::for_fingerprint(shared, &dto.protocol, &dto.fingerprint);
    let peer_proto = dto.protocol;
    let shared_fallback = Arc::clone(shared);
    std::thread::spawn(move || {
        let _guard = mcast_slot;
        if let Ok(payload) = serde_json::to_vec(&our_info) {
            let res = http_post_json(
                src_ip,
                peer_port,
                &peer_proto,
                &auth,
                "/api/localsend/v2/register",
                &payload,
            );
            if res.is_err() {
                send_multicast_announcement(&shared_fallback, false, false);
            }
        }
    });
}

fn send_multicast_announcement(
    shared: &Arc<Mutex<LocalSendShared>>,
    announce: bool,
    allow_when_off: bool,
) {
    let dto = {
        let st = shared.lock().unwrap();
        let graft_active = st.allows_graft_multicast();
        if st.mode == AirDropMode::Off && !allow_when_off && !graft_active {
            return;
        }
        let now_secs = unix_now_secs();
        AnnouncementDto {
            alias: st.alias.clone(),
            version: LOCALSEND_PROTOCOL_VERSION.to_string(),
            device_model: Some(st.device_model.clone()),
            device_type: Some("desktop".to_string()),
            fingerprint: st.fingerprint.clone(),
            port: st.port,
            protocol: st.protocol.clone(),
            download: false,
            announce,
            graft_seq: graft_active
                .then(|| st.graft.advertised_graft_seq(now_secs))
                .flatten(),
            clip_seq: graft_active
                .then(|| st.graft.advertised_clip_seq(now_secs))
                .flatten(),
        }
    };
    let Ok(payload) = serde_json::to_vec(&dto) else {
        return;
    };
    let target = SocketAddr::new(IpAddr::V4(LOCALSEND_MULTICAST_V4), LOCALSEND_DEFAULT_PORT);
    if let Ok(sock) = UdpSocket::bind(("0.0.0.0", 0)) {
        let _ = sock.set_multicast_ttl_v4(4);
        let _ = sock.set_multicast_loop_v4(true);
        let _ = sock.send_to(&payload, target);
    }
}

/// Direcciones donde buscar: la /24 de `own`, solo si es una red privada.
fn sweep_targets(own: Ipv4Addr) -> Vec<Ipv4Addr> {
    if !own.is_private() {
        return Vec::new();
    }
    let [a, b, c, own_host] = own.octets();
    (1..=254)
        .filter(|host| *host != own_host)
        .map(|host| Ipv4Addr::new(a, b, c, host))
        .collect()
}

/// Dirección propia en la red por la que sale el multicast (`connect` en UDP no envía nada).
fn local_ipv4() -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    sock.connect((LOCALSEND_MULTICAST_V4, LOCALSEND_DEFAULT_PORT)).ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

/// Busca LocalSend en cada equipo de la red local (spec §3.2, «HTTP Legacy Mode»). Bloquea unos
/// 3 s; no hace nada si se acaba de buscar.
fn sweep_local_network(shared: &Arc<Mutex<LocalSendShared>>) {
    let targets = local_ipv4().map(sweep_targets).unwrap_or_default();
    if targets.is_empty() {
        return;
    }
    {
        let mut st = shared.lock().unwrap();
        if st.last_sweep.is_some_and(|at| at.elapsed() < SWEEP_MIN_INTERVAL) {
            return;
        }
        st.last_sweep = Some(Instant::now());
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..SWEEP_THREADS {
            scope.spawn(|| {
                while let Some(ip) = targets.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let addr = SocketAddr::new(IpAddr::V4(*ip), LOCALSEND_DEFAULT_PORT);
                    if TcpStream::connect_timeout(&addr, SWEEP_CONNECT_TIMEOUT).is_ok() {
                        probe_host(shared, addr.ip(), addr.port());
                    }
                }
            });
        }
    });
}

/// Consulta directamente a los equipos callados: donde el multicast no llega no se anuncian, y
/// desaparecerían de la lista al cumplirse [`PEER_TTL_SECS`].
fn refresh_quiet_peers(shared: &Arc<Mutex<LocalSendShared>>) {
    let quiet: Vec<(IpAddr, u16)> = {
        let st = shared.lock().unwrap();
        st.peers
            .values()
            .filter(|p| p.last_seen.elapsed() >= Duration::from_secs(PEER_QUIET_SECS))
            .map(|p| (p.ip, p.port))
            .take(MAX_CONCURRENT_MCAST_REPLIES)
            .collect()
    };
    for (ip, port) in quiet {
        let Some(slot) = SlotGuard::try_acquire(&ACTIVE_MCAST_REPLIES, MAX_CONCURRENT_MCAST_REPLIES)
        else {
            return;
        };
        let shared = Arc::clone(shared);
        std::thread::spawn(move || {
            let _guard = slot;
            probe_host(&shared, ip, port);
        });
    }
}

/// Pregunta a un equipo si tiene LocalSend y lo añade a la lista. Si somos visibles nos
/// presentamos (`/register`); con la recepción apagada solo se lee su ficha (`/info`).
fn probe_host(shared: &Arc<Mutex<LocalSendShared>>, ip: IpAddr, port: u16) -> bool {
    let visible = shared.lock().unwrap().effective_mode() != AirDropMode::Off;
    let (method, path, body) = if visible {
        let info = build_our_announcement(shared, false);
        let Ok(body) = serde_json::to_vec(&info) else {
            return false;
        };
        ("POST", "/api/localsend/v2/register", body)
    } else {
        ("GET", "/api/localsend/v2/info", Vec::new())
    };
    let auth = PeerAuth {
        expected_fingerprint: None,
        client_identity: PeerAuth::our_identity(shared),
    };
    for protocol in ["https", "http"] {
        let Ok(mut stream) = connect_peer_stream(ip, port, protocol, &auth) else {
            continue;
        };
        let cert_fp = match &stream {
            LinkStream::Tls(tls) => tls.peer_certificate().as_ref().and_then(certificate_sha256),
            LinkStream::Plain(_) => None,
        };
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {ip}:{port}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        if stream.write_all(request.as_bytes()).is_err() || stream.write_all(&body).is_err() {
            continue;
        }
        stream.flush().ok();
        let Ok((200, answer)) = read_http_response(stream) else {
            continue;
        };
        let Ok(info) = serde_json::from_slice::<InfoResponseDto>(&answer) else {
            continue;
        };
        // Por HTTPS la huella es la del certificado, no la que diga la respuesta.
        let authenticated = cert_fp.is_some();
        let dto = AnnouncementDto {
            alias: info.alias,
            version: info.version,
            device_model: info.device_model,
            device_type: info.device_type,
            fingerprint: cert_fp.unwrap_or(info.fingerprint),
            port,
            protocol: protocol.to_string(),
            download: info.download,
            announce: false,
            graft_seq: None,
            clip_seq: None,
        };
        handle_discovered_announcement(shared, dto, ip, authenticated);
        return true;
    }
    false
}

fn build_our_announcement(shared: &Arc<Mutex<LocalSendShared>>, announce: bool) -> AnnouncementDto {
    let st = shared.lock().unwrap();
    let now_secs = unix_now_secs();
    let include_graft = st.allows_graft_multicast();
    AnnouncementDto {
        alias: st.alias.clone(),
        version: LOCALSEND_PROTOCOL_VERSION.to_string(),
        device_model: Some(st.device_model.clone()),
        device_type: Some("desktop".to_string()),
        fingerprint: st.fingerprint.clone(),
        port: st.port,
        protocol: st.protocol.clone(),
        download: false,
        announce,
        graft_seq: include_graft
            .then(|| st.graft.advertised_graft_seq(now_secs))
            .flatten(),
        clip_seq: include_graft
            .then(|| st.graft.advertised_clip_seq(now_secs))
            .flatten(),
    }
}

fn prune_stale_state(shared: &Arc<Mutex<LocalSendShared>>) {
    let mut st = shared.lock().unwrap();
    let _ = st.effective_mode();
    let peer_ttl = Duration::from_secs(PEER_TTL_SECS);
    st.peers.retain(|_, p| p.last_seen.elapsed() < peer_ttl);
    let sess_ttl = Duration::from_secs(SESSION_TTL_SECS);
    st.sessions
        .retain(|_, s| s.created_at.elapsed() < sess_ttl);
    if st.pairing.as_ref().is_some_and(|w| !w.is_active()) {
        st.pairing = None;
    }
    st.graft.prune_expired(unix_now_secs());
}

// =========================================================================
// Servidor HTTP/1.1 + LocalSend v2.1 API
// =========================================================================

fn run_http_server(
    listener: TcpListener,
    shared: Arc<Mutex<LocalSendShared>>,
    running: Arc<AtomicBool>,
) {
    while running.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer_addr)) => {
                let Some(slot) = SlotGuard::try_acquire(&ACTIVE_HTTP_CONNS, MAX_CONCURRENT_HTTP)
                else {
                    warn!(
                        "🔒 [LocalSend] Límite de {} conexiones concurrentes alcanzado; descartando {}",
                        MAX_CONCURRENT_HTTP, peer_addr
                    );
                    continue;
                };
                let shared_conn = Arc::clone(&shared);
                std::thread::spawn(move || {
                    let _guard = slot;
                    let cert_paths = {
                        let st = shared_conn.lock().unwrap();
                        st.cert_path.clone().zip(st.key_path.clone())
                    };
                    match wrap_incoming_stream(stream, cert_paths) {
                        Ok((link_stream, client_fp)) => {
                            handle_http_connection(
                                link_stream,
                                peer_addr.ip(),
                                client_fp.as_deref(),
                                &shared_conn,
                            );
                        }
                        Err(err) => {
                            warn!("⚠️ [LocalSend] Conexión entrante descartada ({}): {}", peer_addr, err);
                        }
                    }
                });
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(35));
            }
            Err(err) => {
                warn!("⚠️ [LocalSend] Error aceptando TCP: {}", err);
                std::thread::sleep(Duration::from_millis(120));
            }
        }
    }
}

const MAX_HTTP_LINE_BYTES: usize = 8 * 1024;
const MAX_HTTP_HEADERS: usize = 64;

fn read_line_limited<R: BufRead>(reader: &mut R, max_bytes: usize) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let n = reader
        .by_ref()
        .take((max_bytes as u64).saturating_add(1))
        .read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Línea HTTP excede el límite permitido",
        ));
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn is_valid_file_id(file_id: &str) -> bool {
    !file_id.is_empty()
        && file_id.len() <= 128
        && !file_id.contains('/')
        && !file_id.contains('\\')
        && !file_id.contains("..")
        && !file_id.chars().any(|c| c.is_control())
}

fn handle_http_connection(
    stream: LinkStream,
    peer_ip: IpAddr,
    client_fp: Option<&str>,
    shared: &Arc<Mutex<LocalSendShared>>,
) {
    let mut reader = BufReader::new(stream);
    let request_line = match read_line_limited(&mut reader, MAX_HTTP_LINE_BYTES) {
        Ok(Some(line)) => line,
        Ok(None) => return,
        Err(_) => {
            let _ = write_http_response(
                reader.get_mut(),
                431,
                "Request Header Fields Too Large",
                "text/plain",
                b"Header line too large",
            );
            return;
        }
    };
    let parts: Vec<&str> = request_line.trim().split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0].to_ascii_uppercase();
    let target = parts[1].to_string();
    let (path, query_str) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };

    let header_deadline = Instant::now() + MAX_HEADER_DURATION;
    let mut headers: HashMap<String, String> = HashMap::new();
    let mut header_count = 0usize;
    loop {
        if Instant::now() > header_deadline {
            let _ = write_http_response(
                reader.get_mut(),
                408,
                "Request Timeout",
                "text/plain",
                b"Header timeout",
            );
            return;
        }
        let line = match read_line_limited(&mut reader, MAX_HTTP_LINE_BYTES) {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(_) => {
                let _ = write_http_response(
                    reader.get_mut(),
                    431,
                    "Request Header Fields Too Large",
                    "text/plain",
                    b"Header line too large",
                );
                return;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_HTTP_HEADERS {
            let _ = write_http_response(
                reader.get_mut(),
                431,
                "Request Header Fields Too Large",
                "text/plain",
                b"Too many headers",
            );
            return;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_length: Option<u64> = headers
        .get("content-length")
        .and_then(|v| v.parse::<u64>().ok());
    let is_chunked = headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);

    match (method.as_str(), path.as_str()) {
        // Con la recepción apagada el equipo no se da a conocer (ADR 0024, B2).
        ("GET", "/api/localsend/v2/info")
            if shared.lock().unwrap().effective_mode() == AirDropMode::Off =>
        {
            let _ = write_http_response(reader.get_mut(), 403, "Forbidden", "text/plain", b"");
        }
        ("GET", "/api/localsend/v2/info") => {
            let dto = build_info_response(shared);
            let body = serde_json::to_vec(&dto).unwrap_or_default();
            let _ = write_http_response(reader.get_mut(), 200, "OK", "application/json", &body);
        }
        // Con recepción apagada fuera de un escaneo activo, /register tampoco revela identidad (B10).
        ("POST", "/api/localsend/v2/register")
            if !shared.lock().unwrap().allows_register() =>
        {
            let _ = write_http_response(reader.get_mut(), 403, "Forbidden", "text/plain", b"");
        }
        ("POST", "/api/localsend/v2/register") => {
            let body = read_small_body(&mut reader, content_length, is_chunked, 256 * 1024);
            if let Ok(mut dto) = serde_json::from_slice::<AnnouncementDto>(&body) {
                // Un certificado de cliente que no corresponde a la huella anunciada es una
                // suplantación: no se registra.
                if client_fp.is_none_or(|fp| fingerprints_match(fp, &dto.fingerprint)) {
                    dto.announce = false;
                    handle_discovered_announcement(shared, dto, peer_ip, client_fp.is_some());
                }
            }
            let resp = build_info_response(shared);
            let out = serde_json::to_vec(&resp).unwrap_or_default();
            let _ = write_http_response(reader.get_mut(), 200, "OK", "application/json", &out);
        }
        ("POST", "/api/localsend/v2/prepare-upload") => {
            let body = read_small_body(&mut reader, content_length, is_chunked, 4 * 1024 * 1024);
            handle_prepare_upload(reader.get_mut(), shared, peer_ip, client_fp, &body);
        }
        ("POST", "/api/localsend/v2/upload") => {
            let params = parse_query_params(&query_str);
            handle_upload_stream(&mut reader, shared, &params, content_length, is_chunked);
        }
        ("POST", "/api/localsend/v2/cancel") => {
            let params = parse_query_params(&query_str);
            if let Some(sid) = params.get("sessionId") {
                shared.lock().unwrap().sessions.remove(sid);
            }
            let _ = write_http_response(reader.get_mut(), 200, "OK", "text/plain", b"");
        }
        // =================================================================
        // Rutas privadas de Graft (ADR 0018) — mTLS estricto obligatorio
        // =================================================================
        ("POST", "/api/malus/v1/graft/pair/start") => {
            let body = read_small_body(&mut reader, content_length, is_chunked, 16 * 1024);
            handle_graft_pair_start(reader.get_mut(), shared, client_fp, &body);
        }
        ("POST", "/api/malus/v1/graft/pair/finish") => {
            let body = read_small_body(&mut reader, content_length, is_chunked, 16 * 1024);
            handle_graft_pair_finish(reader.get_mut(), shared, client_fp, &body);
        }
        ("GET", "/api/malus/v1/graft/activity") => {
            handle_graft_get_activity(reader.get_mut(), shared, client_fp);
        }
        ("POST", "/api/malus/v1/graft/file") => {
            let body = read_small_body(&mut reader, content_length, is_chunked, 16 * 1024);
            handle_graft_post_file(reader.get_mut(), shared, client_fp, &body);
        }
        ("GET", "/api/malus/v1/graft/clipboard") => {
            handle_graft_get_clipboard(reader.get_mut(), shared, client_fp);
        }
        ("POST", "/api/malus/v1/graft/spatial") => {
            if let Some(fp) = require_my_device_fp(reader.get_mut(), shared, client_fp) {
                let handler = shared.lock().unwrap().spatial_handler.clone();
                if let Some(handler) = handler {
                    let upgrade_resp = format!(
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: {}\r\nConnection: Upgrade\r\n\r\n",
                        malus_de_common::spatial::SPATIAL_UPGRADE_PROTOCOL,
                    );
                    if reader.get_mut().write_all(upgrade_resp.as_bytes()).is_ok()
                        && reader.get_mut().flush().is_ok()
                    {
                        let leftover = reader.buffer().to_vec();
                        let stream = reader.into_inner();
                        handler(stream, leftover, fp);
                    }
                } else {
                    let _ = write_http_response(
                        reader.get_mut(),
                        503,
                        "Service Unavailable",
                        "text/plain",
                        b"Spatial handler unavailable",
                    );
                }
            }
        }
        _ => {
            let _ = write_http_response(reader.get_mut(), 404, "Not Found", "text/plain", b"");
        }
    }
}

fn build_info_response(shared: &Arc<Mutex<LocalSendShared>>) -> InfoResponseDto {
    let st = shared.lock().unwrap();
    InfoResponseDto {
        alias: st.alias.clone(),
        version: LOCALSEND_PROTOCOL_VERSION.to_string(),
        device_model: Some(st.device_model.clone()),
        device_type: Some("desktop".to_string()),
        fingerprint: st.fingerprint.clone(),
        download: false,
    }
}

fn handle_prepare_upload(
    stream: &mut LinkStream,
    shared: &Arc<Mutex<LocalSendShared>>,
    peer_ip: IpAddr,
    client_fp: Option<&str>,
    body: &[u8],
) {
    let Ok(req) = serde_json::from_slice::<PrepareUploadRequest>(body) else {
        let _ = write_http_response(stream, 400, "Bad Request", "text/plain", b"Invalid JSON");
        return;
    };

    // Un certificado de cliente que no corresponde a la huella anunciada es una suplantación,
    // sea cual sea la visibilidad.
    if client_fp.is_some_and(|fp| !fingerprints_match(fp, &req.info.fingerprint)) {
        warn!(
            "🔒 [LocalSend] '{}' ({}) anuncia una huella que no es la de su certificado",
            req.info.alias, peer_ip
        );
        let _ = write_http_response(stream, 403, "Forbidden", "text/plain", b"Identity mismatch");
        return;
    }

    let (mode, is_contact) = {
        let mut st = shared.lock().unwrap();
        let m = st.effective_mode();
        (m, st.contacts.contains_key(&req.info.fingerprint))
    };
    let reject_contacts_only = |stream: &mut LinkStream, why: &str| {
        info!(
            "🔒 [LocalSend] Solicitud rechazada en 'Solo contactos' de '{}' ({}): {}",
            req.info.alias, peer_ip, why
        );
        let _ = write_http_response(
            stream,
            403,
            "Forbidden",
            "text/plain",
            b"Trusted contacts only",
        );
    };
    // Solo el certificado de cliente TLS en la conexión entrante prueba posesión real de la
    // clave privada del contacto; un callback TLS sin reto es eludible por retransmisión TCP (A6).
    let sender_authenticated = client_fp.is_some();
    match mode {
        AirDropMode::Off => {
            let _ = write_http_response(stream, 403, "Forbidden", "text/plain", b"Receiving off");
            return;
        }
        AirDropMode::ContactsOnly => {
            if !is_contact {
                reject_contacts_only(stream, "no es un contacto");
                return;
            }
        }
        AirDropMode::Everyone => {}
    }

    // Actualizar el par en nuestra lista de descubiertos solo tras validar modo/contactos.
    let mut peer_dto = req.info.clone();
    peer_dto.announce = false;
    handle_discovered_announcement(shared, peer_dto, peer_ip, sender_authenticated);

    if req.files.is_empty() {
        let _ = write_http_response(stream, 400, "Bad Request", "text/plain", b"No files");
        return;
    }

    if req.files.keys().any(|fid| !is_valid_file_id(fid)) {
        let _ = write_http_response(stream, 400, "Bad Request", "text/plain", b"Invalid fileId");
        return;
    }

    // Límites antes de preguntar: archivos, espacio libre y sesiones a la vez (ADR 0024, M2).
    let sizes: Vec<u64> = req.files.values().map(|f| f.size).collect();
    let (downloads_dir, active_sessions) = {
        let st = shared.lock().unwrap();
        (st.downloads_dir.clone(), st.sessions.len())
    };
    if let Err((code, reason, body)) =
        check_incoming_offer(&sizes, free_space_bytes(&downloads_dir), active_sessions)
    {
        info!(
            "🔒 [LocalSend] Oferta de '{}' ({}) rechazada: {}",
            req.info.alias,
            peer_ip,
            String::from_utf8_lossy(body)
        );
        let _ = write_http_response(stream, code, reason, "text/plain", body);
        return;
    }

    // Solo se acepta sin preguntar a un contacto autenticado con certificado de cliente TLS (A6).
    // Cualquier otra oferta (incluida app LocalSend sin cert de cliente) pide confirmación explícita.
    let needs_prompt = !(is_contact && sender_authenticated);
    if needs_prompt && !ask_to_accept(shared, &req) {
        info!(
            "🔒 [LocalSend] Transferencia de '{}' ({}) rechazada o sin respuesta",
            req.info.alias, peer_ip
        );
        let _ = write_http_response(stream, 403, "Forbidden", "text/plain", b"Rejected");
        return;
    }

    let mut st = shared.lock().unwrap();
    // Mientras se preguntaba pudieron abrirse otras sesiones.
    if st.sessions.len() >= MAX_INCOMING_SESSIONS {
        drop(st);
        let _ = write_http_response(stream, 409, "Conflict", "text/plain", b"Too many sessions");
        return;
    }

    // Si solo llega texto/enlace con `preview` y tamaño pequeño, guardamos o notificamos
    let session_id = random_hex(16);
    let mut token_map = HashMap::new();
    let mut pending = HashMap::new();
    for (fid, fdto) in &req.files {
        let tok = random_hex(16);
        token_map.insert(fid.clone(), tok.clone());
        pending.insert(
            fid.clone(),
            PendingFile {
                file_name: fdto.file_name.clone(),
                size: fdto.size,
                token: tok,
                state: UploadState::Pending,
            },
        );
    }

    st.sessions.insert(
        session_id.clone(),
        IncomingSession {
            sender_alias: req.info.alias.clone(),
            created_at: Instant::now(),
            files: pending,
        },
    );
    drop(st);

    info!(
        "📥 [LocalSend] Aceptando {} archivo(s) de '{}' (session={}…)",
        req.files.len(),
        req.info.alias,
        &session_id[..session_id.len().min(8)]
    );

    let resp = PrepareUploadResponse {
        session_id,
        files: token_map,
    };
    let out = serde_json::to_vec(&resp).unwrap_or_default();
    let _ = write_http_response(stream, 200, "OK", "application/json", &out);
}

/// Firma de [`ask_airdrop`]: título, cuerpo, «Aceptar», «Rechazar» y tiempo máximo.
type AskUserFn = fn(&str, &str, &str, &str, Duration) -> bool;

/// Respuesta HTTP de rechazo: código, motivo y cuerpo.
type Refusal = (u16, &'static str, &'static [u8]);

/// Comprueba una oferta entrante: número de archivos, espacio libre (con margen; `None`
/// si no se pudo medir) y sesiones abiertas (ADR 0024, M2).
fn check_incoming_offer(
    sizes: &[u64],
    free_bytes: Option<u64>,
    active_sessions: usize,
) -> Result<(), Refusal> {
    if sizes.len() > MAX_FILES_PER_SESSION {
        return Err((400, "Bad Request", b"Too many files"));
    }
    if active_sessions >= MAX_INCOMING_SESSIONS {
        return Err((409, "Conflict", b"Too many sessions"));
    }
    // Una suma que desborda es una oferta imposible: se rechaza aunque no se sepa el espacio.
    let needed = sizes
        .iter()
        .try_fold(FREE_SPACE_MARGIN_BYTES, |acc, size| acc.checked_add(*size));
    match (needed, free_bytes) {
        (None, _) => Err((413, "Payload Too Large", b"Not enough space")),
        (Some(needed), Some(free)) if needed > free => {
            Err((413, "Payload Too Large", b"Not enough space"))
        }
        _ => Ok(()),
    }
}

/// Bytes libres en el sistema de archivos de `dir`.
fn free_space_bytes(dir: &Path) -> Option<u64> {
    let info = gio::File::for_path(dir)
        .query_filesystem_info(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE, gio::Cancellable::NONE)
        .ok()?;
    info.has_attribute(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE)
        .then(|| info.attribute_uint64(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE))
}

/// Pregunta al usuario si acepta la oferta; una sola pregunta a la vez. Bloquea el hilo
/// de la conexión hasta la respuesta o [`ACCEPT_PROMPT_TIMEOUT`].
fn ask_to_accept(shared: &Arc<Mutex<LocalSendShared>>, req: &PrepareUploadRequest) -> bool {
    {
        let mut st = shared.lock().unwrap();
        if st.prompt_active {
            return false;
        }
        st.prompt_active = true;
    }
    let mut names: Vec<&str> = req.files.values().map(|f| f.file_name.as_str()).collect();
    names.sort_unstable();
    let mut listed: Vec<String> = names
        .iter()
        .take(PROMPT_LISTED_FILES)
        .map(|n| n.chars().take(60).collect())
        .collect();
    if names.len() > PROMPT_LISTED_FILES {
        listed.push("…".to_string());
    }
    let total = req.files.values().fold(0u64, |acc, f| acc.saturating_add(f.size));
    let sender: String = req.info.alias.chars().take(60).collect();
    let ask_user = shared.lock().unwrap().ask_user;
    let accepted = ask_user(
        &tf("link.localsend_ask_title", &[("sender", &sender)]),
        &tf(
            "link.localsend_ask_body",
            &[
                ("count", &req.files.len().to_string()),
                ("size", &glib::format_size(total)),
                ("names", &listed.join(", ")),
            ],
        ),
        t("link.localsend_ask_accept"),
        t("link.localsend_ask_reject"),
        ACCEPT_PROMPT_TIMEOUT,
    );
    shared.lock().unwrap().prompt_active = false;
    accepted
}

/// Escritor que falla si se le da más de `remaining` bytes: el emisor no puede mandar
/// más de lo que declaró, ni siquiera en un cuerpo `chunked` (ADR 0024, M2).
struct LimitedWriter<'a, W: Write> {
    inner: &'a mut W,
    remaining: u64,
}

impl<W: Write> Write for LimitedWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() as u64 > self.remaining {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "más datos que el tamaño declarado",
            ));
        }
        let n = self.inner.write(buf)?;
        self.remaining -= n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Comprueba que ningún componente intermedio dentro de `downloads_dir` sea un enlace simbólico
/// y que el directorio padre real permanezca dentro de `downloads_dir` (ADR 0024, M7).
fn ensure_safe_destination_parent(downloads_dir: &Path, rel_path: &Path) -> io::Result<()> {
    let canonical_base = fs::canonicalize(downloads_dir)?;
    let mut cur = downloads_dir.to_path_buf();
    if let Some(parent) = rel_path.parent() {
        for comp in parent.components() {
            let std::path::Component::Normal(seg) = comp else {
                continue;
            };
            cur.push(seg);
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "subcarpeta destino es un enlace simbólico",
                        ));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir(&cur)?;
                }
                Err(e) => return Err(e),
            }
        }
    }
    let canonical_parent = fs::canonicalize(&cur)?;
    if !canonical_parent.starts_with(&canonical_base) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "destino fuera de la carpeta de Descargas",
        ));
    }
    Ok(())
}

fn handle_upload_stream(
    reader: &mut BufReader<LinkStream>,
    shared: &Arc<Mutex<LocalSendShared>>,
    params: &HashMap<String, String>,
    content_length: Option<u64>,
    is_chunked: bool,
) {
    let (Some(session_id), Some(file_id), Some(token)) = (
        params.get("sessionId"),
        params.get("fileId"),
        params.get("token"),
    ) else {
        let _ = write_http_response(
            reader.get_mut(),
            400,
            "Bad Request",
            "text/plain",
            b"Missing query params",
        );
        return;
    };

    // Transición atómica Pending -> InProgress bajo el mutex para impedir reenvío infinito (M6).
    let (downloads_dir, raw_file_name, sender_alias, declared_size) = {
        let mut st = shared.lock().unwrap();
        let downloads_dir = st.downloads_dir.clone();
        let Some(sess) = st.sessions.get_mut(session_id) else {
            drop(st);
            let _ = write_http_response(
                reader.get_mut(),
                403,
                "Forbidden",
                "text/plain",
                b"Invalid session",
            );
            return;
        };
        let sender_alias = sess.sender_alias.clone();
        let Some(pf) = sess.files.get_mut(file_id) else {
            drop(st);
            let _ = write_http_response(
                reader.get_mut(),
                403,
                "Forbidden",
                "text/plain",
                b"Invalid fileId",
            );
            return;
        };
        if pf.token != *token {
            drop(st);
            let _ = write_http_response(
                reader.get_mut(),
                403,
                "Forbidden",
                "text/plain",
                b"Invalid token",
            );
            return;
        }
        if pf.state != UploadState::Pending {
            drop(st);
            let _ = write_http_response(
                reader.get_mut(),
                409,
                "Conflict",
                "text/plain",
                b"File already uploaded or in progress",
            );
            return;
        }
        pf.state = UploadState::InProgress;
        (downloads_dir, pf.file_name.clone(), sender_alias, pf.size)
    };

    let mark_file_state = |shared: &Arc<Mutex<LocalSendShared>>, new_state: UploadState| {
        let mut st = shared.lock().unwrap();
        if let Some(sess) = st.sessions.get_mut(session_id) {
            if let Some(pf) = sess.files.get_mut(file_id) {
                pf.state = new_state;
            }
            if sess
                .files
                .values()
                .all(|f| matches!(f.state, UploadState::Completed | UploadState::Failed))
            {
                st.sessions.remove(session_id);
            }
        }
    };

    // Sin longitud ni `chunked` no se sabría cuándo parar (ADR 0024, M2).
    if !is_chunked && content_length.is_none() {
        mark_file_state(shared, UploadState::Failed);
        let _ = write_http_response(
            reader.get_mut(),
            411,
            "Length Required",
            "text/plain",
            b"Length required",
        );
        return;
    }
    if content_length.is_some_and(|len| len != declared_size) {
        mark_file_state(shared, UploadState::Failed);
        let _ = write_http_response(
            reader.get_mut(),
            413,
            "Payload Too Large",
            "text/plain",
            b"Size mismatch",
        );
        return;
    }
    if let (Some(needed), Some(free)) = (
        declared_size.checked_add(FREE_SPACE_MARGIN_BYTES),
        free_space_bytes(&downloads_dir),
    ) {
        if needed > free {
            mark_file_state(shared, UploadState::Failed);
            let _ = write_http_response(
                reader.get_mut(),
                413,
                "Payload Too Large",
                "text/plain",
                b"Not enough space",
            );
            return;
        }
    }

    let rel_path = sanitize_relative_filename(&raw_file_name, file_id);
    if let Err(err) = ensure_safe_destination_parent(&downloads_dir, &rel_path) {
        mark_file_state(shared, UploadState::Failed);
        warn!("🔒 [LocalSend] Ruta destino rechazada ({}): {}", raw_file_name, err);
        let _ = write_http_response(
            reader.get_mut(),
            403,
            "Forbidden",
            "text/plain",
            b"Unsafe destination path",
        );
        return;
    }
    let final_path = unique_destination_path(&downloads_dir, &rel_path);
    let tmp_path = downloads_dir.join(format!(".localsend-{}.part", random_hex(16)));

    let write_res = (|| -> io::Result<u64> {
        let mut out_file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        let mut limited = LimitedWriter {
            inner: &mut out_file,
            remaining: declared_size,
        };
        let written = if is_chunked {
            copy_chunked_body(reader, &mut limited)?
        } else {
            copy_exact_body(reader, &mut limited, declared_size)?
        };
        limited.flush()?;
        if written != declared_size {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "el archivo no tiene el tamaño declarado",
            ));
        }
        Ok(written)
    })();

    match write_res {
        Ok(bytes) => {
            if let Err(err) = fs::rename(&tmp_path, &final_path) {
                let _ = fs::remove_file(&tmp_path);
                mark_file_state(shared, UploadState::Failed);
                warn!("⚠️ [LocalSend] Error guardando archivo final: {}", err);
                let _ = write_http_response(
                    reader.get_mut(),
                    500,
                    "Internal Server Error",
                    "text/plain",
                    b"Save failed",
                );
                return;
            }
            let display_name = final_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&raw_file_name)
                .to_string();

            mark_file_state(shared, UploadState::Completed);
            {
                let mut st = shared.lock().unwrap();
                st.last_received_files.insert(0, display_name.clone());
                st.last_received_files.truncate(12);
            }

            info!(
                "✅ [LocalSend] Recibido '{}' ({} B) desde '{}' en {:?}",
                display_name, bytes, sender_alias, final_path
            );
            notify_airdrop(
                &tf("link.localsend_received_title", &[("sender", &sender_alias)]),
                &tf(
                    "link.notif_received_body",
                    &[
                        ("file", &display_name),
                        ("dir", &downloads_dir.display().to_string()),
                    ],
                ),
            );
            let _ = write_http_response(reader.get_mut(), 200, "OK", "text/plain", b"");
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            mark_file_state(shared, UploadState::Failed);
            warn!("⚠️ [LocalSend] Fallo recibiendo archivo: {}", err);
            let _ = write_http_response(
                reader.get_mut(),
                500,
                "Internal Server Error",
                "text/plain",
                b"Stream failed",
            );
        }
    }
}

// =========================================================================
// Cliente HTTP/1.1 saliente (streaming para archivos grandes)
// =========================================================================

fn http_post_json(
    ip: IpAddr,
    port: u16,
    protocol: &str,
    auth: &PeerAuth,
    path: &str,
    body: &[u8],
) -> Result<(u16, Vec<u8>), String> {
    http_post_bytes(ip, port, protocol, auth, path, "application/json; charset=utf-8", body)
}

fn http_post_bytes(
    ip: IpAddr,
    port: u16,
    protocol: &str,
    auth: &PeerAuth,
    path: &str,
    content_type: &str,
    body: &[u8],
) -> Result<(u16, Vec<u8>), String> {
    let mut stream = connect_peer_stream(ip, port, protocol, auth)?;
    let header = format!(
        "POST {} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        path,
        ip,
        port,
        content_type,
        body.len()
    );
    stream
        .write_all(header.as_bytes())
        .map_err(|e| format!("Error enviando cabecera HTTP: {}", e))?;
    stream
        .write_all(body)
        .map_err(|e| format!("Error enviando cuerpo HTTP: {}", e))?;
    stream.flush().ok();
    read_http_response(stream)
}

fn http_post_file_stream(
    ip: IpAddr,
    port: u16,
    protocol: &str,
    auth: &PeerAuth,
    path: &str,
    file_path: &Path,
    file_size: u64,
) -> Result<(u16, Vec<u8>), String> {
    let mut stream = connect_peer_stream(ip, port, protocol, auth)?;
    let header = format!(
        "POST {} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        path, ip, port, file_size
    );
    stream
        .write_all(header.as_bytes())
        .map_err(|e| format!("Error enviando cabecera upload: {}", e))?;

    let mut file = File::open(file_path).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        stream
            .write_all(&buf[..n])
            .map_err(|e| format!("Error transmitiendo archivo: {}", e))?;
    }
    stream.flush().ok();
    read_http_response(stream)
}

fn read_http_response(stream: LinkStream) -> Result<(u16, Vec<u8>), String> {
    read_http_response_bounded(stream, 4 * 1024 * 1024)
}

fn read_http_response_bounded(
    stream: LinkStream,
    max_body_bytes: usize,
) -> Result<(u16, Vec<u8>), String> {
    let mut reader = BufReader::new(stream);
    let status_line = read_line_limited(&mut reader, MAX_HTTP_LINE_BYTES)
        .map_err(|e| format!("Error leyendo respuesta HTTP: {}", e))?
        .ok_or_else(|| "Respuesta HTTP vacía".to_string())?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("Respuesta HTTP inválida: '{}'", status_line.trim()))?;

    let mut headers: HashMap<String, String> = HashMap::new();
    let mut header_count = 0usize;
    while let Some(line) = read_line_limited(&mut reader, MAX_HTTP_LINE_BYTES)
        .map_err(|e| format!("Error leyendo cabeceras HTTP: {}", e))?
    {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_HTTP_HEADERS {
            return Err("Demasiadas cabeceras HTTP en la respuesta".to_string());
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_length = headers
        .get("content-length")
        .and_then(|v| v.parse::<u64>().ok());
    let is_chunked = headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);

    let body = if status == 204 {
        Vec::new()
    } else {
        read_small_body(&mut reader, content_length, is_chunked, max_body_bytes)
    };
    Ok((status, body))
}

fn http_get_bounded(
    ip: IpAddr,
    port: u16,
    protocol: &str,
    auth: &PeerAuth,
    path: &str,
    max_body_bytes: usize,
) -> Result<(u16, Vec<u8>), String> {
    let mut stream = connect_peer_stream(ip, port, protocol, auth)?;
    let header = format!(
        "GET {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n\r\n",
        path, ip, port
    );
    stream
        .write_all(header.as_bytes())
        .map_err(|e| format!("Error enviando GET HTTP: {}", e))?;
    stream.flush().ok();
    read_http_response_bounded(stream, max_body_bytes)
}

// =========================================================================
// Handlers HTTP/mTLS y cliente de Graft (ADR 0018, Fases 1–5)
// =========================================================================

fn require_my_device_fp<'a>(
    stream: &mut LinkStream,
    shared: &Arc<Mutex<LocalSendShared>>,
    client_fp: Option<&'a str>,
) -> Option<&'a str> {
    let Some(fp) = client_fp else {
        let _ = write_http_response(
            stream,
            403,
            "Forbidden",
            "text/plain",
            b"mTLS client certificate required",
        );
        return None;
    };
    let is_mine = shared.lock().unwrap().is_my_device(fp);
    if !is_mine {
        let _ = write_http_response(
            stream,
            403,
            "Forbidden",
            "text/plain",
            b"Not in my_devices",
        );
        return None;
    }
    Some(fp)
}

fn handle_graft_pair_start(
    stream: &mut LinkStream,
    shared: &Arc<Mutex<LocalSendShared>>,
    client_fp: Option<&str>,
    body: &[u8],
) {
    let Some(fp) = client_fp else {
        let _ = write_http_response(
            stream,
            403,
            "Forbidden",
            "text/plain",
            b"mTLS client certificate required",
        );
        return;
    };
    let Ok(req) = serde_json::from_slice::<PairStartRequest>(body) else {
        let _ = write_http_response(stream, 400, "Bad Request", "text/plain", b"Invalid JSON");
        return;
    };
    let res = {
        let mut st = shared.lock().unwrap();
        let our_fp = st.fingerprint.clone();
        let our_alias = st.alias.clone();
        let our_model = st.device_model.clone();
        match st.pairing.as_mut() {
            Some(window) => window.handle_start(&our_fp, fp, &our_alias, &our_model, &req),
            None => Err("Emparejamiento no activo".to_string()),
        }
    };
    match res {
        Ok(resp) => {
            let out = serde_json::to_vec(&resp).unwrap_or_default();
            let _ = write_http_response(stream, 200, "OK", "application/json", &out);
        }
        Err(msg) => {
            let _ = write_http_response(stream, 403, "Forbidden", "text/plain", msg.as_bytes());
        }
    }
}

fn handle_graft_pair_finish(
    stream: &mut LinkStream,
    shared: &Arc<Mutex<LocalSendShared>>,
    client_fp: Option<&str>,
    body: &[u8],
) {
    let Some(fp) = client_fp else {
        let _ = write_http_response(
            stream,
            403,
            "Forbidden",
            "text/plain",
            b"mTLS client certificate required",
        );
        return;
    };
    let Ok(req) = serde_json::from_slice::<PairFinishRequest>(body) else {
        let _ = write_http_response(stream, 400, "Bad Request", "text/plain", b"Invalid JSON");
        return;
    };
    let res = {
        let mut st = shared.lock().unwrap();
        let outcome = match st.pairing.as_mut() {
            Some(window) => window.handle_finish(fp, &req),
            None => Err("Emparejamiento no activo".to_string()),
        };
        if st.pairing.as_ref().is_some_and(|w| !w.is_active()) {
            st.pairing = None;
        }
        if let Ok(ref device) = outcome {
            st.store_my_device(device.clone());
        }
        outcome
    };
    match res {
        Ok(device) => {
            info!(
                "🔗 [Graft] Equipo emparejado en «Mis equipos»: '{}' ({}…)",
                device.alias,
                &device.fingerprint[..device.fingerprint.len().min(12)]
            );
            let out = serde_json::to_vec(&PairFinishResponse { paired: true }).unwrap_or_default();
            let _ = write_http_response(stream, 200, "OK", "application/json", &out);
        }
        Err(msg) => {
            warn!("🔒 [Graft] Intento de emparejamiento fallido: {}", msg);
            let _ = write_http_response(stream, 403, "Forbidden", "text/plain", msg.as_bytes());
        }
    }
}

fn handle_graft_get_activity(
    stream: &mut LinkStream,
    shared: &Arc<Mutex<LocalSendShared>>,
    client_fp: Option<&str>,
) {
    if require_my_device_fp(stream, shared, client_fp).is_none() {
        return;
    }
    let act_opt = {
        let st = shared.lock().unwrap();
        st.graft.active_local_activity(unix_now_secs()).cloned()
    };
    match act_opt {
        Some(act) => {
            let out = serde_json::to_vec(&act).unwrap_or_default();
            let _ = write_http_response(stream, 200, "OK", "application/json", &out);
        }
        None => {
            let _ = write_http_response(stream, 204, "No Content", "text/plain", b"");
        }
    }
}

fn handle_graft_post_file(
    stream: &mut LinkStream,
    shared: &Arc<Mutex<LocalSendShared>>,
    client_fp: Option<&str>,
    body: &[u8],
) {
    if require_my_device_fp(stream, shared, client_fp).is_none() {
        return;
    }
    let Ok(req) = serde_json::from_slice::<GraftFileRequest>(body) else {
        let _ = write_http_response(stream, 400, "Bad Request", "text/plain", b"Invalid JSON");
        return;
    };
    // Solo se permite descargar el archivo exacto que está actualmente ofrecido en la actividad activa.
    let offered_path = {
        let st = shared.lock().unwrap();
        let Some(act) = st.graft.active_local_activity(unix_now_secs()) else {
            drop(st);
            let _ = write_http_response(
                stream,
                403,
                "Forbidden",
                "text/plain",
                b"No active graft activity",
            );
            return;
        };
        match &act.target {
            GraftTarget::File {
                path,
                is_dir: false,
                ..
            } if path == &req.path => path.clone(),
            _ => {
                drop(st);
                let _ = write_http_response(
                    stream,
                    403,
                    "Forbidden",
                    "text/plain",
                    b"Requested path is not the active offered file",
                );
                return;
            }
        }
    };

    if is_desktop_entry_path(&offered_path) {
        let _ = write_http_response(
            stream,
            403,
            "Forbidden",
            "text/plain",
            b"Desktop entry files are not transferable",
        );
        return;
    }

    let Some(resolved) = resolve_portable_path(&offered_path) else {
        let _ = write_http_response(stream, 403, "Forbidden", "text/plain", b"Invalid path");
        return;
    };
    let Ok(meta) = fs::metadata(&resolved) else {
        let _ = write_http_response(stream, 404, "Not Found", "text/plain", b"File not found");
        return;
    };
    if !meta.is_file() || meta.len() > MAX_GRAFT_FILE_DOWNLOAD_BYTES {
        let _ = write_http_response(
            stream,
            413,
            "Payload Too Large",
            "text/plain",
            b"File not eligible",
        );
        return;
    }
    let Ok(mut file) = File::open(&resolved) else {
        let _ = write_http_response(stream, 404, "Not Found", "text/plain", b"Cannot open file");
        return;
    };

    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        meta.len()
    );
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }
    let mut buf = [0u8; 64 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if stream.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let _ = stream.flush();
}

fn handle_graft_get_clipboard(
    stream: &mut LinkStream,
    shared: &Arc<Mutex<LocalSendShared>>,
    client_fp: Option<&str>,
) {
    if require_my_device_fp(stream, shared, client_fp).is_none() {
        return;
    }
    let dto_opt = {
        let st = shared.lock().unwrap();
        st.graft
            .active_local_clipboard(unix_now_secs())
            .map(|c| GraftClipboardDto {
                mime_type: c.mime_type.clone(),
                sha256: c.sha256.clone(),
                updated_at: c.updated_at,
                data_hex: encode_hex(&c.data),
            })
    };
    match dto_opt {
        Some(dto) => {
            let out = serde_json::to_vec(&dto).unwrap_or_default();
            let _ = write_http_response(stream, 200, "OK", "application/json", &out);
        }
        None => {
            let _ = write_http_response(stream, 204, "No Content", "text/plain", b"");
        }
    }
}

/// Realiza el emparejamiento SPAKE2 completo como Equipo B contra `ip:port` sobre mTLS.
fn join_pairing_with_endpoint(
    shared: &Arc<Mutex<LocalSendShared>>,
    ip: IpAddr,
    port: u16,
    known_fp: Option<&str>,
    code: &str,
) -> Result<MyDevice, String> {
    let norm_code = normalize_code(code);
    if norm_code.len() != 6 {
        return Err("El código de emparejamiento debe tener 6 dígitos".to_string());
    }
    let (our_fp, our_alias, our_model, client_identity) = {
        let st = shared.lock().unwrap();
        let ident = st.cert_path.clone().zip(st.key_path.clone());
        (
            st.fingerprint.clone(),
            st.alias.clone(),
            st.device_model.clone(),
            ident,
        )
    };
    if client_identity.is_none() {
        return Err("Este equipo no tiene certificado TLS configurado para mTLS".to_string());
    }
    let auth = PeerAuth {
        expected_fingerprint: known_fp.map(str::to_string),
        client_identity,
    };

    // Paso 1: abrir conexión TLS y obtener la huella real del certificado del servidor (Equipo A).
    let mut start_stream = connect_peer_stream(ip, port, "https", &auth)?;
    let server_fp = match &start_stream {
        LinkStream::Tls(tls) => tls.peer_certificate().as_ref().and_then(certificate_sha256),
        LinkStream::Plain(_) => None,
    }
    .ok_or_else(|| "El equipo destino no presentó un certificado TLS válido".to_string())?;
    if server_fp.eq_ignore_ascii_case(&our_fp) {
        return Err("No puedes emparejar un equipo consigo mismo".to_string());
    }

    let (client_state, start_req) = ClientPairingState::start(&norm_code, &server_fp, &our_fp);
    let start_body = serde_json::to_vec(&start_req).map_err(|e| e.to_string())?;
    let start_hdr = format!(
        "POST /api/malus/v1/graft/pair/start HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        ip,
        port,
        start_body.len()
    );
    start_stream
        .write_all(start_hdr.as_bytes())
        .and_then(|_| start_stream.write_all(&start_body))
        .map_err(|e| format!("Error enviando pair/start: {}", e))?;
    start_stream.flush().ok();
    let (st1, body1) = read_http_response_bounded(start_stream, 64 * 1024)?;
    if st1 != 200 {
        let detail = String::from_utf8_lossy(&body1).trim().to_string();
        return Err(if detail.is_empty() {
            format!("El equipo rechazó el emparejamiento (HTTP {})", st1)
        } else {
            detail
        });
    }
    let start_resp: PairStartResponse =
        serde_json::from_slice(&body1).map_err(|e| format!("Respuesta pair/start inválida: {}", e))?;

    // Paso 2: verificar MAC del Equipo A (atado a ambos certificados TLS) y enviar MAC del Equipo B.
    let (finish_req, peer_device) =
        client_state.verify_and_build_finish(&start_resp, &our_alias, &our_model)?;
    let finish_body = serde_json::to_vec(&finish_req).map_err(|e| e.to_string())?;
    let finish_auth = PeerAuth {
        expected_fingerprint: Some(server_fp.clone()),
        client_identity: PeerAuth::our_identity(shared),
    };
    let (st2, body2) = http_post_json(
        ip,
        port,
        "https",
        &finish_auth,
        "/api/malus/v1/graft/pair/finish",
        &finish_body,
    )?;
    if st2 != 200 {
        let detail = String::from_utf8_lossy(&body2).trim().to_string();
        return Err(if detail.is_empty() {
            format!("Fallo confirmando el emparejamiento (HTTP {})", st2)
        } else {
            detail
        });
    }
    let finish_resp: PairFinishResponse = serde_json::from_slice(&body2)
        .map_err(|e| format!("Respuesta pair/finish inválida: {}", e))?;
    if !finish_resp.paired {
        return Err("El equipo destino no completó el emparejamiento".to_string());
    }

    {
        let mut st = shared.lock().unwrap();
        st.store_my_device(peer_device.clone());
        let peer_id = format!("{}{}", LOCALSEND_PEER_PREFIX, peer_device.fingerprint);
        st.peers.entry(peer_id.clone()).or_insert(LocalSendPeer {
            id: peer_id,
            fingerprint: peer_device.fingerprint.clone(),
            alias: peer_device.alias.clone(),
            device_model: peer_device.device_model.clone(),
            device_type: peer_device.device_type.clone(),
            ip,
            port,
            protocol: "https".to_string(),
            last_seen: Instant::now(),
        });
    }
    send_multicast_announcement(shared, false, false);
    info!(
        "🔗 [Graft] Emparejado correctamente con '{}' ({}…)",
        peer_device.alias,
        &peer_device.fingerprint[..peer_device.fingerprint.len().min(12)]
    );
    Ok(peer_device)
}

fn fetch_remote_graft_activity(shared: &Arc<Mutex<LocalSendShared>>, peer: &LocalSendPeer) {
    if !peer.protocol.eq_ignore_ascii_case("https") {
        return;
    }
    let auth = PeerAuth::for_peer(shared, peer);
    let res = http_get_bounded(
        peer.ip,
        peer.port,
        "https",
        &auth,
        "/api/malus/v1/graft/activity",
        64 * 1024,
    );
    match res {
        Ok((200, body)) => {
            if let Ok(activity) = serde_json::from_slice::<GraftActivity>(&body) {
                if activity.validate().is_ok() {
                    let mut st = shared.lock().unwrap();
                    let (alias, model, dtype) = st
                        .my_device_by_fp(&peer.fingerprint)
                        .map(|d| {
                            (
                                if d.alias.is_empty() {
                                    peer.alias.clone()
                                } else {
                                    d.alias.clone()
                                },
                                if d.device_model.is_empty() {
                                    peer.device_model.clone()
                                } else {
                                    d.device_model.clone()
                                },
                                if d.device_type.is_empty() {
                                    peer.device_type.clone()
                                } else {
                                    d.device_type.clone()
                                },
                            )
                        })
                        .unwrap_or_else(|| {
                            (
                                peer.alias.clone(),
                                peer.device_model.clone(),
                                peer.device_type.clone(),
                            )
                        });
                    let offer = RemoteGraftOffer {
                        device_fingerprint: peer.fingerprint.clone(),
                        device_alias: alias,
                        device_model: model,
                        device_type: dtype,
                        activity,
                    };
                    st.graft.set_remote_offer(&peer.fingerprint, Some(offer));
                }
            }
        }
        Ok((204, _)) | Ok((403, _)) => {
            let mut st = shared.lock().unwrap();
            st.graft.set_remote_offer(&peer.fingerprint, None);
        }
        _ => {}
    }
}

fn fetch_remote_graft_clipboard(shared: &Arc<Mutex<LocalSendShared>>, peer: &LocalSendPeer) {
    if !peer.protocol.eq_ignore_ascii_case("https") {
        return;
    }
    let auth = PeerAuth::for_peer(shared, peer);
    // 4 MiB en hex son ~8 MiB + JSON; 10 MiB de cota estricta.
    let res = http_get_bounded(
        peer.ip,
        peer.port,
        "https",
        &auth,
        "/api/malus/v1/graft/clipboard",
        10 * 1024 * 1024,
    );
    let Ok((200, body)) = res else {
        return;
    };
    let Ok(dto) = serde_json::from_slice::<GraftClipboardDto>(&body) else {
        return;
    };
    let mime_lower = dto.mime_type.trim().to_ascii_lowercase();
    if mime_lower.is_empty() || mime_lower.len() > 128 || mime_lower.contains("svg") {
        return;
    }
    let Some(data) = decode_hex(&dto.data_hex) else {
        return;
    };
    if data.is_empty() || data.len() > MAX_UNIVERSAL_CLIPBOARD_BYTES {
        return;
    }
    let computed_sha = sha256_hex(&data);
    if !computed_sha.eq_ignore_ascii_case(&dto.sha256) {
        return;
    }
    {
        let mut st = shared.lock().unwrap();
        if !st.graft.enabled || !st.graft.universal_clipboard_enabled || st.graft.session_locked {
            return;
        }
        st.graft.mark_remote_clipboard_injected(computed_sha);
    }
    if let Err(err) = malus_de_common::clipboard::inject_remote(&dto.mime_type, &data) {
        warn!(
            "⚠️ [Graft] No se pudo inyectar portapapeles remoto de '{}': {}",
            peer.alias, err
        );
    } else {
        info!(
            "📋 [Graft] Portapapeles universal recibido de '{}' ({}, {} B)",
            peer.alias,
            dto.mime_type,
            data.len()
        );
    }
}

fn activate_graft_offer(
    shared: &Arc<Mutex<LocalSendShared>>,
    offer: &RemoteGraftOffer,
    peer_opt: Option<&LocalSendPeer>,
    downloads_dir: &Path,
) -> Result<String, String> {
    match &offer.activity.target {
        GraftTarget::Url { url } => {
            if !is_valid_graft_url(url) {
                return Err("URL de Graft inválida o esquema no permitido".to_string());
            }
            spawn_detached("xdg-open", &[url.as_str()])?;
            Ok(format!("Abriendo URL desde {}", offer.device_alias))
        }
        GraftTarget::File {
            path,
            is_dir: true,
            ..
        } => {
            let resolved = resolve_portable_path(path).unwrap_or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("/"))
            });
            let dir_to_open = if resolved.is_dir() {
                resolved
            } else {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .unwrap_or(resolved)
            };
            if offer.activity.app_id == "dev.malus.Terminal" {
                let dir_str = dir_to_open.to_string_lossy().to_string();
                spawn_detached("malus-de-terminal", &["--working-directory", &dir_str])?;
            } else if offer.activity.app_id == "dev.malus.Branches" {
                let mut act = offer.activity.clone();
                if let GraftTarget::File {
                    path: ref mut p, ..
                } = act.target
                {
                    *p = dir_to_open.to_string_lossy().to_string();
                }
                if let Ok(handoff_file) = write_graft_handoff_file(&act) {
                    let hf_str = handoff_file.to_string_lossy().to_string();
                    spawn_detached("malus-de-branches", &["--graft", &hf_str])?;
                } else {
                    let dir_str = dir_to_open.to_string_lossy().to_string();
                    spawn_detached("malus-de-branches", &[&dir_str])?;
                }
            } else {
                let dir_str = dir_to_open.to_string_lossy().to_string();
                spawn_detached("xdg-open", &[&dir_str])?;
            }
            Ok(format!("Continuando carpeta desde {}", offer.device_alias))
        }
        GraftTarget::File {
            path,
            size,
            is_dir: false,
            ..
        } => {
            if is_desktop_entry_path(path) {
                return Err("No se permite abrir lanzadores .desktop mediante Graft".to_string());
            }
            // Si el archivo ya existe localmente con el mismo tamaño, abrirlo directo; si no, descargarlo.
            let local_target = match resolve_portable_path(path) {
                Some(p)
                    if p.is_file()
                        && (*size == 0
                            || fs::metadata(&p).map(|m| m.len()).unwrap_or(0) == *size) =>
                {
                    p
                }
                _ => {
                    let peer = peer_opt.ok_or_else(|| {
                        "El equipo remoto no está accesible para descargar el archivo".to_string()
                    })?;
                    download_graft_file(shared, peer, path, downloads_dir)?
                }
            };
            if offer.activity.app_id == "dev.malus.Branches" {
                let mut act = offer.activity.clone();
                if let GraftTarget::File {
                    path: ref mut p, ..
                } = act.target
                {
                    *p = local_target.to_string_lossy().to_string();
                }
                if let Ok(handoff_file) = write_graft_handoff_file(&act) {
                    let hf_str = handoff_file.to_string_lossy().to_string();
                    spawn_detached("malus-de-branches", &["--graft", &hf_str])?;
                } else {
                    let p_str = local_target.to_string_lossy().to_string();
                    spawn_detached("malus-de-branches", &[&p_str])?;
                }
            } else {
                let p_str = local_target.to_string_lossy().to_string();
                spawn_detached("xdg-open", &[&p_str])?;
            }
            Ok(format!("Continuando archivo desde {}", offer.device_alias))
        }
        GraftTarget::None => {
            if offer.activity.app_id == "dev.malus.Terminal" {
                spawn_detached("malus-de-terminal", &[])?;
            } else if offer.activity.app_id == "dev.malus.Branches" {
                spawn_detached("malus-de-branches", &[])?;
            } else {
                return Err("Aplicación sin lanzador directo soportado".to_string());
            }
            Ok(format!("Continuando aplicación desde {}", offer.device_alias))
        }
    }
}

fn download_graft_file(
    shared: &Arc<Mutex<LocalSendShared>>,
    peer: &LocalSendPeer,
    remote_portable_path: &str,
    downloads_dir: &Path,
) -> Result<PathBuf, String> {
    if is_desktop_entry_path(remote_portable_path) {
        return Err("No se permite descargar archivos .desktop".to_string());
    }
    let auth = PeerAuth::for_peer(shared, peer);
    let body = serde_json::to_vec(&GraftFileRequest {
        path: remote_portable_path.to_string(),
    })
    .map_err(|e| e.to_string())?;
    let mut stream = connect_peer_stream(peer.ip, peer.port, "https", &auth)?;
    let header = format!(
        "POST /api/malus/v1/graft/file HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        peer.ip,
        peer.port,
        body.len()
    );
    stream
        .write_all(header.as_bytes())
        .and_then(|_| stream.write_all(&body))
        .map_err(|e| format!("Error solicitando archivo Graft: {}", e))?;
    stream.flush().ok();

    let mut reader = BufReader::new(stream);
    let status_line = read_line_limited(&mut reader, MAX_HTTP_LINE_BYTES)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Respuesta vacía al descargar archivo Graft".to_string())?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(500);
    let mut content_length: Option<u64> = None;
    let mut header_count = 0usize;
    while let Some(line) = read_line_limited(&mut reader, MAX_HTTP_LINE_BYTES)
        .map_err(|e| e.to_string())?
    {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_HTTP_HEADERS {
            return Err("Demasiadas cabeceras al descargar archivo Graft".to_string());
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<u64>().ok();
            }
        }
    }
    if status != 200 {
        return Err(format!("El equipo remoto rechazó la descarga (HTTP {})", status));
    }
    let len = content_length.ok_or_else(|| "Falta Content-Length en archivo Graft".to_string())?;
    if len > MAX_GRAFT_FILE_DOWNLOAD_BYTES {
        return Err("El archivo remoto supera el límite permitido para Graft".to_string());
    }

    let raw_name = Path::new(remote_portable_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("graft-file");
    let rel = sanitize_relative_filename(raw_name, "graft");
    ensure_safe_destination_parent(downloads_dir, &rel).map_err(|e| e.to_string())?;
    let final_path = unique_destination_path(downloads_dir, &rel);
    let tmp_path = downloads_dir.join(format!(".graft-{}.part", random_hex(12)));

    let write_res = (|| -> io::Result<()> {
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        let mut limited = LimitedWriter {
            inner: &mut out,
            remaining: len,
        };
        let written = copy_exact_body(&mut reader, &mut limited, len)?;
        limited.flush()?;
        if written != len {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "descarga incompleta",
            ));
        }
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Fallo guardando archivo Graft: {}", err));
    }
    fs::rename(&tmp_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("No se pudo finalizar archivo Graft: {}", e)
    })?;
    Ok(final_path)
}

fn spawn_detached(program: &str, args: &[&str]) -> Result<(), String> {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("No se pudo abrir '{}': {}", program, e))
}

fn write_http_response(
    stream: &mut LinkStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> io::Result<()> {
    let header = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        status,
        reason,
        content_type,
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}

fn read_small_body<R: BufRead>(
    reader: &mut R,
    content_length: Option<u64>,
    is_chunked: bool,
    max_bytes: usize,
) -> Vec<u8> {
    let mut out = Vec::new();
    if is_chunked {
        if copy_chunked_body_limited(reader, &mut out, max_bytes).is_err() {
            out.clear();
        }
    } else if let Some(len) = content_length {
        if len > max_bytes as u64 {
            return out;
        }
        // Lectura incremental por bloques de 8 KiB sin preasignar `content_length` (ADR 0024, M7).
        let mut remaining = len as usize;
        let mut buf = [0u8; 8 * 1024];
        while remaining > 0 {
            let want = remaining.min(buf.len());
            match reader.read(&mut buf[..want]) {
                Ok(0) | Err(_) => {
                    out.clear();
                    return out;
                }
                Ok(n) => {
                    out.extend_from_slice(&buf[..n]);
                    remaining -= n;
                }
            }
        }
    } else {
        let mut limited = reader.take(max_bytes as u64);
        let _ = limited.read_to_end(&mut out);
    }
    out
}

fn copy_exact_body<R: Read, W: Write>(reader: &mut R, writer: &mut W, len: u64) -> io::Result<u64> {
    let mut remaining = len;
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        let n = reader.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "EOF antes de completar Content-Length",
            ));
        }
        writer.write_all(&buf[..n])?;
        remaining -= n as u64;
        total += n as u64;
    }
    Ok(total)
}

fn copy_chunked_body<R: BufRead, W: Write>(reader: &mut R, writer: &mut W) -> io::Result<u64> {
    let mut total = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    let mut empty_lines = 0usize;
    while let Some(size_line) = read_line_limited(reader, MAX_HTTP_LINE_BYTES)? {
        let hex = size_line.trim().split(';').next().unwrap_or("").trim();
        if hex.is_empty() {
            empty_lines += 1;
            if empty_lines > MAX_EMPTY_CHUNK_LINES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Demasiadas líneas vacías en cuerpo chunked",
                ));
            }
            continue;
        }
        empty_lines = 0;
        let chunk_len = usize::from_str_radix(hex, 16)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Tamaño de chunk inválido"))?;
        if chunk_len == 0 {
            let _ = read_line_limited(reader, MAX_HTTP_LINE_BYTES);
            break;
        }
        let mut rem = chunk_len;
        while rem > 0 {
            let want = rem.min(buf.len());
            let n = reader.read(&mut buf[..want])?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "EOF en chunk HTTP",
                ));
            }
            writer.write_all(&buf[..n])?;
            rem -= n;
            total += n as u64;
        }
        let mut crlf = [0u8; 2];
        let _ = reader.read_exact(&mut crlf);
    }
    Ok(total)
}

fn copy_chunked_body_limited<R: BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<()> {
    let mut written = 0usize;
    let mut buf = [0u8; 8 * 1024];
    let mut empty_lines = 0usize;
    while let Some(size_line) = read_line_limited(reader, MAX_HTTP_LINE_BYTES)? {
        let hex = size_line.trim().split(';').next().unwrap_or("").trim();
        if hex.is_empty() {
            empty_lines += 1;
            if empty_lines > MAX_EMPTY_CHUNK_LINES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Demasiadas líneas vacías en cuerpo chunked",
                ));
            }
            continue;
        }
        empty_lines = 0;
        let chunk_len = usize::from_str_radix(hex, 16)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Tamaño de chunk inválido"))?;
        if chunk_len == 0 {
            let _ = read_line_limited(reader, MAX_HTTP_LINE_BYTES);
            break;
        }
        let mut rem = chunk_len;
        while rem > 0 {
            let remaining_budget = max_bytes.saturating_sub(written);
            if remaining_budget == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Cuerpo chunked excede el límite máximo",
                ));
            }
            let want = rem.min(buf.len()).min(remaining_budget);
            let n = reader.read(&mut buf[..want])?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "EOF en chunk HTTP",
                ));
            }
            out.extend_from_slice(&buf[..n]);
            written += n;
            rem -= n;
        }
        let mut crlf = [0u8; 2];
        let _ = reader.read_exact(&mut crlf);
    }
    Ok(())
}

// =========================================================================
// Identidad TLS autofirmada, saneamiento de rutas y utilidades
// =========================================================================

pub(crate) fn resolve_link_data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("malus-de/link");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home).join(".local/share/malus-de/link");
        }
    }
    // Nunca exponer identidad TLS (`key.pem`) en `/tmp` compartido (ADR 0024, B9).
    static PRIVATE_LINK_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    PRIVATE_LINK_DIR
        .get_or_init(|| {
            malus_de_common::sandbox::create_staging_dir(&std::env::temp_dir(), "malus_link_data")
                .unwrap_or_else(|_| PathBuf::from("/nonexistent-malus-link"))
        })
        .clone()
}

fn ensure_tls_identity(data_dir: &Path) -> (String, Option<PathBuf>, Option<PathBuf>, String) {
    let cert_path = data_dir.join("cert.pem");
    let key_path = data_dir.join("key.pem");

    if !cert_path.is_file() || !key_path.is_file() {
        let status = Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-keyout",
                &key_path.to_string_lossy(),
                "-out",
                &cert_path.to_string_lossy(),
                "-days",
                "3650",
                "-nodes",
                "-subj",
                "/CN=MalusLink",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if status.map(|s| s.success()).unwrap_or(false) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600));
            }
        }
    }

    if cert_path.is_file()
        && key_path.is_file()
        && gio::TlsCertificate::from_files(&cert_path, &key_path).is_ok()
    {
        if let Some(fp) = extract_cert_sha256_fingerprint(&cert_path) {
            return (fp, Some(cert_path), Some(key_path), "https".to_string());
        }
    }

    // Respaldo seguro en HTTP plano si openssl o TLS no están disponibles
    let fp_file = data_dir.join("fingerprint");
    let fp = fs::read_to_string(&fp_file)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() >= 16)
        .unwrap_or_else(|| {
            let gen = random_hex(32);
            let _ = fs::write(&fp_file, &gen);
            gen
        });
    (fp, None, None, "http".to_string())
}

fn extract_cert_sha256_fingerprint(cert_path: &Path) -> Option<String> {
    let out = Command::new("openssl")
        .args([
            "x509",
            "-in",
            &cert_path.to_string_lossy(),
            "-noout",
            "-fingerprint",
            "-sha256",
        ])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let hex_part = text.split('=').nth(1)?;
    let cleaned: String = hex_part
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_uppercase();
    if cleaned.len() == 64 {
        Some(cleaned)
    } else {
        None
    }
}

const CONTACTS_FILE: &str = "trusted_peers.json";

fn sorted_contacts(contacts: &HashMap<String, LinkContact>) -> Vec<LinkContact> {
    let mut list: Vec<LinkContact> = contacts.values().cloned().collect();
    // Los que aún no tienen nombre, al final.
    list.sort_by_cached_key(|c| (c.alias.is_empty(), c.alias.to_lowercase(), c.fingerprint.clone()));
    list
}

fn load_contacts(data_dir: &Path) -> HashMap<String, LinkContact> {
    /// Antes solo se guardaba la huella.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Contact(LinkContact),
        Fingerprint(String),
    }
    fs::read_to_string(data_dir.join(CONTACTS_FILE))
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<Stored>>(&raw).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|stored| match stored {
            Stored::Contact(contact) => contact,
            Stored::Fingerprint(fingerprint) => LinkContact {
                fingerprint,
                alias: String::new(),
                device_model: String::new(),
                device_type: String::new(),
                added: 0,
            },
        })
        .map(|contact| (contact.fingerprint.clone(), contact))
        .collect()
}

fn save_contacts(data_dir: &Path, list: &[LinkContact]) -> io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let json = serde_json::to_string_pretty(list)?;
    malus_de_common::config::write_file_atomic_if_changed(&data_dir.join(CONTACTS_FILE), &json)?;
    Ok(())
}

pub(crate) fn sanitize_relative_filename(raw: &str, fallback_id: &str) -> PathBuf {
    let normalized = raw.replace('\\', "/");
    let mut clean = PathBuf::new();
    for comp in Path::new(&normalized).components() {
        if let Component::Normal(seg) = comp {
            let s = seg.to_string_lossy();
            let trimmed = s.trim();
            if !trimmed.is_empty() && trimmed != "." && trimmed != ".." {
                clean.push(trimmed);
            }
        }
    }
    if clean.as_os_str().is_empty() {
        let safe_id: String = fallback_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(64)
            .collect();
        let suffix = if safe_id.is_empty() {
            "file"
        } else {
            &safe_id
        };
        PathBuf::from(format!("localsend-{}", suffix))
    } else {
        clean
    }
}

pub(crate) fn unique_destination_path(base_dir: &Path, rel: &Path) -> PathBuf {
    let candidate = base_dir.join(rel);
    if !candidate.exists() {
        return candidate;
    }
    let parent = candidate.parent().unwrap_or(base_dir);
    let stem = candidate
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = candidate.extension().and_then(|s| s.to_str());
    for n in 2..=9999 {
        let name = match ext {
            Some(e) => format!("{} ({}).{}", stem, n, e),
            None => format!("{} ({})", stem, n),
        };
        let next = parent.join(name);
        if !next.exists() {
            return next;
        }
    }
    parent.join(format!("{}-{}", stem, random_hex(6)))
}

pub(crate) fn parse_query_params(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(url_decode(k), url_decode(v));
        }
    }
    map
}

pub(crate) fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub(crate) fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(val) = u8::from_str_radix(
                std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""),
                16,
            ) {
                out.push(val);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn guess_mime_type(path: &Path) -> String {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("pdf") => "application/pdf",
        Some("txt" | "md" | "rs" | "toml" | "json") => "text/plain",
        Some("mp4" | "m4v") => "video/mp4",
        Some("mkv") => "video/x-matroska",
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        Some("zip") => "application/zip",
        Some("tar" | "gz" | "xz") => "application/gzip",
        _ => "application/octet-stream",
    }
    .to_string()
}

fn random_hex(num_bytes: usize) -> String {
    let mut bytes = vec![0u8; num_bytes];
    if let Ok(mut urandom) = File::open("/dev/urandom") {
        if urandom.read_exact(&mut bytes).is_ok() {
            return bytes.iter().map(|b| format!("{:02x}", b)).collect();
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:032x}", nanos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incoming_offer_limits() {
        const GIB: u64 = 1 << 30;
        assert!(check_incoming_offer(&[10, 20], Some(2 * GIB), 0).is_ok());
        // Sin medida del espacio libre solo cuentan los demás límites.
        assert!(check_incoming_offer(&[GIB], None, 0).is_ok());
        // Debe quedar el margen de 1 GiB libre.
        assert_eq!(check_incoming_offer(&[GIB], Some(2 * GIB - 1), 0).unwrap_err().0, 413);
        // Tamaños declarados que desbordan al sumar no pasan.
        assert_eq!(check_incoming_offer(&[u64::MAX, 1], Some(u64::MAX), 0).unwrap_err().0, 413);
        assert_eq!(
            check_incoming_offer(&vec![1; MAX_FILES_PER_SESSION + 1], None, 0).unwrap_err().0,
            400
        );
        assert_eq!(check_incoming_offer(&[1], None, MAX_INCOMING_SESSIONS).unwrap_err().0, 409);
    }

    #[test]
    fn limited_writer_refuses_more_than_declared() {
        let mut out = Vec::new();
        let mut w = LimitedWriter { inner: &mut out, remaining: 5 };
        assert!(w.write_all(b"hola").is_ok());
        assert!(w.write_all(b"!").is_ok());
        assert!(w.write_all(b"x").is_err());
        assert_eq!(out, b"hola!");

        // Un cuerpo chunked mayor que lo declarado se corta.
        let body = b"4\r\nabcd\r\n4\r\nefgh\r\n0\r\n\r\n";
        let mut out = Vec::new();
        let mut w = LimitedWriter { inner: &mut out, remaining: 6 };
        assert!(copy_chunked_body(&mut &body[..], &mut w).is_err());
    }

    #[test]
    fn free_space_is_measured() {
        assert!(free_space_bytes(&std::env::temp_dir()).is_some_and(|free| free > 0));
    }

    #[test]
    fn sanitize_relative_filename_blocks_traversal() {
        assert_eq!(
            sanitize_relative_filename("../../etc/passwd", "f1"),
            PathBuf::from("etc/passwd")
        );
        assert_eq!(
            sanitize_relative_filename("/abs/dir\\photo.png", "f2"),
            PathBuf::from("abs/dir/photo.png")
        );
        assert_eq!(
            sanitize_relative_filename("../../../", "f3"),
            PathBuf::from("localsend-f3")
        );
    }

    #[test]
    fn query_params_and_url_roundtrip() {
        let enc = url_encode("a b/c+d");
        assert_eq!(url_decode(&enc), "a b/c+d");
        let parsed = parse_query_params("sessionId=abc123&fileId=f%201&token=xyz%2B9");
        assert_eq!(parsed.get("sessionId").map(String::as_str), Some("abc123"));
        assert_eq!(parsed.get("fileId").map(String::as_str), Some("f 1"));
        assert_eq!(parsed.get("token").map(String::as_str), Some("xyz+9"));
    }

    #[test]
    fn unique_destination_avoids_overwriting() {
        let tmp = std::env::temp_dir().join(format!("malus-localsend-test-{}", random_hex(6)));
        let _ = fs::create_dir_all(&tmp);
        let first = tmp.join("doc.txt");
        fs::write(&first, b"hello").unwrap();
        let second = unique_destination_path(&tmp, Path::new("doc.txt"));
        assert_eq!(second, tmp.join("doc (2).txt"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn localsend_http_loopback_end_to_end_transfer() {
        let tmp = std::env::temp_dir().join(format!("malus-localsend-e2e-{}", random_hex(6)));
        let dl_dir = tmp.join("downloads");
        let src_dir = tmp.join("src");
        fs::create_dir_all(&dl_dir).unwrap();
        fs::create_dir_all(&src_dir).unwrap();

        let src_file = src_dir.join("saludo.txt");
        let payload = b"Hola desde LocalSend Malus DE!";
        fs::write(&src_file, payload).unwrap();

        // Arrancar servidor local en puerto efímero en modo HTTP plano para probar el flujo completo
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();

        let shared = Arc::new(Mutex::new(LocalSendShared {
            mode: AirDropMode::Everyone,
            everyone_until: None,
            scan_active_until: None,
            last_sweep: None,
            alias: "Receptor Malus".to_string(),
            device_model: "Malus DE".to_string(),
            fingerprint: "RECVFP1234567890".to_string(),
            port,
            protocol: "http".to_string(),
            downloads_dir: dl_dir.clone(),
            cert_path: None,
            key_path: None,
            peers: HashMap::new(),
            sessions: HashMap::new(),
            prompt_active: false,
            ask_user: |_, _, _, _, _| true,
            data_dir: test_data_dir(),
            contacts: HashMap::new(),
            my_devices: HashMap::new(),
            pairing: None,
            graft: GraftState::default(),
            spatial_handler: None,
            last_received_files: Vec::new(),
            last_error: None,
        }));
        let running = Arc::new(AtomicBool::new(true));
        let srv_shared = Arc::clone(&shared);
        let srv_run = Arc::clone(&running);
        let srv_handle = std::thread::spawn(move || {
            run_http_server(listener, srv_shared, srv_run);
        });

        // Simular emisor con el receptor registrado en `peers`
        let sender_shared = Arc::new(Mutex::new(LocalSendShared {
            mode: AirDropMode::Everyone,
            everyone_until: None,
            scan_active_until: None,
            last_sweep: None,
            alias: "Emisor Malus".to_string(),
            device_model: "Malus DE".to_string(),
            fingerprint: "SENDFP0987654321".to_string(),
            port: 53318,
            protocol: "http".to_string(),
            downloads_dir: src_dir.clone(),
            cert_path: None,
            key_path: None,
            peers: HashMap::from([(
                "localsend:RECVFP1234567890".to_string(),
                LocalSendPeer {
                    id: "localsend:RECVFP1234567890".to_string(),
                    fingerprint: "RECVFP1234567890".to_string(),
                    alias: "Receptor Malus".to_string(),
                    device_model: "Malus DE".to_string(),
                    device_type: "desktop".to_string(),
                    ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
                    port,
                    protocol: "http".to_string(),
                    last_seen: Instant::now(),
                },
            )]),
            sessions: HashMap::new(),
            prompt_active: false,
            ask_user: |_, _, _, _, _| true,
            data_dir: test_data_dir(),
            contacts: HashMap::new(),
            my_devices: HashMap::new(),
            pairing: None,
            graft: GraftState::default(),
            spatial_handler: None,
            last_received_files: Vec::new(),
            last_error: None,
        }));
        let sender = LocalSendEngine {
            shared: sender_shared,
            running: Arc::clone(&running),
        };

        let send_res = sender.send_file("localsend:RECVFP1234567890", src_file.to_str().unwrap());
        assert!(send_res.is_ok(), "envío LocalSend falló: {:?}", send_res);

        let received_file = dl_dir.join("saludo.txt");
        assert!(received_file.is_file(), "archivo recibido no existe");
        assert_eq!(fs::read(&received_file).unwrap(), payload);

        running.store(false, Ordering::SeqCst);
        let _ = srv_handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn localsend_rejected_offer_writes_nothing() {
        let tmp = std::env::temp_dir().join(format!("malus-localsend-reject-{}", random_hex(6)));
        let dl_dir = tmp.join("downloads");
        let src_dir = tmp.join("src");
        fs::create_dir_all(&dl_dir).unwrap();
        fs::create_dir_all(&src_dir).unwrap();

        let src_file = src_dir.join("saludo.txt");
        fs::write(&src_file, b"Hola desde LocalSend Malus DE!").unwrap();

        // Arrancar servidor local en puerto efímero en modo HTTP plano para probar el flujo completo
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();

        let shared = Arc::new(Mutex::new(LocalSendShared {
            mode: AirDropMode::Everyone,
            everyone_until: None,
            scan_active_until: None,
            last_sweep: None,
            alias: "Receptor Malus".to_string(),
            device_model: "Malus DE".to_string(),
            fingerprint: "RECVFP1234567890".to_string(),
            port,
            protocol: "http".to_string(),
            downloads_dir: dl_dir.clone(),
            cert_path: None,
            key_path: None,
            peers: HashMap::new(),
            sessions: HashMap::new(),
            prompt_active: false,
            // El usuario rechaza (o no contesta) la pregunta de «Todos».
            ask_user: |_, _, _, _, _| false,
            data_dir: test_data_dir(),
            contacts: HashMap::new(),
            my_devices: HashMap::new(),
            pairing: None,
            graft: GraftState::default(),
            spatial_handler: None,
            last_received_files: Vec::new(),
            last_error: None,
        }));
        let running = Arc::new(AtomicBool::new(true));
        let srv_shared = Arc::clone(&shared);
        let srv_run = Arc::clone(&running);
        let srv_handle = std::thread::spawn(move || {
            run_http_server(listener, srv_shared, srv_run);
        });

        // Simular emisor con el receptor registrado en `peers`
        let sender_shared = Arc::new(Mutex::new(LocalSendShared {
            mode: AirDropMode::Everyone,
            everyone_until: None,
            scan_active_until: None,
            last_sweep: None,
            alias: "Emisor Malus".to_string(),
            device_model: "Malus DE".to_string(),
            fingerprint: "SENDFP0987654321".to_string(),
            port: 53318,
            protocol: "http".to_string(),
            downloads_dir: src_dir.clone(),
            cert_path: None,
            key_path: None,
            peers: HashMap::from([(
                "localsend:RECVFP1234567890".to_string(),
                LocalSendPeer {
                    id: "localsend:RECVFP1234567890".to_string(),
                    fingerprint: "RECVFP1234567890".to_string(),
                    alias: "Receptor Malus".to_string(),
                    device_model: "Malus DE".to_string(),
                    device_type: "desktop".to_string(),
                    ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
                    port,
                    protocol: "http".to_string(),
                    last_seen: Instant::now(),
                },
            )]),
            sessions: HashMap::new(),
            prompt_active: false,
            ask_user: |_, _, _, _, _| true,
            data_dir: test_data_dir(),
            contacts: HashMap::new(),
            my_devices: HashMap::new(),
            pairing: None,
            graft: GraftState::default(),
            spatial_handler: None,
            last_received_files: Vec::new(),
            last_error: None,
        }));
        let sender = LocalSendEngine {
            shared: sender_shared,
            running: Arc::clone(&running),
        };

        let send_res = sender.send_file("localsend:RECVFP1234567890", src_file.to_str().unwrap());
        assert!(send_res.is_err(), "un envío rechazado no debe tener éxito");
        assert_eq!(fs::read_dir(&dl_dir).unwrap().count(), 0, "no debe llegar nada a Descargas");
        assert!(shared.lock().unwrap().sessions.is_empty());
        assert!(!shared.lock().unwrap().prompt_active);

        running.store(false, Ordering::SeqCst);
        let _ = srv_handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn localsend_https_tls_loopback_end_to_end_transfer() {
        let tmp = std::env::temp_dir().join(format!("malus-localsend-tls-{}", random_hex(6)));
        let data_dir = tmp.join("data");
        let dl_dir = tmp.join("downloads");
        let src_dir = tmp.join("src");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&dl_dir).unwrap();
        fs::create_dir_all(&src_dir).unwrap();

        let (fp, cert_path, key_path, proto) = ensure_tls_identity(&data_dir);
        assert_eq!(proto, "https", "TLS debe estar disponible con openssl + gio-gnutls");
        assert!(cert_path.is_some() && key_path.is_some());

        let src_file = src_dir.join("cifrado.bin");
        let payload: Vec<u8> = (0..131_072).map(|i| (i % 251) as u8).collect();
        fs::write(&src_file, &payload).unwrap();

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();

        let shared = Arc::new(Mutex::new(LocalSendShared {
            mode: AirDropMode::Everyone,
            everyone_until: None,
            scan_active_until: None,
            last_sweep: None,
            alias: "Receptor TLS".to_string(),
            device_model: "Malus DE".to_string(),
            fingerprint: fp.clone(),
            port,
            protocol: "https".to_string(),
            downloads_dir: dl_dir.clone(),
            cert_path,
            key_path,
            peers: HashMap::new(),
            sessions: HashMap::new(),
            prompt_active: false,
            ask_user: |_, _, _, _, _| true,
            data_dir: test_data_dir(),
            contacts: HashMap::new(),
            my_devices: HashMap::new(),
            pairing: None,
            graft: GraftState::default(),
            spatial_handler: None,
            last_received_files: Vec::new(),
            last_error: None,
        }));
        let running = Arc::new(AtomicBool::new(true));
        let srv_shared = Arc::clone(&shared);
        let srv_run = Arc::clone(&running);
        let srv_handle = std::thread::spawn(move || {
            run_http_server(listener, srv_shared, srv_run);
        });

        let peer_id = format!("{}{}", LOCALSEND_PEER_PREFIX, fp);
        let sender_shared = Arc::new(Mutex::new(LocalSendShared {
            mode: AirDropMode::Everyone,
            everyone_until: None,
            scan_active_until: None,
            last_sweep: None,
            alias: "Emisor TLS".to_string(),
            device_model: "Malus DE".to_string(),
            fingerprint: "SENDTLSFP1234567890".to_string(),
            port: 53319,
            protocol: "https".to_string(),
            downloads_dir: src_dir.clone(),
            cert_path: None,
            key_path: None,
            peers: HashMap::from([(
                peer_id.clone(),
                LocalSendPeer {
                    id: peer_id.clone(),
                    fingerprint: fp,
                    alias: "Receptor TLS".to_string(),
                    device_model: "Malus DE".to_string(),
                    device_type: "desktop".to_string(),
                    ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
                    port,
                    protocol: "https".to_string(),
                    last_seen: Instant::now(),
                },
            )]),
            sessions: HashMap::new(),
            prompt_active: false,
            ask_user: |_, _, _, _, _| true,
            data_dir: test_data_dir(),
            contacts: HashMap::new(),
            my_devices: HashMap::new(),
            pairing: None,
            graft: GraftState::default(),
            spatial_handler: None,
            last_received_files: Vec::new(),
            last_error: None,
        }));
        let sender = LocalSendEngine {
            shared: sender_shared,
            running: Arc::clone(&running),
        };

        let send_res = sender.send_file(&peer_id, src_file.to_str().unwrap());
        assert!(send_res.is_ok(), "envío LocalSend HTTPS/TLS falló: {:?}", send_res);

        let received_file = dl_dir.join("cifrado.bin");
        assert!(received_file.is_file(), "archivo cifrado recibido no existe");
        assert_eq!(fs::read(&received_file).unwrap(), payload);

        running.store(false, Ordering::SeqCst);
        let _ = srv_handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    // ---------------------------------------------------------------------
    // Identidad comprobada (ADR 0018, fase 0)
    // ---------------------------------------------------------------------

    struct Identity {
        fp: String,
        cert: PathBuf,
        key: PathBuf,
    }

    fn make_identity(dir: &Path) -> Identity {
        fs::create_dir_all(dir).unwrap();
        let (fp, cert, key, proto) = ensure_tls_identity(dir);
        assert_eq!(proto, "https", "TLS debe estar disponible con openssl + gio-gnutls");
        Identity {
            fp,
            cert: cert.unwrap(),
            key: key.unwrap(),
        }
    }

    fn contact(fingerprint: &str, alias: &str) -> LinkContact {
        LinkContact {
            fingerprint: fingerprint.to_string(),
            alias: alias.to_string(),
            device_model: String::new(),
            device_type: String::new(),
            added: 0,
        }
    }

    /// Carpeta de datos de las pruebas que no miran los contactos: no se puede escribir en ella.
    fn test_data_dir() -> PathBuf {
        PathBuf::from("/dev/null/malus-link")
    }

    fn engine_state(
        mode: AirDropMode,
        alias: &str,
        fingerprint: &str,
        port: u16,
        identity: Option<&Identity>,
        downloads_dir: &Path,
        trusted: &[&str],
    ) -> Arc<Mutex<LocalSendShared>> {
        Arc::new(Mutex::new(LocalSendShared {
            mode,
            everyone_until: None,
            scan_active_until: None,
            last_sweep: None,
            alias: alias.to_string(),
            device_model: "Malus DE".to_string(),
            fingerprint: fingerprint.to_string(),
            port,
            protocol: "https".to_string(),
            downloads_dir: downloads_dir.to_path_buf(),
            cert_path: identity.map(|i| i.cert.clone()),
            key_path: identity.map(|i| i.key.clone()),
            peers: HashMap::new(),
            sessions: HashMap::new(),
            prompt_active: false,
            ask_user: |_, _, _, _, _| true,
            data_dir: downloads_dir.join("datos"),
            contacts: trusted.iter().map(|fp| (fp.to_string(), contact(fp, ""))).collect(),
            my_devices: HashMap::new(),
            pairing: None,
            graft: GraftState::default(),
            spatial_handler: None,
            last_received_files: Vec::new(),
            last_error: None,
        }))
    }

    /// Arranca un receptor HTTPS en un puerto efímero y devuelve su puerto y el hilo.
    fn spawn_receiver(
        shared: &Arc<Mutex<LocalSendShared>>,
        running: &Arc<AtomicBool>,
    ) -> (u16, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        shared.lock().unwrap().port = port;
        let (srv_shared, srv_run) = (Arc::clone(shared), Arc::clone(running));
        let handle = std::thread::spawn(move || run_http_server(listener, srv_shared, srv_run));
        (port, handle)
    }

    fn add_peer(shared: &Arc<Mutex<LocalSendShared>>, fingerprint: &str, port: u16) -> String {
        let id = format!("{}{}", LOCALSEND_PEER_PREFIX, fingerprint);
        shared.lock().unwrap().peers.insert(
            id.clone(),
            LocalSendPeer {
                id: id.clone(),
                fingerprint: fingerprint.to_string(),
                alias: "Receptor".to_string(),
                device_model: "Malus DE".to_string(),
                device_type: "desktop".to_string(),
                ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
                port,
                protocol: "https".to_string(),
                last_seen: Instant::now(),
            },
        );
        id
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("malus-localsend-{}-{}", name, random_hex(6)));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn certificate_sha256_matches_openssl_fingerprint() {
        let tmp = scratch("fp");
        let id = make_identity(&tmp.join("id"));
        let cert = gio::TlsCertificate::from_files(&id.cert, &id.key).unwrap();
        assert_eq!(certificate_sha256(&cert).as_deref(), Some(id.fp.as_str()));
        assert!(fingerprints_match(&id.fp.to_lowercase(), &id.fp));
        assert!(!fingerprints_match("", ""));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sweep_covers_only_private_networks() {
        let targets = sweep_targets(Ipv4Addr::new(10, 247, 93, 87));
        assert_eq!(targets.len(), 253);
        assert!(targets.contains(&Ipv4Addr::new(10, 247, 93, 35)));
        assert!(!targets.contains(&Ipv4Addr::new(10, 247, 93, 87)));
        assert!(sweep_targets(Ipv4Addr::new(8, 8, 8, 8)).is_empty());
        assert!(sweep_targets(Ipv4Addr::LOCALHOST).is_empty());
    }

    #[test]
    fn probing_a_host_discovers_it_and_introduces_us_only_when_visible() {
        let tmp = scratch("probe");
        let mac_id = make_identity(&tmp.join("mac"));
        let our_id = make_identity(&tmp.join("pc"));
        let running = Arc::new(AtomicBool::new(true));
        let mac = engine_state(AirDropMode::Everyone, "Mac", &mac_id.fp, 0, Some(&mac_id), &tmp, &[]);
        let (port, handle) = spawn_receiver(&mac, &running);
        let localhost = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let peer_id = format!("{}{}", LOCALSEND_PEER_PREFIX, mac_id.fp);

        // Recepción apagada: vemos al otro equipo sin darnos a conocer.
        let ours = engine_state(AirDropMode::Off, "PC", &our_id.fp, 4242, Some(&our_id), &tmp, &[]);
        assert!(probe_host(&ours, localhost, port));
        let found = ours.lock().unwrap().peers.get(&peer_id).cloned().expect("descubierto");
        assert_eq!((found.alias.as_str(), found.port, found.protocol.as_str()), ("Mac", port, "https"));
        assert!(mac.lock().unwrap().peers.is_empty());

        // Visible: el otro equipo también nos apunta.
        ours.lock().unwrap().mode = AirDropMode::Everyone;
        assert!(probe_host(&ours, localhost, port));
        let seen = mac.lock().unwrap().peers.values().next().cloned().expect("presentado");
        assert_eq!((seen.alias.as_str(), seen.port), ("PC", 4242));
        assert_eq!(seen.fingerprint, our_id.fp);

        // Un equipo con la recepción apagada no aparece.
        mac.lock().unwrap().mode = AirDropMode::Off;
        ours.lock().unwrap().peers.clear();
        assert!(!probe_host(&ours, localhost, port));
        assert!(ours.lock().unwrap().peers.is_empty());

        running.store(false, Ordering::SeqCst);
        let _ = handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn https_send_refuses_peer_whose_certificate_does_not_match() {
        let tmp = scratch("impostor");
        let recv_id = make_identity(&tmp.join("recv"));
        let dl = tmp.join("dl");
        fs::create_dir_all(&dl).unwrap();
        let running = Arc::new(AtomicBool::new(true));
        let recv = engine_state(AirDropMode::Everyone, "Impostor", &recv_id.fp, 0, Some(&recv_id), &dl, &[]);
        let (port, handle) = spawn_receiver(&recv, &running);

        // El emisor cree que en ese puerto está otro equipo (otra huella).
        let sender_shared = engine_state(AirDropMode::Everyone, "Emisor", "SENDER", 0, None, &tmp, &[]);
        let claimed = "AB".repeat(32);
        let peer_id = add_peer(&sender_shared, &claimed, port);
        let sender = LocalSendEngine {
            shared: Arc::clone(&sender_shared),
            running: Arc::clone(&running),
        };
        let src = tmp.join("secreto.txt");
        fs::write(&src, b"no debe salir").unwrap();

        let res = sender.send_file(&peer_id, src.to_str().unwrap());
        assert!(res.is_err(), "no debe enviar a un certificado ajeno");
        assert!(!dl.join("secreto.txt").exists());
        assert!(
            !sender_shared.lock().unwrap().contacts.contains_key(&claimed),
            "un envío fallido por identidad no crea un contacto"
        );

        running.store(false, Ordering::SeqCst);
        let _ = handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn only_a_peer_that_accepts_over_https_becomes_a_contact() {
        let tmp = scratch("contacts");
        let recv_id = make_identity(&tmp.join("recv"));
        let dl = tmp.join("dl");
        fs::create_dir_all(&dl).unwrap();
        let running = Arc::new(AtomicBool::new(true));
        let recv = engine_state(AirDropMode::Everyone, "Mac", &recv_id.fp, 0, Some(&recv_id), &dl, &[]);
        recv.lock().unwrap().ask_user = |_, _, _, _, _| false;
        let (port, handle) = spawn_receiver(&recv, &running);
        let sender_shared = engine_state(AirDropMode::Everyone, "Emisor", "SENDER", 0, None, &tmp, &[]);
        let peer_id = add_peer(&sender_shared, &recv_id.fp, port);
        let sender = LocalSendEngine {
            shared: Arc::clone(&sender_shared),
            running: Arc::clone(&running),
        };
        let src = tmp.join("nota.txt");
        fs::write(&src, b"hola").unwrap();
        let src = src.to_str().unwrap();

        // Rechaza el archivo y el texto: no es un contacto.
        assert!(sender.send_file(&peer_id, src).is_err());
        assert!(sender.send_text_or_url(&peer_id, "hola").is_err());
        assert!(sender.contacts().is_empty());

        // Sin HTTPS tampoco, y se le puede seguir enviando.
        recv.lock().unwrap().ask_user = |_, _, _, _, _| true;
        sender_shared.lock().unwrap().peers.get_mut(&peer_id).unwrap().protocol = "http".to_string();
        for _ in 0..2 {
            sender.send_file(&peer_id, src).expect("envío por HTTP");
        }
        assert!(sender.contacts().is_empty());

        // Acepta por HTTPS: contacto con nombre y fecha, y guardado en disco.
        sender_shared.lock().unwrap().peers.get_mut(&peer_id).unwrap().protocol = "https".to_string();
        sender.send_file(&peer_id, src).expect("envío por HTTPS");
        let list = sender.contacts();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].fingerprint.as_str(), list[0].alias.as_str()), (recv_id.fp.as_str(), "Receptor"));
        assert!(list[0].added > 0);
        let data_dir = sender_shared.lock().unwrap().data_dir.clone();
        assert_eq!(sorted_contacts(&load_contacts(&data_dir)), list);

        // Quitarlo también lo borra del disco.
        assert!(sender.remove_contact(&recv_id.fp));
        assert!(!sender.remove_contact(&recv_id.fp));
        assert!(load_contacts(&data_dir).is_empty());

        running.store(false, Ordering::SeqCst);
        let _ = handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn contacts_saved_without_a_name_get_it_when_seen_with_their_certificate() {
        let tmp = scratch("contacts_old");
        let fp = "CD".repeat(32);
        fs::write(tmp.join(CONTACTS_FILE), format!("[\"{fp}\"]")).unwrap();
        assert_eq!(load_contacts(&tmp), HashMap::from([(fp.clone(), contact(&fp, ""))]));

        let shared = engine_state(AirDropMode::ContactsOnly, "PC", "PC", 0, None, &tmp, &[&fp]);
        let seen = |authenticated: bool| {
            let dto = AnnouncementDto {
                alias: "MacBook".to_string(),
                version: LOCALSEND_PROTOCOL_VERSION.to_string(),
                device_model: Some("macOS".to_string()),
                device_type: Some("desktop".to_string()),
                fingerprint: fp.clone(),
                port: 53317,
                protocol: "https".to_string(),
                download: false,
                announce: false,
                graft_seq: None,
                clip_seq: None,
            };
            handle_discovered_announcement(&shared, dto, IpAddr::V4(Ipv4Addr::LOCALHOST), authenticated);
            shared.lock().unwrap().contacts[&fp].alias.clone()
        };
        // Un anuncio suelto lo puede enviar cualquiera: no le pone nombre.
        assert_eq!(seen(false), "");
        assert_eq!(seen(true), "MacBook");
        assert_eq!(load_contacts(&tmp.join("datos"))[&fp].device_model, "macOS");
        let _ = fs::remove_dir_all(&tmp);
    }

    /// Envía `prepare-upload` al receptor anunciando `claimed_fp` y devuelve el código HTTP.
    fn prepare_upload_status(
        port: u16,
        recv_fp: &str,
        claimed_fp: &str,
        claimed_port: u16,
        client_identity: Option<&Identity>,
    ) -> u16 {
        let req = PrepareUploadRequest {
            info: AnnouncementDto {
                alias: "Emisor".to_string(),
                version: LOCALSEND_PROTOCOL_VERSION.to_string(),
                device_model: None,
                device_type: None,
                fingerprint: claimed_fp.to_string(),
                port: claimed_port,
                protocol: "https".to_string(),
                download: false,
                announce: false,
                graft_seq: None,
                clip_seq: None,
            },
            files: HashMap::from([(
                "f1".to_string(),
                FileDto {
                    id: "f1".to_string(),
                    file_name: "a.txt".to_string(),
                    size: 1,
                    file_type: "text/plain".to_string(),
                    sha256: None,
                    preview: None,
                },
            )]),
        };
        let auth = PeerAuth {
            expected_fingerprint: Some(recv_fp.to_string()),
            client_identity: client_identity.map(|i| (i.cert.clone(), i.key.clone())),
        };
        let body = serde_json::to_vec(&req).unwrap();
        let (status, _) = http_post_json(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            port,
            "https",
            &auth,
            "/api/localsend/v2/prepare-upload",
            &body,
        )
        .expect("el receptor responde");
        status
    }

    #[test]
    fn contacts_only_checks_who_owns_the_contact_fingerprint() {
        let tmp = scratch("contacts");
        let recv_id = make_identity(&tmp.join("recv"));
        let contact_id = make_identity(&tmp.join("contact"));
        let stranger_id = make_identity(&tmp.join("stranger"));
        let running = Arc::new(AtomicBool::new(true));
        let recv = engine_state(
            AirDropMode::ContactsOnly,
            "Receptor",
            &recv_id.fp,
            0,
            Some(&recv_id),
            &tmp.join("dl"),
            &[contact_id.fp.as_str()],
        );
        // Si se pregunta al usuario, en esta prueba se rechaza: solo el cert de cliente entra solo.
        recv.lock().unwrap().ask_user = |_, _, _, _, _| false;
        let (port, handle) = spawn_receiver(&recv, &running);

        // El contacto, con su propio certificado de cliente: aceptado sin preguntar.
        assert_eq!(prepare_upload_status(port, &recv_id.fp, &contact_id.fp, 1, Some(&contact_id)), 200);
        // Otro equipo con su certificado anuncia la huella del contacto: rechazado.
        assert_eq!(prepare_upload_status(port, &recv_id.fp, &contact_id.fp, 1, Some(&stranger_id)), 403);
        // Sin certificado de cliente: no puede entrar sin confirmación explícita (A6).
        assert_eq!(prepare_upload_status(port, &recv_id.fp, &contact_id.fp, 1, None), 403);
        // Un desconocido con su propio certificado: no es un contacto.
        assert_eq!(prepare_upload_status(port, &recv_id.fp, &stranger_id.fp, 1, Some(&stranger_id)), 403);

        running.store(false, Ordering::SeqCst);
        let _ = handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn contacts_only_blocks_tcp_relay_without_client_cert_and_prompts_user() {
        let tmp = scratch("relay-blocked");
        let recv_id = make_identity(&tmp.join("recv"));
        let contact_id = make_identity(&tmp.join("contact"));
        let running = Arc::new(AtomicBool::new(true));
        let recv = engine_state(
            AirDropMode::ContactsOnly,
            "Receptor",
            &recv_id.fp,
            0,
            Some(&recv_id),
            &tmp.join("dl"),
            &[contact_id.fp.as_str()],
        );
        recv.lock().unwrap().ask_user = |_, _, _, _, _| false;
        let (port, recv_handle) = spawn_receiver(&recv, &running);
        // Aunque el contacto tenga su servidor HTTPS real en marcha (simulando retransmisión TCP),
        // sin certificado de cliente en la conexión entrante debe pedir confirmación al usuario (A6).
        let contact = engine_state(AirDropMode::Everyone, "Contacto", &contact_id.fp, 0, Some(&contact_id), &tmp, &[]);
        let (contact_port, contact_handle) = spawn_receiver(&contact, &running);

        assert_eq!(prepare_upload_status(port, &recv_id.fp, &contact_id.fp, contact_port, None), 403);
        // Si el usuario acepta explícitamente en el aviso, sí se permite.
        recv.lock().unwrap().ask_user = |_, _, _, _, _| true;
        assert_eq!(prepare_upload_status(port, &recv_id.fp, &contact_id.fp, contact_port, None), 200);

        running.store(false, Ordering::SeqCst);
        let _ = recv_handle.join();
        let _ = contact_handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn file_id_validation_and_fallback_sanitization_block_traversal() {
        assert!(is_valid_file_id("file_01-abc"));
        assert!(!is_valid_file_id(""));
        assert!(!is_valid_file_id(&"a".repeat(129)));
        assert!(!is_valid_file_id("x/../../.bashrc"));
        assert!(!is_valid_file_id("dir\\file"));
        assert!(!is_valid_file_id(".."));
        assert!(!is_valid_file_id("a..b"));
        assert!(!is_valid_file_id("bad\nid"));
        assert!(!is_valid_file_id("bad\0id"));

        assert_eq!(
            sanitize_relative_filename("", "x/../../.bashrc"),
            PathBuf::from("localsend-xbashrc")
        );
        assert_eq!(
            sanitize_relative_filename("", "../../.."),
            PathBuf::from("localsend-file")
        );

        let tmp = scratch("file-id-reject");
        let running = Arc::new(AtomicBool::new(true));
        let recv = engine_state(
            AirDropMode::Everyone,
            "Receptor",
            "RECVFP_FID",
            0,
            None,
            &tmp.join("dl"),
            &[],
        );
        let (port, handle) = spawn_receiver(&recv, &running);

        let req = PrepareUploadRequest {
            info: AnnouncementDto {
                alias: "Attacker".to_string(),
                version: LOCALSEND_PROTOCOL_VERSION.to_string(),
                device_model: None,
                device_type: None,
                fingerprint: "ATTACKFP".to_string(),
                port: 53317,
                protocol: "http".to_string(),
                download: false,
                announce: false,
                graft_seq: None,
                clip_seq: None,
            },
            files: HashMap::from([(
                "x/../../.bashrc".to_string(),
                FileDto {
                    id: "x/../../.bashrc".to_string(),
                    file_name: "".to_string(),
                    size: 5,
                    file_type: "text/plain".to_string(),
                    sha256: None,
                    preview: None,
                },
            )]),
        };
        let body = serde_json::to_vec(&req).unwrap();
        let (status, _) = http_post_json(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            port,
            "http",
            &PeerAuth::default(),
            "/api/localsend/v2/prepare-upload",
            &body,
        )
        .expect("el receptor responde");
        assert_eq!(status, 400);
        assert!(recv.lock().unwrap().sessions.is_empty());

        running.store(false, Ordering::SeqCst);
        let _ = handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn discovered_announcement_blocks_https_downgrade_and_unauthenticated_overwrite() {
        let tmp = scratch("peer-downgrade");
        let shared = engine_state(
            AirDropMode::Everyone,
            "Receptor",
            "LOCALFP",
            53317,
            None,
            &tmp,
            &[],
        );
        let orig_ip: IpAddr = "192.168.1.10".parse().unwrap();
        let spoof_ip: IpAddr = "192.168.1.99".parse().unwrap();
        let new_ip: IpAddr = "192.168.1.20".parse().unwrap();
        let make_dto = |protocol: &str, port: u16| AnnouncementDto {
            alias: "Peer".to_string(),
            version: LOCALSEND_PROTOCOL_VERSION.to_string(),
            device_model: None,
            device_type: None,
            fingerprint: "PEERFP123".to_string(),
            port,
            protocol: protocol.to_string(),
            download: false,
            announce: false,
            graft_seq: None,
            clip_seq: None,
        };

        // Registro inicial por HTTPS
        handle_discovered_announcement(&shared, make_dto("https", 53317), orig_ip, false);

        // Intento de degradación https -> http (incluso autenticado): rechazado
        handle_discovered_announcement(&shared, make_dto("http", 53317), orig_ip, true);
        // Sobrescritura de IP o puerto no autenticada sobre peer https: rechazada
        handle_discovered_announcement(&shared, make_dto("https", 53317), spoof_ip, false);
        handle_discovered_announcement(&shared, make_dto("https", 59999), orig_ip, false);
        {
            let st = shared.lock().unwrap();
            let peer = st.peers.get("localsend:PEERFP123").expect("peer presente");
            assert_eq!(peer.protocol, "https");
            assert_eq!(peer.ip, orig_ip);
            assert_eq!(peer.port, 53317);
        }

        // Actualización autenticada por HTTPS sí puede cambiar IP y puerto
        handle_discovered_announcement(&shared, make_dto("https", 53318), new_ip, true);
        {
            let st = shared.lock().unwrap();
            let peer = st.peers.get("localsend:PEERFP123").expect("peer presente");
            assert_eq!(peer.protocol, "https");
            assert_eq!(peer.ip, new_ip);
            assert_eq!(peer.port, 53318);
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn prepare_upload_rejected_by_mode_does_not_register_peer() {
        let tmp = scratch("mode-off-no-reg");
        let running = Arc::new(AtomicBool::new(true));
        let recv = engine_state(
            AirDropMode::Off,
            "Receptor",
            "RECVFP_OFF",
            0,
            None,
            &tmp.join("dl"),
            &[],
        );
        let (port, handle) = spawn_receiver(&recv, &running);

        let req = PrepareUploadRequest {
            info: AnnouncementDto {
                alias: "Stranger".to_string(),
                version: LOCALSEND_PROTOCOL_VERSION.to_string(),
                device_model: None,
                device_type: None,
                fingerprint: "STRANGERFP".to_string(),
                port: 53317,
                protocol: "http".to_string(),
                download: false,
                announce: false,
                graft_seq: None,
                clip_seq: None,
            },
            files: HashMap::from([(
                "f1".to_string(),
                FileDto {
                    id: "f1".to_string(),
                    file_name: "a.txt".to_string(),
                    size: 1,
                    file_type: "text/plain".to_string(),
                    sha256: None,
                    preview: None,
                },
            )]),
        };
        let body = serde_json::to_vec(&req).unwrap();
        let (status, _) = http_post_json(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            port,
            "http",
            &PeerAuth::default(),
            "/api/localsend/v2/prepare-upload",
            &body,
        )
        .expect("el receptor responde");
        assert_eq!(status, 403);
        assert!(recv.lock().unwrap().peers.is_empty());

        running.store(false, Ordering::SeqCst);
        let _ = handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn http_line_limit_and_chunked_limit_prevent_unbounded_reads() {
        // read_line_limited: respeta el límite exacto y falla sin consumir de más
        let ok_data = b"GET / HTTP/1.1\r\n";
        let mut ok_reader = io::Cursor::new(&ok_data[..]);
        assert_eq!(
            read_line_limited(&mut ok_reader, ok_data.len()).unwrap(),
            Some("GET / HTTP/1.1\r\n".to_string())
        );
        assert_eq!(read_line_limited(&mut ok_reader, 16).unwrap(), None);

        let huge_line = [b'A'; 200];
        let mut huge_reader = io::Cursor::new(&huge_line[..]);
        let err = read_line_limited(&mut huge_reader, 32).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(huge_reader.position(), 33);

        // copy_chunked_body_limited: aplica max_bytes en streaming sin leer el resto
        let ok_chunked = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let mut out = Vec::new();
        copy_chunked_body_limited(&mut io::Cursor::new(&ok_chunked[..]), &mut out, 32).unwrap();
        assert_eq!(out, b"hello world");

        let big_chunk = format!("{:x}\r\n{}\r\n0\r\n\r\n", 1024, "x".repeat(1024));
        let mut big_cursor = io::Cursor::new(big_chunk.as_bytes());
        let mut limited_out = Vec::new();
        let err = copy_chunked_body_limited(&mut big_cursor, &mut limited_out, 16).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(limited_out.len(), 16);
        assert!(big_cursor.position() < 64);

        // Servidor HTTP rechaza con 431 tanto líneas de cabecera enormes como exceso de cabeceras
        let tmp = scratch("http-limits");
        let running = Arc::new(AtomicBool::new(true));
        let recv = engine_state(
            AirDropMode::Everyone,
            "Receptor",
            "RECVFP_LIM",
            0,
            None,
            &tmp.join("dl"),
            &[],
        );
        let (port, handle) = spawn_receiver(&recv, &running);

        let send_raw = |raw: &str| -> u16 {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream.write_all(raw.as_bytes()).unwrap();
            stream.flush().unwrap();
            let (status, _) = read_http_response(LinkStream::Plain(stream)).unwrap();
            status
        };

        let oversized_hdr = format!(
            "GET /api/localsend/v2/info HTTP/1.1\r\nX-Big: {}\r\n\r\n",
            "a".repeat(MAX_HTTP_LINE_BYTES + 128)
        );
        assert_eq!(send_raw(&oversized_hdr), 431);

        let mut too_many_hdrs = String::from("GET /api/localsend/v2/info HTTP/1.1\r\n");
        for i in 0..=MAX_HTTP_HEADERS {
            too_many_hdrs.push_str(&format!("X-H-{}: v\r\n", i));
        }
        too_many_hdrs.push_str("\r\n");
        assert_eq!(send_raw(&too_many_hdrs), 431);

        // Con la recepción apagada, /info y /register no responden con el nombre del equipo (B2, B10).
        let info = "GET /api/localsend/v2/info HTTP/1.1\r\n\r\n";
        let reg = "POST /api/localsend/v2/register HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(send_raw(info), 200);
        assert_eq!(send_raw(reg), 200);
        recv.lock().unwrap().mode = AirDropMode::Off;
        assert_eq!(send_raw(info), 403);
        assert_eq!(send_raw(reg), 403);

        // Con una ventana de escaneo iniciada por el usuario, /register sí responde.
        recv.lock().unwrap().scan_active_until = Some(Instant::now() + Duration::from_secs(5));
        assert_eq!(send_raw(reg), 200);

        running.store(false, Ordering::SeqCst);
        let _ = handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn phase9_upload_reuse_symlinks_chunked_and_expiry_are_enforced() {
        let tmp = scratch("phase9");
        let dl = tmp.join("dl");
        let outside = tmp.join("outside");
        fs::create_dir_all(&dl).unwrap();
        fs::create_dir_all(&outside).unwrap();
        // Enlace simbólico dentro de Descargas apuntando fuera (M7)
        std::os::unix::fs::symlink(&outside, dl.join("escape")).unwrap();
        assert!(ensure_safe_destination_parent(&dl, Path::new("escape/evil.txt")).is_err());
        assert!(ensure_safe_destination_parent(&dl, Path::new("sub/ok.txt")).is_ok());

        // Bucle infinito de líneas vacías en chunked rechazado (M7)
        let empty_spam = b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n";
        let mut cursor = BufReader::new(&empty_spam[..]);
        let mut out = Vec::new();
        assert!(copy_chunked_body_limited(&mut cursor, &mut out, 1024).is_err());

        // Modo Everyone caducado vuelve automáticamente a Off (A7)
        let recv = engine_state(
            AirDropMode::Everyone,
            "Receptor",
            "RECVFP_P9",
            0,
            None,
            &dl,
            &["TRUSTED_FP"],
        );
        recv.lock().unwrap().everyone_until = Some(Instant::now() - Duration::from_secs(1));
        assert_eq!(recv.lock().unwrap().effective_mode(), AirDropMode::Off);

        // Degradación HTTP de contacto confiable ignorada aunque no esté en peers (M7)
        let http_downgrade = AnnouncementDto {
            alias: "Contacto".to_string(),
            version: LOCALSEND_PROTOCOL_VERSION.to_string(),
            device_model: None,
            device_type: None,
            fingerprint: "TRUSTED_FP".to_string(),
            port: 53317,
            protocol: "http".to_string(),
            download: false,
            announce: false,
            graft_seq: None,
            clip_seq: None,
        };
        handle_discovered_announcement(
            &recv,
            http_downgrade,
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            false,
        );
        assert!(recv.lock().unwrap().peers.is_empty());

        // Reenvío del mismo fileId/token en una sesión de 2 archivos recibe 409 Conflict (M6)
        recv.lock().unwrap().mode = AirDropMode::Everyone;
        recv.lock().unwrap().everyone_until = None;
        let running = Arc::new(AtomicBool::new(true));
        let (port, handle) = spawn_receiver(&recv, &running);
        let mut files = HashMap::new();
        files.insert(
            "f1".to_string(),
            FileDto {
                id: "f1".to_string(),
                file_name: "uno.txt".to_string(),
                size: 4,
                file_type: "text/plain".to_string(),
                sha256: None,
                preview: None,
            },
        );
        files.insert(
            "f2".to_string(),
            FileDto {
                id: "f2".to_string(),
                file_name: "dos.txt".to_string(),
                size: 4,
                file_type: "text/plain".to_string(),
                sha256: None,
                preview: None,
            },
        );
        let prep = PrepareUploadRequest {
            info: AnnouncementDto {
                alias: "Emisor".to_string(),
                version: LOCALSEND_PROTOCOL_VERSION.to_string(),
                device_model: None,
                device_type: None,
                fingerprint: "SENDER_P9".to_string(),
                port: 53317,
                protocol: "http".to_string(),
                download: false,
                announce: false,
                graft_seq: None,
                clip_seq: None,
            },
            files,
        };
        let (st_prep, body_prep) = http_post_json(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            port,
            "http",
            &PeerAuth {
                expected_fingerprint: None,
                client_identity: None,
            },
            "/api/localsend/v2/prepare-upload",
            &serde_json::to_vec(&prep).unwrap(),
        )
        .unwrap();
        assert_eq!(st_prep, 200);
        let parsed: PrepareUploadResponse = serde_json::from_slice(&body_prep).unwrap();
        let tok1 = parsed.files.get("f1").unwrap();
        let upload_path = format!(
            "/api/localsend/v2/upload?sessionId={}&fileId=f1&token={}",
            parsed.session_id, tok1
        );

        let do_upload = || -> u16 {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let req = format!(
                "POST {upload_path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 4\r\n\r\nhola"
            );
            s.write_all(req.as_bytes()).unwrap();
            s.flush().unwrap();
            read_http_response(LinkStream::Plain(s)).unwrap().0
        };
        assert_eq!(do_upload(), 200);
        assert_eq!(do_upload(), 409);

        running.store(false, Ordering::SeqCst);
        let _ = handle.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    // ---------------------------------------------------------------------
    // Graft (ADR 0018 Fases 1–5): emparejamiento SPAKE2, mTLS, actividad y portapapeles
    // ---------------------------------------------------------------------

    #[test]
    fn graft_spake2_pairing_and_mtls_activity_enforcement() {
        let tmp = scratch("graft-e2e");
        let id_a = make_identity(&tmp.join("a"));
        let id_b = make_identity(&tmp.join("b"));
        let id_contact = make_identity(&tmp.join("contact"));
        let dl_a = tmp.join("dl_a");
        let dl_b = tmp.join("dl_b");
        fs::create_dir_all(&dl_a).unwrap();
        fs::create_dir_all(&dl_b).unwrap();

        let running = Arc::new(AtomicBool::new(true));
        // Equipo A tiene a `id_contact` en contactos LocalSend, pero NO en `my_devices`.
        let shared_a = engine_state(
            AirDropMode::ContactsOnly,
            "Equipo A",
            &id_a.fp,
            0,
            Some(&id_a),
            &dl_a,
            &[id_contact.fp.as_str()],
        );
        shared_a.lock().unwrap().graft.enabled = true;
        shared_a.lock().unwrap().graft.universal_clipboard_enabled = true;
        let (port_a, handle_a) = spawn_receiver(&shared_a, &running);

        let shared_b = engine_state(
            AirDropMode::Off,
            "Equipo B",
            &id_b.fp,
            0,
            Some(&id_b),
            &dl_b,
            &[],
        );
        shared_b.lock().unwrap().graft.enabled = true;
        shared_b.lock().unwrap().graft.universal_clipboard_enabled = true;

        let engine_a = LocalSendEngine {
            shared: Arc::clone(&shared_a),
            running: Arc::clone(&running),
        };
        let engine_b = LocalSendEngine {
            shared: Arc::clone(&shared_b),
            running: Arc::clone(&running),
        };

        // 1. Antes de emparejar, tanto Equipo B como un contacto LocalSend reciben 403 en /graft/activity.
        let auth_b = PeerAuth {
            expected_fingerprint: Some(id_a.fp.clone()),
            client_identity: Some((id_b.cert.clone(), id_b.key.clone())),
        };
        let auth_contact = PeerAuth {
            expected_fingerprint: Some(id_a.fp.clone()),
            client_identity: Some((id_contact.cert.clone(), id_contact.key.clone())),
        };
        assert_eq!(
            http_get_bounded(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                port_a,
                "https",
                &auth_b,
                "/api/malus/v1/graft/activity",
                16 * 1024,
            )
            .unwrap()
            .0,
            403
        );
        assert_eq!(
            http_get_bounded(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                port_a,
                "https",
                &auth_contact,
                "/api/malus/v1/graft/activity",
                16 * 1024,
            )
            .unwrap()
            .0,
            403
        );

        // 2. Equipo A abre ventana SPAKE2; un código incorrecto desde Equipo B falla.
        let (code, rem) = engine_a.start_pairing();
        assert_eq!(code.len(), 6);
        assert!(rem > 0);
        let wrong_code = if code == "000000" { "111111" } else { "000000" };
        let target_a = format!("127.0.0.1:{port_a}");
        assert!(engine_b.join_pairing(&target_a, wrong_code).is_err());
        assert!(engine_a.my_devices().is_empty());

        // 3. Con el código correcto, ambos quedan guardados mutuamente en «Mis equipos».
        let paired = engine_b
            .join_pairing(&target_a, &code)
            .expect("emparejamiento SPAKE2 debe completarse");
        assert_eq!(paired.fingerprint, id_a.fp);
        assert_eq!(engine_a.my_devices().len(), 1);
        assert_eq!(engine_b.my_devices().len(), 1);
        assert_eq!(engine_a.my_devices()[0].fingerprint, id_b.fp);

        // 4. Sin actividad publicada -> 204 No Content.
        assert_eq!(
            http_get_bounded(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                port_a,
                "https",
                &auth_b,
                "/api/malus/v1/graft/activity",
                16 * 1024,
            )
            .unwrap()
            .0,
            204
        );

        // 5. Publicar actividad de archivo en Equipo A -> Equipo B recibe 200 y puede descargar SOLO ese archivo.
        let offered_file = tmp.join("nota-graft.txt");
        let other_file = tmp.join("privado.txt");
        fs::write(&offered_file, b"contenido graft").unwrap();
        fs::write(&other_file, b"no ofrecido").unwrap();

        engine_a
            .publish_graft_activity(GraftActivity {
                activity_type: "malus.branches.file".into(),
                app_id: "dev.malus.Branches".into(),
                title: "nota-graft.txt".into(),
                target: GraftTarget::File {
                    path: offered_file.to_string_lossy().to_string(),
                    size: 15,
                    mtime: 100,
                    is_dir: false,
                },
                state: serde_json::json!({ "view": "list" }),
                updated_at: unix_now_secs(),
            })
            .unwrap();
        engine_a.set_focused_app(Some("dev.malus.Branches".into()));

        let (st_act, body_act) = http_get_bounded(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            port_a,
            "https",
            &auth_b,
            "/api/malus/v1/graft/activity",
            16 * 1024,
        )
        .unwrap();
        assert_eq!(st_act, 200);
        let parsed_act: GraftActivity = serde_json::from_slice(&body_act).unwrap();
        assert_eq!(parsed_act.title, "nota-graft.txt");

        // Pedir un archivo distinto al ofrecido debe devolver 403.
        let bad_req = serde_json::to_vec(&GraftFileRequest {
            path: other_file.to_string_lossy().to_string(),
        })
        .unwrap();
        assert_eq!(
            http_post_json(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                port_a,
                "https",
                &auth_b,
                "/api/malus/v1/graft/file",
                &bad_req,
            )
            .unwrap()
            .0,
            403
        );

        // Pedir el archivo ofrecido sí devuelve 200 y el contenido exacto.
        let ok_req = serde_json::to_vec(&GraftFileRequest {
            path: offered_file.to_string_lossy().to_string(),
        })
        .unwrap();
        let (st_file, body_file) = http_post_json(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            port_a,
            "https",
            &auth_b,
            "/api/malus/v1/graft/file",
            &ok_req,
        )
        .unwrap();
        assert_eq!(st_file, 200);
        assert_eq!(body_file, b"contenido graft");

        // 6. Al bloquear la sesión en Equipo A -> 204 No Content.
        engine_a.set_session_locked(true);
        assert_eq!(
            http_get_bounded(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                port_a,
                "https",
                &auth_b,
                "/api/malus/v1/graft/activity",
                16 * 1024,
            )
            .unwrap()
            .0,
            204
        );
        engine_a.set_session_locked(false);

        // 7. Portapapeles Universal: Equipo A publica texto -> Equipo B lo recupera vía mTLS.
        assert!(engine_a
            .publish_universal_clipboard("text/plain".into(), b"copiado en A".to_vec())
            .unwrap());
        let (st_clip, body_clip) = http_get_bounded(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            port_a,
            "https",
            &auth_b,
            "/api/malus/v1/graft/clipboard",
            64 * 1024,
        )
        .unwrap();
        assert_eq!(st_clip, 200);
        let clip_dto: GraftClipboardDto = serde_json::from_slice(&body_clip).unwrap();
        assert_eq!(clip_dto.mime_type, "text/plain");
        assert_eq!(decode_hex(&clip_dto.data_hex).unwrap(), b"copiado en A");

        // 8. Contacto LocalSend sigue recibiendo 403 en /graft/clipboard.
        assert_eq!(
            http_get_bounded(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                port_a,
                "https",
                &auth_contact,
                "/api/malus/v1/graft/clipboard",
                64 * 1024,
            )
            .unwrap()
            .0,
            403
        );

        running.store(false, Ordering::SeqCst);
        let _ = handle_a.join();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn spatial_mtls_tunnel_upgrades_for_my_devices_and_rejects_contacts() {
        use malus_de_common::spatial::{
            read_spatial_packet, write_spatial_packet, SpatialPacket, SpatialRole, VideoCodec,
        };

        let tmp = scratch("spatial-mtls");
        let id_a = make_identity(&tmp.join("a"));
        let id_b = make_identity(&tmp.join("b"));
        let id_contact = make_identity(&tmp.join("contact"));
        let dl_a = tmp.join("dl_a");
        let dl_b = tmp.join("dl_b");
        fs::create_dir_all(&dl_a).unwrap();
        fs::create_dir_all(&dl_b).unwrap();

        let running = Arc::new(AtomicBool::new(true));
        let shared_a = engine_state(
            AirDropMode::ContactsOnly,
            "Equipo A",
            &id_a.fp,
            0,
            Some(&id_a),
            &dl_a,
            &[id_contact.fp.as_str()],
        );
        // Emparejar B en `my_devices` de A, y A en `my_devices` de B.
        shared_a.lock().unwrap().store_my_device(MyDevice {
            fingerprint: id_b.fp.clone(),
            alias: "Equipo B".into(),
            device_model: "Malus DE".into(),
            device_type: "desktop".into(),
            added: 1,
            group_id: None,
        });
        shared_a.lock().unwrap().spatial_handler = Some(Arc::new(|mut stream, _leftover, _fp| {
            if let Ok(SpatialPacket::Hello { session_id, .. }) = read_spatial_packet(&mut stream) {
                let _ = write_spatial_packet(
                    &mut stream,
                    &SpatialPacket::Ack {
                        accepted: true,
                        session_id: session_id.clone(),
                        reason: String::new(),
                        actual_width: 1280,
                        actual_height: 720,
                    },
                );
                let _ = write_spatial_packet(
                    &mut stream,
                    &SpatialPacket::VideoFrame {
                        session_id,
                        width: 2,
                        height: 2,
                        stride: 8,
                        codec: VideoCodec::RawRgba,
                        seq: 1,
                        payload: vec![255; 16],
                    },
                );
            }
        }));
        let (port_a, handle_a) = spawn_receiver(&shared_a, &running);

        // 1. Contacto LocalSend (no en my_devices) recibe 403 en /api/malus/v1/graft/spatial.
        let auth_contact = PeerAuth {
            expected_fingerprint: Some(id_a.fp.clone()),
            client_identity: Some((id_contact.cert.clone(), id_contact.key.clone())),
        };
        let (st_contact, _) = http_post_json(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            port_a,
            "https",
            &auth_contact,
            "/api/malus/v1/graft/spatial",
            b"",
        )
        .unwrap();
        assert_eq!(st_contact, 403);

        // 2. Equipo B (en my_devices) abre túnel 101 mTLS e intercambia paquetes binarios.
        let shared_b = engine_state(
            AirDropMode::Off,
            "Equipo B",
            &id_b.fp,
            0,
            Some(&id_b),
            &dl_b,
            &[],
        );
        shared_b.lock().unwrap().store_my_device(MyDevice {
            fingerprint: id_a.fp.clone(),
            alias: "Equipo A".into(),
            device_model: "Malus DE".into(),
            device_type: "desktop".into(),
            added: 1,
            group_id: None,
        });
        let peer_id_a = add_peer(&shared_b, &id_a.fp, port_a);
        let engine_b = LocalSendEngine {
            shared: Arc::clone(&shared_b),
            running: Arc::clone(&running),
        };
        let (fp_got, mut tunnel) = engine_b
            .open_spatial_tunnel(&peer_id_a)
            .expect("túnel mTLS espacial debe abrir con 101");
        assert_eq!(fp_got, id_a.fp);

        write_spatial_packet(
            &mut tunnel,
            &SpatialPacket::Hello {
                role: SpatialRole::VirtualDisplay,
                session_id: "s-test".into(),
                device_alias: "Equipo B".into(),
                width: 1280,
                height: 720,
                scale: 1.0,
                fps: 30,
                window_id: None,
                title: "Test".into(),
                app_id: String::new(),
            },
        )
        .unwrap();
        match read_spatial_packet(&mut tunnel).unwrap() {
            SpatialPacket::Ack {
                accepted: true,
                actual_width: 1280,
                actual_height: 720,
                ..
            } => {}
            other => panic!("Ack inesperado: {:?}", other),
        }
        match read_spatial_packet(&mut tunnel).unwrap() {
            SpatialPacket::VideoFrame {
                width: 2,
                height: 2,
                seq: 1,
                payload,
                ..
            } => assert_eq!(payload.len(), 16),
            other => panic!("VideoFrame inesperado: {:?}", other),
        }

        running.store(false, Ordering::SeqCst);
        let _ = handle_a.join();
        let _ = fs::remove_dir_all(&tmp);
    }
}

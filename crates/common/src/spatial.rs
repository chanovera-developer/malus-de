//! Protocolo binario y configuración compartida de **Continuidad Espacial** (ADR 0025):
//! - Control Universal (teclado y ratón compartidos cruzando bordes de pantalla)
//! - Pantalla Externa Virtual (output virtual transmitido a pantalla completa al equipo remoto)
//! - Ventana Remota Individual (superficie de una ventana concreta flotando en el equipo remoto)
//!
//! Todos los paquetes se validan con cotas estrictas al deserializar y solo circulan sobre
//! túneles mTLS autenticados contra `my_devices.json` o sockets Unix locales `0600` (`SO_PEERCRED`).

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

/// Tamaño máximo permitido de un frame binario (16 MiB).
pub const MAX_SPATIAL_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// Tamaño máximo permitido de un paquete de control JSON (64 KiB).
pub const MAX_SPATIAL_CONTROL_BYTES: usize = 64 * 1024;
/// Resolución mínima y máxima aceptadas para pantalla virtual / ventana remota.
pub const MIN_SPATIAL_WIDTH: u32 = 320;
pub const MAX_SPATIAL_WIDTH: u32 = 7680;
pub const MIN_SPATIAL_HEIGHT: u32 = 240;
pub const MAX_SPATIAL_HEIGHT: u32 = 4320;
/// Nombre del protocolo en la cabecera `Upgrade` de HTTP/1.1.
pub const SPATIAL_UPGRADE_PROTOCOL: &str = "malus-spatial-v1";
/// Conector virtual estándar creado por el compositor para Pantalla Externa Virtual.
pub const VIRTUAL_DISPLAY_CONNECTOR: &str = "VIRTUAL-GRAFT-1";

/// Borde de pantalla para Control Universal o colocación de Pantalla Externa Virtual.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpatialEdge {
    Left,
    Right,
}

impl SpatialEdge {
    pub fn opposite(self) -> Self {
        match self {
            SpatialEdge::Left => SpatialEdge::Right,
            SpatialEdge::Right => SpatialEdge::Left,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SpatialEdge::Left => "left",
            SpatialEdge::Right => "right",
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "left" | "izquierda" => Some(SpatialEdge::Left),
            "right" | "derecha" => Some(SpatialEdge::Right),
            _ => None,
        }
    }
}

/// Rol de un túnel espacial mTLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpatialRole {
    /// Control Universal: reenvío de teclado y ratón entre escritorios.
    UniversalControl,
    /// Pantalla Externa Virtual (Sidecar): output virtual + retorno de input.
    VirtualDisplay,
    /// Ventana Remota Individual: captura aislada de una ventana + input/resize.
    RemoteWindow,
}

/// Códec de imagen en `SpatialPacket::VideoFrame`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum VideoCodec {
    Jpeg = 1,
    RawRgba = 2,
}

impl VideoCodec {
    fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(VideoCodec::Jpeg),
            2 => Some(VideoCodec::RawRgba),
            _ => None,
        }
    }
}

/// Paquetes del plano de control, input y vídeo de Continuidad Espacial.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SpatialPacket {
    /// Saludo inicial de apertura de túnel (enviado por el iniciador).
    Hello {
        role: SpatialRole,
        session_id: String,
        #[serde(default)]
        device_alias: String,
        #[serde(default)]
        width: u32,
        #[serde(default)]
        height: u32,
        #[serde(default = "default_scale")]
        scale: f64,
        #[serde(default = "default_fps")]
        fps: u32,
        #[serde(default)]
        window_id: Option<u64>,
        #[serde(default)]
        title: String,
        #[serde(default)]
        app_id: String,
    },
    /// Respuesta de aceptación o rechazo del receptor.
    Ack {
        accepted: bool,
        session_id: String,
        #[serde(default)]
        reason: String,
        #[serde(default)]
        actual_width: u32,
        #[serde(default)]
        actual_height: u32,
    },
    /// Control Universal: el puntero entra al equipo remoto por el borde indicado.
    InputEnter {
        edge: SpatialEdge,
        /// Posición vertical normalizada (`0.0..=1.0`).
        normalized_y: f64,
    },
    /// Control Universal: el puntero abandona el equipo remoto y regresa al emisor.
    InputLeave {
        edge: SpatialEdge,
        normalized_y: f64,
    },
    /// Movimiento de puntero (relativo en Control Universal, absoluto en Pantalla/Ventana remota).
    PointerMotion {
        dx: f64,
        dy: f64,
        abs_x: f64,
        abs_y: f64,
        is_absolute: bool,
        #[serde(default)]
        session_id: String,
    },
    /// Pulsación o liberación de botón de ratón (código evdev, p. ej. `0x110` BTN_LEFT).
    PointerButton {
        button: u32,
        pressed: bool,
        #[serde(default)]
        session_id: String,
    },
    /// Rueda / desplazamiento de ratón o trackpad.
    PointerAxis {
        dx: f64,
        dy: f64,
        discrete_x: i32,
        discrete_y: i32,
        #[serde(default)]
        session_id: String,
    },
    /// Evento de teclado (código evdev/xkb = scancode Linux + 8 en Wayland, ver nota en compositor).
    KeyEvent {
        /// Código de tecla XKB/Wayland (evdev + 8) o evdev según `is_evdev`.
        keycode: u32,
        pressed: bool,
        #[serde(default)]
        is_evdev: bool,
        #[serde(default)]
        session_id: String,
    },
    /// Fotograma comprimido o RGBA crudo (enviado con tag binario directo `TAG_VIDEO_FRAME` para cero sobrecarga JSON).
    VideoFrame {
        session_id: String,
        width: u32,
        height: u32,
        stride: u32,
        codec: VideoCodec,
        seq: u64,
        payload: Vec<u8>,
    },
    /// Solicitud de redimensionar una ventana remota o la pantalla virtual desde el receptor.
    ResizeRequest {
        session_id: String,
        width: u32,
        height: u32,
        #[serde(default = "default_scale")]
        scale: f64,
    },
    /// Actualización de metadatos (título/app_id/dimensiones) de una ventana remota.
    WindowMeta {
        session_id: String,
        title: String,
        app_id: String,
        width: u32,
        height: u32,
    },
    /// Cierre ordenado de la sesión espacial.
    CloseSession {
        session_id: String,
        #[serde(default)]
        reason: String,
    },
    /// Keepalive.
    Ping { seq: u64 },
    /// Respuesta keepalive.
    Pong { seq: u64 },
}

fn default_scale() -> f64 {
    1.0
}

fn default_fps() -> u32 {
    30
}

const TAG_JSON: u8 = 1;
const TAG_VIDEO_FRAME: u8 = 2;

impl SpatialPacket {
    /// Valida cotas básicas para impedir valores corruptos o ataques de red.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            SpatialPacket::Hello {
                session_id,
                width,
                height,
                scale,
                fps,
                title,
                app_id,
                ..
            } => {
                if session_id.is_empty() || session_id.len() > 64 {
                    return Err("session_id inválido".to_string());
                }
                if *width > MAX_SPATIAL_WIDTH || *height > MAX_SPATIAL_HEIGHT {
                    return Err("resolución fuera de rango".to_string());
                }
                if !scale.is_finite() || *scale <= 0.25 || *scale > 4.0 {
                    return Err("escala fuera de rango".to_string());
                }
                if *fps > 120 {
                    return Err("fps fuera de rango".to_string());
                }
                if title.len() > 512 || app_id.len() > 256 {
                    return Err("metadatos demasiado largos".to_string());
                }
            }
            SpatialPacket::InputEnter { normalized_y, .. }
            | SpatialPacket::InputLeave { normalized_y, .. } => {
                if !normalized_y.is_finite() || *normalized_y < 0.0 || *normalized_y > 1.0 {
                    return Err("normalized_y fuera de rango".to_string());
                }
            }
            SpatialPacket::PointerMotion {
                dx,
                dy,
                abs_x,
                abs_y,
                ..
            } => {
                if !dx.is_finite() || !dy.is_finite() || !abs_x.is_finite() || !abs_y.is_finite() {
                    return Err("coordenadas de puntero no finitas".to_string());
                }
                if dx.abs() > 16384.0
                    || dy.abs() > 16384.0
                    || abs_x.abs() > 32768.0
                    || abs_y.abs() > 32768.0
                {
                    return Err("coordenadas de puntero fuera de rango".to_string());
                }
            }
            SpatialPacket::PointerAxis { dx, dy, .. } => {
                if !dx.is_finite() || !dy.is_finite() || dx.abs() > 4096.0 || dy.abs() > 4096.0 {
                    return Err("desplazamiento de rueda fuera de rango".to_string());
                }
            }
            SpatialPacket::VideoFrame {
                session_id,
                width,
                height,
                payload,
                ..
            } => {
                if session_id.len() > 64 {
                    return Err("session_id demasiado largo".to_string());
                }
                if *width == 0
                    || *height == 0
                    || *width > MAX_SPATIAL_WIDTH
                    || *height > MAX_SPATIAL_HEIGHT
                {
                    return Err("dimensiones de VideoFrame fuera de rango".to_string());
                }
                if payload.is_empty() || payload.len() > MAX_SPATIAL_FRAME_BYTES {
                    return Err("tamaño de payload VideoFrame fuera de rango".to_string());
                }
            }
            SpatialPacket::ResizeRequest {
                width,
                height,
                scale,
                ..
            } => {
                if *width < MIN_SPATIAL_WIDTH
                    || *width > MAX_SPATIAL_WIDTH
                    || *height < MIN_SPATIAL_HEIGHT
                    || *height > MAX_SPATIAL_HEIGHT
                {
                    return Err("dimensiones de ResizeRequest fuera de rango".to_string());
                }
                if !scale.is_finite() || *scale <= 0.25 || *scale > 4.0 {
                    return Err("escala de ResizeRequest fuera de rango".to_string());
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Escribe un `SpatialPacket` enmarcado en `writer`.
/// `VideoFrame` usa enmarcado binario directo para evitar serializar megabytes en JSON.
pub fn write_spatial_packet<W: Write>(writer: &mut W, pkt: &SpatialPacket) -> io::Result<()> {
    pkt.validate()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;

    match pkt {
        SpatialPacket::VideoFrame {
            session_id,
            width,
            height,
            stride,
            codec,
            seq,
            payload,
        } => {
            let sid = session_id.as_bytes();
            let sid_len = u16::try_from(sid.len())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "session_id > u16"))?;
            let meta_len = 2 + sid.len() + 4 + 4 + 4 + 1 + 8;
            let total_len = meta_len + payload.len();
            if total_len > MAX_SPATIAL_FRAME_BYTES + 256 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "VideoFrame excede límite",
                ));
            }
            let mut hdr = Vec::with_capacity(5 + meta_len);
            hdr.push(TAG_VIDEO_FRAME);
            hdr.extend_from_slice(&(total_len as u32).to_be_bytes());
            hdr.extend_from_slice(&sid_len.to_be_bytes());
            hdr.extend_from_slice(sid);
            hdr.extend_from_slice(&width.to_be_bytes());
            hdr.extend_from_slice(&height.to_be_bytes());
            hdr.extend_from_slice(&stride.to_be_bytes());
            hdr.push(*codec as u8);
            hdr.extend_from_slice(&seq.to_be_bytes());
            writer.write_all(&hdr)?;
            writer.write_all(payload)?;
            writer.flush()
        }
        other => {
            let json = serde_json::to_vec(other)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            if json.len() > MAX_SPATIAL_CONTROL_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Paquete de control espacial excede 64 KiB",
                ));
            }
            let mut hdr = [0u8; 5];
            hdr[0] = TAG_JSON;
            hdr[1..5].copy_from_slice(&(json.len() as u32).to_be_bytes());
            writer.write_all(&hdr)?;
            writer.write_all(&json)?;
            writer.flush()
        }
    }
}

/// Lee un `SpatialPacket` enmarcado desde `reader` aplicando límites estrictos de tamaño.
pub fn read_spatial_packet<R: Read>(reader: &mut R) -> io::Result<SpatialPacket> {
    let mut hdr = [0u8; 5];
    reader.read_exact(&mut hdr)?;
    let tag = hdr[0];
    let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;

    match tag {
        TAG_JSON => {
            if len == 0 || len > MAX_SPATIAL_CONTROL_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "longitud de paquete de control espacial inválida",
                ));
            }
            let mut buf = vec![0u8; len];
            reader.read_exact(&mut buf)?;
            let pkt: SpatialPacket = serde_json::from_slice(&buf)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            pkt.validate()
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            Ok(pkt)
        }
        TAG_VIDEO_FRAME => {
            if len < 23 || len > MAX_SPATIAL_FRAME_BYTES + 256 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "longitud de VideoFrame inválida",
                ));
            }
            let mut buf = vec![0u8; len];
            reader.read_exact(&mut buf)?;
            let sid_len = u16::from_be_bytes([buf[0], buf[1]]) as usize;
            let header_end = 2 + sid_len + 4 + 4 + 4 + 1 + 8;
            if header_end >= len || sid_len > 64 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "cabecera de VideoFrame truncada",
                ));
            }
            let session_id = String::from_utf8(buf[2..2 + sid_len].to_vec())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "session_id no UTF-8"))?;
            let mut off = 2 + sid_len;
            let width = u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
            off += 4;
            let height = u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
            off += 4;
            let stride = u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
            off += 4;
            let codec = VideoCodec::from_u8(buf[off])
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "códec desconocido"))?;
            off += 1;
            let seq = u64::from_be_bytes([
                buf[off],
                buf[off + 1],
                buf[off + 2],
                buf[off + 3],
                buf[off + 4],
                buf[off + 5],
                buf[off + 6],
                buf[off + 7],
            ]);
            off += 8;
            let payload = buf[off..].to_vec();
            let pkt = SpatialPacket::VideoFrame {
                session_id,
                width,
                height,
                stride,
                codec,
                seq,
                payload,
            };
            pkt.validate()
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            Ok(pkt)
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("etiqueta de paquete espacial desconocida: {tag}"),
        )),
    }
}

/// Preferencias persistidas de Continuidad Espacial (`~/.config/malus-de/spatial-continuity.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpatialConfig {
    /// Habilita Control Universal (compartir teclado y ratón con equipos de «Mis equipos»).
    #[serde(default = "default_true")]
    pub universal_control_enabled: bool,
    /// Requiere empujar brevemente contra el borde para cruzar al equipo vecino.
    #[serde(default = "default_true")]
    pub push_through_edge: bool,
    /// Reconectar automáticamente con equipos cercanos de «Mis equipos».
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
    /// Huella SHA-256 del equipo en «Mis equipos» enlazado al borde izquierdo.
    #[serde(default)]
    pub left_edge_device: Option<String>,
    /// Huella SHA-256 del equipo en «Mis equipos» enlazado al borde derecho.
    #[serde(default)]
    pub right_edge_device: Option<String>,
    /// FPS por defecto para Pantalla Externa Virtual y Ventana Remota Individual.
    #[serde(default = "default_fps")]
    pub stream_fps: u32,
    /// Calidad JPEG (50..=95) para streaming en red local.
    #[serde(default = "default_quality")]
    pub jpeg_quality: u8,
}

fn default_true() -> bool {
    true
}

fn default_quality() -> u8 {
    80
}

impl Default for SpatialConfig {
    fn default() -> Self {
        Self {
            universal_control_enabled: true,
            push_through_edge: true,
            auto_reconnect: true,
            left_edge_device: None,
            right_edge_device: None,
            stream_fps: 30,
            jpeg_quality: 80,
        }
    }
}

impl SpatialConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/spatial-continuity.toml")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|raw| toml::from_str::<Self>(&raw).ok())
            .map(|mut cfg| {
                cfg.stream_fps = cfg.stream_fps.clamp(5, 60);
                cfg.jpeg_quality = cfg.jpeg_quality.clamp(50, 95);
                cfg
            })
            .unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&Self::config_path())
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let raw = toml::to_string_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("toml.tmp");
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
        f.write_all(raw.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    }
}

/// Ruta del socket Unix binario del plano de datos espacial (`malus-de-compositor`).
pub fn spatial_data_socket_path() -> PathBuf {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/malus-de-{}", unsafe { libc::geteuid() })));
    runtime_dir.join("malus-spatial.sock")
}

/// Crea un `UnixListener` privado (`0600`) para tráfico espacial local.
pub fn bind_private_spatial_socket(path: &Path) -> io::Result<UnixListener> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let _ = fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Verifica que el extremo conectado al socket Unix pertenezca al mismo UID (ADR 0024).
pub fn verify_peer_same_uid(stream: &UnixStream) -> bool {
    use std::os::unix::io::AsRawFd;
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut _ as *mut libc::c_void,
            &mut len,
        )
    };
    if rc != 0 {
        return false;
    }
    let my_uid = unsafe { libc::geteuid() };
    cred.uid == my_uid
}

/// Conecta al socket espacial verificando que pertenece al usuario actual.
pub fn connect_verified_spatial_socket(path: &Path) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(path)?;
    if !verify_peer_same_uid(&stream) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "SO_PEERCRED UID no coincide en socket espacial",
        ));
    }
    Ok(stream)
}

/// Estado resumido de sesiones espaciales activas (expuesto por D-Bus `GetSpatialStatusJson`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpatialStatusSnapshot {
    pub universal_control_enabled: bool,
    pub push_through_edge: bool,
    pub left_edge_device: Option<String>,
    pub right_edge_device: Option<String>,
    pub active_virtual_display_peer: Option<String>,
    pub active_virtual_display_session: Option<String>,
    pub active_virtual_display_size: Option<(u32, u32)>,
    pub active_remote_window_peer: Option<String>,
    pub active_remote_window_session: Option<String>,
    pub active_remote_window_id: Option<u64>,
    pub active_remote_window_title: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_packets_roundtrip_json_and_binary_video() {
        let packets = vec![
            SpatialPacket::Hello {
                role: SpatialRole::VirtualDisplay,
                session_id: "sess-123".into(),
                device_alias: "Escritorio".into(),
                width: 1920,
                height: 1080,
                scale: 1.5,
                fps: 30,
                window_id: None,
                title: "Pantalla extendida".into(),
                app_id: String::new(),
            },
            SpatialPacket::InputEnter {
                edge: SpatialEdge::Right,
                normalized_y: 0.42,
            },
            SpatialPacket::PointerMotion {
                dx: 12.5,
                dy: -3.0,
                abs_x: 0.0,
                abs_y: 0.0,
                is_absolute: false,
                session_id: "uc".into(),
            },
            SpatialPacket::KeyEvent {
                keycode: 38,
                pressed: true,
                is_evdev: false,
                session_id: "uc".into(),
            },
            SpatialPacket::VideoFrame {
                session_id: "sess-123".into(),
                width: 1280,
                height: 720,
                stride: 1280 * 4,
                codec: VideoCodec::Jpeg,
                seq: 77,
                payload: vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4],
            },
            SpatialPacket::ResizeRequest {
                session_id: "win-1".into(),
                width: 1024,
                height: 768,
                scale: 1.0,
            },
        ];

        let mut wire = Vec::new();
        for p in &packets {
            write_spatial_packet(&mut wire, p).unwrap();
        }
        let mut cursor = io::Cursor::new(wire);
        for expected in &packets {
            let got = read_spatial_packet(&mut cursor).unwrap();
            assert_eq!(&got, expected);
        }
    }

    #[test]
    fn spatial_packet_validation_blocks_malicious_inputs() {
        assert!(SpatialPacket::PointerMotion {
            dx: f64::NAN,
            dy: 0.0,
            abs_x: 0.0,
            abs_y: 0.0,
            is_absolute: false,
            session_id: String::new(),
        }
        .validate()
        .is_err());

        assert!(SpatialPacket::InputEnter {
            edge: SpatialEdge::Left,
            normalized_y: 1.5,
        }
        .validate()
        .is_err());

        assert!(SpatialPacket::ResizeRequest {
            session_id: "s".into(),
            width: 99999,
            height: 1000,
            scale: 1.0,
        }
        .validate()
        .is_err());

        // Header con longitud mayor al tope debe fallar sin asignar memoria desmedida.
        let mut bad = vec![TAG_JSON];
        bad.extend_from_slice(&(100_000u32).to_be_bytes());
        assert!(read_spatial_packet(&mut io::Cursor::new(bad)).is_err());
    }

    #[test]
    fn spatial_config_roundtrip_uses_0600_permissions() {
        let dir = std::env::temp_dir().join(format!("malus-spatial-cfg-{}", std::process::id()));
        let path = dir.join("spatial-continuity.toml");
        let cfg = SpatialConfig {
            universal_control_enabled: true,
            push_through_edge: false,
            auto_reconnect: true,
            left_edge_device: Some("FPLEFT".into()),
            right_edge_device: None,
            stream_fps: 45,
            jpeg_quality: 85,
        };
        cfg.save_to(&path).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(SpatialConfig::load_from(&path), cfg);
        let _ = fs::remove_dir_all(&dir);
    }
}

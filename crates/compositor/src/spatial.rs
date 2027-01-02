//! Motor de **Continuidad Espacial** del compositor (ADR 0025):
//! 1. **Control Universal:** cruce de borde izquierdo/derecho -> captura de teclado y ratón ->
//!    túnel binario `malus-spatial.sock` -> `malus-de-link` (mTLS) -> equipo vecino.
//! 2. **Pantalla Externa Virtual:** `Output` virtual (`VIRTUAL-GRAFT-1`) mapeado en `Space`,
//!    renderizado offscreen con codificación JPEG en hilo dedicado y retorno de input absoluto.
//! 3. **Ventana Remota Individual:** exportación de una ventana toplevel concreta con captura
//!    aislada, sincronización de título/redimensionamiento y retorno de foco/input.

use crate::state::MalusState;
use malus_de_common::ipc::IpcMessage;
use malus_de_common::spatial::{
    bind_private_spatial_socket, read_spatial_packet, spatial_data_socket_path,
    verify_peer_same_uid, write_spatial_packet, SpatialEdge, SpatialPacket,
    SpatialRole, VideoCodec, MAX_SPATIAL_HEIGHT, MAX_SPATIAL_WIDTH, MIN_SPATIAL_HEIGHT,
    MIN_SPATIAL_WIDTH, VIRTUAL_DISPLAY_CONNECTOR,
};
use smithay::backend::input::{Axis, AxisSource, ButtonState, KeyState};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::input::keyboard::Keycode;
use smithay::input::pointer::{AxisFrame, ButtonEvent, MotionEvent};
use smithay::output::{Mode as OutputMode, Output, PhysicalProperties, Scale as OutputScale, Subpixel};
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::utils::{Logical, Physical, Point, Rectangle, Size, Transform, SERIAL_COUNTER};
use smithay::wayland::seat::WaylandFocus;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::{info, warn};

/// Empuje acumulado (px lógicos) requerido en el borde cuando `push_through_edge = true`.
const EDGE_PUSH_THRESHOLD_PX: f64 = 18.0;
/// Empuje de retorno para volver desde el equipo remoto al equipo origen.
const EDGE_RETURN_THRESHOLD_PX: f64 = 14.0;
/// Distancia al borde (px lógicos) a partir de la que se entiende que el usuario ha desistido.
const EDGE_ABANDON_PX: f64 = 48.0;
/// Lo que se espera a que `malus-de-link` abra el túnel; el teclado y el ratón siguen aquí.
const UC_ANSWER_LIMIT: Duration = Duration::from_secs(15);
/// Pausa tras un intento fallido, para no repetirlo con cada empujón al borde.
const UC_RETRY_PAUSE: Duration = Duration::from_secs(3);
/// Códigos evdev/XKB de Control, Alt y Escape para el atajo de escape local `Ctrl+Alt+Esc`.
const XKB_KEY_ESC: u32 = 9;
const XKB_KEY_LCTRL: u32 = 37;
const XKB_KEY_RCTRL: u32 = 105;
const XKB_KEY_LALT: u32 = 64;
const XKB_KEY_RALT: u32 = 108;

struct RawFrameJob {
    session_id: String,
    width: u32,
    height: u32,
    seq: u64,
    quality: u8,
    rgba: Vec<u8>,
}

struct ConnectedTunnel {
    _role: SpatialRole,
    tx: SyncSender<SpatialPacket>,
}

enum IncomingChannelMsg {
    Connected {
        session_id: String,
        role: SpatialRole,
        tx: SyncSender<SpatialPacket>,
    },
    Packet {
        session_id: String,
        role: SpatialRole,
        packet: SpatialPacket,
    },
    Disconnected {
        session_id: String,
        role: SpatialRole,
    },
}

/// Se ha cruzado un borde y se espera a que `malus-de-link` conecte con el otro equipo.
/// Mientras tanto no se retiene nada: si nadie contesta, el escritorio sigue respondiendo.
struct UcPending {
    edge: SpatialEdge,
    since: Instant,
}

/// El teclado y el ratón van al otro equipo. Solo existe con un túnel abierto que los reciba.
struct UcCaptureState {
    session_id: String,
    ctrl_held: bool,
    alt_held: bool,
}

struct UcReceiveState {
    session_id: String,
    entry_edge: SpatialEdge,
    return_push_accum: f64,
}

pub struct VirtualDisplayRuntime {
    pub session_id: String,
    pub target_fp: String,
    pub output: Output,
    pub global: GlobalId,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub fps: u32,
    pub jpeg_quality: u8,
    pub side: SpatialEdge,
    pub last_frame_at: Instant,
    pub frame_seq: u64,
}

pub struct RemoteWindowRuntime {
    pub session_id: String,
    pub target_fp: String,
    pub window_id: u64,
    pub fps: u32,
    pub jpeg_quality: u8,
    pub last_frame_at: Instant,
    pub frame_seq: u64,
    pub last_title: String,
    pub last_size: (u32, u32),
}

pub struct SpatialCompositorEngine {
    pub uc_enabled: bool,
    pub uc_push_through_edge: bool,
    pub uc_left_fp: Option<String>,
    pub uc_right_fp: Option<String>,
    uc_edge_push_accum: f64,
    uc_edge_push_side: Option<SpatialEdge>,
    uc_pending: Option<UcPending>,
    uc_retry_after: Option<Instant>,
    uc_capturing: Option<UcCaptureState>,
    /// Teclas y botones pulsados aquí: al soltarlos, el aviso es para este equipo aunque el
    /// control ya haya pasado al otro.
    local_keys: HashSet<u32>,
    local_buttons: HashSet<u32>,
    uc_receiving: Option<UcReceiveState>,
    pub virtual_display: Option<VirtualDisplayRuntime>,
    pub remote_window: Option<RemoteWindowRuntime>,
    tunnels: HashMap<String, ConnectedTunnel>,
    incoming_rx: Receiver<IncomingChannelMsg>,
    encoder_tx: SyncSender<RawFrameJob>,
    encoder_tunnels: Arc<Mutex<HashMap<String, SyncSender<SpatialPacket>>>>,
}

impl SpatialCompositorEngine {
    pub fn new() -> Self {
        let (incoming_tx, incoming_rx) = mpsc::channel::<IncomingChannelMsg>();
        let encoder_tunnels: Arc<Mutex<HashMap<String, SyncSender<SpatialPacket>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        // Hilo codificador JPEG dedicado (cola acotada a 2 frames para descartar viejos y evitar lag).
        let (encoder_tx, encoder_rx) = mpsc::sync_channel::<RawFrameJob>(2);
        let enc_tunnels = Arc::clone(&encoder_tunnels);
        std::thread::spawn(move || {
            while let Ok(job) = encoder_rx.recv() {
                let target_tx = enc_tunnels
                    .lock()
                    .ok()
                    .and_then(|map| map.get(&job.session_id).cloned());
                let Some(tx) = target_tx else {
                    continue;
                };
                if let Some(jpeg) = encode_rgba_to_jpeg(job.width, job.height, &job.rgba, job.quality)
                {
                    let _ = tx.try_send(SpatialPacket::VideoFrame {
                        session_id: job.session_id,
                        width: job.width,
                        height: job.height,
                        stride: job.width * 4,
                        codec: VideoCodec::Jpeg,
                        seq: job.seq,
                        payload: jpeg,
                    });
                }
            }
        });

        start_spatial_socket_server(incoming_tx);

        Self {
            // Los bordes los activa `malus-de-link` al arrancar, que es quien los atiende.
            uc_enabled: false,
            uc_push_through_edge: true,
            uc_left_fp: None,
            uc_right_fp: None,
            uc_edge_push_accum: 0.0,
            uc_edge_push_side: None,
            uc_pending: None,
            uc_retry_after: None,
            uc_capturing: None,
            local_keys: HashSet::new(),
            local_buttons: HashSet::new(),
            uc_receiving: None,
            virtual_display: None,
            remote_window: None,
            tunnels: HashMap::new(),
            incoming_rx,
            encoder_tx,
            encoder_tunnels,
        }
    }

    pub fn configure_universal_control(
        &mut self,
        enabled: bool,
        push_through_edge: bool,
        left_edge_device: Option<String>,
        right_edge_device: Option<String>,
    ) {
        self.uc_enabled = enabled;
        self.uc_push_through_edge = push_through_edge;
        self.uc_left_fp = left_edge_device.filter(|s| !s.trim().is_empty());
        self.uc_right_fp = right_edge_device.filter(|s| !s.trim().is_empty());
        self.uc_retry_after = None;
        if !enabled {
            self.uc_pending = None;
            self.uc_capturing = None;
            self.uc_receiving = None;
            self.uc_edge_push_accum = 0.0;
        }
        info!(
            "🖱️ [Spatial] Control Universal actualizado: enabled={}, push={}, left={:?}, right={:?}",
            self.uc_enabled, self.uc_push_through_edge, self.uc_left_fp, self.uc_right_fp
        );
    }

    /// Indica si hay alguna captura espacial pendiente de renderizar en este ciclo (evita idle-skip).
    pub fn has_due_capture(&self) -> bool {
        let now = Instant::now();
        if let Some(ref vd) = self.virtual_display {
            let interval = Duration::from_millis((1000 / vd.fps.max(5)) as u64);
            if now.duration_since(vd.last_frame_at) >= interval {
                return true;
            }
        }
        if let Some(ref rw) = self.remote_window {
            let interval = Duration::from_millis((1000 / rw.fps.max(5)) as u64);
            if now.duration_since(rw.last_frame_at) >= interval {
                return true;
            }
        }
        false
    }

    /// Otro equipo está viendo una pantalla o ventana de este.
    pub fn is_sharing(&self) -> bool {
        self.virtual_display.is_some() || self.remote_window.is_some()
    }

    pub fn is_capturing_universal_control(&self) -> bool {
        self.uc_capturing.is_some()
    }

    pub fn release_universal_control_capture(&mut self, notify_link: bool) {
        self.uc_edge_push_accum = 0.0;
        self.uc_edge_push_side = None;
        if self.uc_pending.take().is_some() {
            self.uc_retry_after = Some(Instant::now() + UC_RETRY_PAUSE);
            info!("🖱️ [Spatial] Control Universal no llegó a conectar");
        }
        if let Some(cap) = self.uc_capturing.take() {
            if let Some(tun) = self.tunnels.get(&cap.session_id) {
                let _ = tun.tx.try_send(SpatialPacket::CloseSession {
                    session_id: cap.session_id,
                    reason: "local_release".to_string(),
                });
            }
            if notify_link {
                let _ = malus_de_common::ipc::send_ipc_message(
                    &IpcMessage::UniversalControlReleased,
                );
            }
            info!("🖱️ [Spatial] Control Universal liberado localmente");
        }
    }

    /// Hay un túnel abierto: si se estaba esperando, el teclado y el ratón pasan al otro equipo.
    fn universal_control_connected(&mut self, session_id: String) {
        if self.uc_pending.take().is_some() {
            let held = |keys: [u32; 2]| keys.iter().any(|key| self.local_keys.contains(key));
            self.uc_capturing = Some(UcCaptureState {
                session_id,
                ctrl_held: held([XKB_KEY_LCTRL, XKB_KEY_RCTRL]),
                alt_held: held([XKB_KEY_LALT, XKB_KEY_RALT]),
            });
        }
    }

    /// Deja de esperar un túnel que no llega.
    fn expire_pending_universal_control(&mut self, now: Instant) {
        if self
            .uc_pending
            .as_ref()
            .is_some_and(|pending| now.duration_since(pending.since) >= UC_ANSWER_LIMIT)
        {
            self.release_universal_control_capture(false);
        }
    }

    /// Intercepta `PointerMotion` relativo del usuario local para Control Universal.
    /// Devuelve el aviso para `malus-de-link` si se cruza un borde, o si se desiste de cruzarlo.
    pub fn handle_local_pointer_motion(
        &mut self,
        dx: f64,
        dy: f64,
        unclamped_pos: Point<f64, Logical>,
        desktop_bounds: Rectangle<f64, Logical>,
        session_locked: bool,
    ) -> Option<IpcMessage> {
        if session_locked || !self.uc_enabled {
            self.uc_pending = None;
            if self.uc_capturing.is_some() {
                self.release_universal_control_capture(true);
            }
            return None;
        }

        if let Some(ref cap) = self.uc_capturing {
            if let Some(tun) = self.tunnels.get(&cap.session_id) {
                let _ = tun.tx.try_send(SpatialPacket::PointerMotion {
                    dx,
                    dy,
                    abs_x: 0.0,
                    abs_y: 0.0,
                    is_absolute: false,
                    session_id: cap.session_id.clone(),
                });
            }
            return None;
        }

        let min_x = desktop_bounds.loc.x;
        let max_x = desktop_bounds.loc.x + desktop_bounds.size.w;
        let min_y = desktop_bounds.loc.y;
        let height = desktop_bounds.size.h.max(1.0);

        let now = Instant::now();
        self.expire_pending_universal_control(now);
        if let Some(ref pending) = self.uc_pending {
            let distance = match pending.edge {
                SpatialEdge::Left => unclamped_pos.x - min_x,
                SpatialEdge::Right => max_x - unclamped_pos.x,
            };
            if distance > EDGE_ABANDON_PX {
                self.uc_pending = None;
                return Some(IpcMessage::UniversalControlReleased);
            }
            return None;
        }
        // Con un botón pulsado se está arrastrando algo de aquí, por ejemplo una ventana al borde.
        if !self.local_buttons.is_empty() || self.uc_retry_after.is_some_and(|at| now < at) {
            self.uc_edge_push_accum = 0.0;
            return None;
        }

        let threshold = if self.uc_push_through_edge {
            EDGE_PUSH_THRESHOLD_PX
        } else {
            1.0
        };

        let hit = if unclamped_pos.x <= min_x + 0.5 && dx < 0.0 && self.uc_left_fp.is_some() {
            Some((SpatialEdge::Left, (-dx).abs(), self.uc_left_fp.clone().unwrap()))
        } else if unclamped_pos.x >= max_x - 1.5 && dx > 0.0 && self.uc_right_fp.is_some() {
            Some((SpatialEdge::Right, dx.abs(), self.uc_right_fp.clone().unwrap()))
        } else {
            None
        };

        if let Some((edge, push, target_fp)) = hit {
            if self.uc_edge_push_side != Some(edge) {
                self.uc_edge_push_side = Some(edge);
                self.uc_edge_push_accum = 0.0;
            }
            self.uc_edge_push_accum += push;
            if self.uc_edge_push_accum >= threshold {
                self.uc_edge_push_accum = 0.0;
                self.uc_edge_push_side = None;
                let norm_y = ((unclamped_pos.y - min_y) / height).clamp(0.0, 1.0);
                self.uc_pending = Some(UcPending { edge, since: now });
                info!(
                    "🖱️ [Spatial] Borde {:?} cruzado hacia '{}' (y={:.2})",
                    edge, target_fp, norm_y
                );
                return Some(IpcMessage::UniversalControlEdgeTriggered {
                    edge,
                    target_fingerprint: target_fp,
                    normalized_y: norm_y,
                });
            }
        } else {
            self.uc_edge_push_accum = 0.0;
            self.uc_edge_push_side = None;
        }
        None
    }

    /// Devuelve `true` si el evento es para el otro equipo y no debe procesarse aquí.
    pub fn handle_local_pointer_button(&mut self, button: u32, pressed: bool) -> bool {
        if !pressed && self.local_buttons.remove(&button) {
            return false;
        }
        let Some(ref cap) = self.uc_capturing else {
            if pressed {
                self.local_buttons.insert(button);
            }
            return false;
        };
        if let Some(tun) = self.tunnels.get(&cap.session_id) {
            let _ = tun.tx.try_send(SpatialPacket::PointerButton {
                button,
                pressed,
                session_id: cap.session_id.clone(),
            });
        }
        true
    }

    pub fn handle_local_pointer_axis(
        &mut self,
        dx: f64,
        dy: f64,
        discrete_x: i32,
        discrete_y: i32,
    ) -> bool {
        let Some(ref cap) = self.uc_capturing else {
            return false;
        };
        if let Some(tun) = self.tunnels.get(&cap.session_id) {
            let _ = tun.tx.try_send(SpatialPacket::PointerAxis {
                dx,
                dy,
                discrete_x,
                discrete_y,
                session_id: cap.session_id.clone(),
            });
        }
        true
    }

    /// Intercepta teclado local en Control Universal; `Ctrl+Alt+Esc` libera el control al instante.
    pub fn handle_local_key(&mut self, keycode: u32, pressed: bool) -> bool {
        let was_local = !pressed && self.local_keys.remove(&keycode);
        let Some(ref mut cap) = self.uc_capturing else {
            if pressed {
                self.local_keys.insert(keycode);
            }
            return false;
        };
        if keycode == XKB_KEY_LCTRL || keycode == XKB_KEY_RCTRL {
            cap.ctrl_held = pressed;
        } else if keycode == XKB_KEY_LALT || keycode == XKB_KEY_RALT {
            cap.alt_held = pressed;
        }
        if was_local {
            return false;
        }
        if pressed && keycode == XKB_KEY_ESC && cap.ctrl_held && cap.alt_held {
            self.release_universal_control_capture(true);
            return true;
        }
        if let Some(tun) = self.tunnels.get(&cap.session_id) {
            let _ = tun.tx.try_send(SpatialPacket::KeyEvent {
                keycode,
                pressed,
                is_evdev: false,
                session_id: cap.session_id.clone(),
            });
        }
        true
    }
}

/// Codifica un buffer RGBA `[R, G, B, A]` a JPEG en memoria mediante `gdk-pixbuf`.
pub fn encode_rgba_to_jpeg(width: u32, height: u32, rgba: &[u8], quality: u8) -> Option<Vec<u8>> {
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if width == 0 || height == 0 || rgba.len() < expected {
        return None;
    }
    let bytes = glib::Bytes::from(&rgba[..expected]);
    let pixbuf = gdk_pixbuf::Pixbuf::from_bytes(
        &bytes,
        gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        width as i32,
        height as i32,
        (width * 4) as i32,
    );
    let q_str = quality.clamp(50, 95).to_string();
    pixbuf.save_to_bufferv("jpeg", &[("quality", &q_str)]).ok()
}

fn start_spatial_socket_server(incoming_tx: mpsc::Sender<IncomingChannelMsg>) {
    std::thread::spawn(move || {
        let path = spatial_data_socket_path();
        let listener = match bind_private_spatial_socket(&path) {
            Ok(l) => l,
            Err(err) => {
                warn!("⚠️ [Spatial] No se pudo enlazar {:?}: {}", path, err);
                return;
            }
        };
        info!("🔌 [Spatial] Socket binario local escuchando en {:?}", path);
        for conn in listener.incoming() {
            let Ok(mut stream) = conn else {
                continue;
            };
            if !verify_peer_same_uid(&stream) {
                warn!("🔒 [Spatial] Conexión rechazada en malus-spatial.sock por UID distinto");
                continue;
            }
            let tx_events = incoming_tx.clone();
            std::thread::spawn(move || {
                let Ok(SpatialPacket::Hello {
                    role, session_id, ..
                }) = read_spatial_packet(&mut stream)
                else {
                    return;
                };
                let Ok(mut write_stream) = stream.try_clone() else {
                    return;
                };
                let (out_tx, out_rx) = mpsc::sync_channel::<SpatialPacket>(32);
                let _ = tx_events.send(IncomingChannelMsg::Connected {
                    session_id: session_id.clone(),
                    role,
                    tx: out_tx,
                });

                // Hilo escritor: envía paquetes hacia malus-de-link.
                let writer_handle = std::thread::spawn(move || {
                    while let Ok(pkt) = out_rx.recv() {
                        if write_spatial_packet(&mut write_stream, &pkt).is_err() {
                            break;
                        }
                    }
                });

                // Hilo lector: lee paquetes entrantes desde malus-de-link.
                loop {
                    match read_spatial_packet(&mut stream) {
                        Ok(pkt) => {
                            let is_close = matches!(pkt, SpatialPacket::CloseSession { .. });
                            let _ = tx_events.send(IncomingChannelMsg::Packet {
                                session_id: session_id.clone(),
                                role,
                                packet: pkt,
                            });
                            if is_close {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let _ = tx_events.send(IncomingChannelMsg::Disconnected { session_id, role });
                let _ = writer_handle.join();
            });
        }
        let _ = fs::remove_file(&path);
    });
}

// =========================================================================
// Integración con MalusState: outputs virtuales, ventanas remotas e inyección
// =========================================================================

impl MalusState {
    /// Bounding box combinado de todos los monitores actuales en `Space`.
    pub fn spatial_desktop_bounds(&self) -> Rectangle<f64, Logical> {
        let mut min_x = f64::MAX;
        let mut min_y = f64::MAX;
        let mut max_x = f64::MIN;
        let mut max_y = f64::MIN;
        for out in self.space.outputs() {
            if let Some(geo) = self.space.output_geometry(out) {
                min_x = min_x.min(geo.loc.x as f64);
                min_y = min_y.min(geo.loc.y as f64);
                max_x = max_x.max((geo.loc.x + geo.size.w) as f64);
                max_y = max_y.max((geo.loc.y + geo.size.h) as f64);
            }
        }
        if min_x >= max_x || min_y >= max_y {
            Rectangle::new((0.0, 0.0).into(), (1920.0, 1080.0).into())
        } else {
            Rectangle::new((min_x, min_y).into(), (max_x - min_x, max_y - min_y).into())
        }
    }

    /// Crea el `Output` virtual `VIRTUAL-GRAFT-1` y lo mapea en `Space` a izquierda o derecha.
    #[allow(clippy::too_many_arguments)]
    pub fn create_virtual_display(
        &mut self,
        session_id: String,
        target_fp: String,
        width: u32,
        height: u32,
        scale: f64,
        fps: u32,
        side: SpatialEdge,
        jpeg_quality: u8,
    ) {
        self.destroy_virtual_display();
        let w = width.clamp(MIN_SPATIAL_WIDTH, MAX_SPATIAL_WIDTH);
        let h = height.clamp(MIN_SPATIAL_HEIGHT, MAX_SPATIAL_HEIGHT);
        let scale = scale.clamp(1.0, 3.0);
        let fps = fps.clamp(5, 60);

        let bounds = self.spatial_desktop_bounds();
        let logical_w = (w as f64 / scale).round() as i32;
        let pos_x = match side {
            SpatialEdge::Left => bounds.loc.x.round() as i32 - logical_w,
            SpatialEdge::Right => (bounds.loc.x + bounds.size.w).round() as i32,
        };
        let pos_y = bounds.loc.y.round() as i32;

        let output = Output::new(
            VIRTUAL_DISPLAY_CONNECTOR.to_string(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Malus DE".to_string(),
                model: "Graft Virtual Display".to_string(),
            },
        );
        let global = output.create_global::<MalusState>(&self.display_handle);
        let mode = OutputMode {
            size: Size::from((w as i32, h as i32)),
            refresh: (fps * 1000) as i32,
        };
        output.set_preferred(mode);
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(OutputScale::Fractional(scale)),
            Some(Point::from((pos_x, pos_y))),
        );
        self.space.map_output(&output, (pos_x, pos_y));

        info!(
            "🖥️ [Spatial] Output virtual {} ({}x{}@{}fps) mapeado en ({}, {})",
            VIRTUAL_DISPLAY_CONNECTOR, w, h, fps, pos_x, pos_y
        );

        self.spatial.virtual_display = Some(VirtualDisplayRuntime {
            session_id,
            target_fp,
            output,
            global,
            width: w,
            height: h,
            scale,
            fps,
            jpeg_quality: jpeg_quality.clamp(50, 95),
            side,
            last_frame_at: Instant::now() - Duration::from_secs(1),
            frame_seq: 0,
        });
    }

    pub fn destroy_virtual_display(&mut self) {
        if let Some(vd) = self.spatial.virtual_display.take() {
            if let Some(tun) = self.spatial.tunnels.get(&vd.session_id) {
                let _ = tun.tx.try_send(SpatialPacket::CloseSession {
                    session_id: vd.session_id.clone(),
                    reason: "virtual_display_destroyed".to_string(),
                });
            }
            self.space.unmap_output(&vd.output);
            self.display_handle.remove_global::<MalusState>(vd.global);
            info!("🖥️ [Spatial] Output virtual {} eliminado", VIRTUAL_DISPLAY_CONNECTOR);
        }
    }

    pub fn start_remote_window_stream(
        &mut self,
        session_id: String,
        target_fp: String,
        window_id: Option<u64>,
        fps: u32,
        jpeg_quality: u8,
    ) {
        let resolved_id = window_id.or_else(|| {
            let active = self.get_active_window()?;
            let surf = active.wl_surface()?;
            Some(self.get_or_assign_window_id(surf.as_ref()))
        });
        let Some(wid) = resolved_id else {
            warn!("⚠️ [Spatial] No hay ventana activa para exportar en Ventana Remota Individual");
            return;
        };
        info!(
            "🪟 [Spatial] Iniciando stream de Ventana Remota Individual window_id={} ({}fps)",
            wid, fps
        );
        self.spatial.remote_window = Some(RemoteWindowRuntime {
            session_id,
            target_fp,
            window_id: wid,
            fps: fps.clamp(5, 60),
            jpeg_quality: jpeg_quality.clamp(50, 95),
            last_frame_at: Instant::now() - Duration::from_secs(1),
            frame_seq: 0,
            last_title: String::new(),
            last_size: (0, 0),
        });
    }

    pub fn stop_remote_window_stream(&mut self, session_id: &str) {
        let matches = self
            .spatial
            .remote_window
            .as_ref()
            .is_some_and(|rw| session_id.is_empty() || rw.session_id == session_id);
        if matches {
            if let Some(rw) = self.spatial.remote_window.take() {
                if let Some(tun) = self.spatial.tunnels.get(&rw.session_id) {
                    let _ = tun.tx.try_send(SpatialPacket::CloseSession {
                        session_id: rw.session_id,
                        reason: "stopped".to_string(),
                    });
                }
                info!("🪟 [Spatial] Stream de Ventana Remota detenido");
            }
        }
    }

    /// Drena paquetes entrantes de `malus-spatial.sock` (conexiones, input remoto, resize, cierres).
    pub fn process_spatial_events(&mut self) {
        self.spatial.expire_pending_universal_control(Instant::now());
        if self.is_session_locked() {
            self.spatial.uc_pending = None;
            if self.spatial.uc_capturing.is_some() {
                self.spatial.release_universal_control_capture(true);
            }
            self.spatial.uc_receiving = None;
            if self.spatial.virtual_display.is_some() {
                self.destroy_virtual_display();
            }
            if self.spatial.remote_window.is_some() {
                self.stop_remote_window_stream("");
            }
        }

        let mut events = Vec::new();
        while let Ok(ev) = self.spatial.incoming_rx.try_recv() {
            events.push(ev);
        }

        for ev in events {
            match ev {
                IncomingChannelMsg::Connected {
                    session_id,
                    role,
                    tx,
                } => {
                    if let Ok(mut map) = self.spatial.encoder_tunnels.lock() {
                        map.insert(session_id.clone(), tx.clone());
                    }
                    self.spatial
                        .tunnels
                        .insert(session_id.clone(), ConnectedTunnel { _role: role, tx });
                    if role == SpatialRole::UniversalControl {
                        self.spatial.universal_control_connected(session_id);
                    }
                }
                IncomingChannelMsg::Disconnected { session_id, role } => {
                    self.spatial.tunnels.remove(&session_id);
                    if let Ok(mut map) = self.spatial.encoder_tunnels.lock() {
                        map.remove(&session_id);
                    }
                    if role == SpatialRole::UniversalControl {
                        if self
                            .spatial
                            .uc_capturing
                            .as_ref()
                            .is_some_and(|c| c.session_id == session_id)
                        {
                            self.spatial.uc_capturing = None;
                        }
                        if self
                            .spatial
                            .uc_receiving
                            .as_ref()
                            .is_some_and(|r| r.session_id == session_id)
                        {
                            self.spatial.uc_receiving = None;
                        }
                    } else if role == SpatialRole::VirtualDisplay {
                        if self
                            .spatial
                            .virtual_display
                            .as_ref()
                            .is_some_and(|v| v.session_id == session_id)
                        {
                            self.destroy_virtual_display();
                        }
                    } else if role == SpatialRole::RemoteWindow {
                        self.stop_remote_window_stream(&session_id);
                    }
                }
                IncomingChannelMsg::Packet {
                    session_id,
                    role,
                    packet,
                } => {
                    if self.is_session_locked() {
                        continue;
                    }
                    self.handle_incoming_spatial_packet(&session_id, role, packet);
                }
            }
        }
    }

    fn handle_incoming_spatial_packet(
        &mut self,
        session_id: &str,
        role: SpatialRole,
        packet: SpatialPacket,
    ) {
        match packet {
            SpatialPacket::InputEnter { edge, normalized_y } => {
                // El puntero entró desde el equipo vecino por el borde opuesto al de salida.
                let entry_edge = edge.opposite();
                let bounds = self.spatial_desktop_bounds();
                let target_x = match entry_edge {
                    SpatialEdge::Left => bounds.loc.x + 2.0,
                    SpatialEdge::Right => bounds.loc.x + bounds.size.w - 2.0,
                };
                let target_y = bounds.loc.y + normalized_y.clamp(0.0, 1.0) * bounds.size.h;
                self.spatial.uc_receiving = Some(UcReceiveState {
                    session_id: session_id.to_string(),
                    entry_edge,
                    return_push_accum: 0.0,
                });
                self.inject_spatial_pointer_motion(Point::from((target_x, target_y)));
            }
            SpatialPacket::InputLeave { edge, normalized_y } => {
                // El equipo vecino devolvió el control del puntero.
                self.spatial.uc_capturing = None;
                let bounds = self.spatial_desktop_bounds();
                let target_x = match edge.opposite() {
                    SpatialEdge::Left => bounds.loc.x + 4.0,
                    SpatialEdge::Right => bounds.loc.x + bounds.size.w - 4.0,
                };
                let target_y = bounds.loc.y + normalized_y.clamp(0.0, 1.0) * bounds.size.h;
                self.inject_spatial_pointer_motion(Point::from((target_x, target_y)));
            }
            SpatialPacket::PointerMotion {
                dx,
                dy,
                abs_x,
                abs_y,
                is_absolute,
                ..
            } => {
                if is_absolute {
                    if let Some(target_pt) = self.map_remote_abs_to_logical(role, session_id, abs_x, abs_y) {
                        self.inject_spatial_pointer_motion(target_pt);
                    }
                } else if role == SpatialRole::UniversalControl {
                    let bounds = self.spatial_desktop_bounds();
                    let cur = self
                        .seat
                        .get_pointer()
                        .map(|p| p.current_location())
                        .unwrap_or(bounds.loc);
                    let next_x = cur.x + dx;
                    let next_y = (cur.y + dy).clamp(bounds.loc.y, bounds.loc.y + bounds.size.h - 1.0);

                    // Si el puntero vuelve a empujar el borde por el que entró, devolver el control al emisor.
                    let mut should_leave = None;
                    if let Some(ref mut rec) = self.spatial.uc_receiving {
                        let hitting_return = match rec.entry_edge {
                            SpatialEdge::Left => next_x <= bounds.loc.x + 0.5 && dx < 0.0,
                            SpatialEdge::Right => {
                                next_x >= bounds.loc.x + bounds.size.w - 1.5 && dx > 0.0
                            }
                        };
                        if hitting_return {
                            rec.return_push_accum += dx.abs();
                            if rec.return_push_accum >= EDGE_RETURN_THRESHOLD_PX {
                                let norm_y =
                                    ((next_y - bounds.loc.y) / bounds.size.h.max(1.0)).clamp(0.0, 1.0);
                                should_leave = Some((rec.session_id.clone(), rec.entry_edge, norm_y));
                            }
                        } else {
                            rec.return_push_accum = 0.0;
                        }
                    }
                    if let Some((sid, entry_edge, norm_y)) = should_leave {
                        self.spatial.uc_receiving = None;
                        if let Some(tun) = self.spatial.tunnels.get(&sid) {
                            let _ = tun.tx.try_send(SpatialPacket::InputLeave {
                                edge: entry_edge,
                                normalized_y: norm_y,
                            });
                        }
                        return;
                    }
                    let clamped_x = next_x.clamp(bounds.loc.x, bounds.loc.x + bounds.size.w - 1.0);
                    self.inject_spatial_pointer_motion(Point::from((clamped_x, next_y)));
                }
            }
            SpatialPacket::PointerButton {
                button, pressed, ..
            } => {
                if role == SpatialRole::RemoteWindow && pressed {
                    if let Some(wid) = self
                        .spatial
                        .remote_window
                        .as_ref()
                        .filter(|r| r.session_id == session_id)
                        .map(|r| r.window_id)
                    {
                        self.switch_to_window(wid);
                    }
                }
                self.inject_spatial_pointer_button(button, pressed);
            }
            SpatialPacket::PointerAxis {
                dx,
                dy,
                discrete_x,
                discrete_y,
                ..
            } => {
                self.inject_spatial_pointer_axis(dx, dy, discrete_x, discrete_y);
            }
            SpatialPacket::KeyEvent {
                keycode,
                pressed,
                is_evdev,
                ..
            } => {
                if role == SpatialRole::RemoteWindow && pressed {
                    if let Some(wid) = self
                        .spatial
                        .remote_window
                        .as_ref()
                        .filter(|r| r.session_id == session_id)
                        .map(|r| r.window_id)
                    {
                        self.switch_to_window(wid);
                    }
                }
                let xkb_code = if is_evdev { keycode.saturating_add(8) } else { keycode };
                self.inject_spatial_key(xkb_code, pressed);
            }
            SpatialPacket::ResizeRequest {
                session_id: req_sid,
                width,
                height,
                ..
            } => {
                if role == SpatialRole::RemoteWindow {
                    if let Some(wid) = self
                        .spatial
                        .remote_window
                        .as_ref()
                        .filter(|r| r.session_id == req_sid || r.session_id == session_id)
                        .map(|r| r.window_id)
                    {
                        self.resize_remote_window_by_id(wid, width as i32, height as i32);
                    }
                }
            }
            SpatialPacket::CloseSession { .. } => {
                if role == SpatialRole::VirtualDisplay {
                    self.destroy_virtual_display();
                } else if role == SpatialRole::RemoteWindow {
                    self.stop_remote_window_stream(session_id);
                } else if role == SpatialRole::UniversalControl {
                    self.spatial.uc_capturing = None;
                    self.spatial.uc_receiving = None;
                }
            }
            _ => {}
        }
    }

    fn map_remote_abs_to_logical(
        &self,
        role: SpatialRole,
        session_id: &str,
        abs_x: f64,
        abs_y: f64,
    ) -> Option<Point<f64, Logical>> {
        match role {
            SpatialRole::VirtualDisplay => {
                let vd = self
                    .spatial
                    .virtual_display
                    .as_ref()
                    .filter(|v| v.session_id == session_id)?;
                let geo = self.space.output_geometry(&vd.output)?;
                Some(Point::from((
                    geo.loc.x as f64 + abs_x / vd.scale,
                    geo.loc.y as f64 + abs_y / vd.scale,
                )))
            }
            SpatialRole::RemoteWindow => {
                let rw = self
                    .spatial
                    .remote_window
                    .as_ref()
                    .filter(|r| r.session_id == session_id)?;
                let win = self.window_by_id(rw.window_id)?;
                let geo = self.space.element_geometry(&win)?;
                Some(Point::from((
                    geo.loc.x as f64 + abs_x,
                    geo.loc.y as f64 + abs_y,
                )))
            }
            SpatialRole::UniversalControl => None,
        }
    }

    fn resize_remote_window_by_id(&mut self, window_id: u64, width: i32, height: i32) {
        let Some(win) = self.window_by_id(window_id) else {
            return;
        };
        let target_size = Size::<i32, Logical>::from((width.max(320), height.max(240)));
        if let Some(toplevel) = win.toplevel() {
            toplevel.with_pending_state(|st| {
                st.size = Some(target_size);
            });
            toplevel.send_configure();
        } else if let Some(x11) = win.x11_surface() {
            let loc = self.space.element_location(&win).unwrap_or_default();
            let _ = x11.configure(Some(Rectangle::new(loc, target_size)));
        }
    }

    fn inject_spatial_pointer_motion(&mut self, point: Point<f64, Logical>) {
        self.note_user_activity();
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let utime = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros() as u64)
            .unwrap_or(0);
        let time = (utime / 1000) as u32;
        if self.is_session_locked() { return; }
        let Some(motion) = self.absolute_motion(&pointer, point, utime) else { return; };
        self.last_pointer_location = Some(point);
        let under = self.window_under(point).and_then(|(w, loc)| {
            w.surface_under(point - loc.to_f64(), smithay::desktop::WindowSurfaceType::ALL)
                .map(|(s, sloc)| (s, (sloc + loc).to_f64()))
        });
        let serial = SERIAL_COUNTER.next_serial();
        pointer.motion(
            self,
            under.clone(),
            &MotionEvent {
                location: point,
                serial,
                time,
            },
        );
        pointer.relative_motion(self, under, &motion);
        self.pointer_focus_changed();
        pointer.frame(self);
    }

    fn inject_spatial_pointer_button(&mut self, button: u32, pressed: bool) {
        self.note_user_activity();
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let point = pointer.current_location();
        if pressed {
            if let Some((win, _)) = self.window_under(point) {
                let win = win.clone();
                if let Some(surf) = win.wl_surface() {
                    let serial = SERIAL_COUNTER.next_serial();
                    self.space.raise_element(&win, true);
                    self.set_keyboard_focus_with_sync(Some(surf.into_owned()), serial);
                }
            }
        }
        let serial = SERIAL_COUNTER.next_serial();
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u32)
            .unwrap_or(0);
        pointer.button(
            self,
            &ButtonEvent {
                button,
                state: if pressed {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                },
                serial,
                time,
            },
        );
        pointer.frame(self);
    }

    fn inject_spatial_pointer_axis(
        &mut self,
        dx: f64,
        dy: f64,
        discrete_x: i32,
        discrete_y: i32,
    ) {
        self.note_user_activity();
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u32)
            .unwrap_or(0);
        let mut frame = AxisFrame::new(time).source(AxisSource::Wheel);
        if dx.abs() > 0.001 || discrete_x != 0 {
            frame = frame.value(Axis::Horizontal, dx).v120(Axis::Horizontal, discrete_x * 120);
        }
        if dy.abs() > 0.001 || discrete_y != 0 {
            frame = frame.value(Axis::Vertical, dy).v120(Axis::Vertical, discrete_y * 120);
        }
        pointer.axis(self, frame);
        pointer.frame(self);
    }

    fn inject_spatial_key(&mut self, xkb_keycode: u32, pressed: bool) {
        self.note_user_activity();
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u32)
            .unwrap_or(0);
        let key_state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        crate::shortcuts::dispatch_keyboard_input(
            self,
            &keyboard,
            Keycode::new(xkb_keycode),
            key_state,
            serial,
            time,
            |_| {},
            |_| {},
        );
    }

    /// Ejecuta las capturas GPU offscreen de Pantalla Externa Virtual y Ventana Remota Individual
    /// si venció su temporizador `1/fps`. Nunca bloquea si el hilo codificador JPEG está ocupado.
    pub fn tick_spatial_captures(
        &mut self,
        renderer: &mut GlesRenderer,
        squircle_shader: Option<&crate::window_corners::WindowSquircleShader>,
        is_dark_theme: bool,
    ) {
        if self.is_session_locked() {
            return;
        }
        let now = Instant::now();

        // 1. Pantalla Externa Virtual
        let vd_job = self.spatial.virtual_display.as_mut().and_then(|vd| {
            let interval = Duration::from_millis((1000 / vd.fps.max(5)) as u64);
            if now.duration_since(vd.last_frame_at) < interval {
                return None;
            }
            vd.last_frame_at = now;
            vd.frame_seq = vd.frame_seq.wrapping_add(1);
            Some((
                vd.session_id.clone(),
                vd.output.clone(),
                vd.width,
                vd.height,
                vd.scale,
                vd.jpeg_quality,
                vd.frame_seq,
            ))
        });

        if let Some((sid, out, w, h, scale, quality, seq)) = vd_job {
            let out_geo = self.space.output_geometry(&out).unwrap_or_default();
            let windows: Vec<(smithay::desktop::Window, Point<i32, Logical>)> = self
                .space
                .elements_for_output(&out)
                .filter_map(|win| {
                    let loc = self.space.element_location(win)?;
                    Some((win.clone(), loc))
                })
                .collect();
            let cursor_local_px = self.seat.get_pointer().and_then(|p| {
                let loc = p.current_location();
                if out_geo.to_f64().contains(loc) {
                    Some((
                        ((loc.x - out_geo.loc.x as f64) * scale).round() as i32,
                        ((loc.y - out_geo.loc.y as f64) * scale).round() as i32,
                    ))
                } else {
                    None
                }
            });
            if let Ok((rw, rh, rgba)) = crate::capture::render_virtual_output_rgba(
                renderer,
                &mut self.ssd,
                squircle_shader,
                out_geo.loc,
                Size::from((w as i32, h as i32)),
                scale,
                &windows,
                cursor_local_px,
                is_dark_theme,
            ) {
                let _ = self.spatial.encoder_tx.try_send(RawFrameJob {
                    session_id: sid,
                    width: rw,
                    height: rh,
                    seq,
                    quality,
                    rgba,
                });
            }
        }

        // 2. Ventana Remota Individual
        let rw_job = self.spatial.remote_window.as_mut().and_then(|rw| {
            let interval = Duration::from_millis((1000 / rw.fps.max(5)) as u64);
            if now.duration_since(rw.last_frame_at) < interval {
                return None;
            }
            rw.last_frame_at = now;
            rw.frame_seq = rw.frame_seq.wrapping_add(1);
            Some((
                rw.session_id.clone(),
                rw.window_id,
                rw.jpeg_quality,
                rw.frame_seq,
                rw.last_title.clone(),
                rw.last_size,
            ))
        });

        if let Some((sid, wid, quality, seq, prev_title, prev_size)) = rw_job {
            let Some(win) = self.window_by_id(wid) else {
                self.stop_remote_window_stream(&sid);
                return;
            };
            let win_loc = self.space.element_location(&win).unwrap_or_default();
            let bbox = win.bbox();
            let cur_size = (bbox.size.w.max(1) as u32, bbox.size.h.max(1) as u32);
            let cur_title = win
                .toplevel()
                .and_then(|t| {
                    smithay::wayland::compositor::with_states(t.wl_surface(), |states| {
                        states
                            .data_map
                            .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>()
                            .and_then(|d| d.lock().ok().and_then(|g| g.title.clone()))
                    })
                })
                .or_else(|| win.x11_surface().map(|x| x.title()))
                .unwrap_or_else(|| "Ventana remota".to_string());

            if cur_title != prev_title || cur_size != prev_size {
                if let Some(ref mut rw) = self.spatial.remote_window {
                    rw.last_title = cur_title.clone();
                    rw.last_size = cur_size;
                }
                if let Some(tun) = self.spatial.tunnels.get(&sid) {
                    let _ = tun.tx.try_send(SpatialPacket::WindowMeta {
                        session_id: sid.clone(),
                        title: cur_title,
                        app_id: String::new(),
                        width: cur_size.0,
                        height: cur_size.1,
                    });
                }
            }

            let screen_size = Size::<i32, Physical>::from((
                (bbox.size.w + 256).max(640),
                (bbox.size.h + 256).max(480),
            ));
            if let Ok((cw, ch, rgba)) = crate::capture::capture_isolated_window_rgba(
                renderer,
                &mut self.ssd,
                squircle_shader,
                &win,
                win_loc,
                win_loc,
                screen_size,
                1.0,
                None,
                is_dark_theme,
            ) {
                let _ = self.spatial.encoder_tx.try_send(RawFrameJob {
                    session_id: sid,
                    width: cw,
                    height: ch,
                    seq,
                    quality,
                    rgba,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn universal_control_edge_crossing_and_ctrl_alt_esc_release() {
        let mut eng = SpatialCompositorEngine::new();
        eng.configure_universal_control(true, true, Some("FP_LEFT".into()), Some("FP_RIGHT".into()));
        let bounds = Rectangle::new((0.0, 0.0).into(), (1920.0, 1080.0).into());

        // Empuje menor al umbral no activa aún la captura.
        assert!(eng
            .handle_local_pointer_motion(10.0, 0.0, (1920.0, 540.0).into(), bounds, false)
            .is_none());
        assert!(!eng.is_capturing_universal_control());

        // Al superar los 18 px de empuje, dispara el evento de borde derecho.
        let trigger = eng
            .handle_local_pointer_motion(10.0, 0.0, (1920.0, 540.0).into(), bounds, false)
            .expect("debe disparar UniversalControlEdgeTriggered");
        match trigger {
            IpcMessage::UniversalControlEdgeTriggered {
                edge,
                target_fingerprint,
                normalized_y,
            } => {
                assert_eq!(edge, SpatialEdge::Right);
                assert_eq!(target_fingerprint, "FP_RIGHT");
                assert!((normalized_y - 0.5).abs() < 0.01);
            }
            _ => panic!("mensaje inesperado"),
        }
        // Hasta que hay un túnel, el teclado y el ratón siguen en este equipo.
        assert!(!eng.is_capturing_universal_control());
        eng.universal_control_connected("uc-1".into());
        assert!(eng.is_capturing_universal_control());

        // Mientras captura, las teclas normales se consumen y Ctrl+Alt+Esc libera localmente.
        assert!(eng.handle_local_key(XKB_KEY_LCTRL, true));
        assert!(eng.handle_local_key(XKB_KEY_LALT, true));
        assert!(eng.is_capturing_universal_control());
        assert!(eng.handle_local_key(XKB_KEY_ESC, true));
        assert!(!eng.is_capturing_universal_control());
    }

    const RIGHT_EDGE: (f64, f64) = (1920.0, 540.0);

    fn engine() -> SpatialCompositorEngine {
        let mut eng = SpatialCompositorEngine::new();
        eng.configure_universal_control(true, true, None, Some("FP_RIGHT".into()));
        eng
    }

    fn push(eng: &mut SpatialCompositorEngine, dx: f64, at: (f64, f64)) -> Option<IpcMessage> {
        let bounds = Rectangle::new((0.0, 0.0).into(), (1920.0, 1080.0).into());
        eng.handle_local_pointer_motion(dx, 0.0, at.into(), bounds, false)
    }

    #[test]
    fn edges_do_nothing_until_link_turns_them_on() {
        let mut eng = SpatialCompositorEngine::new();
        assert!(push(&mut eng, 500.0, RIGHT_EDGE).is_none());
        assert!(eng.uc_pending.is_none());
    }

    #[test]
    fn nothing_is_withheld_while_nobody_answers() {
        let mut eng = engine();
        assert!(push(&mut eng, 40.0, RIGHT_EDGE).is_some());
        assert!(push(&mut eng, 40.0, RIGHT_EDGE).is_none(), "un solo aviso por intento");
        assert!(!eng.is_capturing_universal_control());
        assert!(!eng.handle_local_pointer_button(0x110, true));
        assert!(!eng.handle_local_pointer_button(0x110, false));
        assert!(!eng.handle_local_pointer_axis(0.0, 10.0, 0, 1));
        assert!(!eng.handle_local_key(38, true));

        eng.expire_pending_universal_control(Instant::now() + UC_ANSWER_LIMIT);
        assert!(eng.uc_pending.is_none());
        // Un túnel que llega tarde ya no se lleva el teclado.
        eng.universal_control_connected("uc-tarde".into());
        assert!(!eng.is_capturing_universal_control());
    }

    #[test]
    fn a_failed_attempt_is_not_repeated_at_once() {
        let mut eng = engine();
        assert!(push(&mut eng, 40.0, RIGHT_EDGE).is_some());
        eng.release_universal_control_capture(false);
        assert!(push(&mut eng, 40.0, RIGHT_EDGE).is_none());
        eng.uc_retry_after = Some(Instant::now());
        assert!(push(&mut eng, 40.0, RIGHT_EDGE).is_some());
    }

    #[test]
    fn moving_away_from_the_edge_gives_up() {
        let mut eng = engine();
        assert!(push(&mut eng, 40.0, RIGHT_EDGE).is_some());
        assert!(push(&mut eng, -10.0, (1910.0, 540.0)).is_none());
        assert!(matches!(
            push(&mut eng, -90.0, (1820.0, 540.0)),
            Some(IpcMessage::UniversalControlReleased)
        ));
        eng.universal_control_connected("uc-1".into());
        assert!(!eng.is_capturing_universal_control());
    }

    #[test]
    fn what_was_pressed_here_is_released_here() {
        let mut eng = engine();
        // Arrastrar una ventana hasta el borde no cruza al otro equipo.
        assert!(!eng.handle_local_pointer_button(0x110, true));
        assert!(push(&mut eng, 40.0, RIGHT_EDGE).is_none());
        assert!(!eng.handle_local_pointer_button(0x110, false));

        assert!(push(&mut eng, 40.0, RIGHT_EDGE).is_some());
        assert!(!eng.handle_local_key(XKB_KEY_LCTRL, true));
        assert!(!eng.handle_local_pointer_button(0x110, true));
        eng.universal_control_connected("uc-1".into());
        assert!(!eng.handle_local_key(XKB_KEY_LCTRL, false));
        assert!(!eng.handle_local_pointer_button(0x110, false));
        assert!(eng.handle_local_key(38, true));
        assert!(eng.handle_local_pointer_button(0x110, true));
    }

    #[test]
    fn jpeg_encoder_produces_valid_soi_eoi_payload() {
        let rgba = vec![180u8; 32 * 32 * 4];
        let jpeg = encode_rgba_to_jpeg(32, 32, &rgba, 80).expect("codificación JPEG debe funcionar");
        assert!(jpeg.len() > 20);
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]); // SOI
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xFF, 0xD9]); // EOI
    }
}

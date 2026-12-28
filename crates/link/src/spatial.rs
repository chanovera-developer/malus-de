//! Orquestación de **Continuidad Espacial** en `malus-de-link` (ADR 0025):
//! - Control Universal (túnel mTLS bidireccional de teclado y ratón entre compositores)
//! - Pantalla Externa Virtual (output virtual del compositor -> túnel mTLS -> `malus-de-spatial-viewer`)
//! - Ventana Remota Individual (superficie de ventana aislada -> túnel mTLS -> `malus-de-spatial-viewer`)
//!
//! Todos los túneles entrantes y salientes exigen TLS mutuo contra `my_devices.json`.

use crate::localsend::{LinkStream, LocalSendEngine};
use malus_de_common::ipc::{IpcClient, IpcMessage};
use malus_de_common::spatial::{
    bind_private_spatial_socket, connect_verified_spatial_socket, read_spatial_packet,
    spatial_data_socket_path, verify_peer_same_uid, write_spatial_packet, SpatialConfig,
    SpatialEdge, SpatialPacket, SpatialRole, SpatialStatusSnapshot, MAX_SPATIAL_HEIGHT,
    MAX_SPATIAL_WIDTH, MIN_SPATIAL_HEIGHT, MIN_SPATIAL_WIDTH,
};
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::{info, warn};

static NEXT_SPATIAL_ID: AtomicU64 = AtomicU64::new(1);

fn gen_session_id(prefix: &str) -> String {
    let n = NEXT_SPATIAL_ID.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{}-{n}", std::process::id())
}

struct ActiveSessionHandle {
    session_id: String,
    peer_fp: String,
    stop_flag: Arc<AtomicBool>,
    size: Option<(u32, u32)>,
    window_id: Option<u64>,
    title: Option<String>,
}

struct SpatialInner {
    config: SpatialConfig,
    session_locked: bool,
    active_virtual_display: Option<ActiveSessionHandle>,
    active_remote_window: Option<ActiveSessionHandle>,
    active_universal_control: Option<ActiveSessionHandle>,
    /// Cambia con cada intento y al desistir: así un túnel que llega tarde sabe que ya no vale.
    universal_control_attempt: u64,
}

/// Gestor central de Continuidad Espacial dentro de `malus-de-link`.
pub struct SpatialManager {
    inner: Mutex<SpatialInner>,
    localsend: Arc<LocalSendEngine>,
}

impl SpatialManager {
    pub fn new(localsend: Arc<LocalSendEngine>) -> Arc<Self> {
        let cfg = SpatialConfig::load();
        Arc::new(Self {
            inner: Mutex::new(SpatialInner {
                config: cfg,
                session_locked: false,
                active_virtual_display: None,
                active_remote_window: None,
                active_universal_control: None,
                universal_control_attempt: 0,
            }),
            localsend,
        })
    }

    /// Envía la configuración de Control Universal vigente al compositor local.
    pub fn push_universal_control_config_to_compositor(&self) {
        let cfg = self.inner.lock().unwrap().config.clone();
        let _ = IpcClient::send_command(IpcMessage::ConfigureUniversalControl {
            enabled: cfg.universal_control_enabled,
            push_through_edge: cfg.push_through_edge,
            left_edge_device: cfg.left_edge_device,
            right_edge_device: cfg.right_edge_device,
        });
    }

    /// Quita los bordes de Control Universal: al cerrarse este programa no queda quien los atienda.
    pub fn disable_universal_control_in_compositor(&self) {
        let _ = IpcClient::send_command(IpcMessage::ConfigureUniversalControl {
            enabled: false,
            push_through_edge: true,
            left_edge_device: None,
            right_edge_device: None,
        });
    }

    /// Si hay una pantalla, una ventana o el teclado compartidos con otro equipo.
    pub fn is_active(&self) -> bool {
        let st = self.inner.lock().unwrap();
        st.active_virtual_display.is_some()
            || st.active_remote_window.is_some()
            || st.active_universal_control.is_some()
    }

    pub fn status_snapshot(&self) -> SpatialStatusSnapshot {
        let st = self.inner.lock().unwrap();
        SpatialStatusSnapshot {
            universal_control_enabled: st.config.universal_control_enabled,
            push_through_edge: st.config.push_through_edge,
            left_edge_device: st.config.left_edge_device.clone(),
            right_edge_device: st.config.right_edge_device.clone(),
            active_virtual_display_peer: st
                .active_virtual_display
                .as_ref()
                .map(|s| s.peer_fp.clone()),
            active_virtual_display_session: st
                .active_virtual_display
                .as_ref()
                .map(|s| s.session_id.clone()),
            active_virtual_display_size: st
                .active_virtual_display
                .as_ref()
                .and_then(|s| s.size),
            active_remote_window_peer: st
                .active_remote_window
                .as_ref()
                .map(|s| s.peer_fp.clone()),
            active_remote_window_session: st
                .active_remote_window
                .as_ref()
                .map(|s| s.session_id.clone()),
            active_remote_window_id: st
                .active_remote_window
                .as_ref()
                .and_then(|s| s.window_id),
            active_remote_window_title: st
                .active_remote_window
                .as_ref()
                .and_then(|s| s.title.clone()),
        }
    }

    pub fn set_universal_control_config(
        &self,
        enabled: bool,
        push_through_edge: bool,
        auto_reconnect: bool,
        left_edge_device: String,
        right_edge_device: String,
    ) -> bool {
        {
            let mut st = self.inner.lock().unwrap();
            st.config.universal_control_enabled = enabled;
            st.config.push_through_edge = push_through_edge;
            st.config.auto_reconnect = auto_reconnect;
            st.config.left_edge_device = (!left_edge_device.trim().is_empty())
                .then(|| left_edge_device.trim().to_string());
            st.config.right_edge_device = (!right_edge_device.trim().is_empty())
                .then(|| right_edge_device.trim().to_string());
            if let Err(err) = st.config.save() {
                warn!("⚠️ [Spatial] No se pudo guardar spatial-continuity.toml: {}", err);
            }
            if !enabled {
                if let Some(uc) = st.active_universal_control.take() {
                    uc.stop_flag.store(true, Ordering::SeqCst);
                }
            }
        }
        self.push_universal_control_config_to_compositor();
        true
    }

    pub fn set_session_locked(&self, locked: bool) {
        let mut st = self.inner.lock().unwrap();
        st.session_locked = locked;
        if locked {
            if let Some(uc) = st.active_universal_control.take() {
                uc.stop_flag.store(true, Ordering::SeqCst);
            }
            if let Some(vd) = st.active_virtual_display.take() {
                vd.stop_flag.store(true, Ordering::SeqCst);
                let _ = IpcClient::send_command(IpcMessage::DestroyVirtualDisplay);
            }
            if let Some(rw) = st.active_remote_window.take() {
                rw.stop_flag.store(true, Ordering::SeqCst);
                let _ = IpcClient::send_command(IpcMessage::StopRemoteWindowStream {
                    session_id: rw.session_id,
                });
            }
        }
    }

    /// Llamado cuando el compositor notifica que el puntero cruzó un borde configurado para
    /// Control Universal hacia `target_fp`.
    pub fn trigger_universal_control_edge(
        self: &Arc<Self>,
        edge: SpatialEdge,
        target_fp: String,
        normalized_y: f64,
    ) {
        let attempt = {
            let mut st = self.inner.lock().unwrap();
            if !st.config.universal_control_enabled || st.session_locked {
                None
            } else {
                st.universal_control_attempt += 1;
                Some(st.universal_control_attempt)
            }
        };
        let mgr = Arc::clone(self);
        std::thread::spawn(move || {
            // El compositor espera siempre una respuesta, también si no se va a conectar.
            let Some(attempt) = attempt else {
                let _ = IpcClient::send_command(IpcMessage::UniversalControlReleased);
                return;
            };
            if let Err(err) =
                mgr.start_universal_control_tunnel(edge, &target_fp, normalized_y, attempt)
            {
                warn!("⚠️ [Spatial] Control Universal falló hacia '{}': {}", target_fp, err);
                // Si ya hay otro intento, contesta ese.
                if mgr.inner.lock().unwrap().universal_control_attempt == attempt {
                    let _ = IpcClient::send_command(IpcMessage::UniversalControlReleased);
                }
            }
        });
    }

    pub fn release_universal_control(&self) {
        let mut st = self.inner.lock().unwrap();
        st.universal_control_attempt += 1;
        if let Some(uc) = st.active_universal_control.take() {
            uc.stop_flag.store(true, Ordering::SeqCst);
        }
    }

    fn start_universal_control_tunnel(
        self: &Arc<Self>,
        edge: SpatialEdge,
        target_fp: &str,
        normalized_y: f64,
        attempt: u64,
    ) -> Result<(), String> {
        let given_up = || {
            let current = self.inner.lock().unwrap().universal_control_attempt;
            (current != attempt).then(|| "se desistió antes de conectar".to_string())
        };
        let (peer_fp, mut remote_stream) = self.localsend.open_spatial_tunnel(target_fp)?;
        let session_id = gen_session_id("uc");
        let hello = SpatialPacket::Hello {
            role: SpatialRole::UniversalControl,
            session_id: session_id.clone(),
            device_alias: self.localsend.our_alias(),
            width: 0,
            height: 0,
            scale: 1.0,
            fps: 0,
            window_id: None,
            title: String::new(),
            app_id: String::new(),
        };
        write_spatial_packet(&mut remote_stream, &hello)
            .map_err(|e| format!("Error enviando Hello de Control Universal: {}", e))?;
        let ack = read_spatial_packet(&mut remote_stream)
            .map_err(|e| format!("Error leyendo Ack de Control Universal: {}", e))?;
        match ack {
            SpatialPacket::Ack { accepted: true, .. } => {}
            SpatialPacket::Ack { reason, .. } => {
                return Err(format!("El equipo remoto rechazó Control Universal: {}", reason));
            }
            _ => return Err("Respuesta inesperada en handshake Control Universal".to_string()),
        }

        if let Some(reason) = given_up() {
            return Err(reason);
        }

        // Enviar entrada inicial del puntero al equipo remoto.
        let enter_pkt = SpatialPacket::InputEnter {
            edge,
            normalized_y: normalized_y.clamp(0.0, 1.0),
        };
        write_spatial_packet(&mut remote_stream, &enter_pkt)
            .map_err(|e| format!("Error enviando InputEnter: {}", e))?;

        // Conectar al socket binario local del compositor (`malus-spatial.sock`) para recibir los
        // eventos de teclado/puntero capturados localmente y devolver InputLeave.
        let mut comp_stream = connect_verified_spatial_socket(&spatial_data_socket_path())
            .map_err(|e| format!("No se pudo conectar a malus-spatial.sock: {}", e))?;
        write_spatial_packet(&mut comp_stream, &hello)
            .map_err(|e| format!("Error registrando túnel Control Universal en compositor: {}", e))?;

        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut st = self.inner.lock().unwrap();
            if let Some(prev) = st.active_universal_control.replace(ActiveSessionHandle {
                session_id: session_id.clone(),
                peer_fp: peer_fp.clone(),
                stop_flag: Arc::clone(&stop),
                size: None,
                window_id: None,
                title: None,
            }) {
                prev.stop_flag.store(true, Ordering::SeqCst);
            }
        }

        info!(
            "🖱️ [Spatial] Control Universal activo hacia '{}' (borde {:?})",
            peer_fp, edge
        );
        let mgr_done = Arc::clone(self);
        let sid_done = session_id.clone();
        bridge_remote_and_local(
            remote_stream,
            Vec::new(),
            comp_stream,
            stop,
            move || {
                let mut st = mgr_done.inner.lock().unwrap();
                if st
                    .active_universal_control
                    .as_ref()
                    .is_some_and(|s| s.session_id == sid_done)
                {
                    st.active_universal_control = None;
                }
            },
        )?;
        Ok(())
    }

    /// Inicia una Pantalla Externa Virtual (`VIRTUAL-GRAFT-1`) extendida hacia otro equipo de «Mis equipos».
    pub fn start_virtual_display(
        self: &Arc<Self>,
        target: &str,
        width: u32,
        height: u32,
        fps: u32,
        side: SpatialEdge,
    ) -> Result<String, String> {
        let width = width.clamp(MIN_SPATIAL_WIDTH, MAX_SPATIAL_WIDTH);
        let height = height.clamp(MIN_SPATIAL_HEIGHT, MAX_SPATIAL_HEIGHT);
        let fps = fps.clamp(5, 60);
        let jpeg_quality = self.inner.lock().unwrap().config.jpeg_quality;

        // Cerrar pantalla virtual anterior si existía.
        self.stop_virtual_display();

        let (peer_fp, mut remote_stream) = self.localsend.open_spatial_tunnel(target)?;
        let session_id = gen_session_id("vdisp");
        let our_alias = self.localsend.our_alias();
        let hello = SpatialPacket::Hello {
            role: SpatialRole::VirtualDisplay,
            session_id: session_id.clone(),
            device_alias: our_alias.clone(),
            width,
            height,
            scale: 1.0,
            fps,
            window_id: None,
            title: format!("Pantalla de {our_alias}"),
            app_id: String::new(),
        };
        write_spatial_packet(&mut remote_stream, &hello)
            .map_err(|e| format!("Error enviando Hello de Pantalla Virtual: {}", e))?;
        let ack = read_spatial_packet(&mut remote_stream)
            .map_err(|e| format!("Error leyendo Ack de Pantalla Virtual: {}", e))?;
        let (actual_w, actual_h) = match ack {
            SpatialPacket::Ack {
                accepted: true,
                actual_width,
                actual_height,
                ..
            } => (
                if actual_width >= MIN_SPATIAL_WIDTH {
                    actual_width
                } else {
                    width
                },
                if actual_height >= MIN_SPATIAL_HEIGHT {
                    actual_height
                } else {
                    height
                },
            ),
            SpatialPacket::Ack { reason, .. } => {
                return Err(format!(
                    "El equipo remoto rechazó Pantalla Externa Virtual: {}",
                    reason
                ));
            }
            _ => return Err("Respuesta inesperada en handshake Pantalla Virtual".to_string()),
        };

        // Conectar primero el canal binario de datos con el compositor y luego pedirle crear el output virtual.
        let mut comp_stream = connect_verified_spatial_socket(&spatial_data_socket_path())
            .map_err(|e| format!("No se pudo conectar a malus-spatial.sock: {}", e))?;
        let comp_hello = SpatialPacket::Hello {
            role: SpatialRole::VirtualDisplay,
            session_id: session_id.clone(),
            device_alias: our_alias,
            width: actual_w,
            height: actual_h,
            scale: 1.0,
            fps,
            window_id: None,
            title: String::new(),
            app_id: String::new(),
        };
        write_spatial_packet(&mut comp_stream, &comp_hello)
            .map_err(|e| format!("Error registrando Pantalla Virtual en compositor: {}", e))?;

        IpcClient::send_command(IpcMessage::CreateVirtualDisplay {
            session_id: session_id.clone(),
            target_fingerprint: peer_fp.clone(),
            width: actual_w,
            height: actual_h,
            scale: 1.0,
            fps,
            side,
            jpeg_quality,
        })
        .map_err(|e| format!("No se pudo crear output virtual en el compositor: {}", e))?;

        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut st = self.inner.lock().unwrap();
            st.active_virtual_display = Some(ActiveSessionHandle {
                session_id: session_id.clone(),
                peer_fp: peer_fp.clone(),
                stop_flag: Arc::clone(&stop),
                size: Some((actual_w, actual_h)),
                window_id: None,
                title: None,
            });
        }

        let mgr_done = Arc::clone(self);
        let sid_done = session_id.clone();
        std::thread::spawn(move || {
            let _ = bridge_remote_and_local(
                remote_stream,
                Vec::new(),
                comp_stream,
                stop,
                move || {
                    let mut st = mgr_done.inner.lock().unwrap();
                    if st
                        .active_virtual_display
                        .as_ref()
                        .is_some_and(|s| s.session_id == sid_done)
                    {
                        st.active_virtual_display = None;
                        let _ = IpcClient::send_command(IpcMessage::DestroyVirtualDisplay);
                    }
                },
            );
        });

        info!(
            "🖥️ [Spatial] Pantalla Externa Virtual {}x{}@{}fps extendida hacia '{}'",
            actual_w, actual_h, fps, peer_fp
        );
        Ok(session_id)
    }

    pub fn stop_virtual_display(&self) -> bool {
        let had = {
            let mut st = self.inner.lock().unwrap();
            if let Some(vd) = st.active_virtual_display.take() {
                vd.stop_flag.store(true, Ordering::SeqCst);
                true
            } else {
                false
            }
        };
        let _ = IpcClient::send_command(IpcMessage::DestroyVirtualDisplay);
        had
    }

    /// Inicia el streaming de una Ventana Remota Individual hacia otro equipo de «Mis equipos».
    pub fn start_remote_window(
        self: &Arc<Self>,
        target: &str,
        window_id: Option<u64>,
        fps: u32,
    ) -> Result<String, String> {
        let fps = fps.clamp(5, 60);
        let jpeg_quality = self.inner.lock().unwrap().config.jpeg_quality;
        self.stop_remote_window();

        let (peer_fp, mut remote_stream) = self.localsend.open_spatial_tunnel(target)?;
        let session_id = gen_session_id("rwin");
        let our_alias = self.localsend.our_alias();
        let hello = SpatialPacket::Hello {
            role: SpatialRole::RemoteWindow,
            session_id: session_id.clone(),
            device_alias: our_alias.clone(),
            width: 1280,
            height: 800,
            scale: 1.0,
            fps,
            window_id,
            title: format!("Ventana remota — {our_alias}"),
            app_id: String::new(),
        };
        write_spatial_packet(&mut remote_stream, &hello)
            .map_err(|e| format!("Error enviando Hello de Ventana Remota: {}", e))?;
        let ack = read_spatial_packet(&mut remote_stream)
            .map_err(|e| format!("Error leyendo Ack de Ventana Remota: {}", e))?;
        match ack {
            SpatialPacket::Ack { accepted: true, .. } => {}
            SpatialPacket::Ack { reason, .. } => {
                return Err(format!(
                    "El equipo remoto rechazó Ventana Remota Individual: {}",
                    reason
                ));
            }
            _ => return Err("Respuesta inesperada en handshake Ventana Remota".to_string()),
        }

        let mut comp_stream = connect_verified_spatial_socket(&spatial_data_socket_path())
            .map_err(|e| format!("No se pudo conectar a malus-spatial.sock: {}", e))?;
        write_spatial_packet(&mut comp_stream, &hello)
            .map_err(|e| format!("Error registrando Ventana Remota en compositor: {}", e))?;

        IpcClient::send_command(IpcMessage::StartRemoteWindowStream {
            session_id: session_id.clone(),
            target_fingerprint: peer_fp.clone(),
            window_id,
            fps,
            jpeg_quality,
        })
        .map_err(|e| format!("No se pudo iniciar stream de ventana en compositor: {}", e))?;

        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut st = self.inner.lock().unwrap();
            st.active_remote_window = Some(ActiveSessionHandle {
                session_id: session_id.clone(),
                peer_fp: peer_fp.clone(),
                stop_flag: Arc::clone(&stop),
                size: None,
                window_id,
                title: None,
            });
        }

        let mgr_done = Arc::clone(self);
        let sid_done = session_id.clone();
        std::thread::spawn(move || {
            let _ = bridge_remote_and_local(
                remote_stream,
                Vec::new(),
                comp_stream,
                stop,
                move || {
                    let mut st = mgr_done.inner.lock().unwrap();
                    if st
                        .active_remote_window
                        .as_ref()
                        .is_some_and(|s| s.session_id == sid_done)
                    {
                        st.active_remote_window = None;
                        let _ = IpcClient::send_command(IpcMessage::StopRemoteWindowStream {
                            session_id: sid_done.clone(),
                        });
                    }
                },
            );
        });

        info!(
            "🪟 [Spatial] Ventana Remota Individual (id={:?}) enviada hacia '{}'",
            window_id, peer_fp
        );
        Ok(session_id)
    }

    pub fn stop_remote_window(&self) -> bool {
        let sid = {
            let mut st = self.inner.lock().unwrap();
            if let Some(rw) = st.active_remote_window.take() {
                rw.stop_flag.store(true, Ordering::SeqCst);
                Some(rw.session_id)
            } else {
                None
            }
        };
        let had = sid.is_some();
        let _ = IpcClient::send_command(IpcMessage::StopRemoteWindowStream {
            session_id: sid.unwrap_or_default(),
        });
        had
    }

    /// Maneja un túnel mTLS entrante `/api/malus/v1/graft/spatial` ya autenticado contra `my_devices.json`.
    pub(crate) fn handle_incoming_tunnel(
        self: &Arc<Self>,
        mut remote_stream: LinkStream,
        leftover: Vec<u8>,
        client_fp: &str,
    ) {
        let mut prefix_reader = io::Cursor::new(leftover).chain(&mut remote_stream);
        let Ok(hello) = read_spatial_packet(&mut prefix_reader) else {
            return;
        };
        let rest_leftover = {
            let cur = prefix_reader.into_inner().0;
            let pos = cur.position() as usize;
            cur.into_inner().get(pos..).unwrap_or(&[]).to_vec()
        };

        let SpatialPacket::Hello {
            role,
            session_id,
            device_alias,
            width,
            height,
            title,
            ..
        } = hello.clone()
        else {
            let _ = write_spatial_packet(
                &mut remote_stream,
                &SpatialPacket::Ack {
                    accepted: false,
                    session_id: String::new(),
                    reason: "Se esperaba Hello".to_string(),
                    actual_width: 0,
                    actual_height: 0,
                },
            );
            return;
        };

        let (locked, uc_enabled) = {
            let st = self.inner.lock().unwrap();
            (st.session_locked, st.config.universal_control_enabled)
        };
        if locked {
            let _ = write_spatial_packet(
                &mut remote_stream,
                &SpatialPacket::Ack {
                    accepted: false,
                    session_id,
                    reason: "Sesión bloqueada".to_string(),
                    actual_width: 0,
                    actual_height: 0,
                },
            );
            return;
        }

        match role {
            SpatialRole::UniversalControl => {
                if !uc_enabled {
                    let _ = write_spatial_packet(
                        &mut remote_stream,
                        &SpatialPacket::Ack {
                            accepted: false,
                            session_id,
                            reason: "Control Universal desactivado en este equipo".to_string(),
                            actual_width: 0,
                            actual_height: 0,
                        },
                    );
                    return;
                }
                let Ok(mut comp_stream) =
                    connect_verified_spatial_socket(&spatial_data_socket_path())
                else {
                    let _ = write_spatial_packet(
                        &mut remote_stream,
                        &SpatialPacket::Ack {
                            accepted: false,
                            session_id,
                            reason: "Compositor no disponible".to_string(),
                            actual_width: 0,
                            actual_height: 0,
                        },
                    );
                    return;
                };
                if write_spatial_packet(&mut comp_stream, &hello).is_err() {
                    return;
                }
                if write_spatial_packet(
                    &mut remote_stream,
                    &SpatialPacket::Ack {
                        accepted: true,
                        session_id: session_id.clone(),
                        reason: String::new(),
                        actual_width: 0,
                        actual_height: 0,
                    },
                )
                .is_err()
                {
                    return;
                }
                info!(
                    "🖱️ [Spatial] Aceptado Control Universal entrante de '{}' ({})",
                    device_alias, client_fp
                );
                let stop = Arc::new(AtomicBool::new(false));
                let _ = bridge_remote_and_local(
                    remote_stream,
                    rest_leftover,
                    comp_stream,
                    stop,
                    || {},
                );
            }
            SpatialRole::VirtualDisplay | SpatialRole::RemoteWindow => {
                let mode = if role == SpatialRole::VirtualDisplay {
                    "display"
                } else {
                    "window"
                };
                let viewer_sock_path = runtime_viewer_socket_path(&session_id);
                let Ok(listener) = bind_private_spatial_socket(&viewer_sock_path) else {
                    let _ = write_spatial_packet(
                        &mut remote_stream,
                        &SpatialPacket::Ack {
                            accepted: false,
                            session_id,
                            reason: "No se pudo crear socket del visor".to_string(),
                            actual_width: 0,
                            actual_height: 0,
                        },
                    );
                    return;
                };
                let _ = listener.set_nonblocking(true);

                let display_title = if !title.trim().is_empty() {
                    title.clone()
                } else if !device_alias.trim().is_empty() {
                    format!("Graft — {device_alias}")
                } else {
                    "Malus DE Graft".to_string()
                };
                let w = width.clamp(MIN_SPATIAL_WIDTH, MAX_SPATIAL_WIDTH);
                let h = height.clamp(MIN_SPATIAL_HEIGHT, MAX_SPATIAL_HEIGHT);

                let viewer_bin = resolve_spatial_viewer_binary();
                let spawn_res = Command::new(&viewer_bin)
                    .args([
                        "--mode",
                        mode,
                        "--socket",
                        &viewer_sock_path.to_string_lossy(),
                        "--session-id",
                        &session_id,
                        "--title",
                        &display_title,
                        "--width",
                        &w.to_string(),
                        "--height",
                        &h.to_string(),
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();

                if let Err(err) = spawn_res {
                    let _ = fs::remove_file(&viewer_sock_path);
                    let _ = write_spatial_packet(
                        &mut remote_stream,
                        &SpatialPacket::Ack {
                            accepted: false,
                            session_id,
                            reason: format!("No se pudo abrir malus-de-spatial-viewer: {}", err),
                            actual_width: 0,
                            actual_height: 0,
                        },
                    );
                    return;
                }

                // Esperar hasta 5 s a que el visor GTK4 conecte al socket privado `0600`.
                let mut viewer_stream = None;
                for _ in 0..100 {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if verify_peer_same_uid(&stream) {
                                let _ = stream.set_nonblocking(false);
                                viewer_stream = Some(stream);
                                break;
                            }
                        }
                        Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        Err(_) => break,
                    }
                }
                let _ = fs::remove_file(&viewer_sock_path);

                let Some(viewer_stream) = viewer_stream else {
                    let _ = write_spatial_packet(
                        &mut remote_stream,
                        &SpatialPacket::Ack {
                            accepted: false,
                            session_id,
                            reason: "El visor local no respondió a tiempo".to_string(),
                            actual_width: 0,
                            actual_height: 0,
                        },
                    );
                    return;
                };

                if write_spatial_packet(
                    &mut remote_stream,
                    &SpatialPacket::Ack {
                        accepted: true,
                        session_id: session_id.clone(),
                        reason: String::new(),
                        actual_width: w,
                        actual_height: h,
                    },
                )
                .is_err()
                {
                    return;
                }

                info!(
                    "🖥️ [Spatial] Visor '{}' abierto para '{}' ({}x{})",
                    mode, device_alias, w, h
                );
                let stop = Arc::new(AtomicBool::new(false));
                let _ = bridge_remote_and_local(
                    remote_stream,
                    rest_leftover,
                    viewer_stream,
                    stop,
                    || {},
                );
            }
        }
    }
}

fn runtime_viewer_socket_path(session_id: &str) -> PathBuf {
    let runtime_dir = spatial_data_socket_path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(std::env::temp_dir);
    let safe_id: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect();
    runtime_dir.join(format!("malus-spatial-view-{safe_id}.sock"))
}

fn resolve_spatial_viewer_binary() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("malus-de-spatial-viewer");
            if sibling.is_file() {
                return sibling;
            }
        }
    }
    PathBuf::from("malus-de-spatial-viewer")
}

/// Puentea paquetes `SpatialPacket` full-duplex entre un túnel remoto (`LinkStream`) y un socket
/// local (`UnixStream`: compositor o visor GTK4). Cuando cualquiera de los dos lados cierra o
/// `stop` pasa a `true`, ambos hilos terminan y se ejecuta `on_close`.
fn bridge_remote_and_local(
    remote: LinkStream,
    remote_leftover: Vec<u8>,
    local: std::os::unix::net::UnixStream,
    stop: Arc<AtomicBool>,
    on_close: impl FnOnce() + Send + 'static,
) -> Result<(), String> {
    let (remote_r, mut remote_w) = remote.split_io().map_err(|e| e.to_string())?;
    let mut local_r = local.try_clone().map_err(|e| e.to_string())?;
    let mut local_w = local;

    let stop_a = Arc::clone(&stop);
    let stop_b = Arc::clone(&stop);

    // Hilo 1: Remoto -> Local
    let t_r2l = std::thread::spawn(move || {
        let mut reader = io::Cursor::new(remote_leftover).chain(remote_r);
        while !stop_a.load(Ordering::Relaxed) {
            match read_spatial_packet(&mut reader) {
                Ok(pkt) => {
                    let is_close = matches!(pkt, SpatialPacket::CloseSession { .. });
                    if write_spatial_packet(&mut local_w, &pkt).is_err() || is_close {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        stop_a.store(true, Ordering::SeqCst);
        let _ = local_w.shutdown(std::net::Shutdown::Both);
    });

    // Hilo 2: Local -> Remoto
    let t_l2r = std::thread::spawn(move || {
        while !stop_b.load(Ordering::Relaxed) {
            match read_spatial_packet(&mut local_r) {
                Ok(pkt) => {
                    let is_close = matches!(pkt, SpatialPacket::CloseSession { .. });
                    if write_spatial_packet(&mut remote_w, &pkt).is_err() || is_close {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        stop_b.store(true, Ordering::SeqCst);
        let _ = local_r.shutdown(std::net::Shutdown::Both);
    });

    let _ = t_r2l.join();
    let _ = t_l2r.join();
    on_close();
    Ok(())
}

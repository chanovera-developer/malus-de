use anyhow::{Context, Result};
use smithay::{
    backend::{
        allocator::{
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
            Format, Fourcc,
        },
        drm::{DrmDevice, DrmDeviceFd, DrmEvent, GbmBufferedSurface},
        egl::{context::ContextPriority, EGLContext, EGLDisplay},
        input::{
            AbsolutePositionEvent, Axis, AxisSource, ButtonState, Device as _, Event, GestureBeginEvent, GestureEndEvent,
            GesturePinchUpdateEvent, GestureSwipeUpdateEvent, InputEvent, KeyboardKeyEvent,
            PointerAxisEvent, PointerButtonEvent, PointerMotionEvent, TouchEvent,
        },
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            element::{
                surface::{
                    render_elements_from_surface_tree, WaylandSurfaceRenderElement,
                    WaylandSurfaceTexture,
                },
                Element, Kind,
            },
            gles::{GlesRenderer, GlesTexture},
            utils::draw_render_elements,
            Bind, Color32F, Frame, ImportDma, ImportMem, Renderer, Texture,
        },
        session::{libseat::LibSeatSession, Event as SessionEvent, Session},
        udev::{all_gpus, primary_gpu, UdevBackend, UdevEvent},
    },
    input::pointer::{AxisFrame, ButtonEvent, CursorImageStatus, MotionEvent},
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::{
        calloop::EventLoop,
        drm::control::{connector, crtc, Device as ControlDevice, ResourceHandles},
        input::{
            AccelProfile, ClickMethod, Device as LibinputDevice, DeviceCapability, Libinput,
            SendEventsMode,
        },
        wayland_protocols::xdg::shell::server::xdg_toplevel::{ResizeEdge, State as XdgState},
        wayland_server::{backend::GlobalId, Display, ListeningSocket},
    },
    utils::{
        DeviceFd, IsAlive, Logical, Physical, Point, Rectangle, Size, Transform, SERIAL_COUNTER,
    },
    wayland::{seat::WaylandFocus, shell::wlr_layer::Layer},
};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tracing::{error, info, warn};

use crate::backend::winit::send_frames_surface_tree;
use crate::state::MalusState;
use malus_de_common::config::{DisplayModeConfig, DisplayOutputConfig, DisplaysConfig, TvChoice};
use malus_de_common::edid::Edid;
use malus_de_common::ipc::{DockPopupKind, IpcMessage};
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement;
use smithay::render_elements;

render_elements! {
    pub MalusDrmElement<='a, GlesRenderer>;
    Wayland = &'a WaylandSurfaceRenderElement<GlesRenderer>,
    WaylandScaled = smithay::backend::renderer::element::utils::RelocateRenderElement<
        smithay::backend::renderer::element::utils::RescaleRenderElement<
            &'a WaylandSurfaceRenderElement<GlesRenderer>,
        >,
    >,
    WaylandSquircle = crate::window_corners::SquircleSurfaceRenderElement<'a>,
    Memory = &'a MemoryRenderBufferRenderElement<GlesRenderer>,
    MemorySquircle = crate::window_corners::SquircleMemoryRenderElement<'a>,
    Shadow = crate::shadow::WindowShadowRenderElement,
    DockShadow = crate::shadow::DockShadowRenderElement,
    MenuShadow = crate::shadow::MenuShadowRenderElement,
    Blur = crate::blur::BlurRenderElement,
}

/// Popup de una ventana listo para dibujar: superficies, rectángulo del cuerpo, si lleva
/// efectos (desenfoque y sombra) y su flecha, si la tiene.
type PopupDraw = (
    Vec<WaylandSurfaceRenderElement<GlesRenderer>>,
    Rectangle<i32, Physical>,
    bool,
    Option<super::PopupArrowDraw>,
);

/// Aplica los ajustes de Trackpad y Mouse de `InputConfig` a un dispositivo libinput.
fn apply_libinput_device_config(
    device: &mut LibinputDevice,
    cfg: &malus_de_common::config::InputConfig,
) {
    if device.config_tap_finger_count() > 0 {
        let _ = device.config_tap_set_enabled(cfg.trackpad_tap_to_click);
        let _ = device.config_tap_set_drag_enabled(cfg.trackpad_tap_to_click);
        if device.config_dwt_is_available() {
            let _ = device.config_dwt_set_enabled(cfg.trackpad_disable_while_typing);
        }
        if device.config_scroll_has_natural_scroll() {
            let _ = device.config_scroll_set_natural_scroll_enabled(cfg.natural_scrolling);
        }
        if device.config_accel_is_available() {
            let _ = device.config_accel_set_speed(cfg.trackpad_speed.clamp(-1.0, 1.0));
        }
        let click_methods = device.config_click_methods();
        let desired_click = match cfg.trackpad_secondary_click.as_str() {
            // libinput solo sabe ponerlo a la derecha; `Trackpad::press` lo cambia de lado.
            "bottom_right" | "bottom_left" => Some(ClickMethod::ButtonAreas),
            // Apagado no hay forma de pedirlo: el compositor convierte el secundario en un clic normal.
            "off" => None,
            _ => Some(ClickMethod::Clickfinger),
        };
        if let Some(method) = desired_click {
            if click_methods.contains(&method) {
                let _ = device.config_click_set_method(method);
            }
        }
        if device
            .config_send_events_modes()
            .contains(SendEventsMode::DISABLED)
        {
            let mode = if cfg.touchpad_enabled {
                SendEventsMode::ENABLED
            } else {
                SendEventsMode::DISABLED
            };
            let _ = device.config_send_events_set_mode(mode);
        }
        return;
    }

    if !device.has_capability(DeviceCapability::Pointer) {
        return;
    }
    if device.config_accel_is_available() {
        let _ = device.config_accel_set_speed(cfg.mouse_speed.clamp(-1.0, 1.0));
        let desired_profile = if cfg.mouse_pointer_acceleration {
            AccelProfile::Adaptive
        } else {
            AccelProfile::Flat
        };
        if device.config_accel_profiles().contains(&desired_profile) {
            let _ = device.config_accel_set_profile(desired_profile);
        }
    }
    if device.config_scroll_has_natural_scroll() {
        let _ = device.config_scroll_set_natural_scroll_enabled(cfg.mouse_natural_scrolling);
    }
    if device.config_left_handed_is_available() {
        let _ = device.config_left_handed_set(cfg.mouse_secondary_click == "left");
    }
}

fn send_presentation_feedback_surface_tree(
    surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    output: &Output,
    time: std::time::Duration,
    refresh: smithay::wayland::presentation::Refresh,
    seq: u64,
) {
    smithay::wayland::compositor::with_surface_tree_downward(
        surface,
        (),
        |_, _, &()| smithay::wayland::compositor::TraversalAction::DoChildren(()),
        |_surf, states, &()| {
            let callbacks = std::mem::take(
                &mut states
                    .cached_state
                    .get::<smithay::wayland::presentation::PresentationFeedbackCachedState>()
                    .current()
                    .callbacks,
            );
            for callback in callbacks {
                callback.presented(
                    output,
                    time,
                    refresh,
                    seq,
                    smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind::Vsync,
                );
            }
        },
        |_, _, &()| true,
    );
}

pub(crate) fn trigger_emergency_compositor_exit(reason: &str) {
    warn!(
        "🛑 [ZAP] Cierre de emergencia del compositor activado: {}",
        reason
    );
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(600));
        std::process::exit(0);
    });
}

#[derive(Default, Debug, Clone, Copy)]
struct EmergencyZapKeys {
    left_ctrl: bool,
    right_ctrl: bool,
    left_alt: bool,
    right_alt: bool,
}

impl EmergencyZapKeys {
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// Actualiza el estado con un evento evdev (`EV_KEY`) y devuelve `true` si se pulsó `Ctrl + Alt + BackSpace`.
    fn update(&mut self, code: u16, value: i32) -> bool {
        const KEY_BACKSPACE: u16 = 14;
        const KEY_LEFTCTRL: u16 = 29;
        const KEY_LEFTALT: u16 = 56;
        const KEY_RIGHTCTRL: u16 = 97;
        const KEY_RIGHTALT: u16 = 100;

        let down = value != 0;
        match code {
            KEY_LEFTCTRL => self.left_ctrl = down,
            KEY_RIGHTCTRL => self.right_ctrl = down,
            KEY_LEFTALT => self.left_alt = down,
            KEY_RIGHTALT => self.right_alt = down,
            KEY_BACKSPACE if value == 1 => {
                return (self.left_ctrl || self.right_ctrl) && (self.left_alt || self.right_alt);
            }
            _ => {}
        }
        false
    }
}

fn parse_evdev_key_event(chunk: &[u8]) -> Option<(u16, i32)> {
    const EV_KEY: u16 = 1;
    #[cfg(target_pointer_width = "64")]
    const HEADER_BYTES: usize = 16;
    #[cfg(not(target_pointer_width = "64"))]
    const HEADER_BYTES: usize = 8;

    if chunk.len() < HEADER_BYTES + 8 {
        return None;
    }
    let ev_type = u16::from_ne_bytes([chunk[HEADER_BYTES], chunk[HEADER_BYTES + 1]]);
    if ev_type != EV_KEY {
        return None;
    }
    let code = u16::from_ne_bytes([chunk[HEADER_BYTES + 2], chunk[HEADER_BYTES + 3]]);
    let value = i32::from_ne_bytes([
        chunk[HEADER_BYTES + 4],
        chunk[HEADER_BYTES + 5],
        chunk[HEADER_BYTES + 6],
        chunk[HEADER_BYTES + 7],
    ]);
    Some((code, value))
}

fn sysfs_key_caps_has_backspace(caps: &str) -> bool {
    let Some(last_word) = caps.split_whitespace().last() else {
        return false;
    };
    u64::from_str_radix(last_word, 16).is_ok_and(|mask| (mask & (1u64 << 14)) != 0)
}

fn open_readable_evdev_keyboards() -> Vec<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;

    let Ok(entries) = std::fs::read_dir("/sys/class/input") else {
        return Vec::new();
    };
    let nonblock = smithay::reexports::rustix::fs::OFlags::NONBLOCK.bits() as i32;
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !name_str.starts_with("event") {
            continue;
        }
        let key_caps_path = entry.path().join("device/capabilities/key");
        let Ok(caps) = std::fs::read_to_string(key_caps_path) else {
            continue;
        };
        if !sysfs_key_caps_has_backspace(&caps) {
            continue;
        }
        let dev_path = std::path::Path::new("/dev/input").join(&name);
        if let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(nonblock)
            .open(dev_path)
        {
            files.push(file);
        }
    }
    files
}

/// Hilo independiente de emergencia: si el usuario tiene permiso de lectura en `/dev/input/event*`
/// (p. ej. grupo `input`), permite cerrar el entorno con `Ctrl+Alt+BackSpace` aunque el hilo
/// principal del compositor esté completamente bloqueado.
fn spawn_emergency_zap_watchdog(session_active: Arc<AtomicBool>, session_locked: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("malus-zap-watchdog".to_string())
        .spawn(move || {
            use std::io::Read;

            #[cfg(target_pointer_width = "64")]
            const EVENT_SIZE: usize = 24;
            #[cfg(not(target_pointer_width = "64"))]
            const EVENT_SIZE: usize = 16;

            let mut keyboards = open_readable_evdev_keyboards();
            if keyboards.is_empty() {
                return;
            }
            let mut key_state = EmergencyZapKeys::default();
            let mut buf = [0u8; EVENT_SIZE * 16];
            let mut last_rescan = Instant::now();

            loop {
                if !session_active.load(Ordering::Relaxed)
                    || session_locked.load(Ordering::Relaxed)
                {
                    key_state.reset();
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }

                // Esperar pasivamente eventos del kernel con `poll()` (timeout 500 ms) en lugar
                // de despertar el hilo 28 veces por segundo en reposo.
                let mut needs_rescan = last_rescan.elapsed() >= Duration::from_secs(30);
                let mut readable_indices = Vec::new();
                {
                    let mut poll_fds: Vec<rustix::event::PollFd<'_>> = keyboards
                        .iter()
                        .map(|kb| {
                            rustix::event::PollFd::new(kb, rustix::event::PollFlags::IN)
                        })
                        .collect();
                    let ready = rustix::event::poll(&mut poll_fds, 500).unwrap_or(0);
                    if ready > 0 {
                        for (idx, pfd) in poll_fds.iter().enumerate() {
                            let revents = pfd.revents();
                            if revents.intersects(
                                rustix::event::PollFlags::ERR
                                    | rustix::event::PollFlags::HUP
                                    | rustix::event::PollFlags::NVAL,
                            ) {
                                needs_rescan = true;
                            } else if revents.contains(rustix::event::PollFlags::IN) {
                                readable_indices.push(idx);
                            }
                        }
                    }
                }
                for idx in readable_indices {
                    let kb = &mut keyboards[idx];
                    loop {
                        match kb.read(&mut buf) {
                            Ok(n) if n >= EVENT_SIZE => {
                                for chunk in buf[..n].chunks_exact(EVENT_SIZE) {
                                    if let Some((code, value)) = parse_evdev_key_event(chunk) {
                                        if key_state.update(code, value) {
                                            warn!("🛑 [ZAP-EVDEV] Ctrl+Alt+BackSpace detectado en hilo independiente; cerrando compositor");
                                            std::process::exit(0);
                                        }
                                    }
                                }
                            }
                            _ => break,
                        }
                    }
                }

                if needs_rescan {
                    last_rescan = Instant::now();
                    let refreshed = open_readable_evdev_keyboards();
                    if !refreshed.is_empty() {
                        keyboards = refreshed;
                    }
                }
            }
        })
        .ok();
}

const ENABLE_DAMAGE_TRACKING: bool = false;

/// Espera al fotograma en negro antes de apagar una pantalla. Si no llega, se apaga igualmente.
const BLANK_MAX_WAIT: Duration = Duration::from_secs(1);

/// Espera máxima del bucle principal en reposo. Todo lo que exige respuesta inmediata despierta
/// el bucle por su propia fuente de calloop; este límite solo cubre el estado que aún se sondea.
const IDLE_DISPATCH_TIMEOUT: Duration = Duration::from_millis(250);

/// Tiempo tras la última entrada, commit o mensaje IPC durante el que el bucle sigue
/// despertando a ritmo de fotograma (16 ms) por los retardos cortos que se sondean.
const ACTIVE_LOOP_GRACE: Duration = Duration::from_millis(500);

fn scan_dev_dri_cards() -> Vec<std::path::PathBuf> {
    let mut cards = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/dev/dri") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if let Some(rest) = name_str.strip_prefix("card") {
                if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                    cards.push(entry.path());
                }
            }
        }
    }
    cards.sort();
    for fallback in ["/dev/dri/card0", "/dev/dri/card1"] {
        let p = std::path::PathBuf::from(fallback);
        if !cards.contains(&p) {
            cards.push(p);
        }
    }
    cards
}

/// Puntúa una tarjeta DRM vía sysfs (`/sys/class/drm/cardN*`):
/// `(tiene_monitor_conectado, es_driver_kms_real)` sin requerir abrir el nodo DRM.
fn sysfs_drm_card_score(path: &std::path::Path) -> (bool, bool) {
    let Some(card_name) = path.file_name().and_then(|n| n.to_str()) else {
        return (false, true);
    };
    let drm_sysfs = std::path::Path::new("/sys/class/drm");
    let uevent_path = drm_sysfs.join(card_name).join("device/uevent");
    let is_real_kms = std::fs::read_to_string(uevent_path)
        .map(|content| {
            !content.lines().any(|line| {
                matches!(
                    line.trim(),
                    "DRIVER=simple-framebuffer" | "DRIVER=vgem" | "DRIVER=vkms"
                )
            })
        })
        .unwrap_or(true);

    let prefix = format!("{card_name}-");
    let mut has_connected = false;
    if let Ok(entries) = std::fs::read_dir(drm_sysfs) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with(&prefix) {
                continue;
            }
            if let Ok(status) = std::fs::read_to_string(entry.path().join("status")) {
                if status.trim() == "connected" {
                    has_connected = true;
                    break;
                }
            }
        }
    }
    (has_connected, is_real_kms)
}

/// Deduplica las rutas candidatas de GPU conservando el orden de descubrimiento y prioriza
/// GPUs KMS reales con monitores conectados (útil en laptops híbridas o sin panel eDP interno).
fn prioritize_drm_gpu_candidates(
    primary: Option<std::path::PathBuf>,
    udev_gpus: Vec<std::path::PathBuf>,
    dev_dri_cards: Vec<std::path::PathBuf>,
    score_fn: impl Fn(&std::path::Path) -> (bool, bool),
) -> Vec<std::path::PathBuf> {
    let mut ordered = Vec::new();
    let mut seen_canonical = HashSet::new();
    for path in primary.into_iter().chain(udev_gpus).chain(dev_dri_cards) {
        let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if seen_canonical.insert(key) {
            ordered.push(path);
        }
    }
    let mut indexed: Vec<(usize, (bool, bool), std::path::PathBuf)> = ordered
        .into_iter()
        .enumerate()
        .map(|(idx, p)| {
            let score = score_fn(&p);
            (idx, score, p)
        })
        .collect();
    indexed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    indexed.into_iter().map(|(_, _, p)| p).collect()
}

fn gl_renderer_name(renderer: &mut GlesRenderer) -> Option<String> {
    use smithay::backend::renderer::gles::ffi;
    renderer
        .with_context(|gl| unsafe {
            let name = gl.GetString(ffi::RENDERER);
            (!name.is_null()).then(|| {
                std::ffi::CStr::from_ptr(name.cast()).to_string_lossy().into_owned()
            })
        })
        .ok()
        .flatten()
}

fn open_first_working_drm_gpu(
    session: &mut LibSeatSession,
    candidates: &[std::path::PathBuf],
) -> Result<(
    DrmDevice,
    smithay::backend::drm::DrmDeviceNotifier,
    GbmDevice<DrmDeviceFd>,
    GlesRenderer,
    std::path::PathBuf,
)> {
    let mut errors = Vec::new();
    for path in candidates {
        let raw_fd = match session.open(
            path,
            smithay::reexports::rustix::fs::OFlags::RDWR
                | smithay::reexports::rustix::fs::OFlags::CLOEXEC
                | smithay::reexports::rustix::fs::OFlags::NOCTTY,
        ) {
            Ok(fd) => fd,
            Err(err) => {
                warn!(
                    "⚠️ No se pudo abrir nodo DRM {:?} mediante libseat: {:?}",
                    path, err
                );
                errors.push(format!("{}: libseat open ({err:?})", path.display()));
                continue;
            }
        };

        let drm_device_fd = DrmDeviceFd::new(DeviceFd::from(raw_fd));
        let (drm_device, drm_notifier) = match DrmDevice::new(drm_device_fd.clone(), false) {
            Ok(pair) => pair,
            Err(err) => {
                warn!("⚠️ {:?} no soportó DrmDevice KMS: {:?}", path, err);
                errors.push(format!("{}: DrmDevice ({err:?})", path.display()));
                continue;
            }
        };
        let gbm_device = match GbmDevice::new(drm_device_fd) {
            Ok(gbm) => gbm,
            Err(err) => {
                warn!("⚠️ {:?} no soportó GbmDevice: {:?}", path, err);
                errors.push(format!("{}: GbmDevice ({err:?})", path.display()));
                continue;
            }
        };
        let egl_display = match unsafe { EGLDisplay::new(gbm_device.clone()) } {
            Ok(dpy) => dpy,
            Err(err) => {
                warn!("⚠️ {:?} no soportó EGLDisplay sobre GBM: {:?}", path, err);
                errors.push(format!("{}: EGLDisplay ({err:?})", path.display()));
                continue;
            }
        };
        // Prioridad alta en la gráfica: que otra app la sature no retrasa el escritorio. Si el
        // controlador no la concede, la normal.
        let egl_context = match EGLContext::new_with_priority(&egl_display, ContextPriority::High)
            .or_else(|err| {
                warn!("Sin prioridad alta en la gráfica: {err:?}");
                EGLContext::new(&egl_display)
            }) {
            Ok(ctx) => ctx,
            Err(err) => {
                warn!("⚠️ {:?} no soportó EGLContext: {:?}", path, err);
                errors.push(format!("{}: EGLContext ({err:?})", path.display()));
                continue;
            }
        };
        let renderer = match unsafe { GlesRenderer::new(egl_context) } {
            Ok(r) => r,
            Err(err) => {
                warn!("⚠️ {:?} no soportó GlesRenderer: {:?}", path, err);
                errors.push(format!("{}: GlesRenderer ({err:?})", path.display()));
                continue;
            }
        };

        return Ok((drm_device, drm_notifier, gbm_device, renderer, path.clone()));
    }

    anyhow::bail!(
        "Ningún nodo DRM pudo inicializarse ({})",
        if errors.is_empty() {
            "sin candidatos".to_string()
        } else {
            errors.join("; ")
        }
    );
}

/// Cuándo se da por perdido el VBlank de un fotograma entregado. Con la gráfica saturada tarda
/// cientos de milisegundos, y darlo por mostrado antes de tiempo suelta el búfer que sigue en
/// pantalla: se pintaría encima de lo que se está viendo.
const FLIP_LOST_AFTER: Duration = Duration::from_secs(1);

/// Si el núcleo rechazó el fotograma porque el anterior aún no ha salido.
fn is_flip_busy<E: std::error::Error + Send + Sync + 'static>(
    err: &smithay::backend::drm::GbmBufferedSurfaceError<E>,
) -> bool {
    use smithay::backend::drm::{DrmError, GbmBufferedSurfaceError};
    matches!(err, GbmBufferedSurfaceError::DrmError(DrmError::Access(access))
        if access.source.kind() == std::io::ErrorKind::ResourceBusy)
}

mod hdr;
mod vrr;

struct DrmOutputSurface {
    output: Output,
    connector: connector::Handle,
    /// Lo que la anuncia a las aplicaciones. Una duplicada no lo tiene: no es parte del escritorio.
    global: Option<GlobalId>,
    /// Antes que `surface`: al soltarse retira el cursor, y eso va antes de apagar el CRTC.
    hw_cursor: Option<crate::hw_cursor::HwCursor>,
    /// El cursor lo muestra el plano de la gráfica: no se dibuja en el fotograma.
    cursor_on_plane: bool,
    hdr: Option<hdr::Hdr>,
    surface: GbmBufferedSurface<GbmAllocator<DrmDeviceFd>, ()>,
    vrr: vrr::Vrr,
    crtc: crtc::Handle,
    modes: Vec<smithay::reexports::drm::control::Mode>,
    /// Lo que mide la imagen, con la pantalla ya girada.
    size: Size<i32, Physical>,
    view: crate::output_view::OutputView,
    /// Perfil de color, con el nombre con el que se pidió.
    color_profile: Option<(String, malus_de_common::icc::Profile)>,
    damage_tracker: OutputDamageTracker,
    cursor_history: std::collections::VecDeque<Rectangle<i32, Physical>>,
    extra_damage_history: std::collections::VecDeque<Vec<Rectangle<i32, Physical>>>,
    last_window_geometries: std::collections::HashMap<
        smithay::backend::renderer::element::Id,
        (Rectangle<i32, Physical>, bool),
    >,
    last_window_logical_geoms: std::collections::HashMap<
        smithay::backend::renderer::element::Id,
        (Rectangle<i32, Logical>, bool),
    >,
    window_redraw_shadow_blur:
        std::collections::HashMap<smithay::backend::renderer::element::Id, usize>,
    popup_effect_ids: std::collections::HashMap<
        smithay::backend::renderer::element::Id,
        (
            smithay::backend::renderer::element::Id,
            smithay::backend::renderer::element::Id,
            Rectangle<i32, Physical>,
            smithay::backend::renderer::utils::CommitCounter,
        ),
    >,
    dock_stack_popup_opened_at:
        std::collections::HashMap<smithay::backend::renderer::element::Id, Instant>,
    popup_motion: crate::popup_motion::PopupMotion,
    /// Menús contextuales del Dock que se abren o se cierran.
    dock_menu_motion: crate::popup_motion::PopupMotion,
    /// Menús de cristal de la barra superior, del escritorio y del Centro de Notificaciones.
    topbar_menu_motion: crate::popup_motion::PopupMotion,
    last_popup_count: usize,
    last_dock_rect: Option<Rectangle<i32, Physical>>,
    dock_redraw_buffers: usize,
    full_damage_buffers: usize,
    last_commit_counter: usize,
    last_output_commit_counter: usize,
    pending_damage_buffers: usize,
    flip_pending: Option<Instant>,
    last_cursor_draw_point: Option<(i32, i32)>,
    last_cursor_status: smithay::input::pointer::CursorImageStatus,
    last_cursor_scale_milli: i32,
    last_cursor_commit: usize,
    /// Botones del semáforo resaltados en el último fotograma.
    last_ssd_hover: Option<(
        smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        Option<crate::ssd::SsdButton>,
    )>,
    /// Dónde se dibujó el icono de arrastre en el último fotograma.
    last_dnd_point: Option<(i32, i32)>,
    /// El último fotograma tenía un efecto pasajero (previsualización, animación, captura…): al
    /// terminar hace falta uno más para borrarlo.
    trailing_frame: bool,
    last_background_size: (i32, i32),
    background_dirty: bool,
    glass_cache: crate::glass_cache::GlassCache,
    last_expose_revision: u64,
    last_workspace_revision: u64,
    hw_gamma_brightness_applied: bool,
    /// Factor de brillo por inactividad (1 = sin atenuar).
    idle_dim: f64,
    /// Apagada por inactividad: no se dibuja en ella.
    powered_off: bool,
    /// El monitor o el controlador no admite apagarla: se queda atenuada.
    power_off_failed: bool,
    /// El último fotograma entregado muestra el escritorio, no el bloqueo ni negro.
    frame_shows_desktop: bool,
    /// Lo mismo del que está en pantalla, y con el que vuelve si se apaga o el equipo se suspende.
    screen_shows_desktop: bool,
    /// Próximo intento de encenderla, si el anterior no pudo ser.
    power_on_retry_at: Option<Instant>,
}

fn popup_effect_ids_for(
    popup_effect_ids: &mut std::collections::HashMap<
        smithay::backend::renderer::element::Id,
        (
            smithay::backend::renderer::element::Id,
            smithay::backend::renderer::element::Id,
            Rectangle<i32, Physical>,
            smithay::backend::renderer::utils::CommitCounter,
        ),
    >,
    key: smithay::backend::renderer::element::Id,
    rect: Rectangle<i32, Physical>,
) -> (
    smithay::backend::renderer::element::Id,
    smithay::backend::renderer::element::Id,
    smithay::backend::renderer::utils::CommitCounter,
) {
    let entry = popup_effect_ids.entry(key).or_insert_with(|| {
        (
            smithay::backend::renderer::element::Id::new(),
            smithay::backend::renderer::element::Id::new(),
            rect,
            smithay::backend::renderer::utils::CommitCounter::default(),
        )
    });
    if entry.2 != rect {
        entry.2 = rect;
        entry.3.increment();
    }
    (entry.0.clone(), entry.1.clone(), entry.3)
}

impl DrmOutputSurface {
    /// Si el cursor dibujado en el último fotograma ya no vale. `point` es `None` cuando no hay
    /// que dibujarlo: está en otra pantalla, oculto o en el plano de la gráfica.
    fn drawn_cursor_changed(
        &self,
        point: Option<(i32, i32)>,
        state: &MalusState,
        scale_milli: i32,
    ) -> bool {
        point != self.last_cursor_draw_point
            || (point.is_some()
                && (state.cursor_status != self.last_cursor_status
                    || state.cursor_commit_counter != self.last_cursor_commit
                    || scale_milli != self.last_cursor_scale_milli))
    }

    /// Apagada por inactividad, o a punto de apagarse cuando termine el fotograma en curso.
    fn is_asleep(&self, idle: &crate::idle::IdleState) -> bool {
        self.powered_off
            || (idle.displays_off() && !self.power_off_failed && !self.frame_shows_desktop)
    }

    /// Lo que toca dibujar es el bloqueo o negro. Antes de apagarse se deja en negro: al
    /// encenderse vuelve el último fotograma, y para entonces puede estar bloqueada.
    fn hides_desktop(&self, locked: bool, idle: &crate::idle::IdleState) -> bool {
        locked || (idle.displays_off() && !self.power_off_failed)
    }

    fn redraw_if_desktop_visibility_changed(&mut self, locked: bool, idle: &crate::idle::IdleState) {
        if !self.powered_off && self.frame_shows_desktop == self.hides_desktop(locked, idle) {
            self.full_damage_buffers =
                self.full_damage_buffers.max(if ENABLE_DAMAGE_TRACKING { 3 } else { 1 });
            self.pending_damage_buffers = self.pending_damage_buffers.max(1);
        }
    }

    fn is_flip_pending(&self) -> bool {
        self.flip_pending.map_or(false, |submitted_at| {
            submitted_at.elapsed() < FLIP_LOST_AFTER
        })
    }

    fn recover_expired_flip(&mut self) {
        if let Some(submitted_at) = self.flip_pending {
            if submitted_at.elapsed() >= FLIP_LOST_AFTER {
                warn!(
                    "⏱️ Timeout de VBlank DRM en {} ({:?}); liberando frame pendiente en swapchain",
                    self.output.name(),
                    submitted_at.elapsed()
                );
                let _ = self.surface.frame_submitted();
                self.flip_pending = None;
                self.pending_damage_buffers = self.pending_damage_buffers.max(1);
            }
        }
    }
}

struct ThemedCursor {
    texture: GlesTexture,
    /// La misma imagen, para el plano de cursor.
    argb: Vec<u8>,
    size: u32,
    width: i32,
    height: i32,
    xhot: i32,
    yhot: i32,
}

impl ThemedCursor {
    /// Tamaño y punto activo en píxeles físicos para un cursor de `size_px`.
    fn geometry(&self, size_px: f64) -> ((i32, i32), (i32, i32)) {
        let factor = size_px / self.size as f64;
        let scaled = |v: i32| (v as f64 * factor).round() as i32;
        (
            (scaled(self.width), scaled(self.height)),
            (scaled(self.xhot), scaled(self.yhot)),
        )
    }
}

type NamedCursors =
    std::collections::HashMap<smithay::input::pointer::CursorIcon, Option<ThemedCursor>>;

/// Cursor del tema para `status`; la flecha si no tiene uno propio.
fn themed_cursor<'a>(
    status: &CursorImageStatus,
    named: &'a NamedCursors,
    arrow: Option<&'a ThemedCursor>,
) -> Option<&'a ThemedCursor> {
    match status {
        CursorImageStatus::Named(icon) => named.get(icon).and_then(|c| c.as_ref()).or(arrow),
        _ => arrow,
    }
}

/// Dibuja el puntero en `(phys_x, phys_y)`: el de la app, si lo da ella, o el del tema.
fn draw_pointer(
    frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
    (phys_x, phys_y): (i32, i32),
    surface: &[WaylandSurfaceRenderElement<GlesRenderer>],
    surface_hotspot: Point<i32, Logical>,
    size_px: f64,
    themed: Option<&ThemedCursor>,
) {
    let mut rendered_surface_cursor = false;
    if !surface.is_empty() {
        for elem in surface {
            let view_dst = elem.view().dst;
            if view_dst.w > 0 && view_dst.h > 0 {
                rendered_surface_cursor = true;
                let ((cursor_phys_w, cursor_phys_h), (hot_phys_x, hot_phys_y)) =
                    surface_cursor_geometry(
                        view_dst,
                        surface_hotspot,
                        size_px,
                    );
                let cursor_rect = Rectangle::new(
                    (phys_x - hot_phys_x, phys_y - hot_phys_y).into(),
                    (cursor_phys_w, cursor_phys_h).into(),
                );

                match elem.texture() {
                    WaylandSurfaceTexture::Texture(ref texture) => {
                        let _ = frame.render_texture_from_to(
                            texture,
                            elem.src(),
                            cursor_rect,
                            &[Rectangle::from_size(cursor_rect.size)],
                            &[],
                            elem.transform(),
                            elem.alpha(),
                            None,
                            &[],
                        );
                    }
                    WaylandSurfaceTexture::SolidColor(color) => {
                        let _ = frame.draw_solid(
                            cursor_rect,
                            &[Rectangle::from_size(cursor_rect.size)],
                            *color * elem.alpha(),
                        );
                    }
                }
            }
        }
    }
    if !rendered_surface_cursor {
        if let Some(cur) = themed {
            let ((cursor_w, cursor_h), (hot_x, hot_y)) =
                cur.geometry(size_px);
            let cursor_rect = Rectangle::new(
                (phys_x - hot_x, phys_y - hot_y).into(),
                (cursor_w, cursor_h).into(),
            );
            let _ = frame.render_texture_from_to(
                &cur.texture,
                Rectangle::from_size(cur.texture.size()).to_f64(),
                cursor_rect,
                &[Rectangle::from_size(cursor_rect.size)],
                &[],
                Transform::Normal,
                1.0,
                None,
                &[],
            );
        }
    }
}

/// Tamaño y punto activo en píxeles físicos del cursor de una app, que siempre se dibuja con el
/// ancho configurado en el sistema (`size_px`).
fn surface_cursor_geometry(
    logical_size: Size<i32, Logical>,
    hotspot: Point<i32, Logical>,
    size_px: f64,
) -> ((i32, i32), (i32, i32)) {
    let factor = size_px / logical_size.w as f64;
    let scaled = |v: i32| (v as f64 * factor).round() as i32;
    (
        (size_px.round() as i32, scaled(logical_size.h)),
        (scaled(hotspot.x), scaled(hotspot.y)),
    )
}

fn surface_cursor_hotspot(
    surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
) -> Point<i32, Logical> {
    smithay::wayland::compositor::with_states(surface, |states| {
        states
            .data_map
            .get::<smithay::input::pointer::CursorImageSurfaceData>()
            .map(|attrs| attrs.lock().unwrap().hotspot)
            .unwrap_or_default()
    })
}

/// Pone el cursor en el plano de la gráfica o decide que se dibuje en el fotograma
/// (`cursor_on_plane`). Va en cada vuelta del bucle, antes de saber si hay que dibujar.
fn sync_hw_cursor(
    s: &mut DrmOutputSurface,
    state: &MalusState,
    named: &NamedCursors,
    arrow: Option<&ThemedCursor>,
    theme_generation: u64,
    cursor_size: u32,
    in_frame: bool,
) {
    use crate::hw_cursor::{surface_cursor, surface_pixels, ImageId, Pixels, Sprite, SurfaceCursor};

    s.cursor_on_plane = false;
    let Some(hw) = s.hw_cursor.as_mut() else {
        return;
    };
    if s.view.mirror_of.is_some() {
        hw.hide();
        return;
    }
    let scale = s.output.current_scale().fractional_scale();
    let point = state.space.output_geometry(&s.output).and_then(|geo| {
        cursor_point_on_output(state, geo, scale)
    });
    let Some(point) = point else {
        hw.hide();
        return;
    };

    let out_name = s.output.name();
    // En las grabaciones, y en las capturas que lo piden, el cursor tiene que estar en la imagen.
    let captured = state
        .pending_screenshot_requests
        .iter()
        .any(|r| r.show_pointer && r.output_name.as_deref().is_none_or(|name| name == out_name))
        || state
            .active_screen_recording
            .as_ref()
            .is_some_and(|rec| rec.matches_output(&out_name));

    if state.input_cfg.hardware_cursor && !captured && !in_frame && !s.view.is_turned() {
        let size_px = cursor_size as f64 * scale;
        let surface = match &state.cursor_status {
            CursorImageStatus::Surface(surface) => Some((surface, surface_cursor(surface))),
            _ => None,
        };
        s.cursor_on_plane = match surface {
            Some((_, SurfaceCursor::Unsupported)) => false,
            Some((surface, SurfaceCursor::Image(image))) => {
                let (size, hotspot) = surface_cursor_geometry(
                    image.logical_size,
                    surface_cursor_hotspot(surface),
                    size_px,
                );
                let sprite = Sprite {
                    id: image.id.clone(),
                    size,
                    hotspot,
                };
                hw.show(sprite, point, || surface_pixels(&image))
            }
            Some((_, SurfaceCursor::Empty)) | None => {
                themed_cursor(&state.cursor_status, named, arrow).is_some_and(|cursor| {
                    let (size, hotspot) = cursor.geometry(size_px);
                    let icon = match &state.cursor_status {
                        CursorImageStatus::Named(icon) => *icon,
                        _ => smithay::input::pointer::CursorIcon::Default,
                    };
                    let sprite = Sprite {
                        id: ImageId::Theme {
                            icon,
                            generation: theme_generation,
                        },
                        size,
                        hotspot,
                    };
                    hw.show(sprite, point, || {
                        Some(Pixels {
                            size: (cursor.width, cursor.height),
                            argb: cursor.argb.clone(),
                        })
                    })
                })
            }
        };
    }

    // Al pasar a dibujarlo, el plano se retira cuando el dibujado ya está en pantalla: así no
    // desaparece ni un fotograma.
    if !s.cursor_on_plane && hw.is_visible() {
        if s.last_cursor_draw_point.is_some() && s.flip_pending.is_none() {
            hw.hide();
        } else {
            hw.follow(point);
        }
    }
}

/// Posición absoluta (táctil, tableta) en una pantalla que puede estar girada: el aparato va pegado
/// al panel, así que cuenta sin girar.
fn turned_position<B: smithay::backend::input::InputBackend>(
    event: &impl AbsolutePositionEvent<B>,
    size: Size<i32, Logical>,
    rotation: u16,
) -> Point<f64, Logical> {
    let at = event.position_transformed((1, 1).into());
    let at = crate::output_view::turn_touch(at, rotation);
    (at.x * f64::from(size.w), at.y * f64::from(size.h)).into()
}

/// Punto físico del puntero en la pantalla; `None` si está en otra o el cursor está oculto.
fn cursor_point_on_output(
    state: &MalusState,
    output_geo: Rectangle<i32, Logical>,
    scale: f64,
) -> Option<(i32, i32)> {
    if matches!(&state.cursor_status, CursorImageStatus::Hidden) {
        return None;
    }
    let loc = state.seat.get_pointer()?.current_location();
    physical_point_on_output(loc, output_geo, scale)
}

fn physical_point_on_output(
    loc: Point<f64, Logical>,
    output_geo: Rectangle<i32, Logical>,
    scale: f64,
) -> Option<(i32, i32)> {
    output_geo.to_f64().contains(loc).then(|| {
        (
            ((loc.x - output_geo.loc.x as f64) * scale).round() as i32,
            ((loc.y - output_geo.loc.y as f64) * scale).round() as i32,
        )
    })
}

fn create_gbm_surface_with_fallback(
    drm_device: &mut DrmDevice,
    gbm_device: &GbmDevice<DrmDeviceFd>,
    connector: connector::Handle,
    crtc: crtc::Handle,
    preferred_mode: smithay::reexports::drm::control::Mode,
    available_modes: &[smithay::reexports::drm::control::Mode],
    renderer_formats: &[Format],
    output_name: &str,
    try_hdr: bool,
) -> Option<(
    GbmBufferedSurface<GbmAllocator<DrmDeviceFd>, ()>,
    smithay::reexports::drm::control::Mode,
)> {
    let mut color_formats = Vec::new();
    if try_hdr {
        color_formats.extend(hdr::TEN_BIT);
    }
    color_formats.extend([Fourcc::Argb8888, Fourcc::Xrgb8888]);
    let mut format_candidates = vec![None];
    for &color_format in &color_formats {
        for format in renderer_formats
            .iter()
            .filter(|format| format.code == color_format)
        {
            if !format_candidates.contains(&Some(*format)) {
                format_candidates.push(Some(*format));
            }
        }
    }

    let mut mode_candidates = vec![preferred_mode];
    let mut fallback_modes = available_modes
        .iter()
        .copied()
        .filter(|mode| {
            mode.size() != preferred_mode.size() || mode.vrefresh() != preferred_mode.vrefresh()
        })
        .collect::<Vec<_>>();
    fallback_modes.sort_by(|a, b| {
        let same_resolution = b
            .size()
            .eq(&preferred_mode.size())
            .cmp(&a.size().eq(&preferred_mode.size()));
        if same_resolution != std::cmp::Ordering::Equal {
            return same_resolution;
        }

        let area_a = u64::from(a.size().0) * u64::from(a.size().1);
        let area_b = u64::from(b.size().0) * u64::from(b.size().1);
        area_b
            .cmp(&area_a)
            .then_with(|| b.vrefresh().cmp(&a.vrefresh()))
    });
    for mode in fallback_modes {
        if !mode_candidates.iter().any(|candidate| {
            candidate.size() == mode.size() && candidate.vrefresh() == mode.vrefresh()
        }) {
            mode_candidates.push(mode);
        }
    }

    for (round, delay) in [Duration::ZERO, Duration::from_millis(500)]
        .into_iter()
        .enumerate()
    {
        if !delay.is_zero() {
            info!(
                "Reintentando inicializar {} tras una pausa de {} ms",
                output_name,
                delay.as_millis()
            );
            std::thread::sleep(delay);
        }

        let candidates_to_try = if round == 0 {
            format_candidates.as_slice()
        } else {
            &format_candidates[..1]
        };
        for mode in mode_candidates.iter().copied() {
            for candidate in candidates_to_try {
                let drm_surface = match drm_device.create_surface(crtc, mode, &[connector]) {
                    Ok(surface) => surface,
                    Err(err) => {
                        warn!(
                            "No se pudo crear DrmSurface para {} en {}x{} @ {} Hz (intento {}): {:?}",
                            output_name,
                            mode.size().0,
                            mode.size().1,
                            mode.vrefresh(),
                            round + 1,
                            err
                        );
                        break;
                    }
                };

                let (formats, formats_to_try): (&[Fourcc], Vec<Format>) = match candidate {
                    Some(format) => (std::slice::from_ref(&format.code), vec![*format]),
                    None => (&color_formats, renderer_formats.to_vec()),
                };
                let allocator = GbmAllocator::new(
                    gbm_device.clone(),
                    GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
                );

                match GbmBufferedSurface::new(drm_surface, allocator, formats, formats_to_try) {
                    Ok(surface) => {
                        if mode.size() != preferred_mode.size()
                            || mode.vrefresh() != preferred_mode.vrefresh()
                        {
                            warn!(
                                "KMS rechazó el modo preferido de {}. Se usará {}x{} @ {} Hz.",
                                output_name,
                                mode.size().0,
                                mode.size().1,
                                mode.vrefresh()
                            );
                        }
                        if let Some(format) = candidate {
                            info!(
                                "Superficie DRM de {} inicializada con formato alternativo {:?}",
                                output_name, format
                            );
                        }
                        return Some((surface, mode));
                    }
                    Err(err) => {
                        warn!(
                            "Falló la inicialización de {} en {}x{} @ {} Hz (intento {}, formato {:?}): {:?}",
                            output_name,
                            mode.size().0,
                            mode.size().1,
                            mode.vrefresh(),
                            round + 1,
                            candidate,
                            err
                        );
                    }
                }
            }
        }
    }

    error!(
        "No se pudo inicializar la superficie DRM de {} tras probar los modos y formatos compatibles",
        output_name
    );
    None
}

fn scan_connected_drm_connectors(
    drm_device: &mut DrmDevice,
    res_handles: &ResourceHandles,
    displays_cfg: &DisplaysConfig,
) -> Vec<(connector::Handle, connector::Info, String, bool)> {
    let mut connected_list = Vec::new();
    for &conn_handle in res_handles.connectors() {
        let conn_info = match drm_device.get_connector(conn_handle, true) {
            Ok(info) => info,
            Err(e) => {
                warn!("Error al leer connector {:?}: {:?}", conn_handle, e);
                continue;
            }
        };

        if conn_info.state() != connector::State::Connected {
            continue;
        }

        let conn_name = format!(
            "{}-{}",
            conn_info.interface().as_str(),
            conn_info.interface_id()
        );
        let is_primary = displays_cfg
            .find_for_connector(&conn_name)
            .map(|c| c.primary)
            .unwrap_or(false);
        connected_list.push((conn_handle, conn_info, conn_name, is_primary));
    }
    connected_list
}

fn select_hotplug_primary_index(
    outputs: &[DisplayOutputConfig],
    pinned_primary: Option<&str>,
) -> usize {
    pinned_primary
        .and_then(|pin| outputs.iter().position(|output| output.connector == pin))
        .or_else(|| outputs.iter().position(|output| output.primary))
        .or_else(|| outputs.iter().position(|output| !output.is_mirror()))
        .unwrap_or(0)
}

fn sync_displays_config_from_connectors(
    connected_list: &[(connector::Handle, connector::Info, String, bool)],
    displays_cfg: &mut DisplaysConfig,
) {
    sync_displays_config_from_connectors_with_pinned_primary(connected_list, displays_cfg, None);
}

fn sync_displays_config_from_connectors_with_pinned_primary(
    connected_list: &[(connector::Handle, connector::Info, String, bool)],
    displays_cfg: &mut DisplaysConfig,
    pinned_primary: Option<&str>,
) {
    // Guardar instantánea de la topología anterior ANTES de reemplazar `outputs` para que,
    // al desconectar un monitor, su disposición/escala/altura queden recordadas al reconectarlo.
    displays_cfg.snapshot_current_profile();

    let target_key =
        DisplaysConfig::topology_key(connected_list.iter().map(|(_, _, name, _)| name.as_str()));
    let matched_profile = displays_cfg.find_topology_profile(&target_key).cloned();

    let mut detected_outputs = Vec::with_capacity(connected_list.len());
    let mut new_tvs = Vec::new();
    let mut detected_x = 0;
    for (idx, (_, conn_info, conn_name, _)) in connected_list.iter().enumerate() {
        let modes: Vec<DisplayModeConfig> = conn_info
            .modes()
            .iter()
            .map(|mode| {
                let (width, height) = mode.size();
                DisplayModeConfig {
                    width: width as u32,
                    height: height as u32,
                    refresh_rate: mode.vrefresh() as f64,
                }
            })
            .collect();
        let conn_norm = DisplaysConfig::normalize_connector_name(conn_name);
        let from_profile = matched_profile.as_ref().and_then(|profile| {
            profile
                .outputs
                .iter()
                .find(|o| DisplaysConfig::normalize_connector_name(&o.connector) == conn_norm)
                .cloned()
        });
        let from_active = displays_cfg.find_for_connector(conn_name).cloned();
        let from_remembered = displays_cfg.find_remembered_output(conn_name).cloned();
        let previous = from_profile
            .as_ref()
            .or(from_active.as_ref())
            .or(from_remembered.as_ref());
        let layout_source = from_profile.as_ref().or(from_active.as_ref());
        if previous.is_none() && Edid::of_connector(conn_name).is_some_and(|edid| edid.is_tv(conn_name)) {
            new_tvs.push(idx);
        }

        let selected_mode = previous
            .and_then(|output| {
                conn_info.modes().iter().find(|mode| {
                    let (width, height) = mode.size();
                    width as u32 == output.width
                        && height as u32 == output.height
                        && (mode.vrefresh() as f64 - output.refresh_rate).abs() < 1.0
                })
            })
            .or_else(|| conn_info.modes().first());
        let Some(selected_mode) = selected_mode else {
            continue;
        };
        let (width, height) = selected_mode.size();
        let (physical_width_mm, physical_height_mm) = conn_info.size().unwrap_or((0, 0));
        let detected_diagonal = if physical_width_mm > 0 && physical_height_mm > 0 {
            Some(
                (((physical_width_mm as f64).powi(2) + (physical_height_mm as f64).powi(2)).sqrt()
                    / 25.4
                    * 10.0)
                    .round()
                    / 10.0,
            )
        } else {
            None
        };
        let scale = previous.map(|output| output.scale).unwrap_or_else(|| {
            DisplayOutputConfig::recommended_scale(width as u32, height as u32, detected_diagonal)
        });
        let logical_width = (width as f64 / scale.max(0.5)).round() as i32;
        detected_outputs.push(DisplayOutputConfig {
            connector: conn_name.clone(),
            name: previous
                .map(|output| output.name.clone())
                .unwrap_or_else(|| conn_name.clone()),
            width: width as u32,
            height: height as u32,
            refresh_rate: selected_mode.vrefresh() as f64,
            modes,
            x: layout_source.map(|output| output.x).unwrap_or_else(|| {
                if pinned_primary.is_some() {
                    100_000 + detected_x
                } else {
                    detected_x
                }
            }),
            y: layout_source.map(|output| output.y).unwrap_or(0),
            scale,
            primary: layout_source
                .map(|output| output.primary)
                .unwrap_or(idx == 0),
            brightness: previous.map(|output| output.brightness).unwrap_or(100.0),
            rotation: previous.map_or(0, |output| output.rotation),
            mirror_of: layout_source.and_then(|output| output.mirror_of.clone()),
            color_profile: previous.and_then(|output| output.color_profile.clone()),
            vrr: previous.map(|output| output.vrr).unwrap_or_default(),
            vrr_capability: Default::default(),
            hdr: previous.is_some_and(|o| o.hdr),
            hdr_capable: false,
            diagonal_inches: previous
                .and_then(|output| output.diagonal_inches)
                .or(detected_diagonal),
        });
        detected_x += logical_width.max(100);
    }

    if let Some(ref profile) = matched_profile {
        displays_cfg.linked_physical_1to1 = profile.linked_physical_1to1;
    }
    // Si existe un perfil exacto guardado para esta combinación de monitores, restaurar su pantalla
    // principal guardada; en caso contrario (monitor nuevo), mantener al monitor superviviente.
    let effective_pinned_primary = if matched_profile.is_some() {
        None
    } else {
        pinned_primary
    };
    let primary_idx = select_hotplug_primary_index(&detected_outputs, effective_pinned_primary);
    for (idx, output) in detected_outputs.iter_mut().enumerate() {
        output.primary = idx == primary_idx;
    }
    displays_cfg.outputs = detected_outputs;
    if let Some(primary) = displays_cfg.outputs.get(primary_idx) {
        displays_cfg.master_scale = primary.scale;
    }
    displays_cfg.recalculate_layout();
    for idx in new_tvs {
        // `idx` es de la lista de conectores: alguno puede haberse saltado por no tener modos.
        let connector = &connected_list[idx].2;
        let found = displays_cfg.outputs.iter().position(|o| o.connector == *connector && !o.primary);
        if let Some(found) = found {
            match displays_cfg.tv_choice {
                TvChoice::Mirror => displays_cfg.set_mirror(found, displays_cfg.outputs.iter().position(|o| o.primary)),
                TvChoice::Ask => crate::tv_notice::ask(connector.clone()),
                TvChoice::Extend => {}
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn create_drm_output_surface_for_connector(
    drm_device: &mut DrmDevice,
    gbm_device: &GbmDevice<DrmDeviceFd>,
    renderer: &mut GlesRenderer,
    res_handles: &ResourceHandles,
    conn_handle: connector::Handle,
    conn_info: &connector::Info,
    conn_name: &str,
    displays_cfg: &DisplaysConfig,
    used_crtcs: &mut HashSet<crtc::Handle>,
    next_auto_x: &mut i32,
    state: &mut MalusState,
) -> Option<DrmOutputSurface> {
    info!("🔌 Monitor físico conectado detectado: {}", conn_name);

    let cfg_output = displays_cfg.find_for_connector(conn_name);
    let mode = if let Some(cfg) = cfg_output {
        conn_info
            .modes()
            .iter()
            .find(|m| {
                m.size().0 == cfg.width as u16
                    && m.size().1 == cfg.height as u16
                    && (m.vrefresh() as f64 - cfg.refresh_rate).abs() < 1.0
            })
            .or_else(|| {
                conn_info
                    .modes()
                    .iter()
                    .find(|m| m.size().0 == cfg.width as u16 && m.size().1 == cfg.height as u16)
            })
            .copied()
            .or_else(|| conn_info.modes().first().copied())
    } else {
        conn_info.modes().first().copied()
    };

    let mode = match mode {
        Some(m) => m,
        None => {
            warn!("No hay modos de vídeo para {}", conn_name);
            return None;
        }
    };

    let possible_crtcs: Vec<crtc::Handle> = conn_info
        .encoders()
        .iter()
        .filter_map(|&enc_handle| drm_device.get_encoder(enc_handle).ok())
        .flat_map(|enc| res_handles.filter_crtcs(enc.possible_crtcs()))
        .collect();

    let active_crtc = conn_info
        .current_encoder()
        .and_then(|encoder| drm_device.get_encoder(encoder).ok())
        .and_then(|encoder| encoder.crtc())
        .filter(|crtc| possible_crtcs.contains(crtc));
    let crtc = match active_crtc
        .filter(|crtc| !used_crtcs.contains(crtc))
        .or_else(|| possible_crtcs.into_iter().find(|c| !used_crtcs.contains(c)))
    {
        Some(c) => {
            used_crtcs.insert(c);
            c
        }
        None => {
            warn!("No se encontró CRTC libre para el monitor {}", conn_name);
            return None;
        }
    };

    if active_crtc == Some(crtc) {
        info!("   ♻️ Reutilizando CRTC activo {:?} de {}", crtc, conn_name);
    }

    info!(
        "   🖥 Asignando CRTC {:?} a {} con modo {}x{} @ {}Hz",
        crtc,
        conn_name,
        mode.size().0,
        mode.size().1,
        mode.vrefresh()
    );

    let hdr = hdr::Hdr::probe(drm_device, conn_handle, conn_name, renderer);
    let mut renderer_formats = renderer.dmabuf_formats().into_iter().collect::<Vec<_>>();
    if hdr.is_some() {
        use smithay::backend::allocator::dmabuf::Dmabuf;
        let targets = <GlesRenderer as Bind<Dmabuf>>::supported_formats(renderer);
        renderer_formats.retain(|f| !hdr::TEN_BIT.contains(&f.code)
            || targets.as_ref().is_some_and(|set| set.contains(f)));
    }
    let (gbm_surface, mode) = create_gbm_surface_with_fallback(
        drm_device,
        gbm_device,
        conn_handle,
        crtc,
        mode,
        conn_info.modes(),
        &renderer_formats,
        conn_name,
        hdr.is_some(),
    )?;
    let hdr = hdr.filter(|_| hdr::TEN_BIT.contains(&gbm_surface.format()));

    let (mode_w, mode_h) = mode.size();
    let edid_mm = conn_info
        .size()
        .filter(|&(w, h)| w > 0 && h > 0)
        .map(|(w, h)| (w as i32, h as i32));
    let edid_diag = edid_mm.map(|(w, h)| ((w as f64).powi(2) + (h as f64).powi(2)).sqrt() / 25.4);
    let (loc_x, loc_y, scale, phys_mm, model_label) = if let Some(cfg) = cfg_output {
        let use_edid_mm = match (edid_mm, edid_diag, cfg.diagonal_inches) {
            (Some(_), Some(ed), Some(manual_diag)) if (ed - manual_diag).abs() > 0.5 => false,
            (Some(_), _, _) => true,
            (None, _, _) => false,
        };
        let phys_mm = if use_edid_mm {
            edid_mm.unwrap()
        } else {
            cfg.physical_size_mm()
                .map(|(w_mm, h_mm)| (w_mm.round() as i32, h_mm.round() as i32))
                .unwrap_or((0, 0))
        };
        (cfg.x, cfg.y, cfg.scale.max(0.5), phys_mm, cfg.name.clone())
    } else {
        let fallback_scale = displays_cfg.master_scale.max(1.0);
        (
            *next_auto_x,
            0,
            fallback_scale,
            edid_mm.unwrap_or((0, 0)),
            conn_name.to_string(),
        )
    };

    let view = crate::output_view::OutputView::new((mode_w as i32, mode_h as i32).into(), cfg_output);
    let size = view.shown_size();
    let logical_w = (size.w as f64 / scale).round() as i32;
    let logical_h = (size.h as f64 / scale).round() as i32;
    *next_auto_x = (*next_auto_x).max(loc_x + logical_w);

    info!(
        "   📐 Monitor {} ({}) extendido: pos=({}, {}), escala={:.4}x ({:.1}%), lógico={}x{}, físico={}x{}mm",
        conn_name,
        model_label,
        loc_x,
        loc_y,
        scale,
        scale * 100.0,
        logical_w,
        logical_h,
        phys_mm.0,
        phys_mm.1
    );

    let output = Output::new(
        conn_name.to_string(),
        PhysicalProperties {
            size: phys_mm.into(),
            subpixel: Subpixel::Unknown,
            make: "Apple/Malus".to_string(),
            model: model_label,
        },
    );

    let smithay_mode = Mode { size, refresh: (mode.vrefresh() * 1000) as i32 };
    let extends = view.mirror_of.is_none();
    let global = extends.then(|| output.create_global::<MalusState>(&state.display_handle));
    output.set_preferred(smithay_mode);
    output.change_current_state(
        Some(smithay_mode),
        Some(Transform::Normal),
        Some(Scale::Fractional(scale)),
        Some((loc_x, loc_y).into()),
    );
    if extends {
        state.space.map_output(&output, (loc_x, loc_y));
    }

    crate::output_view::remember_rotation(&output, view.rotation);
    let damage_tracker = OutputDamageTracker::from_output(&output);
    let hw_cursor = crate::hw_cursor::HwCursor::new(
        drm_device.device_fd().clone(),
        crtc,
        drm_device.cursor_size(),
        conn_name,
    );
    Some(DrmOutputSurface {
        output,
        connector: conn_handle,
        global,
        hw_cursor,
        cursor_on_plane: false,
        hdr,
        surface: gbm_surface,
        vrr: vrr::Vrr::default(),
        crtc,
        modes: conn_info.modes().to_vec(),
        size,
        view,
        color_profile: None,
        damage_tracker,
        cursor_history: std::collections::VecDeque::with_capacity(4),
        extra_damage_history: std::collections::VecDeque::with_capacity(4),
        last_window_geometries: std::collections::HashMap::new(),
        last_window_logical_geoms: std::collections::HashMap::new(),
        window_redraw_shadow_blur: std::collections::HashMap::new(),
        popup_effect_ids: std::collections::HashMap::new(),
        dock_stack_popup_opened_at: std::collections::HashMap::new(),
        popup_motion: Default::default(),
        dock_menu_motion: Default::default(),
        topbar_menu_motion: Default::default(),
        last_popup_count: 0,
        last_dock_rect: None,
        dock_redraw_buffers: if ENABLE_DAMAGE_TRACKING { 3 } else { 0 },
        full_damage_buffers: if ENABLE_DAMAGE_TRACKING { 3 } else { 1 },
        last_commit_counter: 0,
        last_output_commit_counter: 0,
        pending_damage_buffers: 1,
        flip_pending: None,
        last_cursor_draw_point: None,
        last_cursor_status: smithay::input::pointer::CursorImageStatus::default_named(),
        last_cursor_scale_milli: 1000,
        last_cursor_commit: 0,
        last_ssd_hover: None,
        last_dnd_point: None,
        trailing_frame: false,
        last_background_size: (0, 0),
        background_dirty: true,
        glass_cache: Default::default(),
        last_expose_revision: 0,
        last_workspace_revision: 0,
        hw_gamma_brightness_applied: false,
        idle_dim: 1.0,
        powered_off: false,
        power_off_failed: false,
        frame_shows_desktop: true,
        screen_shows_desktop: true,
        power_on_retry_at: None,
    })
}

fn apply_drm_crtc_brightness_to_surface(
    drm_device: &DrmDevice,
    s: &mut DrmOutputSurface,
    cfg: &DisplaysConfig,
) -> bool {
    let out_name = s.output.name();
    let factor = if malus_de_common::config::connector_has_hardware_backlight(&out_name) {
        1.0
    } else {
        cfg.find_for_connector(&out_name)
            .map(|o| o.brightness)
            .unwrap_or(cfg.brightness)
            .clamp(5.0, 100.0)
            / 100.0
    } * s.idle_dim;
    if s.view.hdr.is_some() {
        let color = crate::display_color::DisplayColor::current();
        s.view.hdr_gains = color.gains.map(|gain| (gain * factor) as f32);
        s.view.hdr_invert = color.invert;
        s.hw_gamma_brightness_applied = true;
        s.pending_damage_buffers = s.pending_damage_buffers.max(1);
        return true;
    }
    let wanted = cfg.find_for_connector(&out_name).and_then(|o| o.color_profile.clone());
    if s.color_profile.as_ref().map(|(id, _)| id) != wanted.as_ref() {
        s.color_profile = wanted.and_then(|id| Some((id.clone(), malus_de_common::icc::Profile::load(&id)?)));
    }
    let profile = s.color_profile.as_ref().map(|(_, profile)| profile);
    s.hw_gamma_brightness_applied = crate::display_color::write(drm_device, s.crtc, profile, factor);
    s.hw_gamma_brightness_applied
}

/// Tras encender, lo que se espera a que un monitor vuelva a anunciarse antes de darlo por
/// desconectado: muchos DisplayPort se desconectan al dormirse y tardan en volver.
const DISPLAY_WAKE_GRACE: Duration = Duration::from_secs(3);

/// Enciende o apaga una pantalla con la propiedad `DPMS`: el modo y los planos se conservan, así
/// que al volver basta con encenderla.
fn set_connector_power(
    drm_device: &DrmDevice,
    connector: connector::Handle,
    on: bool,
) -> std::io::Result<()> {
    const DPMS_ON: u64 = 0;
    const DPMS_OFF: u64 = 3;
    let props = drm_device.get_properties(connector)?;
    for (&prop, _) in props.iter() {
        if drm_device.get_property(prop)?.name().to_bytes() == b"DPMS" {
            let value = if on { DPMS_ON } else { DPMS_OFF };
            return drm_device.set_property(connector, prop, value);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "el conector no tiene la propiedad DPMS",
    ))
}

/// Muchos DisplayPort se desconectan un momento justo después de encenderse. Esos se vuelven a dar
/// por apagados y `sync_display_power` los enciende cuando regresan: quitarlos movería sus
/// ventanas y reharía la pantalla de bloqueo. Devuelve si alguno tiene un fotograma en curso y hay
/// que repetirlo.
fn hold_displays_dropped_on_wake(
    drm_device: &DrmDevice,
    surfaces: &mut [DrmOutputSurface],
) -> bool {
    let mut busy = false;
    for s in surfaces.iter_mut().filter(|s| !s.powered_off) {
        // Con sondeo: el estado que guarda el núcleo no cambia hasta que alguien pregunta.
        let dropped = drm_device
            .get_connector(s.connector, true)
            .is_ok_and(|info| info.state() == connector::State::Disconnected);
        if !dropped {
            continue;
        }
        s.recover_expired_flip();
        if s.is_flip_pending() {
            busy = true;
            continue;
        }
        if let Some(hw_cursor) = s.hw_cursor.as_mut() {
            hw_cursor.hide();
        }
        match set_connector_power(drm_device, s.connector, false) {
            Ok(()) => {
                info!("⏳ {} se desconectó al despertar; se espera a que vuelva", s.output.name());
                s.powered_off = true;
                s.power_on_retry_at = Some(Instant::now());
            }
            // Se tratará como una desconexión normal.
            Err(err) => warn!("No se pudo esperar a {}: {err}", s.output.name()),
        }
    }
    busy
}

/// Lleva a las pantallas lo que pide la inactividad: atenuarlas, apagarlas o encenderlas.
fn sync_display_power(
    drm_device: &DrmDevice,
    surfaces: &mut [DrmOutputSurface],
    cfg: &DisplaysConfig,
    idle: &crate::idle::IdleState,
    locked: bool,
    now: Instant,
) {
    let full_bufs = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
    let off = idle.displays_off();
    let dim = idle.brightness(now);
    for s in surfaces.iter_mut() {
        if off && !s.powered_off && !s.power_off_failed {
            s.recover_expired_flip();
            // El fotograma en curso termina antes, y el último es negro (o el del bloqueo).
            let blanked = !s.frame_shows_desktop || idle.displays_off_for(now) >= BLANK_MAX_WAIT;
            if s.is_flip_pending() || !blanked {
                s.redraw_if_desktop_visibility_changed(locked, idle);
                continue;
            }
            if let Some(hw_cursor) = s.hw_cursor.as_mut() {
                hw_cursor.hide();
            }
            match set_connector_power(drm_device, s.connector, false) {
                Ok(()) => {
                    info!("🌙 Pantalla {} apagada por inactividad", s.output.name());
                    s.powered_off = true;
                }
                Err(err) => {
                    warn!("No se pudo apagar {}: {err}", s.output.name());
                    s.power_off_failed = true;
                }
            }
        }
        if !off {
            s.power_off_failed = false;
            if s.powered_off {
                if s.power_on_retry_at.is_some_and(|at| now < at) {
                    continue;
                }
                // Al reintentar hay que sondear; la primera vez basta lo que sabe el núcleo.
                let probe = s.power_on_retry_at.is_some();
                let connected = drm_device
                    .get_connector(s.connector, probe)
                    .map_or(true, |info| info.state() == connector::State::Connected);
                let waited = idle
                    .since_wake(now)
                    .is_none_or(|elapsed| elapsed >= DISPLAY_WAKE_GRACE);
                if !connected && !waited {
                    s.power_on_retry_at = Some(now + Duration::from_millis(100));
                    continue;
                }
                if let Err(err) = set_connector_power(drm_device, s.connector, true) {
                    warn!("No se pudo encender {}: {err}; se reintenta", s.output.name());
                    s.power_on_retry_at = Some(now + Duration::from_millis(500));
                    continue;
                }
                info!("☀️ Pantalla {} encendida", s.output.name());
                s.powered_off = false;
                s.power_on_retry_at = None;
                if let Some(hw_cursor) = s.hw_cursor.as_mut() {
                    hw_cursor.invalidate();
                }
                // Obliga a volver a escribir el brillo.
                s.idle_dim = 0.0;
                s.full_damage_buffers = s.full_damage_buffers.max(full_bufs);
                s.pending_damage_buffers = s.pending_damage_buffers.max(1);
            }
        }
        // P. ej. si hubo entrada después de dejarla en negro y antes de apagarla.
        s.redraw_if_desktop_visibility_changed(locked, idle);
        if !s.powered_off && (s.idle_dim - dim).abs() > 0.001 {
            s.idle_dim = dim;
            if !apply_drm_crtc_brightness_to_surface(drm_device, s, cfg) {
                s.full_damage_buffers = s.full_damage_buffers.max(full_bufs);
                s.pending_damage_buffers = s.pending_damage_buffers.max(1);
            }
        }
    }
}

/// Lo que queda de las pantallas que dejan el escritorio, para cuando estén colocadas las demás.
#[derive(Default)]
struct Retired {
    /// La barra y el Dock, que se llevan a la principal.
    layers: Vec<smithay::desktop::LayerSurface>,
    globals: Vec<GlobalId>,
}

/// Quita una pantalla del escritorio: porque se desconectó o porque pasa a duplicar a otra.
fn take_off_desktop(output: &Output, state: &mut MalusState, others_left: bool, retired: &mut Retired) {
    {
        let mut lmap = smithay::desktop::layer_map_for_output(output);
        let layers: Vec<_> = lmap.layers().cloned().collect();
        for layer in layers {
            smithay::wayland::compositor::with_surface_tree_downward(
                layer.wl_surface(),
                (),
                |_, _, _| smithay::wayland::compositor::TraversalAction::DoChildren(()),
                |wl_surf, _, _| {
                    output.leave(wl_surf);
                },
                |_, _, _| true,
            );
            if crate::state::is_primary_shell_layer_namespace(layer.namespace()) && others_left {
                lmap.unmap_layer(&layer);
                retired.layers.push(layer);
            } else if matches!(
                layer.namespace(),
                "malus-wallpaper" | "malus-desktop-icons" | crate::desktop_widgets::NAMESPACE
            ) && others_left
            {
                // Evita que gtk4-layer-shell cierre la ventana y GTK4 envíe commit tras destroy,
                // lo que dispara Error::InvalidSize en Smithay 0.7.0 y mata a malus-de-wallpaper.
                lmap.unmap_layer(&layer);
            } else {
                layer.layer_surface().send_close();
            }
        }
    }
    state.space.unmap_output(output);
}

fn apply_output_config_to_surface(
    s: &mut DrmOutputSurface,
    new_cfg: &DisplaysConfig,
    state: &mut MalusState,
    auto_x: &mut i32,
    retired: &mut Retired,
) -> (Point<i32, Logical>, f64) {
    let out_name = s.output.name();
    s.configure_vrr(new_cfg);
    let (loc_x, loc_y, scale, requested_mode) =
        if let Some(cfg) = new_cfg.find_for_connector(&out_name) {
            let requested_mode = s
                .modes
                .iter()
                .find(|mode| {
                    let (width, height) = mode.size();
                    width as u32 == cfg.width
                        && height as u32 == cfg.height
                        && (mode.vrefresh() as f64 - cfg.refresh_rate).abs() < 1.0
                })
                .copied();
            (cfg.x, cfg.y, cfg.scale.clamp(0.5, 4.0), requested_mode)
        } else {
            (*auto_x, 0, new_cfg.master_scale.clamp(0.5, 4.0), None)
        };
    let mut refresh = None;
    if let Some(mode) = requested_mode {
        let current_mode = s.surface.current_mode();
        if mode.size() != current_mode.size() || mode.vrefresh() != current_mode.vrefresh() {
            match s.surface.use_mode(mode) {
                Ok(()) => {
                    let (width, height) = mode.size();
                    s.view.panel = (width as i32, height as i32).into();
                    s.full_damage_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
                    s.flip_pending = None;
                    s.cursor_history.clear();
                    s.extra_damage_history.clear();
                    s.last_window_geometries.clear();
                    s.window_redraw_shadow_blur.clear();
                    s.dock_redraw_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 0 };
                    s.pending_damage_buffers = 1;
                    s.background_dirty = true;
                    s.damage_tracker = OutputDamageTracker::from_output(&s.output);
                    refresh = Some((mode.vrefresh() * 1000) as i32);
                    info!(
                        "   🖥 Resolución de {} cambiada en vivo a {}x{} @ {}Hz",
                        out_name,
                        width,
                        height,
                        mode.vrefresh()
                    );
                }
                Err(err) => warn!(
                    "No se pudo cambiar {} al modo {}x{} @ {}Hz: {:?}",
                    out_name,
                    mode.size().0,
                    mode.size().1,
                    mode.vrefresh(),
                    err
                ),
            }
        }
    }
    s.view.set(new_cfg.find_for_connector(&out_name));
    let shown = s.view.shown_size();
    let turned = shown != s.size;
    s.size = shown;
    // Una pantalla que vuelve al escritorio se anuncia de nuevo y aún no tiene modo.
    let returns = s.view.mirror_of.is_none() && s.global.is_none();
    let mode_update = (refresh.is_some() || turned || returns).then(|| Mode {
        size: shown,
        refresh: refresh.or(s.output.current_mode().map(|m| m.refresh)).unwrap_or(60_000),
    });
    let log_w = (s.size.w as f64 / scale).round() as i32;
    let log_h = (s.size.h as f64 / scale).round() as i32;
    *auto_x = (*auto_x).max(loc_x + log_w);

    let extends = s.view.mirror_of.is_none();
    if !extends {
        if let Some(global) = s.global.take() {
            take_off_desktop(&s.output, state, true, retired);
            retired.globals.push(global);
        }
    } else if s.global.is_none() {
        // Vuelve al escritorio como si se acabara de conectar.
        s.output = Output::new(out_name.clone(), s.output.physical_properties());
        s.global = Some(s.output.create_global::<MalusState>(&state.display_handle));
    }

    if let Some(lock_surf) = state.ext_lock_surfaces.get(&out_name).cloned() {
        lock_surf.with_pending_state(|ls| {
            ls.size = Some(Size::from((log_w.max(1) as u32, log_h.max(1) as u32)));
        });
        lock_surf.send_configure();
    }

    crate::output_view::remember_rotation(&s.output, s.view.rotation);
    s.output.change_current_state(
        mode_update,
        None,
        Some(Scale::Fractional(scale)),
        Some((loc_x, loc_y).into()),
    );
    if let Some(mode) = mode_update {
        s.output.set_preferred(mode);
    }
    if extends {
        state.space.map_output(&s.output, (loc_x, loc_y));
    }

    let mut lmap = smithay::desktop::layer_map_for_output(&s.output);
    lmap.arrange();
    for layer in lmap.layers() {
        let wl_surf = layer.wl_surface();
        smithay::wayland::compositor::with_states(wl_surf, |states| {
            smithay::wayland::fractional_scale::with_fractional_scale(states, |fs| {
                fs.set_preferred_scale(scale);
            });
        });
        layer.layer_surface().send_configure();
    }

    s.full_damage_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
    s.flip_pending = None;
    s.pending_damage_buffers = 1;
    s.cursor_history.clear();
    s.extra_damage_history.clear();
    s.last_window_geometries.clear();
    s.window_redraw_shadow_blur.clear();
    s.dock_redraw_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 0 };
    s.damage_tracker = OutputDamageTracker::from_output(&s.output);
    (Point::from((loc_x, loc_y)), scale)
}

/// Los últimos fotogramas de las pantallas que otras duplican.
fn mirror_sources(surfaces: &[DrmOutputSurface]) -> Vec<crate::output_view::Source> {
    let wanted: Vec<&str> = surfaces.iter().filter_map(|s| s.view.mirror_of.as_deref()).collect();
    surfaces
        .iter()
        .filter(|s| wanted.contains(&s.output.name().as_str()))
        .filter_map(|s| s.view.source(s.output.name(), s.frame_shows_desktop))
        .collect()
}

/// Enseña en una duplicada el último fotograma de la otra.
fn show_mirror(
    s: &mut DrmOutputSurface,
    source: &crate::output_view::Source,
    renderer: &mut GlesRenderer,
    wait: bool,
) {
    // Si falla se espera al siguiente: reintentar el mismo no serviría de nada.
    s.view.seen(source);
    let mut dmabuf = match s.surface.next_buffer() {
        Ok((dmabuf, _)) => dmabuf,
        Err(err) => return warn!("Buffer no disponible para duplicar en {}: {err:?}", s.output.name()),
    };
    if let Err(err) = s.view.copy(renderer, source, &mut dmabuf, wait) {
        warn!("No se pudo duplicar en {}: {err:?}", s.output.name());
    }
    s.apply_vrr(false);
    match s.surface.queue_buffer(None, None, ()) {
        Ok(()) => {
            s.flip_pending = Some(Instant::now());
            s.frame_shows_desktop = source.shows_desktop;
        }
        Err(err) => {
            warn!("Error al encolar la duplicada de {}: {err:?}", s.output.name());
            let _ = s.surface.frame_submitted();
            s.flip_pending = is_flip_busy(&err).then(Instant::now);
        }
    }
}

fn reconcile_drm_outputs(
    drm_device: &mut DrmDevice,
    gbm_device: &GbmDevice<DrmDeviceFd>,
    renderer: &mut GlesRenderer,
    shared_surfaces: &Arc<Mutex<Vec<DrmOutputSurface>>>,
    state: &mut MalusState,
) -> Option<DisplaysConfig> {
    let res_handles = match drm_device.resource_handles() {
        Ok(res) => res,
        Err(err) => {
            warn!("No se pudieron leer resource_handles en hotplug DRM: {err:?}");
            return None;
        }
    };
    let mut displays_cfg = DisplaysConfig::load();
    let mut connected_list = scan_connected_drm_connectors(drm_device, &res_handles, &displays_cfg);
    // Retirar la integrada como en una desconexión física: migra ventanas,
    // puntero y barra, y conserva el perfil para cuando vuelva a abrirse.
    // No retirar nunca la última salida si desaparece el monitor externo.
    if state.sleep.lid.external_only && shared_surfaces.lock().is_ok_and(|surfs| {
        connected_list.iter().any(|(handle, info, name, _)| {
            !malus_de_common::config::is_builtin_connector_name(name)
                && !info.modes().is_empty()
                && surfs.iter().any(|s| s.connector == *handle)
        })
    }) {
        connected_list.retain(|(_, _, name, _)| !malus_de_common::config::is_builtin_connector_name(name));
    }
    let connected_handles: HashSet<connector::Handle> =
        connected_list.iter().map(|(h, ..)| *h).collect();

    let mut removed_outputs = Vec::new();
    let (has_added, surviving_primary_connector) = {
        let Ok(mut surfs) = shared_surfaces.lock() else {
            return None;
        };
        if connected_list.is_empty() && !surfs.is_empty() {
            warn!("Hotplug DRM reportó 0 conectores momentáneamente; conservando salidas activas.");
            return None;
        }
        let existing_handles: HashSet<connector::Handle> =
            surfs.iter().map(|s| s.connector).collect();
        let any_added = connected_handles
            .iter()
            .any(|h| !existing_handles.contains(h));
        let any_removed = surfs
            .iter()
            .any(|s| !connected_handles.contains(&s.connector));
        if !any_added && !any_removed {
            return None;
        }

        let active_primary_name = state.primary_output().map(|o| o.name());
        let mut remaining = Vec::with_capacity(surfs.len());
        for surf in surfs.drain(..) {
            if connected_handles.contains(&surf.connector) {
                remaining.push(surf);
            } else {
                removed_outputs.push(surf);
            }
        }
        let pinned_primary = if any_added && !remaining.is_empty() {
            active_primary_name
                .filter(|name| remaining.iter().any(|s| s.output.name() == *name))
                .or_else(|| remaining.first().map(|s| s.output.name()))
        } else {
            None
        };
        *surfs = remaining;
        (any_added, pinned_primary)
    };

    let mut retired = Retired::default();
    for removed in removed_outputs {
        info!("🔌 Monitor físico desconectado: {}", removed.output.name());
        take_off_desktop(&removed.output, state, !connected_list.is_empty(), &mut retired);
        let DrmOutputSurface {
            hdr,
            global,
            surface,
            hw_cursor,
            ..
        } = removed;
        drop(hw_cursor);
        drop(hdr);
        drop(surface);
        retired.globals.extend(global);
    }

    sync_displays_config_from_connectors_with_pinned_primary(
        &connected_list,
        &mut displays_cfg,
        surviving_primary_connector.as_deref(),
    );
    connected_list.sort_by_key(|(_, _, name, _)| {
        !displays_cfg
            .find_for_connector(name)
            .map(|output| output.primary)
            .unwrap_or(false)
    });

    if let Ok(mut surfs) = shared_surfaces.lock() {
        if has_added {
            let mut used_crtcs: HashSet<crtc::Handle> = surfs.iter().map(|s| s.crtc).collect();
            let existing_handles: HashSet<connector::Handle> =
                surfs.iter().map(|s| s.connector).collect();
            let mut next_auto_x = 0;
            for (conn_handle, conn_info, conn_name, _) in &connected_list {
                if existing_handles.contains(conn_handle) {
                    continue;
                }
                if let Some(new_surf) = create_drm_output_surface_for_connector(
                    drm_device,
                    gbm_device,
                    renderer,
                    &res_handles,
                    *conn_handle,
                    conn_info,
                    conn_name,
                    &displays_cfg,
                    &mut used_crtcs,
                    &mut next_auto_x,
                    state,
                ) {
                    surfs.push(new_surf);
                }
            }
        }

        surfs.sort_by_key(|s| {
            !displays_cfg
                .find_for_connector(&s.output.name())
                .is_some_and(|o| o.primary)
        });
        let mut auto_x = 0;
        for s in surfs.iter_mut() {
            apply_output_config_to_surface(s, &displays_cfg, state, &mut auto_x, &mut retired);
            let _ = apply_drm_crtc_brightness_to_surface(drm_device, s, &displays_cfg);
            s.background_dirty = true;
        }
        vrr::publish(&mut surfs, &mut displays_cfg);
    }

    state.relocate_primary_shell_layers_for_config(&displays_cfg, retired.layers);
    state.migrate_orphaned_windows_and_pointer();
    if state.auto_tiling_enabled {
        state.relayout_auto_tiling();
    }
    for global in retired.globals {
        state.display_handle.remove_global::<MalusState>(global);
    }
    if let Ok(mut surfs) = shared_surfaces.lock() {
        for s in surfs.iter_mut() {
            s.full_damage_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
            s.pending_damage_buffers = 1;
            s.dock_redraw_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 0 };
            s.background_dirty = true;
        }
    }
    let _ = state.display_handle.flush_clients();
    state
        .ipc_broadcaster
        .broadcast(&IpcMessage::ReloadDisplaysConfig);
    Some(displays_cfg)
}

fn cursor_names_for_icon(icon: smithay::input::pointer::CursorIcon) -> &'static [&'static str] {
    use smithay::input::pointer::CursorIcon;
    match icon {
        CursorIcon::NResize | CursorIcon::NsResize => &[
            "n-resize",
            "ns-resize",
            "sb_v_double_arrow",
            "v_double_arrow",
            "size_ver",
            "top_side",
        ],
        CursorIcon::SResize => &[
            "s-resize",
            "ns-resize",
            "sb_v_double_arrow",
            "v_double_arrow",
            "size_ver",
            "bottom_side",
        ],
        CursorIcon::EResize | CursorIcon::EwResize => &[
            "e-resize",
            "ew-resize",
            "sb_h_double_arrow",
            "h_double_arrow",
            "size_hor",
            "right_side",
        ],
        CursorIcon::WResize => &[
            "w-resize",
            "ew-resize",
            "sb_h_double_arrow",
            "h_double_arrow",
            "size_hor",
            "left_side",
        ],
        CursorIcon::NwResize | CursorIcon::NwseResize => &[
            "nw-resize",
            "nwse-resize",
            "bd_double_arrow",
            "size_fdiag",
            "top_left_corner",
        ],
        CursorIcon::SeResize => &[
            "se-resize",
            "nwse-resize",
            "bd_double_arrow",
            "size_fdiag",
            "bottom_right_corner",
        ],
        CursorIcon::NeResize | CursorIcon::NeswResize => &[
            "ne-resize",
            "nesw-resize",
            "fd_double_arrow",
            "size_bdiag",
            "top_right_corner",
        ],
        CursorIcon::SwResize => &[
            "sw-resize",
            "nesw-resize",
            "fd_double_arrow",
            "size_bdiag",
            "bottom_left_corner",
        ],
        CursorIcon::Pointer => &["pointer", "hand2", "hand1", "pointing_hand"],
        CursorIcon::Text => &["text", "xterm", "ibeam"],
        CursorIcon::Crosshair => &["crosshair", "cross", "tcross"],
        CursorIcon::Grab => &["grab", "openhand"],
        CursorIcon::Grabbing => &["grabbing", "closedhand", "fleur"],
        _ => &["default", "left_ptr", "arrow"],
    }
}

const EMBEDDED_MACOS_LEFT_PTR: &[u8] =
    include_bytes!("../../../../assets/cursors/macOS/cursors/left_ptr");

fn parse_xcursor_bytes_to_texture(
    renderer: &mut GlesRenderer,
    content: &[u8],
    cursor_size: u32,
) -> Option<ThemedCursor> {
    let images = xcursor::parser::parse_xcursor(content)?;
    let best = images
        .iter()
        .min_by_key(|image| (image.size.abs_diff(cursor_size), image.size < cursor_size))?;
    let size = Size::from((best.width as i32, best.height as i32));
    let texture = renderer
        .import_memory(&best.pixels_rgba, Fourcc::Argb8888, size, false)
        .ok()?;
    Some(ThemedCursor {
        texture,
        argb: best.pixels_rgba.clone(),
        size: best.size,
        width: best.width as i32,
        height: best.height as i32,
        xhot: best.xhot as i32,
        yhot: best.yhot as i32,
    })
}

/// La cámara de la herramienta de captura, dibujada al doble para que se vea nítida en cualquier escala.
fn load_camera_cursor(renderer: &mut GlesRenderer, cursor_size: u32) -> Option<ThemedCursor> {
    let size = cursor_size * 2;
    let (argb, (width, height), (xhot, yhot)) = crate::screenshot_ui::camera_cursor(size)?;
    let texture = renderer
        .import_memory(&argb, Fourcc::Argb8888, Size::from((width, height)), false)
        .ok()?;
    Some(ThemedCursor { texture, argb, size, width, height, xhot, yhot })
}

fn load_cursor_texture_by_names(
    renderer: &mut GlesRenderer,
    theme: &str,
    cursor_size: u32,
    names: &[&str],
) -> Option<ThemedCursor> {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let mut icon_dirs = vec![
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/cursors").to_string(),
        malus_de_common::paths::data_dir().join("cursors").to_string_lossy().into_owned(),
        format!("{}/.icons", home),
        format!("{}/.local/share/icons", home),
        "/usr/share/icons".to_string(),
        "/usr/share/pixmaps".to_string(),
    ];
    if let Ok(xcursor_path) = std::env::var("XCURSOR_PATH") {
        icon_dirs.extend(
            xcursor_path
                .split(':')
                .filter(|dir| !dir.is_empty())
                .map(str::to_string),
        );
    }
    let primary_theme = if theme.is_empty() || theme == "default" || theme == "Adwaita" {
        "macOS"
    } else {
        theme
    };
    let mut theme_candidates = vec![primary_theme];
    for fallback in [
        "macOS",
        "macOS-White",
        "Adwaita",
        "default",
        "AdwaitaLegacy",
    ] {
        if !theme_candidates.contains(&fallback) {
            theme_candidates.push(fallback);
        }
    }
    let possible_paths = theme_candidates
        .iter()
        .flat_map(|candidate_theme| {
            let dirs = &icon_dirs;
            dirs.iter().flat_map(move |dir| {
                names
                    .iter()
                    .map(move |name| format!("{}/{}/cursors/{}", dir, candidate_theme, name))
            })
        })
        .collect::<Vec<_>>();

    for path in &possible_paths {
        if let Ok(content) = std::fs::read(path) {
            if let Some(cur) = parse_xcursor_bytes_to_texture(renderer, &content, cursor_size) {
                return Some(cur);
            }
        }
    }

    // Si algún nombre de cursor específico falla o no existe en el tema, usar siempre el cursor macOS integrado
    for dir in &icon_dirs {
        for fallback_name in ["default", "left_ptr", "arrow"] {
            let macos_fallback_path = format!("{}/macOS/cursors/{}", dir, fallback_name);
            if let Ok(content) = std::fs::read(&macos_fallback_path) {
                if let Some(cur) = parse_xcursor_bytes_to_texture(renderer, &content, cursor_size) {
                    return Some(cur);
                }
            }
        }
    }

    parse_xcursor_bytes_to_texture(renderer, EMBEDDED_MACOS_LEFT_PTR, cursor_size)
}

fn create_cursor_texture(
    renderer: &mut GlesRenderer,
    theme: &str,
    cursor_size: u32,
) -> Option<ThemedCursor> {
    if let Some(cur) = load_cursor_texture_by_names(
        renderer,
        theme,
        cursor_size,
        &["default", "left_ptr", "arrow"],
    ) {
        return Some(cur);
    }

    if let Some(cur) =
        parse_xcursor_bytes_to_texture(renderer, EMBEDDED_MACOS_LEFT_PTR, cursor_size)
    {
        return Some(cur);
    }

    warn!(
        "No se encontró el cursor predeterminado del tema '{}'; usando el cursor de respaldo",
        theme
    );
    let w = 16;
    let h = 16;
    let mut data = vec![0u8; w * h * 4];
    let pattern = [
        "X               ",
        "XX              ",
        "X.X             ",
        "X..X            ",
        "X...X           ",
        "X....X          ",
        "X.....X         ",
        "X......X        ",
        "X.......X       ",
        "X.....XXXX      ",
        "X..X..X         ",
        "X.X X..X        ",
        "XX   X..X       ",
        "X     X..X      ",
        "       XX       ",
        "                ",
    ];

    for (y, row) in pattern.iter().enumerate() {
        for (x, ch) in row.chars().enumerate() {
            let idx = (y * w + x) * 4;
            match ch {
                'X' => {
                    data[idx] = 0;
                    data[idx + 1] = 0;
                    data[idx + 2] = 0;
                    data[idx + 3] = 255;
                }
                '.' => {
                    data[idx] = 255;
                    data[idx + 1] = 255;
                    data[idx + 2] = 255;
                    data[idx + 3] = 255;
                }
                _ => {}
            }
        }
    }

    let size = Size::from((w as i32, h as i32));
    let texture = renderer
        .import_memory(&data, Fourcc::Argb8888, size, false)
        .ok()?;
    Some(ThemedCursor {
        texture,
        argb: data,
        size: 16,
        width: 16,
        height: 16,
        xhot: 0,
        yhot: 0,
    })
}

/// Genera las 4 texturas de recorte squircle (n=4.2) para esquinas de pantalla estilo display moderno
pub fn create_squircle_corner_textures(
    renderer: &mut GlesRenderer,
    radius_px: i32,
) -> Option<[GlesTexture; 4]> {
    let r = radius_px.max(2);
    let mut corners = Vec::with_capacity(4);
    let n = 4.2f64;
    let inv_n = 1.0 / n;

    for corner in 0..4 {
        let mut data = vec![0u8; (r * r * 4) as usize];
        let r_f = r as f64;

        for y in 0..r {
            for x in 0..r {
                let idx = ((y * r + x) * 4) as usize;
                let (u, v) = match corner {
                    0 => (r_f - (x as f64 + 0.5), r_f - (y as f64 + 0.5)), // Superior Izquierda
                    1 => (x as f64 + 0.5, r_f - (y as f64 + 0.5)),         // Superior Derecha
                    2 => (r_f - (x as f64 + 0.5), y as f64 + 0.5),         // Inferior Izquierda
                    _ => (x as f64 + 0.5, y as f64 + 0.5),                 // Inferior Derecha
                };

                let dist_px = (u.powf(n) + v.powf(n)).powf(inv_n) - r_f;
                let alpha = (dist_px + 0.5).clamp(0.0, 1.0);

                if alpha > 0.0 {
                    let a_byte = (alpha * 255.0).round() as u8;
                    data[idx] = 0;
                    data[idx + 1] = 0;
                    data[idx + 2] = 0;
                    data[idx + 3] = a_byte;
                }
            }
        }

        let size = Size::from((r, r));
        let tex = match renderer.import_memory(&data, Fourcc::Abgr8888, size, false) {
            Ok(t) => t,
            Err(e) => {
                warn!(
                    "❌ [Squircle Corners] Error al importar memoria en OpenGL (esquina {}): {:?}",
                    corner, e
                );
                return None;
            }
        };
        corners.push(tex);
    }

    let arr: [GlesTexture; 4] = corners.try_into().ok()?;
    info!("✅ [Squircle Corners] 4 texturas de recorte squircle (n=4.2) creadas exitosamente para radio {} px", r);
    Some(arr)
}

fn find_layer_under_layer(
    state: &MalusState,
    point: Point<f64, Logical>,
    target_layer: Layer,
) -> Option<(
    smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    Point<f64, Logical>,
    String,
    bool,
)> {
    for output in state.space.outputs() {
        let Some(output_geo) = state.space.output_geometry(output) else {
            continue;
        };
        if !output_geo.to_f64().contains(point) {
            continue;
        }
        let output_local_point = point - output_geo.loc.to_f64();
        let layer_map = smithay::desktop::layer_map_for_output(output);
        let widgets_shown = state.desktop_widgets_alpha(&output.name()) > 0.5;
        for layer in &crate::desktop_widgets::layers_under(&layer_map, target_layer, output_local_point, widgets_shown) {
            if let Some(geo) = layer_map.layer_geometry(layer) {
                let local_point = output_local_point - geo.loc.to_f64();
                let surface_hit = if !state.active_popups.is_empty() {
                    layer.surface_under(local_point, smithay::desktop::WindowSurfaceType::POPUP)
                } else {
                    None
                };
                let surface_hit = surface_hit.or_else(|| {
                    if crate::state::is_top_bar_namespace(&layer.namespace())
                        && local_point.y >= (geo.size.h as f64).max(36.0)
                    {
                        None
                    } else {
                        layer.surface_under(
                            local_point,
                            smithay::desktop::WindowSurfaceType::TOPLEVEL,
                        )
                    }
                });

                if let Some((surf, sub_loc)) = surface_hit {
                    return Some((
                        surf,
                        (output_geo.loc + geo.loc + sub_loc).to_f64(),
                        layer.namespace().to_string(),
                        layer.can_receive_keyboard_focus(),
                    ));
                }
            }
        }
    }
    None
}

pub(crate) fn find_layer_under(
    state: &MalusState,
    point: Point<f64, Logical>,
) -> Option<(
    smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    Point<f64, Logical>,
    String,
    bool,
)> {
    if state.is_session_locked() {
        for output in state.space.outputs() {
            let Some(output_geo) = state.space.output_geometry(output) else {
                continue;
            };
            if !output_geo.to_f64().contains(point) {
                continue;
            }
            if let Some(ls) = state.authorized_ext_lock_surface_for_output(&output.name()) {
                return Some((
                    ls.wl_surface().clone(),
                    output_geo.loc.to_f64(),
                    "ext-session-lock".to_string(),
                    true,
                ));
            }
            let layer_map = smithay::desktop::layer_map_for_output(output);
            let matched = layer_map
                .layers()
                .rev()
                .find(|l| l.namespace() == "malus-lock")
                .and_then(|layer| {
                    layer_map.layer_geometry(layer).and_then(|geo| {
                        let local_point = point - output_geo.loc.to_f64() - geo.loc.to_f64();
                        layer
                            .surface_under(
                                local_point,
                                smithay::desktop::WindowSurfaceType::TOPLEVEL
                                    | smithay::desktop::WindowSurfaceType::SUBSURFACE,
                            )
                            .map(|(surf, sub_loc)| {
                                (
                                    surf,
                                    (output_geo.loc + geo.loc + sub_loc).to_f64(),
                                    layer.namespace().to_string(),
                                    layer.can_receive_keyboard_focus(),
                                )
                            })
                    })
                });
            if let Some(hit) = matched {
                return Some(hit);
            }
        }
        return None;
    }

    if let Some(hit) = find_layer_under_layer(state, point, Layer::Overlay) {
        return Some(hit);
    }

    // Para Layer::Top (Top Bar, Dock): si el monitor donde cae el puntero tiene una ventana
    // en pantalla completa, Layer::Top queda por debajo de esa ventana (wlr-layer-shell spec).
    let output_has_fullscreen = state
        .space
        .outputs()
        .find(|o| {
            state
                .space
                .output_geometry(o)
                .map(|g| g.to_f64().contains(point))
                .unwrap_or(false)
        })
        .map(|o| state.has_fullscreen_window_on_output(o))
        .unwrap_or(false);

    if !output_has_fullscreen {
        if let Some(hit) = find_layer_under_layer(state, point, Layer::Top) {
            return Some(hit);
        }
    }
    None
}

fn find_layer_popup_under(
    state: &MalusState,
    point: Point<f64, Logical>,
) -> Option<(
    smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    Point<f64, Logical>,
    String,
)> {
    if state.active_popups.is_empty() {
        return None;
    }
    for output in state.space.outputs() {
        let Some(output_geo) = state.space.output_geometry(output) else {
            continue;
        };
        if !output_geo.to_f64().contains(point) {
            continue;
        }
        let output_local_point = point - output_geo.loc.to_f64();
        let layer_map = smithay::desktop::layer_map_for_output(output);
        for layer in layer_map.layers() {
            if let Some(geo) = layer_map.layer_geometry(layer) {
                let local_point = output_local_point - geo.loc.to_f64();
                if let Some((surf, sub_loc)) =
                    layer.surface_under(local_point, smithay::desktop::WindowSurfaceType::POPUP)
                {
                    return Some((
                        surf,
                        (output_geo.loc + geo.loc + sub_loc).to_f64(),
                        layer.namespace().to_string(),
                    ));
                }
            }
        }
    }
    None
}

fn clamp_pointer_location(
    state: &MalusState,
    mut point: Point<f64, Logical>,
) -> Point<f64, Logical> {
    let geos: Vec<Rectangle<i32, Logical>> = state
        .space
        .outputs()
        .filter_map(|o| state.space.output_geometry(o))
        .collect();

    if geos.is_empty() {
        point.x = point.x.clamp(0.0, 1919.0);
        point.y = point.y.clamp(0.0, 1079.0);
        return point;
    }

    // Si el punto ya cae dentro de cualquier monitor activo, permitir movimiento directo
    for geo in &geos {
        if geo.to_f64().contains(point) {
            return point;
        }
    }

    // Acotar coordenada X global al rango combinado de todos los monitores
    let min_x = geos
        .iter()
        .map(|g| g.loc.x as f64)
        .fold(f64::INFINITY, f64::min);
    let max_x = geos
        .iter()
        .map(|g| (g.loc.x + g.size.w) as f64)
        .fold(f64::NEG_INFINITY, f64::max);
    point.x = point.x.clamp(min_x, (max_x - 1.0).max(min_x));

    // Encontrar el monitor que cubre esta franja horizontal X (o el más cercano en X)
    // y acotar Y estrictamente al borde superior/inferior real de ese monitor para evitar zonas muertas
    let target_geo = geos
        .iter()
        .find(|g| {
            let x0 = g.loc.x as f64;
            let x1 = (g.loc.x + g.size.w) as f64;
            point.x >= x0 && point.x < x1
        })
        .or_else(|| {
            geos.iter().min_by(|a, b| {
                let da = if point.x < a.loc.x as f64 {
                    a.loc.x as f64 - point.x
                } else {
                    point.x - (a.loc.x + a.size.w) as f64
                };
                let db = if point.x < b.loc.x as f64 {
                    b.loc.x as f64 - point.x
                } else {
                    point.x - (b.loc.x + b.size.w) as f64
                };
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
        });

    if let Some(geo) = target_geo {
        let y0 = geo.loc.y as f64;
        let y1 = ((geo.loc.y + geo.size.h) as f64 - 1.0).max(y0);
        point.y = point.y.clamp(y0, y1);
    }

    point
}

/// El puntero se mueve `dx`, `dy`, venga de un ratón o del teclado numérico.
pub(crate) fn relative_pointer_motion(state: &mut MalusState, dx: f64, dy: f64, time: u32) {
    let delta = (dx, dy).into();
    device_motion(state, smithay::input::pointer::RelativeMotionEvent {
        delta, delta_unaccel: delta, utime: u64::from(time) * 1000,
    });
}

fn device_motion(state: &mut MalusState, motion: smithay::input::pointer::RelativeMotionEvent) {
    let (dx, dy) = (motion.delta.x, motion.delta.y);
    let time = (motion.utime / 1000) as u32;
    state.touch_mouse.moved(dx.hypot(dy));
    if let Some(pointer) = state.seat.get_pointer() {
        let mut current_pos = pointer.current_location();
        current_pos.x += dx;
        current_pos.y += dy;
        if state.captured_motion(&pointer, current_pos, &motion) { return; }
        let bounds = state.spatial_desktop_bounds();
        let locked = state.is_session_locked();
        if let Some(trigger_msg) = state.spatial.handle_local_pointer_motion(
            dx,
            dy,
            current_pos,
            bounds,
            locked,
        ) {
            state.ipc_broadcaster.broadcast(&trigger_msg);
            return;
        }
        if state.spatial.is_capturing_universal_control() {
            return;
        }
        let point = clamp_pointer_location(state, current_pos);
        state.last_pointer_location = Some(point);
        state.shake_cursor.record_motion(
            dx,
            dy,
            Instant::now(),
            state.input_cfg.shake_to_find_cursor,
        );
        state.canopy.update_dock_drag_location(point);

        if state.canopy.is_open() {
            if let Some(spot_output_geo) = state.canopy_output_geometry() {
                state.canopy.update_pointer_motion(spot_output_geo, point);
            }
        }
        state.update_canopy_drag_dock_hover(point);
        let _ = state.handle_app_switcher_pointer_motion(point);

        if state.handle_screenshot_pointer_motion(point)
            || state.handle_expose_pointer_motion(point)
            || state.handle_stage_motion(point)
        {
            let serial = SERIAL_COUNTER.next_serial();
            pointer.motion(
                state,
                None,
                &MotionEvent {
                    location: point,
                    serial,
                    time,
                },
            );
            pointer.frame(state);
            return;
        }

        let (under_target, _, _, _) = resolve_target_under(state, point);

        let serial = SERIAL_COUNTER.next_serial();
        pointer.motion(
            state,
            under_target.clone(),
            &MotionEvent {
                location: point,
                serial,
                time,
            },
        );
        if !state.is_session_locked() {
            pointer.relative_motion(state, under_target, &motion);
        }
        state.pointer_focus_changed();
        pointer.frame(state);
        state.update_ssd_hover(point);
    }
}

/// Un botón del puntero, venga de un dispositivo o de un gesto.
#[derive(Clone, Copy)]
pub(crate) struct ButtonInput {
    pub button: u32,
    pub state: ButtonState,
    /// Milisegundos del reloj monótono, como los eventos de libinput.
    pub time: u32,
}

impl ButtonInput {
    fn button_code(self) -> u32 {
        self.button
    }

    fn state(self) -> ButtonState {
        self.state
    }

    fn time_msec(self) -> u32 {
        self.time
    }
}

/// Entrega un botón a lo que haya bajo el puntero.
pub(crate) fn pointer_button(state: &mut MalusState, event: ButtonInput) {
    let is_pressed_uc = event.state() == ButtonState::Pressed;
    if state
        .spatial
        .handle_local_pointer_button(event.button_code(), is_pressed_uc)
    {
        return;
    }
    if let Some(pointer) = state.seat.get_pointer() {
        let point = pointer.current_location();
        state.last_pointer_location = Some(point);
        let is_pressed = event.state() == ButtonState::Pressed;
        if state.hold_desktop_button(
            point,
            event.button_code(),
            is_pressed,
            event.time_msec(),
        ) {
            return;
        }

        let (under_target, layer_info, regular_win, is_popup) = resolve_target_under(state, point);

        let btn_serial = SERIAL_COUNTER.next_serial();
        if state.handle_screenshot_pointer_button(point, event.button_code(), event.state()) {
            return;
        }
        if state.handle_quick_note_peek_pointer_button(point, event.button_code(), is_pressed) {
            return;
        }
        if state.handle_expose_pointer_button(point, event.button_code(), is_pressed) {
            return;
        }
        if !is_pressed && state.handle_stage_button(point, event.button_code(), false) {
            return;
        }
        if is_pressed {
            if state.canopy.is_open() {
                if let Some(spot_output_geo) = state.canopy_output_geometry() {
                    if state.canopy.handle_pointer_button(
                        spot_output_geo,
                        point,
                        event.button_code(),
                    ) {
                        return;
                    }
                }
            }

            if state.handle_snap_layouts_pointer_button(point, event.button_code(), true) {
                return;
            }

            if state.handle_app_switcher_pointer_button(point, event.button_code(), true) {
                return;
            }
            if state.handle_show_desktop_press(point) {
                return;
            }

            if !state.is_session_locked() {
                let popup_parent_ns = if is_popup {
                    find_layer_popup_under(state, point).map(|(_, _, ns)| ns)
                } else {
                    None
                };
                state.dismiss_top_right_panels_for_pointer_press(
                    layer_info.as_ref().map(|(_, ns, _)| ns.as_str()),
                    popup_parent_ns.as_deref(),
                );
            }

            if state.handle_stage_button(point, event.button_code(), true) {
                return;
            }

            let clicked_on_popup = is_popup
                || under_target
                    .as_ref()
                    .map(|(s, _)| {
                        state.active_popups.iter().any(|p| p.wl_surface() == s)
                            || state.popups.find_popup(s).is_some()
                    })
                    .unwrap_or(false);

            if is_popup {
                if let Some((win, _, _, _)) = state.popup_under(point) {
                    let was_already_top = state.space.elements().last().map(|w| w == &win).unwrap_or(false);
                    if !was_already_top {
                        state.space.raise_element(&win, true);
                    }
                }
            }

            // Liberar grabs residuales / popups ANTES de sincronizar el foco de puntero
            // para que `pointer.motion` no entregue el evento a un grab antiguo.
            let pre_grab_serial = SERIAL_COUNTER.next_serial();
            state.prepare_pointer_press_grabs(
                clicked_on_popup,
                pre_grab_serial,
                event.time_msec(),
            );

            let focus_changed =
                pointer.current_focus().as_ref() != under_target.as_ref().map(|(s, _)| s);
            let motion_serial = SERIAL_COUNTER.next_serial();
            pointer.motion(
                state,
                under_target.clone(),
                &MotionEvent {
                    location: point,
                    serial: motion_serial,
                    time: event.time_msec(),
                },
            );
            if focus_changed {
                pointer.frame(state);
            }

            let (has_super, has_alt) = state
                .seat
                .get_keyboard()
                .map(|kb| {
                    let mods = kb.modifier_state();
                    (mods.logo, mods.alt)
                })
                .unwrap_or((false, false));

            if event.button_code() == 0x110
                && !has_super
                && !has_alt
                && layer_info.is_none()
                && !clicked_on_popup
                && !state.popup_grab_active()
            {
                if let Some((resize_win, edge, win_loc)) =
                    state.window_resize_edge_under(point)
                {
                    let was_already_top = state
                        .space
                        .elements()
                        .last()
                        .map(|w| w == &resize_win)
                        .unwrap_or(false);
                    if !was_already_top {
                        state.space.raise_element(&resize_win, true);
                    }
                    if let Some(surface) = resize_win.wl_surface() {
                        if let Some(keyboard) = state.seat.get_keyboard() {
                            if keyboard.current_focus().as_ref() != Some(surface.as_ref()) {
                                let kb_serial = SERIAL_COUNTER.next_serial();
                                keyboard.set_focus(
                                    state,
                                    Some(surface.clone().into_owned()),
                                    kb_serial,
                                );
                                state.notify_active_app(Some(&surface));
                            } else {
                                state.sync_window_activation(Some(surface.as_ref()));
                            }
                        }
                    }
                    let start_data = smithay::input::pointer::GrabStartData {
                        focus: None,
                        button: event.button_code(),
                        location: point,
                    };
                    let initial_window_size = resize_win.geometry().size;
                    let grab = crate::grabs::ResizeSurfaceGrab {
                        start_data,
                        window: resize_win.clone(),
                        edges: edge,
                        initial_window_location: win_loc,
                        initial_window_size,
                        last_window_size: initial_window_size,
                    };
                    state.ssd.grab_active = true;
                    state.ssd.cursor_override = true;
                    state.cursor_status =
                        smithay::input::pointer::CursorImageStatus::Named(
                            crate::grabs::cursor_icon_for_resize_edge(edge),
                        );
                    pointer.set_grab(
                        state,
                        grab,
                        btn_serial,
                        smithay::input::pointer::Focus::Clear,
                    );
                    pointer.button(
                        state,
                        &ButtonEvent {
                            button: event.button_code(),
                            state: event.state(),
                            serial: btn_serial,
                            time: event.time_msec(),
                        },
                    );
                    pointer.frame(state);
                    info!(
                        "📐 [ServerResize] Redimensión perimetral activada: edge={:?}, win={:?}",
                        edge,
                        resize_win.geometry()
                    );
                    return;
                }
            }

            if !has_super
                && !has_alt
                && layer_info.is_none()
                && !clicked_on_popup
                && state.handle_ssd_pointer_button(
                    point,
                    event.button_code(),
                    btn_serial,
                )
            {
                pointer.button(
                    state,
                    &ButtonEvent {
                        button: event.button_code(),
                        state: event.state(),
                        serial: btn_serial,
                        time: event.time_msec(),
                    },
                );
                pointer.frame(state);
                return;
            }

            // Escritorio vacío sin su ventana: se pide y recibirá esta pulsación.
            if under_target.is_none()
                && layer_info.is_none()
                && regular_win.is_none()
                && !clicked_on_popup
                && state.hold_desktop_press(
                    point,
                    event.button_code(),
                    event.time_msec(),
                )
            {
                return;
            }

            if let Some((surf, ns, can_kb)) = layer_info {
                if can_kb {
                    let kb_serial = SERIAL_COUNTER.next_serial();
                    state.set_keyboard_focus_with_sync(Some(surf), kb_serial);
                    if matches!(ns.as_str(), "malus-desktop-icons" | "malus-wallpaper")
                    {
                        state.notify_active_app(None);
                    }
                }
            } else if let Some(keyboard) = state.seat.get_keyboard() {
                if let Some((window, loc)) = regular_win {
                    let was_already_top = state.space.elements().last().map(|w| w == &window).unwrap_or(false);
                    if !was_already_top {
                        state.space.raise_element(&window, true);
                    }
                    if let Some(surface) = window.wl_surface() {
                        let was_focused =
                            keyboard.current_focus().as_ref() == Some(surface.as_ref());
                        let kb_serial = SERIAL_COUNTER.next_serial();
                        state.set_keyboard_focus_with_sync(
                            Some(surface.clone().into_owned()),
                            kb_serial,
                        );
                        if !was_focused {
                            state.notify_active_app(Some(&surface));
                        }
                    }

                    if !has_super && !has_alt && event.button_code() == 0x110 {
                        state.record_csd_close_click_hint(&window, point);
                    }

                    if (has_super || has_alt) && event.button_code() == 0x110 {
                        let start_data = smithay::input::pointer::GrabStartData {
                            focus: None,
                            button: event.button_code(),
                            location: point,
                        };
                        let is_snapped = window.toplevel().map(|t| {
                            let states = &t.current_state().states;
                            states.contains(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Maximized)
                                || states.contains(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::TiledLeft)
                                || states.contains(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::TiledRight)
                        }).unwrap_or(false);
                        let grab = crate::grabs::MoveSurfaceGrab {
                            start_data,
                            window: window.clone(),
                            initial_window_location: loc,
                            is_snapped,
                            has_dragged: false,
                            left_from: None,
                        };
                        state.ssd.grab_active = true;
                        state.moving_window_surface = window.wl_surface().map(|s| s.into_owned());
                        pointer.set_grab(state, grab, btn_serial, smithay::input::pointer::Focus::Clear);
                    }

                    if (has_super || has_alt) && event.button_code() == 0x111 {
                        let initial_window_location = loc;
                        let initial_window_size = window.geometry().size;
                        let rel_x = point.x - loc.x as f64;
                        let rel_y = point.y - loc.y as f64;
                        let w = initial_window_size.w as f64;
                        let h = initial_window_size.h as f64;
                        let is_right = rel_x >= w / 2.0;
                        let is_bottom = rel_y >= h / 2.0;
                        let edges = match (is_right, is_bottom) {
                            (true, true) => ResizeEdge::BottomRight,
                            (false, true) => ResizeEdge::BottomLeft,
                            (true, false) => ResizeEdge::TopRight,
                            (false, false) => ResizeEdge::TopLeft,
                        };
                        let start_data = smithay::input::pointer::GrabStartData {
                            focus: None,
                            button: event.button_code(),
                            location: point,
                        };
                        let grab = crate::grabs::ResizeSurfaceGrab {
                            start_data,
                            window: window.clone(),
                            edges,
                            initial_window_location,
                            initial_window_size,
                            last_window_size: initial_window_size,
                        };
                        state.ssd.grab_active = true;
                        state.ssd.cursor_override = true;
                        state.cursor_status =
                            smithay::input::pointer::CursorImageStatus::Named(
                                crate::grabs::cursor_icon_for_resize_edge(edges),
                            );
                        pointer.set_grab(state, grab, btn_serial, smithay::input::pointer::Focus::Clear);
                    }
                }
            }
        } else {
            let motion_serial = SERIAL_COUNTER.next_serial();
            pointer.motion(
                state,
                under_target.clone(),
                &MotionEvent {
                    location: point,
                    serial: motion_serial,
                    time: event.time_msec(),
                },
            );
            if state.canopy.is_open() {
                if let Some(spot_output_geo) = state.canopy_output_geometry() {
                    let dock_geo = state.dock_surface_geometry().map(|(geo, _)| geo);
                    if let Some(outcome) =
                        state.canopy.handle_pointer_button_release(
                            spot_output_geo,
                            point,
                            event.button_code(),
                            dock_geo,
                        )
                    {
                        state.update_canopy_drag_dock_hover(point);
                        state.handle_canopy_pointer_release(spot_output_geo, outcome);
                        return;
                    }
                }
            }
            if state.handle_snap_layouts_pointer_button(point, event.button_code(), false) {
                return;
            }
            if state.handle_app_switcher_pointer_button(point, event.button_code(), false) {
                return;
            }
            if event.button_code() == 0x110 && !pointer.is_grabbed() {
                if let Some((ref window, _)) = regular_win {
                    state.record_csd_close_click_hint(window, point);
                }
            }
            state.snap_preview = None;
        }

        pointer.button(
            state,
            &ButtonEvent {
                button: event.button_code(),
                state: event.state(),
                serial: btn_serial,
                time: event.time_msec(),
            },
        );
        if !pointer.is_grabbed() {
            state.snap_preview = None;
        }
        if is_pressed {
            state.rearm_popup_pointer_grab(btn_serial);
        }
        pointer.frame(state);
    }
}

pub(crate) fn resolve_target_under(
    state: &MalusState,
    point: Point<f64, Logical>,
) -> (
    Option<(
        smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        Point<f64, Logical>,
    )>,
    Option<(
        smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        String,
        bool,
    )>,
    Option<(smithay::desktop::Window, Point<i32, Logical>)>,
    bool,
) {
    let layer_hit = find_layer_under(state, point);
    if state.is_session_locked() {
        return if let Some((surf, focus_loc, ns, can_kb)) = layer_hit {
            (
                Some((surf.clone(), focus_loc)),
                Some((surf, ns, can_kb)),
                None,
                false,
            )
        } else {
            (None, None, None, false)
        };
    }
    // Los menús del escritorio y de las ventanas van por delante del Dock.
    let menu_over_dock = || match find_layer_popup_under(state, point) {
        Some((_, _, ns)) => !crate::state::is_dock_namespace(&ns),
        None => state.popup_under(point).is_some(),
    };
    let layer_hit = layer_hit.filter(|(_, _, ns, _)| !crate::state::is_dock_namespace(ns) || !menu_over_dock());
    if let Some((surf, focus_loc, ns, can_kb)) = layer_hit {
        (
            Some((surf.clone(), focus_loc)),
            Some((surf, ns, can_kb)),
            None,
            false,
        )
    } else if let Some((surf, focus_loc, _ns)) = find_layer_popup_under(state, point) {
        (Some((surf, focus_loc)), None, None, true)
    } else if let Some((_window, loc, surf, sub_loc)) = state.popup_under(point) {
        (Some((surf, (loc + sub_loc).to_f64())), None, None, true)
    } else if let Some((win, _edge, loc)) = state.window_resize_edge_under(point) {
        (None, None, Some((win, loc)), false)
    } else if let Some((win, loc, _, _, _, _)) = state.ssd_titlebar_under(point) {
        (None, None, Some((win, loc)), false)
    } else if let Some((window, loc)) = state.window_under(point) {
        let local_point = point - loc.to_f64();
        let target = window
            .surface_under(
                local_point,
                smithay::desktop::WindowSurfaceType::TOPLEVEL
                    | smithay::desktop::WindowSurfaceType::SUBSURFACE,
            )
            .map(|(surf, sub_loc)| (surf, (loc + sub_loc).to_f64()));
        (target, None, Some((window.clone(), loc)), false)
    } else if let Some((surf, focus_loc, ns, can_kb)) =
        find_layer_under_layer(state, point, Layer::Bottom)
            .or_else(|| find_layer_under_layer(state, point, Layer::Background))
    {
        (
            Some((surf.clone(), focus_loc)),
            Some((surf, ns, can_kb)),
            None,
            false,
        )
    } else {
        (None, None, None, false)
    }
}

pub fn run_drm() -> Result<()> {
    info!("============================================================");
    info!("🚀 MALUS DE: Iniciando en modo DRM/KMS nativo (Direct TTY/GDM)");
    info!("============================================================");

    let mut event_loop: EventLoop<MalusState> =
        EventLoop::try_new().context("Error al inicializar EventLoop de Calloop")?;
    let mut display: Display<MalusState> =
        Display::new().context("Error al crear Display Wayland")?;
    let mut state = MalusState::new(&display);
    state.reload_keyboard_prefs();

    // 1. Inicializar sesión de hardware (LibSeat / logind)
    let (mut session, notifier) = match LibSeatSession::new() {
        Ok(res) => res,
        Err(err) => {
            error!(
                "❌ Error fatal: no se pudo inicializar LibSeatSession: {:?}",
                err
            );
            eprintln!("⚠️ LibSeat no pudo tomar control del asiento TTY ({err:?}).");
            eprintln!("   Si estás dentro de una sesión gráfica existente, ejecuta Malus DE en modo anidado:");
            eprintln!("   malus-de-compositor --backend winit");
            anyhow::bail!("LibSeatSession initialization failed: {:?}", err);
        }
    };
    let seat_name = session.seat();
    info!("✅ Sesión de hardware activa en asiento: '{}'", seat_name);

    // 2. Detectar y abrir el mejor nodo DRM disponible vía LibSeat (probando todas las GPUs)
    let primary_candidate = primary_gpu(&seat_name).ok().flatten();
    let udev_candidates = all_gpus(&seat_name).unwrap_or_default();
    let dev_dri_candidates = scan_dev_dri_cards();
    let gpu_candidates = prioritize_drm_gpu_candidates(
        primary_candidate,
        udev_candidates,
        dev_dri_candidates,
        sysfs_drm_card_score,
    );
    info!(
        "🎮 Candidatos DRM detectados (orden de prioridad): {:?}",
        gpu_candidates
    );

    let (mut drm_device, drm_notifier, gbm_device, mut renderer, chosen_gpu) =
        open_first_working_drm_gpu(&mut session, &gpu_candidates)
            .context("Error al abrir nodo DRM mediante libseat")?;
    info!("🎮 GPU seleccionada y operativa: {:?}", chosen_gpu);

    let software_rendering = gl_renderer_name(&mut renderer)
        .is_some_and(|name| malus_de_common::software_rendering::is_software_renderer(&name));
    malus_de_common::software_rendering::announce(software_rendering);
    if software_rendering {
        warn!("🎨 Sin aceleración 3D: dibuja el procesador, sin transparencias por defecto");
    } else {
        info!("🎨 Renderer OpenGL ES acelerado por hardware listo");
    }

    // Obtener el dev_id del nodo DRM primario (/dev/dri/cardX) para filtrar eventos udev hotplug
    let primary_drm_dev_id =
        smithay::backend::drm::DrmNode::from_file(std::os::fd::AsFd::as_fd(&drm_device))
            .ok()
            .map(|node| node.dev_id());

    // Exponer protocolo Wayland zwp_linux_dmabuf_v1 para compartición zero-copy en GPU (Chrome, Firefox, Electron)
    let dmabuf_formats = renderer.dmabuf_formats();
    let drm_render_node =
        smithay::backend::drm::DrmNode::from_file(std::os::fd::AsFd::as_fd(&drm_device))
            .ok()
            .and_then(|node| {
                node.node_with_type(smithay::backend::drm::NodeType::Render)
                    .and_then(Result::ok)
                    .or(Some(node))
            });
    if let Some(render_node) = drm_render_node {
        match smithay::wayland::dmabuf::DmabufFeedbackBuilder::new(
            render_node.dev_id(),
            dmabuf_formats.iter().copied(),
        )
        .build()
        {
            Ok(default_feedback) => {
                let global = state
                    .dmabuf_state
                    .create_global_with_default_feedback::<MalusState>(
                        &state.display_handle,
                        &default_feedback,
                    );
                state.dmabuf_global = Some(global);
                info!(
                    "🚀 linux-dmabuf v5 (zero-copy GPU) habilitado en {:?}",
                    render_node
                );
            }
            Err(err) => {
                warn!(
                    "⚠️ No se pudo construir DmabufFeedback ({:?}); usando linux-dmabuf v3",
                    err
                );
                let global = state
                    .dmabuf_state
                    .create_global::<MalusState>(&state.display_handle, dmabuf_formats);
                state.dmabuf_global = Some(global);
            }
        }
    } else {
        let global = state
            .dmabuf_state
            .create_global::<MalusState>(&state.display_handle, dmabuf_formats);
        state.dmabuf_global = Some(global);
        info!("🚀 linux-dmabuf v3 (zero-copy GPU) habilitado");
    }

    let (mut cursor_theme, mut cursor_size) = malus_de_common::config::load_cursor_config();
    let mut cursor_texture = create_cursor_texture(&mut renderer, &cursor_theme, cursor_size);

    // 4. Configurar dispositivos de entrada (teclado con layout de InputConfig, por defecto 'latam', y puntero)
    let input_cfg = malus_de_common::config::InputConfig::load();
    let xkb_cfg = smithay::input::keyboard::XkbConfig {
        rules: "",
        model: &input_cfg.keyboard_model,
        layout: &input_cfg.keyboard_layout,
        variant: &input_cfg.keyboard_variant,
        options: input_cfg.keyboard_options.clone(),
    };
    let repeat_delay = input_cfg.keyboard_repeat_delay_ms.clamp(150, 1500);
    let repeat_rate = input_cfg.keyboard_repeat_rate.clamp(0, 100);
    let _keyboard = match state.seat.add_keyboard(xkb_cfg, repeat_delay, repeat_rate) {
        Ok(kb) => {
            info!(
                "⌨️ Teclado XKB inicializado: layout='{}' ({}), variant='{}', model='{}', repeat={}ms/{}Hz",
                input_cfg.keyboard_layout,
                input_cfg.layout_display_name(),
                input_cfg.keyboard_variant,
                input_cfg.keyboard_model,
                repeat_delay,
                repeat_rate
            );
            kb
        }
        Err(e) => {
            warn!(
                "⚠️ Falló carga de XKB layout '{}': {:?}. Usando fallback US.",
                input_cfg.keyboard_layout, e
            );
            state
                .seat
                .add_keyboard(Default::default(), repeat_delay, repeat_rate)
                .map_err(|e| anyhow::anyhow!("Error al inicializar teclado fallback: {e:?}"))?
        }
    };
    let _pointer = state.seat.add_pointer();
    let _touch = state.seat.add_touch();

    // 5. Descubrir conectores físicos y configurar superficies de pantalla
    let res_handles = drm_device
        .resource_handles()
        .context("Error al consultar resource handles de DRM")?;

    // Desactivar cualquier cursor por hardware residual de GDM o compositores previos en todos los CRTCs
    for &crtc_handle in res_handles.crtcs() {
        #[allow(deprecated)]
        if let Err(e) = drm_device
            .set_cursor::<smithay::reexports::drm::control::dumbbuffer::DumbBuffer>(
                crtc_handle,
                None,
            )
        {
            tracing::debug!(
                "Aviso al limpiar hardware cursor en CRTC {:?}: {:?}",
                crtc_handle,
                e
            );
        }
    }

    let mut displays_cfg = DisplaysConfig::load();
    let mut used_crtcs = HashSet::new();
    let mut surfaces = Vec::new();

    // Recopilar conectores conectados y ordenarlos de modo que el monitor primario sea el primero
    let mut connected_list =
        scan_connected_drm_connectors(&mut drm_device, &res_handles, &displays_cfg);
    sync_displays_config_from_connectors(&connected_list, &mut displays_cfg);

    // Monitor primario siempre en el índice 0 de state.space.outputs()
    connected_list.sort_by_key(|(_, _, name, _)| {
        !displays_cfg
            .find_for_connector(name)
            .map(|output| output.primary)
            .unwrap_or(false)
    });

    let mut next_auto_x: i32 = 0;
    for (conn_handle, conn_info, conn_name, _) in connected_list {
        if let Some(mut surface) = create_drm_output_surface_for_connector(
            &mut drm_device,
            &gbm_device,
            &mut renderer,
            &res_handles,
            conn_handle,
            &conn_info,
            &conn_name,
            &displays_cfg,
            &mut used_crtcs,
            &mut next_auto_x,
            &mut state,
        ) {
            let _ = apply_drm_crtc_brightness_to_surface(&drm_device, &mut surface, &displays_cfg);
            surfaces.push(surface);
        }
    }

    vrr::publish(&mut surfaces, &mut displays_cfg);
    let mut pq_shaders = surfaces.iter().find_map(|s| s.hdr.as_ref().map(|h| h.inputs.clone()));
    crate::color_management::update(&mut state, pq_shaders.is_some(), HashSet::new());
    if surfaces.is_empty() {
        warn!("⚠️ No se detectó ninguna pantalla activa conectada en DRM.");
    }

    // Centrar el puntero inmediatamente en el centro de la pantalla primaria para evitar coordenadas vacías
    let primary_center = state.primary_output().and_then(|primary| {
        let geo = state.space.output_geometry(&primary)?;
        Some(geo.loc.to_f64() + (geo.size.to_f64() / 2.0))
    });

    if let Some(center) = primary_center {
        state.last_pointer_location = Some(center);
        if let Some(pointer) = state.seat.get_pointer() {
            let serial = SERIAL_COUNTER.next_serial();
            pointer.motion(
                &mut state,
                None,
                &MotionEvent {
                    location: center,
                    serial,
                    time: 0,
                },
            );
            pointer.frame(&mut state);
            info!(
                "🎯 Puntero DRM inicializado en el centro de la pantalla: {:?}",
                center
            );
        }
    }

    // 6. Crear socket de escucha de clientes Wayland (wayland-1 .. 32)
    // Se crea una vez que los monitores están descubiertos, dimensionados y mapeados en Space
    let listener = ListeningSocket::bind_auto("wayland", 1..33)
        .map_err(|e| anyhow::anyhow!("Error al bindear socket de Wayland: {e:?}"))?;
    let socket_name = listener
        .socket_name()
        .unwrap()
        .to_string_lossy()
        .to_string();
    info!(
        "🌐 Socket Wayland escuchando activamente en: WAYLAND_DISPLAY={}",
        socket_name
    );
    std::env::set_var("WAYLAND_DISPLAY", &socket_name);
    state.socket_name = socket_name.clone();
    let _clipboard_manager = if state.greeter_mode {
        None
    } else {
        crate::state::spawn_session_start_thread(socket_name.clone(), true);
        crate::start_clipboard_manager(&socket_name)
    };
    let greeter_supervisor = crate::greeter_command()
        .map(|cmd| crate::GreeterSupervisor::start(&socket_name, cmd));

    let shared_surfaces = Arc::new(Mutex::new(surfaces));
    let surfaces_for_drm = shared_surfaces.clone();
    let surfaces_for_vt = shared_surfaces.clone();

    // 7. Inicializar Libinput para teclado y ratón
    let mut libinput_context = Libinput::new_with_udev(crate::trackpad::PadInterface::new(
        LibinputSessionInterface::<LibSeatSession>::from(session.clone()),
        state.trackpad.pads.clone(),
    ));
    if let Err(e) = libinput_context.udev_assign_seat(&seat_name) {
        warn!("Aviso al asignar asiento en libinput: {:?}", e);
    }
    let libinput_backend = LibinputInputBackend::new(libinput_context.clone());

    // 8. Registrar fuentes de eventos en el EventLoop de Calloop
    let loop_handle = event_loop.handle();
    // Contextos de seguridad de Flatpak (ADR 0024, A2).
    state.enable_security_context(loop_handle.clone());
    state.enable_idle_notify(loop_handle.clone());
    state.load_input_aids();
    if !state.greeter_mode {
        state.start_idle_dbus();
        state.enable_lock_on_sleep(&loop_handle);
    }

    if !state.greeter_mode {
        if let Err(err) = crate::backend::xwayland::start(loop_handle.clone(), &state.display_handle)
        {
            warn!("⚠️ XWayland no disponible en backend DRM: {err:#}");
        }
    }

    let session_active = Arc::new(AtomicBool::new(session.is_active()));
    let session_active_vt = session_active.clone();

    // Notificador de pausa / reactivación de sesión TTY (VT Switch)
    loop_handle
        .insert_source(
            notifier,
            move |event, &mut (), state: &mut MalusState| match event {
                SessionEvent::PauseSession => {
                    info!("⏸️ Sesión TTY pausada (VT switch away)");
                    session_active_vt.store(false, Ordering::Relaxed);
                    if let Ok(mut surfs) = surfaces_for_vt.lock() {
                        for hdr in surfs.iter_mut().filter_map(|s| s.hdr.as_mut()) {
                            hdr.pause();
                        }
                        for hw_cursor in surfs.iter_mut().filter_map(|s| s.hw_cursor.as_mut()) {
                            hw_cursor.invalidate();
                        }
                    }
                    libinput_context.suspend();
                }
                SessionEvent::ActivateSession => {
                    info!("▶️ Sesión TTY reactivada (VT switch back)");
                    session_active_vt.store(true, Ordering::Relaxed);
                    state.pending_drm_hotplug = true;
                    state.note_user_activity();
                    if let Err(e) = libinput_context.resume() {
                        error!("Error al reanudar libinput tras VT switch: {:?}", e);
                    }
                    if let Ok(mut surfs) = surfaces_for_vt.lock() {
                        for s in surfs.iter_mut() {
                            if let Some(hw_cursor) = s.hw_cursor.as_mut() {
                                hw_cursor.invalidate();
                            }
                            s.full_damage_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
                            s.flip_pending = None;
                            s.pending_damage_buffers = 1;
                            s.cursor_history.clear();
                            s.extra_damage_history.clear();
                            s.last_window_geometries.clear();
                            s.window_redraw_shadow_blur.clear();
                            s.dock_redraw_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 0 };
                        }
                    }
                }
            },
        )
        .map_err(|e| anyhow::anyhow!("Error al registrar notificador de sesión: {e:?}"))?;

    // Notificador de eventos de sincronización DRM (VBlank y Page Flip)
    loop_handle
        .insert_source(
            drm_notifier,
            move |event, _metadata, state: &mut MalusState| match event {
                DrmEvent::VBlank(crtc) => {
                    if let Ok(mut surfs) = surfaces_for_drm.lock() {
                        for s in surfs.iter_mut() {
                            if s.crtc == crtc {
                                let _ = s.surface.frame_submitted();
                                if let Some(submitted_at) = s.flip_pending.take() {
                                    s.screen_shows_desktop = s.frame_shows_desktop;
                                    if let Some(hw_cursor) = s.hw_cursor.as_mut() {
                                        hw_cursor.output_presented();
                                    }
                                    let refresh = s.output.current_mode().map_or(
                                        Duration::from_micros(16_667),
                                        |m| Duration::from_secs_f64(1000.0 / m.refresh.max(1) as f64),
                                    );
                                    state.frame_stats.frame_shown(submitted_at.elapsed(), refresh);
                                }
                            }
                        }
                    }
                }
                DrmEvent::Error(err) => {
                    warn!("Aviso en evento DRM: {:?}", err);
                }
            },
        )
        .map_err(|e| anyhow::anyhow!("Error al registrar notificador DRM: {e:?}"))?;

    // Notificador udev de conexión/desconexión en caliente de monitores (DRM hotplug)
    match UdevBackend::new(&seat_name) {
        Ok(udev_backend) => {
            if let Err(err) = loop_handle.insert_source(
                udev_backend,
                move |event, _, state: &mut MalusState| {
                    let matches_gpu = match event {
                        UdevEvent::Changed { device_id }
                        | UdevEvent::Added { device_id, .. }
                        | UdevEvent::Removed { device_id } => {
                            primary_drm_dev_id.is_none_or(|id| id == device_id)
                        }
                    };
                    if matches_gpu {
                        info!(
                            "🔌 Evento udev DRM recibido ({:?}); programando reconciliación de pantallas",
                            event
                        );
                        state.pending_drm_hotplug = true;
                    }
                },
            ) {
                warn!("No se pudo registrar UdevBackend para hotplug de monitores: {err:?}");
            }
        }
        Err(err) => {
            warn!("No se pudo inicializar UdevBackend para hotplug de monitores: {err:?}");
        }
    }

    // Despertar inmediatamente cuando algún cliente Wayland escriba commits o frame requests
    let display_poll_fd = display
        .backend()
        .poll_fd()
        .try_clone_to_owned()
        .context("No se pudo clonar fd de Wayland Display para calloop")?;
    loop_handle
        .insert_source(
            smithay::reexports::calloop::generic::Generic::new(
                display_poll_fd,
                smithay::reexports::calloop::Interest::READ,
                smithay::reexports::calloop::Mode::Level,
            ),
            |_readiness, _fd, _state| Ok(smithay::reexports::calloop::PostAction::Continue),
        )
        .map_err(|e| anyhow::anyhow!("Error al registrar Wayland Display en calloop: {e:?}"))?;

    // Despertar cuando un cliente nuevo se conecte: el `accept()` se hace en el bucle principal.
    let listener_fd = std::os::fd::AsFd::as_fd(&listener)
        .try_clone_to_owned()
        .context("No se pudo clonar fd del socket de escucha de Wayland")?;
    loop_handle
        .insert_source(
            smithay::reexports::calloop::generic::Generic::new(
                listener_fd,
                smithay::reexports::calloop::Interest::READ,
                smithay::reexports::calloop::Mode::Level,
            ),
            |_readiness, _fd, _state| Ok(smithay::reexports::calloop::PostAction::Continue),
        )
        .map_err(|e| anyhow::anyhow!("Error al registrar el socket de escucha en calloop: {e:?}"))?;

    // Despertar cuando llegue un mensaje IPC (Dock, barra superior, Ajustes...). Los mensajes
    // se siguen leyendo en `process_ipc_messages`; esto solo evita esperar a la siguiente vuelta.
    let (ipc_ping, ipc_ping_source) = smithay::reexports::calloop::ping::make_ping()
        .context("No se pudo crear el aviso de IPC para calloop")?;
    loop_handle
        .insert_source(ipc_ping_source, |_, _, _state| {})
        .map_err(|e| anyhow::anyhow!("Error al registrar el aviso de IPC en calloop: {e:?}"))?;
    state
        .ipc_broadcaster
        .set_wake_callback(move || ipc_ping.ping());

    // Despacho de eventos de Libinput con soporte para ratón, touchpad y atajos completos
    spawn_emergency_zap_watchdog(session_active, state.session_locked_flag.clone());
    let mut session_vt = session.clone();
    let libinput_devices: std::rc::Rc<std::cell::RefCell<Vec<LibinputDevice>>> =
        std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let libinput_devices_ev = libinput_devices.clone();

    loop_handle.insert_source(libinput_backend, move |event, _, state: &mut MalusState| {
        state.loop_last_activity = Instant::now();
        // Con la pantalla apagada, la tecla o el botón que la enciende no llega a las apps. Que
        // aparezca o desaparezca un dispositivo no cuenta: un monitor con USB lo hace al dormirse.
        let only_wakes = match &event {
            InputEvent::Keyboard { event } => state.idle_swallows_key(
                event.key_code().raw(),
                event.state() == smithay::backend::input::KeyState::Pressed,
            ),
            InputEvent::PointerButton { event } => state.idle_swallows_button(
                event.button_code(),
                event.state() == ButtonState::Pressed,
            ),
            InputEvent::PointerMotion { event } => {
                state.idle_ignores_motion(event.delta_x(), event.delta_y())
            }
            InputEvent::DeviceAdded { .. }
            | InputEvent::DeviceRemoved { .. }
            | InputEvent::SwitchToggle { .. } => false,
            _ => {
                state.note_user_activity();
                false
            }
        };
        if only_wakes {
            return;
        }
        match event {
            InputEvent::DeviceAdded { mut device } => {
                apply_libinput_device_config(&mut device, &state.input_cfg);
                state.watch_touch_mouse(device.sysname());
                libinput_devices_ev.borrow_mut().push(device);
            }
            InputEvent::DeviceRemoved { device } => {
                libinput_devices_ev.borrow_mut().retain(|d| d != &device);
            }
            InputEvent::Keyboard { event } => {
                let pressed = event.state() == smithay::backend::input::KeyState::Pressed;
                let Some(key_code) = state.translate_key(&event.device().name(), event.key_code(), pressed)
                else {
                    return;
                };
                if state.spatial.handle_local_key(key_code.raw(), pressed) {
                    return;
                }
                if state.access_keys.is_active() {
                    state.access_key(key_code.raw(), pressed);
                    return;
                }
                if let Some(keyboard) = state.seat.get_keyboard() {
                    crate::shortcuts::dispatch_keyboard_input(
                        state,
                        &keyboard,
                        key_code,
                        event.state(),
                        SERIAL_COUNTER.next_serial(),
                        event.time_msec(),
                        |vt| {
                            info!(
                                "🚨 [VT SWITCH] Solicitando cambio de terminal virtual a tty{} vía LibSeat",
                                vt
                            );
                            if let Err(err) = session_vt.change_vt(vt) {
                                error!("Error al cambiar a VT {}: {:?}", vt, err);
                            }
                        },
                        |reason| {
                            trigger_emergency_compositor_exit(reason);
                        },
                    );
                }
            }
            InputEvent::PointerMotion { event } => {
                device_motion(state, smithay::input::pointer::RelativeMotionEvent {
                    delta: event.delta(),
                    delta_unaccel: event.delta_unaccel(),
                    utime: event.time(),
                });
            }
            InputEvent::PointerMotionAbsolute { event } => {
                if let Some(pointer) = state.seat.get_pointer() {
                    let cur = pointer.current_location();
                    let output = state
                        .space
                        .outputs()
                        .find(|o| {
                            state
                                .space
                                .output_geometry(o)
                                .map(|g| g.to_f64().contains(cur))
                                .unwrap_or(false)
                        })
                        .or_else(|| state.space.outputs().next())
                        .cloned();

                    if let Some(output) = output {
                        let output_geo = state.space.output_geometry(&output).unwrap_or_default();
                        let mut point = turned_position(&event, output_geo.size, crate::output_view::rotation_of(&output));
                        point.x += output_geo.loc.x as f64;
                        point.y += output_geo.loc.y as f64;
                        let point = clamp_pointer_location(state, point);
                        let Some(motion) = state.absolute_motion(&pointer, point, event.time()) else { return };
                        state.last_pointer_location = Some(point);
                        state.shake_cursor.record_motion(
                            point.x - cur.x,
                            point.y - cur.y,
                            Instant::now(),
                            state.input_cfg.shake_to_find_cursor,
                        );
                        state.canopy.update_dock_drag_location(point);

                        if state.canopy.is_open() {
                            let spot_output_geo = state
                                .canopy_output_geometry()
                                .unwrap_or(output_geo);
                            state.canopy.update_pointer_motion(spot_output_geo, point);
                        }
                        state.update_canopy_drag_dock_hover(point);
                        let _ = state.handle_app_switcher_pointer_motion(point);

                        if state.handle_screenshot_pointer_motion(point)
                            || state.handle_expose_pointer_motion(point)
                            || state.handle_stage_motion(point)
                        {
                            let serial = SERIAL_COUNTER.next_serial();
                            pointer.motion(
                                state,
                                None,
                                &MotionEvent {
                                    location: point,
                                    serial,
                                    time: event.time_msec(),
                                },
                            );
                            pointer.frame(state);
                            return;
                        }

                        let (under_target, _, _, _) = resolve_target_under(state, point);

                        let serial = SERIAL_COUNTER.next_serial();
                        pointer.motion(
                            state,
                            under_target.clone(),
                            &MotionEvent {
                                location: point,
                                serial,
                                time: event.time_msec(),
                            },
                        );
                        if !state.is_session_locked() {
                            pointer.relative_motion(state, under_target, &motion);
                        }
                        state.pointer_focus_changed();
                        pointer.frame(state);
                        state.update_ssd_hover(point);
                    }
                }
            }
            InputEvent::PointerButton { event } => {
                let pressed = event.state() == ButtonState::Pressed;
                if let Some(button) = state.trackpad_button(&event.device().id(), event.button_code(), pressed) {
                    pointer_button(state, ButtonInput { button, state: event.state(), time: event.time_msec() });
                }
                if !pressed {
                    state.access_button_released();
                }
            }
            InputEvent::PointerAxis { event } => {
                if state.spatial.is_capturing_universal_control() {
                    let dx = event.amount(Axis::Horizontal).unwrap_or(0.0);
                    let dy = event.amount(Axis::Vertical).unwrap_or(0.0);
                    let disc_x = event.amount_v120(Axis::Horizontal).unwrap_or(0.0) as i32 / 120;
                    let disc_y = event.amount_v120(Axis::Vertical).unwrap_or(0.0) as i32 / 120;
                    if state.spatial.handle_local_pointer_axis(dx, dy, disc_x, disc_y) {
                        return;
                    }
                }
                if state.touch_mouse_swallows(&event.device().id(), event.amount(Axis::Horizontal)) {
                    return;
                }
                let held = state.seat.get_keyboard().map(|keyboard| keyboard.modifier_state());
                if held.is_some_and(|held| state.zoom.takes_wheel(&held)) {
                    state.zoom.turn_wheel(event.amount(Axis::Vertical).unwrap_or(0.0));
                    return;
                }
                if event.source() == AxisSource::Finger {
                    let (dx, dy) = (event.amount(Axis::Horizontal).unwrap_or(0.0), event.amount(Axis::Vertical).unwrap_or(0.0));
                    if state.trackpad_scroll(&event.device().id(), dx, dy) {
                        return;
                    }
                }
                if let Some(vertical) = event.amount(Axis::Vertical) {
                    if state.handle_app_switcher_axis(vertical) {
                        return;
                    }
                }
                if state.canopy.is_open() {
                    if let Some(vertical) = event.amount(Axis::Vertical) {
                        if vertical.abs() > 0.001 && state.canopy.handle_scroll(vertical) {
                            return;
                        }
                    }
                }
                if let Some(pointer) = state.seat.get_pointer() {
                    let mut frame = AxisFrame::new(event.time_msec()).source(event.source());
                    if let Some(horizontal) = event.amount(Axis::Horizontal) {
                        frame = frame.value(Axis::Horizontal, horizontal);
                        if horizontal == 0.0 && event.source() == AxisSource::Finger {
                            // Dedos fuera: con esto las aplicaciones siguen por inercia.
                            frame = frame.stop(Axis::Horizontal);
                        }
                        if let Some(discrete) = event.amount_v120(Axis::Horizontal) {
                            frame = frame.v120(Axis::Horizontal, discrete as i32);
                        }
                    }
                    if let Some(vertical) = event.amount(Axis::Vertical) {
                        frame = frame.value(Axis::Vertical, vertical);
                        if vertical == 0.0 && event.source() == AxisSource::Finger {
                            // Dedos fuera: con esto las aplicaciones siguen por inercia.
                            frame = frame.stop(Axis::Vertical);
                        }
                        if let Some(discrete) = event.amount_v120(Axis::Vertical) {
                            frame = frame.v120(Axis::Vertical, discrete as i32);
                        }
                    }
                    if event.amount(Axis::Horizontal).is_some()
                        || event.amount(Axis::Vertical).is_some()
                    {
                        pointer.axis(state, frame);
                        pointer.frame(state);
                    }
                }
            }
            InputEvent::GestureSwipeBegin { event } => {
                if !state.handle_gesture_swipe_begin(event.fingers()) {
                    if let Some(pointer) = state.seat.get_pointer() {
                        pointer.gesture_swipe_begin(
                            state,
                            &smithay::input::pointer::GestureSwipeBeginEvent {
                                serial: SERIAL_COUNTER.next_serial(),
                                time: event.time_msec(),
                                fingers: event.fingers(),
                            },
                        );
                    }
                }
            }
            InputEvent::GestureSwipeUpdate { event } => {
                if !state.handle_gesture_swipe_update(event.delta_x(), event.delta_y()) {
                    if let Some(pointer) = state.seat.get_pointer() {
                        pointer.gesture_swipe_update(
                            state,
                            &smithay::input::pointer::GestureSwipeUpdateEvent {
                                time: event.time_msec(),
                                delta: (event.delta_x(), event.delta_y()).into(),
                            },
                        );
                    }
                }
            }
            InputEvent::GestureSwipeEnd { event } => {
                if !state.handle_gesture_swipe_end(event.cancelled()) {
                    if let Some(pointer) = state.seat.get_pointer() {
                        pointer.gesture_swipe_end(
                            state,
                            &smithay::input::pointer::GestureSwipeEndEvent {
                                serial: SERIAL_COUNTER.next_serial(),
                                time: event.time_msec(),
                                cancelled: event.cancelled(),
                            },
                        );
                    }
                }
            }
            InputEvent::GesturePinchBegin { event } => {
                if !state.zoom.on_trackpad_pinch_begin(event.fingers())
                    && !state.handle_gesture_pinch_begin(event.fingers())
                    && (state.input_cfg.trackpad_pinch_zoom
                        || state.input_cfg.trackpad_rotate_gesture)
                {
                    if let Some(pointer) = state.seat.get_pointer() {
                        pointer.gesture_pinch_begin(
                            state,
                            &smithay::input::pointer::GesturePinchBeginEvent {
                                serial: SERIAL_COUNTER.next_serial(),
                                time: event.time_msec(),
                                fingers: event.fingers(),
                            },
                        );
                    }
                }
            }
            InputEvent::GesturePinchUpdate { event } => {
                if !state.zoom.on_trackpad_pinch_update(event.scale())
                    && !state.handle_gesture_pinch_update(event.scale())
                    && (state.input_cfg.trackpad_pinch_zoom
                        || state.input_cfg.trackpad_rotate_gesture)
                {
                    if let Some(pointer) = state.seat.get_pointer() {
                        pointer.gesture_pinch_update(
                            state,
                            &smithay::input::pointer::GesturePinchUpdateEvent {
                                time: event.time_msec(),
                                delta: (event.delta_x(), event.delta_y()).into(),
                                scale: if state.input_cfg.trackpad_pinch_zoom {
                                    event.scale()
                                } else {
                                    1.0
                                },
                                rotation: if state.input_cfg.trackpad_rotate_gesture {
                                    event.rotation()
                                } else {
                                    0.0
                                },
                            },
                        );
                    }
                }
            }
            InputEvent::GesturePinchEnd { event } => {
                if !state.zoom.on_trackpad_pinch_end(event.cancelled())
                    && !state.handle_gesture_pinch_end(event.cancelled())
                    && (state.input_cfg.trackpad_pinch_zoom
                        || state.input_cfg.trackpad_rotate_gesture)
                {
                    if let Some(pointer) = state.seat.get_pointer() {
                        pointer.gesture_pinch_end(
                            state,
                            &smithay::input::pointer::GesturePinchEndEvent {
                                serial: SERIAL_COUNTER.next_serial(),
                                time: event.time_msec(),
                                cancelled: event.cancelled(),
                            },
                        );
                    }
                }
            }
            InputEvent::GestureHoldBegin { event } => {
                if !state.zoom.on_trackpad_hold_begin(event.fingers(), Instant::now()) {
                    if let Some(pointer) = state.seat.get_pointer() {
                        pointer.gesture_hold_begin(
                            state,
                            &smithay::input::pointer::GestureHoldBeginEvent {
                                serial: SERIAL_COUNTER.next_serial(),
                                time: event.time_msec(),
                                fingers: event.fingers(),
                            },
                        );
                    }
                }
            }
            InputEvent::GestureHoldEnd { event } => {
                if !state.zoom.on_trackpad_hold_end(event.cancelled(), Instant::now()) {
                    if let Some(pointer) = state.seat.get_pointer() {
                        pointer.gesture_hold_end(
                            state,
                            &smithay::input::pointer::GestureHoldEndEvent {
                                serial: SERIAL_COUNTER.next_serial(),
                                time: event.time_msec(),
                                cancelled: event.cancelled(),
                            },
                        );
                    }
                }
            }
            InputEvent::TouchDown { event } => {
                if let Some(touch) = state.seat.get_touch() {
                    let output = state
                        .primary_output()
                        .or_else(|| state.space.outputs().next().cloned());
                    if let Some(output) = output {
                        let output_geo = state.space.output_geometry(&output).unwrap_or_default();
                        let mut point = turned_position(&event, output_geo.size, crate::output_view::rotation_of(&output));
                        point.x += output_geo.loc.x as f64;
                        point.y += output_geo.loc.y as f64;
                        let point = clamp_pointer_location(state, point);
                        state.last_pointer_location = Some(point);

                        let (under_target, layer_info, regular_win, _) =
                            resolve_target_under(state, point);
                        if let Some((ref win, _)) = regular_win {
                            let was_already_top = state
                                .space
                                .elements()
                                .last()
                                .map(|w| w == win)
                                .unwrap_or(false);
                            if !was_already_top {
                                state.space.raise_element(win, true);
                            }
                            if let Some(surface) = win.wl_surface() {
                                if let Some(keyboard) = state.seat.get_keyboard() {
                                    if keyboard.current_focus().as_ref() != Some(surface.as_ref()) {
                                        let kb_serial = SERIAL_COUNTER.next_serial();
                                        keyboard.set_focus(
                                            state,
                                            Some(surface.clone().into_owned()),
                                            kb_serial,
                                        );
                                        state.notify_active_app(Some(&surface));
                                    } else {
                                        state.sync_window_activation(Some(surface.as_ref()));
                                    }
                                }
                            }
                        } else if let Some((ref surf, _, can_kb)) = layer_info {
                            if can_kb {
                                if let Some(keyboard) = state.seat.get_keyboard() {
                                    if keyboard.current_focus().as_ref() != Some(surf) {
                                        let kb_serial = SERIAL_COUNTER.next_serial();
                                        keyboard.set_focus(state, Some(surf.clone()), kb_serial);
                                    }
                                }
                            }
                        } else if under_target.is_none()
                            && state.hold_desktop_press(point, 0x110, event.time_msec())
                        {
                            // El toque llega al escritorio vacío como un clic.
                            state.hold_desktop_button(point, 0x110, false, event.time_msec());
                        }

                        touch.down(
                            state,
                            under_target,
                            &smithay::input::touch::DownEvent {
                                slot: event.slot(),
                                location: point,
                                serial: SERIAL_COUNTER.next_serial(),
                                time: event.time_msec(),
                            },
                        );
                    }
                }
            }
            InputEvent::TouchMotion { event } => {
                if let Some(touch) = state.seat.get_touch() {
                    let output = state
                        .primary_output()
                        .or_else(|| state.space.outputs().next().cloned());
                    if let Some(output) = output {
                        let output_geo = state.space.output_geometry(&output).unwrap_or_default();
                        let mut point = turned_position(&event, output_geo.size, crate::output_view::rotation_of(&output));
                        point.x += output_geo.loc.x as f64;
                        point.y += output_geo.loc.y as f64;
                        let point = clamp_pointer_location(state, point);
                        state.last_pointer_location = Some(point);
                        let (under_target, _, _, _) = resolve_target_under(state, point);
                        touch.motion(
                            state,
                            under_target,
                            &smithay::input::touch::MotionEvent {
                                slot: event.slot(),
                                location: point,
                                time: event.time_msec(),
                            },
                        );
                    }
                }
            }
            InputEvent::TouchUp { event } => {
                if let Some(touch) = state.seat.get_touch() {
                    touch.up(
                        state,
                        &smithay::input::touch::UpEvent {
                            slot: event.slot(),
                            serial: SERIAL_COUNTER.next_serial(),
                            time: event.time_msec(),
                        },
                    );
                }
            }
            InputEvent::TouchFrame { .. } => {
                if let Some(touch) = state.seat.get_touch() {
                    touch.frame(state);
                }
            }
            InputEvent::TouchCancel { .. } => {
                if let Some(touch) = state.seat.get_touch() {
                    touch.cancel(state);
                }
            }
            _ => {}
        }
    }).map_err(|e| anyhow::anyhow!("Error al registrar libinput event source: {e:?}"))?;

    info!("============================================================");
    info!("✨ MALUS DE: Bucle de renderizado DRM/KMS y GPU activo");
    info!("   WAYLAND_DISPLAY={}", socket_name);
    info!("============================================================");

    let dark_acrylic = Color32F::new(0.094, 0.094, 0.106, 1.0);
    let _start_time = Instant::now();

    let monitors_toml_path = std::env::var("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".config/malus-de/monitors.toml"))
        .unwrap_or_else(|_| std::path::PathBuf::from(".config/malus-de/monitors.toml"));
    let mut last_monitors_mtime = std::fs::metadata(&monitors_toml_path)
        .and_then(|m| m.modified())
        .ok();
    let input_toml_path = std::env::var("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".config/malus-de/input.toml"))
        .unwrap_or_else(|_| std::path::PathBuf::from(".config/malus-de/input.toml"));
    let mut last_input_mtime = std::fs::metadata(&input_toml_path)
        .and_then(|m| m.modified())
        .ok();
    let keyfile_path = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from(".config"))
        .join("glib-2.0/settings/keyfile");
    let mut last_keyfile_mtime = std::fs::metadata(&keyfile_path)
        .and_then(|m| m.modified())
        .ok();
    let mut last_config_check = Instant::now();
    let mut current_displays_cfg = DisplaysConfig::load();
    // Solo las salidas que KMS pudo activar cuentan para el uso con tapa cerrada.
    let has_external = || shared_surfaces.lock().is_ok_and(|surfs| {
        surfs.iter().any(|s| !malus_de_common::config::is_builtin_connector_name(&s.output.name()))
    });
    let mut external_active = has_external();
    let mut squircle_corner_cache: std::collections::HashMap<i32, [GlesTexture; 4]> =
        std::collections::HashMap::new();
    let mut named_cursor_cache = NamedCursors::new();
    let mut cursor_theme_generation = 0u64;
    let mut blur_pipeline: Option<std::sync::Arc<std::sync::Mutex<crate::blur::GaussianBlur>>> =
        None;
    let mut blur_init_attempted = false;
    let mut cc_text_shader: Option<crate::cc_glass::VibrantTextShader> = None;
    let mut window_squircle_shader: Option<
        std::sync::Arc<crate::window_corners::WindowSquircleShader>,
    > = None;
    let mut window_squircle_init_attempted = false;
    let mut shadow_pipeline: Option<std::sync::Arc<crate::shadow::WindowShadowPipeline>> = None;
    let mut shadow_init_attempted = false;
    let mut black_hole_pipeline: Option<crate::black_hole::BlackHolePipeline> = None;
    let mut black_hole_init_attempted = false;
    let mut active_black_holes: Vec<crate::black_hole::ActiveBlackHoleClose> = Vec::new();
    let mut genie_pipeline: Option<crate::magic_lamp::GeniePipeline> = None;
    let mut genie_init_attempted = false;
    let mut genie_snapshots: std::collections::HashMap<
        u64,
        crate::capture::CapturedWindowOffscreen,
    > = std::collections::HashMap::new();
    let mut theme_transition_pipeline: Option<crate::theme_transition::ThemeTransitionPipeline> =
        None;
    let mut theme_transition_init_attempted = false;
    // `Some(None)`: no se pudo preparar y no se vuelve a intentar.
    let mut zoom_pass: Option<Option<crate::zoom::ZoomPass>> = None;
    let mut workspace_transition_pipeline: Option<
        crate::workspace_transition::WorkspaceTransitionPipeline,
    > = None;
    let mut workspace_transition_init_attempted = false;
    let mut wallpaper_gpu = crate::wallpaper::CompositorWallpaper::new();
    let mut was_session_locked = false;
    let mut last_seen_commit_counter = state.surface_commit_counter;

    let cast_listener = crate::screencast::listen()
        .map_err(|e| warn!("No se pudo iniciar ScreenCast: {e}")).ok();
    while state.is_running {
        if greeter_supervisor
            .as_ref()
            .is_some_and(|sup| sup.should_exit.load(Ordering::SeqCst))
        {
            info!("🔐 [DRM] Greeter finalizó; liberando DRM/libseat y saliendo...");
            state.is_running = false;
            break;
        }
        state.frame_stats.next_iteration();
        let frame_start = Instant::now();
        state.check_session_lock_liveness();
        let idle_suspend = state.tick_idle(frame_start);
        state.tick_keyboard_light(frame_start);
        if session.is_active() && !state.greeter_mode {
            let was_external = state.sleep.lid.external_only;
            let lid_suspend = state.sleep.lid.update(state.idle.on_battery(), external_active);
            if was_external != state.sleep.lid.external_only {
                state.pending_drm_hotplug = true;
            }
            if lid_suspend || idle_suspend {
                state.request_suspend(lid_suspend);
            }
            if let Some(room) = state.room_light.tick(
                &current_displays_cfg, state.idle.dim_on_battery(), frame_start,
            ) {
                state.tone.set_room(room, frame_start);
            }
        }
        if state.tone.tick(frame_start) {
            if let Ok(mut surfs) = shared_surfaces.lock() {
                for s in surfs.iter_mut().filter(|s| !s.powered_off) {
                    apply_drm_crtc_brightness_to_surface(&drm_device, s, &current_displays_cfg);
                }
            }
        }
        if state.sleep.is_waiting() {
            // Desde otra terminal virtual las pantallas no son nuestras.
            let desktop_hidden = !session.is_active()
                || shared_surfaces
                    .lock()
                    .is_ok_and(|surfs| surfs.iter().all(|s| !s.screen_shows_desktop));
            state.tick_sleep(frame_start, desktop_hidden);
        }
        let session_locked_now = state.is_session_locked();
        if session_locked_now != was_session_locked {
            was_session_locked = session_locked_now;
            let full_bufs = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
            if let Ok(mut surfs) = shared_surfaces.lock() {
                for s in surfs.iter_mut() {
                    s.full_damage_buffers = s.full_damage_buffers.max(full_bufs);
                    s.pending_damage_buffers = s.pending_damage_buffers.max(full_bufs);
                }
            }
        }
        state.resume_timed_out_dock_animations(frame_start);
        state.tick_snap_layouts(frame_start);
        state.tick_media_keys(frame_start);
        state.tick_app_switcher(frame_start);
        let show_desktop_dirty = state.tick_show_desktop(frame_start);
        let stage_dirty = state.tick_stage(frame_start);
        let jelly_dirty = state.tick_jelly(frame_start);
        let zoom_dirty = state.tick_zoom(frame_start);
        if let Some(vt) = state.wanted_terminal.take() {
            if let Err(err) = session.change_vt(vt) {
                error!("Error al cambiar a VT {vt}: {err:?}");
            }
        }
        let gallery_dirty = state.tick_gallery_windows(frame_start);
        let sticky_dirty = state.sticky_hud.tick(frame_start) || state.sticky_hud.take_dirty();
        state.tick_snap_refit(frame_start);
        if show_desktop_dirty
            || stage_dirty
            || jelly_dirty
            || zoom_dirty
            || gallery_dirty
            || sticky_dirty
            || state.snap_layouts.take_closed_dirty()
            || state.media_keys.take_closed_dirty()
            || state.take_app_switcher_dirty()
        {
            let full_bufs = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
            if let Ok(mut surfs) = shared_surfaces.lock() {
                for s in surfs.iter_mut() {
                    s.full_damage_buffers = s.full_damage_buffers.max(full_bufs);
                    s.pending_damage_buffers = s.pending_damage_buffers.max(full_bufs);
                }
            }
        }

        // Si la sesión TTY no está activa (VT switch away), pausar renderizado para no saturar GPU
        // El notificador de sesión es una fuente de calloop: despierta al volver a la VT.
        if !session.is_active() {
            let _ = event_loop.dispatch(Some(IDLE_DISPATCH_TIMEOUT), &mut state);
            continue;
        }

        // Reconciliación en caliente (hotplug) de monitores conectados/desconectados. Apagados por
        // inactividad, algunos se anuncian como desconectados: quitarlos movería sus ventanas.
        let just_woke = state
            .idle
            .since_wake(frame_start)
            .is_some_and(|elapsed| elapsed < DISPLAY_WAKE_GRACE);
        let displays_waking = state.idle.displays_off()
            || (just_woke
                && shared_surfaces.lock().is_ok_and(|mut surfs| {
                    let busy = state.pending_drm_hotplug
                        && hold_displays_dropped_on_wake(&drm_device, &mut surfs);
                    busy || surfs.iter().any(|s| s.powered_off)
                }));
        if state.pending_drm_hotplug && !displays_waking {
            state.pending_drm_hotplug = false;
            if let Some(updated_cfg) = reconcile_drm_outputs(
                &mut drm_device,
                &gbm_device,
                &mut renderer,
                &shared_surfaces,
                &mut state,
            ) {
                current_displays_cfg = updated_cfg;
                external_active = has_external();
                last_monitors_mtime = std::fs::metadata(&monitors_toml_path)
                    .and_then(|m| m.modified())
                    .ok();
                squircle_corner_cache.clear();
            }
        }

        if let Ok(mut surfs) = shared_surfaces.lock() {
            sync_display_power(
                &drm_device,
                &mut surfs,
                &current_displays_cfg,
                &state.idle,
                session_locked_now,
                frame_start,
            );
        }

        // Hot-reload automático de monitors.toml e input.toml (inmediato vía IPC o cada 250ms por mtime)
        let check_now = state.pending_displays_reload
            || state.pending_brightness_reload
            || last_config_check.elapsed() >= Duration::from_millis(250);
        if check_now {
            last_config_check = Instant::now();
            let cur_keyfile_mtime = std::fs::metadata(&keyfile_path)
                .and_then(|m| m.modified())
                .ok();
            if cur_keyfile_mtime != last_keyfile_mtime {
                last_keyfile_mtime = cur_keyfile_mtime;
                let (configured_cursor_theme, configured_cursor_size) =
                    malus_de_common::config::load_cursor_config();
                if configured_cursor_theme != cursor_theme || configured_cursor_size != cursor_size
                {
                    cursor_theme = configured_cursor_theme;
                    cursor_size = configured_cursor_size;
                    cursor_texture =
                        create_cursor_texture(&mut renderer, &cursor_theme, cursor_size);
                    named_cursor_cache.clear();
                    cursor_theme_generation += 1;
                }
            }
            let current_mtime = std::fs::metadata(&monitors_toml_path)
                .and_then(|m| m.modified())
                .ok();
            if state.pending_displays_reload
                || state.pending_brightness_reload
                || (current_mtime.is_some() && current_mtime != last_monitors_mtime)
            {
                state.pending_displays_reload = false;
                state.pending_brightness_reload = false;
                last_monitors_mtime = current_mtime;
                let prev_cfg = current_displays_cfg.clone();
                current_displays_cfg = DisplaysConfig::load();
                current_displays_cfg.recalculate_layout();
                let new_cfg = &current_displays_cfg;
                let structural_unchanged = prev_cfg.outputs.len() == new_cfg.outputs.len()
                    && (prev_cfg.screen_corner_radius - new_cfg.screen_corner_radius).abs()
                        < 0.01
                    && (prev_cfg.window_corner_radius - new_cfg.window_corner_radius).abs()
                        < 0.01
                    && prev_cfg.outputs.iter().zip(&new_cfg.outputs).all(|(a, b)| {
                        a.connector == b.connector
                            && a.width == b.width
                            && a.height == b.height
                            && (a.refresh_rate - b.refresh_rate).abs() < 0.1
                            && a.x == b.x
                            && a.y == b.y
                            && (a.scale - b.scale).abs() < 0.0005
                            && a.primary == b.primary
                            && a.rotation == b.rotation
                            && a.mirror_of == b.mirror_of
                    });
                if structural_unchanged {
                    if let Ok(mut surfs) = shared_surfaces.lock() {
                        for s in surfs.iter_mut() {
                            s.configure_vrr(new_cfg);
                            if !apply_drm_crtc_brightness_to_surface(&drm_device, s, new_cfg) {
                                s.full_damage_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
                                s.pending_damage_buffers = 1;
                            }
                        }
                    }
                } else {
                squircle_corner_cache.clear();
                info!("🔄 Recargando disposición y escalas de pantallas en vivo desde monitors.toml...");

                // Capturar geometrías previas de cada monitor para migrar ventanas si los monitores se intercambian o desplazan
                let mut prev_output_geos: std::collections::HashMap<
                    String,
                    Rectangle<i32, Logical>,
                > = std::collections::HashMap::new();
                for out in state.space.outputs() {
                    if let Some(geo) = state.space.output_geometry(out) {
                        prev_output_geos.insert(out.name(), geo);
                    }
                }

                let mut new_output_locs: std::collections::HashMap<
                    String,
                    (Point<i32, Logical>, f64),
                > = std::collections::HashMap::new();

                let mut retired = Retired::default();
                if let Ok(mut surfs) = shared_surfaces.lock() {
                    let mut auto_x = 0;
                    for s in surfs.iter_mut() {
                        let out_name = s.output.name();
                        let (loc, scale) =
                            apply_output_config_to_surface(s, new_cfg, &mut state, &mut auto_x, &mut retired);
                        let _ = apply_drm_crtc_brightness_to_surface(&drm_device, s, new_cfg);
                        if s.global.is_some() {
                            new_output_locs.insert(out_name.clone(), (loc, scale));
                        }
                        s.full_damage_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
                        s.pending_damage_buffers = 1;
                        info!(
                            "   ✅ Monitor {} actualizado en vivo: pos=({}, {}), escala={:.4}x ({:.1}%)",
                            out_name,
                            loc.x,
                            loc.y,
                            scale,
                            scale * 100.0
                        );
                    }
                }

                let moved_shell_layers =
                    state.relocate_primary_shell_layers_for_config(new_cfg, retired.layers);
                if moved_shell_layers {
                    if let Ok(mut surfs) = shared_surfaces.lock() {
                        for s in surfs.iter_mut() {
                            s.background_dirty = true;
                            s.full_damage_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
                            s.dock_redraw_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 0 };
                            s.pending_damage_buffers = 1;
                        }
                    }
                }

                for global in retired.globals {
                    state.display_handle.remove_global::<MalusState>(global);
                }

                // Migrar ventanas cuyos monitores cambiaron de posición y actualizar su escala fraccionaria
                let windows: Vec<_> = state.space.elements().cloned().collect();
                for win in windows {
                    if let Some(win_loc) = state.space.element_location(&win) {
                        let win_geo = win.geometry();
                        let center = Point::<i32, Logical>::from((
                            win_loc.x + (win_geo.size.w.max(1) / 2),
                            win_loc.y + (win_geo.size.h.max(1) / 2),
                        ));
                        // Identificar en qué monitor estaba antes del cambio
                        let owner_out = prev_output_geos
                            .iter()
                            .find(|(_, geo)| geo.contains(center))
                            .or_else(|| {
                                prev_output_geos
                                    .iter()
                                    .find(|(_, geo)| geo.contains(win_loc))
                            })
                            .map(|(name, geo)| (name.clone(), *geo));

                        if let Some((out_name, old_geo)) = owner_out {
                            if let Some(&(new_loc, _new_scale)) = new_output_locs.get(&out_name) {
                                let delta = new_loc - old_geo.loc;
                                if delta.x != 0 || delta.y != 0 {
                                    let updated_loc = win_loc + delta;
                                    state.space.map_element(win.clone(), updated_loc, false);
                                }
                            }
                        }
                    }

                    state.ensure_window_below_topbar(&win);

                    if let Some(wl_surf) = win.wl_surface() {
                        let new_scale = state.preferred_scale_for_surface(&wl_surf);
                        smithay::wayland::compositor::with_states(&wl_surf, |states| {
                            smithay::wayland::fractional_scale::with_fractional_scale(
                                states,
                                |fs| {
                                    fs.set_preferred_scale(new_scale);
                                },
                            );
                        });
                    }
                    if let Some(toplevel) = win.toplevel() {
                        toplevel.send_configure();
                    }
                }
                // Las que se quedan fuera: su pantalla ahora duplica a otra, o es más pequeña.
                state.migrate_orphaned_windows_and_pointer();
                if state.auto_tiling_enabled {
                    state.relayout_auto_tiling();
                }
                }
            }

            // Hot-reload de input.toml si cambió en disco (p.ej. desde CLI)
            let cur_input_mtime = std::fs::metadata(&input_toml_path)
                .and_then(|m| m.modified())
                .ok();
            if cur_input_mtime.is_some() && cur_input_mtime != last_input_mtime {
                last_input_mtime = cur_input_mtime;
                let input_cfg = malus_de_common::config::InputConfig::load();
                // Sin guardar: escribir aquí el archivo que se vigila lo recargaría sin fin.
                state.set_keyboard_layout(&input_cfg);
                state.input_cfg = input_cfg;
                state.reload_keyboard_prefs();
                state.input_config_dirty = true;
            }
        }

        if state.input_config_dirty {
            state.input_config_dirty = false;
            for dev in libinput_devices.borrow_mut().iter_mut() {
                apply_libinput_device_config(dev, &state.input_cfg);
            }
        }

        // Aceptar nuevos clientes de forma no bloqueante
        while let Ok(Some(stream)) = listener.accept() {
            let client_state = Arc::new(crate::client_trust::client_state_for_stream(&stream));
            match display.handle().insert_client(stream, client_state) {
                Ok(_client) => {
                    info!("🎉 Nuevo cliente Wayland conectado al compositor DRM!");
                }
                Err(err) => warn!("Error al registrar cliente Wayland en DRM: {:?}", err),
            }
        }

        // Despachar eventos de hardware (libinput, sesión, VBlank, socket Wayland) dirigidos por VBlank por monitor.
        // Si algún monitor NO tiene un flip pendiente y ya acumula trabajo listo para pintar, se despacha sin espera.
        // En caso contrario, calloop duerme sin consumir CPU y despierta al instante cuando llega un VBlank, entrada o commit.
        let compositor_anim_active = !state.active_animations.is_empty()
            || !state.pending_black_holes.is_empty()
            || !active_black_holes.is_empty()
            || !state.snap_transitions.is_empty()
            || state.quicklook_zoom_animating()
            || state.expose.is_animating()
            || state.snap_layouts.is_open()
            || state.media_keys.is_osd_open()
            || state.media_keys.has_active_repeat()
            || state.sticky_hud.is_animating(frame_start)
            || state.app_switcher.deck.active
            || state.app_switcher.bar.needs_frame()
            || state.show_desktop.is_animating()
            || state.stage.is_animating()
            || state.jelly.is_animating()
            || state.zoom.is_animating()
            || state.theme_transition_started_at.is_some()
            || state.pending_theme_transition_capture.is_some()
            || state.workspace_transition.is_some()
            || state.pending_workspace_switch.is_some()
            || state.dock_folder_popup_closing.is_some()
            || state.shake_cursor.is_animating(Instant::now());
        let has_ready_output = if let Ok(mut surfs) = shared_surfaces.lock() {
            let sources = mirror_sources(&surfs);
            surfs.iter_mut().any(|s| {
                s.recover_expired_flip();
                if s.is_flip_pending() || s.is_asleep(&state.idle) {
                    return false;
                }
                if s.view.mirror_of.is_some() {
                    return s.view.mirrored(&sources).is_some_and(|source| s.view.is_behind(source));
                }
                let out_name = s.output.name();
                let dock_stack_opening = s
                    .dock_stack_popup_opened_at
                    .values()
                    .any(|opened| opened.elapsed() < Duration::from_millis(240));
                compositor_anim_active
                    || dock_stack_opening
                    || s.popup_motion.is_animating()
                    || s.dock_menu_motion.is_animating()
                    || s.topbar_menu_motion.is_animating()
                    || state.cast.due(&out_name)
                    || state.active_screen_recording.as_ref().is_some_and(|rec| {
                        rec.matches_output(&out_name) && rec.needs_render_wakeup(Instant::now())
                    })
                    || s.pending_damage_buffers > 0
                    || s.full_damage_buffers > 0
                    || s.last_commit_counter != state.surface_commit_counter
                    || s.last_output_commit_counter != state.output_commit_counter(&out_name)
                    || s.last_expose_revision != state.expose.render_revision
                    || s.last_workspace_revision != state.workspace_revision
            })
        } else {
            false
        };
        if state.surface_commit_counter != last_seen_commit_counter {
            last_seen_commit_counter = state.surface_commit_counter;
            state.loop_last_activity = Instant::now();
        }
        // En reposo el bucle duerme hasta que llegue entrada, un commit, un VBlank, un cliente
        // nuevo o un mensaje IPC (todos son fuentes de calloop). La espera máxima de reposo solo
        // atiende lo que todavía se resuelve por sondeo (resultados de hilos de fondo,
        // reaparición de la pantalla de bloqueo, recarga de configuración).
        let loop_busy = compositor_anim_active
            || state.loop_last_activity.elapsed() < ACTIVE_LOOP_GRACE
            || state.pending_paste.is_some()
            || state.pending_text.is_some()
            || state.desktop_on_demand.is_waiting()
            || state.hot_corner_hover.is_some()
            || state.quick_note_peek.needs_tick()
            || state.dnd_drop_hold.is_some()
            || state.ssd.grab_active
            || state.canopy.is_visible()
            || state.screenshot_ui.is_open()
            || state.cast.active()
            || state.active_screen_recording.is_some()
            || state.pending_displays_reload
            || state.pending_brightness_reload
            || state.idle.is_fading(Instant::now())
            || state.tone.is_fading()
            || state.snap_refit_pending()
            || state.sleep.is_waiting()
            || displays_waking && !state.idle.displays_off();
        let dispatch_timeout = if has_ready_output {
            Duration::ZERO
        } else if loop_busy {
            Duration::from_millis(16)
        } else {
            IDLE_DISPATCH_TIMEOUT
        };
        let _ = event_loop.dispatch(Some(dispatch_timeout), &mut state);
        // La VT puede haberse cedido durante dispatch. En ese caso ya se restauró SDR.
        if !session.is_active() {
            state.stop_cast();
            continue;
        }
        state.frame_stats.work_begins();
        let _ = display.flush_clients();

        state.process_ipc_messages();
        state.tick_pending_hot_corner();
        state.refresh_dock_auto_hide_state();
        let shake_frame_now = Instant::now();
        state.shake_cursor.prune_if_finished(shake_frame_now);
        let cursor_shake_scale = state.shake_cursor.scale_at(shake_frame_now);
        let cursor_scale_milli = (cursor_shake_scale * 1000.0).round() as i32;
        let effective_cursor_size = cursor_size as f64 * cursor_shake_scale;
        let shake_cursor_animating = state.shake_cursor.is_animating(shake_frame_now);
        display.dispatch_clients(&mut state)?;
        state.colors.finish_descriptions();
        state.refresh_pointer_capture();
        if state.process_pending_dmabuf_imports(&mut renderer) {
            let _ = display.flush_clients();
        }
        state.space.refresh();
        if let Some(listener) = &cast_listener {
            state.poll_cast(listener);
        }
        let expose_was_active = state.expose.active;
        let expose_animating = state.expose.tick();
        let expose_just_closed = expose_was_active && !state.expose.active;
        let quick_note_peek_just_closed = state.quick_note_peek.take_just_closed();

        for output in state.space.outputs() {
            let mut map = smithay::desktop::layer_map_for_output(output);
            map.cleanup();
        }
        state.popups.cleanup();
        state.active_popups.retain(|p| p.alive());
        state.cleanup_stale_surfaces();

        if let Some(ref mut session) = state.active_screen_recording {
            let rec_now = Instant::now();
            if session.pending_mapping_ready(rec_now) {
                session.flush_pending_mapping(&mut renderer);
            }
            if rec_now.duration_since(session.last_status_broadcast) >= Duration::from_secs(1) {
                session.last_status_broadcast = rec_now;
                let elapsed = session.start_time.elapsed().as_secs();
                state
                    .ipc_broadcaster
                    .broadcast(&malus_de_common::ipc::IpcMessage::ScreenRecordingStatus {
                        is_recording: true,
                        elapsed_secs: elapsed,
                    });
            }
        }

        // 🎨 RENDERIZADO GPU REAL A CADA MONITOR FÍSICO
        let mut visible_surface_ids = std::collections::HashSet::new();
        // Pantallas con todos los widgets del escritorio tapados: no hace falta que se animen.
        let mut covered_widgets: Vec<String> = Vec::new();
        let mut rendered_outputs = std::collections::HashMap::new();
        if let Ok(mut surfs) = shared_surfaces.lock() {
            if matches!(&state.cursor_status, CursorImageStatus::Surface(s) if !s.alive()) {
                state.cursor_status = CursorImageStatus::default_named();
            }
            if let CursorImageStatus::Named(icon) = state.cursor_status {
                if icon != smithay::input::pointer::CursorIcon::Default
                    && !named_cursor_cache.contains_key(&icon)
                {
                    let loaded = if icon == crate::screenshot_ui::CAMERA_CURSOR {
                        load_camera_cursor(&mut renderer, cursor_size)
                    } else {
                        load_cursor_texture_by_names(
                            &mut renderer,
                            &cursor_theme,
                            cursor_size,
                            cursor_names_for_icon(icon),
                        )
                    };
                    named_cursor_cache.insert(icon, loaded);
                }
            }
            let mirrored: HashSet<String> =
                surfs.iter().filter_map(|s| s.view.mirror_of.clone()).collect();
            // Lo primero, para que el puntero no espere a los fotogramas de esta vuelta.
            for s in surfs.iter_mut().filter(|s| !s.is_asleep(&state.idle)) {
                s.sync_hdr(&drm_device, &mut renderer, &current_displays_cfg, state.idle.prefer_sdr());
                let mirrored = mirrored.contains(&s.output.name());
                sync_hw_cursor(
                    s,
                    &state,
                    &named_cursor_cache,
                    cursor_texture.as_ref(),
                    cursor_theme_generation,
                    cursor_size,
                    s.view.hdr.is_some() || mirrored || shake_cursor_animating || cursor_scale_milli != 1000 || state.zoom.factor().is_some(),
                );
            }
            if pq_shaders.is_none() {
                pq_shaders = surfs.iter().find_map(|s| s.hdr.as_ref().map(|h| h.inputs.clone()));
            }
            if pq_shaders.is_some() {
                let outputs = surfs.iter().filter(|s| s.view.hdr.is_some()).map(|s| s.output.clone()).collect();
                crate::color_management::update(&mut state, true, outputs);
            }
            let ssd_hover = state.ssd.visible_hover();
            let output_sizes: Vec<_> =
                surfs.iter().filter(|s| s.view.mirror_of.is_none()).map(|s| s.size).collect();
            if wallpaper_gpu.sync(
                &mut renderer,
                state.wallpaper_revision,
                crate::state::is_dark_color_scheme(),
                state.workspaces.active_index,
                &output_sizes,
            ) {
                for s in surfs.iter_mut() {
                    s.background_dirty = true;
                    s.full_damage_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
                    s.pending_damage_buffers = 1;
                }
            }
            let theme_capture_request = state.pending_theme_transition_capture.clone();
            if theme_capture_request
                .as_ref()
                .is_some_and(|req| req.captured_outputs.is_empty())
            {
                if let Some(pipeline) = theme_transition_pipeline.as_mut() {
                    pipeline.invalidate_snapshots();
                }
            }
            let mut theme_capture_succeeded = theme_capture_request.is_some();
            let mut newly_captured_theme_outputs: Vec<String> = Vec::new();
            let expected_theme_outputs = surfs
                .iter()
                .filter(|s| !s.is_asleep(&state.idle) && s.view.mirror_of.is_none())
                .count();
            let workspace_switch_pending = state.pending_workspace_switch.is_some();
            let mut ws_capture_outputs = 0usize;
            let mut ws_transition_finished = false;
            let mut ws_transition_attempted = false;
            let mut ws_transition_drawn = false;
            for out_surface in surfs.iter_mut() {
                out_surface.recover_expired_flip();
                if out_surface.is_asleep(&state.idle) || out_surface.view.mirror_of.is_some() {
                    continue;
                }
                let scale = out_surface.output.current_scale().fractional_scale();
                let output_geo = state
                    .space
                    .output_geometry(&out_surface.output)
                    .unwrap_or_default();
                let out_name = out_surface.output.name();
                // Cada Dock (el principal o el de una pantalla secundaria) con su posición.
                let dock_position = state.dock_position_for_output(&out_surface.output);
                let dnd_point = state
                    .active_dnd_icon_draw_location()
                    .and_then(|loc| physical_point_on_output(loc, output_geo, scale));

                // Fast-path en reposo / flip pendiente: evitar construir todos los elementos de
                // escena (`render_elements_from_surface_tree`, SSD, oclusión, overlays) cuando
                // este monitor no necesita renderizar en este ciclo.
                let has_pending_captures = !state.pending_black_holes.is_empty()
                    || !state.active_animations.is_empty()
                    || !state.pending_window_screenshot_requests.is_empty()
                    || state.cast.due(&out_surface.output.name())
                    || state.spatial.has_due_capture()
                    || theme_capture_request.is_some()
                    || workspace_switch_pending;
                if out_surface.is_flip_pending() && !has_pending_captures {
                    continue;
                }
                if !has_pending_captures {
                    let quick_cursor_point = cursor_point_on_output(&state, output_geo, scale)
                        .filter(|_| !out_surface.cursor_on_plane);
                    let quick_has_commits = state.surface_commit_counter
                        != out_surface.last_commit_counter
                        || state.output_commit_counter(&out_name)
                            != out_surface.last_output_commit_counter;
                    let quick_cursor_changed = out_surface.drawn_cursor_changed(
                        quick_cursor_point,
                        &state,
                        cursor_scale_milli,
                    );
                    let quick_has_effects = out_surface.pending_damage_buffers > 0
                        || out_surface.full_damage_buffers > 0
                        || out_surface.dock_redraw_buffers > 0
                        || quick_has_commits
                        || quick_cursor_changed
                        || out_surface.trailing_frame
                        || ssd_hover != out_surface.last_ssd_hover
                        || dnd_point != out_surface.last_dnd_point
                        || shake_cursor_animating
                        || state.dnd_drop_hold.is_some()
                        || state.active_dnd_icon_draw_location().is_some()
                        || expose_animating
                        || expose_just_closed
                        || out_surface.last_expose_revision != state.expose.render_revision
                        || out_surface.last_workspace_revision != state.workspace_revision
                        || active_black_holes.iter().any(|bh| bh.output_name == out_name)
                        || !state.snap_transitions.is_empty()
                        || state.quicklook_zoom_animating()
                        || state.snap_preview.is_some()
                        || state.theme_transition_started_at.is_some()
                        || state.workspace_transition.is_some()
                        || !state.pending_screenshot_requests.is_empty()
                        || !state.pending_window_screenshot_requests.is_empty()
                        || state
                            .active_screen_recording
                            .as_ref()
                            .is_some_and(|s| s.matches_output(&out_name) && !s.first_frame_captured)
                        || state.canopy.should_render_on_output(&out_name)
                        || state.canopy.has_active_drag_or_poof()
                        || state.screenshot_ui.should_render_on_output(&out_name)
                        || state.snap_layouts.should_render_on_output(&out_name)
                        || state.media_keys.should_render_on_output(&out_name)
                        || state.sticky_hud.is_animating(frame_start)
                        || state.deck_should_render_on_output(&out_name)
                        || state.app_switcher.bar.needs_frame()
                        || state.show_desktop.is_animating()
                        || state.stage.is_animating()
                        || state.jelly.is_animating()
                        || state.dock_folder_popup_closing.is_some()
                        || out_surface.popup_motion.is_animating()
                        || out_surface.dock_menu_motion.is_animating()
                        || out_surface
                            .dock_stack_popup_opened_at
                            .values()
                            .any(|opened| opened.elapsed() < Duration::from_millis(240));

                    if !quick_has_effects {
                        // Verificar rápidamente si cambiaron popups o geometrías/foco de ventanas en este monitor
                        let kb_focus = state.seat.get_keyboard().and_then(|k| k.current_focus());
                        let mut quick_win_count = 0usize;
                        let mut quick_win_changed = false;
                        for window in state.space.elements() {
                            let Some(loc) = state.space.element_location(window) else {
                                continue;
                            };
                            let Some(main_surface) = window.wl_surface() else {
                                continue;
                            };
                            let geo = window.geometry();
                            let win_rect = Rectangle::new(loc, geo.size);
                            if !output_geo.overlaps(win_rect) {
                                continue;
                            }
                            quick_win_count += 1;
                            let root_id =
                                smithay::backend::renderer::element::Id::from_wayland_resource(
                                    main_surface.as_ref(),
                                );
                            let is_active =
                                state.is_window_visually_active(window, kb_focus.as_ref());
                            if out_surface.last_window_logical_geoms.get(&root_id)
                                != Some(&(win_rect, is_active))
                            {
                                quick_win_changed = true;
                                break;
                            }
                        }
                        if !quick_win_changed
                            && quick_win_count == out_surface.last_window_logical_geoms.len()
                        {
                            let quick_layer_map =
                                smithay::desktop::layer_map_for_output(&out_surface.output);
                            let mut quick_popups = state.active_popups.len();
                            for surface in quick_layer_map.layers() {
                                if matches!(
                                    surface.namespace(),
                                    "malus-top-bar"
                                        | "malus-top-bar-secondary"
                                        | "malus-dock"
                                        | "malus-dock-secondary"
                                        | "malus-wallpaper"
                                        | "malus-desktop-icons"
                                        | crate::desktop_widgets::NAMESPACE
                                ) {
                                    quick_popups +=
                                        smithay::desktop::PopupManager::popups_for_surface(
                                            surface.wl_surface(),
                                        )
                                        .count();
                                }
                            }
                            if quick_popups == out_surface.last_popup_count {
                                continue;
                            }
                        }
                    }
                }

                // Preparar animaciones Genie activas que intersecten este monitor
                let now = Instant::now();
                // Antes de tomar el mapa de capas de la salida: empareja también los popups de
                // las capas (menús de la barra), y volver a tomarlo con él en mano lo bloquearía.
                // Así, además, la forma anunciada vale ya en el primer fotograma del menú.
                state.sync_popup_arrow_shapes(now);
                let active_genies: Vec<crate::state::GenieAnimation> = state
                    .active_animations
                    .iter()
                    .filter(|anim| {
                        if anim.waiting_for_dock_slot {
                            return false;
                        }
                        let win_rect = genie_snapshots
                            .get(&anim.window_id)
                            .map_or(anim.window_rect, |snap| snap.win_rect_logical);
                        let anim_bbox = win_rect.merge(anim.dock_slot_rect);
                        output_geo.overlaps(anim_bbox)
                    })
                    .cloned()
                    .collect();

                // Preparar elementos de cursor antes de comenzar el pase de renderizado
                let mut cursor_elems = Vec::new();
                let cursor_draw_point = cursor_point_on_output(&state, output_geo, scale)
                    .filter(|_| !out_surface.cursor_on_plane);
                let mut cursor_hotspot = Point::from((0, 0));
                if let (Some(_), CursorImageStatus::Surface(surf)) =
                    (cursor_draw_point, &state.cursor_status)
                {
                    cursor_hotspot = surface_cursor_hotspot(surf);
                    cursor_elems = render_elements_from_surface_tree::<
                        GlesRenderer,
                        WaylandSurfaceRenderElement<GlesRenderer>,
                    >(
                        &mut renderer,
                        surf,
                        Point::from((0, 0)),
                        smithay::utils::Scale::from(1.0),
                        1.0,
                        Kind::Unspecified,
                    );
                }

                let mut dnd_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> = Vec::new();
                let mut dnd_fallback_elem: Option<MemoryRenderBufferRenderElement<GlesRenderer>> =
                    None;
                let mut dnd_glass: Option<crate::cc_glass::Scene> = None;
                if let Some(loc) = state.active_dnd_icon_draw_location() {
                    if output_geo.to_f64().contains(loc) {
                        dnd_glass =
                            state.dnd_icon_glass_scene(loc - output_geo.loc.to_f64(), scale);
                        if let Some(dnd_surf) = state.dnd_icon.clone() {
                            if dnd_surf.alive() {
                                if state.dnd_icon_cache_dirty {
                                    super::capture_dnd_icon_cache(
                                        &mut renderer,
                                        &mut state,
                                        &dnd_surf,
                                        scale,
                                    );
                                }
                                let offset = state.dnd_icon_offset;
                                let draw_x = loc.x + offset.x as f64 - output_geo.loc.x as f64;
                                let draw_y = loc.y + offset.y as f64 - output_geo.loc.y as f64;
                                let phys_x = (draw_x * scale).round() as i32;
                                let phys_y = (draw_y * scale).round() as i32;
                                dnd_elems = render_elements_from_surface_tree::<
                                    GlesRenderer,
                                    WaylandSurfaceRenderElement<GlesRenderer>,
                                >(
                                    &mut renderer,
                                    &dnd_surf,
                                    Point::from((phys_x, phys_y)),
                                    smithay::utils::Scale::from(scale),
                                    1.0,
                                    Kind::Unspecified,
                                );
                            }
                        }
                        if dnd_elems.is_empty() && state.dnd_drop_hold.is_some() {
                            let draw_x = loc.x - output_geo.loc.x as f64;
                            let draw_y = loc.y - output_geo.loc.y as f64;
                            dnd_fallback_elem = super::build_cached_dnd_fallback(
                                &mut renderer,
                                &state,
                                draw_x,
                                draw_y,
                                scale,
                            );
                        }
                    }
                }

                let corner_radius_pt = current_displays_cfg.screen_corner_radius;
                let phys_r = if corner_radius_pt > 0.0 {
                    let r = (corner_radius_pt * scale).round() as i32;
                    if r > 2 {
                        if !squircle_corner_cache.contains_key(&r) {
                            if let Some(textures) =
                                create_squircle_corner_textures(&mut renderer, r)
                            {
                                squircle_corner_cache.insert(r, textures);
                            }
                        }
                        Some(r)
                    } else {
                        None
                    }
                } else {
                    None
                };

                let win_corner_radius_pt = current_displays_cfg.window_corner_radius;
                let win_phys_r = if win_corner_radius_pt > 0.0 {
                    let r = (win_corner_radius_pt * scale).round() as i32;
                    if r > 2 {
                        Some(r)
                    } else {
                        None
                    }
                } else {
                    None
                };

                // Cristal de los widgets del escritorio de este fotograma, entre el fondo y los iconos.
                let desk_glass = state.desktop_glass(&out_surface.output, out_surface.size, scale);
                let mut desk_layer: Option<smithay::backend::renderer::element::Id> = None;
                let hide_desktop =
                    out_surface.hides_desktop(state.is_session_locked(), &state.idle);
                let layer_map = smithay::desktop::layer_map_for_output(&out_surface.output);
                let has_fullscreen_window =
                    state.has_fullscreen_window_on_output(&out_surface.output);
                let mut lower_elements = Vec::new();
                let mut cc_root: Option<(smithay::backend::renderer::element::Id, Point<i32, Physical>)> = None;
                // Superficie de «Editar controles» y su rectángulo: su cristal va justo debajo.
                let mut editor_root: Option<super::EditorLayer> = None;
                // Cristal del Centro de Control de este fotograma (ver `cc_glass`).
                let mut cc_scene: Option<crate::cc_glass::Scene> = None;
                let mut nc_scene: Option<crate::cc_glass::Scene> = None;
                let mut upper_elements = Vec::new();
                // El Dock va debajo de las demás capas de arriba.
                let mut dock_elements = Vec::new();
                // La galería de widgets sale por delante del Dock.
                let mut gallery_elements = Vec::new();
                // La ficha «Editar…» de un widget va por encima de la galería.
                let mut widget_card_elements = Vec::new();
                let mut lock_elements = Vec::new();
                let mut dock_clip_roots = Vec::new();
                let mut canopy_backdrop_elements = Vec::new();
                let mut canopy_shadow_rects = Vec::new();
                let mut dock_popups = Vec::new();
                let mut topbar_popups = Vec::new();
                let mut wallpaper_popups = Vec::new();
                let canopy_active = layer_map
                    .layers()
                    .any(|surface| surface.namespace() == "malus-canopy-results");
                for surface in layer_map.layers().rev() {
                    if let Some(geo) = layer_map.layer_geometry(surface) {
                        let namespace = surface.namespace();
                        if namespace == "malus-control-center" {
                            cc_root = Some((
                                smithay::backend::renderer::element::Id::from_wayland_resource(
                                    surface.wl_surface(),
                                ),
                                super::control_center_pivot(geo.to_physical_precise_round(scale), out_surface.size),
                            ));
                        }
                        if namespace == crate::desktop_widgets::NAMESPACE {
                            desk_layer = Some(smithay::backend::renderer::element::Id::from_wayland_resource(
                                surface.wl_surface(),
                            ));
                        }
                        let gallery = super::is_gallery_namespace(namespace)
                            .then(|| super::EditorLayer::new(&mut state, namespace, &out_surface.output.name(), surface.wl_surface(), geo, scale, now))
                            .flatten();
                        let gallery_look = gallery.as_ref().map(|g| (g.alpha, g.drop));
                        if gallery.is_some() {
                            editor_root = gallery;
                        }
                        if canopy_active && namespace == "malus-canopy-results" {
                            canopy_shadow_rects.push(geo.to_physical_precise_round(scale));
                        }
                        let layer_alpha = state
                            .desktop_layer_alpha(namespace, &out_surface.output.name(), now)
                            .unwrap_or(gallery_look.map_or(1.0, |(alpha, _)| alpha));
                        let mut layer_loc: Point<i32, Physical> = geo.loc.to_physical_precise_round(scale);
                        layer_loc.y += gallery_look.map_or(0, |(_, drop)| drop);
                        let s_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                            render_elements_from_surface_tree(
                                &mut renderer,
                                surface.wl_surface(),
                                layer_loc,
                                smithay::utils::Scale::from(scale),
                                layer_alpha,
                                Kind::Unspecified,
                            );
                        if namespace == "malus-notifications"
                            && state.desktop_dock_cfg.black_hole_close_effect
                        {
                            let root_id =
                                smithay::backend::renderer::element::Id::from_wayland_resource(
                                    surface.wl_surface(),
                                );
                            crate::black_hole::update_cached_window_snapshot(
                                &mut state.cached_close_snapshots,
                                surface.wl_surface(),
                                &s_elems,
                                &root_id,
                                layer_loc,
                                scale,
                            );
                        }
                        let is_collapsed_dock = crate::state::is_dock_namespace(&namespace)
                            && super::dock_is_collapsed(
                                geo.to_physical_precise_round(scale),
                                scale,
                                dock_position,
                            );
                        if crate::state::is_dock_namespace(&surface.namespace())
                            && !has_fullscreen_window
                            && !is_collapsed_dock
                        {
                            let root_id =
                                smithay::backend::renderer::element::Id::from_wayland_resource(
                                    surface.wl_surface(),
                                );
                            if let Some(root_elem) =
                                s_elems.iter().find(|elem| *elem.id() == root_id)
                            {
                                let root_geo =
                                    root_elem.geometry(smithay::utils::Scale::from(scale));
                                dock_clip_roots.push((
                                    root_id,
                                    super::dock_clip_rect(
                                        root_geo,
                                        state.dock_blur_headroom,
                                        scale,
                                        dock_position,
                                    ),
                                ));
                            }
                        }
                        let mut p_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                            Vec::new();
                        let raw_layer_popups: Vec<_> =
                            smithay::desktop::PopupManager::popups_for_surface(surface.wl_surface())
                                .collect();
                        for (popup, popup_offset) in super::order_popups_back_to_front(
                            raw_layer_popups,
                            |(popup, _)| super::popup_nesting_depth(popup),
                        ) {
                            let popup_geometry = popup.geometry();
                            let offset = (popup_offset - popup_geometry.loc)
                                .to_f64()
                                .to_physical(scale)
                                .to_i32_round();
                            let elems = render_elements_from_surface_tree(
                                &mut renderer,
                                popup.wl_surface(),
                                layer_loc + offset,
                                smithay::utils::Scale::from(scale),
                                1.0,
                                Kind::Unspecified,
                            );
                            // El menú «⋯» del Centro de Notificaciones lleva el mismo cristal que los de la
                            // barra; la lista está en `Overlay`, así que también se ve a pantalla completa.
                            let from_center = surface.namespace() == "malus-notification-center";
                            let shape = state.popup_arrow_shapes.get(popup.wl_surface()).copied();
                            let in_bar = crate::state::is_top_bar_namespace(&surface.namespace());
                            // Un menú de cristal llega sin fondo: ha de pasar por aquí en cualquier capa.
                            let glass_menu = shape.is_some_and(|s| s.glass);
                            let in_dock = crate::state::is_dock_namespace(&surface.namespace());
                            if from_center || in_bar || (glass_menu && !in_dock) {
                                if from_center || !in_bar || !has_fullscreen_window {
                                    let popup_rect = Rectangle::new(
                                        layer_loc + popup_offset.to_physical_precise_round(scale),
                                        popup_geometry.size.to_physical_precise_round(scale),
                                    );
                                    topbar_popups.push((elems, popup_rect, shape));
                                }
                            } else if in_dock {
                                if !has_fullscreen_window {
                                    let is_submenu = super::popup_nesting_depth(&popup) > 0;
                                    let popup_rect = Rectangle::new(
                                        layer_loc + offset,
                                        popup_geometry.size.to_physical_precise_round(scale),
                                    );
                                    let kind = state.dock_popup_kind(popup.wl_surface());
                                    dock_popups.push((elems, popup_rect, is_submenu, glass_menu, kind));
                                }
                            } else if matches!(
                                surface.namespace(),
                                "malus-wallpaper" | "malus-desktop-icons" | crate::desktop_widgets::NAMESPACE
                            ) {
                                let popup_rect = Rectangle::new(
                                    layer_loc + popup_offset.to_physical_precise_round(scale),
                                    popup_geometry.size.to_physical_precise_round(scale),
                                );
                                wallpaper_popups.push((elems, popup_rect));
                            } else {
                                p_elems.extend(elems);
                            }
                        }

                        if namespace == "malus-canopy-backdrop" {
                            canopy_backdrop_elements
                                .push((s_elems, geo.to_physical_precise_round(scale)));
                        } else if namespace == "malus-lock" {
                            lock_elements.extend(s_elems);
                            lock_elements.extend(p_elems);
                        } else if namespace == "malus-widget-gallery" {
                            gallery_elements.extend(s_elems);
                            gallery_elements.extend(p_elems);
                        } else if namespace == "malus-widget-editor" {
                            widget_card_elements.extend(s_elems);
                            widget_card_elements.extend(p_elems);
                        } else if matches!(surface.layer(), Layer::Background | Layer::Bottom) {
                            lower_elements.extend(s_elems);
                            upper_elements.extend(p_elems);
                        } else if surface.layer() == Layer::Top {
                            // Por protocolo wlr-layer-shell, Layer::Top está por debajo de ventanas a pantalla completa.
                            // Solo se dibuja en capas superiores cuando NO hay una ventana a pantalla completa en este monitor.
                            if !has_fullscreen_window && !is_collapsed_dock {
                                let elements = if crate::state::is_dock_namespace(namespace) { &mut dock_elements } else { &mut upper_elements };
                                elements.extend(s_elems);
                                elements.extend(p_elems);
                            }
                        } else {
                            upper_elements.extend(s_elems);
                            upper_elements.extend(p_elems);
                        }
                    }
                }
                let dock_elements_len = dock_elements.len();
                upper_elements.splice(0..0, dock_elements);
                upper_elements.extend(gallery_elements);
                upper_elements.extend(widget_card_elements);
                if let Some(ext_lock_surf) =
                    state.authorized_ext_lock_surface_for_output(&out_surface.output.name())
                {
                    let elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                        render_elements_from_surface_tree(
                            &mut renderer,
                            ext_lock_surf.wl_surface(),
                            (0, 0),
                            smithay::utils::Scale::from(scale),
                            1.0,
                            Kind::Unspecified,
                        );
                    lock_elements.extend(elems);
                }

                let is_dark_theme = crate::state::is_dark_color_scheme();
                state.sync_quicklook_zooms(now);
                let stage_alpha = state.gallery_windows.output_alpha(&out_surface.output.name(), now);
                let stage_frame = {
                    let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                    crate::stage_draw::prepare(
                        &mut state,
                        &mut renderer,
                        window_squircle_shader.as_deref(),
                        blur.as_deref_mut(),
                        crate::stage_draw::Canvas {
                            output: &out_surface.output.name(),
                            geo: output_geo,
                            screen: out_surface.size,
                            scale,
                            radius: win_phys_r,
                            dark: is_dark_theme,
                            alpha: stage_alpha,
                        },
                    )
                };
                let mut window_render_data = Vec::new();
                for window in state.space.elements() {
                    if let Some(loc) = state.space.element_location(window) {
                        let geo = window.geometry();
                        let Some(main_surface) = window.wl_surface() else {
                            continue;
                        };

                        let trans_opt = state.snap_transitions.get(main_surface.as_ref()).cloned();
                        let transition_layout = trans_opt
                            .as_ref()
                            .map(|trans| trans.render_geometry(geo, output_geo.loc, scale, now));
                        let (effective_loc, effective_size, is_transitioning) =
                            if let Some((eloc, esize, ..)) = transition_layout {
                                (eloc, esize, true)
                            } else {
                                (loc, geo.size, false)
                            };

                        let win_flags = crate::state::WindowRenderFlags::from_window(
                            window,
                            main_surface.as_ref(),
                        );
                        // Zoom de apertura/cierre de Quick Look y de aparición del panel
                        // Abrir/Guardar (solo ellos están en `quicklook_zooms`):
                        // (fotograma, rectángulo visible).
                        let final_rect = crate::quicklook_zoom::ZRect {
                            x: loc.x as f64,
                            y: loc.y as f64,
                            w: geo.size.w as f64,
                            h: geo.size.h as f64,
                        };
                        let ql_zoom = if !is_transitioning {
                            state
                                .quicklook_zooms
                                .get(main_surface.as_ref())
                                .and_then(|z| z.frame(final_rect, now))
                                .map(|f| (f, crate::quicklook_zoom::frame_rect(final_rect, f)))
                        } else {
                            None
                        };
                        // «Editar controles» desvanece las de su pantalla (`gallery_windows`).
                        let windows_alpha = state.gallery_windows.window_alpha(main_surface.as_ref(), now);
                        let ql_zoom = if windows_alpha < 1.0 {
                            let (f, rect) = ql_zoom
                                .unwrap_or((crate::quicklook_zoom::rest_frame(final_rect), final_rect));
                            Some((
                                crate::quicklook_zoom::ZoomFrame { alpha: f.alpha * windows_alpha, ..f },
                                rect,
                            ))
                        } else {
                            ql_zoom
                        };
                        if ql_zoom.is_some_and(|(f, _)| f.alpha <= 0.001) {
                            continue;
                        }
                        let uses_ssd = win_flags.uses_ssd;
                        let ssd_top = if uses_ssd {
                            crate::ssd::SSD_TITLEBAR_HEIGHT
                        } else {
                            0
                        };
                        // Con el escritorio a la vista, dónde se dibuja apartada.
                        let window_id = state.window_ids.get(main_surface.as_ref()).copied();
                        if state.stage.draws(window_id) {
                            continue;
                        }
                        let crate::show_desktop::Placement::At(aside) =
                            state.show_desktop.placement(window_id, &out_surface.output.name())
                        else {
                            continue;
                        };
                        let win_global_rect = Rectangle::new(
                            Point::from((effective_loc.x, effective_loc.y - ssd_top)),
                            Size::from((effective_size.w, effective_size.h + ssd_top)),
                        );
                        let win_global_rect = Rectangle::new(
                            win_global_rect.loc + aside.to_i32_round(),
                            win_global_rect.size,
                        );
                        // Lo que se queda atrás puede seguir en la pantalla de la que ya ha salido.
                        let bulge =
                            state.jelly.overflow(main_surface.as_ref(), state.desktop_dock_cfg.jelly_strength());
                        let seen_rect = Rectangle::new(
                            win_global_rect.loc - Point::from((bulge, bulge)),
                            win_global_rect.size + Size::from((bulge * 2, bulge * 2)),
                        );
                        if output_geo.overlaps(seen_rect) {
                            let (
                                phys_loc,
                                transition_clip,
                                content_offset,
                                content_size,
                                win_screen_rect,
                            ) = if let Some((_, _, pl, clip_rect, c_off, c_sz, w_rect)) =
                                transition_layout
                            {
                                (pl, clip_rect, c_off, c_sz, w_rect)
                            } else if let Some((zf, zr)) = ql_zoom {
                                let k = zf.k;
                                let sx = zr.x - geo.loc.x as f64 * k - output_geo.loc.x as f64;
                                let sy = zr.y - geo.loc.y as f64 * k - output_geo.loc.y as f64;
                                let pl = Point::from((
                                    (sx * scale).round() as i32,
                                    (sy * scale).round() as i32,
                                ));
                                let c_off = Point::from((
                                    (geo.loc.x as f64 * k * scale).round() as i32,
                                    (geo.loc.y as f64 * k * scale).round() as i32,
                                ));
                                let c_sz = Size::from((
                                    ((geo.size.w as f64 * k * scale).round() as i32).max(1),
                                    ((geo.size.h as f64 * k * scale).round() as i32).max(1),
                                ));
                                let w_rect = Rectangle::new(
                                    Point::from((
                                        ((zr.x - output_geo.loc.x as f64) * scale).round() as i32,
                                        ((zr.y - output_geo.loc.y as f64) * scale).round() as i32,
                                    )),
                                    c_sz,
                                );
                                (pl, None, c_off, c_sz, w_rect)
                            } else {
                                let pl = (loc - geo.loc - output_geo.loc)
                                    .to_physical_precise_round(scale);
                                let c_off = geo.loc.to_physical_precise_round(scale);
                                let c_sz = geo.size.to_physical_precise_round(scale);
                                let w_rect = Rectangle::new(
                                    (loc - output_geo.loc).to_physical_precise_round(scale),
                                    geo.size.to_physical_precise_round(scale),
                                );
                                (pl, None, c_off, c_sz, w_rect)
                            };

                            let aside: Point<i32, Physical> = aside.to_physical(scale).to_i32_round();
                            let phys_loc = phys_loc + aside;
                            let transition_clip =
                                transition_clip.map(|r| Rectangle::new(r.loc + aside, r.size));
                            let win_screen_rect =
                                Rectangle::new(win_screen_rect.loc + aside, win_screen_rect.size);

                            let win_surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                                render_elements_from_surface_tree(
                                    &mut renderer,
                                    main_surface.as_ref(),
                                    phys_loc,
                                    smithay::utils::Scale::from(scale),
                                    ql_zoom.map_or(1.0, |(f, _)| f.alpha),
                                    Kind::Unspecified,
                                );
                            // (alfa, escala, origen físico de la superficie) del zoom de Quick Look.
                            let zoom_fx = ql_zoom.map(|(f, _)| (f.alpha, f.k, phys_loc));
                            // Captura viva para el efecto de cierre: Agujero Negro (si está activo)
                            // o zoom de cierre de los modales (ADR 0021), que no depende de él.
                            let is_modal_zoom = state
                                .quicklook_zooms
                                .get(main_surface.as_ref())
                                .is_some_and(|z| z.profile.is_modal());
                            if !is_transitioning
                                && zoom_fx.is_none()
                                && (state.desktop_dock_cfg.black_hole_close_effect || is_modal_zoom)
                            {
                                let snap_root_id =
                                    smithay::backend::renderer::element::Id::from_wayland_resource(
                                        main_surface.as_ref(),
                                    );
                                crate::black_hole::update_cached_window_snapshot(
                                    &mut state.cached_close_snapshots,
                                    main_surface.as_ref(),
                                    &win_surfaces,
                                    &snap_root_id,
                                    phys_loc,
                                    scale,
                                );
                            }

                            // (superficies, rectángulo del cuerpo, efectos, flecha superior estilo
                            // Finder: franja de la flecha, radio del cuerpo en px físicos y
                            // contorno del pico para su sombra, si el cliente anunció dónde cae).
                            let mut popup_elems: Vec<PopupDraw> = Vec::new();
                            let mut popup_shadow_rects = Vec::new();
                            let popup_effects_enabled = win_flags.popup_effects_enabled;
                            let raw_popups: Vec<_> =
                                smithay::desktop::PopupManager::popups_for_surface(
                                    main_surface.as_ref(),
                                )
                                .collect();
                            for (popup, popup_offset) in super::order_popups_back_to_front(
                                raw_popups,
                                |(popup, _)| super::popup_nesting_depth(popup),
                            ) {
                                // Los globos no se funden: vuelven con la ventana ya opaca.
                                if windows_alpha < 1.0 {
                                    break;
                                }
                                let popup_geometry = popup.geometry();
                                let popup_rect = Rectangle::new(
                                    phys_loc
                                        + (geo.loc + popup_offset).to_physical_precise_round(scale),
                                    popup_geometry.size.to_physical_precise_round(scale),
                                );
                                let arrow_shape = state
                                    .popup_arrow_shapes
                                    .get(popup.wl_surface())
                                    .copied()
                                    .filter(|_| popup_effects_enabled);
                                let (popup_rect, popup_arrow) = match arrow_shape {
                                    Some(shape) => {
                                        let (body, arrow) =
                                            super::split_popup_arrow(popup_rect, &shape, scale);
                                        (body, Some(arrow))
                                    }
                                    None => (popup_rect, None),
                                };
                                if popup_effects_enabled {
                                    popup_shadow_rects.push(popup_rect);
                                }
                                let offset = (geo.loc + popup_offset - popup_geometry.loc)
                                    .to_physical_precise_round(scale);
                                let p_elems = render_elements_from_surface_tree(
                                    &mut renderer,
                                    popup.wl_surface(),
                                    phys_loc + offset,
                                    smithay::utils::Scale::from(scale),
                                    1.0,
                                    Kind::Unspecified,
                                );
                                popup_elems.push((
                                    p_elems,
                                    popup_rect,
                                    popup_effects_enabled,
                                    popup_arrow,
                                ));
                            }

                            let (is_fullscreen, is_maximized) = window
                                .toplevel()
                                .map(|t| {
                                    let states = &t.current_state().states;
                                    (
                                        states.contains(XdgState::Fullscreen),
                                        states.contains(XdgState::Maximized),
                                    )
                                })
                                .or_else(|| {
                                    window
                                        .x11_surface()
                                        .map(|x| (x.is_fullscreen(), x.is_maximized()))
                                })
                                .unwrap_or((false, false));
                            // Al restaurar, el cliente sigue «maximizado» hasta casi el final de la
                            // animación, pero ya se dibuja como ventana flotante.
                            let is_maximized = is_maximized
                                && !trans_opt.as_ref().is_some_and(|trans| trans.restoring);

                            let kb_focus_now = state.seat.get_keyboard().and_then(|k| k.current_focus());
                            let is_active =
                                state.is_window_visually_active(window, kb_focus_now.as_ref());

                            let is_firefox = win_flags.is_firefox;
                            let is_translucent = win_flags.is_translucent;
                            let is_branches = win_flags.is_branches;
                            let is_full_translucent = win_flags.is_full_translucent;
                            let root_id =
                                smithay::backend::renderer::element::Id::from_wayland_resource(
                                    main_surface.as_ref(),
                                );

                            let should_round = win_phys_r.is_some() && !is_fullscreen;

                            let win_screen_rect = if transition_clip.is_none() && !uses_ssd {
                                crate::window_corners::effective_shadow_rect_for_window(
                                    &win_surfaces,
                                    &root_id,
                                    win_screen_rect,
                                    scale,
                                    is_translucent,
                                    uses_ssd,
                                )
                            } else {
                                win_screen_rect
                            };

                            let (win_screen_rect, ssd_elem) = if uses_ssd {
                                // Con zoom (modal que se abre, ADR 0021) la barra se dibuja a la
                                // escala del fotograma y con su opacidad, pegada al contenido.
                                let (tb_scale, tb_alpha) =
                                    zoom_fx.map_or((scale, 1.0), |(a, k, _)| (scale * k, a));
                                let tb_phys_h =
                                    (crate::ssd::SSD_TITLEBAR_HEIGHT as f64 * tb_scale).round() as i32;
                                let tb_loc = Point::from((
                                    win_screen_rect.loc.x,
                                    win_screen_rect.loc.y - tb_phys_h,
                                ));
                                let full_rect = Rectangle::new(
                                    tb_loc,
                                    Size::from((
                                        win_screen_rect.size.w,
                                        win_screen_rect.size.h + tb_phys_h,
                                    )),
                                );
                                let ssd_title = crate::state::window_title_for_ssd(window);
                                let elem = state.ssd.render_element_for_window_alpha(
                                    &mut renderer,
                                    main_surface.as_ref(),
                                    tb_loc,
                                    win_screen_rect.size.w,
                                    tb_phys_h,
                                    tb_scale,
                                    &ssd_title,
                                    is_active,
                                    is_dark_theme,
                                    tb_alpha,
                                );
                                (full_rect, elem)
                            } else {
                                (win_screen_rect, None)
                            };

                            let window_tone = super::window_glass_tone(is_translucent, win_flags.is_terminal, is_dark_theme);
                            window_render_data.push((
                                root_id,
                                win_surfaces,
                                popup_elems,
                                popup_shadow_rects,
                                should_round,
                                is_active,
                                win_screen_rect,
                                content_offset,
                                content_size,
                                is_firefox,
                                is_translucent,
                                transition_clip,
                                ssd_elem,
                                is_maximized,
                                is_branches,
                                is_full_translucent,
                                zoom_fx,
                                window_tone,
                                ));
                        }
                    }
                }

                let jelly_frame = {
                    let places: Vec<_> = window_render_data.iter().map(|w| (w.0.clone(), w.6, w.5)).collect();
                    let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                    crate::jelly::prepare(
                        &mut state,
                        &mut renderer,
                        window_squircle_shader.as_deref(),
                        blur.as_deref_mut(),
                        crate::stage_draw::Canvas {
                            output: &out_surface.output.name(),
                            geo: output_geo,
                            screen: out_surface.size,
                            scale,
                            radius: win_phys_r,
                            dark: is_dark_theme,
                            alpha: 1.0,
                        },
                        &places,
                    )
                };

                let bent_widgets = crate::jelly::tiles::prepare(
                    &mut state,
                    &mut renderer,
                    (&out_surface.output.name(), &layer_map),
                    desk_layer.as_ref(),
                    scale,
                    &desk_glass,
                    &lower_elements,
                );
                let osk_blur_has_glass = blur_pipeline
                    .as_ref()
                    .and_then(|b| b.lock().ok())
                    .is_some_and(|b| b.has_control_center_glass());
                let bent_osk = crate::jelly::overlay::prepare(
                    &mut state,
                    &mut renderer,
                    (&out_surface.output.name(), &layer_map, output_geo),
                    out_surface.size,
                    scale,
                    is_dark_theme,
                    osk_blur_has_glass,
                    &upper_elements,
                );

                // Inicializar shaders y pipelines declarativos de renderizado una sola vez por contexto GL
                if state.renderer_context_id.is_none() {
                    state.renderer_context_id = Some(renderer.context_id());
                }
                if !window_squircle_init_attempted {
                    window_squircle_init_attempted = true;
                    cc_text_shader = crate::cc_glass::VibrantTextShader::new(&mut renderer);
                    state.cc_glass_ready = cc_text_shader.is_some();
                    window_squircle_shader =
                        crate::window_corners::WindowSquircleShader::new(&mut renderer)
                            .map(std::sync::Arc::new);
                }
                if !shadow_init_attempted {
                    shadow_init_attempted = true;
                    shadow_pipeline = renderer
                        .with_context(|gl| crate::shadow::WindowShadowPipeline::new(gl))
                        .ok()
                        .flatten()
                        .map(std::sync::Arc::new);
                }
                if !blur_init_attempted {
                    blur_init_attempted = true;
                    blur_pipeline = renderer
                        .with_context(|gl| crate::blur::GaussianBlur::new(gl))
                        .ok()
                        .flatten()
                        .map(|b| std::sync::Arc::new(std::sync::Mutex::new(b)));
                }
                if !black_hole_init_attempted {
                    black_hole_init_attempted = true;
                    black_hole_pipeline = renderer
                        .with_context(|gl| crate::black_hole::BlackHolePipeline::new(gl))
                        .ok()
                        .flatten();
                }
                if !genie_init_attempted {
                    genie_init_attempted = true;
                    genie_pipeline = renderer
                        .with_context(|gl| crate::magic_lamp::GeniePipeline::new(gl))
                        .ok()
                        .flatten();
                }
                if !state.pending_black_holes.is_empty()
                    || !state.active_animations.is_empty()
                    || !genie_snapshots.is_empty()
                {
                    let mut blur_guard = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                    if !state.pending_black_holes.is_empty() {
                        let out_name = out_surface.output.name();
                        for pending in &state.pending_black_holes {
                            if let Some(active) = crate::black_hole::capture_closing_window_texture(
                                &mut renderer,
                                &mut state.ssd,
                                window_squircle_shader.as_deref(),
                                blur_guard.as_deref_mut(),
                                pending,
                                &out_name,
                                output_geo,
                                out_surface.size,
                                scale,
                                win_phys_r,
                                is_dark_theme,
                            ) {
                                active_black_holes.push(active);
                            }
                        }
                    }
                    crate::capture::capture_pending_genie_snapshots(
                        &mut state,
                        &mut renderer,
                        window_squircle_shader.as_deref(),
                        blur_guard.as_deref_mut(),
                        &mut genie_snapshots,
                        output_geo,
                        out_surface.size,
                        true,
                        scale,
                        win_phys_r,
                        is_dark_theme,
                        now,
                    );
                }

                // Captura aislada de una ventana en PNG con el fondo transparente, o solo del fondo de pantalla.
                if !state.pending_window_screenshot_requests.is_empty() {
                    let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                    crate::capture::process_window_captures(
                        &mut state,
                        &mut renderer,
                        window_squircle_shader.as_deref(),
                        blur.as_deref_mut(),
                        &wallpaper_gpu,
                        &out_name,
                        output_geo,
                        out_surface.size,
                        scale,
                        win_phys_r,
                        is_dark_theme,
                    );
                }

                // Capturas offscreen de Continuidad Espacial (Pantalla Externa Virtual y Ventana Remota Individual).
                state.cast_window(&mut renderer, window_squircle_shader.as_deref(), is_dark_theme);
                state.tick_spatial_captures(
                    &mut renderer,
                    window_squircle_shader.as_deref(),
                    is_dark_theme,
                );

                let canopy_frame = if state
                    .canopy
                    .should_render_on_output(&out_surface.output.name())
                {
                    let gpu_glass = blur_pipeline
                        .as_ref()
                        .and_then(|b| b.lock().ok())
                        .is_some_and(|b| b.has_control_center_glass());
                    if let Some((spot_rect, mask_opt, mask_sz, spot_alpha)) = state
                        .canopy
                        .prepare_frame(output_geo, scale, is_dark_theme, gpu_glass)
                    {
                        let mask_vec = mask_opt.map(|s| s.to_vec());
                        let glass = state.canopy.glass(spot_rect.loc, scale, spot_alpha, is_dark_theme);
                        state
                            .canopy
                            .create_render_element(
                                &mut renderer,
                                spot_rect.loc.to_f64(),
                                spot_alpha,
                            )
                            .map(|elem| (spot_rect, mask_vec, mask_sz, spot_alpha, glass, elem))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let canopy_drag_elem = if state.canopy.has_active_drag_or_poof() {
                    state.canopy.prepare_drag_render_element(
                        &mut renderer,
                        output_geo,
                        scale,
                        is_dark_theme,
                    )
                } else {
                    None
                };

                let screenshot_ui_frame = if state
                    .screenshot_ui
                    .should_render_on_output(&out_surface.output.name())
                {
                    let gpu_glass = blur_pipeline
                        .as_ref()
                        .and_then(|b| b.lock().ok())
                        .is_some_and(|b| b.has_control_center_glass());
                    state.screenshot_ui.render_frame(
                        &mut renderer,
                        output_geo,
                        scale,
                        is_dark_theme,
                        gpu_glass,
                    )
                } else {
                    None
                };

                let snap_layouts_frame = if state
                    .snap_layouts
                    .should_render_on_output(&out_surface.output.name())
                {
                    let gpu_glass = blur_pipeline
                        .as_ref()
                        .and_then(|b| b.lock().ok())
                        .is_some_and(|b| b.has_control_center_glass());
                    if let Some((card_rect, mask_opt, mask_sz, snap_alpha)) = state
                        .snap_layouts
                        .prepare_frame(
                            &out_surface.output.name(),
                            output_geo,
                            scale,
                            is_dark_theme,
                            gpu_glass,
                        )
                    {
                        let mask_vec = mask_opt.map(|s| s.to_vec());
                        let glass = state.snap_layouts.glass(card_rect, scale, snap_alpha, is_dark_theme);
                        state
                            .snap_layouts
                            .create_render_element(&mut renderer, card_rect.loc, snap_alpha)
                            .map(|elem| (card_rect, mask_vec, mask_sz, snap_alpha, glass, elem))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let quick_note_peek_frame = if state
                    .quick_note_peek
                    .should_render_on_output(&out_surface.output.name())
                {
                    state.quick_note_peek.prepare_frame(
                        &mut renderer,
                        &out_surface.output.name(),
                        output_geo,
                        scale,
                        is_dark_theme,
                    )
                } else {
                    None
                };
                let snap_layouts_preview = state
                    .snap_layouts
                    .hovered_preview_rect(&out_surface.output.name())
                    .filter(|preview| output_geo.overlaps(*preview));
                let media_osd_frame = if state.media_keys.should_render_on_output(&out_surface.output.name()) {
                    let usable_zone = state.usable_zone_from_layer_map(&out_surface.output, &layer_map);
                    let glass_ready = blur_pipeline
                        .as_ref()
                        .and_then(|b| b.lock().ok())
                        .is_some_and(|b| b.has_control_center_glass());
                    state.media_keys.prepare_frame(
                        &mut renderer,
                        &out_surface.output.name(),
                        output_geo,
                        usable_zone,
                        scale,
                        crate::media_keys::OsdLook::new(
                            &state.control_center_cfg,
                            is_dark_theme,
                            glass_ready,
                        ),
                        now,
                    )
                } else {
                    None
                };
                let sticky_hud_frame =
                    if state.sticky_hud.should_render_on_output(&out_surface.output.name(), now) {
                        let usable_zone =
                            state.usable_zone_from_layer_map(&out_surface.output, &layer_map);
                        let glass_ready = blur_pipeline
                            .as_ref()
                            .and_then(|b| b.lock().ok())
                            .is_some_and(|b| b.has_control_center_glass());
                        state.sticky_hud.prepare_frame(
                            &mut renderer,
                            &out_surface.output.name(),
                            output_geo,
                            usable_zone,
                            scale,
                            crate::media_keys::OsdLook::new(
                                &state.control_center_cfg,
                                is_dark_theme,
                                glass_ready,
                            ),
                            media_osd_frame.is_some(),
                            now,
                        )
                    } else {
                        None
                    };
                let app_switcher_deck_frame =
                    if state.deck_should_render_on_output(&out_surface.output.name()) {
                        let deck_windows = state.deck_windows_for_render();
                        let app_switcher = &mut state.app_switcher;
                        let ssd = &mut state.ssd;
                        crate::app_switcher::prepare_deck_cards(
                            &mut renderer,
                            &mut app_switcher.deck,
                            ssd,
                            &app_switcher.items,
                            &deck_windows,
                            output_geo,
                            scale,
                            win_corner_radius_pt,
                            is_dark_theme,
                            now,
                        )
                    } else {
                        None
                    };

                let app_switcher_bar_frame =
                    if state.app_switcher.bar.is_on_output(&out_surface.output.name()) {
                        state.app_switcher.bar.prepare(
                            &mut renderer,
                            &state.app_switcher.items,
                            state.app_switcher.selected_index,
                            &state.dock_cfg.apps,
                            out_surface.size,
                            scale,
                            is_dark_theme,
                            now,
                        )
                    } else {
                        None
                    };
                // Abierta y quieta no pide fotogramas; mientras se funde, sí.
                let app_switcher_bar_closing =
                    app_switcher_bar_frame.is_some() && state.app_switcher.bar.is_closing();

                let damage_buffers_per_event = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
                let expose_rev_changed =
                    out_surface.last_expose_revision != state.expose.render_revision;
                let workspace_rev_changed =
                    out_surface.last_workspace_revision != state.workspace_revision;
                if expose_just_closed || expose_rev_changed || workspace_rev_changed {
                    out_surface.full_damage_buffers = out_surface
                        .full_damage_buffers
                        .max(damage_buffers_per_event);
                    out_surface.pending_damage_buffers = out_surface
                        .pending_damage_buffers
                        .max(damage_buffers_per_event);
                }

                // ─── CÁLCULO DE DAMAGE TRACKING POR PANTALLA CON SMITHAY ───
                let tracker_elements: Vec<MalusDrmElement> = if ENABLE_DAMAGE_TRACKING {
                    let mut tracker_elements: Vec<MalusDrmElement> = Vec::new();

                    for elem in &cursor_elems {
                        tracker_elements.push(MalusDrmElement::Wayland(elem));
                    }
                    for elem in &dnd_elems {
                        tracker_elements.push(MalusDrmElement::Wayland(elem));
                    }
                    if let Some(ref fallback_elem) = dnd_fallback_elem {
                        tracker_elements.push(MalusDrmElement::Memory(fallback_elem));
                    }
                    let popup_corner_radius =
                        (super::POPUP_MENU_CORNER_RADIUS_LOGICAL * scale) as f32;
                    let mut live_popup_keys = std::collections::HashSet::new();
                    for (popups, popup_rect, shape) in topbar_popups.iter().rev() {
                        let topbar_popup_r = super::topbar_popup_radius(
                            *popup_rect,
                            out_surface.size,
                            scale,
                            shape.map(|s| s.radius),
                        );
                        let popup_key = popups
                            .first()
                            .map(|elem| elem.id().clone())
                            .unwrap_or_else(smithay::backend::renderer::element::Id::new);
                        live_popup_keys.insert(popup_key.clone());
                        let (blur_id, shadow_id, effect_commit) = popup_effect_ids_for(
                            &mut out_surface.popup_effect_ids,
                            popup_key,
                            *popup_rect,
                        );
                        for elem in popups {
                            tracker_elements.push(MalusDrmElement::Wayland(elem));
                        }
                        if let Some(blur) = blur_pipeline.as_ref() {
                            let menu_blur = crate::blur::BlurRenderElement::for_popup(
                                blur_id,
                                effect_commit,
                                blur.clone(),
                                *popup_rect,
                                topbar_popup_r.round(),
                                out_surface.size,
                            );
                            tracker_elements.push(MalusDrmElement::Blur(menu_blur));
                        }
                        if let Some(pipeline) = shadow_pipeline.as_ref() {
                            let menu_shadow = crate::shadow::MenuShadowRenderElement::new(
                                shadow_id,
                                effect_commit,
                                pipeline.clone(),
                                *popup_rect,
                                topbar_popup_r,
                                scale,
                            );
                            tracker_elements.push(MalusDrmElement::MenuShadow(menu_shadow));
                        }
                    }
                    for (popups, popup_rect, is_submenu, _, kind) in dock_popups.iter().rev() {
                        let base_blur_rect = if *is_submenu {
                            super::dock_submenu_blur_rect(*popup_rect, scale)
                        } else {
                            super::dock_popover_blur_rect(*popup_rect, scale)
                        };
                        let popup_key = popups
                            .first()
                            .map(|elem| elem.id().clone())
                            .unwrap_or_else(smithay::backend::renderer::element::Id::new);
                        live_popup_keys.insert(popup_key.clone());

                        let is_folder_stack = !*is_submenu && *kind == Some(DockPopupKind::Folder);
                        let is_wide_stack =
                            is_folder_stack && super::is_dock_folder_grid(base_blur_rect, *kind, scale);
                        let is_frameless_fan =
                            is_folder_stack && state.dock_folder_popup_frameless;
                        let (blur_rect, shadow_rect, anim_transform, show_popup) = if is_folder_stack {
                            let anim_t_open = if let Some((close_start, close_dur)) =
                                state.dock_folder_popup_closing
                            {
                                let t_close = (close_start.elapsed().as_secs_f64()
                                    / close_dur.as_secs_f64().max(0.05))
                                    .clamp(0.0, 1.0);
                                Some(1.0 - t_close)
                            } else {
                                let opened_at = *out_surface
                                    .dock_stack_popup_opened_at
                                    .entry(popup_key.clone())
                                    .or_insert_with(Instant::now);
                                let t_open = (opened_at.elapsed().as_secs_f64() * 1000.0
                                    / super::DOCK_STACK_ANIM_DURATION_MS)
                                    .clamp(0.0, 1.0);
                                if t_open < 1.0 {
                                    Some(t_open)
                                } else {
                                    None
                                }
                            };

                            if let Some(t_open) = anim_t_open {
                                let (s, shift_logical) = super::dock_stack_anim_state(t_open);
                                let shift_px = shift_logical * scale;
                                let shift_i = shift_px.round() as i32;
                                let (anchor_phys, delta_phys) = match dock_position {
                                    malus_de_common::config::DockPosition::Bottom => {
                                        let ax = if is_frameless_fan {
                                            (base_blur_rect.loc.x + base_blur_rect.size.w
                                                - (78.0 * scale).round() as i32)
                                                .clamp(
                                                    base_blur_rect.loc.x,
                                                    base_blur_rect.loc.x + base_blur_rect.size.w,
                                                )
                                        } else {
                                            base_blur_rect.loc.x + base_blur_rect.size.w / 2
                                        };
                                        (
                                            smithay::utils::Point::from((
                                                ax,
                                                base_blur_rect.loc.y + base_blur_rect.size.h,
                                            )),
                                            smithay::utils::Point::from((0, shift_i)),
                                        )
                                    }
                                    malus_de_common::config::DockPosition::Left => (
                                        smithay::utils::Point::from((
                                            base_blur_rect.loc.x,
                                            base_blur_rect.loc.y + base_blur_rect.size.h / 2,
                                        )),
                                        smithay::utils::Point::from((-shift_i, 0)),
                                    ),
                                    malus_de_common::config::DockPosition::Right => (
                                        smithay::utils::Point::from((
                                            base_blur_rect.loc.x + base_blur_rect.size.w,
                                            base_blur_rect.loc.y + base_blur_rect.size.h / 2,
                                        )),
                                        smithay::utils::Point::from((shift_i, 0)),
                                    ),
                                };
                                let anim_rect = super::animate_dock_stack_blur_rect(
                                    base_blur_rect,
                                    s,
                                    shift_px,
                                    dock_position,
                                );
                                (
                                    anim_rect,
                                    anim_rect,
                                    Some((anchor_phys, s, delta_phys)),
                                    t_open >= 0.03,
                                )
                            } else {
                                (base_blur_rect, *popup_rect, None, true)
                            }
                        } else {
                            (base_blur_rect, *popup_rect, None, true)
                        };

                        let dock_popup_radius = if *is_submenu {
                            super::dock_submenu_corner_radius(blur_rect, scale)
                        } else if is_wide_stack {
                            let ratio = (blur_rect.size.w as f64
                                / base_blur_rect.size.w.max(1) as f64)
                                .clamp(0.4, 1.05);
                            ((super::DOCK_FOLDER_GRID_CORNER_RADIUS_LOGICAL * ratio * scale) as f32)
                                .min(blur_rect.size.w as f32 * 0.5)
                                .min(blur_rect.size.h as f32 * 0.5)
                        } else {
                            super::dock_popover_corner_radius(blur_rect, *kind, scale)
                        };
                        let (blur_id, shadow_id, effect_commit) = popup_effect_ids_for(
                            &mut out_surface.popup_effect_ids,
                            popup_key,
                            blur_rect,
                        );
                        if show_popup {
                            for elem in popups {
                                if let Some((anchor_phys, s, delta_phys)) = anim_transform {
                                    let rescaled = smithay::backend::renderer::element::utils::RescaleRenderElement::from_element(
                                        elem,
                                        anchor_phys,
                                        smithay::utils::Scale::from(s),
                                    );
                                    let relocated = smithay::backend::renderer::element::utils::RelocateRenderElement::from_element(
                                        rescaled,
                                        delta_phys,
                                        smithay::backend::renderer::element::utils::Relocate::Relative,
                                    );
                                    tracker_elements.push(MalusDrmElement::WaylandScaled(relocated));
                                } else {
                                    tracker_elements.push(MalusDrmElement::Wayland(elem));
                                }
                            }
                            if !is_frameless_fan {
                                if let Some(blur) = blur_pipeline.as_ref() {
                                    let menu_blur = crate::blur::BlurRenderElement::for_popup(
                                        blur_id,
                                        effect_commit,
                                        blur.clone(),
                                        blur_rect,
                                        dock_popup_radius.round(),
                                        out_surface.size,
                                    );
                                    tracker_elements.push(MalusDrmElement::Blur(menu_blur));
                                }
                                if let Some(pipeline) = shadow_pipeline.as_ref() {
                                    let menu_shadow = crate::shadow::MenuShadowRenderElement::new(
                                        shadow_id,
                                        effect_commit,
                                        pipeline.clone(),
                                        shadow_rect,
                                        dock_popup_radius,
                                        scale,
                                    );
                                    tracker_elements.push(MalusDrmElement::MenuShadow(menu_shadow));
                                }
                            }
                        }
                    }
                    for (popups, popup_rect) in wallpaper_popups.iter().rev() {
                        let popup_key = popups
                            .first()
                            .map(|elem| elem.id().clone())
                            .unwrap_or_else(smithay::backend::renderer::element::Id::new);
                        live_popup_keys.insert(popup_key.clone());
                        let (blur_id, shadow_id, effect_commit) = popup_effect_ids_for(
                            &mut out_surface.popup_effect_ids,
                            popup_key,
                            *popup_rect,
                        );
                        for elem in popups {
                            tracker_elements.push(MalusDrmElement::Wayland(elem));
                        }
                        if let Some(blur) = blur_pipeline.as_ref() {
                            let menu_blur = crate::blur::BlurRenderElement::for_popup(
                                blur_id,
                                effect_commit,
                                blur.clone(),
                                *popup_rect,
                                popup_corner_radius.round(),
                                out_surface.size,
                            );
                            tracker_elements.push(MalusDrmElement::Blur(menu_blur));
                        }
                        if let Some(pipeline) = shadow_pipeline.as_ref() {
                            let menu_shadow = crate::shadow::MenuShadowRenderElement::new(
                                shadow_id,
                                effect_commit,
                                pipeline.clone(),
                                *popup_rect,
                                popup_corner_radius,
                                scale,
                            );
                            tracker_elements.push(MalusDrmElement::MenuShadow(menu_shadow));
                        }
                    }
                    out_surface
                        .popup_effect_ids
                        .retain(|k, _| live_popup_keys.contains(k));
                    out_surface
                        .dock_stack_popup_opened_at
                        .retain(|k, _| live_popup_keys.contains(k));
                    for elem in &upper_elements {
                        let dock_rect = dock_clip_roots
                            .iter()
                            .find(|(root_id, _)| *elem.id() == *root_id)
                            .map(|(_, rect)| *rect);
                        if let Some(rect) = dock_rect {
                            // Sin máscara: el cliente pinta el fondo del Dock ya en squircle.
                            tracker_elements.push(MalusDrmElement::Wayland(elem));

                            if state.dock_cfg.effective_blur_enabled()
                                || state.dock_cfg.effective_refraction_enabled()
                            {
                                if let Some(blur) = blur_pipeline.as_ref() {
                                    let refract_intensity = if state.dock_cfg.effective_refraction_enabled() {
                                        state.dock_cfg.clamped_refraction_intensity()
                                    } else {
                                        0.0
                                    };
                                    let dock_blur =
                                        crate::blur::BlurRenderElement::for_dock_with_refraction(
                                            smithay::backend::renderer::element::Id::new(),
                                            smithay::backend::renderer::utils::CommitCounter::default(),
                                            blur.clone(),
                                            rect,
                                            32.0 * scale as f32,
                                            out_surface.size,
                                            refract_intensity,
                                        );
                                    tracker_elements.push(MalusDrmElement::Blur(dock_blur));
                                }
                            }

                            if let Some(pipeline) = shadow_pipeline.as_ref() {
                                let dock_shadow = crate::shadow::DockShadowRenderElement::new(
                                    smithay::backend::renderer::element::Id::new(),
                                    smithay::backend::renderer::utils::CommitCounter::default(),
                                    pipeline.clone(),
                                    rect,
                                    32.0 * scale as f32,
                                    scale,
                                );
                                tracker_elements.push(MalusDrmElement::DockShadow(dock_shadow));
                            }
                        } else {
                            tracker_elements.push(MalusDrmElement::Wayland(elem));
                        }
                    }
                    if app_switcher_deck_frame.is_none() {
                        for (
                            root_id,
                            win_elems,
                            popups,
                            popup_shadow_rects,
                            should_round,
                            is_active,
                            win_screen_rect,
                            content_offset,
                            content_size,
                            is_firefox,
                            is_translucent,
                            _,
                            ssd_elem,
                            _,
                            is_branches,
                            is_full_translucent,
                            _,
                            _,
                            ) in window_render_data.iter().rev()
                        {
                            for (popup_elems, popup_rect, popup_effects, popup_arrow) in
                                popups.iter().rev()
                            {
                                let win_popup_r = super::window_popup_corner_radius(
                                    *popup_rect,
                                    win_phys_r,
                                    scale,
                                );
                                for elem in popup_elems {
                                    tracker_elements.push(MalusDrmElement::Wayland(elem));
                                }
                                if *popup_effects {
                                    if let Some(blur) = blur_pipeline.as_ref() {
                                        let menu_blur = crate::blur::BlurRenderElement::for_popup(
                                            smithay::backend::renderer::element::Id::new(),
                                            smithay::backend::renderer::utils::CommitCounter::default(),
                                            blur.clone(),
                                            *popup_rect,
                                            win_popup_r.round(),
                                            out_surface.size,
                                        );
                                        tracker_elements.push(MalusDrmElement::Blur(menu_blur));
                                    }
                                    if let Some(pipeline) = shadow_pipeline.as_ref() {
                                        let menu_shadow = crate::shadow::MenuShadowRenderElement::with_arrow(
                                            smithay::backend::renderer::element::Id::new(),
                                            smithay::backend::renderer::utils::CommitCounter::default(),
                                            pipeline.clone(),
                                            *popup_rect,
                                            win_popup_r,
                                            scale,
                                            popup_arrow.and_then(|a| a.outline),
                                        );
                                        tracker_elements.push(MalusDrmElement::MenuShadow(menu_shadow));
                                    }
                                }
                            }
                            let _ = popup_shadow_rects;

                            if let Some(ssd) = ssd_elem {
                                if *should_round && (*is_firefox || ssd_elem.is_some()) {
                                    let tb_geo = ssd.geometry(smithay::utils::Scale::from(1.0));
                                    let sub_offset = smithay::utils::Point::from((
                                        win_screen_rect.loc.x - tb_geo.loc.x,
                                        win_screen_rect.loc.y - tb_geo.loc.y,
                                    ));
                                    let ssd_squircle =
                                        crate::window_corners::SquircleMemoryRenderElement::new(
                                            ssd,
                                            window_squircle_shader.clone(),
                                            tb_geo.size,
                                            sub_offset,
                                            win_screen_rect.size,
                                            win_phys_r.unwrap_or(0),
                                        );
                                    tracker_elements
                                        .push(MalusDrmElement::MemorySquircle(ssd_squircle));
                                } else {
                                    tracker_elements.push(MalusDrmElement::Memory(ssd));
                                }
                            }

                            for elem in win_elems {
                                if *should_round {
                                    if *is_firefox || ssd_elem.is_some() {
                                        let elem_geo =
                                            elem.geometry(smithay::utils::Scale::from(scale));
                                        let sub_offset = smithay::utils::Point::from((
                                            win_screen_rect.loc.x - elem_geo.loc.x,
                                            win_screen_rect.loc.y - elem_geo.loc.y,
                                        ));
                                        let win_squircle = crate::window_corners::SquircleSurfaceRenderElement::new(
                                    elem,
                                    window_squircle_shader.clone(),
                                    elem_geo.size,
                                    sub_offset,
                                    win_screen_rect.size,
                                    win_phys_r.unwrap_or(0),
                                );
                                        tracker_elements
                                            .push(MalusDrmElement::WaylandSquircle(win_squircle));
                                    } else if elem.id() == root_id {
                                        let elem_geo =
                                            elem.geometry(smithay::utils::Scale::from(scale));
                                        let win_squircle = crate::window_corners::SquircleSurfaceRenderElement::new(
                                    elem,
                                    window_squircle_shader.clone(),
                                    elem_geo.size,
                                    *content_offset,
                                    *content_size,
                                    win_phys_r.unwrap_or(0),
                                );
                                        tracker_elements
                                            .push(MalusDrmElement::WaylandSquircle(win_squircle));
                                    } else {
                                        tracker_elements.push(MalusDrmElement::Wayland(elem));
                                    }
                                } else {
                                    tracker_elements.push(MalusDrmElement::Wayland(elem));
                                }
                            }

                            if *is_translucent {
                                let blur_rect = super::translucent_window_blur_rect(
                                    *win_screen_rect,
                                    *is_branches,
                                    *is_translucent,
                                    *is_full_translucent,
                                    win_phys_r,
                                    scale,
                                );
                                let corner_radius = if *should_round {
                                    win_phys_r.unwrap_or(0) as f32
                                } else {
                                    0.0
                                };
                                if let Some(blur) = blur_pipeline.as_ref() {
                                    let win_blur = crate::blur::BlurRenderElement::for_window(
                                        root_id.clone(),
                                        smithay::backend::renderer::utils::CommitCounter::default(),
                                        blur.clone(),
                                        blur_rect,
                                        corner_radius,
                                        out_surface.size,
                                    );
                                    tracker_elements.push(MalusDrmElement::Blur(win_blur));
                                }
                            }

                            // Sombra proyectada como RenderElement declarativo en el tracker de daño
                            if *should_round {
                                if let (Some(r), Some(pipeline)) =
                                    (win_phys_r, shadow_pipeline.as_ref())
                                {
                                    let shadow_elem = crate::shadow::WindowShadowRenderElement::new(
                                        root_id.clone(),
                                        smithay::backend::renderer::utils::CommitCounter::default(),
                                        pipeline.clone(),
                                        *win_screen_rect,
                                        r as f32,
                                        *is_active,
                                        scale,
                                    );
                                    tracker_elements.push(MalusDrmElement::Shadow(shadow_elem));
                                }
                            }
                        }
                    }
                    for elem in &lower_elements {
                        tracker_elements.push(MalusDrmElement::Wayland(elem));
                    }
                    tracker_elements
                } else {
                    Vec::new()
                };

                // Precomputar oclusión (Occlusion Culling) de arriba hacia abajo para evitar overdraw masivo
                let screen_bounds = Rectangle::from_size(out_surface.size);
                let shadow_pad = (80.0 * scale).round() as i32;
                let mut body_occluded = vec![false; window_render_data.len()];
                let mut shadow_occluded = vec![false; window_render_data.len()];
                let mut occluders: Vec<super::OpaqueOccluder> = Vec::new();
                for i in (0..window_render_data.len()).rev() {
                    let win = &window_render_data[i];
                    // Una ventana de gelatina no llena su rectángulo ni se queda en él.
                    if jelly_frame.holds(&win.0) {
                        continue;
                    }
                    let win_rect = win.6;
                    let should_round = win.4;
                    let is_translucent = win.10;
                    let is_transitioning = win.11.is_some();
                    let is_maximized = win.13;
                    let is_branches = win.14;
                    let is_zooming = win.16.is_some();
                    let target_r = if should_round {
                        win_phys_r.unwrap_or(0)
                    } else {
                        0
                    };

                    // Las ventanas maximizadas no proyectan sombra exterior fuera del área útil
                    if is_maximized && !is_transitioning && !is_zooming {
                        shadow_occluded[i] = true;
                    }

                    let raw_shadow_rect = Rectangle::new(
                        (win_rect.loc.x - shadow_pad, win_rect.loc.y - shadow_pad).into(),
                        (
                            win_rect.size.w + shadow_pad * 2,
                            win_rect.size.h + shadow_pad * 2,
                        )
                            .into(),
                    );
                    let shadow_rect = super::clamp_rect_to_bounds(raw_shadow_rect, screen_bounds);

                    for occluder in &occluders {
                        if occluder.contains_rounded_rect(win_rect, target_r) {
                            body_occluded[i] = true;
                        }
                        if !shadow_occluded[i]
                            && occluder.contains_rounded_rect(shadow_rect, target_r)
                        {
                            shadow_occluded[i] = true;
                        }
                        if body_occluded[i] && shadow_occluded[i] {
                            break;
                        }
                    }

                    if !is_translucent && !is_transitioning && !is_zooming {
                        occluders.push(super::OpaqueOccluder {
                            rect: win_rect,
                            corner_radius: target_r,
                        });
                    } else if is_branches && !is_transitioning && !is_zooming {
                        // En Branches solo la barra lateral izquierda (212px lógicos) es translúcida;
                        // el panel derecho de contenido es 100% opaco y ocluye ventanas detrás.
                        let sidebar_w = (212.0 * scale).round() as i32;
                        if win_rect.size.w > sidebar_w {
                            let opaque_right_rect = Rectangle::new(
                                (win_rect.loc.x + sidebar_w, win_rect.loc.y).into(),
                                (win_rect.size.w - sidebar_w, win_rect.size.h).into(),
                            );
                            occluders.push(super::OpaqueOccluder {
                                rect: opaque_right_rect,
                                corner_radius: target_r,
                            });
                        }
                    }
                }

                // Globos y menús de las ventanas que se abren o se cierran en esta pantalla.
                let popup_now = now;
                out_surface.popup_motion.track(
                    popup_now,
                    scale,
                    window_render_data.iter().flat_map(|(root, _, popups, ..)| {
                        popups.iter().filter_map(move |(elems, body, effects, arrow)| {
                            // Todos los globos se animan: los de cristal llevan su contorno y el
                            // resto, el radio con el que el compositor les recorta las esquinas.
                            let arrow = arrow.unwrap_or_else(|| super::PopupArrowDraw {
                                strip: Rectangle::new(body.loc, (0, 0).into()),
                                radius: super::window_popup_corner_radius(*body, win_phys_r, scale),
                                outline: None,
                                glass: false,
                            });
                            Some(crate::popup_motion::Popup {
                                root,
                                elems,
                                body: *body,
                                arrow,
                                dock: None,
                                styled: *effects && !arrow.glass,
                            })
                        })
                    }),
                    |root| window_render_data.iter().any(|(id, ..)| id == root),
                );
                out_surface.dock_menu_motion.track(
                    popup_now,
                    scale,
                    dock_popups.iter().filter_map(|(elems, rect, is_submenu, glass, kind)| {
                        if *is_submenu || *kind != Some(DockPopupKind::Menu) {
                            return None;
                        }
                        let body = super::dock_popover_blur_rect(*rect, scale);
                        Some(crate::popup_motion::Popup {
                            root: elems.first()?.id(),
                            elems,
                            body,
                            arrow: super::PopupArrowDraw {
                                strip: Rectangle::new(body.loc, (0, 0).into()),
                                radius: super::dock_popover_corner_radius(body, *kind, scale),
                                outline: state
                                    .dock_popup_tail_for(body, scale)
                                    .and_then(|tail| tail.shadow_outline(body, scale)),
                                glass: *glass,
                            },
                            dock: Some(dock_position),
                            styled: false,
                        })
                    }),
                    |_| true,
                );

                out_surface.topbar_menu_motion.track(
                    popup_now,
                    scale,
                    topbar_popups.iter().filter_map(|(elems, popup_rect, shape)| {
                        let shape = shape.filter(|s| s.glass)?;
                        Some(crate::popup_motion::Popup {
                            root: elems.first()?.id(),
                            elems,
                            body: *popup_rect,
                            arrow: super::PopupArrowDraw {
                                strip: Rectangle::new(popup_rect.loc, (0, 0).into()),
                                radius: super::topbar_popup_radius(
                                    *popup_rect,
                                    out_surface.size,
                                    scale,
                                    Some(shape.radius),
                                ),
                                outline: None,
                                glass: true,
                            },
                            dock: None,
                            styled: false,
                        })
                    }),
                    |_| true,
                );

                // Verificación y sincronización por monitor (evita que commits de una pantalla redibujen la otra)
                let current_output_commit_counter =
                    state.output_commit_counter(&out_surface.output.name());
                let has_commits = state.surface_commit_counter != out_surface.last_commit_counter
                    || current_output_commit_counter != out_surface.last_output_commit_counter;
                if has_commits {
                    out_surface.pending_damage_buffers = out_surface
                        .pending_damage_buffers
                        .max(damage_buffers_per_event);
                }

                let cursor_changed = out_surface.drawn_cursor_changed(
                    cursor_draw_point,
                    &state,
                    cursor_scale_milli,
                );
                if cursor_changed
                    || ssd_hover != out_surface.last_ssd_hover
                    || dnd_point != out_surface.last_dnd_point
                {
                    out_surface.pending_damage_buffers = out_surface.pending_damage_buffers.max(1);
                }
                if state.dnd_drop_hold.is_some() {
                    out_surface.pending_damage_buffers = out_surface
                        .pending_damage_buffers
                        .max(damage_buffers_per_event);
                }

                let mut window_geoms_changed =
                    window_render_data.len() != out_surface.last_window_geometries.len();
                if !window_geoms_changed {
                    for (root_id, _, _, _, _, is_active, win_rect, ..) in &window_render_data {
                        match out_surface.last_window_geometries.get(root_id) {
                            Some((prev_rect, prev_active)) => {
                                if *prev_rect != *win_rect || *prev_active != *is_active {
                                    window_geoms_changed = true;
                                    break;
                                }
                            }
                            None => {
                                window_geoms_changed = true;
                                break;
                            }
                        }
                    }
                }
                if window_geoms_changed {
                    out_surface.pending_damage_buffers = out_surface
                        .pending_damage_buffers
                        .max(damage_buffers_per_event);
                }

                let screenshot_active =
                    state
                        .pending_screenshot_requests
                        .iter()
                        .any(|r| {
                            r.output_name
                                .as_deref()
                                .is_none_or(|name| name == out_surface.output.name())
                        });

                let black_hole_active_on_output = active_black_holes
                    .iter()
                    .any(|bh| bh.output_name == out_surface.output.name());

                let current_popup_count = topbar_popups.len()
                    + dock_popups.len()
                    + wallpaper_popups.len()
                    + state.active_popups.len();
                let popup_count_changed = current_popup_count != out_surface.last_popup_count;
                if popup_count_changed {
                    out_surface.last_popup_count = current_popup_count;
                    out_surface.pending_damage_buffers = out_surface
                        .pending_damage_buffers
                        .max(damage_buffers_per_event);
                }

                let recording_due_on_output = state.cast.due(&out_name) || state
                    .active_screen_recording
                    .as_ref()
                    .is_some_and(|s| s.matches_output(&out_name) && !s.first_frame_captured);

                let transient_effects = !active_genies.is_empty()
                    || black_hole_active_on_output
                    || !state.snap_transitions.is_empty()
                    || state.quicklook_zoom_animating()
                    || state.snap_preview.is_some()
                    || state.theme_transition_started_at.is_some()
                    || theme_capture_request.is_some()
                    || state.workspace_transition.is_some()
                    || workspace_switch_pending
                    || screenshot_active
                    || recording_due_on_output
                    || canopy_frame.is_some()
                    || screenshot_ui_frame.is_some()
                    || snap_layouts_frame.is_some()
                    || media_osd_frame.is_some()
                    || quick_note_peek_frame.is_some()
                    || quick_note_peek_just_closed
                    || app_switcher_deck_frame.is_some()
                    || app_switcher_bar_closing
                    || state.show_desktop.is_animating()
                    || state.stage.is_animating()
                    || state.jelly.is_animating()
                    || state.zoom.is_animating()
                    || expose_animating
                    || expose_just_closed
                    || expose_rev_changed
                    || workspace_rev_changed
                    || popup_count_changed
                    || out_surface.popup_motion.is_animating()
                    || out_surface.dock_menu_motion.is_animating()
                    || out_surface.topbar_menu_motion.is_animating()
                    || state.canopy.has_active_drag_or_poof()
                    || state
                        .dock_folder_popup_closing
                        .is_some_and(|(started, duration)| started.elapsed() < duration)
                    || out_surface
                        .dock_stack_popup_opened_at
                        .values()
                        .any(|opened| opened.elapsed() < Duration::from_millis(240));
                let has_active_effects = transient_effects
                    || out_surface.trailing_frame
                    || out_surface.dock_redraw_buffers > 0
                    || out_surface.full_damage_buffers > 0;

                let needs_render = has_active_effects || out_surface.pending_damage_buffers > 0;
                if !needs_render || out_surface.is_flip_pending() {
                    continue;
                }

                // 🌟 IDLE SLEEPING: Solo si hay cambios reales en esta pantalla física solicitamos un búfer a DRM
                let (mut dmabuf, age) = match out_surface.surface.next_buffer() {
                    Ok(buf) => buf,
                    Err(e) => {
                        if theme_capture_request.is_some() {
                            theme_capture_succeeded = false;
                        }
                        warn!(
                            "Buffer no disponible para {}: {:?}",
                            out_surface.output.name(),
                            e
                        );
                        continue;
                    }
                };

                // Registrar las ventanas y animaciones visibles en el monitor una vez confirmado el render
                for anim in &active_genies {
                    visible_surface_ids.insert(
                        smithay::backend::renderer::element::Id::from_wayland_resource(
                            &anim.surface,
                        ),
                    );
                }
                for (idx, (root_id, ..)) in window_render_data.iter().enumerate() {
                    if !body_occluded[idx] {
                        visible_surface_ids.insert(root_id.clone());
                    }
                }

                let wallpaper_occluded = !state.expose.active
                    && app_switcher_deck_frame.is_none()
                    && !state.gallery_windows.is_active()
                    && occluders.iter().any(|occ| occ.contains_rect(screen_bounds));
                if !state.expose.active
                    && app_switcher_deck_frame.is_none()
                    && !state.gallery_windows.is_active()
                    && crate::desktop_widgets::all_covered(
                        &layer_map,
                        scale,
                        |r| occluders.iter().any(|occ| occ.contains_rect(r)),
                    )
                {
                    covered_widgets.push(out_name.clone());
                }

                let age_to_use = if out_surface.full_damage_buffers > 0 {
                    0
                } else {
                    age as usize
                };

                if age_to_use == 0 {
                    out_surface.cursor_history.clear();
                    out_surface.extra_damage_history.clear();
                    out_surface.dock_redraw_buffers = if ENABLE_DAMAGE_TRACKING { 3 } else { 0 };
                    for (root_id, ..) in &window_render_data {
                        out_surface
                            .window_redraw_shadow_blur
                            .insert(root_id.clone(), if ENABLE_DAMAGE_TRACKING { 3 } else { 0 });
                    }
                }

                let expose_render_bundle = if state.expose.active {
                    let eased = state.expose.eased_progress();
                    let usable = state.usable_zone_from_layer_map(&out_surface.output, &layer_map);
                    let usable_cards = crate::expose::expose_usable_zone_with_spaces_bar(usable);
                    let out_name = out_surface.output.name();
                    let hovered_idx = state.expose.hovered_index;
                    let selected_idx = state.expose.selected_index;
                    let quick_look_idx = state.expose.quick_look_index;
                    let show_overlays = !expose_animating || eased >= 0.85;
                    let active_drag = state
                        .expose
                        .dragging
                        .as_ref()
                        .filter(|d| d.has_moved)
                        .map(|d| (d.slot_index, crate::expose::drag_card_rect(d)));
                    let spaces_info = state.space_thumbnails_for_output(&out_surface.output);
                    let active_ws = state.workspaces.active_index;
                    let can_add_ws = state.workspaces.count() < crate::workspaces::MAX_WORKSPACES;
                    let ws_rev = state.workspace_revision;

                    let slots_snapshot: Vec<_> = state
                        .expose
                        .slots
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| s.output_name == out_name)
                        .map(|(idx, s)| {
                            let is_dragged = active_drag.map_or(false, |(di, _)| di == idx);
                            let slot_rect = if let Some((di, dr)) = active_drag {
                                if di == idx {
                                    dr
                                } else {
                                    s.current_rect(eased)
                                }
                            } else {
                                let target = if quick_look_idx == Some(idx) {
                                    crate::expose::quick_look_rect(usable_cards, s.original_rect)
                                } else {
                                    s.target_rect
                                };
                                let t = eased as f64;
                                Rectangle::new(
                                    (
                                        (s.original_rect.loc.x as f64
                                            + (target.loc.x - s.original_rect.loc.x) as f64 * t)
                                            .round() as i32,
                                        (s.original_rect.loc.y as f64
                                            + (target.loc.y - s.original_rect.loc.y) as f64 * t)
                                            .round() as i32,
                                    )
                                        .into(),
                                    (
                                        (s.original_rect.size.w as f64
                                            + (target.size.w - s.original_rect.size.w) as f64 * t)
                                            .round()
                                            .max(1.0)
                                            as i32,
                                        (s.original_rect.size.h as f64
                                            + (target.size.h - s.original_rect.size.h) as f64 * t)
                                            .round()
                                            .max(1.0)
                                            as i32,
                                    )
                                        .into(),
                                )
                            };
                            (
                                idx,
                                is_dragged,
                                state.face_of(&s.window),
                                s.original_rect,
                                slot_rect,
                                s.title.clone(),
                                s.matches_filter,
                            )
                        })
                        .collect();

                    let spaces_bar_elem = if show_overlays || active_drag.is_some() {
                        state.expose.render_spaces_bar(
                            &mut renderer,
                            &out_name,
                            output_geo,
                            usable,
                            scale,
                            &spaces_info,
                            active_ws,
                            can_add_ws,
                            ws_rev,
                            wallpaper_gpu.preview(out_surface.size),
                            wallpaper_gpu.version(),
                        )
                    } else {
                        None
                    };

                    let filter_elem = if show_overlays {
                        state
                            .expose
                            .render_filter_pill(&mut renderer, out_surface.size, scale)
                    } else {
                        None
                    };

                    let mut cards = Vec::with_capacity(slots_snapshot.len());
                    for (idx, is_dragged, win, orig_rect, slot_rect, title, matches_filter) in
                        slots_snapshot
                    {
                        let win_geo_loc = win.geometry().loc;
                        let orig_phys_loc = (orig_rect.loc - output_geo.loc)
                            .to_f64()
                            .to_physical(scale)
                            .to_i32_round();
                        let surf_phys_loc = (orig_rect.loc - win_geo_loc - output_geo.loc)
                            .to_f64()
                            .to_physical(scale)
                            .to_i32_round();
                        let card_phys_loc = (slot_rect.loc - output_geo.loc)
                            .to_f64()
                            .to_physical(scale)
                            .to_i32_round();
                        let card_phys_size =
                            slot_rect.size.to_f64().to_physical(scale).to_i32_round();
                        let card_phys = Rectangle::new(card_phys_loc, card_phys_size);
                        let k = ((slot_rect.size.w as f64 / orig_rect.size.w.max(1) as f64)
                            .min(slot_rect.size.h as f64 / orig_rect.size.h.max(1) as f64))
                        .clamp(0.02, 4.0);
                        let alpha = if is_dragged {
                            0.92
                        } else if matches_filter {
                            1.0
                        } else {
                            0.28
                        };

                        let raw_elems: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                            if let Some(surf) = win.wl_surface() {
                                render_elements_from_surface_tree(
                                    &mut renderer,
                                    &surf,
                                    surf_phys_loc,
                                    smithay::utils::Scale::from(scale),
                                    alpha,
                                    Kind::Unspecified,
                                )
                            } else {
                                Vec::new()
                            };
                        let scaled_elems: Vec<_> = raw_elems
                            .into_iter()
                            .map(|elem| {
                                let tex_params =
                                    crate::window_corners::SurfaceTexParams::from_wayland_element(
                                        &elem,
                                    );
                                let rescaled = smithay::backend::renderer::element::utils::RescaleRenderElement::from_element(
                                    elem,
                                    orig_phys_loc,
                                    smithay::utils::Scale::from(k),
                                );
                                let relocated = smithay::backend::renderer::element::utils::RelocateRenderElement::from_element(
                                    rescaled,
                                    card_phys_loc - orig_phys_loc,
                                    smithay::backend::renderer::element::utils::Relocate::Relative,
                                );
                                (relocated, tex_params)
                            })
                            .collect();

                        let is_selected = selected_idx == Some(idx);
                        let is_highlighted =
                            !is_dragged && (is_selected || hovered_idx == Some(idx));
                        let highlight_elem = if show_overlays && is_highlighted {
                            state.expose.render_highlight(
                                &mut renderer,
                                card_phys,
                                scale,
                                is_selected,
                            )
                        } else {
                            None
                        };
                        let label_elem = if show_overlays && !is_dragged {
                            state.expose.render_card_label(
                                &mut renderer,
                                card_phys,
                                scale,
                                &title,
                                is_highlighted,
                            )
                        } else {
                            None
                        };
                        let glass = win.wl_surface().and_then(|surf| {
                            let flags = crate::state::WindowRenderFlags::from_window(&win, surf.as_ref());
                            let tone =
                                super::window_glass_tone(flags.is_translucent, flags.is_terminal, is_dark_theme)?;
                            Some(crate::expose::CardGlass::new(
                                &flags,
                                tone,
                                orig_rect.size.to_f64().to_physical(scale).to_i32_round(),
                                card_phys,
                                scale,
                                alpha,
                                is_dark_theme,
                            ))
                        });
                        cards.push((
                            idx == quick_look_idx.unwrap_or(usize::MAX),
                            is_dragged,
                            glass,
                            card_phys,
                            scaled_elems,
                            highlight_elem,
                            label_elem,
                        ));
                    }
                    cards.sort_by_key(|(is_ql, is_dragged, ..)| (*is_dragged, *is_ql));
                    Some((eased, cards, filter_elem, spaces_bar_elem))
                } else {
                    None
                };

                let mut this_frame_extra_damage: Vec<Rectangle<i32, Physical>> = Vec::new();

                // Daño del cursor físico sincronizado exactamente con la textura activa y el historial de buffers DRM
                let current_cursor_rect = if let Some((phys_x, phys_y)) = cursor_draw_point {
                    if !cursor_elems.is_empty() {
                        let elem = &cursor_elems[0];
                        let view_dst = elem.view().dst;
                        if view_dst.w > 0 && view_dst.h > 0 {
                            let ((cursor_phys_w, cursor_phys_h), (hot_phys_x, hot_phys_y)) =
                                surface_cursor_geometry(
                                    view_dst,
                                    cursor_hotspot,
                                    effective_cursor_size * scale,
                                );
                            Some(Rectangle::new(
                                (phys_x - hot_phys_x - 2, phys_y - hot_phys_y - 2).into(),
                                (cursor_phys_w + 4, cursor_phys_h + 4).into(),
                            ))
                        } else {
                            None
                        }
                    } else {
                        let active_cursor = themed_cursor(
                            &state.cursor_status,
                            &named_cursor_cache,
                            cursor_texture.as_ref(),
                        );
                        if let Some(cur) = active_cursor {
                            let ((cursor_w, cursor_h), (hot_x, hot_y)) =
                                cur.geometry(effective_cursor_size * scale);
                            Some(Rectangle::new(
                                (phys_x - hot_x - 2, phys_y - hot_y - 2).into(),
                                (cursor_w + 4, cursor_h + 4).into(),
                            ))
                        } else {
                            None
                        }
                    }
                } else {
                    None
                };

                if ENABLE_DAMAGE_TRACKING {
                    let buffers_to_check = age_to_use.max(1).min(out_surface.cursor_history.len());
                    let cursor_needs_render = out_surface
                        .cursor_history
                        .iter()
                        .take(buffers_to_check)
                        .any(|r| Some(*r) != current_cursor_rect)
                        || (out_surface.cursor_history.is_empty() && current_cursor_rect.is_some());

                    if cursor_needs_render {
                        if let Some(new_rect) = current_cursor_rect {
                            this_frame_extra_damage.push(new_rect);
                        }
                        for old_rect in out_surface.cursor_history.iter().take(buffers_to_check) {
                            if !old_rect.is_empty() {
                                this_frame_extra_damage.push(*old_rect);
                            }
                        }
                    }
                }

                // Daño por animaciones activas (Genie, Snap Preview, transiciones de tema)
                if !active_genies.is_empty()
                    || !state.snap_transitions.is_empty()
                    || state.quicklook_zoom_animating()
                    || state.snap_preview.is_some()
                    || state.theme_transition_started_at.is_some()
                {
                    this_frame_extra_damage.push(Rectangle::from_size(out_surface.size));
                }

                // Daño por Canopy, UI de Captura, Snap Layouts o App Switcher Deck
                if canopy_frame.is_some()
                    || screenshot_ui_frame.is_some()
                    || snap_layouts_frame.is_some()
                    || media_osd_frame.is_some()
                    || quick_note_peek_frame.is_some()
                    || quick_note_peek_just_closed
                    || app_switcher_deck_frame.is_some()
                    || app_switcher_bar_frame.is_some()
                {
                    this_frame_extra_damage.push(Rectangle::from_size(out_surface.size));
                }

                if screenshot_active
                    || recording_due_on_output
                    || theme_capture_request.is_some()
                    || state.theme_transition_started_at.is_some()
                    || workspace_switch_pending
                    || state.workspace_transition.is_some()
                {
                    this_frame_extra_damage.push(Rectangle::from_size(out_surface.size));
                }

                // Detección estricta de cambios geométricos en ventanas sincronizada con los 3 buffers DRM
                let mut window_needs_shadow_blur = if ENABLE_DAMAGE_TRACKING {
                    vec![false; window_render_data.len()]
                } else {
                    vec![true; window_render_data.len()]
                };
                for (idx, (root_id, _, _, _, _, is_active, win_rect, ..)) in
                    window_render_data.iter().enumerate()
                {
                    let last = out_surface.last_window_geometries.get(root_id);
                    let geom_changed = match last {
                        Some((prev_rect, prev_active)) => {
                            *prev_rect != *win_rect || *prev_active != *is_active
                        }
                        None => true,
                    };
                    if geom_changed || age_to_use == 0 {
                        out_surface
                            .window_redraw_shadow_blur
                            .insert(root_id.clone(), 3);
                        let raw_shadow_rect = Rectangle::new(
                            (win_rect.loc.x - shadow_pad, win_rect.loc.y - shadow_pad).into(),
                            (
                                win_rect.size.w + shadow_pad * 2,
                                win_rect.size.h + shadow_pad * 2,
                            )
                                .into(),
                        );
                        this_frame_extra_damage.push(raw_shadow_rect);
                        if let Some((prev_rect, _)) = last {
                            let prev_shadow = Rectangle::new(
                                (prev_rect.loc.x - shadow_pad, prev_rect.loc.y - shadow_pad).into(),
                                (
                                    prev_rect.size.w + shadow_pad * 2,
                                    prev_rect.size.h + shadow_pad * 2,
                                )
                                    .into(),
                            );
                            this_frame_extra_damage.push(prev_shadow);
                        }
                    }

                    if out_surface
                        .window_redraw_shadow_blur
                        .get(root_id)
                        .copied()
                        .unwrap_or(0)
                        > 0
                    {
                        window_needs_shadow_blur[idx] = true;
                        let raw_shadow_rect = Rectangle::new(
                            (win_rect.loc.x - shadow_pad, win_rect.loc.y - shadow_pad).into(),
                            (
                                win_rect.size.w + shadow_pad * 2,
                                win_rect.size.h + shadow_pad * 2,
                            )
                                .into(),
                        );
                        this_frame_extra_damage.push(raw_shadow_rect);
                    }
                }

                // Si alguna ventana se cerró o minimizó, invalidar su sombra previa
                let current_ids: HashSet<_> = window_render_data.iter().map(|w| &w.0).collect();
                out_surface.last_window_geometries.retain(|id, (rect, _)| {
                    if !current_ids.contains(id) {
                        let old_shadow = Rectangle::new(
                            (rect.loc.x - shadow_pad, rect.loc.y - shadow_pad).into(),
                            (rect.size.w + shadow_pad * 2, rect.size.h + shadow_pad * 2).into(),
                        );
                        this_frame_extra_damage.push(old_shadow);
                        false
                    } else {
                        true
                    }
                });
                out_surface
                    .window_redraw_shadow_blur
                    .retain(|id, _| current_ids.contains(id));

                // Sincronización robusta del Dock con el ciclo de triple-buffering de DRM
                let dock_shadow_pad = (80.0 * scale).round() as i32;
                let mut current_dock_phys: Option<Rectangle<i32, Physical>> = None;
                for surface in layer_map.layers() {
                    if crate::state::is_dock_namespace(&surface.namespace()) {
                        if let Some(geo) = layer_map.layer_geometry(surface) {
                            let dock_phys = geo.to_physical_precise_round(scale);
                            if super::dock_is_collapsed(dock_phys, scale, dock_position) {
                                continue;
                            }
                            current_dock_phys = Some(dock_phys);
                            let dock_shadow_rect = Rectangle::new(
                                (
                                    dock_phys.loc.x - dock_shadow_pad,
                                    dock_phys.loc.y - dock_shadow_pad,
                                )
                                    .into(),
                                (
                                    dock_phys.size.w + dock_shadow_pad * 2,
                                    dock_phys.size.h + dock_shadow_pad * 2,
                                )
                                    .into(),
                            );
                            let dock_touched = this_frame_extra_damage
                                .iter()
                                .any(|d| d.overlaps(dock_phys))
                                || current_cursor_rect
                                    .map_or(false, |c| c.overlaps(dock_shadow_rect));
                            if dock_touched {
                                out_surface.dock_redraw_buffers = 3;
                            }
                            if out_surface.dock_redraw_buffers > 0 {
                                this_frame_extra_damage.push(dock_shadow_rect);
                            }
                        }
                    }
                }
                if out_surface.last_dock_rect != current_dock_phys {
                    if let Some(old_dock) = out_surface.last_dock_rect {
                        this_frame_extra_damage.push(Rectangle::new(
                            (
                                old_dock.loc.x - dock_shadow_pad,
                                old_dock.loc.y - dock_shadow_pad,
                            )
                                .into(),
                            (
                                old_dock.size.w + dock_shadow_pad * 2,
                                old_dock.size.h + dock_shadow_pad * 2,
                            )
                                .into(),
                        ));
                    }
                    out_surface.dock_redraw_buffers = 3;
                    out_surface.last_dock_rect = current_dock_phys;
                }

                // Expansión de daño de globos de notificación y Control Center flotante (sombra/refracción GPU)
                let notif_shadow_pad = (48.0 * scale).round() as i32;
                for surface in layer_map.layers() {
                    if matches!(
                        surface.namespace(),
                        "malus-notification-center" | "malus-control-center"
                    ) {
                        if let Some(geo) = layer_map.layer_geometry(surface) {
                            let r: Rectangle<i32, Physical> =
                                geo.to_physical_precise_round(scale);
                            let left_pad = (124.0 * scale).round() as i32;
                            let bottom_pad = (180.0 * scale).round() as i32;
                            let x0 = (r.loc.x - left_pad).max(0);
                            let y0 = 0;
                            let x1 = out_surface.size.w;
                            let y1 = (r.loc.y + r.size.h + bottom_pad).min(out_surface.size.h);
                            if x1 > x0 && y1 > y0 {
                                this_frame_extra_damage.push(Rectangle::new(
                                    (x0, y0).into(),
                                    (x1 - x0, y1 - y0).into(),
                                ));
                            }
                        }
                    } else if matches!(
                        surface.namespace(),
                        "malus-notifications"
                            | crate::shelf::NAMESPACE
                            | "malus-onscreen-keyboard"
                            | "malus-control-center-editor"
                            | "malus-widget-gallery"
                    ) {
                        let small = matches!(
                            surface.namespace(),
                            "malus-notifications" | crate::shelf::NAMESPACE | "malus-onscreen-keyboard"
                        );
                        let notif_shadow_pad = if small {
                            notif_shadow_pad
                        } else {
                            (super::EDITOR_SHADOW_PAD * scale).round() as i32
                        };
                        if let Some(geo) = layer_map.layer_geometry(surface) {
                            let r: Rectangle<i32, Physical> =
                                geo.to_physical_precise_round(scale);
                            this_frame_extra_damage.push(Rectangle::new(
                                (r.loc.x - notif_shadow_pad, r.loc.y - notif_shadow_pad).into(),
                                (
                                    r.size.w + notif_shadow_pad * 2,
                                    r.size.h + notif_shadow_pad * 2,
                                )
                                    .into(),
                            ));
                        }
                    }
                }

                // Expansión de daño de popups (Top Bar menus, Control Center, Calendario)
                for (_, popup_rect, _) in &topbar_popups {
                    let pad = (32.0 * scale).round() as i32;
                    this_frame_extra_damage.push(Rectangle::new(
                        (popup_rect.loc.x - pad, popup_rect.loc.y - pad).into(),
                        (popup_rect.size.w + pad * 2, popup_rect.size.h + pad * 2).into(),
                    ));
                }
                for (_, popup_rect, ..) in &dock_popups {
                    let pad = (32.0 * scale).round() as i32;
                    this_frame_extra_damage.push(Rectangle::new(
                        (popup_rect.loc.x - pad, popup_rect.loc.y - pad).into(),
                        (popup_rect.size.w + pad * 2, popup_rect.size.h + pad * 2).into(),
                    ));
                }
                for (_, popup_rect) in &wallpaper_popups {
                    let pad = (32.0 * scale).round() as i32;
                    this_frame_extra_damage.push(Rectangle::new(
                        (popup_rect.loc.x - pad, popup_rect.loc.y - pad).into(),
                        (popup_rect.size.w + pad * 2, popup_rect.size.h + pad * 2).into(),
                    ));
                }

                let mut render_damage = if ENABLE_DAMAGE_TRACKING {
                    if age_to_use == 0 {
                        vec![Rectangle::from_size(out_surface.size)]
                    } else {
                        let mut dmg = match out_surface
                            .damage_tracker
                            .damage_output(age_to_use, &tracker_elements)
                        {
                            Ok((Some(d), _)) => d.clone(),
                            Ok((None, _)) => Vec::new(),
                            Err(_) => vec![Rectangle::from_size(out_surface.size)],
                        };
                        dmg.extend_from_slice(&this_frame_extra_damage);
                        for old_extra in
                            out_surface.extra_damage_history.iter().take(age_to_use - 1)
                        {
                            dmg.extend_from_slice(old_extra);
                        }
                        dmg
                    }
                } else {
                    vec![Rectangle::from_size(out_surface.size)]
                };

                render_damage.retain_mut(|rect| {
                    if let Some(clamped) = rect.intersection(screen_bounds) {
                        *rect = clamped;
                        !rect.is_empty()
                    } else {
                        false
                    }
                });

                // Consolidación y fusión de rectángulos superpuestos en regiones disjuntas
                // para evitar sobre-dibujo o doble blending en quads translúcidos
                render_damage =
                    render_damage
                        .into_iter()
                        .fold(Vec::new(), |new_damage, mut rect| {
                            let (overlapping, mut new_damage): (Vec<_>, Vec<_>) = new_damage
                                .into_iter()
                                .partition(|other| other.overlaps_or_touches(rect));
                            for overlap in overlapping {
                                rect = rect.merge(overlap);
                            }
                            new_damage.push(rect);
                            new_damage
                        });

                // Si no hay cambios en esta pantalla física, ¡evitar por completo el sobre-dibujo GPU!
                if render_damage.is_empty() {
                    continue;
                }

                let damage = render_damage.as_slice();

                let force_full_bg_capture = out_surface.background_dirty
                    || out_surface.last_background_size
                        != (out_surface.size.w, out_surface.size.h)
                    || expose_render_bundle.is_some()
                    || app_switcher_deck_frame.is_some()
                    || state.theme_transition_started_at.is_some()
                    || theme_capture_request.is_some()
                    || state.workspace_transition.is_some()
                    || workspace_switch_pending;

                // Cristal ya dibujado: solo con las ventanas quietas y sin nada pasajero entre medias.
                let glass_is_cacheable = !hide_desktop
                    && !force_full_bg_capture
                    && active_genies.is_empty()
                    && !black_hole_active_on_output
                    && state.snap_transitions.is_empty()
                    && !state.show_desktop.is_animating()
                    && !state.stage.is_animating()
                    && !state.jelly.is_animating()
                    && !state.quicklook_zoom_animating()
                    && state.snap_preview.is_none()
                    && snap_layouts_preview.is_none()
                    && state.live_sheet_parents().is_empty()
                    && window_render_data.iter().all(|w| w.11.is_none() && w.16.is_none());
                // La franja y los iconos que se funden no cuentan para la clave del cristal guardado.
                if !state.glass_cache_enabled
                    || crate::blur::reduce_transparency_active()
                    || state.stage.is_animating()
                    || state.jelly.is_animating()
                {
                    out_surface.glass_cache.clear();
                } else if glass_is_cacheable {
                    let scene = crate::glass_cache::Scene {
                        screen: out_surface.size,
                        scale,
                        dark: is_dark_theme,
                        wallpaper: (!wallpaper_occluded).then(|| wallpaper_gpu.version()),
                        desk: &desk_glass,
                        lower: &lower_elements,
                        windows: window_render_data
                            .iter()
                            .enumerate()
                            .map(|(idx, w)| crate::glass_cache::Window {
                                id: &w.0,
                                look: crate::glass_cache::WindowLook {
                                    rect: w.6,
                                    radius: win_phys_r,
                                    rounded: w.4,
                                    active: w.5,
                                    firefox: w.9,
                                    maximized: w.13,
                                    branches: w.14,
                                    translucent: w.10,
                                    full_translucent: w.15,
                                    tone: w.17,
                                    body_hidden: body_occluded[idx],
                                    shadow_hidden: shadow_occluded[idx],
                                },
                                glass_rect: super::translucent_window_blur_rect(
                                    w.6, w.14, w.10, w.15, win_phys_r, scale,
                                ),
                                elements: &w.1,
                                title_bar: w.12.as_ref(),
                            })
                            .collect(),
                    };
                    let mut wanted = scene.desk_keys();
                    wanted.extend(scene.window_keys());
                    let dock_look = crate::glass_cache::DockLook {
                        radii: state.dock_cfg.dock_corner_radii(),
                        refraction: state
                            .dock_cfg
                            .effective_refraction_enabled()
                            .then(|| state.dock_cfg.clamped_refraction_intensity()),
                    };
                    wanted.extend(dock_clip_roots.iter().filter_map(|(id, rect)| {
                        Some((id.clone(), scene.dock_key(*rect, dock_look.clone())?))
                    }));
                    out_surface.glass_cache.plan(&mut renderer, out_surface.size, wanted);
                } else {
                    out_surface.glass_cache.bypass();
                }

                let mut frame_rendered = false;
                // Girada o duplicada en otra, se dibuja aparte y se copia al terminar.
                let mirrored = mirrored.contains(&out_surface.output.name());
                let mut scene = out_surface.view.begin(&mut renderer, mirrored);
                if out_surface.view.hdr.is_some() && scene.is_none() {
                    drop(layer_map);
                    out_surface.fallback_hdr(&drm_device, &current_displays_cfg);
                    continue;
                }
                let mut screen = dmabuf.clone();
                let bound = match scene.as_mut() {
                    Some(scene) => renderer.bind(scene),
                    None => renderer.bind(&mut dmabuf),
                };
                if let Ok(mut target) = bound {
                    let screenshot_request = state
                        .pending_screenshot_requests
                        .iter()
                        .position(|r| {
                            r.output_name
                                .as_deref()
                                .is_none_or(|name| name == out_surface.output.name())
                        })
                        .and_then(|index| state.pending_screenshot_requests.remove(index));
                    // El portal anuncia cursor oculto. En los fotogramas de captura
                    // dibujamos el cursor por software después de la lectura.
                    let defer_pointer = state.cast.due(&out_surface.output.name());
                    let pointer_in_frame =
                        screenshot_request.as_ref().is_none_or(|request| request.show_pointer);
                    if let Ok(mut frame) =
                        renderer.render(&mut target, out_surface.size, Transform::Normal)
                    {
                        frame_rendered = true;

                        let clear_color = if hide_desktop {
                            Color32F::new(0.0, 0.0, 0.0, 1.0)
                        } else {
                            dark_acrylic
                        };
                        let _ = frame.clear(clear_color, damage);
                        if hide_desktop {
                            if !lock_elements.is_empty() {
                                let _ =
                                    draw_render_elements(&mut frame, scale, &lock_elements, damage);
                            }
                            if let Some(osd) = &media_osd_frame {
                                let projection = *frame.projection();
                                let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                crate::media_keys::render_osd_frame(
                                    &mut frame,
                                    &projection,
                                    out_surface.size,
                                    scale,
                                    damage,
                                    blur.as_deref_mut(),
                                    shadow_pipeline.as_deref(),
                                    osd,
                                );
                            }
                            if let Some(hud) = &sticky_hud_frame {
                                let projection = *frame.projection();
                                let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                crate::sticky_keys_hud::render_sticky_hud_frame(
                                    &mut frame,
                                    &projection,
                                    out_surface.size,
                                    scale,
                                    damage,
                                    blur.as_deref_mut(),
                                    shadow_pipeline.as_deref(),
                                    hud,
                                );
                            }
                        } else {
                            // Inicializar pipeline de sombras squircle si aún no se intentó
                            if !shadow_init_attempted {
                                shadow_init_attempted = true;
                                shadow_pipeline = frame
                                    .with_context(|gl| crate::shadow::WindowShadowPipeline::new(gl))
                                    .ok()
                                    .flatten()
                                    .map(std::sync::Arc::new);
                            }

                            // Inicializar pipeline de desenfoque Dual Kawase si aún no se intentó
                            if !blur_init_attempted {
                                blur_init_attempted = true;
                                blur_pipeline = frame
                                    .with_context(|gl| crate::blur::GaussianBlur::new(gl))
                                    .ok()
                                    .flatten()
                                    .map(|b| std::sync::Arc::new(std::sync::Mutex::new(b)));
                            }

                            // 1. Renderizar fondo (wallpaper GPU nativo y capas inferiores) solo si no está 100% ocluido por una ventana pantalla completa
                            if !wallpaper_occluded {
                                wallpaper_gpu.render(&mut frame, out_surface.size, damage);
                                if !desk_glass.is_empty() {
                                    if let Some(mut blur) = blur_pipeline.as_ref().and_then(|b| b.lock().ok()) {
                                        let (projection, screen) = (*frame.projection(), out_surface.size);
                                        bent_widgets.copy_glass(&mut frame, screen, &mut blur, &wallpaper_gpu, &desk_glass);
                                        let cache = &mut out_surface.glass_cache;
                                        let _ = frame.with_context(|gl| {
                                            for tile in desk_glass.iter().filter(|t| !bent_widgets.holds_glass(&t.id)) {
                                                if cache.restore(gl, &projection, &tile.id) {
                                                    continue;
                                                }
                                                blur.capture_background_region(gl, &projection, screen, tile.scene.region(screen));
                                                blur.render_control_center(gl, &projection, screen, &tile.scene);
                                                cache.store(gl, &projection, &tile.id);
                                            }
                                        });
                                    }
                                }
                                if !lower_elements.is_empty() {
                                    bent_widgets.draw(
                                        &mut frame,
                                        &state.stage.painter,
                                        out_surface.size,
                                        scale,
                                        &lower_elements,
                                        damage,
                                    );
                                }
                            }

                            let projection = *frame.projection();

                            // 1.1. Capturar el fondo limpio DESPUÉS de dibujar el wallpaper y ANTES de dibujar ventanas o sombras.
                            // Esto garantiza que el desenfoque Dual-Kawase nunca lea fragmentos de ventanas ni sombras.
                            // La copia de pantalla completa se reserva para lo que la necesita; en el resto de fotogramas solo se
                            // copia lo que hay detrás de la ventana translúcida inferior. Eso, siempre: la textura es compartida y
                            // las ventanas de encima, los menús y las capas dejan en ella lo suyo.
                            let (bottom_translucent_rect, bottom_needs_shadow_blur) =
                                if app_switcher_deck_frame.is_none() {
                                    if let Some((
                                        root_id,
                                        win_elems,
                                        _,
                                        _,
                                        _,
                                        _,
                                        win_rect,
                                        _,
                                        _,
                                        _,
                                        is_translucent,
                                        transition_clip,
                                        _,
                                        _,
                                        is_branches,
                                        is_full_translucent,
                                        _,
                                        _,
                                        )) = window_render_data.first()
                                    {
                                        let needs_transition_backdrop = transition_clip
                                            .is_some_and(|c| {
                                                c.size.w < win_rect.size.w
                                                    || (c.loc.y + c.size.h)
                                                        < (win_rect.loc.y + win_rect.size.h)
                                            });
                                        let is_visible = !win_elems.is_empty()
                                            && !body_occluded[0]
                                            && !out_surface.glass_cache.is_ready(root_id);
                                        if is_visible
                                            && (*is_translucent || needs_transition_backdrop)
                                        {
                                            let rect =
                                                if needs_transition_backdrop && !*is_translucent {
                                                    *win_rect
                                                } else {
                                                    super::translucent_window_blur_rect(
                                                        *win_rect,
                                                        *is_branches,
                                                        *is_translucent,
                                                        *is_full_translucent,
                                                        win_phys_r,
                                                        scale,
                                                    )
                                                };
                                            (Some(rect), window_needs_shadow_blur[0])
                                        } else {
                                            (None, false)
                                        }
                                    } else {
                                        (None, false)
                                    }
                                } else {
                                    (None, false)
                                };

                            let capture_plan = super::plan_background_blur_capture(
                                force_full_bg_capture,
                                bottom_translucent_rect,
                                bottom_needs_shadow_blur,
                                damage,
                            );

                            if !wallpaper_occluded {
                                match capture_plan {
                                    super::BackgroundBlurCapturePlan::FullScreen => {
                                        if let Some(mut blur) =
                                            blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                        {
                                            let _ = frame.with_context(|gl| {
                                                blur.capture_background(
                                                    gl,
                                                    &projection,
                                                    out_surface.size,
                                                );
                                            });
                                            out_surface.background_dirty = false;
                                            out_surface.last_background_size =
                                                (out_surface.size.w, out_surface.size.h);
                                        }
                                    }
                                    super::BackgroundBlurCapturePlan::Region(capture_rect) => {
                                        if let Some(mut blur) =
                                            blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                        {
                                            let _ = frame.with_context(|gl| {
                                                blur.capture_background_region(
                                                    gl,
                                                    &projection,
                                                    out_surface.size,
                                                    capture_rect,
                                                );
                                            });
                                        }
                                    }
                                    super::BackgroundBlurCapturePlan::None => {}
                                }
                            }

                            let is_pointer_grabbed = state
                                .seat
                                .get_pointer()
                                .map(|p| p.is_grabbed())
                                .unwrap_or(false);
                            if !is_pointer_grabbed {
                                state.snap_preview = None;
                                state.moving_window_surface = None;
                            }
                            let mut snap_preview_drawn = false;

                            let menu_radius =
                                (super::POPUP_MENU_CORNER_RADIUS_LOGICAL * scale).round() as i32;
                            if let Some((
                                eased,
                                ref expose_cards,
                                ref filter_elem,
                                ref spaces_bar_elem,
                            )) = expose_render_bundle
                            {
                                crate::app_switcher::dim_desktop(
                                    &mut frame,
                                    out_surface.size,
                                    damage,
                                    eased,
                                );
                                let card_radius = crate::expose::card_corner_radius_phys(scale);
                                for draw_dragged in [false, true] {
                                    if draw_dragged {
                                        if let Some(ref sb) = spaces_bar_elem {
                                            let _ = draw_render_elements(
                                                &mut frame,
                                                1.0,
                                                std::slice::from_ref(sb),
                                                damage,
                                            );
                                        }
                                    }
                                    for (
                                        _,
                                        _,
                                        glass,
                                        card_phys,
                                        scaled_elems,
                                        highlight_elem,
                                        label_elem,
                                    ) in
                                        expose_cards.iter().filter(|(_, d, ..)| *d == draw_dragged)
                                    {
                                        if let (Some(glass), Some(mut blur)) =
                                            (glass, blur_pipeline.as_ref().and_then(|b| b.lock().ok()))
                                        {
                                            let _ = frame.with_context(|gl| {
                                                glass.capture(gl, &projection, out_surface.size, &mut blur);
                                            });
                                        }
                                        if let Some(ref hl) = highlight_elem {
                                            let _ = draw_render_elements(
                                                &mut frame,
                                                1.0,
                                                std::slice::from_ref(hl),
                                                damage,
                                            );
                                        }
                                        if let (Some(glass), Some(mut blur)) =
                                            (glass, blur_pipeline.as_ref().and_then(|b| b.lock().ok()))
                                        {
                                            let _ = frame.with_context(|gl| {
                                                glass.render(gl, &projection, out_surface.size, &mut blur);
                                            });
                                        }
                                        let border = glass
                                            .as_ref()
                                            .map_or(crate::window_corners::WindowBorder::FULL, |g| g.border);
                                        if let Some(ref shader) = window_squircle_shader.as_ref() {
                                            for (elem, tex_params) in scaled_elems.iter().rev() {
                                                let elem_geo = elem
                                                    .geometry(smithay::utils::Scale::from(scale));
                                                let sub_offset = Point::from((
                                                    card_phys.loc.x - elem_geo.loc.x,
                                                    card_phys.loc.y - elem_geo.loc.y,
                                                ));
                                                shader.apply_surface_to_frame(
                                                    &mut frame,
                                                    *tex_params,
                                                    elem_geo.size,
                                                    sub_offset,
                                                    card_phys.size,
                                                    card_radius,
                                                    border,
                                                    false,
                                                );
                                                let _ = draw_render_elements(
                                                    &mut frame,
                                                    scale,
                                                    std::slice::from_ref(elem),
                                                    damage,
                                                );
                                                frame.clear_tex_program_override();
                                            }
                                        } else {
                                            for (elem, _) in scaled_elems.iter().rev() {
                                                let _ = draw_render_elements(
                                                    &mut frame,
                                                    scale,
                                                    std::slice::from_ref(elem),
                                                    damage,
                                                );
                                            }
                                        }
                                        if let (Some(glass), Some(mut blur)) =
                                            (glass, blur_pipeline.as_ref().and_then(|b| b.lock().ok()))
                                        {
                                            let _ = frame.with_context(|gl| {
                                                glass.render_rim(gl, &projection, out_surface.size, *card_phys, &mut blur);
                                            });
                                        }
                                        if let Some(ref lbl) = label_elem {
                                            let _ = draw_render_elements(
                                                &mut frame,
                                                1.0,
                                                std::slice::from_ref(lbl),
                                                damage,
                                            );
                                        }
                                    }
                                }
                                if let Some(ref fp) = filter_elem {
                                    let _ = draw_render_elements(
                                        &mut frame,
                                        1.0,
                                        std::slice::from_ref(fp),
                                        damage,
                                    );
                                }
                            } else {
                                // 2. Renderizar superficies de cada ventana con sus sombras proyectadas, desenfoque de fondo y esquinas squircle
                                // La previsualización del menú Snap va bajo las ventanas; la de arrastre
                                // se conserva junto a la ventana que se está moviendo.
                                if !is_pointer_grabbed {
                                    if let Some(preview) = snap_layouts_preview {
                                        let mut blur_guard =
                                            blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                        crate::blur::render_snap_preview_overlay(
                                            &mut frame,
                                            blur_guard.as_deref_mut(),
                                            &projection,
                                            out_surface.size,
                                            preview,
                                            output_geo.loc,
                                            scale,
                                            win_phys_r,
                                        );
                                    }
                                }

                                // Hojas Abrir/Guardar: la ventana que las pidió se oscurece justo
                                // debajo de la hoja (rectángulo del padre indexado por la hoja).
                                let sheet_dim_rects: std::collections::HashMap<
                                    smithay::backend::renderer::element::Id,
                                    Rectangle<i32, Physical>,
                                > = state
                                    .live_sheet_parents()
                                    .into_iter()
                                    .filter_map(|(sheet, parent)| {
                                        let parent_id = smithay::backend::renderer::element::Id::from_wayland_resource(&parent);
                                        let rect = window_render_data
                                            .iter()
                                            .find(|w| w.0 == parent_id)
                                            .map(|w| w.6)?;
                                        Some((smithay::backend::renderer::element::Id::from_wayland_resource(&sheet), rect))
                                    })
                                    .collect();

                                for (
                                    idx,
                                    (
                                        root_id,
                                        win_elems,
                                        _popups,
                                        _popup_shadow_rects,
                                        should_round,
                                        is_active,
                                        win_rect,
                                        _content_offset,
                                        _content_size,
                                        is_firefox,
                                        is_translucent,
                                        transition_clip,
                                        ssd_elem,
                                        is_maximized,
                                        is_branches,
                                        is_full_translucent,
                                        zoom_fx,
                                        window_tone,
                                        ),
                                ) in window_render_data.iter().enumerate()
                                {
                                    if app_switcher_deck_frame.is_some() || win_elems.is_empty() {
                                        continue;
                                    }
                                    // Zoom de Quick Look: opacidad común y radio escalado.
                                    let zoom_alpha = zoom_fx.map_or(1.0, |(a, _, _)| a);
                                    let zoom_draw = zoom_fx.map(|(_, k, origin)| (origin, k));
                                    let win_phys_r = match zoom_fx {
                                        Some((_, k, _)) => win_phys_r
                                            .map(|r| ((r as f64 * k).round() as i32).max(0)),
                                        None => win_phys_r,
                                    };

                                    // Dibujar la previsualización de ajuste (Snap Preview) INMEDIATAMENTE ANTES
                                    // de la ventana activa que se está arrastrando, de modo que la ventana quede POR ENCIMA
                                    if !snap_preview_drawn && is_pointer_grabbed {
                                        let is_target_window = state.moving_window_surface.as_ref().map_or(
                                    idx == window_render_data.len() - 1,
                                    |moving_surf| {
                                        let moving_id = smithay::backend::renderer::element::Id::from_wayland_resource(moving_surf);
                                        *root_id == moving_id
                                    },
                                );
                                        if is_target_window {
                                            if let Some(preview) = state.snap_preview {
                                                if output_geo.overlaps(preview) {
                                                    let mut blur_guard = blur_pipeline
                                                        .as_ref()
                                                        .and_then(|b| b.lock().ok());
                                                    crate::blur::render_snap_preview_overlay(
                                                        &mut frame,
                                                        blur_guard.as_deref_mut(),
                                                        &projection,
                                                        out_surface.size,
                                                        preview,
                                                        output_geo.loc,
                                                        scale,
                                                        win_phys_r,
                                                    );
                                                }
                                            }
                                            snap_preview_drawn = true;
                                        }
                                    }

                                    let is_body_occluded = body_occluded[idx];
                                    let is_shadow_occluded = shadow_occluded[idx];

                                    if !is_body_occluded {
                                        visible_surface_ids.insert(root_id.clone());
                                    }

                                    if let Some(parent_rect) = sheet_dim_rects.get(root_id) {
                                        if let Some(mut blur) =
                                            blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                        {
                                            let r = win_phys_r.unwrap_or(0) as f32;
                                            let _ = frame.with_context(|gl| {
                                                blur.render_squircle_tint(
                                                    gl,
                                                    &projection,
                                                    out_surface.size,
                                                    *parent_rect,
                                                    r,
                                                    // El tinte aparece a la vez que la hoja.
                                                    [0.0, 0.0, 0.0, 0.22 * zoom_alpha],
                                                    0.0,
                                                    [0.0; 4],
                                                );
                                            });
                                        }
                                    }

                                    // Doblada mientras se arrastra o vibra, con su sombra y su cristal.
                                    if jelly_frame.draw(
                                        root_id,
                                        &state.stage.painter,
                                        &mut frame,
                                        &projection,
                                        out_surface.size,
                                        blur_pipeline.as_ref().and_then(|b| b.lock().ok()).as_deref_mut(),
                                    ) {
                                        continue;
                                    }

                                    // 2.1. SOMBRA PROYECTADA (Window Drop Shadow con Squircle SDF n=4.2)
                                    // Se dibuja para ventanas no en pantalla completa inmediatamente antes de su superficie
                                    let raw_shadow_rect = Rectangle::new(
                                        (win_rect.loc.x - shadow_pad, win_rect.loc.y - shadow_pad)
                                            .into(),
                                        (
                                            win_rect.size.w + shadow_pad * 2,
                                            win_rect.size.h + shadow_pad * 2,
                                        )
                                            .into(),
                                    );
                                    let shadow_is_damaged = window_needs_shadow_blur[idx]
                                        || damage.iter().any(|d| d.overlaps(raw_shadow_rect));
                                    if *should_round && !is_shadow_occluded && shadow_is_damaged {
                                        if let (Some(r), Some(ref shadow)) =
                                            (win_phys_r, shadow_pipeline.as_ref())
                                        {
                                            let _ = frame.with_context(|gl| {
                                                shadow.render_shadow_alpha(
                                                    gl,
                                                    &projection,
                                                    *win_rect,
                                                    r as f32,
                                                    *is_active,
                                                    scale,
                                                    zoom_alpha,
                                                );
                                            });
                                        }
                                    }

                                    let win_is_damaged =
                                        damage.iter().any(|d| d.overlaps(*win_rect));

                                    // 2.1.5. CRISTAL DE LAS VENTANAS TRANSLÚCIDAS (barra lateral o ventana entera)
                                    let blur_scale = zoom_fx.map_or(scale, |(_, k, _)| scale * k);
                                    let blur_rect = super::translucent_window_blur_rect(
                                        *win_rect,
                                        *is_branches,
                                        *is_translucent,
                                        *is_full_translucent,
                                        win_phys_r,
                                        blur_scale,
                                    );
                                    let blur_is_damaged = window_needs_shadow_blur[idx]
                                        || damage.iter().any(|d| d.overlaps(blur_rect));
                                    if let Some(tone) =
                                        window_tone.filter(|_| !is_body_occluded && blur_is_damaged)
                                    {
                                        if let Some(mut blur) =
                                            blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                        {
                                            let corner_radius = if *should_round {
                                                win_phys_r.unwrap_or(0) as f32
                                            } else {
                                                0.0
                                            };
                                            let glass = crate::cc_glass::WindowGlass {
                                                src: blur_rect,
                                                dst: blur_rect,
                                                radius: corner_radius,
                                                scale: blur_scale as f32,
                                                tone,
                                                alpha: zoom_alpha,
                                            };
                                            let screen_size = out_surface.size;
                                            let cache = &mut out_surface.glass_cache;
                                            let use_glass_cache = zoom_fx.is_none();
                                            let _ = frame.with_context(|gl| {
                                                if use_glass_cache
                                                    && cache.restore(gl, &projection, root_id)
                                                {
                                                    return;
                                                }
                                                // Si hay ventanas dibujadas debajo de esta ventana translúcida (idx > 0),
                                                // actualizar la región de snapshot con el contenido de las ventanas inferiores
                                                // para que el desenfoque refleje tanto el wallpaper como las ventanas subyacentes.
                                                if idx > 0 {
                                                    blur.capture_background_region(
                                                        gl,
                                                        &projection,
                                                        screen_size,
                                                        blur_rect,
                                                    );
                                                }
                                                blur.render_window_glass(gl, &projection, screen_size, &glass);
                                                if use_glass_cache {
                                                    cache.store(gl, &projection, root_id);
                                                }
                                            });
                                        }
                                    }

                                    // 2.2. SUPERFICIES DE LA VENTANA (con respaldo 1:1 durante SnapTransition y recorte Squircle)
                                    let needs_transition_backdrop =
                                        transition_clip.is_some_and(|c| {
                                            c.size.w < win_rect.size.w
                                                || (c.loc.y + c.size.h)
                                                    < (win_rect.loc.y + win_rect.size.h)
                                        });
                                    if needs_transition_backdrop
                                        && !is_body_occluded
                                        && (win_is_damaged || window_needs_shadow_blur[idx])
                                    {
                                        let corner_radius = if *should_round {
                                            win_phys_r.unwrap_or(0) as f32
                                        } else {
                                            0.0
                                        };
                                        let mut blur_guard =
                                            blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                        crate::blur::render_snap_transition_backdrop(
                                            &mut frame,
                                            blur_guard.as_deref_mut(),
                                            &projection,
                                            out_surface.size,
                                            *win_rect,
                                            corner_radius,
                                            idx > 0,
                                            *is_translucent,
                                            super::glass_sidebar_width(*win_rect, *is_translucent, *is_branches, *is_full_translucent, scale),
                                            is_dark_theme,
                                            );
                                    }
                                    if !is_body_occluded && win_is_damaged {
                                        crate::window_corners::render_window_elements(
                                            &mut frame,
                                            scale,
                                            damage,
                                            window_squircle_shader.as_deref(),
                                            pq_shaders.as_ref().map(|(sdr, hdr)| {
                                                (&state.colors.pq, if out_surface.view.hdr.is_some() { hdr } else { sdr })
                                            }),
                                            root_id,
                                            win_elems,
                                            ssd_elem.as_ref(),
                                            *win_rect,
                                            win_phys_r,
                                            *should_round,
                                            *is_firefox,
                                            if *is_maximized {
                                                crate::window_corners::WindowBorder::NONE
                                            } else {
                                                super::window_border(*win_rect, *window_tone, *is_branches, *is_full_translucent, scale)
                                            },
                                            *transition_clip,
                                            zoom_draw,
                                        );
                                        if *is_translucent
                                            && !*is_maximized
                                            && zoom_fx.is_none()
                                        {
                                            if let Some(mut blur) =
                                                blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                            {
                                                let sidebar = super::translucent_window_highlight_clip(
                                                    *win_rect,
                                                    *is_branches,
                                                    *is_full_translucent,
                                                    scale,
                                                );
                                                let highlight_r = if *should_round {
                                                    win_phys_r.unwrap_or(0) as f32
                                                } else {
                                                    0.0
                                                };
                                                let _ = frame.with_context(|gl| {
                                                    blur.render_glass_highlight_clipped(
                                                        gl,
                                                        &projection,
                                                        out_surface.size,
                                                        *win_rect,
                                                        sidebar,
                                                        highlight_r,
                                                        4.2,
                                                        scale,
                                                        is_dark_theme,
                                                        super::has_thin_rim(*window_tone, sidebar.is_some()),
                                                    );
                                                });
                                            }
                                        }
                                    }
                                }

                                // Si no se dibujó antes (por ejemplo, si no hay ventanas en este monitor), dibujarlo sobre el fondo
                                if !snap_preview_drawn && is_pointer_grabbed {
                                    if let Some(preview) = state.snap_preview {
                                        if output_geo.overlaps(preview) {
                                            let mut blur_guard =
                                                blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                            crate::blur::render_snap_preview_overlay(
                                                &mut frame,
                                                blur_guard.as_deref_mut(),
                                                &projection,
                                                out_surface.size,
                                                preview,
                                                output_geo.loc,
                                                scale,
                                                win_phys_r,
                                            );
                                        }
                                    }
                                }

                                // Organizador visual: la franja y las ventanas que van o vienen de ella.
                                if !stage_frame.is_empty() {
                                    let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                    crate::stage_draw::draw(
                                        &state.stage.painter,
                                        &mut frame,
                                        &projection,
                                        out_surface.size,
                                        damage,
                                        blur.as_deref_mut(),
                                        &stage_frame,
                                    );
                                }

                                // Marco oscuro del escritorio a la vista: sobre las ventanas y bajo la barra y el Dock.
                                if let Some(edge) =
                                    state.show_desktop.edge_frame(&out_surface.output.name(), out_surface.size, scale)
                                {
                                    let corners = phys_r.and_then(|r| squircle_corner_cache.get(&r));
                                    if let Err(e) = edge.draw(&mut frame, corners) {
                                        warn!("Marco del escritorio: {e:?}");
                                    }
                                }

                            }

                            // También en Mission Control: el Dock y los avisos se ven sobre el escritorio nítido.
                            {
                                // 2. Aplicar desenfoque de fondo Dual Kawase por GPU a las capas y popups translúcidos
                                if !blur_init_attempted {
                                    blur_init_attempted = true;
                                    blur_pipeline = frame
                                        .with_context(|gl| crate::blur::GaussianBlur::new(gl))
                                        .ok()
                                        .flatten()
                                        .map(|b| std::sync::Arc::new(std::sync::Mutex::new(b)));
                                }

                                if let Some(mut blur) =
                                    blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                {
                                    let screen_size = out_surface.size;
                                    // Globos de notificación que dejan su cristal en manos del compositor.
                                    let mut banner_cards: Vec<(
                                        Rectangle<i32, Physical>,
                                        &[malus_de_common::ipc::GlassRegion],
                                    )> = Vec::new();
                                    let mut layer_blur_items: Vec<(
                                        Rectangle<i32, Physical>,
                                        f32,
                                        bool,
                                        u8,
                                    )> = Vec::new();
                                    for (_, rect) in &canopy_backdrop_elements {
                                        if damage.iter().any(|d| d.overlaps(*rect)) {
                                            layer_blur_items.push((
                                                *rect,
                                                26.0 * scale as f32,
                                                false,
                                                0,
                                            ));
                                        }
                                    }
                                    let mut cc_refract_items: Vec<(
                                        Rectangle<i32, Physical>,
                                        f32,
                                        bool,
                                        f32,
                                    )> = Vec::new();
                                    // (rect, bordes emplumados, opacidad, escala del radio del desenfoque)
                                    let mut feathered_backdrops: Vec<(
                                        Rectangle<i32, Physical>,
                                        [f32; 4],
                                        f32,
                                        f32,
                                    )> = Vec::new();
                                    let mut nc_glass_items: Vec<(
                                        Rectangle<i32, Physical>,
                                        f32,
                                        bool,
                                        Option<f32>,
                                        f32,
                                    )> = Vec::new();
                                    for surface in layer_map.layers() {
                                        if matches!(surface.layer(), Layer::Top | Layer::Overlay) {
                                            if has_fullscreen_window
                                                && surface.layer() == Layer::Top
                                            {
                                                continue;
                                            }
                                            let ns = surface.namespace();
                                            if crate::state::is_top_bar_namespace(&ns) {
                                                continue;
                                            }
                                            if ns == "malus-control-center" {
                                                if let Some(geo) =
                                                    layer_map.layer_geometry(surface)
                                                {
                                                    let base: Rectangle<i32, Physical> =
                                                        geo.to_physical_precise_round(scale);
                                                    let visible_w = (screen_size.w - base.loc.x)
                                                        .clamp(0, base.size.w.max(0));
                                                    let visible_frac = (visible_w as f32
                                                        / base.size.w.max(1) as f32)
                                                        .clamp(0.0, 1.0);
                                                    if blur.has_control_center_glass()
                                                    {
                                                        cc_scene = crate::cc_glass::Scene::build(
                                                            base,
                                                            &state.control_center_glass_regions,
                                                            state.control_center_reveal,
                                                            visible_frac,
                                                            scale,
                                                            1.0,
                                                        )
                                                            .map(|scene| scene.zoomed(super::control_center_pivot(base, screen_size), state.control_center_zoom));
                                                        continue;
                                                    }
                                                    // Fundido de entrada/salida (telón y tarjetas) que anima la barra superior.
                                                    let (cc_backdrop_a, cc_tiles_a, _) = state.control_center_reveal;
                                                    // Telón: se extiende un poco más allá de los bordes izquierdo e
                                                    // inferior del Centro de Control (el degradado no cambia).
                                                    let left_pad = (crate::blur::CC_BACKDROP_PAD_LEFT_PT * scale).round() as i32;
                                                    let bottom_pad = (crate::blur::CC_BACKDROP_PAD_BOTTOM_PT * scale).round() as i32;
                                                    let bx0 = (base.loc.x - left_pad).max(0);
                                                    let by0 = 0;
                                                    let bx1 = screen_size.w;
                                                    let bottom = crate::cc_glass::Scene::plain_veil_bottom(
                                                        base,
                                                        &state.control_center_glass_regions,
                                                        scale,
                                                    );
                                                    let by1 = (bottom + bottom_pad).min(screen_size.h);
                                                    if visible_frac * cc_backdrop_a > 0.01 && bx1 > bx0 && by1 > by0
                                                    {
                                                        let backdrop_rect = Rectangle::new(
                                                            Point::from((bx0, by0)),
                                                            Size::from((bx1 - bx0, by1 - by0)),
                                                        );
                                                        if damage
                                                            .iter()
                                                            .any(|d| d.overlaps(backdrop_rect))
                                                        {
                                                            feathered_backdrops.push((
                                                                backdrop_rect,
                                                                [
                                                                    (124.0 * scale) as f32,
                                                                    0.0,
                                                                    0.0,
                                                                    (178.0 * scale) as f32,
                                                                ],
                                                                0.94 * visible_frac * cc_backdrop_a.sqrt(),
                                                                // El desenfoque del telón crece de forma gradual al abrir.
                                                                cc_backdrop_a,
                                                            ));
                                                        }
                                                    }
                                                    if visible_frac * cc_tiles_a > 0.01 {
                                                        for r in &state.control_center_glass_regions
                                                        {
                                                            if !r.is_plain_glass() {
                                                                continue;
                                                            }
                                                            let rx = base.loc.x
                                                                + (r.x as f64 * scale).round()
                                                                    as i32;
                                                            let ry = base.loc.y
                                                                + (r.y as f64 * scale).round()
                                                                    as i32;
                                                            let rw = (r.width as f64 * scale)
                                                                .round()
                                                                as i32;
                                                            let rh = (r.height as f64 * scale)
                                                                .round()
                                                                as i32;
                                                            let rect = Rectangle::new(
                                                                Point::from((rx, ry)),
                                                                Size::from((rw, rh)),
                                                            );
                                                            let pad = (24.0 * scale).round() as i32;
                                                            let check = Rectangle::new(
                                                                Point::from((rx - pad, ry - pad)),
                                                                Size::from((
                                                                    rw + pad * 2,
                                                                    rh + pad * 2,
                                                                )),
                                                            );
                                                            if damage
                                                                .iter()
                                                                .any(|d| d.overlaps(check))
                                                            {
                                                                let eff_r = (r.radius
                                                                    * scale as f32)
                                                                    .min(rw as f32 * 0.5)
                                                                    .min(rh as f32 * 0.5);
                                                                cc_refract_items.push((
                                                                    rect,
                                                                    eff_r,
                                                                    r.is_capsule,
                                                                    visible_frac,
                                                                ));
                                                            }
                                                        }
                                                    }
                                                }
                                                continue;
                                            }
                                            if matches!(
                                                ns.as_ref(),
                                                "malus-notifications"
                                                    | crate::shelf::NAMESPACE
                                                    | "malus-onscreen-keyboard"
                                            )
                                                && !(ns == "malus-onscreen-keyboard" && bent_osk.is_some())
                                                && blur.has_control_center_glass()
                                            {
                                                if let Some((geo, cards)) = layer_map
                                                    .layer_geometry(surface)
                                                    .zip(state.banner_glass(surface.wl_surface()))
                                                {
                                                    banner_cards.push((geo.to_physical_precise_round(scale), cards));
                                                    continue;
                                                }
                                            }
                                            if ns == "malus-notification-center" {
                                                if let Some(geo) =
                                                    layer_map.layer_geometry(surface)
                                                {
                                                    let base: Rectangle<i32, Physical> =
                                                        geo.to_physical_precise_round(scale);
                                                    if blur.has_control_center_glass() {
                                                        nc_scene = crate::cc_glass::Scene::notifications(
                                                            base,
                                                            &state.notification_center_glass_regions,
                                                            scale,
                                                            malus_de_common::config::is_dark_mode_active(),
                                                        );
                                                        continue;
                                                    }
                                                    // Sin los shaders: telón y cristal corrientes alrededor de la lista.
                                                    let list = crate::cc_glass::Scene::notification_list_rect(
                                                        base,
                                                        &state.notification_center_glass_regions,
                                                        scale,
                                                    );
                                                    let visible_w = (screen_size.w - list.loc.x).clamp(0, list.size.w);
                                                    let visible_frac = visible_w as f32 / list.size.w.max(1) as f32;
                                                    let left_pad = (112.0 * scale).round() as i32;
                                                    let bottom_pad = (165.0 * scale).round() as i32;
                                                    let bx0 = (list.loc.x - left_pad).max(0);
                                                    let by0 = 0;
                                                    let bx1 = screen_size.w;
                                                    let by1 = (list.loc.y + list.size.h + bottom_pad)
                                                        .min(screen_size.h);
                                                    if visible_frac > 0.01 && bx1 > bx0 && by1 > by0
                                                    {
                                                        let backdrop_rect = Rectangle::new(
                                                            Point::from((bx0, by0)),
                                                            Size::from((bx1 - bx0, by1 - by0)),
                                                        );
                                                        if damage
                                                            .iter()
                                                            .any(|d| d.overlaps(backdrop_rect))
                                                        {
                                                            feathered_backdrops.push((
                                                                backdrop_rect,
                                                                [
                                                                    (124.0 * scale) as f32,
                                                                    0.0,
                                                                    0.0,
                                                                    (178.0 * scale) as f32,
                                                                ],
                                                                0.94 * visible_frac,
                                                                1.0,
                                                            ));
                                                        }
                                                    }
                                                    if visible_frac > 0.01 {
                                                        for r in
                                                            &state.notification_center_glass_regions
                                                        {
                                                            if r.width < 4 || r.height < 4 || r.fade >= 0.5 {
                                                                continue;
                                                            }
                                                            let rx = base.loc.x
                                                                + (r.x as f64 * scale).round()
                                                                    as i32;
                                                            let ry = base.loc.y
                                                                + (r.y as f64 * scale).round()
                                                                    as i32;
                                                            let rw = (r.width as f64 * scale)
                                                                .round()
                                                                as i32;
                                                            let rh = (r.height as f64 * scale)
                                                                .round()
                                                                as i32;
                                                            let rect = Rectangle::new(
                                                                Point::from((rx, ry)),
                                                                Size::from((rw, rh)),
                                                            );
                                                            let pad = (24.0 * scale).round() as i32;
                                                            let check = Rectangle::new(
                                                                Point::from((rx - pad, ry - pad)),
                                                                Size::from((
                                                                    rw + pad * 2,
                                                                    rh + pad * 2,
                                                                )),
                                                            );
                                                            if damage
                                                                .iter()
                                                                .any(|d| d.overlaps(check))
                                                            {
                                                                let eff_r = (r.radius
                                                                    * scale as f32)
                                                                    .min(rw as f32 * 0.5)
                                                                    .min(rh as f32 * 0.5);
                                                                nc_glass_items.push((
                                                                    rect,
                                                                    eff_r,
                                                                    r.is_capsule,
                                                                    r.exponent,
                                                                    visible_frac,
                                                                ));
                                                            }
                                                        }
                                                    }
                                                }
                                                continue;
                                            }
                                            if let Some(geo) = layer_map.layer_geometry(surface) {
                                                let dock_radius = state.dock_cfg.dock_corner_radius();
                                                let radius = match ns.as_ref() {
                                                    "malus-dock" | "malus-dock-secondary" => dock_radius * scale as f32,
                                                    "malus-canopy-controls"
                                                    | "malus-canopy-input"
                                                    | "malus-canopy-apps"
                                                    | "malus-canopy-files" => {
                                                        27.0 * scale as f32
                                                    }
                                                    "malus-notifications" => {
                                                        (crate::media_keys::NOTIFICATION_CORNER_RADIUS
                                                            * scale)
                                                            as f32
                                                    }
                                                    _ => 0.0,
                                                };
                                                if radius > 0.0 || crate::state::is_dock_namespace(&ns) {
                                                    let is_canopy_comp = matches!(
                                                        ns.as_ref(),
                                                        "malus-canopy-controls"
                                                            | "malus-canopy-input"
                                                            | "malus-canopy-apps"
                                                            | "malus-canopy-files"
                                                    );
                                                    let is_notification =
                                                        ns == "malus-notifications";
                                                    let phys_rect = if crate::state::is_dock_namespace(&ns) {
                                                        if !state.dock_cfg.effective_blur_enabled()
                                                            && !state
                                                                .dock_cfg
                                                                .effective_refraction_enabled()
                                                        {
                                                            continue;
                                                        }
                                                        let root_id =
                                                    smithay::backend::renderer::element::Id::from_wayland_resource(
                                                        surface.wl_surface(),
                                                    );
                                                        let Some(rect) = dock_clip_roots
                                                            .iter()
                                                            .find(|(id, _)| *id == root_id)
                                                            .map(|(_, rect)| *rect)
                                                        else {
                                                            continue;
                                                        };
                                                        rect
                                                    } else {
                                                        let rect =
                                                            geo.to_physical_precise_round(scale);
                                                        if is_canopy_comp {
                                                            super::canopy_component_blur_rect(
                                                                rect, scale,
                                                            )
                                                        } else if is_notification {
                                                            let inset = (8.0 * scale).round() as i32;
                                                            Rectangle::new(
                                                                Point::from((
                                                                    rect.loc.x + inset,
                                                                    rect.loc.y + inset,
                                                                )),
                                                                Size::from((
                                                                    (rect.size.w - inset).max(0),
                                                                    (rect.size.h - inset).max(0),
                                                                )),
                                                            )
                                                        } else {
                                                            rect
                                                        }
                                                    };
                                                    if phys_rect.size.w > 0 && phys_rect.size.h > 0
                                                    {
                                                        let check_rect = if is_notification {
                                                            let pad = (36.0 * scale).round() as i32;
                                                            Rectangle::new(
                                                                Point::from((
                                                                    phys_rect.loc.x - pad,
                                                                    phys_rect.loc.y - pad,
                                                                )),
                                                                Size::from((
                                                                    phys_rect.size.w + pad * 2,
                                                                    phys_rect.size.h + pad * 2,
                                                                )),
                                                            )
                                                        } else {
                                                            phys_rect
                                                        };
                                                        if damage
                                                            .iter()
                                                            .any(|d| d.overlaps(check_rect))
                                                        {
                                                            let effective_radius = if is_notification
                                                            {
                                                                radius
                                                                    .min(phys_rect.size.w as f32 * 0.5)
                                                                    .min(phys_rect.size.h as f32 * 0.5)
                                                            } else {
                                                                radius
                                                            };
                                                            let shadow_kind: u8 = if crate::state::is_dock_namespace(&ns) {
                                                                3
                                                            } else if is_notification {
                                                                1
                                                            } else {
                                                                0
                                                            };
                                                            layer_blur_items.push((
                                                                phys_rect,
                                                                effective_radius,
                                                                is_canopy_comp,
                                                                shadow_kind,
                                                            ));
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    let banner_scene = crate::cc_glass::Scene::banners(
                                        &banner_cards,
                                        screen_size,
                                        scale,
                                        malus_de_common::config::is_dark_mode_active(),
                                    );
                                    if !layer_blur_items.is_empty()
                                        || cc_scene.is_some()
                                        || nc_scene.is_some()
                                        || banner_scene.is_some()
                                        || !cc_refract_items.is_empty()
                                        || !feathered_backdrops.is_empty()
                                        || !nc_glass_items.is_empty()
                                    {
                                        let mut min_x = i32::MAX;
                                        let mut min_y = i32::MAX;
                                        let mut max_x = i32::MIN;
                                        let mut max_y = i32::MIN;
                                        for (rect, _, _, _) in &layer_blur_items {
                                            min_x = min_x.min(rect.loc.x);
                                            min_y = min_y.min(rect.loc.y);
                                            max_x = max_x.max(rect.loc.x + rect.size.w);
                                            max_y = max_y.max(rect.loc.y + rect.size.h);
                                        }
                                        for scene in cc_scene.iter().chain(&nc_scene).chain(&banner_scene) {
                                            let rect = scene.region(screen_size);
                                            min_x = min_x.min(rect.loc.x);
                                            min_y = min_y.min(rect.loc.y);
                                            max_x = max_x.max(rect.loc.x + rect.size.w);
                                            max_y = max_y.max(rect.loc.y + rect.size.h);
                                        }
                                        for (rect, _, _, _) in &cc_refract_items {
                                            min_x = min_x.min(rect.loc.x);
                                            min_y = min_y.min(rect.loc.y);
                                            max_x = max_x.max(rect.loc.x + rect.size.w);
                                            max_y = max_y.max(rect.loc.y + rect.size.h);
                                        }
                                        for (rect, _, _, _) in &feathered_backdrops {
                                            min_x = min_x.min(rect.loc.x);
                                            min_y = min_y.min(rect.loc.y);
                                            max_x = max_x.max(rect.loc.x + rect.size.w);
                                            max_y = max_y.max(rect.loc.y + rect.size.h);
                                        }
                                        for (rect, _, _, _, _) in &nc_glass_items {
                                            min_x = min_x.min(rect.loc.x);
                                            min_y = min_y.min(rect.loc.y);
                                            max_x = max_x.max(rect.loc.x + rect.size.w);
                                            max_y = max_y.max(rect.loc.y + rect.size.h);
                                        }
                                        let clamped_min_x = min_x.clamp(0, screen_size.w);
                                        let clamped_min_y = min_y.clamp(0, screen_size.h);
                                        let clamped_max_x = max_x.clamp(0, screen_size.w);
                                        let clamped_max_y = max_y.clamp(0, screen_size.h);
                                        let capture_region = Rectangle::new(
                                            (clamped_min_x, clamped_min_y).into(),
                                            (
                                                (clamped_max_x - clamped_min_x).max(0),
                                                (clamped_max_y - clamped_min_y).max(0),
                                            )
                                                .into(),
                                        );
                                        // El Dock comparte captura con las demás capas de cristal: lo guardado
                                        // solo vale cuando está él solo.
                                        let lone_dock = match (&layer_blur_items[..], &dock_clip_roots[..]) {
                                            ([(_, _, _, 3)], [(root_id, _)])
                                                if cc_scene.is_none()
                                                    && nc_scene.is_none()
                                                    && banner_scene.is_none()
                                                    && cc_refract_items.is_empty()
                                                    && feathered_backdrops.is_empty()
                                                    && nc_glass_items.is_empty() =>
                                            {
                                                Some(root_id)
                                            }
                                            _ => None,
                                        };
                                        let cache = &mut out_surface.glass_cache;
                                        let _ = frame.with_context(|gl| {
                                            if lone_dock
                                                .is_some_and(|id| cache.restore(gl, &projection, id))
                                            {
                                                return;
                                            }
                                            if cc_scene.is_some() {
                                                blur.render_control_center_edit_dim(
                                                    gl,
                                                    &projection,
                                                    screen_size,
                                                    state.control_center_editing * state.control_center_reveal.0,
                                                );
                                            }
                                            blur.capture_background_region(
                                                gl,
                                                &projection,
                                                screen_size,
                                                capture_region,
                                            );
                                            // Brillo del fondo de las tarjetas: ajusta su tinte de legibilidad.
                                            if (cc_scene.is_some() || !cc_refract_items.is_empty())
                                                && crate::backdrop_luma::due(crate::backdrop_luma::Glass::ControlCenter)
                                            {
                                                let bounds = cc_refract_items
                                                    .iter()
                                                    .map(|(rect, _, _, _)| *rect)
                                                    .chain(cc_scene.as_ref().map(|s| s.anchor))
                                                    .reduce(|a, b| a.merge(b));
                                                if let Some(luma) = bounds
                                                    .and_then(|b| blur.sample_luma(gl, &projection, screen_size, b))
                                                {
                                                    crate::backdrop_luma::record(crate::backdrop_luma::Glass::ControlCenter, luma);
                                                    if let Some(v) = crate::backdrop_luma::take_control_center_broadcast() {
                                                        state.ipc_broadcaster.broadcast(
                                                            &malus_de_common::ipc::IpcMessage::BackdropLuminance {
                                                            control_center: v,
                                                            vibrant_text: state.cc_glass_ready,
                                                        },
                                                        );
                                                    }
                                                }
                                            }
                                            if let Some(scene) = &cc_scene {
                                                blur.render_control_center(gl, &projection, screen_size, scene);
                                            }
                                            if let Some(scene) = &nc_scene {
                                                if cc_scene.is_some() {
                                                    // Uno se abre mientras el otro se va: que este vea lo ya dibujado.
                                                    blur.capture_background_region(
                                                        gl,
                                                        &projection,
                                                        screen_size,
                                                        scene.region(screen_size),
                                                    );
                                                }
                                                blur.render_control_center(gl, &projection, screen_size, scene);
                                            }
                                            if let Some(scene) = &banner_scene {
                                                if cc_scene.is_some() || nc_scene.is_some() {
                                                    blur.capture_background_region(
                                                        gl,
                                                        &projection,
                                                        screen_size,
                                                        scene.region(screen_size),
                                                    );
                                                }
                                                blur.render_control_center(gl, &projection, screen_size, scene);
                                            }
                                            let radial_shadow_strength =
                                                if malus_de_common::config::is_dark_mode_active() {
                                                    0.38
                                                } else {
                                                    0.30
                                                };
                                            for (backdrop_rect, feather_edges, opacity, spread) in
                                                feathered_backdrops
                                            {
                                                blur.set_blur_spread(spread);
                                                blur.render_feathered_captured_blur(
                                                    gl,
                                                    &projection,
                                                    screen_size,
                                                    backdrop_rect,
                                                    feather_edges,
                                                    opacity,
                                                    radial_shadow_strength,
                                                );
                                            }
                                            blur.set_blur_spread(1.0);
                                            for (phys_rect, radius, is_round, shadow_kind) in
                                                layer_blur_items
                                            {
                                                if shadow_kind == 1 {
                                                    if let Some(shadow) = shadow_pipeline.as_ref() {
                                                        shadow.render_menu_shadow_alpha_with_exponent(
                                                            gl,
                                                            &projection,
                                                            phys_rect,
                                                            radius,
                                                            crate::media_keys::NOTIFICATION_CORNER_EXPONENT as f32,
                                                            scale,
                                                            1.0,
                                                        );
                                                    }
                                                }
                                                if is_round {
                                                    blur.render_captured_blur_round(
                                                        gl,
                                                        &projection,
                                                        screen_size,
                                                        phys_rect,
                                                        radius,
                                                    );
                                                } else if shadow_kind == 3 {
                                                    let (dock_r_top, dock_r_bot) =
                                                        state.dock_cfg.dock_corner_radii();
                                                    let r_top = dock_r_top * scale as f32;
                                                    let r_bot = dock_r_bot * scale as f32;
                                                    if state.dock_cfg.effective_refraction_enabled()
                                                    {
                                                        blur.render_dock_refraction_blur_with_radii(
                                                            gl,
                                                            &projection,
                                                            screen_size,
                                                            phys_rect,
                                                            r_top,
                                                            r_bot,
                                                            malus_de_common::config::DOCK_SQUIRCLE_EXPONENT,
                                                            scale as f32,
                                                            state.dock_cfg.clamped_refraction_intensity(),
                                                            true,
                                                        );
                                                    } else {
                                                        blur.render_blur_with_radii(
                                                            gl,
                                                            &projection,
                                                            screen_size,
                                                            phys_rect,
                                                            r_top,
                                                            r_bot,
                                                            malus_de_common::config::DOCK_SQUIRCLE_EXPONENT,
                                                            true,
                                                        );
                                                    }
                                                } else if shadow_kind == 1 {
                                                    blur.render_refraction_blur_with_exponent_alpha(
                                                        gl,
                                                        &projection,
                                                        screen_size,
                                                        phys_rect,
                                                        radius,
                                                        crate::media_keys::NOTIFICATION_CORNER_EXPONENT as f32,
                                                        scale as f32,
                                                        malus_de_common::config::NOTIFICATIONS_LENS,
                                                        true,
                                                        1.0,
                                                    );
                                                } else {
                                                    blur.render_captured_blur(
                                                        gl,
                                                        &projection,
                                                        screen_size,
                                                        phys_rect,
                                                        radius,
                                                    );
                                                }
                                            }
                                            // Tarjetas del Centro de Control: cuerpo esmerilado (~9 pt) y lente de borde más ancha y marcada.
                                            // La lente crece desde 0 al abrir y se apaga al cerrar (animación por capas).
                                            let cc_lens_t = state.control_center_reveal.2;
                                            let cc_lens = crate::blur::cc_tile_lens_morph(cc_lens_t);
                                            blur.set_refract_frost(
                                                (crate::blur::CC_TILE_BODY_BLUR_PT * cc_lens.min(1.0)).max(0.05),
                                                crate::blur::CC_TILE_LENS_GAIN,
                                            );
                                            // Morph de cristal líquido: tamaño final desde el inicio; cambia cómo se deforma el fondo.
                                            let cc_morph_t = state.control_center_reveal.1;
                                            for (phys_rect, radius, is_capsule, vis_alpha) in
                                                cc_refract_items
                                            {
                                                let exp = if is_capsule { 2.0 } else { 4.2 };
                                                let morph_a = crate::blur::cc_tile_glass_alpha(cc_morph_t);
                                                let vis_alpha = vis_alpha * morph_a;
                                                if let Some(shadow) = shadow_pipeline.as_ref() {
                                                    shadow.render_menu_shadow_alpha_with_exponent(
                                                        gl,
                                                        &projection,
                                                        phys_rect,
                                                        radius,
                                                        exp,
                                                        scale,
                                                        0.85 * vis_alpha,
                                                    );
                                                }
                                                blur.render_refraction_blur_with_exponent_alpha(
                                                    gl,
                                                    &projection,
                                                    screen_size,
                                                    phys_rect,
                                                    radius,
                                                    exp,
                                                    scale as f32,
                                                    (malus_de_common::config::CONTROL_CENTER_LENS * cc_lens).max(0.002),
                                                    true,
                                                    vis_alpha.powf(0.6),
                                                );
                                            }
                                            blur.set_refract_frost(0.0, 1.0);
                                            for (phys_rect, radius, is_capsule, custom_exp, vis_alpha) in
                                                nc_glass_items
                                            {
                                                let exp = if is_capsule {
                                                    2.0
                                                } else {
                                                    custom_exp.unwrap_or(
                                                        crate::media_keys::NOTIFICATION_CORNER_EXPONENT
                                                            as f32,
                                                    )
                                                };
                                                if let Some(shadow) = shadow_pipeline.as_ref() {
                                                    shadow.render_menu_shadow_alpha_with_exponent(
                                                        gl,
                                                        &projection,
                                                        phys_rect,
                                                        radius,
                                                        exp,
                                                        scale,
                                                        (if is_capsule { 0.45 } else { 0.58 })
                                                            * vis_alpha,
                                                    );
                                                }
                                                blur.render_refraction_blur_with_exponent_alpha(
                                                    gl,
                                                    &projection,
                                                    screen_size,
                                                    phys_rect,
                                                    radius,
                                                    exp,
                                                    scale as f32,
                                                    malus_de_common::config::NOTIFICATIONS_LENS,
                                                    true,
                                                    vis_alpha.powf(0.6),
                                                );
                                            }
                                            if let Some(id) = lone_dock {
                                                cache.store(gl, &projection, id);
                                            }
                                        });
                                    }
                                }

                                for (elements, rect) in &canopy_backdrop_elements {
                                    for elem in elements.iter().rev() {
                                        if let Some(shader) = window_squircle_shader.as_ref() {
                                            let elem_geo =
                                                elem.geometry(smithay::utils::Scale::from(scale));
                                            shader.apply_clip_to_frame(
                                                &mut frame,
                                                elem_geo.size,
                                                rect.loc - elem_geo.loc,
                                                rect.size,
                                                (26.0 * scale).round() as i32,
                                            );
                                        }
                                        let _ = draw_render_elements(
                                            &mut frame,
                                            scale,
                                            std::slice::from_ref(elem),
                                            damage,
                                        );
                                        frame.clear_tex_program_override();
                                    }
                                }

                                if let Some(shadow) = shadow_pipeline.as_ref() {
                                    let _ = frame.with_context(|gl| {
                                        for rect in &canopy_shadow_rects {
                                            shadow.render_shadow(
                                                gl,
                                                &projection,
                                                *rect,
                                                26.0 * scale as f32,
                                                true,
                                                scale,
                                            );
                                        }
                                    });
                                }
                            }

                            // 3. Renderizar menús contextuales y popups de ventanas en orden back-to-front
                            // (cada popup dibuja su propia sombra justo antes de su blur y cuerpo para que
                            // los submenús proyecten sombra sobre su menú padre y queden claramente por delante).
                            let draw_moving_popup =
                                |frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
                                 popup: &crate::popup_motion::Drawn<'_>| {
                                    if popup.is_hidden() {
                                        return;
                                    }
                                    if !popup.has_glass() {
                                        // Globo normal: el compositor le añade, si toca, desenfoque,
                                        // sombra y esquinas, todo a la escala y opacidad del fotograma.
                                        let body = popup.body();
                                        let (radius, alpha) = (popup.radius(), popup.alpha());
                                        if popup.is_styled() {
                                            if let Some(mut blur) =
                                                blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                            {
                                                let _ = frame.with_context(|gl| {
                                                    blur.capture_background_region(
                                                        gl,
                                                        &projection,
                                                        out_surface.size,
                                                        body,
                                                    );
                                                    blur.render_captured_blur_alpha(
                                                        gl,
                                                        &projection,
                                                        out_surface.size,
                                                        body,
                                                        radius,
                                                        alpha,
                                                    );
                                                });
                                            }
                                            if let Some(shadow) = shadow_pipeline.as_ref() {
                                                let outline = popup.outline();
                                                let _ = frame.with_context(|gl| {
                                                    shadow.render_menu_shadow_with_arrow(
                                                        gl,
                                                        &projection,
                                                        body,
                                                        radius,
                                                        4.2,
                                                        scale,
                                                        alpha,
                                                        outline.as_ref().map_or(&[][..], |o| &o[..]),
                                                    );
                                                });
                                            }
                                        }
                                        popup.draw_content_clipped(
                                            frame,
                                            window_squircle_shader
                                                .as_deref()
                                                .filter(|_| popup.is_styled()),
                                            radius.round() as i32,
                                        );
                                        return;
                                    }
                                    let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                    super::draw_menu_glass(
                                        frame,
                                        blur.as_deref_mut(),
                                        shadow_pipeline.as_deref(),
                                        &projection,
                                        out_surface.size,
                                        popup.body(),
                                        popup.radius(),
                                        popup.outline(),
                                        scale,
                                        is_dark_theme,
                                        1.0,
                                        popup.alpha(),
                                    );
                                    popup.draw_content(frame);
                                };
                            let draw_window_menus = |frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>| {
                                // En Alt+Tab y Mission Control las ventanas no están en su sitio: van sin menús.
                                let windows_in_place =
                                    app_switcher_deck_frame.is_none() && expose_render_bundle.is_none();
                                if windows_in_place {
                                    for popup in out_surface.popup_motion.closing(popup_now) {
                                        draw_moving_popup(frame, &popup);
                                    }
                                }
                                for (idx, (_, _, popups, ..)) in
                                    window_render_data.iter().enumerate()
                                {
                                    if !windows_in_place || body_occluded[idx] {
                                        continue;
                                    }
                                    for (popup_elems, popup_rect, popup_effects_enabled, popup_arrow) in
                                        popups
                                    {
                                        let arrow_strip = popup_arrow.map(|a| a.strip);
                                        if !damage.iter().any(|d| {
                                            d.overlaps(*popup_rect)
                                                || arrow_strip.is_some_and(|a| d.overlaps(a))
                                        }) {
                                            continue;
                                        }
                                        if let Some(popup) =
                                            out_surface.popup_motion.opening(popup_elems, popup_now)
                                        {
                                            draw_moving_popup(frame, &popup);
                                            continue;
                                        }
                                        let popup_r = match popup_arrow {
                                            Some(arrow) => arrow
                                                .radius
                                                .min(popup_rect.size.w as f32 * 0.5)
                                                .min(popup_rect.size.h as f32 * 0.5),
                                            None => super::window_popup_corner_radius(
                                                *popup_rect,
                                                win_phys_r,
                                                scale,
                                            ),
                                        };
                                        let popup_r_i32 = popup_r.round() as i32;
                                        let glass = popup_arrow.filter(|a| a.glass);
                                        if let Some(arrow) = glass {
                                            let mut blur =
                                                blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                            super::draw_menu_glass(
                                                frame,
                                                blur.as_deref_mut(),
                                                shadow_pipeline.as_deref(),
                                                &projection,
                                                out_surface.size,
                                                *popup_rect,
                                                popup_r,
                                                arrow.outline,
                                                scale,
                                                is_dark_theme,
                                                1.0,
                                                1.0,
                                            );
                                        } else if *popup_effects_enabled {
                                            if let Some(mut blur) =
                                                blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                            {
                                                let _ = frame.with_context(|gl| {
                                                    blur.capture_background_region(
                                                        gl,
                                                        &projection,
                                                        out_surface.size,
                                                        *popup_rect,
                                                    );
                                                    blur.render_captured_blur_strong(
                                                        gl,
                                                        &projection,
                                                        out_surface.size,
                                                        *popup_rect,
                                                        popup_r,
                                                    );
                                                });
                                            }
                                            if let Some(shadow) = shadow_pipeline.as_ref() {
                                                // Con pico anunciado, la sombra sigue cuerpo + pico.
                                                let arrow_outline = popup_arrow
                                                    .and_then(|a| a.outline);
                                                let _ = frame.with_context(|gl| {
                                                    shadow.render_menu_shadow_with_arrow(
                                                        gl,
                                                        &projection,
                                                        *popup_rect,
                                                        popup_r,
                                                        4.2,
                                                        scale,
                                                        1.0,
                                                        arrow_outline
                                                            .as_ref()
                                                            .map_or(&[][..], |a| &a[..]),
                                                    );
                                                });
                                            }
                                        }

                                        for elem in popup_elems.iter().rev() {
                                            let apply_clip =
                                                *popup_effects_enabled && popup_r_i32 > 0;
                                            if apply_clip {
                                                if let Some(shader) =
                                                    window_squircle_shader.as_ref()
                                                {
                                                    let elem_geo = elem.geometry(
                                                        smithay::utils::Scale::from(scale),
                                                    );
                                                    shader.apply_clip_to_frame(
                                                        frame,
                                                        elem_geo.size,
                                                        popup_rect.loc - elem_geo.loc,
                                                        popup_rect.size,
                                                        popup_r_i32,
                                                    );
                                                }
                                            }
                                            let _ = draw_render_elements(
                                                frame,
                                                scale,
                                                std::slice::from_ref(elem),
                                                damage,
                                            );
                                            if apply_clip {
                                                frame.clear_tex_program_override();
                                            }
                                            // La flecha (fuera del cuerpo recortado) se dibuja sin
                                            // recorte, limitada a su franja.
                                            if let Some(strip) = arrow_strip {
                                                let strip_damage: Vec<_> = damage
                                                    .iter()
                                                    .filter_map(|d| d.intersection(strip))
                                                    .collect();
                                                if !strip_damage.is_empty() {
                                                    let _ = draw_render_elements(
                                                        frame,
                                                        scale,
                                                        std::slice::from_ref(elem),
                                                        &strip_damage,
                                                    );
                                                }
                                            }
                                        }
                                        // Los popovers con flecha dibujan su propio reflejo siguiendo
                                        // el contorno cuerpo + flecha (aquí cruzaría su base).
                                        if *popup_effects_enabled && popup_arrow.is_none() {
                                            if let Some(mut blur) =
                                                blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                            {
                                                let _ = frame.with_context(|gl| {
                                                    blur.render_glass_highlight(
                                                        gl,
                                                        &projection,
                                                        out_surface.size,
                                                        *popup_rect,
                                                        popup_r,
                                                        4.2,
                                                        scale,
                                                        is_dark_theme,
                                                    );
                                                });
                                            }
                                        }
                                    }
                                }
                            };

                            // 4. Renderizar capas superiores translúcidas (Dock, Top Bar, Popovers). Los menús de
                            // las ventanas van por delante del Dock y por detrás de lo demás.
                            if upper_elements.len() == dock_elements_len {
                                draw_window_menus(&mut frame);
                            }
                            if !upper_elements.is_empty() {
                                for (idx, elem) in upper_elements.iter().enumerate() {
                                    if idx == dock_elements_len {
                                        draw_window_menus(&mut frame);
                                    }
                                    let dock_rect = dock_clip_roots
                                        .iter()
                                        .find(|(root_id, _)| *elem.id() == *root_id)
                                        .map(|(_, rect)| *rect);
                                    let (dock_r_top, dock_r_bot) =
                                        state.dock_cfg.dock_corner_radii();
                                    if let (Some(rect), Some(shadow)) =
                                        (dock_rect, shadow_pipeline.as_ref())
                                    {
                                        let dock_shadow_pad = (80.0 * scale).round() as i32;
                                        let dock_shadow_rect = Rectangle::new(
                                            (
                                                rect.loc.x - dock_shadow_pad,
                                                rect.loc.y - dock_shadow_pad,
                                            )
                                                .into(),
                                            (
                                                rect.size.w + dock_shadow_pad * 2,
                                                rect.size.h + dock_shadow_pad * 2,
                                            )
                                                .into(),
                                        );
                                        if damage.iter().any(|d| d.overlaps(dock_shadow_rect)) {
                                            let _ = frame.with_context(|gl| {
                                                shadow.render_dock_shadow_radii(
                                                    gl,
                                                    &projection,
                                                    rect,
                                                    dock_r_top * scale as f32,
                                                    dock_r_bot * scale as f32,
                                                    scale,
                                                );
                                            });
                                        }
                                    }
                                    let editor = editor_root.as_ref().filter(|editor| editor.is(elem.id()));
                                    if let Some(editor) = editor {
                                        let area = editor.area(scale);
                                        if let Some(mut blur) = blur_pipeline
                                            .as_ref()
                                            .filter(|_| damage.iter().any(|d| d.overlaps(area)))
                                            .and_then(|b| b.lock().ok())
                                        {
                                            super::draw_editor_panel(
                                                &mut frame,
                                                &mut blur,
                                                shadow_pipeline.as_deref(),
                                                &projection,
                                                out_surface.size,
                                                editor,
                                                scale,
                                                is_dark_theme,
                                                (
                                                    &state.control_gallery_glass,
                                                    1.0,
                                                ),
                                            );
                                        }
                                    }
                                    // La superficie del Dock no se recorta: el cliente ya pinta su fondo
                                    // con la silueta squircle, y la máscara borraba la esquina de los
                                    // iconos ampliados que sobresalen por encima del Dock.
                                    let cc = cc_root.as_ref().filter(|(id, _)| id == elem.id());
                                    let vibrant = cc_text_shader
                                        .as_ref()
                                        .filter(|_| {
                                            cc.is_some()
                                                || editor.is_some_and(|editor| editor.is_vibrant())
                                        });
                                    if let Some(shader) = vibrant {
                                        shader.apply(&mut frame);
                                    }
                                    if let Some(editor) = editor {
                                        editor.draw(&mut frame, elem, scale, damage);
                                    } else if let Some(osk) = bent_osk.as_ref().filter(|b| b.holds(elem.id())) {
                                        let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                        osk.draw(
                                            &mut frame,
                                            &state.stage.painter,
                                            blur.as_deref_mut(),
                                            out_surface.size,
                                        );
                                    } else if let Some((_, pivot)) = cc.filter(|_| state.control_center_zoom != 1.0) {
                                        super::draw_zoomed(&mut frame, elem, (*pivot, state.control_center_zoom), scale, damage);
                                    } else {
                                        let _ = draw_render_elements(
                                            &mut frame,
                                            scale,
                                            std::slice::from_ref(elem),
                                            damage,
                                        );
                                    }
                                    if vibrant.is_some() {
                                        frame.clear_tex_program_override();
                                    }
                                }
                            }
                            for scene in cc_scene.iter().chain(&nc_scene) {
                                if let Some(blur) = blur_pipeline.as_ref().and_then(|b| b.lock().ok()) {
                                    let _ = frame.with_context(|gl| {
                                        blur.render_control_center_menu_bar_dim(
                                            gl,
                                            &projection,
                                            out_surface.size,
                                            scene,
                                        );
                                    });
                                }
                            }
                            let mut live_dock_stack_keys = std::collections::HashSet::new();
                            let draw_moving_dock_menu =
                                |frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
                                 menu: &crate::popup_motion::Drawn<'_>| {
                                    let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                    super::draw_moving_dock_menu(
                                        frame,
                                        blur.as_deref_mut(),
                                        shadow_pipeline.as_deref(),
                                        &projection,
                                        out_surface.size,
                                        menu,
                                        scale,
                                        is_dark_theme,
                                    );
                                };
                            for menu in out_surface.dock_menu_motion.closing(popup_now) {
                                draw_moving_dock_menu(&mut frame, &menu);
                            }
                            for (popup_elems, popup_rect, is_submenu, glass, kind) in &dock_popups {
                                let popup_key = popup_elems
                                    .first()
                                    .map(|elem| elem.id().clone())
                                    .unwrap_or_else(smithay::backend::renderer::element::Id::new);
                                live_dock_stack_keys.insert(popup_key.clone());

                                if !damage.iter().any(|d| d.overlaps(*popup_rect)) {
                                    continue;
                                }
                                // El nombre del icono espera a que el menú acabe de volver al Dock.
                                if *kind == Some(DockPopupKind::Label)
                                    && out_surface.dock_menu_motion.closing(popup_now).next().is_some()
                                {
                                    continue;
                                }
                                if let Some(menu) =
                                    out_surface.dock_menu_motion.opening(popup_elems, popup_now)
                                {
                                    draw_moving_dock_menu(&mut frame, &menu);
                                    continue;
                                }

                                let base_blur_rect = if *is_submenu {
                                    super::dock_submenu_blur_rect(*popup_rect, scale)
                                } else {
                                    super::dock_popover_blur_rect(*popup_rect, scale)
                                };
                                let is_folder_stack =
                                    !*is_submenu && *kind == Some(DockPopupKind::Folder);
                                let is_wide_stack = is_folder_stack
                                    && super::is_dock_folder_grid(base_blur_rect, *kind, scale);
                                let is_frameless_fan =
                                    is_folder_stack && state.dock_folder_popup_frameless;

                                let (blur_rect, anim_transform, show_popup) = if is_folder_stack {
                                    let anim_t_open = if let Some((close_start, close_dur)) =
                                        state.dock_folder_popup_closing
                                    {
                                        let t_close = (close_start.elapsed().as_secs_f64()
                                            / close_dur.as_secs_f64().max(0.05))
                                            .clamp(0.0, 1.0);
                                        Some(1.0 - t_close)
                                    } else {
                                        let opened_at = *out_surface
                                            .dock_stack_popup_opened_at
                                            .entry(popup_key.clone())
                                            .or_insert_with(Instant::now);
                                        let t_open = (opened_at.elapsed().as_secs_f64() * 1000.0
                                            / super::DOCK_STACK_ANIM_DURATION_MS)
                                            .clamp(0.0, 1.0);
                                        if t_open < 1.0 {
                                            Some(t_open)
                                        } else {
                                            None
                                        }
                                    };

                                    if let Some(t_open) = anim_t_open {
                                        let (s, shift_logical) =
                                            super::dock_stack_anim_state(t_open);
                                        let shift_px = shift_logical * scale;
                                        let shift_i = shift_px.round() as i32;
                                        let (anchor_phys, delta_phys) = match dock_position
                                        {
                                            malus_de_common::config::DockPosition::Bottom => {
                                                let ax = if is_frameless_fan {
                                                    (base_blur_rect.loc.x + base_blur_rect.size.w
                                                        - (78.0 * scale).round() as i32)
                                                        .clamp(
                                                            base_blur_rect.loc.x,
                                                            base_blur_rect.loc.x
                                                                + base_blur_rect.size.w,
                                                        )
                                                } else {
                                                    base_blur_rect.loc.x + base_blur_rect.size.w / 2
                                                };
                                                (
                                                    smithay::utils::Point::from((
                                                        ax,
                                                        base_blur_rect.loc.y
                                                            + base_blur_rect.size.h,
                                                    )),
                                                    smithay::utils::Point::from((0, shift_i)),
                                                )
                                            }
                                            malus_de_common::config::DockPosition::Left => (
                                                smithay::utils::Point::from((
                                                    base_blur_rect.loc.x,
                                                    base_blur_rect.loc.y
                                                        + base_blur_rect.size.h / 2,
                                                )),
                                                smithay::utils::Point::from((-shift_i, 0)),
                                            ),
                                            malus_de_common::config::DockPosition::Right => (
                                                smithay::utils::Point::from((
                                                    base_blur_rect.loc.x + base_blur_rect.size.w,
                                                    base_blur_rect.loc.y
                                                        + base_blur_rect.size.h / 2,
                                                )),
                                                smithay::utils::Point::from((shift_i, 0)),
                                            ),
                                        };
                                        let anim_rect = super::animate_dock_stack_blur_rect(
                                            base_blur_rect,
                                            s,
                                            shift_px,
                                            dock_position,
                                        );
                                        (
                                            anim_rect,
                                            Some((anchor_phys, s, delta_phys)),
                                            t_open >= 0.03,
                                        )
                                    } else {
                                        (base_blur_rect, None, true)
                                    }
                                } else {
                                    (base_blur_rect, None, true)
                                };

                                // if !*is_submenu && state.dock_folder_popup_closing.is_some() {
                                    // tracing::info!(
                                        // "🫧 [dock-stack] frame cierre: folder_stack={is_folder_stack} anim={:?} show={show_popup} rect={:?}",
                                        // anim_transform.map(|(_, s, _)| s),
                                        // blur_rect
                                    // );
                                // }

                                if !show_popup {
                                    continue;
                                }

                                let dock_popup_radius = if *is_submenu {
                                    super::dock_submenu_corner_radius(blur_rect, scale)
                                } else if is_wide_stack {
                                    let ratio = (blur_rect.size.w as f64
                                        / base_blur_rect.size.w.max(1) as f64)
                                        .clamp(0.4, 1.05);
                                    ((super::DOCK_FOLDER_GRID_CORNER_RADIUS_LOGICAL * ratio * scale)
                                        as f32)
                                        .min(blur_rect.size.w as f32 * 0.5)
                                        .min(blur_rect.size.h as f32 * 0.5)
                                } else {
                                    super::dock_popover_corner_radius(blur_rect, *kind, scale)
                                };

                                // Cola del globo (la anuncia el Dock): se sombrea con el cuerpo y se
                                // escala con él mientras la pila se abre o se cierra.
                                let dock_tail = (!*is_submenu)
                                    .then(|| state.dock_popup_tail_for(base_blur_rect, scale))
                                    .flatten()
                                    .and_then(|tail| tail.shadow_outline(base_blur_rect, scale))
                                    .map(|mut outline| {
                                        let sx = blur_rect.size.w as f32
                                            / base_blur_rect.size.w.max(1) as f32;
                                        let sy = blur_rect.size.h as f32
                                            / base_blur_rect.size.h.max(1) as f32;
                                        for p in outline.iter_mut() {
                                            p[0] *= sx;
                                            p[1] *= sy;
                                        }
                                        outline
                                    });

                                let shadow_alpha = anim_transform
                                    .map(|(_, s, _)| ((s - 0.18) / 0.82).clamp(0.0, 1.0) as f32)
                                    .unwrap_or(1.0);
                                if *glass && !is_frameless_fan {
                                    // Cuerpo y pico, de una pieza: el Dock no pinta relleno.
                                    let mut blur =
                                        blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                    super::draw_menu_glass(
                                        &mut frame,
                                        blur.as_deref_mut(),
                                        shadow_pipeline.as_deref(),
                                        &projection,
                                        out_surface.size,
                                        blur_rect,
                                        dock_popup_radius,
                                        dock_tail,
                                        scale,
                                        is_dark_theme,
                                        shadow_alpha,
                                        1.0,
                                    );
                                } else if !is_frameless_fan {
                                    if let Some(mut blur) =
                                        blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                    {
                                        let _ = frame.with_context(|gl| {
                                            blur.capture_background_region(
                                                gl,
                                                &projection,
                                                out_surface.size,
                                                blur_rect,
                                            );
                                            if let Some(shadow) = shadow_pipeline.as_ref() {
                                                shadow.render_menu_shadow_with_arrow(
                                                    gl,
                                                    &projection,
                                                    blur_rect,
                                                    dock_popup_radius,
                                                    4.2,
                                                    scale,
                                                    shadow_alpha,
                                                    dock_tail
                                                        .as_ref()
                                                        .map_or(&[][..], |a| &a[..]),
                                                );
                                            }
                                            blur.render_captured_blur(
                                                gl,
                                                &projection,
                                                out_surface.size,
                                                blur_rect,
                                                dock_popup_radius,
                                            );
                                        });
                                    } else if let Some(shadow) = shadow_pipeline.as_ref() {
                                        let _ = frame.with_context(|gl| {
                                            shadow.render_menu_shadow_with_arrow(
                                                gl,
                                                &projection,
                                                blur_rect,
                                                dock_popup_radius,
                                                4.2,
                                                scale,
                                                shadow_alpha,
                                                dock_tail.as_ref().map_or(&[][..], |a| &a[..]),
                                            );
                                        });
                                    }
                                }

                                for elem in popup_elems.iter().rev() {
                                    if let Some((anchor_phys, s, delta_phys)) = anim_transform {
                                        let rescaled = smithay::backend::renderer::element::utils::RescaleRenderElement::from_element(
                                            elem,
                                            anchor_phys,
                                            smithay::utils::Scale::from(s),
                                        );
                                        let relocated = smithay::backend::renderer::element::utils::RelocateRenderElement::from_element(
                                            rescaled,
                                            delta_phys,
                                            smithay::backend::renderer::element::utils::Relocate::Relative,
                                        );
                                        let _ = draw_render_elements(
                                            &mut frame,
                                            scale,
                                            std::slice::from_ref(&relocated),
                                            damage,
                                        );
                                    } else {
                                        if !is_frameless_fan {
                                            if let Some(shader) = window_squircle_shader.as_ref() {
                                                let elem_geo = elem
                                                    .geometry(smithay::utils::Scale::from(scale));
                                                shader.apply_clip_to_frame(
                                                    &mut frame,
                                                    elem_geo.size,
                                                    popup_rect.loc - elem_geo.loc,
                                                    popup_rect.size,
                                                    (8.0 * scale).round() as i32,
                                                );
                                            }
                                        }
                                        let _ = draw_render_elements(
                                            &mut frame,
                                            scale,
                                            std::slice::from_ref(elem),
                                            damage,
                                        );
                                        frame.clear_tex_program_override();
                                    }
                                }
                            }
                            out_surface
                                .dock_stack_popup_opened_at
                                .retain(|k, _| live_dock_stack_keys.contains(k));

                            for popup in out_surface.topbar_menu_motion.closing(popup_now) {
                                let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                if !popup.is_hidden() {
                                    super::draw_menu_glass(
                                        &mut frame,
                                        blur.as_deref_mut(),
                                        shadow_pipeline.as_deref(),
                                        &projection,
                                        out_surface.size,
                                        popup.body(),
                                        popup.radius(),
                                        None,
                                        scale,
                                        is_dark_theme,
                                        1.0,
                                        popup.alpha(),
                                    );
                                    popup.draw_content(&mut frame);
                                }
                            }
                            for (popup_elems, popup_rect, shape) in &topbar_popups {
                                if !damage.iter().any(|d| d.overlaps(*popup_rect)) {
                                    continue;
                                }
                                if let Some(popup) =
                                    out_surface.topbar_menu_motion.opening(popup_elems, popup_now)
                                {
                                    if !popup.is_hidden() {
                                        let mut blur =
                                            blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                        super::draw_menu_glass(
                                            &mut frame,
                                            blur.as_deref_mut(),
                                            shadow_pipeline.as_deref(),
                                            &projection,
                                            out_surface.size,
                                            popup.body(),
                                            popup.radius(),
                                            None,
                                            scale,
                                            is_dark_theme,
                                            1.0,
                                            popup.alpha(),
                                        );
                                        popup.draw_content(&mut frame);
                                    }
                                    continue;
                                }
                                let topbar_popup_r = super::topbar_popup_radius(
                                    *popup_rect,
                                    out_surface.size,
                                    scale,
                                    shape.map(|s| s.radius),
                                );
                                let topbar_popup_r_i32 = topbar_popup_r.round() as i32;
                                if shape.is_some_and(|s| s.glass) {
                                    let mut blur =
                                        blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                    super::draw_menu_glass(
                                        &mut frame,
                                        blur.as_deref_mut(),
                                        shadow_pipeline.as_deref(),
                                        &projection,
                                        out_surface.size,
                                        *popup_rect,
                                        topbar_popup_r,
                                        None,
                                        scale,
                                        is_dark_theme,
                                        1.0,
                                        1.0,
                                    );
                                } else {
                                    if let Some(mut blur) =
                                        blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                    {
                                        let _ = frame.with_context(|gl| {
                                            blur.capture_background_region(
                                                gl,
                                                &projection,
                                                out_surface.size,
                                                *popup_rect,
                                            );
                                            blur.render_captured_blur(
                                                gl,
                                                &projection,
                                                out_surface.size,
                                                *popup_rect,
                                                topbar_popup_r,
                                            );
                                        });
                                    }

                                    if let Some(shadow) = shadow_pipeline.as_ref() {
                                        let _ = frame.with_context(|gl| {
                                            shadow.render_menu_shadow(
                                                gl,
                                                &projection,
                                                *popup_rect,
                                                topbar_popup_r,
                                                scale,
                                            );
                                        });
                                    }
                                }

                                for elem in popup_elems.iter().rev() {
                                    if let Some(shader) = window_squircle_shader.as_ref() {
                                        let elem_geo =
                                            elem.geometry(smithay::utils::Scale::from(scale));
                                        shader.apply_clip_to_frame(
                                            &mut frame,
                                            elem_geo.size,
                                            popup_rect.loc - elem_geo.loc,
                                            popup_rect.size,
                                            topbar_popup_r_i32,
                                        );
                                    }
                                    let _ = draw_render_elements(
                                        &mut frame,
                                        scale,
                                        std::slice::from_ref(elem),
                                        damage,
                                    );
                                    frame.clear_tex_program_override();
                                }
                                // El menú de cristal de malus-de-ui (radio anunciado) dibuja su
                                // propio reflejo: aquí saldría doble.
                                if let Some(mut blur) = blur_pipeline
                                    .as_ref()
                                    .filter(|_| shape.is_none())
                                    .and_then(|b| b.lock().ok())
                                {
                                    let _ = frame.with_context(|gl| {
                                        blur.render_glass_highlight(
                                            gl,
                                            &projection,
                                            out_surface.size,
                                            *popup_rect,
                                            topbar_popup_r,
                                            4.2,
                                            scale,
                                            is_dark_theme,
                                        );
                                    });
                                }
                            }

                            for (popup_elems, popup_rect) in &wallpaper_popups {
                                if !damage.iter().any(|d| d.overlaps(*popup_rect)) {
                                    continue;
                                }
                                if let Some(mut blur) =
                                    blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                {
                                    let _ = frame.with_context(|gl| {
                                        blur.capture_background_region(
                                            gl,
                                            &projection,
                                            out_surface.size,
                                            *popup_rect,
                                        );
                                        blur.render_captured_blur(
                                            gl,
                                            &projection,
                                            out_surface.size,
                                            *popup_rect,
                                            menu_radius as f32,
                                        );
                                    });
                                }

                                if let Some(shadow) = shadow_pipeline.as_ref() {
                                    let _ = frame.with_context(|gl| {
                                        shadow.render_menu_shadow(
                                            gl,
                                            &projection,
                                            *popup_rect,
                                            menu_radius as f32,
                                            scale,
                                        );
                                    });
                                }

                                for elem in popup_elems.iter().rev() {
                                    if let Some(shader) = window_squircle_shader.as_ref() {
                                        let elem_geo =
                                            elem.geometry(smithay::utils::Scale::from(scale));
                                        shader.apply_clip_to_frame(
                                            &mut frame,
                                            elem_geo.size,
                                            popup_rect.loc - elem_geo.loc,
                                            popup_rect.size,
                                            menu_radius,
                                        );
                                    }
                                    let _ = draw_render_elements(
                                        &mut frame,
                                        scale,
                                        std::slice::from_ref(elem),
                                        damage,
                                    );
                                    frame.clear_tex_program_override();
                                }
                                if let Some(mut blur) =
                                    blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                {
                                    let _ = frame.with_context(|gl| {
                                        blur.render_glass_highlight(
                                            gl,
                                            &projection,
                                            out_surface.size,
                                            *popup_rect,
                                            menu_radius as f32,
                                            4.2,
                                            scale,
                                            is_dark_theme,
                                        );
                                    });
                                }
                            }

                            // 5. Renderizar Canopy nativo del compositor (cristal y, encima, su contenido)
                            if let Some((
                                spot_rect,
                                ref mask_vec,
                                (mask_w, mask_h),
                                spot_alpha,
                                ref glass,
                                ref spot_elem,
                            )) = canopy_frame
                            {
                                if let Some(mut blur) =
                                    blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                {
                                    super::draw_glass_backdrop(
                                        &mut frame,
                                        &mut blur,
                                        &projection,
                                        out_surface.size,
                                        spot_rect,
                                        (mask_vec.as_deref(), (mask_w, mask_h)),
                                        spot_alpha,
                                        glass.as_slice(),
                                    );
                                }
                                let _ = draw_render_elements(
                                    &mut frame,
                                    1.0,
                                    std::slice::from_ref(spot_elem),
                                    damage,
                                );
                            }
                            if let Some(ref drag_elem) = canopy_drag_elem {
                                let _ = draw_render_elements(
                                    &mut frame,
                                    1.0,
                                    std::slice::from_ref(drag_elem),
                                    damage,
                                );
                            }

                            // Mientras se graba una parte, el resto se queda oscurecido.
                            if !screenshot_active {
                                if let Some(part) = state
                                    .active_screen_recording
                                    .as_ref()
                                    .filter(|s| s.matches_output(&out_name))
                                    .and_then(|s| s.rect)
                                {
                                    super::draw_recording_scrim(&mut frame, out_surface.size, part);
                                }
                            }

                            // Renderizar Screenshot UI nativa con curvas squircle y Dual-Kawase blur
                            if let Some(ui) = &screenshot_ui_frame {
                                let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                super::draw_capture_ui(
                                    &mut frame,
                                    blur.as_deref_mut(),
                                    &projection,
                                    out_surface.size,
                                    ui,
                                    damage,
                                );
                            }

                            // Renderizar menú flotante Snap Layouts (hover sobre maximizar estilo Windows 11)
                            if let Some((
                                snap_rect,
                                ref mask_vec,
                                (mask_w, mask_h),
                                snap_alpha,
                                ref glass,
                                ref snap_elem,
                            )) = snap_layouts_frame
                            {
                                if let Some(shadow) = shadow_pipeline.as_ref().filter(|_| glass.is_none()) {
                                    let shadow_rect = crate::snap_layouts::shadow_body_rect(
                                        snap_rect,
                                        state.snap_layouts.active_tail_on_top(),
                                        scale,
                                    );
                                    let _ = frame.with_context(|gl| {
                                        shadow.render_menu_shadow_alpha(
                                            gl,
                                            &projection,
                                            shadow_rect,
                                            (crate::snap_layouts::POPUP_CORNER_RADIUS * scale)
                                                as f32,
                                            scale,
                                            snap_alpha,
                                        );
                                    });
                                }
                                if let Some(mut blur) =
                                    blur_pipeline.as_ref().and_then(|b| b.lock().ok())
                                {
                                    super::draw_glass_backdrop(
                                        &mut frame,
                                        &mut blur,
                                        &projection,
                                        out_surface.size,
                                        snap_rect,
                                        (mask_vec.as_deref(), (mask_w, mask_h)),
                                        snap_alpha,
                                        glass.as_slice(),
                                    );
                                }
                                let _ = draw_render_elements(
                                    &mut frame,
                                    1.0,
                                    std::slice::from_ref(snap_elem),
                                    damage,
                                );
                            }

                            if let Some(osd) = &media_osd_frame {
                                let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                crate::media_keys::render_osd_frame(
                                    &mut frame,
                                    &projection,
                                    out_surface.size,
                                    scale,
                                    damage,
                                    blur.as_deref_mut(),
                                    shadow_pipeline.as_deref(),
                                    osd,
                                );
                            }

                            if let Some(hud) = &sticky_hud_frame {
                                let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                crate::sticky_keys_hud::render_sticky_hud_frame(
                                    &mut frame,
                                    &projection,
                                    out_surface.size,
                                    scale,
                                    damage,
                                    blur.as_deref_mut(),
                                    shadow_pipeline.as_deref(),
                                    hud,
                                );
                            }

                            if let Some(peek) = &quick_note_peek_frame {
                                crate::quick_note_peek::render_peek_frame(&mut frame, damage, peek);
                            }

                            // Selector Visual App Switcher estilo Deck (sin blur global en el fondo)
                            if let Some((deck_eased, ref deck_cards)) = app_switcher_deck_frame {
                                let mut blur_guard =
                                    blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                crate::app_switcher::render_deck_frame(
                                    &mut frame,
                                    &projection,
                                    out_surface.size,
                                    scale,
                                    damage,
                                    blur_guard.as_deref_mut(),
                                    shadow_pipeline.as_deref(),
                                    window_squircle_shader.as_deref(),
                                    deck_eased,
                                    deck_cards,
                                );
                            }

                            // Barra de iconos de Alt+Tab
                            if let Some(bar) = &app_switcher_bar_frame {
                                let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                crate::app_switcher_bar::render(
                                    &mut frame,
                                    &projection,
                                    out_surface.size,
                                    damage,
                                    blur.as_deref_mut(),
                                    bar,
                                );
                            }

                            // 🧞 EFECTO LÁMPARA DE ALADINO (GENIE EFFECT / MAGIC LAMP)
                            // Efecto Genie: malla GPU única sobre snapshot offscreen (incluyendo SSD y squircle).
                            if !active_genies.is_empty() {
                                if let Some(ref gp) = genie_pipeline {
                                    let _ = frame.with_context(|gl| {
                                    for anim in &active_genies {
                                        let Some(snap) = genie_snapshots.get(&anim.window_id)
                                        else {
                                            continue;
                                        };
                                        let elapsed = now.duration_since(anim.start_time);
                                        let raw_t = (elapsed.as_secs_f32()
                                            / anim.duration.as_secs_f32())
                                        .clamp(0.0, 1.0);
                                        let win_rect = crate::genie::GenieRect {
                                            x: ((snap.win_rect_logical.loc.x - output_geo.loc.x)
                                                as f64
                                                * scale)
                                                as f32,
                                            y: ((snap.win_rect_logical.loc.y - output_geo.loc.y)
                                                as f64
                                                * scale)
                                                as f32,
                                            width: ((snap.win_rect_logical.size.w as f64 * scale)
                                                as f32)
                                                .max(40.0),
                                            height: ((snap.win_rect_logical.size.h as f64 * scale)
                                                as f32)
                                                .max(40.0),
                                        };
                                        let target = crate::genie::GenieRect {
                                            x: ((anim.dock_slot_rect.loc.x - output_geo.loc.x)
                                                as f64
                                                * scale)
                                                as f32,
                                            y: ((anim.dock_slot_rect.loc.y - output_geo.loc.y)
                                                as f64
                                                * scale)
                                                as f32,
                                            width: (anim.dock_slot_rect.size.w as f64 * scale)
                                                as f32,
                                            height: (anim.dock_slot_rect.size.h as f64 * scale)
                                                as f32,
                                        };
                                        let mf = crate::magic_lamp::compute_minimize_frame(
                                            win_rect,
                                            target,
                                            raw_t,
                                            anim.is_minimizing,
                                            state.dock_cfg.genie_effect,
                                            state.dock_position_for_rect(anim.dock_slot_rect),
                                        );
                                        let is_fullscreen_or_max = anim
                                            .window
                                            .toplevel()
                                            .map(|t| {
                                                let s = &t.current_state().states;
                                                s.contains(
                                                    smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Fullscreen,
                                                ) || s.contains(
                                                    smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Maximized,
                                                )
                                            })
                                            .unwrap_or(false);
                                        // Fondo desenfocado en vivo, para que el cristal se deforme con la
                                        // ventana. Se captura antes de dibujar su sombra.
                                        let glass = snap.glass.and_then(|glass| {
                                            let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok())?;
                                            let backdrop = blur.prepare_live_backdrop(
                                                gl,
                                                &projection,
                                                out_surface.size,
                                                crate::magic_lamp::genie_sweep_region(win_rect, target),
                                            )?;
                                            Some((glass, backdrop))
                                        });
                                        if let (Some(r), Some(ref shadow)) =
                                            (win_phys_r, shadow_pipeline.as_ref())
                                        {
                                            shadow.render_genie_shadow(
                                                gl,
                                                &projection,
                                                mf.win_rect,
                                                r as f32,
                                                scale,
                                                mf.shadow_k,
                                                mf.j,
                                                is_fullscreen_or_max,
                                            );
                                        }
                                        gp.render(
                                            gl,
                                            &projection,
                                            &snap.texture,
                                            mf.win_rect,
                                            mf.target_rect,
                                            mf.direction,
                                            mf.k,
                                            mf.j,
                                            mf.alpha,
                                            glass,
                                        );
                                    }
                                });
                                }
                            }

                            // Cierre de modales (ADR 0021): la captura, con su sombra, encoge hacia
                            // 0,96 mientras se desvanece. No usa el pipeline del Agujero Negro.
                            if black_hole_active_on_output {
                                let out_name = out_surface.output.name();
                                let modal_now = Instant::now();
                                for bh in &active_black_holes {
                                    if bh.output_name != out_name {
                                        continue;
                                    }
                                    let Some((rect, alpha, radius)) = bh.modal_frame(modal_now)
                                    else {
                                        continue;
                                    };
                                    if alpha <= 0.002 {
                                        continue;
                                    }
                                    if let Some(shadow) = shadow_pipeline.as_ref() {
                                        let _ = frame.with_context(|gl| {
                                            shadow.render_shadow_alpha(
                                                gl,
                                                &projection,
                                                rect,
                                                radius,
                                                bh.is_active,
                                                scale,
                                                alpha,
                                            );
                                        });
                                    }
                                    let _ = frame.render_texture_from_to(
                                        &bh.texture,
                                        Rectangle::from_size(bh.texture.size()).to_f64(),
                                        rect,
                                        &[Rectangle::from_size(rect.size)],
                                        &[],
                                        Transform::Normal,
                                        alpha,
                                        None,
                                        &[],
                                    );
                                }
                            }

                            // 🕳️ EFECTO AGUJERO NEGRO AL CERRAR VENTANAS
                            if black_hole_active_on_output {
                                if let Some(ref bh_pipeline) = black_hole_pipeline {
                                    let out_name = out_surface.output.name();
                                    let bh_now = Instant::now();
                                    let mut blur_guard =
                                        blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                    let _ = frame.with_context(|gl| {
                                        for bh in &active_black_holes {
                                            if bh.output_name == out_name && !bh.is_modal() {
                                                if let Some(glass) = bh.live_backdrop {
                                                    let alpha = bh.live_backdrop_alpha(bh_now);
                                                    if alpha > 0.002 {
                                                        if let Some(ref mut blur) = blur_guard {
                                                            blur.capture_background_region(
                                                                gl,
                                                                &projection,
                                                                out_surface.size,
                                                                glass.rect,
                                                            );
                                                            if let Some(shadow) =
                                                                shadow_pipeline.as_ref()
                                                            {
                                                                shadow.render_menu_shadow_alpha(
                                                                    gl,
                                                                    &projection,
                                                                    glass.rect,
                                                                    glass.radius,
                                                                    scale,
                                                                    alpha,
                                                                );
                                                            }
                                                            blur.render_captured_blur_alpha(
                                                                gl,
                                                                &projection,
                                                                out_surface.size,
                                                                glass.rect,
                                                                glass.radius,
                                                                alpha,
                                                            );
                                                        }
                                                    }
                                                }
                                                bh_pipeline.render_effect(
                                                    gl,
                                                    &projection,
                                                    bh,
                                                    bh_now,
                                                );
                                            }
                                        }
                                    });
                                }
                            }

                            // Dibujar el icono de Drag and Drop (dnd_icon) si hay una operación activa
                            let mut dnd_blur =
                                blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                            super::render_dnd_icon(
                                &mut frame,
                                &projection,
                                out_surface.size,
                                scale,
                                damage,
                                dnd_blur.as_deref_mut(),
                                cc_text_shader.as_ref(),
                                dnd_glass.as_ref(),
                                &dnd_elems,
                                dnd_fallback_elem.as_ref(),
                            );
                        }

                        // Dibujar el puntero con el tamaño lógico configurado y el hotspot exacto
                        if let Some((phys_x, phys_y)) = cursor_draw_point.filter(|_| pointer_in_frame && !defer_pointer) {
                            draw_pointer(
                                &mut frame,
                                (phys_x, phys_y),
                                &cursor_elems,
                                cursor_hotspot,
                                effective_cursor_size * scale,
                                themed_cursor(&state.cursor_status, &named_cursor_cache, cursor_texture.as_ref()),
                            );
                        }

                        // 🖥 ESQUINAS SQUIRCLE SUPERELÍPTICAS (n=4.2) DEL ESCRITORIO (macOS Display Corner Cutout)
                        if let Some(r) = phys_r {
                            if let Some(textures) = squircle_corner_cache.get(&r) {
                                let (w, h) = (out_surface.size.w, out_surface.size.h);
                                let corner_rects = [
                                    Rectangle::new((0, 0).into(), (r, r).into()), // Superior Izquierda
                                    Rectangle::new((w - r, 0).into(), (r, r).into()), // Superior Derecha
                                    Rectangle::new((0, h - r).into(), (r, r).into()), // Inferior Izquierda
                                    Rectangle::new((w - r, h - r).into(), (r, r).into()), // Inferior Derecha
                                ];

                                for (i, rect) in corner_rects.iter().enumerate() {
                                    if let Err(e) = frame.render_texture_from_to(
                                        &textures[i],
                                        Rectangle::from_size(textures[i].size()).to_f64(),
                                        *rect,
                                        &[Rectangle::from_size(rect.size)],
                                        &[],
                                        Transform::Normal,
                                        1.0,
                                        None,
                                        &[],
                                    ) {
                                        warn!("❌ Error al renderizar textura squircle esquina {}: {:?}", i, e);
                                    }
                                }
                            }
                        }

                        if !theme_transition_init_attempted {
                            theme_transition_init_attempted = true;
                            theme_transition_pipeline = frame
                                .with_context(crate::theme_transition::ThemeTransitionPipeline::new)
                                .ok()
                                .flatten();
                        }
                        if let Some(pipeline) = theme_transition_pipeline.as_mut() {
                            let output_name = out_surface.output.name();
                            let origin = theme_capture_request
                                .as_ref()
                                .filter(|request| !request.captured_outputs.contains(&output_name))
                                .map(|request| {
                                    crate::theme_transition::output_origin(
                                        (request.origin.x, request.origin.y),
                                        (output_geo.loc.x, output_geo.loc.y),
                                        scale,
                                        out_surface.size,
                                    )
                                });
                            let result = frame.with_context(|gl| {
                                if let Some(origin) = origin {
                                    if pipeline.capture_snapshot(
                                        gl,
                                        &output_name,
                                        out_surface.size,
                                        true,
                                        origin,
                                    ) {
                                        newly_captured_theme_outputs.push(output_name.clone());
                                    } else {
                                        theme_capture_succeeded = false;
                                    }
                                }
                                if let Some(started_at) = state.theme_transition_started_at {
                                    let now = Instant::now();
                                    let drawn = pipeline.draw(
                                        gl,
                                        &output_name,
                                        out_surface.size,
                                        started_at,
                                        now,
                                    );
                                    if !drawn
                                        && now.duration_since(started_at)
                                            >= crate::theme_transition::DURATION
                                    {
                                        state.theme_transition_started_at = None;
                                        pipeline.invalidate_snapshots();
                                    }
                                }
                            });
                            if let Err(error) = result {
                                warn!("No se pudo dibujar la transición de tema: {error:?}");
                                if theme_capture_request.is_some() {
                                    theme_capture_succeeded = false;
                                }
                            }
                        } else if theme_capture_request.is_some() {
                            theme_capture_succeeded = false;
                        }

                        if !workspace_transition_init_attempted {
                            workspace_transition_init_attempted = true;
                            workspace_transition_pipeline = frame
                                .with_context(
                                    crate::workspace_transition::WorkspaceTransitionPipeline::new,
                                )
                                .ok()
                                .flatten();
                        }
                        if let Some(ws_pipeline) = workspace_transition_pipeline.as_mut() {
                            let output_name = out_surface.output.name();
                            let ws_result = frame.with_context(|gl| {
                                if let Some(mut ws_transition) = state.workspace_transition {
                                    ws_transition_attempted = true;
                                    let now = Instant::now();
                                    let drawn = ws_pipeline.draw(
                                        gl,
                                        &output_name,
                                        out_surface.size,
                                        true,
                                        &mut ws_transition,
                                        now,
                                    );
                                    if drawn {
                                        ws_transition_drawn = true;
                                        state.workspace_transition = Some(ws_transition);
                                    } else if ws_transition.is_finished(now) {
                                        ws_transition_finished = true;
                                    }
                                }
                                if workspace_switch_pending
                                    && ws_pipeline.capture_outgoing(
                                        gl,
                                        &output_name,
                                        out_surface.size,
                                        true,
                                    )
                                {
                                    ws_capture_outputs += 1;
                                }
                            });
                            if let Err(error) = ws_result {
                                warn!("No se pudo dibujar la transición de escritorio: {error:?}");
                            }
                        }

                        let output_name = out_surface.output.name();
                        if !out_surface.hw_gamma_brightness_applied {
                            let chosen = if malus_de_common::config::connector_has_hardware_backlight(
                                &output_name,
                            ) {
                                100.0
                            } else {
                                current_displays_cfg
                                    .find_for_connector(&output_name)
                                    .map(|o| o.brightness)
                                    .unwrap_or(current_displays_cfg.brightness)
                                    .clamp(5.0, 100.0)
                            };
                            let out_brightness = chosen * out_surface.idle_dim;
                            if out_brightness < 99.9 {
                                let dim_alpha =
                                    (((100.0 - out_brightness) / 100.0) * 0.85).clamp(0.0, 0.85)
                                        as f32;
                                if dim_alpha > 0.002 {
                                    let dim_bounds = Rectangle::from_size(out_surface.size);
                                    let _ = frame.draw_solid(
                                        dim_bounds,
                                        damage,
                                        Color32F::new(0.0, 0.0, 0.0, dim_alpha),
                                    );
                                }
                            }
                        }

                        let finished = frame.finish();
                        // Una GPU sincroniza el búfer con la pantalla por su cuenta. Cuando dibuja
                        // el procesador nadie lo hace, y se vería el fotograma a medias.
                        if software_rendering {
                            if let Ok(sync) = finished {
                                let _ = sync.wait();
                            }
                        }
                    }
                    if frame_rendered && defer_pointer && !state.cast.monitor(&out_surface.output,
                        [out_surface.size.w, out_surface.size.h], &mut renderer, &target) {
                        state.stop_cast();
                    }
                    if frame_rendered && defer_pointer && pointer_in_frame {
                        if let Some(point) = cursor_draw_point {
                            if let Ok(mut frame) = renderer.render(&mut target, out_surface.size, Transform::Normal) {
                                draw_pointer(&mut frame, point, &cursor_elems, cursor_hotspot,
                                    effective_cursor_size * scale,
                                    themed_cursor(&state.cursor_status, &named_cursor_cache, cursor_texture.as_ref()));
                                if let Some(sync) = frame.finish().ok().filter(|_| software_rendering) {
                                    let _ = sync.wait();
                                }
                            }
                        }
                    }
                    if let Some(crate::screenshot_session::PendingScreenCapture { destination, .. }) =
                        screenshot_request
                    {
                        info!("Procesando solicitud de captura de pantalla DRM");
                        if frame_rendered {
                            if let Err(error) = crate::capture::capture_frame(
                                &mut renderer,
                                &target,
                                out_surface.size,
                                &destination,
                                Transform::Normal,
                            ) {
                                warn!("Error al capturar el framebuffer DRM: {error:#}");
                                crate::capture::write_capture_error(&destination, &error);
                            }
                        } else {
                            let error = anyhow::anyhow!(
                                "No se pudo renderizar el fotograma de captura DRM"
                            );
                            crate::capture::write_capture_error(&destination, &error);
                        }
                    }

                    if !hide_desktop {
                        let out_name_rec = out_surface.output.name();
                        let recorded_window = state
                            .active_screen_recording
                            .as_ref()
                            .filter(|s| s.matches_output(&out_name_rec) && s.frame_due(now))
                            .and_then(|s| s.window_id);
                        // Si se ve entera se copia del fotograma; si no, se dibuja aparte.
                        let mut window_region = None;
                        if let Some(id) = recorded_window {
                            window_region =
                                state.recorded_window_on_screen(&out_surface.output, id).and_then(|rect| {
                                    let session = state.active_screen_recording.as_ref()?;
                                    session.region_of_window(rect, scale, out_surface.size)
                                });
                            if window_region.is_none() {
                                let mut blur = blur_pipeline.as_ref().and_then(|b| b.lock().ok());
                                let themed =
                                    themed_cursor(&state.cursor_status, &named_cursor_cache, cursor_texture.as_ref());
                                let recorded = crate::capture::record_window_frame(
                                    &mut state,
                                    &mut renderer,
                                    window_squircle_shader.as_deref(),
                                    blur.as_deref_mut(),
                                    &wallpaper_gpu,
                                    id,
                                    output_geo,
                                    out_surface.size,
                                    scale,
                                    win_phys_r,
                                    is_dark_theme,
                                    |frame| {
                                        if let Some(point) = cursor_draw_point {
                                            let size_px = effective_cursor_size * scale;
                                            draw_pointer(frame, point, &cursor_elems, cursor_hotspot, size_px, themed);
                                        }
                                    },
                                    now,
                                );
                                if let Err(error) = recorded {
                                    warn!("No se pudo grabar la ventana {id}: {error:#}");
                                }
                            }
                        }
                        if let Some(ref mut session) = state
                            .active_screen_recording
                            .as_mut()
                            .filter(|_| recorded_window.is_none() || window_region.is_some())
                        {
                            if session.matches_output(&out_name_rec) && session.frame_due(now) {
                                let crop = window_region.or(session.rect).unwrap_or_else(|| {
                                    Rectangle::from_size(
                                        (session.frame_width as i32, session.frame_height as i32)
                                            .into(),
                                    )
                                });
                                let cl_x = crop.loc.x.clamp(0, (out_surface.size.w - 2).max(0));
                                let cl_y = crop.loc.y.clamp(0, (out_surface.size.h - 2).max(0));
                                let cl_w = (session.frame_width as i32)
                                    .min(out_surface.size.w - cl_x)
                                    .max(2);
                                let cl_h = (session.frame_height as i32)
                                    .min(out_surface.size.h - cl_y)
                                    .max(2);
                                let region =
                                    Rectangle::new((cl_x, cl_y).into(), (cl_w, cl_h).into());

                                session.capture_frame_async(&mut renderer, &target, region, now);
                            }
                        }
                    }

                    // El zoom, lo último: ni las capturas ni las grabaciones lo llevan.
                    let zoomed = state.zoom.factor().and_then(|factor| {
                        let pointer = state.seat.get_pointer()?.current_location();
                        Some((physical_point_on_output(pointer, output_geo, scale)?, factor, state.zoom.style()))
                    });
                    if let Some((center, factor, style)) = zoomed {
                        if let Ok(mut frame) = renderer.render(&mut target, out_surface.size, Transform::Normal) {
                            let drawn = frame.with_context(|gl| {
                                if zoom_pass.is_none() {
                                    zoom_pass = Some(crate::zoom::ZoomPass::new(gl));
                                }
                                if let Some(Some(pass)) = zoom_pass.as_mut() {
                                    pass.draw(gl, out_surface.size, center, factor, style, scale);
                                }
                            });
                            if let Err(error) = drawn {
                                warn!("No se pudo agrandar la pantalla: {error:?}");
                            }
                            if let Some(sync) = frame.finish().ok().filter(|_| software_rendering) {
                                let _ = sync.wait();
                            }
                        }
                    }
                }

                drop(layer_map);
                if !frame_rendered && out_surface.view.hdr.is_some() {
                    out_surface.fallback_hdr(&drm_device, &current_displays_cfg);
                    continue;
                }
                if frame_rendered {
                    if let Err(error) = out_surface.view.finish(&mut renderer, &mut screen, software_rendering) {
                        warn!("No se pudo llevar el fotograma a {}: {error:?}", out_surface.output.name());
                        if out_surface.view.hdr.is_some() {
                            out_surface.fallback_hdr(&drm_device, &current_displays_cfg);
                            continue;
                        }
                    }
                }

                out_surface.apply_vrr(has_fullscreen_window && !hide_desktop && !state.expose.active);
                if let Err(e) = out_surface.surface.queue_buffer(None, None, ()) {
                    // Ocupada: se espera al VBlank del anterior. Reintentar enseguida repintaría la
                    // pantalla entera una y otra vez, y con la gráfica ya saturada.
                    let busy = is_flip_busy(&e);
                    if !busy {
                        out_surface.fallback_vrr();
                        out_surface.fallback_hdr(&drm_device, &current_displays_cfg);
                    }
                    warn!("Error al encolar buffer en DRM: {:?}", e);
                    let _ = out_surface.surface.frame_submitted();
                    out_surface.flip_pending = busy.then(Instant::now);
                    out_surface.pending_damage_buffers = out_surface.pending_damage_buffers.max(1);
                } else if frame_rendered {
                    out_surface.flip_pending = Some(Instant::now());
                    out_surface.frame_shows_desktop = !hide_desktop;
                    state.frame_stats.frame_presented();
                    state.frame_stats.glass(out_surface.glass_cache.take_counts());
                    out_surface.popup_motion.presented(popup_now);
                    out_surface.dock_menu_motion.presented(popup_now);
                    out_surface.topbar_menu_motion.presented(popup_now);
                    out_surface.last_commit_counter = state.surface_commit_counter;
                    out_surface.last_output_commit_counter = current_output_commit_counter;
                    out_surface.last_cursor_draw_point = cursor_draw_point;
                    out_surface.last_cursor_status = state.cursor_status.clone();
                    out_surface.last_cursor_scale_milli = cursor_scale_milli;
                    out_surface.last_cursor_commit = state.cursor_commit_counter;
                    out_surface.last_ssd_hover.clone_from(&ssd_hover);
                    out_surface.last_dnd_point = dnd_point;
                    out_surface.trailing_frame = transient_effects;
                    out_surface.last_expose_revision = state.expose.render_revision;
                    out_surface.last_workspace_revision = state.workspace_revision;
                    if out_surface.pending_damage_buffers > 0 {
                        out_surface.pending_damage_buffers -= 1;
                    }
                    if out_surface.full_damage_buffers > 0 {
                        out_surface.full_damage_buffers -= 1;
                    }

                    if let Some(new_rect) = current_cursor_rect {
                        out_surface.cursor_history.push_front(new_rect);
                    } else if !out_surface.cursor_history.is_empty() {
                        out_surface.cursor_history.push_front(Rectangle::default());
                    }
                    if out_surface.cursor_history.len() > 4 {
                        out_surface.cursor_history.truncate(4);
                    }

                    out_surface
                        .extra_damage_history
                        .push_front(this_frame_extra_damage);
                    if out_surface.extra_damage_history.len() > 4 {
                        out_surface.extra_damage_history.truncate(4);
                    }

                    if out_surface.dock_redraw_buffers > 0 {
                        out_surface.dock_redraw_buffers -= 1;
                    }

                    for count in out_surface.window_redraw_shadow_blur.values_mut() {
                        if *count > 0 {
                            *count -= 1;
                        }
                    }
                    out_surface
                        .window_redraw_shadow_blur
                        .retain(|_, count| *count > 0);

                    let refresh = vrr::presentation_refresh(
                        out_surface.output.current_mode().map(|mode| mode.refresh),
                        out_surface.surface.vrr_enabled(),
                    );
                    rendered_outputs.insert(out_surface.output.clone(), refresh);

                    out_surface.last_window_geometries.clear();
                    for (root_id, _, _, _, _, is_active, win_rect, ..) in &window_render_data {
                        out_surface
                            .last_window_geometries
                            .insert(root_id.clone(), (*win_rect, *is_active));
                    }
                    out_surface.last_window_logical_geoms.clear();
                    let kb_focus = state.seat.get_keyboard().and_then(|k| k.current_focus());
                    for window in state.space.elements() {
                        if let (Some(loc), Some(main_surface)) =
                            (state.space.element_location(window), window.wl_surface())
                        {
                            let win_rect = Rectangle::new(loc, window.geometry().size);
                            if output_geo.overlaps(win_rect) {
                                let root_id =
                                    smithay::backend::renderer::element::Id::from_wayland_resource(
                                        main_surface.as_ref(),
                                    );
                                let is_active =
                                    state.is_window_visually_active(window, kb_focus.as_ref());
                                out_surface
                                    .last_window_logical_geoms
                                    .insert(root_id, (win_rect, is_active));
                            }
                        }
                    }
                }
            }
            let sources = mirror_sources(&surfs);
            for s in surfs.iter_mut() {
                if let Some(source) = s.view.mirrored(&sources).filter(|source| s.view.is_behind(source)) {
                    if !s.is_flip_pending() && !s.is_asleep(&state.idle) {
                        show_mirror(s, source, &mut renderer, software_rendering);
                    }
                }
            }
            if let Some(request) = theme_capture_request {
                if let Some(pending) = state.pending_theme_transition_capture.as_mut() {
                    if pending.request_id == request.request_id {
                        pending.captured_outputs.extend(newly_captured_theme_outputs);
                        let all_captured = expected_theme_outputs > 0
                            && pending.captured_outputs.len() >= expected_theme_outputs;
                        let timed_out =
                            pending.requested_at.elapsed() >= Duration::from_millis(220);
                        if theme_capture_succeeded && all_captured {
                            state.pending_theme_transition_capture = None;
                            state.theme_transition_snapshot_ready = true;
                            state
                                .ipc_broadcaster
                                .broadcast(&IpcMessage::ThemeTransitionPrepared {
                                    request_id: request.request_id,
                                });
                        } else if !theme_capture_succeeded || timed_out || expected_theme_outputs == 0 {
                            state.pending_theme_transition_capture = None;
                            state.theme_transition_snapshot_ready = false;
                            if let Some(pipeline) = theme_transition_pipeline.as_mut() {
                                pipeline.invalidate_snapshots();
                            }
                            warn!("No se guardaron todos los fotogramas DRM para la transición de tema");
                        }
                    }
                }
            }
            if ws_transition_finished || (ws_transition_attempted && !ws_transition_drawn) {
                let full_bufs = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
                state.workspace_transition = None;
                for s in surfs.iter_mut() {
                    s.full_damage_buffers = s.full_damage_buffers.max(full_bufs);
                }
            }
            let no_screen_on = surfs.iter().all(|s| s.is_asleep(&state.idle));
            if workspace_switch_pending && (ws_capture_outputs > 0 || no_screen_on) {
                let full_bufs = if ENABLE_DAMAGE_TRACKING { 3 } else { 1 };
                state.commit_pending_workspace_switch(ws_capture_outputs > 0);
                for s in surfs.iter_mut() {
                    s.full_damage_buffers = s.full_damage_buffers.max(full_bufs);
                }
            }
        }
        state.pending_black_holes.clear();

        // Completar animaciones Genie (minimizar / restaurar) tras renderizar el frame
        let now = Instant::now();
        active_black_holes.retain(|bh| !bh.is_finished(now));
        let mut finished_anims = Vec::new();
        state.active_animations.retain(|anim| {
            if anim.waiting_for_dock_slot {
                return true;
            }
            if now.duration_since(anim.start_time) >= anim.duration {
                finished_anims.push(anim.clone());
                false
            } else {
                true
            }
        });

        let active_genie_ids: std::collections::HashSet<u64> = state
            .active_animations
            .iter()
            .map(|anim| anim.window_id)
            .collect();
        genie_snapshots.retain(|id, _| active_genie_ids.contains(id));

        for anim in finished_anims {
            if !anim.is_minimizing {
                info!("✨ Restauración Genie completada en DRM: mapeando ventana a Space");
                state
                    .space
                    .map_element(anim.window.clone(), anim.original_location, true);
                state.space.raise_element(&anim.window, true);
                let serial = SERIAL_COUNTER.next_serial();
                state.set_keyboard_focus_with_sync(Some(anim.surface.clone()), serial);
                state.notify_active_app(Some(&anim.surface));
                state.notify_running_apps();
                if state.auto_tiling_enabled {
                    state.relayout_auto_tiling();
                }
            } else {
                state.notify_minimized_windows();
            }
        }

        // Limpiar transiciones de maximizado/restauración finalizadas
        state.update_snap_transitions(now);

        // Notificar fotogramas a los clientes de ventanas activas (evita despertar apps minimizadas u ocluidas a 60 Hz)
        let ts = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        let now_ms = (ts.tv_sec as u64 * 1000 + (ts.tv_nsec as u64 / 1_000_000)) as u32;
        let pres_time =
            std::time::Duration::from_nanos(ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64);

        for window in state.space.elements() {
            if let Some(surface) = window.wl_surface() {
                let sid = smithay::backend::renderer::element::Id::from_wayland_resource(
                    surface.as_ref(),
                );
                if !visible_surface_ids.contains(&sid) {
                    continue;
                }
                send_frames_surface_tree(surface.as_ref(), now_ms);
                for (popup, _) in
                    smithay::desktop::PopupManager::popups_for_surface(surface.as_ref())
                {
                    send_frames_surface_tree(popup.wl_surface(), now_ms);
                }

                if let Some(output) = state.space.outputs_for_element(window).first() {
                    if let Some(&refresh) = rendered_outputs.get(output) {
                        send_presentation_feedback_surface_tree(
                            surface.as_ref(),
                            output,
                            pres_time,
                            refresh,
                            0,
                        );
                        for (popup, _) in
                            smithay::desktop::PopupManager::popups_for_surface(surface.as_ref())
                        {
                            send_presentation_feedback_surface_tree(
                                popup.wl_surface(),
                                output,
                                pres_time,
                                refresh,
                                0,
                            );
                        }
                    }
                }
            }
        }

        for output in state.space.outputs() {
            let Some(&refresh) = rendered_outputs.get(output) else {
                continue;
            };
            let has_fullscreen = state.has_fullscreen_window_on_output(output);
            let layer_map = smithay::desktop::layer_map_for_output(output);
            for layer in layer_map.layers() {
                if has_fullscreen
                    && !matches!(
                        layer.layer(),
                        smithay::wayland::shell::wlr_layer::Layer::Overlay
                    )
                {
                    continue;
                }
                if layer.namespace() == crate::desktop_widgets::NAMESPACE
                    && covered_widgets.contains(&output.name())
                {
                    continue;
                }
                send_frames_surface_tree(layer.wl_surface(), now_ms);
                send_presentation_feedback_surface_tree(
                    layer.wl_surface(),
                    output,
                    pres_time,
                    refresh,
                    0,
                );
                for (popup, _) in
                    smithay::desktop::PopupManager::popups_for_surface(layer.wl_surface())
                {
                    send_frames_surface_tree(popup.wl_surface(), now_ms);
                    send_presentation_feedback_surface_tree(
                        popup.wl_surface(),
                        output,
                        pres_time,
                        refresh,
                        0,
                    );
                }
            }
            // Lo que se arrastra puede estar animado.
            if let Some(icon) = &state.dnd_icon {
                send_frames_surface_tree(icon, now_ms);
            }
            if let Some(ext_ls) = state.authorized_ext_lock_surface_for_output(&output.name()) {
                send_frames_surface_tree(ext_ls.wl_surface(), now_ms);
                send_presentation_feedback_surface_tree(
                    ext_ls.wl_surface(),
                    output,
                    pres_time,
                    refresh,
                    0,
                );
            }
        }

        display.flush_clients()?;
    }

    info!("Compositor Malus DE DRM finalizado limpiamente.");
    Ok(())
}

#[cfg(test)]
mod drm_emergency_tests {
    use super::{parse_evdev_key_event, sysfs_key_caps_has_backspace, EmergencyZapKeys};

    #[test]
    fn sysfs_key_caps_identifies_keyboards_with_backspace() {
        assert!(sysfs_key_caps_has_backspace("10000 7 fffffffffffffffe"));
        assert!(!sysfs_key_caps_has_backspace("10000002"));
        assert!(!sysfs_key_caps_has_backspace("0"));
    }

    #[test]
    fn evdev_zap_triggers_only_on_ctrl_alt_backspace_press() {
        let mut keys = EmergencyZapKeys::default();
        assert!(!keys.update(29, 1)); // LeftCtrl down
        assert!(!keys.update(14, 1)); // Backspace without Alt
        assert!(!keys.update(56, 1)); // LeftAlt down
        assert!(keys.update(14, 1)); // Ctrl+Alt+Backspace press -> ZAP
        assert!(!keys.update(14, 2)); // key repeat ignored
        assert!(!keys.update(56, 0)); // LeftAlt released
        assert!(!keys.update(14, 1));
    }

    #[test]
    fn parse_evdev_key_event_extracts_type_code_and_value() {
        #[cfg(target_pointer_width = "64")]
        let mut buf = [0u8; 24];
        #[cfg(not(target_pointer_width = "64"))]
        let mut buf = [0u8; 16];
        let off = buf.len() - 8;
        buf[off..off + 2].copy_from_slice(&1u16.to_ne_bytes()); // EV_KEY
        buf[off + 2..off + 4].copy_from_slice(&14u16.to_ne_bytes()); // KEY_BACKSPACE
        buf[off + 4..off + 8].copy_from_slice(&1i32.to_ne_bytes());
        assert_eq!(parse_evdev_key_event(&buf), Some((14, 1)));
    }

    #[test]
    fn prioritize_drm_gpu_candidates_prefers_real_kms_with_connected_outputs() {
        use std::path::PathBuf;
        let ordered = super::prioritize_drm_gpu_candidates(
            Some(PathBuf::from("/dev/dri/card0")),
            vec![
                PathBuf::from("/dev/dri/card0"),
                PathBuf::from("/dev/dri/card1"),
            ],
            vec![
                PathBuf::from("/dev/dri/card0"),
                PathBuf::from("/dev/dri/card1"),
            ],
            |p| match p.to_str() {
                // Caso laptop con panel interno roto/desconectado en card0 y monitor externo en card1
                Some("/dev/dri/card0") => (false, true),
                Some("/dev/dri/card1") => (true, true),
                _ => (false, false),
            },
        );
        assert_eq!(
            ordered,
            vec![
                PathBuf::from("/dev/dri/card1"),
                PathBuf::from("/dev/dri/card0")
            ]
        );
    }

    #[test]
    fn select_hotplug_primary_index_keeps_surviving_primary_over_new_connector() {
        use malus_de_common::config::DisplayOutputConfig;

        let make_out = |connector: &str, primary: bool| DisplayOutputConfig {
            connector: connector.to_string(),
            name: connector.to_string(),
            width: 1920,
            height: 1080,
            refresh_rate: 60.0,
            modes: vec![],
            x: 0,
            y: 0,
            scale: 1.0,
            primary,
            brightness: 100.0,
            diagonal_inches: Some(24.0),
            ..Default::default()
        };
        // Simula el caso en que el conector nuevo (`DP-1`) aparece antes que el activo (`eDP-1`)
        // e incluso traía `primary = true` en un `monitors.toml` previo.
        let outputs = vec![make_out("DP-1", true), make_out("eDP-1", true)];
        assert_eq!(
            super::select_hotplug_primary_index(&outputs, Some("eDP-1")),
            1
        );
        assert_eq!(super::select_hotplug_primary_index(&outputs, None), 0);
    }
}

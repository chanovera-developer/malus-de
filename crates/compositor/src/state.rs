use crate::recording::RecordedArea;
use crate::cpu_priority::FocusCpuPriority;
use malus_de_common::config::{AppSwitcherStyle, DockConfig};
use smithay::{
    backend::allocator::dmabuf::Dmabuf,
    backend::renderer::element::memory::MemoryRenderBuffer,
    delegate_compositor, delegate_data_control, delegate_data_device, delegate_dmabuf,
    delegate_fractional_scale, delegate_layer_shell, delegate_output, delegate_presentation,
    delegate_primary_selection, delegate_seat, delegate_session_lock, delegate_shm,
    delegate_viewporter, delegate_xdg_decoration, delegate_xdg_shell, delegate_xwayland_shell,
    desktop::{
        find_popup_root_surface, get_popup_toplevel_coords, layer_map_for_output, PopupGrab,
        PopupKeyboardGrab, PopupKind, PopupManager, Space,
    },
    input::{Seat, SeatHandler, SeatState},
    output::Output,
    reexports::{
        wayland_protocols::{
            ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1,
            xdg::shell::server::xdg_toplevel::{ResizeEdge, State as XdgState},
        },
        wayland_server::{
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::{
                wl_buffer::WlBuffer, wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface,
            },
            Client, Display, DisplayHandle, Resource,
        },
    },
    utils::{IsAlive, Logical, Point, Rectangle, Serial, Size, SERIAL_COUNTER},
    wayland::{
        buffer::BufferHandler,
        compositor::{CompositorClientState, CompositorHandler, CompositorState},
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        fractional_scale::{
            with_fractional_scale, FractionalScaleHandler, FractionalScaleManagerState,
        },
        output::{OutputHandler, OutputManagerState},
        seat::WaylandFocus,
        selection::{
            data_device::{
                set_data_device_focus, ClientDndGrabHandler, DataDeviceHandler, DataDeviceState,
                ServerDndGrabHandler,
            },
            primary_selection::{
                set_primary_focus, PrimarySelectionHandler, PrimarySelectionState,
            },
            wlr_data_control::{DataControlHandler, DataControlState},
            SelectionHandler,
        },
        session_lock::{LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker},
        shell::{
            wlr_layer::{Layer, LayerSurface, WlrLayerShellHandler, WlrLayerShellState},
            xdg::{PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState},
        },
        shm::{ShmHandler, ShmState},
        viewporter::ViewporterState,
    },
};
use std::collections::{HashMap, HashSet};
use std::os::unix::io::OwnedFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use malus_de_common::ipc::{AppSwitcherItem, IpcBroadcaster, IpcMessage};

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
    /// Contexto de seguridad si el cliente entró por el socket de un aislamiento (Flatpak):
    /// ver `client_trust` (ADR 0024, A2).
    pub security_context: Option<smithay::wayland::security_context::SecurityContext>,
    /// Cliente aislado detectado por sus credenciales al aceptar la conexión (Flatpak < 1.15.6,
    /// Snap o `bwrap` sin `wp_security_context_v1`, ADR 0024, M4).
    pub peer_sandboxed: bool,
    /// Binario `malus-de-*` fotografiado en el instante de `insert_client` para evitar carreras
    /// por reutilización de PID (ADR 0024, M4).
    pub peer_malus_component: Option<String>,
    /// Indica si la fotografía inicial de identidad ya se ejecutó sobre el socket del cliente.
    pub peer_inspected: bool,
}

/// Marcador en `SurfaceData::data_map` para evitar un error de protocolo falso (`InvalidSize`)
/// en Smithay 0.7.0 cuando GTK4/gtk4-layer-shell realiza `wl_surface.attach(null) + commit()`
/// inmediatamente después de destruir `zwlr_layer_surface_v1`.
struct LayerRoleDestroyedMarker(AtomicBool);

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, client_id: ClientId, reason: DisconnectReason) {
        if let DisconnectReason::ProtocolError(err) = reason {
            tracing::warn!(
                "⚠️ Cliente Wayland {:?} desconectado por error de protocolo: {}",
                client_id,
                err
            );
        }
    }
}

#[derive(Debug, Clone)]
pub struct GenieAnimation {
    pub window_id: u64,
    pub surface: WlSurface,
    pub window: smithay::desktop::Window,
    pub start_time: std::time::Instant,
    pub duration: std::time::Duration,
    pub is_minimizing: bool,
    pub waiting_for_dock_slot: bool,
    pub window_rect: Rectangle<i32, Logical>,
    pub dock_slot_rect: Rectangle<i32, Logical>,
    pub original_location: Point<i32, Logical>,
}

pub const SNAP_TRANSITION_DURATION: Duration = Duration::from_millis(220);
/// Cambio de tamaño de una hoja (Guardar compacto ↔ expandido).
pub const SHEET_RESIZE_DURATION: Duration = Duration::from_millis(280);
/// Al crecer, espera máxima al búfer grande de la aplicación antes de empezar a animar.
const SNAP_BUFFER_WAIT: Duration = Duration::from_millis(120);
/// Al encoger, margen tras la animación para que la aplicación entregue el búfer pequeño.
const SNAP_BUFFER_GRACE: Duration = Duration::from_millis(300);
/// Al encoger, avance de la animación en el que se pide el tamaño nuevo a la aplicación: con la
/// curva ease-out el rectángulo ya ha hecho el 99,7 % del recorrido. Antes, una aplicación rápida
/// encoge por delante del marco y deja ver el respaldo a su derecha y debajo.
const SNAP_RESTORE_CONFIGURE_AT: f64 = 0.85;

/// Lo lejos que puede caer un clic del centro del botón de cerrar y seguir siendo sobre él (px lógicos).
const CLOSE_CLICK_REACH: f64 = 12.0;
/// Lo mismo en una aplicación en la que ese centro es aproximado: solo si cae encima.
const CLOSE_CLICK_REACH_GUESSED: f64 = 7.0;

/// Forma de un popover con flecha superior (estilo Finder), en px lógicos.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupArrowShape {
    pub arrow_height: f64,
    pub radius: f64,
    /// Centro del pico (desde el borde izquierdo del cuerpo) y ancho de su base, si el cliente
    /// los ha anunciado (`PopupArrowCenter`): entonces la sombra sigue también al pico.
    pub tip: Option<(f64, f64)>,
    /// El cliente no pinta relleno ni filo: el cristal lo dibuja el compositor.
    pub glass: bool,
}

/// Muestras por tramo cúbico del contorno del pico que se manda al shader de sombras.
const ARROW_OUTLINE_SAMPLES: usize = 6;
/// Puntos del contorno del pico (`3 * muestras + 1`, de base a base pasando por la punta).
pub const ARROW_OUTLINE_POINTS: usize = 3 * ARROW_OUTLINE_SAMPLES + 1;
/// Contorno del pico en px físicos, relativo a la esquina superior izquierda del cuerpo (la
/// punta queda en `y < 0`). De tamaño fijo para que viaje por copia con el resto del popup.
pub type ArrowOutline = [[f32; 2]; ARROW_OUTLINE_POINTS];

impl PopupArrowShape {
    /// Contorno del pico para sombrearlo, con el mismo perfil y los mismos límites con que lo
    /// dibuja el cliente (`malus_de_common::popup_arrow`). `None` sin centro anunciado o si el
    /// pico no cabe en un cuerpo de `body_width` px físicos.
    pub fn shadow_outline(&self, body_width: i32, scale: f64) -> Option<ArrowOutline> {
        use malus_de_common::popup_arrow;
        let (center, base) = self.tip?;
        if scale <= 0.0 || body_width <= 0 {
            return None;
        }
        let width = body_width as f64 / scale;
        let half = popup_arrow::half_base(base, self.arrow_height, width, self.radius)?;
        let cx = popup_arrow::clamp_center(center, half, width, self.radius);
        let points = popup_arrow::outline(cx, half, self.arrow_height, ARROW_OUTLINE_SAMPLES);
        let mut outline = [[0.0; 2]; ARROW_OUTLINE_POINTS];
        for (dst, (x, y)) in outline.iter_mut().zip(points) {
            *dst = [(x * scale) as f32, (y * scale) as f32];
        }
        Some(outline)
    }
}

/// Cola de un globo del Dock tal como la anuncia (`IpcMessage::DockPopupTail`), en px lógicos.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockPopupTail {
    pub body_w: f64,
    pub body_h: f64,
    pub side: malus_de_common::popup_arrow::Side,
    /// Centro de la base, a lo largo del lado, desde la esquina superior izquierda del cuerpo.
    pub center: f64,
    pub half: f64,
    pub height: f64,
}

/// Colas del Dock que se recuerdan a la vez (menú, pila, etiqueta...): las más antiguas se olvidan.
const DOCK_POPUP_TAILS_MAX: usize = 16;
/// Globos del Dock de los que se recuerda qué son: uno por icono, menú y etiqueta.
const DOCK_POPUP_KINDS_MAX: usize = 256;
/// Diferencia de tamaño (px lógicos) entre el cuerpo que anuncia el Dock y el que deduce el
/// compositor (`dock_popover_blur_rect`, con medio píxel de redondeo en el margen inferior).
const DOCK_POPUP_TAIL_SIZE_TOLERANCE: f64 = 2.0;

impl DockPopupTail {
    /// Contorno de la cola para sombrearla en el cuerpo `body` (px físicos, el que deduce el
    /// compositor para este popup sin animar), relativo a su esquina superior izquierda.
    pub fn shadow_outline(&self, body: Rectangle<i32, smithay::utils::Physical>, scale: f64) -> Option<ArrowOutline> {
        if scale <= 0.0 {
            return None;
        }
        let size = (body.size.w as f64 / scale, body.size.h as f64 / scale);
        let points = malus_de_common::popup_arrow::outline_on_side(
            self.side,
            self.center,
            self.half,
            self.height,
            size,
            ARROW_OUTLINE_SAMPLES,
        );
        let mut outline = [[0.0; 2]; ARROW_OUTLINE_POINTS];
        for (dst, (x, y)) in outline.iter_mut().zip(points) {
            *dst = [(x * scale) as f32, (y * scale) as f32];
        }
        Some(outline)
    }

    fn fits(&self, body_w: f64, body_h: f64) -> bool {
        (self.body_w - body_w).abs() <= DOCK_POPUP_TAIL_SIZE_TOLERANCE
            && (self.body_h - body_h).abs() <= DOCK_POPUP_TAIL_SIZE_TOLERANCE
    }
}

/// Ventana de tiempo para casar un aviso `PopupArrow` con el popup que lo motivó (el aviso IPC y
/// la creación del popup por Wayland pueden llegar en cualquier orden).
const POPUP_ARROW_MATCH_WINDOW: Duration = Duration::from_millis(800);
/// Espera máxima de la forma de un menú de cristal a que aparezca su popup. Se casan por el número
/// de la superficie, así que puede ser larga; caduca porque Wayland reutiliza los números.
const GLASS_POPUP_MATCH_WINDOW: Duration = Duration::from_secs(5);
const PENDING_GLASS_POPUPS_MAX: usize = 32;
/// Margen para que una burbuja de carpeta del Dock cuya superficie GTK destruye y recrea al abrirse
/// siga contando como abierta (ver `dock_folder_popup_lost_at`).
const DOCK_FOLDER_POPUP_RECREATE_GRACE: Duration = Duration::from_millis(300);

/// Sin cambios de tamaño durante este tiempo, un diálogo que se redimensionaba solo ha terminado.
const TRANSIENT_RESIZE_GAP: Duration = Duration::from_millis(90);
/// Recién abierto, un diálogo aún ajusta su tamaño al contenido: se centra sin más.
const TRANSIENT_OPENING: Duration = Duration::from_millis(300);

/// Diálogo centrado en su ventana que cambia de tamaño por su cuenta, fotograma a fotograma (la
/// Configuración de Contactos al pasar de sección). Recentrarlo en cada paso movería los botones
/// que se acaban de pulsar: se queda con la esquina quieta y al terminar se desliza al centro.
/// Un cambio suelto, de un solo paso, se recentra al momento.
#[derive(Debug, Clone, Copy)]
pub struct TransientResize {
    opened: Instant,
    /// Último cambio de tamaño; `None` si aún no ha habido ninguno.
    last: Option<Instant>,
    /// Con la esquina quieta, a la espera de terminar.
    held: bool,
    /// Ya hay un temporizador que mira si ha terminado.
    watched: bool,
}

impl TransientResize {
    fn new(now: Instant) -> Self {
        Self { opened: now, last: None, held: false, watched: false }
    }

    /// Apunta un cambio de tamaño. Devuelve si la esquina se queda quieta. `gliding`: volvía ya al
    /// centro, así que el cambio continúa el de antes.
    fn resized(&mut self, now: Instant, gliding: bool) -> bool {
        let goes_on = self.last.is_some_and(|last| now.saturating_duration_since(last) < TRANSIENT_RESIZE_GAP);
        self.last = Some(now);
        self.held = (self.held || gliding || goes_on) && now.saturating_duration_since(self.opened) >= TRANSIENT_OPENING;
        self.held
    }

    /// Lo que falta para darlo por terminado.
    fn remaining(&self, now: Instant) -> Duration {
        self.last.map_or(Duration::ZERO, |last| TRANSIENT_RESIZE_GAP.saturating_sub(now.saturating_duration_since(last)))
    }
}

/// Sincronización de una `SnapTransition` con el búfer del cliente, para que el contenido cubra
/// siempre el rectángulo animado y el desenfoque no vaya a otro ritmo que la ventana. Guarda el
/// tamaño que tenía la ventana al empezar: el búfer nuevo ha llegado cuando cambia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapBufferSync {
    /// Sin espera: el búfer nuevo ya llegó, o el tamaño no cambia.
    Ready,
    /// Crece: la animación no arranca hasta que llega el búfer grande.
    BeforeStart(Size<i32, Logical>),
    /// Encoge: se recorta el búfer grande y el pequeño se pide cerca del final.
    BeforeEnd(Size<i32, Logical>),
}

/// Animación suave de interpolación geométrica para transiciones de maximizar, restaurar y Aero Snap
#[derive(Debug, Clone)]
pub struct SnapTransition {
    pub start_time: Instant,
    pub duration: Duration,
    pub start_loc: Point<i32, Logical>,
    pub start_size: Size<i32, Logical>,
    pub target_loc: Point<i32, Logical>,
    pub target_size: Size<i32, Logical>,
    /// Hoja que cambia de tamaño en su sitio: el búfer nuevo queda quieto en su posición final
    /// (`target_loc`) y lo que se anima es el rectángulo visible (recorte, esquinas y sombra),
    /// que crece o encoge alrededor del centro. Donde el rectángulo sobresale del búfer (al
    /// contraer) lo cubre el respaldo de transición.
    pub centered_reveal: bool,
    /// Espera pendiente del búfer del cliente (ver [`SnapBufferSync`]).
    pub buffer_sync: SnapBufferSync,
    /// La ventana encoge desde maximizada o anclada. El cliente sigue «maximizado» hasta casi el
    /// final, pero ya se dibuja como ventana flotante.
    pub restoring: bool,
    /// Se restaura mientras la arrastran: el recorrido entero va con el puntero (ver [`Self::carry_to`]).
    pub carried: bool,
}

impl SnapTransition {
    pub fn new(
        start_loc: Point<i32, Logical>,
        start_size: Size<i32, Logical>,
        target_loc: Point<i32, Logical>,
        target_size: Size<i32, Logical>,
        duration: Duration,
    ) -> Self {
        Self {
            start_time: Instant::now(),
            duration,
            start_loc,
            start_size: Size::from((start_size.w.max(1), start_size.h.max(1))),
            target_loc,
            target_size: Size::from((target_size.w.max(1), target_size.h.max(1))),
            centered_reveal: false,
            buffer_sync: SnapBufferSync::Ready,
            restoring: false,
            carried: false,
        }
    }

    /// Restaura una ventana que se empieza a arrastrar por `cursor`. Encoge alrededor de ese punto: cae en
    /// la misma parte de la barra de título durante todo el recorrido.
    pub fn carried_by(
        cursor: Point<f64, Logical>,
        from: Rectangle<i32, Logical>,
        size: Size<i32, Logical>,
    ) -> Self {
        let across = (cursor.x - f64::from(from.loc.x)) / f64::from(from.size.w.max(1));
        let x = cursor.x - across.clamp(0.0, 1.0) * f64::from(size.w);
        // La distancia al borde de arriba no cambia, salvo que la ventana ya no llegue hasta el puntero.
        let down = (cursor.y - f64::from(from.loc.y)).min(f64::from(size.h) - 10.0);
        let target = Point::from((x, cursor.y - down)).to_i32_round();
        Self { carried: true, ..Self::new(from.loc, from.size, target, size, SNAP_TRANSITION_DURATION) }
    }

    /// El puntero ha llevado la ventana hasta `loc`: el recorrido se desplaza con ella.
    pub fn carry_to(&mut self, loc: Point<i32, Logical>) {
        self.start_loc += loc - self.target_loc;
        self.target_loc = loc;
    }

    /// Acompasa la transición con el búfer del cliente, que ahora mide `client_size`.
    pub fn synced_with_client(mut self, client_size: Size<i32, Logical>) -> Self {
        if self.target_size.w > client_size.w || self.target_size.h > client_size.h {
            self.start_time += SNAP_BUFFER_WAIT;
            self.buffer_sync = SnapBufferSync::BeforeStart(client_size);
        } else if self.target_size != client_size {
            self.buffer_sync = SnapBufferSync::BeforeEnd(client_size);
            self.restoring = true;
        }
        self
    }

    /// El cliente ha confirmado un búfer de tamaño `size`: si es el que se esperaba, la animación
    /// arranca (al crecer) o puede terminar (al encoger).
    pub fn on_client_commit(&mut self, size: Size<i32, Logical>, now: Instant) {
        match self.buffer_sync {
            SnapBufferSync::BeforeStart(old) if size != old => {
                self.start_time = self.start_time.min(now);
                self.buffer_sync = SnapBufferSync::Ready;
            }
            SnapBufferSync::BeforeEnd(old) if size != old => {
                self.buffer_sync = SnapBufferSync::Ready;
            }
            _ => {}
        }
    }

    /// Indica si ya toca enviar al cliente el tamaño nuevo (al encoger se retrasa).
    pub fn configure_due(&self, now: Instant) -> bool {
        !matches!(self.buffer_sync, SnapBufferSync::BeforeEnd(_))
            || now.saturating_duration_since(self.start_time)
                >= self.duration.mul_f64(SNAP_RESTORE_CONFIGURE_AT)
    }

    /// Transición de una hoja entre dos tamaños (ver `centered_reveal`). Los rectángulos son
    /// los visibles (posición de la ventana + `geometry().loc`).
    pub fn sheet_resize(
        start_loc: Point<i32, Logical>,
        start_size: Size<i32, Logical>,
        target_loc: Point<i32, Logical>,
        target_size: Size<i32, Logical>,
    ) -> Self {
        Self {
            centered_reveal: true,
            ..Self::new(start_loc, start_size, target_loc, target_size, SHEET_RESIZE_DURATION)
        }
    }

    /// Tiempo recorrido, de 0 a 1. Con «Reducir movimiento» termina de inmediato.
    pub fn progress(&self, now: Instant) -> f64 {
        if is_reduced_motion() {
            return 1.0;
        }
        let elapsed = now.saturating_duration_since(self.start_time);
        (elapsed.as_secs_f64() / self.duration.as_secs_f64()).clamp(0.0, 1.0)
    }

    /// Rectángulo interpolado, con curva cúbica: despegue reactivo y frenado suave.
    pub fn exact_geometry(&self, now: Instant) -> Rectangle<f64, Logical> {
        let p = 1.0 - (1.0 - self.progress(now)).powi(3);
        let between = |from: i32, to: i32| f64::from(from) + f64::from(to - from) * p;
        Rectangle::new(
            (between(self.start_loc.x, self.target_loc.x), between(self.start_loc.y, self.target_loc.y)).into(),
            (between(self.start_size.w, self.target_size.w), between(self.start_size.h, self.target_size.h)).into(),
        )
    }

    /// [`Self::exact_geometry`], en píxeles enteros.
    pub fn current_geometry(&self, now: Instant) -> (Point<i32, Logical>, Size<i32, Logical>) {
        let rect = self.exact_geometry(now);
        let size: Size<i32, Logical> = rect.size.to_i32_round();
        (rect.loc.to_i32_round(), Size::from((size.w.max(1), size.h.max(1))))
    }

    /// Al encoger no termina hasta que llega el búfer pequeño (con un margen máximo): si no, el
    /// grande se vería un instante sin recortar.
    pub fn is_finished(&self, now: Instant) -> bool {
        let grace = match self.buffer_sync {
            SnapBufferSync::BeforeEnd(_) => SNAP_BUFFER_GRACE,
            _ => Duration::ZERO,
        };
        now.saturating_duration_since(self.start_time) >= self.duration + grace
    }

    /// Calcula la geometría física manteniendo estrictamente escala **1:1 estática** durante toda
    /// la transición (sin ampliar el buffer ni deformar los botones del semáforo CSD) junto con el
    /// rectángulo de recorte `surface_clip_rect` dentro del área animada de la ventana.
    pub fn render_geometry(
        &self,
        window_geo: Rectangle<i32, Logical>,
        output_origin: Point<i32, Logical>,
        output_scale: f64,
        now: Instant,
    ) -> (
        Point<i32, Logical>,
        Size<i32, Logical>,
        Point<i32, smithay::utils::Physical>,
        Option<Rectangle<i32, smithay::utils::Physical>>,
        Point<i32, smithay::utils::Physical>,
        Size<i32, smithay::utils::Physical>,
        Rectangle<i32, smithay::utils::Physical>,
    ) {
        let (effective_loc, effective_size) = self.current_geometry(now);
        if self.centered_reveal {
            let to_phys = |p: Point<i32, Logical>| -> Point<i32, smithay::utils::Physical> {
                Point::from((
                    ((p.x - output_origin.x) as f64 * output_scale).round() as i32,
                    ((p.y - output_origin.y) as f64 * output_scale).round() as i32,
                ))
            };
            // El búfer, quieto en su sitio final.
            let surface_rect = Rectangle::new(
                to_phys(self.target_loc),
                window_geo.size.to_physical_precise_round(output_scale),
            );
            let phys_loc = surface_rect.loc - window_geo.loc.to_physical_precise_round(output_scale);
            let win_screen_rect = Rectangle::new(
                to_phys(effective_loc),
                effective_size.to_physical_precise_round(output_scale),
            );
            let clip = win_screen_rect
                .intersection(surface_rect)
                .unwrap_or_else(|| Rectangle::new(win_screen_rect.loc, Size::from((0, 0))));
            return (
                effective_loc,
                effective_size,
                phys_loc,
                Some(clip),
                win_screen_rect.loc - phys_loc,
                win_screen_rect.size,
                win_screen_rect,
            );
        }
        let surface_origin_x = effective_loc.x - window_geo.loc.x;
        let surface_origin_y = effective_loc.y - window_geo.loc.y;
        let phys_loc = Point::from((
            ((surface_origin_x - output_origin.x) as f64 * output_scale).round() as i32,
            ((surface_origin_y - output_origin.y) as f64 * output_scale).round() as i32,
        ));
        let content_offset = window_geo.loc.to_physical_precise_round(output_scale);
        let content_size = effective_size.to_physical_precise_round(output_scale);
        let win_screen_rect = Rectangle::new(
            Point::from((
                ((effective_loc.x - output_origin.x) as f64 * output_scale).round() as i32,
                ((effective_loc.y - output_origin.y) as f64 * output_scale).round() as i32,
            )),
            content_size,
        );
        let surface_screen_rect = Rectangle::new(
            win_screen_rect.loc,
            window_geo.size.to_physical_precise_round(output_scale),
        );
        let surface_clip_rect = win_screen_rect
            .intersection(surface_screen_rect)
            .unwrap_or_else(|| Rectangle::new(win_screen_rect.loc, Size::from((0, 0))));
        (
            effective_loc,
            effective_size,
            phys_loc,
            Some(surface_clip_rect),
            content_offset,
            content_size,
            win_screen_rect,
        )
    }
}

/// Estado en memoria del selector de aplicaciones visual (⌘Tab / App Switcher HUD)
#[derive(Debug, Default)]
pub struct AppSwitcherState {
    pub is_active: bool,
    pub items: Vec<AppSwitcherItem>,
    pub selected_index: usize,
    pub deck: crate::app_switcher::AppSwitcherDeckState,
    pub bar: crate::app_switcher_bar::AppSwitcherBar,
    pub closed_dirty: bool,
}

#[derive(Debug, Clone)]
pub struct ThemeTransitionCapture {
    pub request_id: String,
    pub origin: Point<f64, Logical>,
    pub requested_at: Instant,
    pub captured_outputs: std::collections::HashSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SwipeGestureKind {
    #[default]
    Undecided,
    ExposeVertical,
    WorkspaceHorizontal,
}

#[derive(Debug, Clone, Default)]
pub struct SwipeGestureState {
    pub active: bool,
    pub fingers: u32,
    pub accum_x: f64,
    pub accum_y: f64,
    pub last_dx: f64,
    pub last_dy: f64,
    pub kind: SwipeGestureKind,
    pub was_open_at_start: bool,
    pub app_expose_gesture: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PinchGestureState {
    pub active: bool,
    pub fingers: u32,
    pub last_scale: f64,
    pub triggered: bool,
    /// El escritorio ya estaba a la vista al empezar: juntar los dedos devuelve las ventanas.
    pub desktop_was_shown: bool,
}

/// Detector y controlador de animación para *Agitar el puntero para encontrarlo*.
#[derive(Debug, Clone, Default)]
pub struct ShakeCursorState {
    samples: std::collections::VecDeque<(Instant, f64, f64)>,
    grow_started_at: Option<Instant>,
    grow_from_scale: f64,
    last_shake_at: Option<Instant>,
}

impl ShakeCursorState {
    const WINDOW: Duration = Duration::from_millis(420);
    const MIN_AXIS_SEGMENT: f64 = 14.0;
    const MIN_REVERSALS: u32 = 4;
    const MIN_TRAVEL: f64 = 260.0;
    const MAX_SCALE: f64 = 2.75;
    const GROW_DURATION: Duration = Duration::from_millis(120);
    const HOLD_DURATION: Duration = Duration::from_millis(650);
    const SHRINK_DURATION: Duration = Duration::from_millis(260);
    const MAX_SAMPLES: usize = 256;

    fn count_axis_reversals<I: Iterator<Item = f64>>(deltas: I) -> u32 {
        let mut confirmed_sign: i8 = 0;
        let mut segment_accum = 0.0_f64;
        let mut reversals = 0u32;
        for d in deltas {
            if d == 0.0 {
                continue;
            }
            let sign: i8 = if d > 0.0 { 1 } else { -1 };
            if confirmed_sign == 0 {
                if (segment_accum >= 0.0 && sign > 0) || (segment_accum <= 0.0 && sign < 0) {
                    segment_accum += d;
                } else {
                    segment_accum = d;
                }
                if segment_accum.abs() >= Self::MIN_AXIS_SEGMENT {
                    confirmed_sign = sign;
                    segment_accum = 0.0;
                }
            } else if sign == confirmed_sign {
                segment_accum = 0.0;
            } else {
                segment_accum += d;
                if segment_accum.abs() >= Self::MIN_AXIS_SEGMENT {
                    reversals += 1;
                    confirmed_sign = sign;
                    segment_accum = 0.0;
                }
            }
        }
        reversals
    }

    pub fn record_motion(&mut self, dx: f64, dy: f64, now: Instant, enabled: bool) -> bool {
        if !enabled {
            self.samples.clear();
            self.grow_started_at = None;
            self.last_shake_at = None;
            return false;
        }
        if dx.abs() < 0.01 && dy.abs() < 0.01 {
            return false;
        }

        self.samples.push_back((now, dx, dy));
        while let Some(&(ts, _, _)) = self.samples.front() {
            if now.saturating_duration_since(ts) > Self::WINDOW
                || self.samples.len() > Self::MAX_SAMPLES
            {
                self.samples.pop_front();
            } else {
                break;
            }
        }

        let rev_x = Self::count_axis_reversals(self.samples.iter().map(|s| s.1));
        let rev_y = Self::count_axis_reversals(self.samples.iter().map(|s| s.2));
        let total_travel: f64 = self.samples.iter().map(|s| s.1.hypot(s.2)).sum();

        if rev_x.max(rev_y) >= Self::MIN_REVERSALS && total_travel >= Self::MIN_TRAVEL {
            let current_scale = self.scale_at(now);
            let needs_new_grow = match self.last_shake_at {
                None => true,
                Some(prev) => {
                    now.saturating_duration_since(prev) > Self::HOLD_DURATION
                        && current_scale < Self::MAX_SCALE - 0.01
                }
            };
            if needs_new_grow {
                self.grow_from_scale = current_scale;
                self.grow_started_at = Some(now);
            }
            self.last_shake_at = Some(now);
            return true;
        }
        false
    }

    pub fn scale_at(&self, now: Instant) -> f64 {
        let Some(last_shake) = self.last_shake_at else {
            return 1.0;
        };
        let grow_start = self.grow_started_at.unwrap_or(last_shake);
        let grow_t = (now.saturating_duration_since(grow_start).as_secs_f64()
            / Self::GROW_DURATION.as_secs_f64())
        .clamp(0.0, 1.0);
        let grow_ease = 1.0 - (1.0 - grow_t).powi(3);
        let from_scale = self.grow_from_scale.max(1.0);
        let grown = from_scale + (Self::MAX_SCALE - from_scale) * grow_ease;

        let since_last = now.saturating_duration_since(last_shake);
        if since_last <= Self::HOLD_DURATION {
            return grown;
        }
        let shrink_elapsed = since_last.saturating_sub(Self::HOLD_DURATION);
        if shrink_elapsed >= Self::SHRINK_DURATION {
            return 1.0;
        }
        let t = (shrink_elapsed.as_secs_f64() / Self::SHRINK_DURATION.as_secs_f64())
            .clamp(0.0, 1.0);
        let shrink_ease = if t < 0.5 {
            4.0 * t * t * t
        } else {
            1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
        };
        1.0 + (grown - 1.0) * (1.0 - shrink_ease)
    }

    pub fn is_animating(&self, now: Instant) -> bool {
        let Some(last_shake) = self.last_shake_at else {
            return false;
        };
        now.saturating_duration_since(last_shake) < Self::HOLD_DURATION + Self::SHRINK_DURATION
    }

    pub fn prune_if_finished(&mut self, now: Instant) {
        if self.last_shake_at.is_some() && !self.is_animating(now) {
            self.grow_started_at = None;
            self.last_shake_at = None;
            self.grow_from_scale = 1.0;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlackHoleCloseReason {
    /// Botón cerrar SSD o atajo/acción del compositor (`Alt+F4`, `Super+W`, `Super+Q`, `Ctrl+W`, `Ctrl+Q`, Exposé).
    CompositorClose,
    /// Clic directo en la zona del botón cerrar de una ventana CSD.
    CsdCloseClick,
    /// Cancelación sin acción confirmada (botón «Cancelar» de un diálogo/modal o tecla `Escape`).
    CancelAction,
    /// Botón o tecla de acción/confirmación (Aceptar, Guardar, Abrir, Aplicar, etc.) que ejecuta
    /// una acción al cerrar el modal/ventana → omitir el efecto Hoyo Negro.
    ActionConfirmSuppress,
}

impl BlackHoleCloseReason {
    pub fn max_hint_age(self) -> Duration {
        match self {
            Self::CompositorClose => Duration::from_millis(2_500),
            Self::CsdCloseClick | Self::CancelAction => Duration::from_millis(1_500),
            Self::ActionConfirmSuppress => Duration::from_millis(1_200),
        }
    }
}

pub struct CachedDndIcon {
    pub buffer: MemoryRenderBuffer,
    pub rel_offset_logical: (f64, f64),
}

pub struct MalusState {
    pub display_handle: DisplayHandle,
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub xdg_decoration_state: smithay::wayland::shell::xdg::decoration::XdgDecorationState,
    /// `xdg-dialog-v1`: los clientes marcan sus diálogos como modales (ADR 0021, fase 4).
    pub xdg_dialog_state: smithay::wayland::shell::xdg::dialog::XdgDialogState,
    pub xwayland_shell_state: smithay::wayland::xwayland_shell::XWaylandShellState,
    pub xwayland_wms: HashMap<smithay::xwayland::xwm::XwmId, smithay::xwayland::X11Wm>,
    pub x11_display: Option<String>,
    pub layer_shell_state: WlrLayerShellState,
    pub session_lock_state: SessionLockManagerState,
    pub ext_session_locked: bool,
    pub ext_lock_handle: Option<ExtSessionLockV1>,
    pub ext_lock_client_pid: Option<i32>,
    pub ext_lock_surfaces: HashMap<String, LockSurface>,
    pub malus_lock_layers: Vec<(Output, smithay::desktop::LayerSurface)>,
    pub lockscreen_respawn_at: Option<Instant>,
    pub session_locked_flag: Arc<AtomicBool>,
    pub greeter_mode: bool,
    pub access_keys: crate::access_keys::AccessKeys,
    pub sticky_hud: crate::sticky_keys_hud::StickyKeysHud,
    pub zoom: crate::zoom::Zoom,
    /// Terminal virtual pedida con una tecla que ha pasado por [`crate::access_keys`].
    pub wanted_terminal: Option<i32>,
    pub fractional_scale_manager_state: FractionalScaleManagerState,
    pub viewporter_state: ViewporterState,
    /// `zxdg_foreign_v2`: el panel Abrir/Guardar importa la ventana de la app que lo pidió
    /// (handle del portal) y queda como su hijo exacto (ADR 0016, fase 4).
    pub xdg_foreign_state: smithay::wayland::xdg_foreign::XdgForeignState,
    pub presentation_state: smithay::wayland::presentation::PresentationState,
    pub shm_state: ShmState,
    pub dmabuf_state: DmabufState,
    pub dmabuf_global: Option<DmabufGlobal>,
    pub pending_dmabuf_imports: Vec<(Dmabuf, ImportNotifier)>,
    pub seat_state: SeatState<MalusState>,
    pub data_device_state: DataDeviceState,
    pub primary_selection_state: PrimarySelectionState,
    pub data_control_state: DataControlState,
    /// `wp_security_context_v1`: se anuncia cuando el backend da el bucle de eventos
    /// (`enable_security_context`), que es donde se atienden los sockets de cada aislamiento.
    pub security_context_state: Option<smithay::wayland::security_context::SecurityContextState>,
    pub loop_handle: Option<smithay::reexports::calloop::LoopHandle<'static, MalusState>>,
    pub output_manager_state: OutputManagerState,
    pub seat: Seat<MalusState>,
    pub focus_cpu_priority: FocusCpuPriority,
    pub space: Space<smithay::desktop::Window>,
    pub popups: PopupManager,
    pub active_popups: Vec<PopupSurface>,
    /// Grab explícito (`xdg_popup.grab`) activo de un popup de ventana de aplicación.
    pub popup_grab: Option<PopupGrab<MalusState>>,
    /// Serial con el que está instalado el grab de puntero del popup: el de `xdg_popup.grab` o el
    /// de la última pulsación dentro del popup (`rearm_popup_pointer_grab`).
    pub popup_pointer_serial: Option<Serial>,
    /// Activo mientras se reinstala el grab de puntero del popup, para que el grab saliente no
    /// suelte el de teclado (`grabs::RearmablePopupPointerGrab::unset`).
    pub popup_pointer_rearming: bool,
    /// Superficies layer-shell pertenecientes a `malus-top-bar` (cacheadas para consulta O(1) sin bloquear `LayerMap`).
    pub topbar_layer_surfaces: Vec<WlSurface>,
    /// Superficies layer-shell pertenecientes a `malus-dock` (cacheadas para consulta O(1)).
    pub dock_layer_surfaces: Vec<WlSurface>,
    /// Ventana regular que permanece visual y lógicamente activa mientras se interactúa con menús de la barra superior.
    pub topbar_preserved_window: Option<WlSurface>,
    /// Ventana regular que debe recuperar el foco de teclado al salir de la navegación por teclado del Dock o cerrar una pila.
    pub dock_preserved_window: Option<WlSurface>,
    /// Indica si el usuario enfocó explícitamente la barra del Dock por teclado (`Ctrl+F3`).
    pub dock_keyboard_focus_active: bool,
    /// Estado de remapeo dinámico `Super (⌘) -> Ctrl` para apps Linux en modo macOS.
    pub command_remap: crate::shortcuts::CommandRemapState,
    pub modifier_tap: Option<crate::mission_keys::ModifierTap>,
    pub shortcuts: crate::shortcut_actions::ShortcutState,
    pub key_remap: crate::key_remap::KeyRemap,
    pub colors: crate::color_management::Colors,
    pub capture: crate::pointer_capture::Capture,
    emoji_anchor: Option<(Instant, Point<i32, Logical>)>,
    pub text_inputs: crate::text_input::TextInputs,
    pub keyboard_light: crate::keyboard_light::KeyboardLight,
    /// Tono de las pantallas: Night Shift y su horario.
    pub tone: crate::display_color::Tone,
    pub room_light: crate::room_light::RoomLight,
    /// Texto por escribir en la ventana activa cuando recupere el foco (emojis).
    pub pending_text: Option<(String, Instant)>,
    pub window_restore_geometries: HashMap<WlSurface, (Point<i32, Logical>, Size<i32, Logical>)>,
    pub centered_transient_windows: HashMap<WlSurface, (Point<i32, Logical>, Size<i32, Logical>)>,
    /// Hojas y diálogos centrados que el usuario está redimensionando: al soltar el borde
    /// vuelven al centro de su ventana padre con un desplazamiento animado.
    pub recenter_after_resize: HashSet<WlSurface>,
    /// Diálogos centrados que cambian de tamaño ellos solos (ver [`TransientResize`]).
    pub transient_resizes: HashMap<WlSurface, TransientResize>,
    /// Hojas ancladas de otro proceso (paneles Abrir/Guardar de Branches) y la ventana que las
    /// pidió: la hoja se centra sobre ella y el render la oscurece mientras la hoja exista.
    pub sheet_parents: HashMap<WlSurface, WlSurface>,
    /// Pantallas de Tiempo en pantalla; la que tapa cada una está en `sheet_parents`.
    pub shields: HashMap<WlSurface, smithay::desktop::Window>,
    /// La última ventana que ha nacido y quién tenía el foco antes.
    pub focus_before_toplevel: Option<(WlSurface, Option<WlSurface>)>,
    /// Ventanas normales ya posicionadas en el centro del área útil tras su primer `commit` válido.
    pub initially_placed_windows: HashSet<WlSurface>,
    /// Ventanas a las que ya se les envió un `configure` de acotamiento para evitar bucles si exceden el escritorio.
    pub clamped_oversized_windows: HashSet<WlSurface>,
    pub minimized_windows: HashMap<WlSurface, (smithay::desktop::Window, Point<i32, Logical>)>,
    pub minimized_window_workspaces: HashMap<WlSurface, usize>,
    pub minimized_window_thumbnails: HashMap<u64, String>,
    pub window_ids: HashMap<WlSurface, u64>,
    pub next_window_id: u64,
    pub dock_slots: HashMap<u64, Rectangle<i32, Logical>>,
    pub active_animations: Vec<GenieAnimation>,
    pub close_button_hints: HashMap<WlSurface, (Point<f64, Logical>, Instant, BlackHoleCloseReason)>,
    /// Desplazamientos `(dx_desde_borde, dy_desde_arriba)` aprendidos por `(app_id, botones_derecha)`
    /// al cerrar ventanas CSD haciendo clic en su botón de cerrar.
    pub learned_close_button_offsets: HashMap<(String, bool), (f64, f64)>,
    pub renderer_context_id: Option<
        smithay::backend::renderer::ContextId<smithay::backend::renderer::gles::GlesTexture>,
    >,
    pub cached_close_snapshots:
        HashMap<WlSurface, (Vec<crate::black_hole::CachedSurfaceLayer>, Instant)>,
    pub pending_black_holes: Vec<crate::black_hole::PendingBlackHoleClose>,
    pub snap_transitions: HashMap<WlSurface, SnapTransition>,
    /// Con qué espacio se acopló cada ventana, para recolocarla si cambia.
    pub snap_placements: HashMap<WlSurface, crate::snap_refit::SnapPlacement>,
    pub snap_refit: crate::snap_refit::SnapRefit,
    /// Ventanas que encogen con el tamaño nuevo ya pendiente pero aún sin enviar al cliente
    /// (ver [`SnapBufferSync::BeforeEnd`]).
    pub deferred_snap_configures: Vec<ToplevelSurface>,
    /// Pegado pedido por el portapapeles (instante de la petición): se envía Ctrl+V cuando
    /// el foco de teclado vuelve a una ventana (al cerrarse el menú desde el que se pidió).
    pub pending_paste: Option<Instant>,
    /// Ventana del escritorio pedida al shell solo cuando hace falta.
    pub desktop_on_demand: crate::desktop_on_demand::DesktopOnDemand,
    /// Zoom de apertura/cierre de cada ventana de Quick Look (estilo macOS).
    pub quicklook_zooms: HashMap<WlSurface, crate::quicklook_zoom::QuickLookZoom>,
    /// Icono de origen anunciado por un cliente para la próxima ventana de Quick Look.
    pub pending_quicklook_open: Option<crate::quicklook_zoom::PendingQuickLookOpen>,
    /// Popovers con flecha superior (estilo Finder) y su forma.
    pub popup_arrow_shapes: HashMap<WlSurface, PopupArrowShape>,
    /// Primer instante en que se vio cada popup (para casarlo con un aviso `PopupArrow`).
    pub popup_first_seen: HashMap<WlSurface, Instant>,
    /// Popups que pidieron grab (menús). Los tooltips no lo piden, así que nunca reciben la forma
    /// con flecha aunque aparezcan justo antes del popover.
    pub popup_grab_requested: HashSet<WlSurface>,
    pub pending_popup_arrow: Option<(i32, PopupArrowShape, Instant)>,
    /// Formas de menús de cristal cuyo popup aún no ha llegado: proceso, número de su `wl_surface`,
    /// forma y hora del aviso.
    pub pending_glass_popups: Vec<(i32, u32, PopupArrowShape, Instant)>,
    /// Centro del pico llegado antes que la forma a la que pertenece (pid, centro, base).
    pub pending_popup_arrow_tip: Option<(i32, (f64, f64), Instant)>,
    /// Colas de los globos del Dock, la más reciente al final. Se emparejan con sus popups por
    /// el tamaño del cuerpo (ver [`DockPopupTail`]).
    pub dock_popup_tails: Vec<DockPopupTail>,
    /// Qué es cada globo del Dock, por proceso y número de `wl_surface` (`IpcMessage::DockPopupKind`).
    dock_popup_kinds: Vec<(i32, u32, malus_de_common::ipc::DockPopupKind)>,
    pub snap_preview: Option<Rectangle<i32, Logical>>,
    pub moving_window_surface: Option<WlSurface>,
    /// Última posición conocida del puntero; evita leer `PointerHandle::current_location()`
    /// desde callbacks ejecutados bajo el mutex interno de Smithay (`PointerGrab`).
    pub last_pointer_location: Option<Point<f64, Logical>>,
    pub socket_name: String,
    pub is_running: bool,
    pub ipc_broadcaster: IpcBroadcaster,
    pub app_switcher: AppSwitcherState,
    pub app_switcher_style: AppSwitcherStyle,
    pub cursor_status: smithay::input::pointer::CursorImageStatus,
    pub pending_displays_reload: bool,
    pub pending_brightness_reload: bool,
    pub pending_drm_hotplug: bool,
    pub saved_app_window_sizes: HashMap<String, Size<i32, Logical>>,
    pub saved_app_window_positions: HashMap<String, Point<i32, Logical>>,
    /// Punto de anclaje (posición del puntero al invocarla) para ventanas secundarias
    /// que deben abrirse junto al elemento que las originó, como "Obtener información".
    pub secondary_window_anchors: HashMap<WlSurface, Point<i32, Logical>>,
    pub toplevel_return_layer_focus: HashMap<WlSurface, crate::desktop_on_demand::DesktopFocus>,
    pub dock_blur_headroom: i32,
    pub dock_folder_popup_open: bool,
    pub dock_folder_popup_frameless: bool,
    pub dock_folder_popup_closing: Option<(Instant, Duration)>,
    /// Burbuja de carpeta abierta cuya superficie acaba de destruirse sin que el Dock avisara del
    /// cierre (momento y `frameless`). GTK a veces destruye y recrea el `xdg_popup` de la burbuja
    /// recién abierta (o cae el del tooltip antes de que llegue el de la burbuja): si en
    /// `DOCK_FOLDER_POPUP_RECREATE_GRACE` llega un popup nuevo del Dock, la burbuja sigue abierta
    /// y el clic fuera debe cerrarla con la animación inversa en lugar de descartarla de golpe.
    pub dock_folder_popup_lost_at: Option<(Instant, bool)>,
    pub pending_screenshot_requests:
        std::collections::VecDeque<crate::screenshot_session::PendingScreenCapture>,
    pub pending_window_screenshot_requests:
        std::collections::VecDeque<crate::screenshot_session::PendingWindowCapture>,
    pub pending_theme_transition_capture: Option<ThemeTransitionCapture>,
    pub theme_transition_snapshot_ready: bool,
    pub theme_transition_started_at: Option<Instant>,
    pub pending_workspace_switch: Option<crate::workspace_transition::PendingWorkspaceSwitch>,
    pub workspace_transition: Option<crate::workspace_transition::WorkspaceTransitionState>,
    pub canopy: crate::canopy_visual::CanopyState,
    pub dnd_icon: Option<WlSurface>,
    pub dnd_icon_offset: Point<i32, Logical>,
    pub dnd_drop_hold: Option<(WlSurface, Point<f64, Logical>, Instant)>,
    pub dnd_icon_cache: Option<CachedDndIcon>,
    pub dnd_icon_cache_dirty: bool,
    /// Cristal que va debajo del icono cuando se arrastra un control del Centro de Control.
    pub dnd_icon_glass: Option<malus_de_common::ipc::GlassRegion>,
    pub active_screen_recording: Option<crate::recording::ScreenRecordingSession>,
    pub cast: crate::screencast::Cast,
    pub spatial: crate::spatial::SpatialCompositorEngine,
    pub screenshot_ui: crate::screenshot_ui::ScreenshotUiState,
    pub snap_layouts: crate::snap_layouts::SnapLayoutsState,
    pub media_keys: crate::media_keys::MediaKeysState,
    pub ssd: crate::ssd::SsdManager,
    pub expose: crate::expose::ExposeState,
    pub workspaces: crate::workspaces::WorkspaceManager,
    pub workspace_revision: u64,
    pub wallpaper_revision: u64,
    pub frame_stats: crate::frame_stats::FrameRecorder,
    /// Reutilizar el cristal ya dibujado (`malus-de-ctl glass-cache`).
    pub glass_cache_enabled: bool,
    pub swipe_gesture: SwipeGestureState,
    pub pinch_gesture: PinchGestureState,
    pub shake_cursor: ShakeCursorState,
    pub surface_commit_counter: usize,
    /// Commits de superficies de cursor. Van aparte: con el cursor por hardware no obligan a
    /// redibujar la pantalla.
    pub cursor_commit_counter: usize,
    pub output_commit_counters: HashMap<String, usize>,
    pub auto_tiling_enabled: bool,
    pub dock_cfg: DockConfig,
    pub desktop_dock_cfg: malus_de_common::config::DesktopDockConfig,
    pub control_center_cfg: malus_de_common::config::ControlCenterConfig,
    pub control_center_glass_regions: Vec<malus_de_common::ipc::GlassRegion>,
    /// Tarjetas de la galería de «Editar controles».
    pub control_gallery_glass: crate::cc_glass::GalleryGlass,
    /// Animación de modal de «Editar controles» (`None` hasta que se dibuja) y si se está cerrando.
    pub control_gallery_zoom: Option<crate::quicklook_zoom::QuickLookZoom>,
    pub control_gallery_closing: bool,
    /// Las demás ventanas, ocultas mientras se ve.
    pub gallery_windows: crate::gallery_windows::GalleryWindows,
    /// Galería de widgets: cómo sube, baja y se aparta.
    pub widget_sheet: crate::widget_sheet::WidgetSheet,
    /// Se ha pedido abrirla.
    pub widget_gallery_wanted: bool,
    /// Presencia del modo «Editar controles»: atenúa toda la pantalla.
    pub control_center_editing: f32,
    /// Animación por capas del Centro de Control (`SetControlCenterReveal`): opacidad del telón,
    /// opacidad de las tarjetas de cristal y fuerza de su lente.
    pub control_center_reveal: (f32, f32, f32),
    /// Escala con la que se ve mientras entra o sale (`1` = su tamaño).
    pub control_center_zoom: f64,
    /// El compositor puede convertir en luz los textos vibrantes del Centro de Control: se anuncia
    /// a la barra superior para que solo entonces los pinte con el color clave.
    pub cc_glass_ready: bool,
    pub notification_center_glass_regions: Vec<malus_de_common::ipc::GlassRegion>,
    pub desktop_widgets: crate::desktop_widgets::DesktopWidgets,
    /// Cristal de los globos de notificación que no pintan su relleno.
    pub notification_banner_glass: Vec<malus_de_common::ipc::NotificationBannerGlass>,
    pub shelf: crate::shelf::ShelfState,
    pub onscreen_keyboard_glass: Option<malus_de_common::ipc::NotificationBannerGlass>,
    pub input_cfg: malus_de_common::config::InputConfig,
    pub trackpad: crate::trackpad::Trackpad,
    pub touch_mouse: crate::touch_mouse::TouchMouse,
    /// Avisos del kernel de que cambian los dedos sobre cada ratón táctil.
    touch_mouse_sources: HashMap<String, smithay::reexports::calloop::RegistrationToken>,
    /// Superficie que el zoom inteligente ha ampliado: el siguiente la devuelve a su tamaño.
    smart_zoomed: Option<WlSurface>,
    pub input_config_dirty: bool,
    pub show_desktop: crate::show_desktop::ShowDesktop,
    pub stage: crate::stage_manager::StageManager,
    pub jelly: crate::jelly::JellyWindows,
    pub hot_corner_hover: Option<(String, &'static str, Instant, bool)>,
    pub quick_note_peek: crate::quick_note_peek::QuickNotePeek,
    /// Última entrada del usuario, mensaje IPC o commit de un cliente. El bucle DRM sigue
    /// despertando a ritmo de fotograma durante un rato después, por los retardos cortos que
    /// se resuelven por sondeo (esquina activa, autoocultado del Dock, pegado pendiente).
    pub loop_last_activity: Instant,
    /// Atenuar, apagar las pantallas y bloquear sin entrada del usuario (M18).
    pub idle: crate::idle::IdleState,
    pub sleep: crate::sleep::SleepState,
    pub dock_auto_hide_edge_active: bool,
    /// Estado de ocultación automática enviado a cada Dock secundario (por conector).
    pub dock_auto_hide_secondary: HashMap<String, bool>,
    /// Docks secundarios por conector: su superficie y su geometría global. Se actualiza al
    /// mapear, recolocar y destruir sus capas, para consultarlo sin bloquear ningún `LayerMap`
    /// (se consulta desde el pase de render, que ya tiene bloqueado el de su pantalla).
    pub secondary_dock_cache: HashMap<String, (WlSurface, Rectangle<i32, Logical>)>,
}

pub fn guess_icon_name(app_id: &str, title: &str) -> String {
    let app = app_id.to_lowercase();
    let tit = title.to_lowercase();

    if is_malus_terminal_identifier(&app) {
        "dev.malus.Terminal".to_string()
    } else if app == "dev.malus.branches" || app == "malus-de-branches" {
        "dev.malus.Branches".to_string()
    } else if app == "dev.malus.clipboard" || app == "malus-de-clipboard" {
        "dev.malus.Clipboard".to_string()
    } else if app == "dev.malus.passwords" || app == "malus-de-passwords" {
        "dev.malus.Passwords".to_string()
    } else if app == "dev.malus.preview" || app == "malus-de-preview" {
        "dev.malus.Preview".to_string()
    } else if is_notes_app_identifier(&app) {
        "dev.malus.Notes".to_string()
    } else if app == "dev.malus.apps" {
        "dev.malus.Apps".to_string()
    } else if app == "dev.malus.store" || app == "malus-de-store" {
        "dev.malus.Store".to_string()
    } else if app == "dev.malus.settings" || app == "malus-de-settings" {
        "dev.malus.Settings".to_string()
    } else if app.contains("nautilus")
        || app.contains("archivos")
        || tit.contains("archivos")
        || tit.contains("carpetas")
    {
        "org.gnome.Nautilus".to_string()
    } else if app.contains("ptyxis") || app.contains("terminal") || tit.contains("terminal") {
        "org.gnome.Ptyxis".to_string()
    } else if app.contains("calculator")
        || app.contains("calculadora")
        || tit.contains("calculadora")
    {
        "org.gnome.Calculator".to_string()
    } else if app.contains("texteditor")
        || app.contains("text-editor")
        || app.contains("gedit")
        || tit.contains("editor")
    {
        "org.gnome.TextEditor".to_string()
    } else if app.contains("control-center")
        || app.contains("settings")
        || app.contains("configuración")
        || app.contains("configuracion")
    {
        "preferences-system".to_string()
    } else if app.contains("firefox") {
        "firefox".to_string()
    } else if app.contains("chrome") {
        "google-chrome".to_string()
    } else if !app.is_empty() {
        app_id.to_string()
    } else {
        "application-x-executable".to_string()
    }
}

#[derive(Debug, Default, Clone)]
struct X11SurfaceMetadata {
    app_id: Option<String>,
    title: Option<String>,
}

pub fn set_x11_surface_metadata(
    surface: &WlSurface,
    app_id: Option<String>,
    title: Option<String>,
) {
    smithay::wayland::compositor::with_states(surface, |states| {
        let meta = states
            .data_map
            .get_or_insert(|| std::sync::Mutex::new(X11SurfaceMetadata::default()));
        if let Ok(mut guard) = meta.lock() {
            guard.app_id = app_id;
            guard.title = title;
        }
    });
}

/// Marca `modal` de `xdg_dialog_v1.set_modal` (falsa si el cliente no usa el protocolo).
pub fn toplevel_is_modal(surface: &WlSurface) -> bool {
    smithay::wayland::compositor::with_states(surface, |states| {
        states
            .data_map
            .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>()
            .is_some_and(|m| m.lock().unwrap().modal)
    })
}

/// Si la ventana está a pantalla completa o se le acaba de pedir que lo esté.
fn is_or_will_be_fullscreen(window: &smithay::desktop::Window) -> bool {
    match window.toplevel() {
        Some(toplevel) => toplevel.with_pending_state(|state| state.states.contains(XdgState::Fullscreen)),
        None => window.x11_surface().is_some_and(|x| x.is_fullscreen()),
    }
}

pub fn toplevel_info(surface: &WlSurface) -> (Option<String>, Option<String>) {
    smithay::wayland::compositor::with_states(surface, |states| {
        if let Some(mutex) = states
            .data_map
            .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>()
        {
            let role = mutex.lock().unwrap();
            (role.app_id.clone(), role.title.clone())
        } else if let Some(mutex) = states
            .data_map
            .get::<std::sync::Mutex<X11SurfaceMetadata>>()
        {
            let meta = mutex.lock().unwrap();
            (meta.app_id.clone(), meta.title.clone())
        } else {
            (None, None)
        }
    })
}

fn matches_app_target(target_lower: &str, app_id: Option<&str>, title: Option<&str>) -> bool {
    if target_lower.is_empty() {
        return false;
    }

    let id_lower = app_id.map(str::to_lowercase);
    let title_lower = title.map(str::to_lowercase);

    if id_lower
        .as_deref()
        .is_some_and(|id| id.contains(target_lower))
        || title_lower
            .as_deref()
            .is_some_and(|t| t.contains(target_lower))
    {
        return true;
    }

    if let Some(ref id) = id_lower {
        if let Some(suffix) = target_lower.strip_prefix("malus-de-") {
            if id.contains(&format!("malus.{suffix}")) {
                return true;
            }
        }
        let compact = |s: &str| -> String {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect()
        };
        let compact_target = compact(target_lower);
        if !compact_target.is_empty() && compact(id).ends_with(&compact_target) {
            return true;
        }
    }

    false
}

pub const PRIMARY_SHELL_LAYER_NAMESPACES: &[&str] =
    &["malus-top-bar", "malus-dock"];

/// Barras de menús: la principal (`malus-top-bar`, siempre en la pantalla principal) y las de
/// las pantallas secundarias (`malus-top-bar-secondary`, cada una en la suya).
pub fn is_top_bar_namespace(namespace: &str) -> bool {
    matches!(namespace, "malus-top-bar" | "malus-top-bar-secondary")
}

/// Docks: el principal (`malus-dock`, siempre en la pantalla principal) y los de las pantallas
/// secundarias (`malus-dock-secondary`, cada uno en la suya).
pub fn is_dock_namespace(namespace: &str) -> bool {
    matches!(namespace, "malus-dock" | "malus-dock-secondary")
}

pub fn is_primary_shell_layer_namespace(namespace: &str) -> bool {
    PRIMARY_SHELL_LAYER_NAMESPACES.contains(&namespace)
}

fn is_root_window_surface(window: &smithay::desktop::Window, surface: &WlSurface) -> bool {
    window.wl_surface().as_deref() == Some(surface)
}

fn is_system_action_confirmation_surface(surface: &WlSurface) -> bool {
    let (app_id, title) = toplevel_info(surface);
    matches!(
        title.as_deref(),
        Some("Confirmación de acción del sistema" | "System Action Confirmation")
    ) || is_power_or_session_modal(app_id.as_deref(), title.as_deref())
        || is_alert_dialog(title.as_deref())
}

/// Normaliza el identificador de aplicación para consistencia en la persistencia
pub fn normalize_app_id(app_id: &str) -> String {
    let lower = app_id.to_lowercase();
    if lower.contains("firefox") || lower.contains("mozilla") {
        "firefox".to_string()
    } else if lower.contains("brave") {
        "brave".to_string()
    } else if lower.contains("nautilus") || lower.contains("archivos") {
        "org.gnome.nautilus".to_string()
    } else if lower.contains("malus.settings") || lower.contains("malus-de-settings") {
        "malus-settings".to_string()
    } else {
        lower
    }
}

/// Obtiene el identificador de aplicación normalizado a partir de una superficie
/// Calcula el tamaño máximo disponible para una ventana dentro del área útil del escritorio,
/// descontando la barra de título SSD cuando corresponda.
pub fn max_window_size_in_usable_zone(
    usable: Rectangle<i32, Logical>,
    ssd_top: i32,
) -> Size<i32, Logical> {
    Size::from((
        usable.size.w.max(1),
        (usable.size.h - ssd_top.max(0)).max(1),
    ))
}

/// Recorta un tamaño recordado o solicitado para que nunca exceda `max_bounds`.
/// No impone mínimos artificiales a ventanas pequeñas que quepan en el escritorio.
pub fn clamp_size_to_bounds(
    size: Size<i32, Logical>,
    max_bounds: Size<i32, Logical>,
) -> Size<i32, Logical> {
    Size::from((
        size.w.clamp(1, max_bounds.w.max(1)),
        size.h.clamp(1, max_bounds.h.max(1)),
    ))
}

/// Calcula la ubicación que centra una ventana dentro de `usable`, compensando `win_geo.loc`
/// (sombras CSD) y `ssd_top` (barra de título SSD por encima de `loc.y`).
pub fn centered_window_location(
    usable: Rectangle<i32, Logical>,
    win_geo: Rectangle<i32, Logical>,
    ssd_top: i32,
) -> Point<i32, Logical> {
    let ssd = ssd_top.max(0);
    let total_h = win_geo.size.h + ssd;
    let x = usable.loc.x + (usable.size.w - win_geo.size.w).max(0) / 2 - win_geo.loc.x;
    let y = usable.loc.y + (usable.size.h - total_h).max(0) / 2 + ssd - win_geo.loc.y;
    Point::from((x, y))
}

/// Sitio de una alerta de macOS: centrada a lo ancho, con un cuarto del espacio libre por encima.
fn alert_location(usable: Rectangle<i32, Logical>, size: Size<i32, Logical>) -> Point<i32, Logical> {
    Point::from((
        usable.loc.x + (usable.size.w - size.w) / 2,
        usable.loc.y + (usable.size.h - size.h).max(0) / 4,
    ))
}

/// Coloca una ventana secundaria junto a `anchor` (normalmente la posición del puntero
/// en el momento de invocarla), prefiriendo el lado derecho y evitando tapar el punto
/// de anclaje. La ventana se acota al área útil `usable`.
pub fn adjacent_window_location(
    usable: Rectangle<i32, Logical>,
    win_geo: Rectangle<i32, Logical>,
    ssd_top: i32,
    anchor: Point<i32, Logical>,
) -> Point<i32, Logical> {
    const GAP: i32 = 16;
    let ssd = ssd_top.max(0);

    // Preferir el lado derecho; si no cabe, colocar a la izquierda del anclaje.
    let mut vis_x = anchor.x + GAP;
    if vis_x + win_geo.size.w > usable.loc.x + usable.size.w {
        vis_x = anchor.x - GAP - win_geo.size.w;
    }
    let min_x = usable.loc.x;
    let max_x = (usable.loc.x + usable.size.w - win_geo.size.w).max(min_x);
    vis_x = vis_x.clamp(min_x, max_x);

    // Alinear la parte superior con el anclaje y acotar verticalmente.
    let min_y = usable.loc.y + ssd;
    let max_y = (usable.loc.y + usable.size.h - win_geo.size.h).max(min_y);
    let vis_y = anchor.y.clamp(min_y, max_y);

    Point::from((vis_x - win_geo.loc.x, vis_y - win_geo.loc.y))
}

/// Alarga por abajo la zona de un menú hasta el punto donde se abre. Con el clic junto al Dock, ese punto
/// queda fuera de la zona libre: el menú no cabría ni hacia arriba y se saldría de la pantalla.
pub fn popup_target_reaching_anchor(
    mut target: Rectangle<i32, Logical>,
    anchor: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    target.size.h = target.size.h.max(anchor.loc.y + anchor.size.h - target.loc.y);
    target
}

/// Convierte un rectángulo objetivo en coordenadas globales al espacio del padre
/// directo de un popup, descontando el origen del root y el desplazamiento acumulado
/// de los popups intermedios (necesario para submenús anidados).
pub fn popup_target_in_parent_space(
    target: Rectangle<i32, Logical>,
    root_origin: Point<i32, Logical>,
    popup_offset: Point<i32, Logical>,
) -> Rectangle<i32, Logical> {
    Rectangle::new(
        Point::from((
            target.loc.x - root_origin.x - popup_offset.x,
            target.loc.y - root_origin.y - popup_offset.y,
        )),
        target.size,
    )
}

/// Si existe una posición visible recordada (`saved_visible_loc = space_loc + win_geo.loc`),
/// la acota dentro del área útil `usable` (respetando la Top Bar y barra SSD); si es la primera vez
/// que se abre la aplicación (`None`), la centra en pantalla con `centered_window_location`.
pub fn clamped_or_centered_window_location(
    usable: Rectangle<i32, Logical>,
    win_geo: Rectangle<i32, Logical>,
    ssd_top: i32,
    saved_visible_loc: Option<Point<i32, Logical>>,
) -> Point<i32, Logical> {
    let Some(saved) = saved_visible_loc else {
        return centered_window_location(usable, win_geo, ssd_top);
    };
    let ssd = ssd_top.max(0);
    let min_x = usable.loc.x;
    let max_x = (usable.loc.x + usable.size.w - win_geo.size.w).max(min_x);
    let min_y = usable.loc.y + ssd;
    let max_y = (usable.loc.y + usable.size.h - win_geo.size.h).max(min_y);
    let vis_x = saved.x.clamp(min_x, max_x);
    let vis_y = saved.y.clamp(min_y, max_y);
    Point::from((vis_x - win_geo.loc.x, vis_y - win_geo.loc.y))
}

pub fn app_id_for_surface(surface: &WlSurface) -> Option<String> {
    let (app_id, title) = toplevel_info(surface);
    if let Some(id) = app_id {
        if !id.is_empty() {
            return Some(normalize_app_id(&id));
        }
    }
    if let Some(t) = title {
        if !t.is_empty() {
            return Some(normalize_app_id(&t));
        }
    }
    None
}

/// Identifica si una ventana pertenece a Firefox (para aplicar recorte squircle a subsuperficies
/// y redimensión del lado del servidor sin interferir con ventanas GTK o Electron).
pub fn is_firefox_window(window: &smithay::desktop::Window) -> bool {
    if let Some(surface) = window.wl_surface() {
        let (app_id, title) = toplevel_info(&surface);
        if let Some(ref id) = app_id {
            let lower = id.to_lowercase();
            if lower.contains("firefox") || lower.contains("mozilla") {
                return true;
            }
        }
        if let Some(ref title) = title {
            let lower = title.to_lowercase();
            if lower.contains("firefox") || lower.contains("mozilla") {
                return true;
            }
        }
    }
    if let Some(toplevel) = window.toplevel() {
        let (app_id, title) = toplevel_info(toplevel.wl_surface());
        if let Some(ref id) = app_id {
            let lower = id.to_lowercase();
            if lower.contains("firefox") || lower.contains("mozilla") {
                return true;
            }
        }
        if let Some(ref title) = title {
            let lower = title.to_lowercase();
            if lower.contains("firefox") || lower.contains("mozilla") {
                return true;
            }
        }
    }
    false
}

fn contains_isolated_token(text: &str, token: &str) -> bool {
    let token_lower = token.to_lowercase();
    for part in text.split(|c: char| !c.is_alphanumeric()) {
        if part.eq_ignore_ascii_case(&token_lower) {
            return true;
        }
    }
    false
}

/// Identifica si una cadena de texto corresponde a un navegador web conocido
pub fn is_browser_identifier(text: &str) -> bool {
    let lower = text.to_lowercase();

    // Excluir explícitamente aplicaciones esenciales de Malus DE y GNOME
    // para evitar cualquier falso positivo en sus identificadores.
    if lower.contains("nautilus")
        || lower.contains("malus")
        || lower.contains("settings")
        || lower.contains("ptyxis")
        || lower.contains("terminal")
        || lower.contains("texteditor")
        || lower.contains("text-editor")
        || lower.contains("gedit")
        || lower.contains("calculator")
        || lower.contains("systemmonitor")
        || lower.contains("system-monitor")
    {
        return false;
    }

    lower.contains("firefox")
        || lower.contains("mozilla")
        || lower.contains("chrome")
        || lower.contains("chromium")
        || lower.contains("brave")
        || lower.contains("vivaldi")
        || lower.contains("epiphany")
        || lower.contains("zen-browser")
        || lower.contains("zen_browser")
        || lower.contains("waterfox")
        || lower.contains("librewolf")
        || lower.contains("tor-browser")
        || lower.contains("torbrowser")
        || lower.contains("msedge")
        || lower.contains("microsoft-edge")
        || contains_isolated_token(&lower, "edge")
        || contains_isolated_token(&lower, "opera")
}

/// Identifica si una ventana pertenece a un navegador web (para excluir sus menús
/// contextuales del desenfoque y capas de fondo del compositor).
///
/// Solo evalúa `app_id` (identidad del proceso/aplicación) y nunca el título
/// de la ventana, ya que carpetas de archivos (ej. en Nautilus) o documentos
/// abiertos pueden contener palabras o nombres de navegadores sin serlo.
pub fn is_browser_window(window: &smithay::desktop::Window) -> bool {
    let check = |app_id: &Option<String>| -> bool {
        if let Some(ref id) = app_id {
            if is_browser_identifier(id) {
                return true;
            }
        }
        false
    };

    if let Some(surface) = window.wl_surface() {
        let (app_id, _) = toplevel_info(&surface);
        if check(&app_id) {
            return true;
        }
    }
    if let Some(toplevel) = window.toplevel() {
        let (app_id, _) = toplevel_info(toplevel.wl_surface());
        if check(&app_id) {
            return true;
        }
    }
    false
}

/// Panel Abrir/Guardar de Malus (`malus-de-branches --file-chooser`), que se presenta como
/// hoja anclada sobre la ventana de la app que lo pidió.
pub fn is_sheet_identifier(lower: &str) -> bool {
    lower.contains("branches.filechooser")
}

/// Panel Abrir/Guardar: la hoja anclada o el panel suelto (`--fc-standalone`).
pub fn is_file_chooser_identifier(lower: &str) -> bool {
    is_sheet_identifier(lower) || lower.contains("branches.panel")
}

/// Si la ventana `app_id` es de la app `app` (ambos en minúsculas): la misma, o una de sus ventanas
/// auxiliares (`dev.malus.Branches.Info`). Los paneles Abrir/Guardar son de Branches, pero los usa
/// otra app.
fn belongs_to_app(app_id: &str, app: &str) -> bool {
    app_id == app
        || (app_id.strip_prefix(app).is_some_and(|rest| rest.starts_with('.'))
            && !is_file_chooser_identifier(app_id))
}

/// La app de una ventana auxiliar de Malus: `dev.malus.branches.progress` es de
/// `dev.malus.branches`. El `app_id` va en minúsculas; los demás se devuelven tal cual.
fn main_app_id(app_id: &str) -> &str {
    if !app_id.starts_with("dev.malus.") || is_file_chooser_identifier(app_id) {
        return app_id;
    }
    app_id.match_indices('.').nth(2).map_or(app_id, |(end, _)| &app_id[..end])
}

/// `app_id` de los diálogos propios o del sistema que no declaran padre (portal, polkit,
/// `malus-de-dialogs`, compartir de Branches). Los mismos que `is_dialog_or_modal_window`.
fn is_modal_app_id(app_id: &str) -> bool {
    let lower = app_id.trim().to_ascii_lowercase();
    lower.contains("xdg-desktop-portal")
        || lower.contains("filechooser")
        || lower.contains("polkit")
        || lower.contains("malus.dialogs")
        || lower.contains("malus.branches.share")
}

/// Núcleo de `MalusState::is_modal_window` (ADR 0021, sección 2), sin depender de una ventana.
/// Los diálogos de apagar, reiniciar y cerrar sesión los abre la barra superior sin padre (es
/// una capa): se reconocen por título, como en `is_power_or_session_modal`. El de vaciar el basurero
/// lo abre también el Dock.
fn is_modal_props(has_parent: bool, x11_modal: bool, app_id: &str, title: &str) -> bool {
    has_parent
        || x11_modal
        || is_modal_app_id(app_id)
        || is_power_or_session_modal(Some(app_id), Some(title))
        || is_alert_dialog(Some(title))
}

/// Ventana que aparece con el zoom desde su centro (panel Abrir/Guardar y sus diálogos).
fn is_file_chooser_window(window: &smithay::desktop::Window) -> bool {
    window
        .wl_surface()
        .and_then(|s| app_id_for_surface(&s))
        .is_some_and(|id| is_file_chooser_identifier(&id.to_lowercase()))
}

/// Identifica si un `app_id` (en minúsculas) corresponde a una ventana flotante Quick Look
/// que requiere desenfoque completo en toda la tarjeta y no el recorte de barra lateral de Branches.
pub fn is_quicklook_identifier(lower: &str) -> bool {
    lower.contains("branches.quicklook")
        || lower.contains("screenshot-ui")
}

/// Identifica la app Vista Previa (`malus-de-preview`, ADR 0007): una app normal, salvo que cada
/// ventana toma el tamaño de su documento.
fn is_preview_app_identifier(lower: &str) -> bool {
    lower == "dev.malus.preview" || lower == "malus-de-preview"
}

/// Identifica la app Notas (`malus-de-notes`, ADR 0029).
fn is_notes_app_identifier(lower: &str) -> bool {
    lower == "dev.malus.notes" || lower == "malus-de-notes"
}

/// Identifica la app Contactos (`malus-de-contacts`): barra lateral de cristal esmerilado
/// ocultable igual que Notas y Vista Previa.
fn is_contacts_app_identifier(lower: &str) -> bool {
    lower == "dev.malus.contacts" || lower == "malus-de-contacts" || lower == "malus_de_contacts"
}

/// Identifica la app Terminal nativa de Malus DE (`malus-de-terminal`, ADR 0023),
/// que usa desenfoque GPU completo de ventana manteniendo persistencia de geometría.
pub fn is_malus_terminal_identifier(lower: &str) -> bool {
    lower == "dev.malus.terminal" || lower == "malus-de-terminal"
}

/// Identifica la ventana "Obtener información" de Branches lanzada como proceso
/// independiente (`branches --info`). Debe abrirse junto al elemento invocado.
pub fn is_get_info_identifier(lower: &str) -> bool {
    lower.contains("branches.info")
}

const EMOJI_APP_ID: &str = "dev.malus.emoji";

/// Determina si una aplicación debe persistir y restaurar su tamaño/posición en `window_sizes.json`.
/// Las ventanas de Quick Look y de Vista Previa se dimensionan dinámicamente según el archivo
/// previsualizado y siempre deben abrirse centradas con su tamaño natural. Las ventanas de
/// "Obtener información" también usan su tamaño natural y se colocan junto al elemento invocado.
pub fn should_persist_window_geometry(app_id: &str) -> bool {
    let lower = app_id.trim().to_ascii_lowercase();
    lower != EMOJI_APP_ID
        && !is_quicklook_identifier(&lower)
        && !is_preview_app_identifier(&lower)
        && !is_get_info_identifier(&lower)
}

/// Identifica si una ventana corresponde específicamente a Quick Look (zoom desde icono).
pub fn is_quicklook_window(window: &smithay::desktop::Window) -> bool {
    let check = |app_id: &Option<String>| -> bool {
        app_id
            .as_deref()
            .map(str::to_lowercase)
            .is_some_and(|lower| is_quicklook_identifier(&lower))
    };

    if let Some(surface) = window.wl_surface() {
        let (app_id, _) = toplevel_info(&surface);
        if check(&app_id) {
            return true;
        }
    }
    if let Some(toplevel) = window.toplevel() {
        let (app_id, _) = toplevel_info(toplevel.wl_surface());
        if check(&app_id) {
            return true;
        }
    }
    false
}

/// Aviso de confirmación de `malus-de-dialogs`, que lo abre cualquier app. Se reconoce por su título
/// (`dialogs.system_action_title`), ya en minúsculas.
fn is_confirmation_title(lower: &str) -> bool {
    lower == "confirmación de acción del sistema" || lower == "system action confirmation"
}

/// Avisos de `malus_de_dialogs::alert`, por su título (`dialogs.empty_trash_title` y
/// `dialogs.alert_title`).
fn is_alert_dialog(title: Option<&str>) -> bool {
    matches!(
        title,
        Some("Confirmación de vaciado del basurero" | "Empty Trash Confirmation" | "Aviso de Malus DE" | "Malus DE Alert")
    )
}

/// Ventanas de cristal enteras, sin barra lateral: Quick Look, la Terminal, los avisos de confirmación,
/// el de vaciar el basurero y los de apagar, reiniciar o cerrar sesión.
fn is_full_glass(app_id: Option<&str>, title: Option<&str>) -> bool {
    app_id.map(str::to_lowercase).is_some_and(|lower| {
        is_quicklook_identifier(&lower) || is_malus_terminal_identifier(&lower)
    }) || title.is_some_and(|t| is_confirmation_title(&t.trim().to_lowercase()))
        || is_alert_dialog(title)
        || is_power_or_session_modal(app_id, title)
}

/// Los que imitan la alerta de macOS, como el de vaciar el basurero: entra con rebote, se va de golpe y se
/// coloca más arriba del centro.
fn is_alert_window(window: &smithay::desktop::Window) -> bool {
    window.toplevel().is_some_and(|t| is_alert_dialog(toplevel_info(t.wl_surface()).1.as_deref()))
}

/// Identifica si una ventana es de cristal entera, sin barra lateral.
pub fn is_full_translucent_window(window: &smithay::desktop::Window) -> bool {
    let check = |surface: &WlSurface| {
        let (app_id, title) = toplevel_info(surface);
        is_full_glass(app_id.as_deref(), title.as_deref())
    };
    window.wl_surface().is_some_and(|s| check(&s))
        || window.toplevel().is_some_and(|t| check(t.wl_surface()))
}

/// Identifica si una ventana es de Malus Terminal.
pub fn is_terminal_window(window: &smithay::desktop::Window) -> bool {
    window
        .wl_surface()
        .and_then(|surface| toplevel_info(&surface).0)
        .is_some_and(|app_id| is_malus_terminal_identifier(&app_id.to_lowercase()))
}

/// La ventana de progreso de Branches (`app_id` en minúsculas): opaca, sin barra lateral, y se cierra
/// sola al terminar.
fn is_branches_progress_identifier(lower: &str) -> bool {
    lower == "dev.malus.branches.progress"
}

/// Ventanas de Branches con cristal en la barra lateral (`app_id` en minúsculas).
fn is_branches_glass_identifier(lower: &str) -> bool {
    (lower == "branches"
        || lower.contains("malus.branches")
        || lower.contains("malus-de-branches")
        || lower.contains("malus_de_branches"))
        && !is_branches_progress_identifier(lower)
}

/// Identifica si una ventana corresponde al explorador nativo Branches (`malus-de-branches`).
pub fn is_branches_window(window: &smithay::desktop::Window) -> bool {
    let check = |app_id: &Option<String>, title: &Option<String>| -> bool {
        if let Some(ref id) = app_id {
            let lower = id.to_lowercase();
            if is_quicklook_identifier(&lower) {
                return false;
            }
            if is_branches_glass_identifier(&lower) {
                return true;
            }
        }
        if let Some(ref title) = title {
            if title.trim().eq_ignore_ascii_case("branches") {
                return true;
            }
        }
        false
    };

    if let Some(surface) = window.wl_surface() {
        let (app_id, title) = toplevel_info(&surface);
        if check(&app_id, &title) {
            return true;
        }
    }
    if let Some(toplevel) = window.toplevel() {
        let (app_id, title) = toplevel_info(toplevel.wl_surface());
        if check(&app_id, &title) {
            return true;
        }
    }
    false
}

/// ¿Lo que la ventana declara opaco llega hasta su borde izquierdo? Entonces no tiene barra lateral
/// de cristal a la vista. `geo` es la geometría de la ventana dentro de su superficie.
fn opaque_reaches_left_edge(
    region: Option<&smithay::wayland::compositor::RegionAttributes>,
    geo: Rectangle<i32, Logical>,
) -> bool {
    region.is_some_and(|r| r.contains((geo.loc.x + 8, geo.loc.y + geo.size.h / 2)))
}

/// Vista Previa y Notas ocultan su barra lateral, y sus diálogos no la tienen: sin ella son ventanas
/// opacas, y no les toca ni el desenfoque ni el filo del cristal.
fn is_opaque_without_sidebar(
    window: &smithay::desktop::Window,
    surface: &WlSurface,
    app_id: Option<&str>,
) -> bool {
    if !app_id.map(str::to_lowercase).is_some_and(|id| {
        is_preview_app_identifier(&id)
            || is_notes_app_identifier(&id)
            || is_contacts_app_identifier(&id)
    }) {
        return false;
    }
    // Antes de `with_states`: `geometry` bloquea la misma superficie, y dentro se quedaría
    // esperándose a sí mismo con la sesión congelada.
    let geo = window.geometry();
    smithay::wayland::compositor::with_states(surface, |states| {
        let mut attrs = states
            .cached_state
            .get::<smithay::wayland::compositor::SurfaceAttributes>();
        opaque_reaches_left_edge(attrs.current().opaque_region.as_ref(), geo)
    })
}

/// Identifica si una ventana requiere desenfoque de fondo en GPU.
pub fn is_translucent_window(window: &smithay::desktop::Window) -> bool {
    let check = |app_id: &Option<String>, title: &Option<String>| -> bool {
        if let Some(ref id) = app_id {
            let lower = id.to_lowercase();
            if lower.contains("malus.settings")
                || lower.contains("malus-de-settings")
                || lower.contains("malus_de_settings")
                || lower.contains("malus.clipboard")
                || lower.contains("malus.passwords")
                || is_preview_app_identifier(&lower)
                || is_notes_app_identifier(&lower)
                || is_contacts_app_identifier(&lower)
                || lower.contains("malus.store")
                || is_branches_glass_identifier(&lower)
            {
                return true;
            }
        }
        if let Some(ref title) = title {
            let lower = title.trim().to_lowercase();
            if lower == "ajustes del sistema"
                || lower == "system settings"
                || lower == "branches"
            {
                return true;
            }
        }
        is_full_glass(app_id.as_deref(), title.as_deref())
    };

    if let Some(surface) = window.wl_surface() {
        let (app_id, title) = toplevel_info(&surface);
        if check(&app_id, &title) {
            return !is_opaque_without_sidebar(window, &surface, app_id.as_deref());
        }
    }
    if let Some(toplevel) = window.toplevel() {
        let (app_id, title) = toplevel_info(toplevel.wl_surface());
        if check(&app_id, &title) {
            return true;
        }
    }
    false
}

/// Clasificación consolidada de propiedades de renderizado de una ventana en una sola lectura
/// de `toplevel_info` (evita múltiples bloqueos de mutex y asignaciones `to_lowercase` por frame).
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowRenderFlags {
    pub is_firefox: bool,
    pub is_browser: bool,
    pub is_branches: bool,
    pub is_translucent: bool,
    pub is_full_translucent: bool,
    pub is_terminal: bool,
    pub popup_effects_enabled: bool,
    pub uses_ssd: bool,
}

impl WindowRenderFlags {
    pub fn from_window(window: &smithay::desktop::Window, main_surface: &WlSurface) -> Self {
        let (app_id, title) = toplevel_info(main_surface);
        let id_lower = app_id.as_deref().map(str::to_lowercase);
        let title_lower = title.as_deref().map(|t| t.trim().to_lowercase());

        let is_firefox = id_lower
            .as_deref()
            .is_some_and(|s| s.contains("firefox") || s.contains("mozilla"))
            || title_lower
                .as_deref()
                .is_some_and(|s| s.contains("firefox") || s.contains("mozilla"));

        let is_browser = app_id
            .as_deref()
            .is_some_and(is_browser_identifier);

        let is_terminal = id_lower.as_deref().is_some_and(is_malus_terminal_identifier);
        let is_full_translucent = is_full_glass(app_id.as_deref(), title.as_deref());

        let is_branches = !is_full_translucent
            && (id_lower.as_deref().is_some_and(is_branches_glass_identifier) || title_lower.as_deref().is_some_and(|lower| lower == "branches"));

        let is_translucent = (is_branches
            || is_full_translucent
            || id_lower.as_deref().is_some_and(|lower| {
                lower.contains("malus.settings")
                    || lower.contains("malus-de-settings")
                    || lower.contains("malus_de_settings")
                    || lower.contains("malus.clipboard")
                    || lower.contains("malus.passwords")
                    || is_preview_app_identifier(lower)
                    || is_notes_app_identifier(lower)
                    || is_contacts_app_identifier(lower)
                    || lower.contains("malus.store")
            })
            || title_lower.as_deref().is_some_and(|lower| {
                lower == "ajustes del sistema" || lower == "system settings"
            }))
            && !is_opaque_without_sidebar(window, main_surface, app_id.as_deref());

        let popup_effects_enabled = !is_browser
            && app_id.as_deref().map_or(true, |id| {
                !id.contains("org.malus_de.dock")
                    && !id.contains("malus-de-dock")
                    && !id.contains("org.malus_de.shell")
                    && !id.contains("malus-de-shell")
            });

        let uses_ssd = window_uses_ssd(window);

        Self {
            is_firefox,
            is_browser,
            is_branches,
            is_translucent,
            is_full_translucent,
            is_terminal,
            popup_effects_enabled,
            uses_ssd,
        }
    }
}

fn parse_color_scheme(settings: &str) -> Option<bool> {
    let mut in_interface_section = false;
    for line in settings.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            in_interface_section = line == "[org/gnome/desktop/interface]";
        } else if in_interface_section {
            if let Some(value) = line.strip_prefix("color-scheme=") {
                let value = value.trim().trim_matches(['\'', '\"']);
                return match value {
                    "prefer-dark" => Some(true),
                    "prefer-light" => Some(false),
                    _ => None,
                };
            }
        }
    }
    None
}

fn settings_keyfile_path() -> Option<PathBuf> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config_home.join("glib-2.0/settings/keyfile"))
}

fn read_system_dark_mode(settings_path: &std::path::Path) -> Option<bool> {
    match std::fs::read_to_string(settings_path) {
        Ok(settings) => parse_color_scheme(&settings),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            tracing::warn!(
                "No se pudo leer el tema GTK en {:?}: {error}",
                settings_path
            );
            None
        }
    }
}

/// `reduced-motion='reduce'` en `[org/gnome/desktop/a11y/interface]` del keyfile de GSettings.
fn parse_reduced_motion(settings: &str) -> bool {
    let mut in_section = false;
    for line in settings.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line == "[org/gnome/desktop/a11y/interface]";
        } else if in_section {
            if let Some(value) = line.strip_prefix("reduced-motion=") {
                return value.trim().trim_matches(['\'', '\"']) == "reduce";
            }
        }
    }
    false
}

/// «Reducir movimiento» (Ajustes > Accesibilidad > Movimiento): las animaciones de modales pasan a
/// ser solo fundido (ADR 0021). Se relee el keyfile como mucho cada 500 ms y solo si cambió.
pub fn is_reduced_motion() -> bool {
    if crate::idle::reduce_motion_for_power() { return true; }
    static CACHE: OnceLock<Mutex<Option<(Instant, Option<std::time::SystemTime>, bool)>>> =
        OnceLock::new();
    let mut cached = CACHE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if cached.as_ref().is_some_and(|(at, _, _)| at.elapsed() < Duration::from_millis(500)) {
        return cached.as_ref().is_some_and(|(_, _, v)| *v);
    }
    let path = settings_keyfile_path();
    let mtime = path.as_ref().and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok());
    let value = match cached.as_ref() {
        Some((_, prev, v)) if *prev == mtime => *v,
        _ => path
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .is_some_and(|text| parse_reduced_motion(&text)),
    };
    *cached = Some((Instant::now(), mtime, value));
    value
}

/// Indica si el esquema de color GTK activo en la sesión es oscuro (`prefer-dark`).
pub fn is_dark_color_scheme() -> bool {
    static THEME_CACHE: OnceLock<Mutex<Option<(Instant, Option<std::time::SystemTime>, bool)>>> =
        OnceLock::new();
    let cache = THEME_CACHE.get_or_init(|| Mutex::new(None));
    let mut cached_theme = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let should_refresh = cached_theme
        .as_ref()
        .is_none_or(|(last_refresh, _, _)| last_refresh.elapsed() >= Duration::from_millis(500));
    if should_refresh {
        let keyfile_path = settings_keyfile_path();
        let current_mtime = keyfile_path
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok());
        let prev_mtime = cached_theme.as_ref().and_then(|(_, mtime, _)| *mtime);
        let is_dark = if cached_theme.is_none() || current_mtime != prev_mtime {
            keyfile_path
                .as_deref()
                .and_then(read_system_dark_mode)
                .or_else(|| cached_theme.as_ref().map(|(_, _, is_dark)| *is_dark))
                .unwrap_or(false)
        } else {
            cached_theme
                .as_ref()
                .map(|(_, _, is_dark)| *is_dark)
                .unwrap_or(false)
        };
        *cached_theme = Some((Instant::now(), current_mtime, is_dark));
    }

    cached_theme
        .as_ref()
        .is_some_and(|(_, _, is_dark)| *is_dark)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapMode {
    LeftHalf,
    RightHalf,
    LeftTwoThirds,
    RightOneThird,
    LeftThird,
    CenterThird,
    RightThird,
    TopLeftQuarter,
    TopRightQuarter,
    BottomLeftQuarter,
    BottomRightQuarter,
    TopHalf,
    BottomHalf,
    LeftQuarter,
    CenterHalf,
    RightQuarter,
    Maximize,
    CenterRestore,
}

/// Devuelve `true` si la ventana tiene actualmente algún estado XDG de maximizado o anclaje (tile).
pub fn is_window_snapped(window: &smithay::desktop::Window) -> bool {
    if window.toplevel().is_some_and(|t| {
        let cur = &t.current_state().states;
        let cur_snapped = cur.contains(XdgState::Maximized)
            || cur.contains(XdgState::TiledLeft)
            || cur.contains(XdgState::TiledRight)
            || cur.contains(XdgState::TiledTop)
            || cur.contains(XdgState::TiledBottom)
            || cur.contains(XdgState::Fullscreen);
        let pend_snapped = t.with_pending_state(|p| {
            p.states.contains(XdgState::Maximized)
                || p.states.contains(XdgState::TiledLeft)
                || p.states.contains(XdgState::TiledRight)
                || p.states.contains(XdgState::TiledTop)
                || p.states.contains(XdgState::TiledBottom)
                || p.states.contains(XdgState::Fullscreen)
        });
        cur_snapped || pend_snapped
    }) {
        return true;
    }
    window
        .x11_surface()
        .is_some_and(|x| x.is_maximized() || x.is_fullscreen())
}

/// Limpia todos los estados XDG de maximizado y anclaje en mosaico.
pub fn unset_snap_states(top_state: &mut smithay::wayland::shell::xdg::ToplevelState) {
    top_state.states.unset(XdgState::Maximized);
    top_state.states.unset(XdgState::TiledLeft);
    top_state.states.unset(XdgState::TiledRight);
    top_state.states.unset(XdgState::TiledTop);
    top_state.states.unset(XdgState::TiledBottom);
}

#[inline]
fn split_interval(start: i32, total: i32, num_start: i32, num_end: i32, den: i32) -> (i32, i32) {
    let p0 = start + (total * num_start) / den;
    let p1 = start + (total * num_end) / den;
    (p0, (p1 - p0).max(100))
}

/// Calcula ubicación destino, tamaño cliente y estados XDG para cualquier sección de Snap Layouts.
pub fn snap_target_geometry(
    mode: SnapMode,
    usable_zone: Rectangle<i32, Logical>,
    ssd_top: i32,
) -> (
    Point<i32, Logical>,
    Option<Size<i32, Logical>>,
    Vec<XdgState>,
) {
    let ux = usable_zone.loc.x;
    let uy = usable_zone.loc.y;
    let uw = usable_zone.size.w;
    let uh = usable_zone.size.h;
    let full_y = uy + ssd_top;
    let full_h = (uh - ssd_top).max(100);

    let (top_y, top_visual_h) = split_interval(uy, uh, 0, 1, 2);
    let top_row_y = top_y + ssd_top;
    let top_row_h = (top_visual_h - ssd_top).max(100);

    let (bot_y, bot_visual_h) = split_interval(uy, uh, 1, 2, 2);
    let bot_row_y = bot_y + ssd_top;
    let bot_row_h = (bot_visual_h - ssd_top).max(100);

    match mode {
        SnapMode::LeftHalf => {
            let (x, w) = split_interval(ux, uw, 0, 1, 2);
            (
                Point::from((x, full_y)),
                Some(Size::from((w, full_h))),
                vec![XdgState::TiledLeft],
            )
        }
        SnapMode::RightHalf => {
            let (x, w) = split_interval(ux, uw, 1, 2, 2);
            (
                Point::from((x, full_y)),
                Some(Size::from((w, full_h))),
                vec![XdgState::TiledRight],
            )
        }
        SnapMode::LeftTwoThirds => {
            let (x, w) = split_interval(ux, uw, 0, 2, 3);
            (
                Point::from((x, full_y)),
                Some(Size::from((w, full_h))),
                vec![XdgState::TiledLeft],
            )
        }
        SnapMode::RightOneThird => {
            let (x, w) = split_interval(ux, uw, 2, 3, 3);
            (
                Point::from((x, full_y)),
                Some(Size::from((w, full_h))),
                vec![XdgState::TiledRight],
            )
        }
        SnapMode::LeftThird => {
            let (x, w) = split_interval(ux, uw, 0, 1, 3);
            (
                Point::from((x, full_y)),
                Some(Size::from((w, full_h))),
                vec![XdgState::TiledLeft],
            )
        }
        SnapMode::CenterThird => {
            let (x, w) = split_interval(ux, uw, 1, 2, 3);
            (
                Point::from((x, full_y)),
                Some(Size::from((w, full_h))),
                vec![XdgState::TiledTop, XdgState::TiledBottom],
            )
        }
        SnapMode::RightThird => {
            let (x, w) = split_interval(ux, uw, 2, 3, 3);
            (
                Point::from((x, full_y)),
                Some(Size::from((w, full_h))),
                vec![XdgState::TiledRight],
            )
        }
        SnapMode::TopLeftQuarter => {
            let (x, w) = split_interval(ux, uw, 0, 1, 2);
            (
                Point::from((x, top_row_y)),
                Some(Size::from((w, top_row_h))),
                vec![XdgState::TiledLeft, XdgState::TiledTop],
            )
        }
        SnapMode::TopRightQuarter => {
            let (x, w) = split_interval(ux, uw, 1, 2, 2);
            (
                Point::from((x, top_row_y)),
                Some(Size::from((w, top_row_h))),
                vec![XdgState::TiledRight, XdgState::TiledTop],
            )
        }
        SnapMode::BottomLeftQuarter => {
            let (x, w) = split_interval(ux, uw, 0, 1, 2);
            (
                Point::from((x, bot_row_y)),
                Some(Size::from((w, bot_row_h))),
                vec![XdgState::TiledLeft, XdgState::TiledBottom],
            )
        }
        SnapMode::BottomRightQuarter => {
            let (x, w) = split_interval(ux, uw, 1, 2, 2);
            (
                Point::from((x, bot_row_y)),
                Some(Size::from((w, bot_row_h))),
                vec![XdgState::TiledRight, XdgState::TiledBottom],
            )
        }
        SnapMode::TopHalf => (
            Point::from((ux, top_row_y)),
            Some(Size::from((uw, top_row_h))),
            vec![XdgState::TiledTop],
        ),
        SnapMode::BottomHalf => (
            Point::from((ux, bot_row_y)),
            Some(Size::from((uw, bot_row_h))),
            vec![XdgState::TiledBottom],
        ),
        SnapMode::LeftQuarter => {
            let (x, w) = split_interval(ux, uw, 0, 1, 4);
            (
                Point::from((x, full_y)),
                Some(Size::from((w, full_h))),
                vec![XdgState::TiledLeft],
            )
        }
        SnapMode::CenterHalf => {
            let (x, w) = split_interval(ux, uw, 1, 3, 4);
            (
                Point::from((x, full_y)),
                Some(Size::from((w, full_h))),
                vec![XdgState::TiledTop, XdgState::TiledBottom],
            )
        }
        SnapMode::RightQuarter => {
            let (x, w) = split_interval(ux, uw, 3, 4, 4);
            (
                Point::from((x, full_y)),
                Some(Size::from((w, full_h))),
                vec![XdgState::TiledRight],
            )
        }
        SnapMode::Maximize => (
            Point::from((ux, full_y)),
            Some(Size::from((uw, full_h))),
            vec![XdgState::Maximized],
        ),
        SnapMode::CenterRestore => (Point::from((ux + 80, uy + 80 + ssd_top)), None, vec![]),
    }
}

/// A qué sitio va cada ventana, de la activa hacia atrás, en las órdenes del menú Ventana.
/// `None`: no es de repartir (centrar).
pub fn snap_modes_for_place(place: malus_de_common::ipc::WindowPlace) -> Option<&'static [SnapMode]> {
    use malus_de_common::ipc::WindowPlace as P;
    use SnapMode::*;
    Some(match place {
        P::Left => &[LeftHalf],
        P::Right => &[RightHalf],
        P::Top => &[TopHalf],
        P::Bottom => &[BottomHalf],
        P::TopLeft => &[TopLeftQuarter],
        P::TopRight => &[TopRightQuarter],
        P::BottomLeft => &[BottomLeftQuarter],
        P::BottomRight => &[BottomRightQuarter],
        P::Fill => &[Maximize],
        P::Restore => &[CenterRestore],
        P::LeftAndRight => &[LeftHalf, RightHalf],
        P::RightAndLeft => &[RightHalf, LeftHalf],
        P::TopAndBottom => &[TopHalf, BottomHalf],
        P::BottomAndTop => &[BottomHalf, TopHalf],
        P::LeftAndQuarters => &[LeftHalf, TopRightQuarter, BottomRightQuarter],
        P::Quarters => &[TopLeftQuarter, TopRightQuarter, BottomLeftQuarter, BottomRightQuarter],
        P::Center => return None,
    })
}

/// Esquina con la que una ventana de `size` queda centrada en la zona útil, sin salirse por
/// arriba ni por la izquierda. `ssd_top` es el alto de la barra que le pone el compositor.
fn centered_location(usable: Rectangle<i32, Logical>, size: Size<i32, Logical>, ssd_top: i32) -> Point<i32, Logical> {
    let x = usable.loc.x + ((usable.size.w - size.w) / 2).max(0);
    let y = usable.loc.y + ((usable.size.h - size.h - ssd_top) / 2).max(0) + ssd_top;
    (x, y).into()
}

impl MalusState {
    /// Coloca la ventana activa —y las que tiene detrás en su pantalla, si la orden es de
    /// varias— donde pide el menú Ventana de una app.
    pub fn place_active_window(&mut self, place: malus_de_common::ipc::WindowPlace) {
        let Some(active) = self.get_active_window() else { return };
        // En pantalla completa no hay nada que colocar, ni las hojas y diálogos se reparten.
        if !is_window_tileable(self, &active) {
            return;
        }
        // Sin acoplar no hay tamaño anterior al que volver (X11 no dice si lo está).
        let saved = active.wl_surface().is_some_and(|s| self.window_restore_geometries.contains_key(s.as_ref()));
        let snapped = is_window_snapped(&active) || active.x11_surface().is_some();
        if place == malus_de_common::ipc::WindowPlace::Restore && !(saved && snapped) {
            return;
        }
        let Some(output) = self.origin_output_for_window(&active) else { return };
        let usable = self.usable_zone_for_output(&output);
        let Some(modes) = snap_modes_for_place(place) else {
            self.center_window(&active, usable);
            return;
        };
        // `elements` va de la de más atrás a la de más adelante.
        let behind: Vec<smithay::desktop::Window> = self
            .space
            .elements()
            .rev()
            .filter(|w| **w != active && is_window_tileable(self, w))
            .filter(|w| self.origin_output_for_window(w).as_ref() == Some(&output))
            .take(modes.len() - 1)
            .cloned()
            .collect();
        let windows: Vec<_> = std::iter::once(active).chain(behind).collect();
        // La activa, la última: `snap_window` levanta la que coloca.
        for (window, mode) in windows.iter().zip(modes).rev() {
            snap_window(self, window, *mode, usable);
        }
        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
    }

    /// Lleva la ventana al centro con el tamaño que tiene; si estaba acoplada, con el de antes.
    fn center_window(&mut self, window: &smithay::desktop::Window, usable: Rectangle<i32, Logical>) {
        let Some(surface) = window.wl_surface().map(|s| s.into_owned()) else { return };
        let saved = self.window_restore_geometries.get(&surface).copied();
        let size = saved.filter(|_| is_window_snapped(window)).map_or(window.geometry().size, |(_, size)| size);
        let ssd_top = if window_uses_ssd(window) { crate::ssd::SSD_TITLEBAR_HEIGHT } else { 0 };
        let target = centered_location(usable, size, ssd_top);
        self.window_restore_geometries.insert(surface.clone(), (target, size));
        snap_window(self, window, SnapMode::CenterRestore, usable);
        // «Regresar al tamaño anterior» sigue llevando a donde estaba antes de acoplarla.
        match saved {
            Some(saved) => self.window_restore_geometries.insert(surface, saved),
            None => self.window_restore_geometries.remove(&surface),
        };
        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
    }

    pub fn spawn_lockscreen_process(&self) {
        let lock_executable = std::env::current_exe()
            .ok()
            .and_then(|path| {
                path.parent()
                    .map(|parent| parent.join("malus-de-session-lock"))
            })
            .filter(|path| path.is_file())
            .unwrap_or_else(|| std::path::PathBuf::from("malus-de-session-lock"));
        let result = std::process::Command::new(lock_executable)
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env("GDK_BACKEND", "wayland")
            .spawn();
        if let Err(error) = result {
            tracing::error!("No se pudo iniciar malus-de-session-lock: {error}");
        }
    }

    pub fn lock_session_with_reason(&self, reason: &str) {
        if self.is_session_locked() {
            return;
        }
        tracing::info!("🔒 Solicitando bloqueo de sesión (origen={reason})");
        self.spawn_lockscreen_process();
    }

    /// Bloquea sin esperar al programa de bloqueo: el escritorio se oculta ya, y si el programa no
    /// llega a arrancar, `check_session_lock_liveness` lo relanza sobre una pantalla en negro.
    pub fn lock_before_sleep(&mut self) {
        if self.is_session_locked() {
            return;
        }
        tracing::info!("🔒 Solicitando bloqueo de sesión (origen=sleep)");
        self.hide_desktop_for_lock();
        // Margen para que arranque antes de darlo por perdido.
        self.lockscreen_respawn_at = Some(Instant::now() + Duration::from_secs(2));
        self.spawn_lockscreen_process();
    }

    /// Desde aquí no se dibuja el escritorio ni recibe el teclado.
    fn hide_desktop_for_lock(&mut self) {
        self.ext_session_locked = true;
        self.session_locked_flag.store(true, Ordering::SeqCst);

        self.snap_layouts.close();
        self.dismiss_app_switcher_immediately();
        self.canopy.close();
        if self.expose.active {
            self.expose.active = false;
        }
        self.clear_dnd_icon();
        let serial = SERIAL_COUNTER.next_serial();
        self.set_keyboard_focus_with_sync(None, serial);

        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
        self.ipc_broadcaster
            .broadcast(&IpcMessage::SessionLockChanged { locked: true });
    }

    pub fn lock_session(&self) {
        self.lock_session_with_reason("unspecified");
    }

    pub fn start_screen_recording(
        &mut self,
        destination: std::path::PathBuf,
        rect: Option<(i32, i32, i32, i32)>,
        include_audio: bool,
        fps: u32,
        lossless: bool,
    ) {
        let out_name = self
            .primary_output()
            .or_else(|| self.space.outputs().next().cloned())
            .map(|o| o.name());
        self.start_screen_recording_on_output(
            destination,
            out_name,
            rect.map_or(RecordedArea::Screen, |(x, y, w, h)| RecordedArea::Part(x, y, w, h)),
            include_audio,
            fps,
            lossless,
        );
    }

    pub fn start_screen_recording_on_output(
        &mut self,
        destination: std::path::PathBuf,
        output_name: Option<String>,
        area: RecordedArea,
        include_audio: bool,
        fps: u32,
        lossless: bool,
    ) {
        if malus_de_common::screen_time::capture_refused() {
            return;
        }
        if self.active_screen_recording.is_some() {
            tracing::warn!("Ya hay una grabación de pantalla activa; deteniéndola primero");
            self.stop_screen_recording();
        }

        let target_output = output_name
            .as_deref()
            .and_then(|name| self.space.outputs().find(|o| o.name() == name).cloned())
            .or_else(|| self.primary_output())
            .or_else(|| self.space.outputs().next().cloned());

        let resolved_output_name = target_output.as_ref().map(|o| o.name()).or(output_name);
        let scale = target_output
            .as_ref()
            .map(|o| o.current_scale().fractional_scale())
            .unwrap_or(1.0);
        let (out_phys_w, out_phys_h, out_refresh_hz) = target_output
            .as_ref()
            .and_then(|o| {
                o.current_mode().map(|m| {
                    let hz = ((m.refresh as f64) / 1000.0).round() as u32;
                    (m.size.w, m.size.h, hz)
                })
            })
            .unwrap_or((1920, 1080, 60));

        let window = match area {
            RecordedArea::Window(id) => {
                let Some(frame) = self.window_by_id(id).and_then(|w| self.window_frame_rect(&w)) else {
                    tracing::warn!("La ventana {id} ya no está: no se graba");
                    return;
                };
                Some((id, frame.size.to_f64().to_physical(scale).to_i32_round::<i32>()))
            }
            _ => None,
        };
        let (width, height, phys_rect) = if let Some((_, size)) = window {
            ((size.w & !1).max(2) as u32, (size.h & !1).max(2) as u32, None)
        } else if let RecordedArea::Part(x, y, w, h) = area {
            let phys_x = ((x as f64 * scale).round() as i32).clamp(0, (out_phys_w - 2).max(0));
            let phys_y = ((y as f64 * scale).round() as i32).clamp(0, (out_phys_h - 2).max(0));
            let max_w = (out_phys_w - phys_x).max(2);
            let max_h = (out_phys_h - phys_y).max(2);
            let phys_w = (((w as f64 * scale).round() as i32).min(max_w) & !1).max(2);
            let phys_h = (((h as f64 * scale).round() as i32).min(max_h) & !1).max(2);
            let r = Rectangle::new((phys_x, phys_y).into(), (phys_w, phys_h).into());
            (phys_w as u32, phys_h as u32, Some(r))
        } else {
            let w = (out_phys_w & !1).max(2) as u32;
            let h = (out_phys_h & !1).max(2) as u32;
            (w, h, None)
        };

        let resolved_fps =
            if fps == 0 { crate::recording::natural_fps(out_refresh_hz, width, height) } else { fps.clamp(10, 120) };
        match crate::recording::ScreenRecordingSession::start(
            destination.clone(),
            resolved_output_name,
            phys_rect,
            window.map(|(id, _)| id),
            width,
            height,
            include_audio,
            resolved_fps,
            lossless,
            self.ipc_broadcaster.clone(),
            self.socket_name.clone(),
        ) {
            Ok(session) => {
                self.screenshot_ui.is_recording = true;
                self.active_screen_recording = Some(session);
                self.ipc_broadcaster
                    .broadcast(&IpcMessage::ScreenRecordingStatus {
                        is_recording: true,
                        elapsed_secs: 0,
                    });
            }
            Err(e) => {
                tracing::error!("No se pudo iniciar la grabación de pantalla: {e}");
                self.screenshot_ui.is_recording = false;
                self.ipc_broadcaster
                    .broadcast(&IpcMessage::ScreenRecordingStatus {
                        is_recording: false,
                        elapsed_secs: 0,
                    });
            }
        }
    }

    pub fn stop_screen_recording(&mut self) {
        self.screenshot_ui.is_recording = false;
        if let Some(session) = self.active_screen_recording.take() {
            // Hay que volver a pintar para quitar el oscurecido de lo que no se grababa.
            self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
            tracing::info!(
                "⏹ Deteniendo grabación de pantalla en: {}",
                session.destination.display()
            );
            drop(session);
            self.ipc_broadcaster
                .broadcast(&IpcMessage::ScreenRecordingStatus {
                    is_recording: false,
                    elapsed_secs: 0,
                });
        }
    }
    pub fn new(display: &Display<MalusState>) -> Self {
        let dh = display.handle();
        let compositor_state = CompositorState::new::<Self>(&dh);
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let xdg_decoration_state =
            smithay::wayland::shell::xdg::decoration::XdgDecorationState::new::<Self>(&dh);
        let xdg_dialog_state =
            smithay::wayland::shell::xdg::dialog::XdgDialogState::new::<Self>(&dh);
        crate::gtk_shell::create_global(&dh);
        crate::text_input::create_global(&dh);
        let xwayland_shell_state =
            smithay::wayland::xwayland_shell::XWaylandShellState::new::<Self>(&dh);
        // Los clientes aislados no ven las capas, el bloqueo ni el portapapeles en segundo
        // plano (ADR 0024, A2).
        let layer_shell_state = WlrLayerShellState::new_with_filter::<Self, _>(&dh, |client| {
            !crate::client_trust::is_sandboxed(client)
        });
        let session_lock_state = SessionLockManagerState::new::<Self, _>(&dh, |client| {
            !crate::client_trust::is_sandboxed(client)
        });
        let fractional_scale_manager_state = FractionalScaleManagerState::new::<Self>(&dh);
        let viewporter_state = ViewporterState::new::<Self>(&dh);
        let xdg_foreign_state =
            smithay::wayland::xdg_foreign::XdgForeignState::new::<Self>(&dh);
        smithay::wayland::pointer_gestures::PointerGesturesState::new::<Self>(&dh);
        smithay::wayland::relative_pointer::RelativePointerManagerState::new::<Self>(&dh);
        smithay::wayland::pointer_constraints::PointerConstraintsState::new::<Self>(&dh);
        let presentation_state =
            smithay::wayland::presentation::PresentationState::new::<Self>(&dh, 1);
        let shm_state = ShmState::new::<Self>(&dh, vec![]);
        let dmabuf_state = DmabufState::new();
        let mut seat_state = SeatState::new();
        let seat = seat_state.new_wl_seat(&dh, "malus-seat-0");
        let data_device_state = DataDeviceState::new::<Self>(&dh);
        let primary_selection_state = PrimarySelectionState::new::<Self>(&dh);
        let data_control_state = DataControlState::new::<Self, _>(&dh, None, |client| {
            crate::client_trust::may_watch_clipboard(client, malus_de_common::privacy::lockdown())
        });
        smithay::wayland::idle_inhibit::IdleInhibitManagerState::new::<Self>(&dh);
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);

        let ipc_broadcaster = IpcBroadcaster::new();
        // Evitar que `cargo test` dentro de una sesión activa elimine y sobrescriba el socket IPC vivo.
        #[cfg(not(test))]
        if let Err(e) = ipc_broadcaster.start_server() {
            tracing::error!("Error al iniciar servidor IPC: {:?}", e);
        }
        let dock_config = DockConfig::load_or_create_default();
        let desktop_dock_cfg = malus_de_common::config::DesktopDockConfig::load();
        let input_cfg = malus_de_common::config::InputConfig::load();
        let (saved_app_window_sizes, saved_app_window_positions) =
            Self::load_saved_window_geometries();
        let dock_blur_headroom = dock_config.headroom_height().min(i32::MAX as u32) as i32;
        let app_switcher_style = dock_config.app_switcher_style;

        Self {
            display_handle: dh,
            compositor_state,
            xdg_shell_state,
            xdg_decoration_state,
            xdg_dialog_state,
            xwayland_shell_state,
            xwayland_wms: HashMap::new(),
            x11_display: None,
            layer_shell_state,
            session_lock_state,
            ext_session_locked: false,
            ext_lock_handle: None,
            ext_lock_client_pid: None,
            ext_lock_surfaces: HashMap::new(),
            malus_lock_layers: Vec::new(),
            lockscreen_respawn_at: None,
            session_locked_flag: Arc::new(AtomicBool::new(false)),
            greeter_mode: crate::is_greeter_mode(),
            access_keys: Default::default(),
            sticky_hud: Default::default(),
            zoom: Default::default(),
            wanted_terminal: None,
            fractional_scale_manager_state,
            viewporter_state,
            xdg_foreign_state,
            presentation_state,
            shm_state,
            dmabuf_state,
            dmabuf_global: None,
            pending_dmabuf_imports: Vec::new(),
            seat_state,
            data_device_state,
            primary_selection_state,
            data_control_state,
            security_context_state: None,
            loop_handle: None,
            output_manager_state,
            seat,
            focus_cpu_priority: FocusCpuPriority::default(),
            space: Space::default(),
            popups: PopupManager::default(),
            active_popups: Vec::new(),
            popup_grab: None,
            popup_pointer_serial: None,
            popup_pointer_rearming: false,
            topbar_layer_surfaces: Vec::new(),
            dock_layer_surfaces: Vec::new(),
            topbar_preserved_window: None,
            dock_preserved_window: None,
            dock_keyboard_focus_active: false,
            command_remap: crate::shortcuts::CommandRemapState::default(),
            modifier_tap: None,
            shortcuts: Default::default(),
            key_remap: Default::default(),
            colors: Default::default(),
            capture: Default::default(),
            emoji_anchor: None,
            text_inputs: Default::default(),
            keyboard_light: Default::default(),
            tone: Default::default(),
            room_light: Default::default(),
            pending_text: None,
            window_restore_geometries: HashMap::new(),
            centered_transient_windows: HashMap::new(),
            recenter_after_resize: HashSet::new(),
            transient_resizes: HashMap::new(),
            sheet_parents: HashMap::new(),
            shields: HashMap::new(),
            focus_before_toplevel: None,
            initially_placed_windows: HashSet::new(),
            clamped_oversized_windows: HashSet::new(),
            minimized_windows: HashMap::new(),
            minimized_window_workspaces: HashMap::new(),
            minimized_window_thumbnails: HashMap::new(),
            window_ids: HashMap::new(),
            next_window_id: 0,
            dock_slots: HashMap::new(),
            active_animations: Vec::new(),
            close_button_hints: HashMap::new(),
            learned_close_button_offsets: HashMap::new(),
            renderer_context_id: None,
            cached_close_snapshots: HashMap::new(),
            pending_black_holes: Vec::new(),
            snap_transitions: HashMap::new(),
            snap_placements: HashMap::new(),
            snap_refit: Default::default(),
            deferred_snap_configures: Vec::new(),
            pending_paste: None,
            desktop_on_demand: Default::default(),
            quicklook_zooms: HashMap::new(),
            pending_quicklook_open: None,
            popup_arrow_shapes: HashMap::new(),
            popup_first_seen: HashMap::new(),
            popup_grab_requested: HashSet::new(),
            pending_popup_arrow: None,
            pending_glass_popups: Vec::new(),
            pending_popup_arrow_tip: None,
            dock_popup_tails: Vec::new(),
            dock_popup_kinds: Vec::new(),
            snap_preview: None,
            moving_window_surface: None,
            last_pointer_location: None,
            socket_name: String::new(),
            is_running: true,
            ipc_broadcaster,
            app_switcher: AppSwitcherState::default(),
            app_switcher_style,
            cursor_status: smithay::input::pointer::CursorImageStatus::default_named(),
            pending_displays_reload: false,
            pending_brightness_reload: false,
            pending_drm_hotplug: false,
            saved_app_window_sizes,
            saved_app_window_positions,
            secondary_window_anchors: HashMap::new(),
            toplevel_return_layer_focus: HashMap::new(),
            dock_blur_headroom,
            dock_folder_popup_open: false,
            dock_folder_popup_frameless: false,
            dock_folder_popup_closing: None,
            dock_folder_popup_lost_at: None,
            pending_screenshot_requests: std::collections::VecDeque::new(),
            pending_window_screenshot_requests: std::collections::VecDeque::new(),
            pending_theme_transition_capture: None,
            theme_transition_snapshot_ready: false,
            theme_transition_started_at: None,
            pending_workspace_switch: None,
            workspace_transition: None,
            canopy: crate::canopy_visual::CanopyState::new(),
            dnd_icon: None,
            dnd_icon_offset: Point::from((0, 0)),
            dnd_drop_hold: None,
            dnd_icon_cache: None,
            dnd_icon_cache_dirty: false,
            dnd_icon_glass: None,
            active_screen_recording: None,
            cast: Default::default(),
            spatial: crate::spatial::SpatialCompositorEngine::new(),
            screenshot_ui: crate::screenshot_ui::ScreenshotUiState::new(),
            snap_layouts: crate::snap_layouts::SnapLayoutsState::new(),
            media_keys: crate::media_keys::MediaKeysState::new(),
            ssd: crate::ssd::SsdManager::new_with_layout(
                malus_de_common::config::load_window_buttons_right(),
            ),
            expose: crate::expose::ExposeState::default(),
            workspaces: crate::workspaces::WorkspaceManager::default(),
            workspace_revision: 0,
            wallpaper_revision: 0,
            frame_stats: crate::frame_stats::FrameRecorder::default(),
            glass_cache_enabled: true,
            swipe_gesture: SwipeGestureState::default(),
            pinch_gesture: PinchGestureState::default(),
            shake_cursor: ShakeCursorState::default(),
            surface_commit_counter: 0,
            cursor_commit_counter: 0,
            output_commit_counters: HashMap::new(),
            auto_tiling_enabled: false,
            dock_cfg: dock_config,
            desktop_dock_cfg,
            control_center_cfg: malus_de_common::config::ControlCenterConfig::load(),
            control_center_glass_regions: Vec::new(),
            control_gallery_glass: Default::default(),
            control_gallery_zoom: None,
            control_gallery_closing: false,
            gallery_windows: Default::default(),
            widget_sheet: Default::default(),
            widget_gallery_wanted: false,
            control_center_editing: 0.0,
            control_center_reveal: (1.0, 1.0, 1.0),
            control_center_zoom: 1.0,
            cc_glass_ready: false,
            notification_center_glass_regions: Vec::new(),
            desktop_widgets: Default::default(),
            notification_banner_glass: Vec::new(),
            shelf: Default::default(),
            onscreen_keyboard_glass: None,
            input_cfg,
            trackpad: crate::trackpad::Trackpad::new(malus_de_common::config::TrackpadPrefsConfig::load()),
            touch_mouse: crate::touch_mouse::TouchMouse::new(malus_de_common::config::MousePrefsConfig::load()),
            touch_mouse_sources: HashMap::new(),
            smart_zoomed: None,
            input_config_dirty: false,
            show_desktop: Default::default(),
            stage: Default::default(),
            jelly: Default::default(),
            hot_corner_hover: None,
            quick_note_peek: Default::default(),
            loop_last_activity: Instant::now(),
            idle: crate::idle::IdleState::new(),
            sleep: Default::default(),
            dock_auto_hide_edge_active: false,
            dock_auto_hide_secondary: HashMap::new(),
            secondary_dock_cache: HashMap::new(),
        }
    }

    /// Dice a la barra superior qué fondo tiene detrás, y a ella y a las notificaciones si aquí se
    /// dibuja el cristal nuevo.
    fn announce_control_center_glass(&self) {
        self.ipc_broadcaster
            .broadcast(&malus_de_common::ipc::IpcMessage::BackdropLuminance {
                control_center: crate::backdrop_luma::current(
                    crate::backdrop_luma::Glass::ControlCenter,
                ) as f32,
                vibrant_text: self.cc_glass_ready,
            });
    }

    fn reload_control_center_config_fields(&mut self) {
        let config = malus_de_common::config::ControlCenterConfig::load();
        self.control_center_cfg = config.clone();
        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
        tracing::info!(
            "🎨 [ControlCenterConfig] Recargado: bg_opacity={:.2}",
            config.clamped_background_opacity(),
        );
    }

    fn reload_dock_config_fields(&mut self) {
        let config = DockConfig::load_or_create_default();
        if let Some(parent) = DockConfig::config_path().parent() {
            let _ = malus_de_common::config::sync_titlebar_double_click_action(
                parent,
                config.titlebar_double_click_action,
            );
        }
        if !config.auto_hide && self.dock_auto_hide_edge_active {
            self.dock_auto_hide_edge_active = false;
            self.ipc_broadcaster
                .broadcast(&IpcMessage::DockAutoHideEdge {
                    active: false,
                    output: None,
                });
        }
        // Los Docks secundarios reciben de nuevo su estado en la próxima sincronización.
        self.dock_auto_hide_secondary.clear();
        self.dock_cfg = config.clone();
        self.dock_blur_headroom = config.headroom_height().min(i32::MAX as u32) as i32;
        if self.any_dock_auto_hide() {
            self.sync_dock_auto_hide_state(true);
        }
        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
        tracing::info!(
            "🎨 [DockConfig] Recargado: blur={}, refraction={}, effective_blur={}, effective_refraction={}, intensity={:.2}, bg_opacity={:.2}",
            config.blur_enabled,
            config.refraction_enabled,
            config.effective_blur_enabled(),
            config.effective_refraction_enabled(),
            config.clamped_refraction_intensity(),
            config.clamped_background_opacity(),
        );
        if self.app_switcher_style != config.app_switcher_style
            && (self.app_switcher.is_active || self.app_switcher.deck.active || self.app_switcher.bar.is_visible())
        {
            self.dismiss_app_switcher_immediately();
        }
        self.app_switcher_style = config.app_switcher_style;
        self.app_switcher.bar.forget_apps();
        self.stage.painter.forget_apps();
    }

    /// Carga los tamaños y posiciones de ventana guardados por aplicación desde ~/.config/malus-de/window_sizes.json,
    /// manteniendo compatibilidad con entradas antiguas de 2 elementos `[w, h]` y nuevas de 4 elementos `[w, h, x, y]`.
    pub fn load_saved_window_geometries() -> (
        HashMap<String, Size<i32, Logical>>,
        HashMap<String, Point<i32, Logical>>,
    ) {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let path = std::path::PathBuf::from(home).join(".config/malus-de/window_sizes.json");
        let mut sizes = HashMap::new();
        let mut positions = HashMap::new();
        if path.exists() {
            if let Ok(data) = std::fs::read_to_string(&path) {
                if let Ok(raw) = serde_json::from_str::<HashMap<String, Vec<i32>>>(&data) {
                    for (k, vals) in raw {
                        if !should_persist_window_geometry(&k) {
                            continue;
                        }
                        if vals.len() >= 2 && vals[0] >= 200 && vals[1] >= 200 {
                            sizes.insert(k.clone(), Size::from((vals[0], vals[1])));
                        }
                        if vals.len() >= 4 {
                            positions.insert(k, Point::from((vals[2], vals[3])));
                        }
                    }
                    tracing::info!(
                        "📂 Geometrías de ventana cargadas desde disco: {} tamaños, {} posiciones",
                        sizes.len(),
                        positions.len()
                    );
                }
            }
        }
        (sizes, positions)
    }

    /// Guarda el último tamaño y posición visible conocidos de una aplicación y los persiste en disco.
    pub fn save_app_window_geometry(
        &mut self,
        app_id: &str,
        size: Size<i32, Logical>,
        visible_loc: Option<Point<i32, Logical>>,
    ) {
        if size.w < 200 || size.h < 200 || !should_persist_window_geometry(app_id) {
            return;
        }
        let clean_id = normalize_app_id(app_id);
        self.saved_app_window_sizes.insert(clean_id.clone(), size);
        if let Some(loc) = visible_loc {
            self.saved_app_window_positions.insert(clean_id, loc);
        }
        self.persist_saved_window_geometries();
    }

    fn persist_saved_window_geometries(&self) {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let config_dir = std::path::PathBuf::from(home).join(".config/malus-de");
        let _ = std::fs::create_dir_all(&config_dir);
        let path = config_dir.join("window_sizes.json");
        let mut map: HashMap<String, Vec<i32>> = HashMap::new();
        for (k, s) in &self.saved_app_window_sizes {
            if let Some(p) = self.saved_app_window_positions.get(k) {
                map.insert(k.clone(), vec![s.w, s.h, p.x, p.y]);
            } else {
                map.insert(k.clone(), vec![s.w, s.h]);
            }
        }
        if let Ok(json) = serde_json::to_string_pretty(&map) {
            let _ = std::fs::write(path, json);
        }
    }

    /// Obtiene el tamaño recordado de una aplicación si existe.
    pub fn get_saved_window_size(&self, app_id: &str) -> Option<Size<i32, Logical>> {
        if !should_persist_window_geometry(app_id) {
            return None;
        }
        let clean_id = normalize_app_id(app_id);
        self.saved_app_window_sizes.get(&clean_id).copied()
    }

    /// Obtiene la posición visible recordada de una aplicación si existe.
    pub fn get_saved_window_position(&self, app_id: &str) -> Option<Point<i32, Logical>> {
        if !should_persist_window_geometry(app_id) {
            return None;
        }
        let clean_id = normalize_app_id(app_id);
        self.saved_app_window_positions.get(&clean_id).copied()
    }

    /// Indica si ya existe otra ventana mapeada de la misma aplicación.
    ///
    /// La geometría persistida representa únicamente a la ventana principal.
    /// Las ventanas secundarias (por ejemplo, "Obtener información") deben
    /// abrirse con su tamaño natural y no heredar ni sobrescribir el tamaño
    /// guardado de la ventana principal.
    pub(crate) fn has_other_window_for_same_app(&self, surface: &WlSurface) -> bool {
        let Some(app_id) = app_id_for_surface(surface) else {
            return false;
        };
        self.space.elements().any(|window| {
            window
                .wl_surface()
                .as_deref()
                .filter(|other| *other != surface)
                .and_then(app_id_for_surface)
                .is_some_and(|other_id| other_id == app_id)
        })
    }

    /// Devuelve (y memoriza) el punto de anclaje de una ventana secundaria: la posición
    /// actual del puntero. Así ventanas como "Obtener información" se abren junto al
    /// elemento que las invocó en lugar de centrarse o heredar la posición de la principal.
    ///
    /// Se calcula de forma perezosa porque en `new_toplevel` el cliente todavía no ha
    /// enviado su `app_id`; en el primer commit ya está disponible.
    pub(crate) fn show_emoji_picker(&mut self) {
        // Guardar la posición antes de que el selector reciba el foco y el
        // campo anterior se desactive. El rectángulo es local a la superficie.
        self.emoji_anchor = self.text_inputs.caret().and_then(|(surface, (x, y))| {
            let window = self.window_for_surface(&surface)?;
            let origin = self.space.element_location(&window)? - window.geometry().loc;
            let point = Point::from((origin.x.checked_add(x)?, origin.y.checked_add(y)?));
            self.space.outputs().any(|output| {
                self.space.output_geometry(output).is_some_and(|geo| geo.contains(point))
            }).then_some((Instant::now(), point))
        });
        self.ipc_broadcaster.broadcast(&IpcMessage::ToggleEmojiPicker);
    }

    fn secondary_window_anchor(&mut self, surface: &WlSurface) -> Option<Point<i32, Logical>> {
        if let Some(anchor) = self.secondary_window_anchors.get(surface).copied() {
            return Some(anchor);
        }
        let app_id = app_id_for_surface(surface);
        if app_id.as_deref() == Some(EMOJI_APP_ID) {
            let trusted = surface.client().and_then(|client| {
                crate::client_trust::malus_component(&self.display_handle, &client)
            });
            if trusted.as_deref() == Some("malus-de-clipboard-ui") {
                let anchor = self.emoji_anchor.take()
                    .filter(|(at, _)| at.elapsed() < Duration::from_secs(5))
                    .map(|(_, point)| point)
                    .or_else(|| self.seat.get_pointer().map(|p| p.current_location().to_i32_round()))?;
                self.secondary_window_anchors.insert(surface.clone(), anchor);
                return Some(anchor);
            }
        }
        // Quick Look siempre va centrado: si ya hay otro, es que se está cerrando para dejarle sitio.
        if app_id.as_deref().is_some_and(|id| is_quicklook_identifier(&id.to_lowercase())) {
            return None;
        }
        let is_info = app_id.as_deref().is_some_and(is_get_info_identifier);
        if !is_info && !self.has_other_window_for_same_app(surface) {
            return None;
        }
        let pointer = self.seat.get_pointer()?;
        let loc = pointer.current_location();
        let anchor = Point::<i32, Logical>::from((loc.x.round() as i32, loc.y.round() as i32));
        self.secondary_window_anchors
            .insert(surface.clone(), anchor);
        Some(anchor)
    }

    pub fn get_or_assign_window_id(&mut self, surface: &WlSurface) -> u64 {
        if let Some(&id) = self.window_ids.get(surface) {
            id
        } else {
            self.next_window_id += 1;
            let id = self.next_window_id;
            self.window_ids.insert(surface.clone(), id);
            id
        }
    }

    pub fn notify_minimized_windows(&self) {
        let mut list = Vec::new();
        // Con el Organizador visual están en su franja, no en el Dock.
        let in_dock = self.minimized_windows.iter().filter(|_| !self.stage.is_enabled());
        for (surface, (window, loc)) in in_dock {
            if is_system_action_confirmation_surface(surface) {
                continue;
            }
            let dock_output =
                self.dock_output_for_rect(Rectangle::new(*loc, window.geometry().size));
            if let Some(&window_id) = self.window_ids.get(surface) {
                let (app_id, title) = toplevel_info(surface);
                let app_id_str = app_id.unwrap_or_else(|| "app".to_string());
                let title_str = title.unwrap_or_else(|| app_id_str.clone());
                let icon_name = guess_icon_name(&app_id_str, &title_str);
                let is_animating = self
                    .active_animations
                    .iter()
                    .any(|anim| anim.window_id == window_id && anim.is_minimizing);
                list.push(malus_de_common::ipc::MinimizedWindowInfo {
                    window_id,
                    app_id: app_id_str,
                    title: title_str,
                    icon_name: Some(icon_name),
                    thumbnail_path: self.minimized_window_thumbnails.get(&window_id).cloned(),
                    is_animating,
                    dock_output,
                });
            }
        }
        self.ipc_broadcaster
            .broadcast(&IpcMessage::MinimizedWindowsChanged { windows: list });
    }

    pub fn remove_minimized_thumbnail(&mut self, window_id: u64) {
        if let Some(path) = self.minimized_window_thumbnails.remove(&window_id) {
            if let Err(error) = std::fs::remove_file(&path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!("No se pudo eliminar la miniatura {}: {error}", path);
                }
            }
        }
    }

    pub fn update_canopy_drag_dock_hover(
        &mut self,
        point: smithay::utils::Point<f64, smithay::utils::Logical>,
    ) {
        if !self.canopy.is_dragging_app() {
            if self.canopy.clear_dock_gap_preview() {
                self.ipc_broadcaster
                    .broadcast(&IpcMessage::PreviewDockDropGap { dock_x: None });
            }
            return;
        }

        let Some(output_geo) = self.canopy_output_geometry() else {
            return;
        };
        let dock_geo = self.dock_surface_geometry().map(|(geo, _)| geo);
        let gap_x = self
            .canopy
            .compute_dock_hover_gap(output_geo, point, dock_geo);

        if self.canopy.set_dock_gap_preview(gap_x) {
            self.ipc_broadcaster
                .broadcast(&IpcMessage::PreviewDockDropGap { dock_x: gap_x });
        }
    }

    pub fn handle_canopy_pointer_release(
        &self,
        spot_output_geo: Rectangle<i32, Logical>,
        outcome: crate::canopy_visual::CanopyPointerReleaseOutcome,
    ) {
        match outcome {
            crate::canopy_visual::CanopyPointerReleaseOutcome::PinToDock {
                app,
                insert_at_dock_x,
            } => {
                tracing::info!(
                    "📌 Aplicación arrastrada desde Canopy al Dock: '{}' (dock_x={:?})",
                    app.name,
                    insert_at_dock_x
                );
                self.ipc_broadcaster.broadcast(&IpcMessage::PinAppToDock {
                    name: app.name,
                    icon: app.icon,
                    command: app.command,
                    matchers: app.matchers,
                    insert_at_dock_x,
                });
            }
            crate::canopy_visual::CanopyPointerReleaseOutcome::CreateDesktopShortcut {
                app,
                drop_loc,
            } => {
                if app.desktop_file.trim().is_empty()
                    || self.window_under(drop_loc).is_some()
                {
                    return;
                }
                let local_x = drop_loc.x - spot_output_geo.loc.x as f64;
                let local_y = drop_loc.y - spot_output_geo.loc.y as f64;
                if local_y < 36.0 {
                    return;
                }
                tracing::info!(
                    "🔗 Acceso directo creado en escritorio desde Canopy: '{}' ({:.1}, {:.1})",
                    app.name,
                    local_x,
                    local_y
                );
                self.ipc_broadcaster
                    .broadcast(&IpcMessage::CreateDesktopAppShortcut {
                        desktop_file: app.desktop_file,
                        drop_x: local_x,
                        drop_y: local_y,
                    });
            }
            crate::canopy_visual::CanopyPointerReleaseOutcome::Consumed => {}
        }
    }

    pub fn notify_running_apps(&self) {
        let mut apps = Vec::new();
        let mut open_windows = Vec::new();
        // Las de otros espacios también cuentan si al activarlas se va a ellas.
        let elsewhere = self
            .workspaces
            .workspaces
            .iter()
            .filter(|_| self.desktop_dock_cfg.mc_switch_to_space_with_app)
            .flat_map(|ws| ws.hidden_windows.iter().map(|entry| &entry.window));
        let on_screen = self.space.elements().map(|w| (w, true));
        for (window, on_screen) in on_screen.chain(elsewhere.map(|w| (w, false))) {
            if window
                .x11_surface()
                .is_some_and(|x| x.is_override_redirect())
            {
                continue;
            }
            if let Some(surface) = window.wl_surface() {
                if is_system_action_confirmation_surface(&surface) || crate::shield::is_shield_window(window) {
                    continue;
                }
                let (app_id, title) = toplevel_info(&surface);
                let app = app_id
                    .clone()
                    .filter(|id| !id.trim().is_empty())
                    .or_else(|| title.clone().filter(|t| !t.trim().is_empty()));
                if let Some(app_name) = app {
                    if !apps.contains(&app_name) {
                        apps.push(app_name.clone());
                    }
                    if let Some(&window_id) = self.window_ids.get(surface.as_ref()) {
                        let resolved_title = title
                            .filter(|t| !t.trim().is_empty())
                            .unwrap_or_else(|| app_name.clone());
                        open_windows.push(malus_de_common::ipc::AppSwitcherItem {
                            window_id,
                            app_id: app_name,
                            title: resolved_title,
                            icon_name: None,
                            is_minimized: false,
                            on_screen,
                            fullscreen: is_or_will_be_fullscreen(window),
                        });
                    }
                }
            }
        }
        for (surface, _) in &self.minimized_windows {
            if is_system_action_confirmation_surface(surface) {
                continue;
            }
            let (app_id, title) = toplevel_info(surface);
            let app = app_id
                .clone()
                .filter(|id| !id.trim().is_empty())
                .or_else(|| title.clone().filter(|t| !t.trim().is_empty()));
            if let Some(app_name) = app {
                if !apps.contains(&app_name) {
                    apps.push(app_name.clone());
                }
                if let Some(&window_id) = self.window_ids.get(surface) {
                    let resolved_title = title
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| app_name.clone());
                    open_windows.push(malus_de_common::ipc::AppSwitcherItem {
                        window_id,
                        app_id: app_name,
                        title: resolved_title,
                        icon_name: None,
                        is_minimized: true,
                        on_screen: false,
                        fullscreen: false,
                    });
                }
            }
        }
        self.ipc_broadcaster
            .broadcast(&IpcMessage::RunningAppsChanged { running_apps: apps });
        self.ipc_broadcaster
            .broadcast(&IpcMessage::OpenWindowsChanged {
                windows: open_windows,
            });
    }

    pub fn snapshot_or_clear_session_windows(&mut self, reopen_windows: bool) -> usize {
        if !reopen_windows {
            malus_de_common::session_restore::clear_session_state();
            tracing::info!("🧹 [SessionRestore] Instantánea de sesión limpiada (reopen_windows=false)");
            return 0;
        }

        let indexed_apps = malus_de_common::apps::index_applications();
        let mut collected = Vec::new();
        let mut geometries_to_save: Vec<(String, Size<i32, Logical>, Point<i32, Logical>)> =
            Vec::new();

        // 1. Ventanas visibles en orden de apilado (del fondo al frente)
        for window in self.space.elements() {
            if window
                .x11_surface()
                .is_some_and(|x| x.is_override_redirect())
            {
                continue;
            }
            let Some(surface) = window.wl_surface() else {
                continue;
            };
            if is_system_action_confirmation_surface(&surface) {
                continue;
            }
            let (app_id_opt, title_opt) = toplevel_info(&surface);
            let Some(app_id) = app_id_opt
                .filter(|id| !id.trim().is_empty())
                .or_else(|| title_opt.clone().filter(|t| !t.trim().is_empty()))
            else {
                continue;
            };
            let title = title_opt.unwrap_or_default();
            let pid = if let Some(x11) = window.x11_surface() {
                x11.pid().map(|p| p as i32)
            } else {
                surface
                    .client()
                    .and_then(|c| c.get_credentials(&self.display_handle).ok())
                    .map(|cred| cred.pid)
            };
            let loc = self.space.element_location(window).unwrap_or_default();
            let geo = window.geometry();
            let rect = (geo.size.w > 0 && geo.size.h > 0)
                .then_some([loc.x, loc.y, geo.size.w, geo.size.h]);
            if geo.size.w >= 200 && geo.size.h >= 200 {
                geometries_to_save.push((app_id.clone(), geo.size, loc));
            }
            if let Some(saved) = malus_de_common::session_restore::build_saved_window(
                &app_id,
                &title,
                pid,
                false,
                rect,
                &indexed_apps,
            ) {
                collected.push(saved);
            }
        }

        // 2. Ventanas minimizadas en el Dock
        for (surface, (window, loc)) in &self.minimized_windows {
            if is_system_action_confirmation_surface(surface) {
                continue;
            }
            let (app_id_opt, title_opt) = toplevel_info(surface);
            let Some(app_id) = app_id_opt
                .filter(|id| !id.trim().is_empty())
                .or_else(|| title_opt.clone().filter(|t| !t.trim().is_empty()))
            else {
                continue;
            };
            let title = title_opt.unwrap_or_default();
            let pid = if let Some(x11) = window.x11_surface() {
                x11.pid().map(|p| p as i32)
            } else {
                surface
                    .client()
                    .and_then(|c| c.get_credentials(&self.display_handle).ok())
                    .map(|cred| cred.pid)
            };
            let geo = window.geometry();
            let rect = (geo.size.w > 0 && geo.size.h > 0)
                .then_some([loc.x, loc.y, geo.size.w, geo.size.h]);
            if geo.size.w >= 200 && geo.size.h >= 200 {
                geometries_to_save.push((app_id.clone(), geo.size, *loc));
            }
            if let Some(saved) = malus_de_common::session_restore::build_saved_window(
                &app_id,
                &title,
                pid,
                true,
                rect,
                &indexed_apps,
            ) {
                collected.push(saved);
            }
        }

        for (app_id, size, loc) in geometries_to_save {
            self.save_app_window_geometry(&app_id, size, Some(loc));
        }

        let state = malus_de_common::session_restore::build_session_state(collected);
        let count = state.windows.len();
        if count == 0 {
            malus_de_common::session_restore::clear_session_state();
            tracing::info!("🪟 [SessionRestore] No había ventanas de usuario abiertas que guardar");
        } else if let Err(err) = malus_de_common::session_restore::save_session_state(&state) {
            tracing::warn!("⚠️ [SessionRestore] No se pudo guardar la instantánea de sesión: {err}");
        } else {
            tracing::info!(
                "💾 [SessionRestore] Guardadas {} ventana(s) para restaurar al iniciar sesión",
                count
            );
        }
        count
    }

    pub fn notify_active_app(&self, surface: Option<&WlSurface>) {
        let covered = surface.and_then(|surf| self.covered_by(surf));
        let surface = covered.as_ref().or(surface);
        let (app_id, title) = if let Some(surf) = surface {
            toplevel_info(surf)
        } else {
            (None, None)
        };
        let window_id = surface.and_then(|surf| self.window_ids.get(surf).copied());
        let window = surface.and_then(|surf| self.window_for_surface(surf));
        let pid = window
            .as_ref()
            .and_then(|w| self.window_client_pid(w))
            .and_then(|pid| u32::try_from(pid).ok());
        let x11_window = window
            .as_ref()
            .and_then(|w| w.x11_surface().map(|x11| x11.window_id()));
        let gtk_menu = surface.and_then(|surf| self.gtk_menu_for(surf));
        self.ipc_broadcaster
            .broadcast(&IpcMessage::ActiveAppChanged {
                app_id,
                title,
                window_id,
                pid,
                x11_window,
                gtk_menu,
            });
    }

    /// Menú GTK de la ventana o, si no tiene (diálogos), el de otra ventana de su aplicación:
    /// como en macOS, la barra no se vacía al abrir un diálogo.
    fn gtk_menu_for(&self, surface: &WlSurface) -> Option<malus_de_common::ipc::GtkMenuAddress> {
        crate::gtk_shell::menu_of(surface).or_else(|| {
            let client = surface.client()?;
            self.space
                .elements()
                .rev()
                .filter_map(|window| window.wl_surface())
                .filter(|other| other.client().as_ref() == Some(&client))
                .find_map(|other| crate::gtk_shell::menu_of(&other))
        })
    }

    pub fn window_for_surface(&self, surface: &WlSurface) -> Option<smithay::desktop::Window> {
        self.space
            .elements()
            .find(|window| {
                if window.wl_surface().as_deref() == Some(surface) {
                    return true;
                }
                let mut found = false;
                window.with_surfaces(|s, _| {
                    if s == surface {
                        found = true;
                    }
                });
                found
            })
            .cloned()
            .or_else(|| {
                self.minimized_windows
                    .values()
                    .find(|(win, _)| win.wl_surface().as_deref() == Some(surface))
                    .map(|(win, _)| win.clone())
            })
            .or_else(|| self.workspaces.window_for_surface(surface))
    }

    pub fn output_commit_counter(&self, output_name: &str) -> usize {
        self.output_commit_counters
            .get(output_name)
            .copied()
            .unwrap_or(0)
    }

    pub fn bump_output_commit_counter(&mut self, output_name: &str) {
        let entry = self
            .output_commit_counters
            .entry(output_name.to_string())
            .or_insert(0);
        *entry = entry.wrapping_add(1);
    }

    pub fn dock_surface_geometry(&self) -> Option<(Rectangle<i32, Logical>, Output)> {
        for output in self.space.outputs() {
            let output_geo = self.space.output_geometry(output).unwrap_or_default();
            let layer_map = layer_map_for_output(output);
            for layer in layer_map.layers() {
                if layer.namespace() == "malus-dock" {
                    if let Some(mut geo) = layer_map.layer_geometry(layer) {
                        geo.loc += output_geo.loc;
                        return Some((geo, output.clone()));
                    }
                }
            }
        }
        None
    }

    /// Geometría global del Dock secundario de la pantalla `output_name` (de la caché, sin
    /// bloquear ningún `LayerMap`).
    pub fn secondary_dock_geometry(
        &self,
        output_name: &str,
    ) -> Option<(Rectangle<i32, Logical>, Output)> {
        let (_, geo) = self.secondary_dock_cache.get(output_name)?;
        let output = self.space.outputs().find(|o| o.name() == output_name)?;
        Some((*geo, output.clone()))
    }

    /// Pantallas con Dock secundario y la geometría global de ese Dock (de la caché).
    fn secondary_docks(&self) -> Vec<(Output, Rectangle<i32, Logical>)> {
        self.space
            .outputs()
            .filter_map(|output| {
                let (_, geo) = self.secondary_dock_cache.get(&output.name())?;
                Some((output.clone(), *geo))
            })
            .collect()
    }

    /// Anota en la caché el Dock secundario de `output`, ya colocado en `map` (que el llamador
    /// tiene bloqueado).
    fn cache_secondary_dock_from_map(&mut self, output: &Output, map: &smithay::desktop::LayerMap) {
        let output_loc = self.space.output_geometry(output).map(|g| g.loc).unwrap_or_default();
        let entry = map
            .layers()
            .find(|l| l.namespace() == "malus-dock-secondary")
            .and_then(|layer| {
                let mut geo = map.layer_geometry(layer)?;
                geo.loc += output_loc;
                Some((layer.wl_surface().clone(), geo))
            });
        match entry {
            Some(entry) => {
                self.secondary_dock_cache.insert(output.name(), entry);
            }
            None => {
                self.secondary_dock_cache.remove(&output.name());
            }
        }
    }

    /// Dock que recoge una ventana minimizada en `rect`: el de su pantalla si tiene Dock
    /// secundario (su conector) o el principal (`None`). No bloquea ningún `LayerMap`.
    pub fn dock_output_for_rect(&self, rect: Rectangle<i32, Logical>) -> Option<String> {
        let center = Point::<i32, Logical>::from((
            rect.loc.x + rect.size.w / 2,
            rect.loc.y + rect.size.h / 2,
        ));
        let output = self.space.outputs().find(|o| {
            self.space
                .output_geometry(o)
                .is_some_and(|g| g.contains(center))
        })?;
        if self.is_primary_output(output) {
            return None;
        }
        let name = output.name();
        self.secondary_dock_cache.contains_key(&name).then_some(name)
    }

    /// Ocultación, ampliación y posición del Dock de `output`: las propias si tiene Dock
    /// secundario, si no las del principal. No bloquea ningún `LayerMap`.
    pub fn dock_layout_for_output(&self, output: &Output) -> malus_de_common::config::DockDisplayLayout {
        if self.secondary_dock_cache.contains_key(&output.name()) {
            let props = output.physical_properties();
            let key = malus_de_common::config::menubar_display_key(
                Some(&props.make),
                Some(&props.model),
                Some(&output.name()),
            );
            return self.dock_cfg.layout_for_display(&key);
        }
        self.dock_layout_for_output_none()
    }

    /// Posición del Dock de `output` (ver [`Self::dock_layout_for_output`]).
    pub fn dock_position_for_output(&self, output: &Output) -> malus_de_common::config::DockPosition {
        self.dock_layout_for_output(output).position
    }

    /// Ajustes del Dock indicado (`None` o un secundario que ya no está = el principal).
    pub fn dock_layout_for(&self, dock_output: Option<&str>) -> malus_de_common::config::DockDisplayLayout {
        match dock_output.and_then(|name| self.space.outputs().find(|o| o.name() == name)) {
            Some(output) => self.dock_layout_for_output(output),
            None => self.dock_layout_for_output_none(),
        }
    }

    fn dock_layout_for_output_none(&self) -> malus_de_common::config::DockDisplayLayout {
        malus_de_common::config::DockDisplayLayout {
            auto_hide: self.dock_cfg.auto_hide,
            magnification_enabled: self.dock_cfg.magnification_enabled,
            position: self.dock_cfg.position,
        }
    }

    /// Posición del Dock que recoge una ventana minimizada en `rect`.
    pub fn dock_position_for_rect(&self, rect: Rectangle<i32, Logical>) -> malus_de_common::config::DockPosition {
        self.dock_layout_for(self.dock_output_for_rect(rect).as_deref()).position
    }

    /// Geometría del Dock indicado (`None` = principal; si el secundario ya no está, el principal).
    fn dock_geometry_for(
        &self,
        dock_output: Option<&str>,
    ) -> Option<(Rectangle<i32, Logical>, Output)> {
        dock_output
            .and_then(|name| self.secondary_dock_geometry(name))
            .or_else(|| self.dock_surface_geometry())
    }

    pub fn resume_timed_out_dock_animations(&mut self, now: Instant) {
        const DOCK_SLOT_TIMEOUT: Duration = Duration::from_millis(300);
        let mut windows_to_unmap = Vec::new();
        for anim in &mut self.active_animations {
            if anim.waiting_for_dock_slot
                && now.duration_since(anim.start_time) >= DOCK_SLOT_TIMEOUT
            {
                tracing::warn!(
                    "No se recibió el slot del Dock para id={}; usando destino aproximado",
                    anim.window_id
                );
                anim.waiting_for_dock_slot = false;
                anim.start_time = now;
                windows_to_unmap.push(anim.window.clone());
            }
        }
        for window in windows_to_unmap {
            self.space.unmap_elem(&window);
        }
    }

    fn fallback_dock_slot_for(&self, dock_output: Option<&str>) -> Rectangle<i32, Logical> {
        use malus_de_common::config::DockPosition;
        let position = self.dock_layout_for(dock_output).position;
        if let Some((dock_geo, _)) = self.dock_geometry_for(dock_output) {
            let (slot_x, slot_y) = match position {
                DockPosition::Bottom => (
                    (dock_geo.loc.x + dock_geo.size.w - 110).max(dock_geo.loc.x),
                    (dock_geo.loc.y + dock_geo.size.h - 58).max(dock_geo.loc.y),
                ),
                DockPosition::Left => (
                    dock_geo.loc.x + 12,
                    dock_geo.loc.y + (dock_geo.size.h / 2) - 22,
                ),
                DockPosition::Right => (
                    (dock_geo.loc.x + dock_geo.size.w - 66).max(dock_geo.loc.x),
                    dock_geo.loc.y + (dock_geo.size.h / 2) - 22,
                ),
            };
            Rectangle::new((slot_x, slot_y).into(), (54, 44).into())
        } else {
            let output_size = self
                .space
                .outputs()
                .next()
                .and_then(|o| self.space.output_geometry(o))
                .map(|g| g.size)
                .unwrap_or_else(|| (1920, 1080).into());
            let (slot_x, slot_y) = match position {
                DockPosition::Bottom => ((output_size.w / 2) + 80, output_size.h - 58),
                DockPosition::Left => (12, (output_size.h / 2) - 22),
                DockPosition::Right => (output_size.w - 66, (output_size.h / 2) - 22),
            };
            Rectangle::new((slot_x, slot_y).into(), (54, 44).into())
        }
    }

    pub fn restore_window_by_id(&mut self, target_id: u64) -> bool {
        if self.stage_activate(target_id, true) {
            return true;
        }
        let entry = self
            .minimized_windows
            .iter()
            .find(|(surf, _)| self.window_ids.get(*surf) == Some(&target_id))
            .map(|(surf, _)| surf.clone());

        if let Some(surf) = entry {
            if self.active_animations.iter().any(|a| a.surface == surf) {
                tracing::warn!("⚠️ Ventana id={} ya tiene una animación activa; ignorando restauración duplicada", target_id);
                return false;
            }

            if let Some((window, loc)) = self.minimized_windows.remove(&surf) {
                self.minimized_window_workspaces.remove(&surf);
                self.remove_minimized_thumbnail(target_id);
                let geo = window.geometry();
                let dock_output = self.dock_output_for_rect(Rectangle::new(loc, geo.size));
                let dock_slot = self
                    .dock_slots
                    .remove(&target_id)
                    .unwrap_or_else(|| self.fallback_dock_slot_for(dock_output.as_deref()));

                if is_reduced_motion() {
                    self.space.map_element(window.clone(), loc, true);
                    self.space.raise_element(&window, true);
                    let serial = smithay::utils::SERIAL_COUNTER.next_serial();
                    self.set_keyboard_focus_with_sync(Some(surf.clone()), serial);
                    self.notify_active_app(Some(&surf));
                    self.notify_running_apps();
                    self.notify_minimized_windows();
                    if self.auto_tiling_enabled {
                        self.relayout_auto_tiling();
                    }
                    tracing::info!(
                        "✨ Ventana id={} restaurada sin animación (Reducir movimiento)",
                        target_id
                    );
                    return true;
                }

                // Iniciar animación Genie Effect inversa (expansión desde el Dock)
                let anim = GenieAnimation {
                    window_id: target_id,
                    surface: surf.clone(),
                    window: window.clone(),
                    start_time: std::time::Instant::now(),
                    duration: std::time::Duration::from_millis(500),
                    is_minimizing: false,
                    waiting_for_dock_slot: false,
                    window_rect: Rectangle::new(loc, geo.size),
                    dock_slot_rect: dock_slot,
                    original_location: loc,
                };
                self.active_animations.push(anim);

                tracing::info!(
                    "✨ Iniciando animación de restauración Genie para ventana id={}",
                    target_id
                );
                self.notify_running_apps();
                self.notify_minimized_windows();
                return true;
            }
        }
        false
    }

    pub fn minimize_toplevel(&mut self, surface: &ToplevelSurface) {
        let covered = self.covered_by(surface.wl_surface());
        if let Some(owner) = covered.and_then(|s| self.window_for_surface(&s)?.toplevel().cloned()) {
            return self.minimize_toplevel(&owner);
        }
        tracing::info!("🪟 [XdgShell] minimize_request recibido del cliente");
        self.snap_layouts.close();
        let surf = surface.wl_surface().clone();

        // 1. Evitar minimizar si ya está en la lista de minimizadas
        if self.minimized_windows.contains_key(&surf) {
            tracing::warn!("⚠️ Intento de minimizar ventana que ya está minimizada; ignorando");
            return;
        }
        if self.stage.is_enabled() {
            self.stage_minimize(&surf);
            return;
        }

        // 2. Evitar minimizar si ya tiene una animación activa en curso
        if self.active_animations.iter().any(|a| a.surface == surf) {
            tracing::warn!("⚠️ Intento de minimizar ventana con animación en curso; ignorando");
            return;
        }

        // 3. Solo minimizar si está mapeada actualmente en Space
        let target_window = self
            .space
            .elements()
            .find(|w| w.wl_surface().as_deref() == Some(&surf))
            .cloned();
        if let Some(window) = target_window {
            let loc = self.space.element_location(&window).unwrap_or_default();
            let geo = window.geometry();
            let window_id = self.get_or_assign_window_id(&surf);

            // Determinar slot de destino en el Dock (estimado en el extremo derecho de minimizadas
            // hasta que RegisterDockSlot entregue el centro exacto de la tarjeta).
            // Nunca dejar la ventana mapeada esperando al Dock: al haber perdido el foco, el cambio
            // de sombra/estado activo en la ventana viva causaría parpadeo antes de iniciar el Genie.
            let registered_dock_slot = self.dock_slots.get(&window_id).cloned();
            let waiting_for_dock_slot = false;
            // Hacia el Dock de su pantalla (el secundario, si esa pantalla tiene uno).
            let dock_output = self.dock_output_for_rect(Rectangle::new(loc, geo.size));
            let dock_slot = registered_dock_slot
                .unwrap_or_else(|| self.fallback_dock_slot_for(dock_output.as_deref()));

            // Registrar animación Genie Effect salvo que «Reducir movimiento» esté activo
            if !is_reduced_motion() {
                let anim = GenieAnimation {
                    window_id,
                    surface: surf.clone(),
                    window: window.clone(),
                    start_time: std::time::Instant::now(),
                    duration: std::time::Duration::from_millis(520),
                    is_minimizing: true,
                    waiting_for_dock_slot,
                    window_rect: Rectangle::new(loc, geo.size),
                    dock_slot_rect: dock_slot,
                    original_location: loc,
                };
                self.active_animations.push(anim);
            }

            self.minimized_windows
                .insert(surf.clone(), (window.clone(), loc));
            self.minimized_window_workspaces
                .insert(surf.clone(), self.workspaces.active_index);
            self.space.unmap_elem(&window);
            self.sync_shields(Instant::now());
            // Fuera de `Space`, `sync_window_activation` ya no la alcanza. Si siguiera como activa, al
            // restaurarla no habría cambio que enviar, y Chromium (VS Code) se da por minimizado
            // hasta recibir un `configure` que la active.
            window.set_activated(false);
            surface.send_pending_configure();

            let next_focus = self
                .space
                .elements()
                .filter(|candidate| candidate.wl_surface().as_deref() != Some(&surf))
                .last()
                .and_then(|w| w.wl_surface().map(|s| s.into_owned()));
            let serial = smithay::utils::SERIAL_COUNTER.next_serial();
            self.set_keyboard_focus_with_sync(next_focus.clone(), serial);
            if let Some(next_win) = self.space.elements().last() {
                if let Some(toplevel) = next_win.toplevel() {
                    toplevel.send_configure();
                }
            }
            self.notify_running_apps();
            self.notify_minimized_windows();
            self.notify_active_app(next_focus.as_ref());
            if self.auto_tiling_enabled {
                self.relayout_auto_tiling();
            }
        }
    }

    pub fn activate_or_restore_app(&mut self, target: &str) -> bool {
        let target_lower = target.to_lowercase();

        // 1. Verificar si está entre las ventanas minimizadas
        let minimized_entry = self
            .minimized_windows
            .iter()
            .find(|(surf, _)| {
                let (app_id, title) = toplevel_info(surf);
                matches_app_target(&target_lower, app_id.as_deref(), title.as_deref())
            })
            .map(|(surf, _)| surf.clone());

        if let Some(surf) = minimized_entry {
            if let Some(&id) = self.window_ids.get(&surf) {
                return self.restore_window_by_id(id);
            }
        }

        // 2. Verificar si está entre las ventanas activas en Space. Si la activa ya es suya, es esa.
        let focus = self.seat.get_keyboard().and_then(|kb| kb.current_focus());
        let active = self.effective_active_window_surface(focus.as_ref());
        let matches = |w: &&smithay::desktop::Window| {
            w.wl_surface().is_some_and(|surf| {
                let (app_id, title) = toplevel_info(&surf);
                matches_app_target(&target_lower, app_id.as_deref(), title.as_deref())
            })
        };
        let visible_window = self
            .space
            .elements()
            .filter(|w| active.is_some() && w.wl_surface().as_deref() == active.as_ref())
            .find(matches)
            .or_else(|| self.space.elements().find(matches))
            .cloned();

        if let Some(window) = visible_window {
            let is_already_focused = self
                .seat
                .get_keyboard()
                .and_then(|kb| kb.current_focus())
                .map(|focused| {
                    window
                        .wl_surface()
                        .map(|surface| surface.as_ref() == &focused)
                        .unwrap_or(false)
                })
                .unwrap_or(false);

            self.space.raise_element(&window, true);
            self.ensure_window_below_topbar(&window);

            if is_already_focused {
                self.sync_window_activation(window.wl_surface().as_deref());
                tracing::debug!("La app solicitada ya tiene el foco; asegurando orden superior");
                return true;
            }

            if let Some(surf) = window.wl_surface() {
                let serial = smithay::utils::SERIAL_COUNTER.next_serial();
                self.set_keyboard_focus_with_sync(Some(surf.clone().into_owned()), serial);
                self.notify_active_app(Some(&surf));
            }
            return true;
        }

        // 3. En otro espacio
        self.go_to_window_in_other_space(|w| matches(&w))
    }

    /// Determina si una pulsación del puntero debe cerrar el Centro de Control y/o el Centro de Notificaciones.
    ///
    /// Devuelve `(hide_control_center, hide_notification_center)`:
    /// - Clic sobre `malus-top-bar` (o sus popups) se delega al propio `malus-de-top-bar` para no producir
    ///   doble toggle al pulsar los botones del Centro de Control o del reloj.
    /// - Clic dentro de `malus-control-center` / `malus-control-center-editor` mantiene abierto el Centro de Control.
    /// - Clic dentro de `malus-notification-center`, de su galería de widgets o de la ficha de uno mantiene abierta la lista de notificaciones.
    /// - Cualquier otro clic (escritorio, fondo, Dock, ventanas normales ya enfocadas, etc.) cierra ambos paneles.
    pub fn decide_top_right_panel_dismissal(
        clicked_layer_ns: Option<&str>,
        clicked_popup_parent_ns: Option<&str>,
    ) -> (bool, bool) {
        let effective_ns = clicked_layer_ns.or(clicked_popup_parent_ns);
        if effective_ns.is_some_and(is_top_bar_namespace) {
            return (false, false);
        }
        let hide_cc = !matches!(
            effective_ns,
            Some("malus-control-center" | "malus-control-center-editor")
        );
        let hide_nc = !matches!(
            effective_ns,
            Some("malus-notification-center" | "malus-widget-gallery" | "malus-widget-editor")
        );
        (hide_cc, hide_nc)
    }

    pub fn dismiss_top_right_panels_for_pointer_press(
        &self,
        clicked_layer_ns: Option<&str>,
        clicked_popup_parent_ns: Option<&str>,
    ) {
        // Al editarlos, los widgets del escritorio son parte del Centro de Notificaciones.
        let on = clicked_layer_ns.or(clicked_popup_parent_ns);
        if self.widget_sheet.is_shown() && on == Some(crate::desktop_widgets::NAMESPACE) {
            return;
        }
        let (hide_cc, hide_nc) =
            Self::decide_top_right_panel_dismissal(clicked_layer_ns, clicked_popup_parent_ns);
        if hide_cc {
            self.ipc_broadcaster
                .broadcast(&IpcMessage::HideControlCenter);
        }
        if hide_nc {
            self.ipc_broadcaster
                .broadcast(&IpcMessage::HideNotificationCenter);
        }
    }

    pub fn ipc_message_allowed_when_locked(msg: &IpcMessage) -> bool {
        matches!(
            msg,
            IpcMessage::StopScreenRecording
                | IpcMessage::HideCanopy
                | IpcMessage::HideAppSwitcher
                | IpcMessage::HideNotificationCenter
                | IpcMessage::HideControlCenter
                | IpcMessage::WakeDisplays
                | IpcMessage::ReloadDisplaysConfig
                | IpcMessage::ReloadDisplayBrightness
                | IpcMessage::ConfigureUniversalControl { .. }
                | IpcMessage::ThemeTransitionPrepared { .. }
        )
    }

    /// Envía el pegado pendiente en cuanto el foco de teclado está en una ventana de
    /// aplicación (no en la barra ni en un menú). Se descarta si no ocurre en 1,5 s.
    fn tick_pending_paste(&mut self) {
        let Some(requested) = self.pending_paste else {
            return;
        };
        let elapsed = requested.elapsed();
        if elapsed > std::time::Duration::from_millis(1500) {
            self.pending_paste = None;
            tracing::warn!("📋 Pegado descartado: ninguna ventana recuperó el foco de teclado");
            return;
        }
        // Margen para que el cliente reciba el foco antes que la pulsación.
        if elapsed < std::time::Duration::from_millis(60) {
            return;
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            self.pending_paste = None;
            return;
        };
        let Some(focus) = keyboard.current_focus() else {
            return;
        };
        let is_window = self
            .space
            .elements()
            .any(|w| w.wl_surface().is_some_and(|s| *s == focus));
        if !is_window {
            return;
        }
        self.pending_paste = None;
        let terminal = app_id_for_surface(&focus)
            .is_some_and(|id| crate::shortcuts::is_terminal_app_id(&id));
        tracing::info!(
            "📋 Pegando el elemento del portapapeles en la ventana activa ({})",
            if terminal { "Ctrl+Mayús+V" } else { "Ctrl+V" }
        );
        crate::shortcuts::send_synthetic_paste(self, &keyboard, terminal);
    }

    pub fn process_ipc_messages(&mut self) {
        self.tick_pending_paste();
        self.tick_pending_text();
        self.tick_desktop_on_demand();
        self.tick_shelf();
        self.process_spatial_events();
        self.tell_if_shared();
        while let Some(msg) = self.ipc_broadcaster.try_recv() {
            self.loop_last_activity = Instant::now();
            if self.is_session_locked() && !Self::ipc_message_allowed_when_locked(&msg) {
                tracing::warn!(
                    "🔒 [SECURITY] Mensaje IPC bloqueado mientras la sesión está bloqueada: {:?}",
                    std::mem::discriminant(&msg)
                );
                continue;
            }
            match msg {
                IpcMessage::ActivateApp { app_id } => {
                    tracing::info!("📥 IPC ActivateApp recibido para: {}", app_id);
                    self.end_control_gallery(Instant::now());
                    self.activate_or_restore_app(&app_id);
                }
                IpcMessage::CaptureScreenshot { destination, show_pointer } => {
                    tracing::info!("Solicitud IPC de captura recibida");
                    self.pending_screenshot_requests.push_back(
                        crate::screenshot_session::PendingScreenCapture {
                            destination: std::path::PathBuf::from(destination),
                            output_name: None,
                            show_pointer,
                        },
                    );
                }
                IpcMessage::StartScreenRecording {
                    destination,
                    rect,
                    include_audio,
                    fps,
                    lossless,
                } => {
                    tracing::info!(
                        "📥 Solicitud IPC de inicio de grabación recibida: {} (lossless={})",
                        destination,
                        lossless
                    );
                    self.start_screen_recording(
                        std::path::PathBuf::from(destination),
                        rect,
                        include_audio,
                        fps,
                        lossless,
                    );
                }
                IpcMessage::QuickLookZoom {
                    phase,
                    pid,
                    source,
                    use_origin,
                } => {
                    self.handle_quicklook_zoom_request(phase, pid, source, use_origin);
                }
                IpcMessage::PopupArrow {
                    pid,
                    arrow_height,
                    radius,
                    glass_surface,
                } => {
                    self.handle_popup_arrow_request(pid, arrow_height, radius, glass_surface);
                }
                IpcMessage::PopupArrowCenter { pid, center, base, glass_surface } => {
                    self.handle_popup_arrow_center(pid, center, base, glass_surface);
                }
                IpcMessage::DockPopupTail { body_w, body_h, tail } => {
                    self.handle_dock_popup_tail(body_w, body_h, tail);
                }
                IpcMessage::DockPopupKind { pid, surface, kind } => {
                    self.handle_dock_popup_kind(pid as i32, surface, kind);
                }
                IpcMessage::StopScreenCast => self.stop_cast(),
                IpcMessage::StopScreenRecording => {
                    tracing::info!("📥 Solicitud IPC de parada de grabación recibida");
                    self.stop_screen_recording();
                }
                IpcMessage::TriggerScreenshot {
                    interactive: _,
                    record_video,
                } => {
                    if record_video && !self.screenshot_ui.is_open() {
                        self.open_screenshot_ui(Some(
                            crate::screenshot_ui::ScreenshotUiMode::RecordArea,
                        ));
                    } else {
                        self.start_interactive_screenshot();
                    }
                }
                IpcMessage::OpenCaptureTools { start } => {
                    use crate::screenshot_ui::ScreenshotUiMode as Mode;
                    use malus_de_common::ipc::CaptureStart;
                    if !self.screenshot_ui.is_open() {
                        self.open_screenshot_ui(match start {
                            CaptureStart::Last => None,
                            CaptureStart::Area => Some(Mode::CaptureArea),
                            CaptureStart::RecordScreen => Some(Mode::RecordFull),
                            CaptureStart::RecordArea => Some(Mode::RecordArea),
                        });
                    }
                }
                IpcMessage::CaptureScreenshotForOutput {
                    destination,
                    output_name,
                    show_pointer,
                } => {
                    tracing::info!("Solicitud IPC de captura recibida para {output_name}");
                    self.pending_screenshot_requests.push_back(
                        crate::screenshot_session::PendingScreenCapture {
                            destination: std::path::PathBuf::from(destination),
                            output_name: Some(output_name),
                            show_pointer,
                        },
                    );
                }
                IpcMessage::CaptureWindowScreenshot {
                    destination,
                    window_id,
                    output_name,
                } => {
                    tracing::info!(
                        "Solicitud IPC de captura aislada de ventana recibida (id={window_id})"
                    );
                    self.pending_window_screenshot_requests.push_back(
                        crate::screenshot_session::PendingWindowCapture {
                            destination: std::path::PathBuf::from(destination),
                            window_id: Some(window_id),
                            output_name,
                        },
                    );
                }
                IpcMessage::CaptureDesktopScreenshot { destination, output_name } => {
                    tracing::info!("Solicitud IPC de captura del fondo de pantalla recibida");
                    self.pending_window_screenshot_requests.push_back(
                        crate::screenshot_session::PendingWindowCapture {
                            destination: std::path::PathBuf::from(destination),
                            window_id: None,
                            output_name,
                        },
                    );
                }
                IpcMessage::TriggerOcrCapture => {
                    tracing::info!("📥 IPC TriggerOcrCapture recibido");
                    self.start_ocr_screenshot();
                }
                IpcMessage::QueryFocusedWindow { request_id } => {
                    let geometry = self.focused_window_geometry();
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::FocusedWindowGeometry { request_id, geometry });
                }
                IpcMessage::QueryFrameStats { request_id } => {
                    let stats = self.frame_stats.take();
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::FrameStatsReport { request_id, stats });
                }
                IpcMessage::SetGlassCache { enabled } => self.glass_cache_enabled = enabled,
                IpcMessage::PrepareThemeTransition { request_id } => {
                    let origin = self
                        .seat
                        .get_pointer()
                        .map(|pointer| pointer.current_location())
                        .unwrap_or_else(|| Point::from((0.0, 0.0)));
                    self.theme_transition_started_at = None;
                    self.theme_transition_snapshot_ready = false;
                    self.pending_theme_transition_capture = Some(ThemeTransitionCapture {
                        request_id,
                        origin,
                        requested_at: Instant::now(),
                        captured_outputs: std::collections::HashSet::new(),
                    });
                }
                IpcMessage::PrepareSessionExit {
                    request_id,
                    reopen_windows,
                } => {
                    tracing::info!(
                        "📥 IPC PrepareSessionExit recibido: reopen_windows={}",
                        reopen_windows
                    );
                    let saved_windows = self.snapshot_or_clear_session_windows(reopen_windows);
                    self.ipc_broadcaster.broadcast(&IpcMessage::SessionExitPrepared {
                        request_id,
                        saved_windows,
                    });
                }
                IpcMessage::ThemeChanged {
                    theme_name,
                    is_dark,
                } => {
                    tracing::info!(
                        "📥 IPC ThemeChanged recibido: tema='{}', oscuro={}",
                        theme_name,
                        is_dark
                    );
                    self.wallpaper_revision = self.wallpaper_revision.wrapping_add(1);
                    self.pending_theme_transition_capture = None;
                    self.theme_transition_started_at =
                        std::mem::take(&mut self.theme_transition_snapshot_ready)
                            .then(Instant::now);
                    self.ipc_broadcaster.broadcast(&IpcMessage::ThemeChanged {
                        theme_name,
                        is_dark,
                    });
                }
                IpcMessage::AccentColorChanged { index } => {
                    tracing::info!("📥 IPC AccentColorChanged recibido: índice={}", index);
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::AccentColorChanged { index });
                }
                IpcMessage::LiquidGlassOpacityChanged { opacity } => {
                    tracing::info!(
                        "📥 IPC LiquidGlassOpacityChanged recibido: opacidad={:.2}",
                        opacity
                    );
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                    crate::blur::set_reduce_transparency(
                        malus_de_common::config::load_reduce_transparency(),
                    );
                    self.expose.bump_revision();
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::LiquidGlassOpacityChanged { opacity });
                }
                IpcMessage::WindowButtonsLayoutChanged { right } => {
                    tracing::info!(
                        "📥 IPC WindowButtonsLayoutChanged recibido: derecha={}",
                        right
                    );
                    malus_de_common::config::invalidate_appearance_settings_cache();
                    self.ssd.set_buttons_right(right);
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                    self.expose.bump_revision();
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::WindowButtonsLayoutChanged { right });
                }
                IpcMessage::LanguageChanged { language } => {
                    tracing::info!(
                        "📥 IPC LanguageChanged recibido: idioma='{}'",
                        language
                    );
                    let resolved = malus_de_common::i18n::reload_from_disk();
                    tracing::info!("🌐 Idioma activo del compositor actualizado a {:?}", resolved);
                    self.canopy.reload_for_language_change();
                    let osd_output = self.preferred_osd_output_name();
                    let osd_title = malus_de_common::i18n::t("compositor.osd.language");
                    let osd_subtitle = format!("{} · {}", osd_title, resolved.native_name());
                    self.media_keys.show_osd(
                        osd_output,
                        crate::media_keys::OsdIconKind::Language,
                        osd_title,
                        &osd_subtitle,
                        None,
                        false,
                        Instant::now(),
                    );
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                    self.expose.bump_revision();
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::LanguageChanged { language });
                }
                IpcMessage::BranchesMenuAction { action, arg } => {
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::BranchesMenuAction { action, arg });
                }
                msg @ IpcMessage::BranchesMenuStateChanged { .. } => {
                    self.ipc_broadcaster.broadcast(&msg);
                }
                // Edición > Mostrar portapapeles (barra de menús): lo atiende el gestor.
                IpcMessage::ToggleClipboardHistory => {
                    self.ipc_broadcaster.broadcast(&IpcMessage::ToggleClipboardHistory);
                }
                IpcMessage::ToggleShelf => self.ipc_broadcaster.broadcast(&IpcMessage::ToggleShelf),
                IpcMessage::FollowPointerForShelf { on } => self.follow_pointer_for_shelf(on),
                IpcMessage::SetShelfGlass { glass } => {
                    if self.shelf.glass.is_none() {
                        self.announce_control_center_glass();
                    }
                    self.shelf.glass = glass;
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::PasteIntoFocusedWindow => {
                    self.pending_paste = Some(Instant::now());
                }
                // Edición > Emojis y símbolos: lo abre el gestor del portapapeles.
                IpcMessage::ToggleEmojiPicker => {
                    self.show_emoji_picker();
                }
                IpcMessage::InsertText { text } => {
                    self.pending_text = Some((text, Instant::now()));
                }
                IpcMessage::CaptureShortcut { request_id } => self.start_shortcut_capture(request_id),
                IpcMessage::CancelShortcutCapture => self.cancel_shortcut_capture(),
                IpcMessage::AnimateRestore { window_id } => {
                    tracing::info!(
                        "📥 IPC AnimateRestore recibido para ventana id={}",
                        window_id
                    );
                    self.restore_window_by_id(window_id);
                }
                IpcMessage::RegisterDockSlot {
                    window_id,
                    x,
                    y,
                    width,
                    height,
                    dock_output,
                } => {
                    tracing::info!(
                        "📥 IPC RegisterDockSlot recibido: id={}, rect=({}, {}, {}, {})",
                        window_id,
                        x,
                        y,
                        width,
                        height
                    );
                    let dock_origin = self
                        .dock_geometry_for(dock_output.as_deref())
                        .map(|(dock_geo, _)| dock_geo.loc)
                        .unwrap_or_default();
                    let final_rect = Rectangle::new(
                        (dock_origin.x + x, dock_origin.y + y).into(),
                        (width as i32, height as i32).into(),
                    );

                    tracing::info!(
                        "🎯 Dock slot ajustado con precisión: id={}, rect={:?}",
                        window_id,
                        final_rect
                    );
                    self.dock_slots.insert(window_id, final_rect);
                    let mut windows_to_unmap = Vec::new();
                    for anim in &mut self.active_animations {
                        if anim.window_id != window_id || !anim.is_minimizing {
                            continue;
                        }

                        anim.dock_slot_rect = final_rect;
                        if anim.waiting_for_dock_slot {
                            anim.start_time = Instant::now();
                            anim.waiting_for_dock_slot = false;
                            windows_to_unmap.push(anim.window.clone());
                            tracing::info!(
                                "🎯 Destino real del Dock recibido; iniciando minimización Genie para id={}",
                                window_id
                            );
                        }
                    }
                    for window in windows_to_unmap {
                        self.space.unmap_elem(&window);
                    }
                }
                IpcMessage::ToggleCanopy => {
                    tracing::info!("📥 IPC ToggleCanopy recibido");
                    self.toggle_canopy();
                }
                IpcMessage::ToggleCanopyApps => {
                    tracing::info!("📥 IPC ToggleCanopyApps recibido");
                    self.toggle_canopy_apps();
                }
                msg @ IpcMessage::RunMenuItem { .. } => self.ipc_broadcaster.broadcast(&msg),
                IpcMessage::MenuItemsListed { list, items } => self.canopy.set_menu_items(list, items),
                IpcMessage::SwitchWorkspace { index } => {
                    tracing::info!("📥 IPC SwitchWorkspace recibido: {}", index);
                    self.switch_workspace(index);
                }
                IpcMessage::ToggleMissionControl => {
                    tracing::info!("📥 IPC ToggleMissionControl recibido");
                    self.toggle_expose(crate::expose::ExposeMode::Global);
                }
                IpcMessage::MissionControlFilter { query } => {
                    if self.expose.active {
                        self.expose.apply_filter(query);
                    }
                }
                IpcMessage::HideCanopy => {
                    self.canopy.close();
                    self.ipc_broadcaster.broadcast(&IpcMessage::HideCanopy);
                }
                IpcMessage::HideActiveWindow => {
                    tracing::info!("📥 IPC HideActiveWindow recibido");
                    self.minimize_active_window();
                }
                IpcMessage::HideApp { app_id } => {
                    tracing::info!("📥 IPC HideApp recibido para app_id='{}'", app_id);
                    self.minimize_app_windows(&app_id);
                }
                IpcMessage::QuitApp { app_id } => {
                    tracing::info!("📥 IPC QuitApp recibido para app_id='{}'", app_id);
                    self.quit_app_windows(&app_id);
                }
                IpcMessage::QuitActiveApp => {
                    tracing::info!("📥 IPC QuitActiveApp recibido");
                    self.quit_active_app();
                }
                IpcMessage::HideOtherWindows => {
                    tracing::info!("📥 IPC HideOtherWindows recibido");
                    self.minimize_other_windows();
                }
                IpcMessage::CloseActiveWindow => {
                    tracing::info!("📥 IPC CloseActiveWindow recibido");
                    self.close_active_window();
                }
                IpcMessage::PlaceActiveWindow { to } => {
                    tracing::info!("📥 IPC PlaceActiveWindow recibido: {:?}", to);
                    self.place_active_window(to);
                }
                IpcMessage::ReloadDisplaysConfig => {
                    tracing::info!("📥 IPC ReloadDisplaysConfig recibido — marcando recarga inmediata de pantallas");
                    self.pending_displays_reload = true;
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::ReloadDisplaysConfig);
                }
                IpcMessage::ReloadDisplayBrightness => {
                    self.tone.reload();
                    self.pending_brightness_reload = true;
                }
                IpcMessage::ThemeTransitionPrepared { .. } => {}
                IpcMessage::SetKeyboardLayout { layout, variant } => {
                    tracing::info!(
                        "📥 IPC SetKeyboardLayout recibido: layout='{}', variant='{}'",
                        layout,
                        variant
                    );
                    self.apply_keyboard_layout(&layout, &variant);
                }
                IpcMessage::SetInputAids { aids, zoomed } => {
                    tracing::info!("📥 IPC SetInputAids recibido: {aids:?}, zoom {zoomed:?}");
                    self.set_input_aids(aids);
                    if let Some(on) = zoomed {
                        self.zoom.show(on);
                    }
                }
                IpcMessage::SetOnScreenKeyboard { visible } => {
                    tracing::info!("📥 IPC SetOnScreenKeyboard recibido: visible={visible}");
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::SetOnScreenKeyboard { visible });
                }
                IpcMessage::SetOnScreenKeyboardGlass { glass } => {
                    if self.onscreen_keyboard_glass.is_none() {
                        self.announce_control_center_glass();
                    }
                    self.onscreen_keyboard_glass = glass;
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::InjectVirtualKey { keycode, pressed } => {
                    self.inject_virtual_key(keycode, pressed);
                }
                IpcMessage::SwitchToWindow { window_id } => {
                    tracing::info!("📥 IPC SwitchToWindow recibido para: {}", window_id);
                    self.dismiss_app_switcher_immediately();
                    self.switch_to_window(window_id);
                }
                IpcMessage::HideAppSwitcher => {
                    tracing::info!("📥 IPC HideAppSwitcher recibido");
                    self.dismiss_app_switcher_immediately();
                }
                IpcMessage::ReloadDockConfig => {
                    tracing::info!(
                        "📥 IPC ReloadDockConfig recibido — retransmitiendo a clientes shell"
                    );
                    self.reload_dock_config_fields();
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::ReloadDockConfig);
                }
                IpcMessage::ReloadMenuBarConfig => {
                    tracing::info!(
                        "📥 IPC ReloadMenuBarConfig recibido — retransmitiendo a clientes shell"
                    );
                    self.reload_control_center_config_fields();
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::ReloadMenuBarConfig);
                }
                IpcMessage::ReloadControlCenterConfig => {
                    tracing::info!(
                        "📥 IPC ReloadControlCenterConfig recibido — retransmitiendo a clientes shell"
                    );
                    self.reload_control_center_config_fields();
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::ReloadControlCenterConfig);
                }
                IpcMessage::ReloadNotificationsConfig => {
                    tracing::info!(
                        "📥 IPC ReloadNotificationsConfig recibido — retransmitiendo a clientes shell"
                    );
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::ReloadNotificationsConfig);
                }
                IpcMessage::SetControlCenterGlassRegions { regions, editing } => {
                    // Lista vacía: la barra superior se presenta o acaba de cerrar el panel.
                    if regions.is_empty() {
                        self.announce_control_center_glass();
                    }
                    self.control_center_glass_regions = regions;
                    self.control_center_editing = editing.clamp(0.0, 1.0);
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::ControlGalleryShown { shown } => {
                    self.control_gallery_closing = !shown;
                    if shown {
                        self.control_gallery_zoom = None;
                    } else {
                        self.show_windows_after_gallery(Instant::now());
                    }
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::WidgetGalleryShown { shown } => {
                    let now = Instant::now();
                    if !shown && self.widget_sheet.is_shown() {
                        self.show_windows_after_gallery(now);
                    }
                    // Al abrir, el muelle empieza cuando la ventana ya tiene contenido (`EditorLayer`).
                    if !shown {
                        self.widget_sheet.set_shown(false, now);
                    }
                    self.widget_gallery_wanted = shown;
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::WidgetGalleryAside { aside } => {
                    self.widget_sheet.set_aside(aside, Instant::now());
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::SetControlGalleryGlass { regions, clip, fade } => {
                    self.control_gallery_glass = (regions, clip, fade);
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::SetControlCenterDragGlass { region } => {
                    // Ya soltado: el control está en su sitio y la copia sobra.
                    if region.is_none() && self.dnd_drop_hold.is_some() {
                        self.clear_dnd_icon();
                    }
                    self.dnd_icon_glass = region;
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::SetControlCenterReveal { backdrop, tiles, lens, zoom } => {
                    self.control_center_zoom = f64::from(zoom).clamp(0.9, 1.1);
                    if self.control_center_reveal.0 <= 0.0 && backdrop > 0.0 {
                        self.announce_control_center_glass();
                    }
                    self.control_center_reveal = (
                        backdrop.clamp(0.0, 1.0),
                        tiles.clamp(0.0, 1.0),
                        lens.clamp(0.0, 1.0),
                    );
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::SetNotificationCenterGlassRegions { regions } => {
                    if self.notification_center_glass_regions.is_empty() {
                        self.announce_control_center_glass();
                    }
                    self.notification_center_glass_regions = regions;
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::SetDesktopWidgetGlass { output, regions, widgets, held } => {
                    if self.desktop_widgets.is_empty() {
                        self.announce_control_center_glass();
                    }
                    self.desktop_widgets.set_glass(output, regions, widgets, held);
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::SetNotificationBannerGlass { banners } => {
                    if self.notification_banner_glass.is_empty() {
                        self.announce_control_center_glass();
                    }
                    self.notification_banner_glass = banners;
                    self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
                }
                IpcMessage::ToggleAutoTiling => {
                    tracing::info!("📥 IPC ToggleAutoTiling recibido — alternando mosaico de ventanas");
                    self.toggle_auto_tiling();
                }
                IpcMessage::ToggleShowDesktop => {
                    tracing::info!("📥 IPC ToggleShowDesktop recibido — alternando mostrar escritorio");
                    self.click_desktop();
                }
                IpcMessage::ToggleNotificationCenter => {
                    tracing::info!(
                        "📥 IPC ToggleNotificationCenter recibido — retransmitiendo a clientes shell"
                    );
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::ToggleNotificationCenter);
                }
                IpcMessage::HideNotificationCenter => {
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::HideNotificationCenter);
                }
                IpcMessage::ToggleAppExpose => self.toggle_app_expose(),
                IpcMessage::SleepDisplays => self.idle.sleep_displays(),
                IpcMessage::WakeDisplays => self.glance_at_displays(),
                IpcMessage::EditControlCenter => {
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::EditControlCenter);
                }
                IpcMessage::EditWidgets => self.ipc_broadcaster.broadcast(&IpcMessage::EditWidgets),
                IpcMessage::EditDesktopWidgets => self.ipc_broadcaster.broadcast(&IpcMessage::EditDesktopWidgets),
                IpcMessage::SwallowWidget { region, output } => self.swallow_widget(region, output),
                IpcMessage::HideControlCenter => {
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::HideControlCenter);
                }
                IpcMessage::ReloadDesktopDockConfig => {
                    tracing::info!("📥 IPC ReloadDesktopDockConfig recibido");
                    self.desktop_dock_cfg = malus_de_common::config::DesktopDockConfig::load();
                    self.notify_running_apps();
                    if !self.desktop_dock_cfg.jelly_windows {
                        self.jelly.clear();
                    }
                    if !self.desktop_dock_cfg.black_hole_close_effect {
                        self.cached_close_snapshots.clear();
                        self.pending_black_holes.clear();
                    }
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::ReloadDesktopDockConfig);
                }
                IpcMessage::ReloadWallpaperConfig => {
                    tracing::info!(
                        "📥 IPC ReloadWallpaperConfig recibido — recargando fondo GPU y notificando clientes"
                    );
                    self.wallpaper_revision = self.wallpaper_revision.wrapping_add(1);
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::ReloadWallpaperConfig);
                }
                IpcMessage::ReloadInputConfig => {
                    tracing::info!("📥 IPC ReloadInputConfig recibido");
                    self.input_cfg = malus_de_common::config::InputConfig::load();
                    self.trackpad.prefs = malus_de_common::config::TrackpadPrefsConfig::load();
                    self.touch_mouse.prefs = malus_de_common::config::MousePrefsConfig::load();
                    self.reload_keyboard_prefs();
                    self.input_config_dirty = true;
                    if let Some(kb) = self.seat.get_keyboard() {
                        kb.change_repeat_info(
                            self.input_cfg.keyboard_repeat_rate.clamp(0, 100),
                            self.input_cfg.keyboard_repeat_delay_ms.clamp(150, 1500),
                        );
                    }
                    self.ipc_broadcaster
                        .broadcast(&IpcMessage::ReloadInputConfig);
                }
                msg @ (IpcMessage::PinAppToDock { .. } | IpcMessage::UnpinAppFromDock { .. }) => {
                    self.ipc_broadcaster.broadcast(&msg);
                }
                IpcMessage::StartDockIconDrag { name, icon } => {
                    let loc = self
                        .seat
                        .get_pointer()
                        .map(|p| p.current_location())
                        .unwrap_or_default();
                    self.canopy.start_dock_icon_drag(name, icon, loc);
                }
                IpcMessage::EndDockIconDrag { poof } => {
                    let loc = self.seat.get_pointer().map(|p| p.current_location());
                    self.canopy.end_dock_icon_drag(poof, loc);
                }
                IpcMessage::DockFolderPopupState { open, frameless } => {
                    // tracing::info!(
                        // "🫧 [dock-stack] IPC state open={open} frameless={frameless} (closing={:?})",
                        // self.dock_folder_popup_closing.map(|(t, _)| t.elapsed())
                    // );
                    self.dock_folder_popup_open = open;
                    self.dock_folder_popup_lost_at = None;
                    if open {
                        self.dock_folder_popup_frameless = frameless;
                        self.dock_folder_popup_closing = None;
                        self.focus_dock_keyboard(false);
                    } else {
                        if self.dock_folder_popup_closing.is_none() {
                            self.dock_folder_popup_frameless = false;
                        }
                        if !self.dock_keyboard_focus_active {
                            self.release_dock_keyboard_focus();
                        }
                    }
                }
                IpcMessage::DockFolderPopupClosing { duration_ms } => {
                    // tracing::info!(
                        // "🫧 [dock-stack] IPC closing {duration_ms} ms (closing={:?})",
                        // self.dock_folder_popup_closing.map(|(t, _)| t.elapsed())
                    // );
                    self.dock_folder_popup_open = false;
                    self.dock_folder_popup_lost_at = None;
                    let already_closing_recently = self
                        .dock_folder_popup_closing
                        .is_some_and(|(start, _)| start.elapsed() < Duration::from_millis(80));
                    if !already_closing_recently {
                        self.dock_folder_popup_closing = Some((
                            Instant::now(),
                            Duration::from_millis(u64::from(duration_ms.clamp(60, 400))),
                        ));
                    }
                    if !self.dock_keyboard_focus_active {
                        self.release_dock_keyboard_focus();
                    }
                }
                IpcMessage::ReleaseDockKeyboardFocus => {
                    self.release_dock_keyboard_focus();
                }
                IpcMessage::ConfigureUniversalControl {
                    enabled,
                    push_through_edge,
                    left_edge_device,
                    right_edge_device,
                } => {
                    self.spatial.configure_universal_control(
                        enabled,
                        push_through_edge,
                        left_edge_device,
                        right_edge_device,
                    );
                }
                IpcMessage::CreateVirtualDisplay {
                    session_id,
                    target_fingerprint,
                    width,
                    height,
                    scale,
                    fps,
                    side,
                    jpeg_quality,
                } => {
                    self.create_virtual_display(
                        session_id,
                        target_fingerprint,
                        width,
                        height,
                        scale,
                        fps,
                        side,
                        jpeg_quality,
                    );
                }
                IpcMessage::DestroyVirtualDisplay => {
                    self.destroy_virtual_display();
                }
                IpcMessage::StartRemoteWindowStream {
                    session_id,
                    target_fingerprint,
                    window_id,
                    fps,
                    jpeg_quality,
                } => {
                    self.start_remote_window_stream(
                        session_id,
                        target_fingerprint,
                        window_id,
                        fps,
                        jpeg_quality,
                    );
                }
                IpcMessage::StopRemoteWindowStream { session_id } => {
                    self.stop_remote_window_stream(&session_id);
                }
                IpcMessage::UniversalControlReleased => {
                    self.spatial.release_universal_control_capture(false);
                }
                _ => {}
            }
        }
    }

    /// Alterna Canopy vinculándolo exclusivamente al monitor donde fue invocado
    /// (el monitor bajo el cursor, o el de la ventana activa, o el primer monitor conectado).
    pub fn toggle_canopy(&mut self) {
        self.snap_layouts.close();
        if self.canopy.is_open() {
            self.canopy.close();
            return;
        }
        let output_name = self.output_for_canopy();
        tracing::info!("🔍 Abriendo Canopy en pantalla: {:?}", output_name);
        self.canopy.open_on_output(output_name);
        self.ask_for_menu_items();
    }

    /// Canopy busca también en los menús de la app activa, que los tiene la barra.
    fn ask_for_menu_items(&self) {
        if self.canopy.is_open() {
            self.ipc_broadcaster.broadcast(&malus_de_common::ipc::IpcMessage::MenuItemsWanted);
        }
    }

    /// Como [`Self::toggle_canopy`], pero con la lista de aplicaciones: es lo que hacen su icono del Dock y
    /// juntar cuatro dedos.
    pub fn toggle_canopy_apps(&mut self) {
        self.snap_layouts.close();
        let output_name = self.output_for_canopy();
        self.canopy.toggle_apps_on_output(output_name);
        self.ask_for_menu_items();
    }

    fn output_for_canopy(&self) -> Option<String> {
        let pointer_loc = self.seat.get_pointer().map(|p| p.current_location());
        pointer_loc
            .and_then(|pt| {
                self.space
                    .outputs()
                    .find(|o| {
                        self.space
                            .output_geometry(o)
                            .map(|g| g.to_f64().contains(pt))
                            .unwrap_or(false)
                    })
                    .map(|o| o.name())
            })
            .or_else(|| {
                self.get_active_window()
                    .and_then(|w| self.space.outputs_for_element(&w).into_iter().next())
                    .map(|o| o.name())
            })
            .or_else(|| self.space.outputs().next().map(|o| o.name()))
    }

    /// Devuelve la geometría lógica del monitor en el que Canopy está abierto actualmente.
    pub fn canopy_output_geometry(&self) -> Option<Rectangle<i32, Logical>> {
        if let Some(target_name) = self.canopy.active_output_name() {
            if let Some(out) = self.space.outputs().find(|o| o.name() == target_name) {
                if let Some(geo) = self.space.output_geometry(out) {
                    return Some(geo);
                }
            }
        }
        self.primary_output()
            .and_then(|o| self.space.output_geometry(&o))
    }

    /// Cambia la distribución de teclado XKB en vivo para toda la sesión Wayland y persiste en input.toml
    pub fn apply_keyboard_layout(&mut self, layout: &str, variant: &str) {
        let mut input_cfg = malus_de_common::config::InputConfig::load();
        input_cfg.keyboard_layout = layout.to_string();
        input_cfg.keyboard_variant = variant.to_string();
        let _ = input_cfg.save();
        self.input_cfg.keyboard_layout.clone_from(&input_cfg.keyboard_layout);
        self.input_cfg.keyboard_variant.clone_from(&input_cfg.keyboard_variant);
        self.set_keyboard_layout(&input_cfg);
    }

    /// Aplica a la sesión la distribución de `input_cfg` y avisa al shell, sin tocar el disco.
    pub fn set_keyboard_layout(&mut self, input_cfg: &malus_de_common::config::InputConfig) {
        if let Some(kb) = self.seat.get_keyboard() {
            let xkb_config = smithay::input::keyboard::XkbConfig {
                rules: "",
                model: &input_cfg.keyboard_model,
                layout: &input_cfg.keyboard_layout,
                variant: &input_cfg.keyboard_variant,
                options: input_cfg.keyboard_options.clone(),
            };
            match kb.set_xkb_config(self, xkb_config) {
                Ok(()) => {
                    tracing::info!(
                        "⌨️ Distribución de teclado XKB aplicada en vivo: layout='{}' ({}), variant='{}'",
                        input_cfg.keyboard_layout,
                        input_cfg.layout_display_name(),
                        input_cfg.keyboard_variant
                    );
                }
                Err(e) => {
                    tracing::error!(
                        "❌ Error aplicando distribución XKB '{}': {:?}",
                        input_cfg.keyboard_layout,
                        e
                    );
                }
            }
        }

        self.ipc_broadcaster
            .broadcast(&IpcMessage::KeyboardLayoutChanged {
                layout: input_cfg.keyboard_layout.clone(),
                variant: input_cfg.keyboard_variant.clone(),
            });
    }

    pub fn get_active_window(&self) -> Option<smithay::desktop::Window> {
        if let Some(kb) = self.seat.get_keyboard() {
            if let Some(active_surf) =
                self.effective_active_window_surface(kb.current_focus().as_ref())
            {
                if let Some(win) = self.window_for_surface(&active_surf) {
                    return Some(win);
                }
            }
        }
        self.space.elements().rfind(|w| !crate::shield::is_shield_window(w)).cloned()
    }

    /// Geometría lógica (relativa a su salida) de la ventana de aplicación con el foco de teclado.
    pub fn focused_window_geometry(&self) -> Option<malus_de_common::ipc::WindowGeometry> {
        let kb = self.seat.get_keyboard()?;
        let focused = kb.current_focus()?;
        let win_surf = self.space_window_surface_for(&focused)?;
        let win = self.window_for_surface(&win_surf)?;
        let geo = self.space.element_geometry(&win)?;
        let output = self.space.outputs_for_element(&win).into_iter().next()?;
        let out_geo = self.space.output_geometry(&output)?;
        Some(malus_de_common::ipc::WindowGeometry {
            output: output.name(),
            x: geo.loc.x - out_geo.loc.x,
            y: geo.loc.y - out_geo.loc.y,
            width: geo.size.w,
            height: geo.size.h,
            app_id: self.focused_window_app_id(),
        })
    }

    /// Devuelve el `app_id` (Wayland) o `WM_CLASS` (XWayland) de la ventana de aplicación que
    /// tiene actualmente el foco de teclado, o `None` si el foco está en el escritorio/capa shell.
    pub fn focused_window_app_id(&self) -> Option<String> {
        let kb = self.seat.get_keyboard()?;
        let focused = kb.current_focus()?;
        let win_surf = self.space_window_surface_for(&focused)?;
        let win = self.window_for_surface(&win_surf)?;
        if let Some(id) = app_id_for_surface(&win_surf) {
            if !id.trim().is_empty() {
                return Some(id);
            }
        }
        if let Some(x11) = win.x11_surface() {
            let cls = x11.class();
            if !cls.trim().is_empty() {
                return Some(cls);
            }
        }
        None
    }

    fn close_button_offset_for_app_id(
        app_id: Option<&str>,
        is_firefox: bool,
        uses_ssd: bool,
    ) -> (f64, f64) {
        Self::known_close_button_offset(app_id, is_firefox, uses_ssd).unwrap_or((21.0, 23.0))
    }

    /// Centro del botón de cerrar, si se sabe dónde lo pone esa aplicación.
    fn known_close_button_offset(
        app_id: Option<&str>,
        is_firefox: bool,
        uses_ssd: bool,
    ) -> Option<(f64, f64)> {
        if uses_ssd {
            return Some((crate::ssd::BTN_CLOSE_X, crate::ssd::BTN_Y));
        }
        let app_lower = app_id.unwrap_or("").trim().to_ascii_lowercase();
        // Medidos en pantalla: cambian si cambia el semáforo o el margen de la barra de cada una.
        if app_lower == "dev.malus.passwords" || app_lower == "dev.malus.preview" || app_lower == "dev.malus.notes" {
            return Some((25.0, 26.0));
        }
        if app_lower == "dev.malus.branches"
            || app_lower == "dev.malus.settings"
            || app_lower == "dev.malus.clipboard"
            || app_lower == "dev.malus.store"
            || app_lower == "dev.malus.terminal"
        {
            return Some((23.0, 26.0));
        }
        if app_lower.contains("antigravity")
            || app_lower == "code"
            || app_lower.contains("vscode")
            || app_lower.contains("codium")
            || app_lower.contains("cursor")
        {
            return Some((21.0, 17.5));
        }
        if is_firefox {
            return Some((23.0, 18.0));
        }
        None
    }

    /// Dónde se abre el Hoyo Negro al pulsar el botón de cerrar: en su `center` si el clic ha caído sobre
    /// él. Más lejos, el botón está en otro sitio y la mejor pista es el clic.
    fn close_click_origin(
        click: Point<f64, Logical>,
        center: Point<f64, Logical>,
        is_known: bool,
    ) -> Point<f64, Logical> {
        let reach = if is_known { CLOSE_CLICK_REACH } else { CLOSE_CLICK_REACH_GUESSED };
        let off = click - center;
        if off.x.hypot(off.y) <= reach { center } else { click }
    }

    fn close_button_center_logical(
        &self,
        window: &smithay::desktop::Window,
        loc: Point<i32, Logical>,
        uses_ssd: bool,
        is_fullscreen: bool,
        buttons_right: bool,
    ) -> Point<f64, Logical> {
        let top_y = if uses_ssd && !is_fullscreen {
            (loc.y - crate::ssd::SSD_TITLEBAR_HEIGHT) as f64
        } else {
            loc.y as f64
        };
        let app_id = window.wl_surface().and_then(|s| toplevel_info(&s).0);
        let learned = if !uses_ssd {
            app_id.as_deref().and_then(|id| {
                let key = id.trim().to_ascii_lowercase();
                if key.is_empty() {
                    None
                } else {
                    self.learned_close_button_offsets
                        .get(&(key, buttons_right))
                        .copied()
                }
            })
        } else {
            None
        };
        let (dx, dy) = learned.unwrap_or_else(|| {
            Self::close_button_offset_for_app_id(
                app_id.as_deref(),
                is_firefox_window(window),
                uses_ssd,
            )
        });
        let x = if buttons_right {
            let win_w = window.geometry().size.w.max(0) as f64;
            if win_w > dx {
                loc.x as f64 + (win_w - dx)
            } else {
                loc.x as f64 + dx
            }
        } else {
            loc.x as f64 + dx
        };
        Point::from((x, top_y + dy))
    }

    fn record_close_button_hint(&mut self, window: &smithay::desktop::Window) {
        let Some(surf) = window.wl_surface() else {
            return;
        };
        let Some(loc) = self.space.element_location(window) else {
            return;
        };
        let uses_ssd = window_uses_ssd(window);
        let is_fullscreen = window
            .toplevel()
            .map(|t| t.current_state().states.contains(XdgState::Fullscreen))
            .or_else(|| window.x11_surface().map(|x| x.is_fullscreen()))
            .unwrap_or(false);
        let origin = self.close_button_center_logical(
            window,
            loc,
            uses_ssd,
            is_fullscreen,
            self.ssd.buttons_right,
        );
        self.close_button_hints.insert(
            surf.into_owned(),
            (origin, Instant::now(), BlackHoleCloseReason::CompositorClose),
        );
    }

    pub fn enqueue_black_hole_for_closing_window(
        &mut self,
        win: &smithay::desktop::Window,
        surf: &WlSurface,
        is_fullscreen: bool,
        is_active: bool,
    ) {
        // Modales (ADR 0021): zoom corto de cierre, nunca Agujero Negro, se cierren como se
        // cierren. Mismo criterio que la apertura (`sync_quicklook_zooms`).
        if Self::is_modal_window(win) {
            self.enqueue_modal_close(win, surf, is_fullscreen, is_active);
            return;
        }
        let hint_entry = self.close_button_hints.remove(surf);
        let (surf_app_id, surf_title) = toplevel_info(surf);
        let fresh_hint = hint_entry.and_then(|(hint_pt, hint_at, reason)| {
            if hint_at.elapsed() <= reason.max_hint_age() {
                Some((hint_pt, reason))
            } else {
                None
            }
        });
        let play_black_hole = !is_reduced_motion()
            && self.desktop_dock_cfg.black_hole_close_effect
            && should_play_black_hole_for_close(
                surf_app_id.as_deref(),
                surf_title.as_deref(),
                fresh_hint.map(|(_, r)| r),
            );
        let geo = win.geometry();
        if play_black_hole
            && !self.expose.active
            && !self.minimized_windows.contains_key(surf)
            && geo.size.w >= 80
            && geo.size.h >= 48
        {
            if let Some(loc) = self.space.element_location(win) {
                let uses_ssd = window_uses_ssd(win);
                let fallback_origin = self.close_button_center_logical(
                    win,
                    loc,
                    uses_ssd,
                    is_fullscreen,
                    self.ssd.buttons_right,
                );
                let (origin_logical, origin_source) = match fresh_hint {
                    Some((hint_pt, BlackHoleCloseReason::CompositorClose)) => {
                        (hint_pt, "compositor-close")
                    }
                    Some((hint_pt, BlackHoleCloseReason::CsdCloseClick)) => {
                        let is_known = Self::known_close_button_offset(
                            surf_app_id.as_deref(),
                            is_firefox_window(win),
                            uses_ssd,
                        )
                        .is_some();
                        let origin = Self::close_click_origin(hint_pt, fallback_origin, is_known);
                        // Solo se aprende de un clic cuando no se sabía dónde está el botón.
                        if !is_known && origin == hint_pt {
                            let rel_x = hint_pt.x - loc.x as f64;
                            let rel_y = hint_pt.y - loc.y as f64;
                            let is_dialog = Self::is_dialog_or_modal_window(win);
                            if let Some(is_right) = Self::is_in_csd_close_zone_for(
                                rel_x,
                                rel_y,
                                geo.size.w as f64,
                                is_dialog,
                                self.ssd.buttons_right,
                            ) {
                                if let Some(app_id) = surf_app_id.as_deref() {
                                    let key = app_id.trim().to_ascii_lowercase();
                                    if !key.is_empty() {
                                        let dx = if is_right {
                                            (geo.size.w as f64 - rel_x).clamp(4.0, 72.0)
                                        } else {
                                            rel_x.clamp(4.0, 72.0)
                                        };
                                        let dy = rel_y.clamp(4.0, 56.0);
                                        self.learned_close_button_offsets
                                            .insert((key, is_right), (dx, dy));
                                    }
                                }
                            }
                        }
                        (origin, "csd-close-click")
                    }
                    Some((hint_pt, BlackHoleCloseReason::CancelAction)) => (hint_pt, "cancel"),
                    _ => (fallback_origin, "default-close"),
                };

                let cached_layers = self
                    .cached_close_snapshots
                    .remove(surf)
                    .map(|(layers, _)| layers)
                    .or_else(|| {
                        self.renderer_context_id.clone().map(|ctx_id| {
                            crate::black_hole::capture_surface_tree_snapshot(surf, ctx_id)
                        })
                    })
                    .unwrap_or_default();

                tracing::info!(
                    "🕳️ [BlackHole] Encolando cierre de '{}' ({}x{}, origin=({:.1},{:.1}) [{}], loc=({},{}), cached_layers={})",
                    window_title_for_ssd(win),
                    geo.size.w,
                    geo.size.h,
                    origin_logical.x,
                    origin_logical.y,
                    origin_source,
                    loc.x,
                    loc.y,
                    cached_layers.len()
                );

                let flags = WindowRenderFlags::from_window(win, surf);
                self.pending_black_holes
                    .push(crate::black_hole::PendingBlackHoleClose {
                        effect: crate::black_hole::CloseEffect::BlackHole,
                        surface: surf.clone(),
                        geometry: geo,
                        location: loc,
                        origin_logical,
                        uses_ssd,
                        is_fullscreen,
                        is_active,
                        is_firefox: is_firefox_window(win),
                        is_translucent: is_translucent_window(win),
                        is_branches: flags.is_branches,
                        is_full_translucent: flags.is_full_translucent,
                        is_terminal: flags.is_terminal,
                        custom_corner_radius: None,
                        blur_insets: (0, 0, 0, 0),
                        on_screen: None,
                        title: window_title_for_ssd(win),
                        cached_layers,
                    });
            }
        } else if !is_reduced_motion()
            && self.desktop_dock_cfg.black_hole_close_effect
            && !self.expose.active
            && !self.minimized_windows.contains_key(surf)
        {
            tracing::debug!(
                "🕳️ [BlackHole] Omitiendo efecto al cerrar '{}' (razón={:?})",
                window_title_for_ssd(win),
                fresh_hint.map(|(_, r)| r)
            );
        }
        self.cached_close_snapshots.remove(surf);
        self.close_button_hints
            .retain(|_, (_, at, _)| at.elapsed() < std::time::Duration::from_secs(10));
    }

    /// Encola el zoom de cierre de un modal sobre su última captura. Si aún se estaba abriendo,
    /// parte de la escala y opacidad visibles ahora.
    fn enqueue_modal_close(
        &mut self,
        win: &smithay::desktop::Window,
        surf: &WlSurface,
        is_fullscreen: bool,
        is_active: bool,
    ) {
        let now = Instant::now();
        let from = self
            .window_final_zoom_rect(win)
            .and_then(|r| self.quicklook_zooms.get(surf).and_then(|z| z.frame(r, now)))
            .map_or((1.0, 1.0), |f| (f.k, f.alpha));
        self.quicklook_zooms.remove(surf);
        self.close_button_hints.remove(surf);
        let cached_layers = self
            .cached_close_snapshots
            .remove(surf)
            .map(|(layers, _)| layers)
            .or_else(|| {
                self.renderer_context_id
                    .clone()
                    .map(|ctx_id| crate::black_hole::capture_surface_tree_snapshot(surf, ctx_id))
            })
            .unwrap_or_default();
        let geo = win.geometry();
        // Las alertas de macOS desaparecen de golpe.
        let visible = !is_alert_window(win) && from.1 > 0.001 && !self.expose.active && !self.minimized_windows.contains_key(surf);
        if let (true, Some(loc)) = (visible, self.space.element_location(win)) {
            let flags = WindowRenderFlags::from_window(win, surf);
            self.pending_black_holes.push(crate::black_hole::PendingBlackHoleClose {
                effect: crate::black_hole::CloseEffect::ModalZoom {
                    from_k: from.0,
                    from_alpha: from.1,
                    reduced_motion: is_reduced_motion(),
                },
                surface: surf.clone(),
                geometry: geo,
                location: loc,
                origin_logical: Point::from((
                    loc.x as f64 + geo.size.w as f64 / 2.0,
                    loc.y as f64 + geo.size.h as f64 / 2.0,
                )),
                // La captura incluye la barra SSD, así que se encoge con el resto.
                uses_ssd: window_uses_ssd(win),
                is_fullscreen,
                is_active,
                is_firefox: is_firefox_window(win),
                is_translucent: is_translucent_window(win),
                is_branches: flags.is_branches,
                is_full_translucent: flags.is_full_translucent,
                        is_terminal: flags.is_terminal,
                custom_corner_radius: None,
                blur_insets: (0, 0, 0, 0),
                on_screen: None,
                title: window_title_for_ssd(win),
                cached_layers,
            });
        }
        self.close_button_hints
            .retain(|_, (_, at, _)| at.elapsed() < std::time::Duration::from_secs(10));
    }

    /// Modal para la animación estándar de apertura y cierre (ADR 0021, sección 2): solo lo que
    /// el cliente declara (padre Wayland, transitoria/modal/diálogo X11 o `app_id` de diálogo
    /// propio). A diferencia de [`Self::is_dialog_or_modal_window`], sin criterio de tamaño:
    /// una ventana normal pequeña no se anima como diálogo.
    pub(crate) fn is_modal_window(window: &smithay::desktop::Window) -> bool {
        // Padre (`set_parent`) o marca modal de `xdg-dialog-v1`.
        let has_parent = window
            .toplevel()
            .is_some_and(|t| t.parent().is_some() || toplevel_is_modal(t.wl_surface()));
        let x11_modal = window.x11_surface().is_some_and(crate::backend::xwayland::is_modal);
        let (app_id, title) = window
            .wl_surface()
            .map(|s| (app_id_for_surface(&s).unwrap_or_default(), toplevel_info(&s).1.unwrap_or_default()))
            .unwrap_or_default();
        is_modal_props(has_parent, x11_modal, &app_id, &title)
    }

    /// Determina si una ventana corresponde a un diálogo/modal donde los botones de acción
    /// (Aceptar, Guardar, Abrir, Aplicar, etc.) o `Enter`/`Espacio` confirman una operación
    /// y deben cerrarla sin efecto Hoyo Negro.
    fn is_dialog_or_modal_window(window: &smithay::desktop::Window) -> bool {
        if window.toplevel().is_some_and(|t| t.parent().is_some()) {
            return true;
        }
        if window
            .x11_surface()
            .is_some_and(crate::backend::xwayland::is_dialog_or_transient)
        {
            return true;
        }
        let app_id = window
            .wl_surface()
            .and_then(|s| app_id_for_surface(&s))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if is_modal_app_id(&app_id) {
            return true;
        }
        let is_terminal = app_id.contains("ptyxis")
            || app_id.contains("terminal")
            || app_id.contains("alacritty")
            || app_id.contains("kitty")
            || app_id.contains("foot")
            || app_id.contains("wezterm")
            || app_id.contains("konsole")
            || app_id.contains("ghostty");
        if is_terminal {
            return false;
        }
        let geo = window.geometry();
        geo.size.w > 0 && geo.size.h > 0 && geo.size.w <= 680 && geo.size.h <= 460
    }

    /// Registra que el usuario pulsó `Ctrl+W` / `Ctrl+Q` sobre la ventana activa para cerrarla,
    /// sobrescribiendo cualquier supresión previa de botón de acción.
    pub fn record_keyboard_close_hint_for_active_window(&mut self) {
        if let Some(win) = self.get_active_window() {
            self.record_close_button_hint(&win);
        }
    }

    /// Registra que el usuario pulsó `Escape` sobre la ventana activa para cancelar/descartar
    /// un diálogo o ventana sin ejecutar acción.
    pub fn record_escape_cancel_hint(&mut self) {
        if let Some(win) = self.get_active_window() {
            let Some(surf) = win.wl_surface() else {
                return;
            };
            let Some(loc) = self.space.element_location(&win) else {
                return;
            };
            let uses_ssd = window_uses_ssd(&win);
            let is_fullscreen = win
                .toplevel()
                .map(|t| t.current_state().states.contains(XdgState::Fullscreen))
                .or_else(|| win.x11_surface().map(|x| x.is_fullscreen()))
                .unwrap_or(false);
            let origin = self.close_button_center_logical(
                &win,
                loc,
                uses_ssd,
                is_fullscreen,
                self.ssd.buttons_right,
            );
            self.close_button_hints.insert(
                surf.into_owned(),
                (origin, Instant::now(), BlackHoleCloseReason::CancelAction),
            );
        }
    }

    /// Si la ventana activa es un modal/diálogo, registra que `Enter`/`Espacio` confirma una acción
    /// (suprimiendo el efecto Hoyo Negro al cerrarse); en ventanas normales (p. ej. terminal con `exit`)
    /// solo limpia hints previos para permitir el cierre normal con Hoyo Negro.
    pub fn record_action_confirm_key_hint(&mut self) {
        if let Some(win) = self.get_active_window() {
            let Some(surf) = win.wl_surface() else {
                return;
            };
            if Self::is_dialog_or_modal_window(&win) {
                let origin = self
                    .space
                    .element_location(&win)
                    .map(|loc| {
                        let geo = win.geometry();
                        Point::from((
                            loc.x as f64 + geo.size.w as f64 * 0.5,
                            loc.y as f64 + geo.size.h as f64 * 0.5,
                        ))
                    })
                    .unwrap_or_else(|| Point::from((0.0, 0.0)));
                self.close_button_hints.insert(
                    surf.into_owned(),
                    (
                        origin,
                        Instant::now(),
                        BlackHoleCloseReason::ActionConfirmSuppress,
                    ),
                );
            } else {
                self.close_button_hints.remove(surf.as_ref());
            }
        }
    }

    #[cfg(test)]
    fn is_in_csd_close_zone(rel_x: f64, rel_y: f64, win_w: f64) -> Option<bool> {
        Self::is_in_csd_close_zone_for(rel_x, rel_y, win_w, false, false)
    }

    /// Determina si una coordenada relativa `(rel_x, rel_y)` dentro de una ventana CSD de ancho `win_w`
    /// cae dentro de la zona superior de botones de cierre (izquierda o derecha).
    fn is_in_csd_close_zone_for(
        rel_x: f64,
        rel_y: f64,
        win_w: f64,
        is_dialog: bool,
        buttons_right: bool,
    ) -> Option<bool> {
        if !(0.0..=56.0).contains(&rel_y) {
            return None;
        }
        let edge_span = 72.0_f64.min((win_w * 0.35).max(48.0));
        if (!is_dialog || !buttons_right) && (0.0..=edge_span).contains(&rel_x) {
            return Some(false);
        }
        if (!is_dialog || buttons_right)
            && win_w >= edge_span
            && rel_x >= (win_w - edge_span)
            && rel_x <= win_w
        {
            return Some(true);
        }
        None
    }

    /// Clasifica un clic sobre una ventana para determinar si corresponde al botón cerrar / cancelar
    /// (habilitando el efecto Hoyo Negro en ese punto), a un botón de acción dentro de un modal
    /// (suprimiendo el Hoyo Negro) o a contenido normal de una ventana principal (`None`).
    pub fn classify_window_click_close_reason(
        rel_x: f64,
        rel_y: f64,
        win_w: f64,
        win_h: f64,
        uses_ssd: bool,
        is_dialog: bool,
        buttons_right: bool,
    ) -> Option<BlackHoleCloseReason> {
        if !uses_ssd
            && Self::is_in_csd_close_zone_for(rel_x, rel_y, win_w, is_dialog, buttons_right)
                .is_some()
        {
            return Some(BlackHoleCloseReason::CsdCloseClick);
        }
        if is_dialog && win_w >= 80.0 && win_h >= 60.0 {
            let footer_top = (win_h - 84.0).max(win_h * 0.55);
            if rel_y >= footer_top && rel_y <= win_h && rel_x >= 0.0 && rel_x < win_w * 0.50 {
                return Some(BlackHoleCloseReason::CancelAction);
            }
            if !uses_ssd
                && (0.0..=56.0).contains(&rel_y)
                && (0.0..=(120.0_f64.min(win_w * 0.42))).contains(&rel_x)
            {
                return Some(BlackHoleCloseReason::CancelAction);
            }
            // Cualquier otro clic dentro del modal (botón Aceptar/Guardar/Abrir/Eliminar/Aplicar
            // o botón de acción en el cuerpo) suprime el efecto Hoyo Negro si ese clic cierra el modal.
            return Some(BlackHoleCloseReason::ActionConfirmSuppress);
        }
        None
    }

    pub fn record_csd_close_click_hint(
        &mut self,
        window: &smithay::desktop::Window,
        click_pt: Point<f64, Logical>,
    ) {
        let Some(surf) = window.wl_surface() else {
            return;
        };
        let Some(win_loc) = self.space.element_location(window) else {
            return;
        };
        let geo = window.geometry();
        let uses_ssd = window_uses_ssd(window);
        let is_dialog = Self::is_dialog_or_modal_window(window);
        let rel_x = click_pt.x - win_loc.x as f64;
        let rel_y = click_pt.y - win_loc.y as f64;

        if let Some(reason) = Self::classify_window_click_close_reason(
            rel_x,
            rel_y,
            geo.size.w as f64,
            geo.size.h as f64,
            uses_ssd,
            is_dialog,
            self.ssd.buttons_right,
        ) {
            self.close_button_hints
                .insert(surf.into_owned(), (click_pt, Instant::now(), reason));
        } else {
            self.close_button_hints.remove(surf.as_ref());
        }
    }

    pub fn close_active_window(&mut self) {
        if let Some(win) = self.get_active_window() {
            self.record_close_button_hint(&win);
            if let Some(toplevel) = win.toplevel() {
                tracing::info!("📤 Cerrando ventana activa vía toplevel.send_close()");
                toplevel.send_close();
            } else if let Some(x11) = win.x11_surface() {
                tracing::info!("📤 Cerrando ventana X11 activa vía x11.close()");
                let _ = x11.close();
            }
        }
    }

    pub fn minimize_active_window(&mut self) {
        if let Some(win) = self.get_active_window() {
            if let Some(toplevel) = win.toplevel().cloned() {
                tracing::info!("📤 Minimizando ventana activa vía minimize_toplevel()");
                self.minimize_toplevel(&toplevel);
            }
        }
    }

    pub fn minimize_app_windows(&mut self, app_id: &str) {
        let needle = app_id.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return;
        }
        let toplevels_to_hide: Vec<ToplevelSurface> = self
            .space
            .elements()
            .filter_map(|win| {
                let surf = win.wl_surface()?;
                let (win_app_id, win_title) = toplevel_info(surf.as_ref());
                let matches = win_app_id
                    .as_deref()
                    .map(|id| id.trim().to_ascii_lowercase())
                    .is_some_and(|id| id == needle || id.contains(&needle))
                    || win_title
                        .as_deref()
                        .map(|t| t.trim().to_ascii_lowercase())
                        .is_some_and(|t| t == needle);
                if matches {
                    win.toplevel().cloned()
                } else {
                    None
                }
            })
            .collect();
        for toplevel in toplevels_to_hide {
            self.minimize_toplevel(&toplevel);
        }
    }

    pub fn quit_app_windows(&mut self, app_id: &str) {
        let needle = app_id.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return;
        }
        self.close_all_windows_where(|win_app_id, win_title| {
            win_app_id.is_some_and(|id| id == needle || id.contains(&needle))
                || win_title.is_some_and(|t| t == needle)
        });
    }

    /// «Salir» de la app activa (`Super + Q` y el menú de la app): cierra todas sus ventanas, no
    /// solo la activa. Una ventana sin `app_id` se cierra sola.
    pub fn quit_active_app(&mut self) {
        let app = self
            .get_active_window()
            .and_then(|win| toplevel_info(win.wl_surface()?.as_ref()).0)
            .map(|id| main_app_id(&id.trim().to_ascii_lowercase()).to_string())
            .filter(|id| !id.is_empty());
        match app {
            Some(app) => {
                self.close_all_windows_where(|id, _| id.is_some_and(|id| belongs_to_app(id, &app)))
            }
            None => self.close_active_window(),
        }
    }

    /// Pide cerrar las ventanas cuyo `app_id` y título (en minúsculas) cumplan `wanted`: las del
    /// escritorio actual, las de los demás y las minimizadas.
    fn close_all_windows_where(&mut self, wanted: impl Fn(Option<&str>, Option<&str>) -> bool) {
        let matches_window = |win: &smithay::desktop::Window| {
            win.wl_surface().is_some_and(|surf| {
                let (id, title) = toplevel_info(surf.as_ref());
                let lower = |s: Option<String>| s.map(|s| s.trim().to_ascii_lowercase());
                wanted(lower(id).as_deref(), lower(title).as_deref())
            })
        };
        let windows_to_close: Vec<smithay::desktop::Window> = self
            .space
            .elements()
            .chain(self.minimized_windows.values().map(|(win, _)| win))
            .chain(self.workspaces.hidden_windows())
            .filter(|win| matches_window(win))
            .cloned()
            .collect();

        for win in windows_to_close {
            self.record_close_button_hint(&win);
            if let Some(toplevel) = win.toplevel() {
                toplevel.send_close();
            } else if let Some(x11) = win.x11_surface() {
                let _ = x11.close();
            }
        }
    }

    pub fn minimize_other_windows(&mut self) {
        let Some(active) = self.get_active_window() else {
            return;
        };
        let active_surface = active.wl_surface().map(|s| s.into_owned());
        let active_app_id = active_surface
            .as_ref()
            .and_then(|s| toplevel_info(s).0)
            .map(|id| id.trim().to_ascii_lowercase())
            .filter(|id| !id.is_empty());

        let toplevels_to_hide: Vec<ToplevelSurface> = self
            .space
            .elements()
            .filter_map(|win| {
                let surf = win.wl_surface()?;
                if active_surface.as_ref() == Some(surf.as_ref()) {
                    return None;
                }
                if let Some(ref keep_app) = active_app_id {
                    if let Some(other_app) = toplevel_info(surf.as_ref()).0 {
                        if other_app.trim().to_ascii_lowercase() == *keep_app {
                            return None;
                        }
                    }
                }
                win.toplevel().cloned()
            })
            .collect();

        for toplevel in toplevels_to_hide {
            self.minimize_toplevel(&toplevel);
        }
    }

    /// Indica si `popup` es una hoja modal persistente anclada a una ventana (como
    /// «Personalizar barra de herramientas…» en Branches) que no debe cerrarse automáticamente
    /// al hacer clic fuera de ella, sino únicamente cuando la propia aplicación la cierra.
    fn is_persistent_modal_sheet_popup(&self, popup: &PopupSurface) -> bool {
        let geo = popup.with_pending_state(|s| s.geometry);
        if geo.size.w < crate::backend::WINDOW_MODAL_SHEET_POPUP_MIN_WIDTH_LOGICAL as i32 {
            return false;
        }
        let kind = PopupKind::Xdg(popup.clone());
        let is_top_level_popup = crate::backend::popup_nesting_depth(&kind) == 0;
        let root_is_window = find_popup_root_surface(&kind)
            .is_ok_and(|root| self.window_for_surface(&root).is_some());
        is_top_level_popup && root_is_window
    }

    pub fn dismiss_all_popups(&mut self) {
        let has_persistent_sheet = self
            .active_popups
            .iter()
            .any(|p| self.is_persistent_modal_sheet_popup(p));
        if let Some(mut grab) = self.popup_grab.take() {
            if !has_persistent_sheet {
                let _ = grab.ungrab(smithay::desktop::PopupUngrabStrategy::All);
            }
        }
        if self.active_popups.is_empty() {
            return;
        }
        tracing::info!("🧹 Descartando {} popups activos", self.active_popups.len());
        // tracing::info!(
            // "🫧 [dock-stack] dismiss: open={} closing={:?} lost={:?}",
            // self.dock_folder_popup_open,
            // self.dock_folder_popup_closing.map(|(t, d)| (t.elapsed(), d)),
            // self.dock_folder_popup_lost_at.map(|(t, f)| (t.elapsed(), f)),
        // );
        let closing_in_grace = self
            .dock_folder_popup_closing
            .is_some_and(|(start, dur)| start.elapsed() < dur + Duration::from_millis(120));
        let mut keep_popups: Vec<PopupSurface> = Vec::new();
        let mut notify_dock_folder_close = false;
        let mut force_notify_dock_cleanup = false;
        let active = std::mem::take(&mut self.active_popups);
        for popup in active.into_iter().rev() {
            if self.is_persistent_modal_sheet_popup(&popup) {
                keep_popups.push(popup);
                continue;
            }
            let is_dock_popup = find_popup_root_surface(&PopupKind::Xdg(popup.clone()))
                .is_ok_and(|root| self.dock_layer_surfaces.iter().any(|s| s == &root));
            if is_dock_popup && (self.dock_folder_popup_open || closing_in_grace) {
                if self.dock_folder_popup_open {
                    notify_dock_folder_close = true;
                }
                keep_popups.push(popup);
                continue;
            }
            if is_dock_popup && self.dock_folder_popup_closing.is_some() {
                self.dock_folder_popup_closing = None;
                force_notify_dock_cleanup = true;
            }
            let _ = popup.send_popup_done();
            if let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(popup.clone())) {
                let _ = PopupManager::dismiss_popup(&root, &PopupKind::Xdg(popup));
            }
        }
        if notify_dock_folder_close {
            self.dock_folder_popup_open = false;
            self.dock_folder_popup_closing =
                Some((Instant::now(), Duration::from_millis(210)));
            self.ipc_broadcaster
                .broadcast(&IpcMessage::DismissDockFolderPopup);
        } else if force_notify_dock_cleanup {
            self.dock_folder_popup_open = false;
            self.ipc_broadcaster
                .broadcast(&IpcMessage::DismissDockFolderPopup);
        }
        keep_popups.reverse();
        self.active_popups = keep_popups;
        self.popups.cleanup();
    }

    /// Tras entregar una pulsación dentro del popup con grab, reinstala su grab de puntero con el
    /// serial de esa pulsación. Así `wl_data_device.start_drag`, que el cliente manda con ese
    /// serial, pasa la comprobación de Smithay y se puede arrastrar desde un menú emergente.
    pub fn rearm_popup_pointer_grab(&mut self, serial: Serial) {
        let Some(popup_grab) = self.popup_grab.clone() else {
            return;
        };
        if popup_grab.has_ended() {
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        // Si la pulsación cerró el popup o la tomó otro grab, no hay nada que renovar.
        let Some(current) = self.popup_pointer_serial else {
            return;
        };
        if current == serial || !pointer.has_grab(current) || !self.popup_holds_pointer() {
            return;
        }
        let in_popup_client = pointer
            .current_focus()
            .zip(popup_grab.current_grab())
            .is_some_and(|(focus, grabbed)| focus.id().same_client_as(&grabbed.id()));
        if !in_popup_client {
            return;
        }
        self.popup_pointer_rearming = true;
        pointer.set_grab(
            self,
            crate::grabs::RearmablePopupPointerGrab::new(&popup_grab),
            serial,
            smithay::input::pointer::Focus::Keep,
        );
        self.popup_pointer_rearming = false;
        self.popup_pointer_serial = Some(serial);
    }

    /// Libera grabs de popup (cuando el clic ocurre fuera de ellos) o grabs residuales antes de
    /// aplicar el foco a la ventana o superficie objetivo.
    pub fn prepare_pointer_press_grabs(
        &mut self,
        clicked_on_popup: bool,
        serial: Serial,
        time_msec: u32,
    ) {
        let has_any_popup = !self.active_popups.is_empty() || self.popup_grab.is_some();
        if !clicked_on_popup && has_any_popup {
            // Soltar primero el grab de teclado para que `PopupPointerGrab::unset` no devuelva
            // el foco a `self.root` y pise el foco de la ventana que se va a seleccionar.
            if let Some(kb) = self.seat.get_keyboard() {
                if kb.is_grabbed() {
                    kb.unset_grab(self);
                }
            }
            if let Some(pointer) = self.seat.get_pointer() {
                if pointer.is_grabbed() {
                    self.snap_preview = None;
                    pointer.unset_grab(self, serial, time_msec);
                }
            }
            self.dismiss_all_popups();
            return;
        }

        if !self.popup_grab_active() {
            if let Some(pointer) = self.seat.get_pointer() {
                if pointer.is_grabbed() {
                    self.snap_preview = None;
                    pointer.unset_grab(self, serial, time_msec);
                }
            }
            if let Some(kb) = self.seat.get_keyboard() {
                if kb.is_grabbed() {
                    kb.unset_grab(self);
                }
            }
        }
    }

    /// Indica si `surface` pertenece a `malus-top-bar` o a un popup enraizado en `malus-top-bar`.
    /// Usa la caché `topbar_layer_surfaces` para evitar bloquear `LayerMap` desde el pase de render.
    pub fn is_topbar_or_topbar_popup(&self, surface: &WlSurface) -> bool {
        if self.topbar_layer_surfaces.iter().any(|s| s == surface) {
            return true;
        }
        if let Some(popup) = self.popups.find_popup(surface) {
            if let Ok(root) = find_popup_root_surface(&popup) {
                return self.topbar_layer_surfaces.iter().any(|s| s == &root);
            }
        }
        false
    }

    fn has_live_topbar_popups(&self) -> bool {
        self.active_popups.iter().any(|popup| {
            let kind = PopupKind::Xdg(popup.clone());
            popup.alive()
                && find_popup_root_surface(&kind).is_ok_and(|root| {
                    self.topbar_layer_surfaces.iter().any(|s| s == &root)
                })
        })
    }

    fn is_dock_or_dock_popup(&self, surface: &WlSurface) -> bool {
        if self.dock_layer_surfaces.iter().any(|s| s == surface) {
            return true;
        }
        if let Some(popup) = self.popups.find_popup(surface) {
            if let Ok(root) = find_popup_root_surface(&popup) {
                return self.dock_layer_surfaces.iter().any(|s| s == &root);
            }
        }
        false
    }

    /// Concede el foco de teclado Wayland a la superficie `malus-dock` preservando la ventana
    /// activa previa para devolverle el foco al terminar la navegación por teclado o cerrar una pila.
    pub fn focus_dock_keyboard(&mut self, reveal_and_broadcast: bool) {
        self.dock_layer_surfaces.retain(|s| s.alive());
        // El teclado va al Dock principal (no a los de las pantallas secundarias).
        let primary_dock = self.dock_layer_surfaces.iter().find(|wl| {
            !self
                .secondary_dock_cache
                .values()
                .any(|(secondary, _)| secondary == *wl)
        });
        let Some(dock_surface) = primary_dock
            .cloned()
            .or_else(|| self.dock_layer_surfaces.first().cloned())
        else {
            return;
        };
        if let Some(keyboard) = self.seat.get_keyboard() {
            if let Some(current) = keyboard.current_focus() {
                if !self.is_dock_or_dock_popup(&current) {
                    if let Some(win_surf) = self.space_window_surface_for(&current) {
                        self.dock_preserved_window = Some(win_surf);
                    }
                }
            }
            let serial = smithay::utils::SERIAL_COUNTER.next_serial();
            keyboard.set_focus(self, Some(dock_surface), serial);
        }
        if reveal_and_broadcast {
            self.dock_keyboard_focus_active = true;
            if self.dock_cfg.auto_hide {
                self.ipc_broadcaster
                    .broadcast(&IpcMessage::DockAutoHideEdge {
                        active: true,
                        output: None,
                    });
            }
            self.ipc_broadcaster.broadcast(&IpcMessage::FocusDock);
        }
    }

    /// Devuelve el foco de teclado a la ventana previamente enfocada antes de entrar al Dock.
    pub fn release_dock_keyboard_focus(&mut self) {
        self.dock_keyboard_focus_active = false;
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let focused_is_dock_or_none = keyboard
            .current_focus()
            .as_ref()
            .is_none_or(|s| self.is_dock_or_dock_popup(s));
        if !focused_is_dock_or_none {
            self.dock_preserved_window = None;
            return;
        }
        let target = self
            .dock_preserved_window
            .take()
            .filter(|s| {
                s.alive()
                    && self
                        .space
                        .elements()
                        .any(|w| w.wl_surface().as_deref() == Some(s))
            })
            .or_else(|| {
                self.space
                    .elements()
                    .last()
                    .and_then(|w| w.wl_surface().map(|s| s.into_owned()))
            });
        let serial = smithay::utils::SERIAL_COUNTER.next_serial();
        keyboard.set_focus(self, target.clone(), serial);
        self.sync_window_activation(target.as_ref());
        self.notify_active_app(target.as_ref());
    }

    fn space_window_surface_for(&self, surface: &WlSurface) -> Option<WlSurface> {
        if let Some(win) = self
            .space
            .elements()
            .find(|w| w.wl_surface().as_deref() == Some(surface))
        {
            return win.wl_surface().map(|s| s.into_owned());
        }
        if let Some(popup) = self.popups.find_popup(surface) {
            if let Ok(root) = find_popup_root_surface(&popup) {
                if let Some(win) = self
                    .space
                    .elements()
                    .find(|w| w.wl_surface().as_deref() == Some(&root))
                {
                    return win.wl_surface().map(|s| s.into_owned());
                }
            }
        }
        None
    }

    fn update_topbar_preserved_window(&mut self, focused: Option<&WlSurface>) {
        if let Some(surf) = focused {
            if let Some(win_surf) = self.space_window_surface_for(surf) {
                self.topbar_preserved_window = Some(win_surf);
                return;
            }
            if self.is_topbar_or_topbar_popup(surf) {
                // Conservar la ventana activa mientras el usuario navega los menús de la Top Bar.
                if let Some(ref preserved) = self.topbar_preserved_window {
                    let still_mapped = preserved.alive()
                        && self
                            .space
                            .elements()
                            .any(|w| w.wl_surface().as_deref() == Some(preserved));
                    if !still_mapped {
                        self.topbar_preserved_window = None;
                    }
                }
                return;
            }
        }
        self.topbar_preserved_window = None;
    }

    /// Resuelve la superficie de la ventana regular que debe considerarse activa
    /// para `focused` (incluyendo popups hijos y conservación durante menús de `malus-top-bar`).
    pub fn effective_active_window_surface(&self, focused: Option<&WlSurface>) -> Option<WlSurface> {
        let surf = focused?;
        if let Some(win_surf) = self.space_window_surface_for(surf) {
            // La pantalla de Tiempo en pantalla no cuenta: la activa es la que tapa.
            return Some(self.covered_by(&win_surf).unwrap_or(win_surf));
        }
        if self.is_topbar_or_topbar_popup(surf) {
            if let Some(ref preserved) = self.topbar_preserved_window {
                if preserved.alive()
                    && self
                        .space
                        .elements()
                        .any(|w| w.wl_surface().as_deref() == Some(preserved))
                {
                    return Some(preserved.clone());
                }
            }
        }
        None
    }

    /// Envía al cliente el tamaño nuevo de un maximizado, restaurado o anclado. Si la ventana
    /// encoge lo deja pendiente, y [`Self::update_snap_transitions`] lo envía cerca del final.
    pub(crate) fn send_snap_configure(&mut self, toplevel: &ToplevelSurface) {
        self.deferred_snap_configures.retain(|t| t != toplevel);
        let due = self
            .snap_transitions
            .get(toplevel.wl_surface())
            .map_or(true, |trans| trans.configure_due(Instant::now()));
        if due {
            toplevel.send_configure();
        } else {
            self.deferred_snap_configures.push(toplevel.clone());
        }
    }

    /// Un diálogo centrado ha cambiado de tamaño sin que lo agarre nadie. Si lo está haciendo poco
    /// a poco, lo deja con la esquina quieta y devuelve `true`; al parar, vuelve al centro.
    fn hold_transient_resize(&mut self, surface: &WlSurface, window: &smithay::desktop::Window, is_sheet: bool) -> bool {
        use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
        let now = Instant::now();
        let geometry = window.geometry();
        let previous = self.centered_transient_windows.get(surface).copied();
        let resize = self.transient_resizes.entry(surface.clone()).or_insert_with(|| TransientResize::new(now));
        let (Some(handle), Some((_, size)), false) = (self.loop_handle.clone(), previous, is_sheet) else {
            return false;
        };
        if size == geometry.size {
            return resize.held;
        }
        // Si volvía al centro, sigue desde donde se ve ahora.
        let glide = self.snap_transitions.get(surface).filter(|t| t.start_size == t.target_size && !t.is_finished(now));
        let seen_at = glide.map(|t| t.current_geometry(now).0);
        if !resize.resized(now, seen_at.is_some()) {
            return false;
        }
        let watch = !std::mem::replace(&mut resize.watched, true);
        if let Some(loc) = seen_at {
            self.snap_transitions.remove(surface);
            self.space.map_element(window.clone(), loc, false);
        }
        self.centered_transient_windows.insert(surface.clone(), (geometry.loc, geometry.size));
        if watch {
            let surface = surface.clone();
            let _ = handle.insert_source(Timer::from_duration(TRANSIENT_RESIZE_GAP), move |_, _, state: &mut MalusState| {
                let Some(resize) = state.transient_resizes.get_mut(&surface) else { return TimeoutAction::Drop };
                let left = resize.remaining(Instant::now());
                if !left.is_zero() {
                    return TimeoutAction::ToDuration(left);
                }
                (resize.held, resize.watched) = (false, false);
                // Salvo que el usuario la haya agarrado de un borde entretanto: eso ya la recentra.
                if state.centered_transient_windows.contains_key(&surface) {
                    if let Some(window) = state.window_for_surface(&surface) {
                        state.recenter_after_resize.insert(surface.clone());
                        state.center_transient(&surface, &window, None);
                    }
                }
                TimeoutAction::Drop
            });
        }
        true
    }

    /// Centra un diálogo sobre su ventana (o en la pantalla, si no tiene) y lo pone delante.
    fn center_transient(&mut self, surface: &WlSurface, window: &smithay::desktop::Window, sheet_parent: Option<WlSurface>) {
        let Some(toplevel) = window.toplevel() else { return };
        let geometry = window.geometry();
        if geometry.size.w > 1 && geometry.size.h > 1 {
            let parent_win = toplevel
                .parent()
                .and_then(|parent| {
                    let parent_surface = parent.wl_surface();
                    parent_surface
                        .as_deref()
                        .and_then(|surface| self.window_for_surface(surface))
                })
                .or_else(|| {
                    sheet_parent
                        .as_ref()
                        .and_then(|p| self.window_for_surface(p))
                });
            // Rectángulo visible del padre: su posición ya es la de la geometría.
            let parent_rect = parent_win.as_ref().and_then(|parent| {
                let location = self.space.element_location(parent)?;
                Some(Rectangle::new(location, parent.geometry().size))
            });
            let parent_output = parent_rect.and_then(|pr| {
                let center = Point::<i32, Logical>::from((
                    pr.loc.x + pr.size.w / 2,
                    pr.loc.y + pr.size.h / 2,
                ));
                self.space.outputs().find(|output| {
                    self.space
                        .output_geometry(output)
                        .map(|output_geometry| output_geometry.contains(center))
                        .unwrap_or(false)
                })
            });
            let window_location =
                self.space.element_location(&window).unwrap_or_default();
            // Tamaño visible anterior de la hoja (si ya estaba colocada).
            let previous_sheet_rect = sheet_parent
                .as_ref()
                .and(self.centered_transient_windows.get(surface).copied())
                .map(|(_, prev_size)| (window_location, prev_size));
            let current_center = Point::<i32, Logical>::from((
                window_location.x + geometry.size.w / 2,
                window_location.y + geometry.size.h / 2,
            ));
            let output = parent_output
                .or_else(|| {
                    self.space.outputs().find(|output| {
                        self.space
                            .output_geometry(output)
                            .map(|output_geometry| {
                                output_geometry.contains(current_center)
                            })
                            .unwrap_or(false)
                    })
                })
                .cloned();

            if let Some(output) = output {
                if let Some(output_geometry) = self.space.output_geometry(&output) {
                    let usable = self.usable_zone_for_output(&output);
                    // La posición de un elemento del `Space` es la esquina de su
                    // geometría visible (el búfer se dibuja en `loc - geometry.loc`),
                    // así que no se resta el margen de sombra CSD: antes la hoja
                    // quedaba desplazada esos píxeles arriba a la izquierda.
                    let mut centered_location = if let Some(pr) = parent_rect {
                        Point::<i32, Logical>::from((
                            pr.loc.x + (pr.size.w - geometry.size.w) / 2,
                            pr.loc.y + (pr.size.h - geometry.size.h) / 2,
                        ))
                    } else if is_alert_window(&window) {
                        alert_location(usable, geometry.size)
                    } else {
                        Point::<i32, Logical>::from((
                            output_geometry.loc.x
                                + (output_geometry.size.w - geometry.size.w) / 2,
                            output_geometry.loc.y
                                + (output_geometry.size.h - geometry.size.h) / 2,
                        ))
                    };
                    let min_x = usable.loc.x;
                    let max_x =
                        (usable.loc.x + usable.size.w - geometry.size.w).max(min_x);
                    let min_y = usable.loc.y;
                    let max_y =
                        (usable.loc.y + usable.size.h - geometry.size.h).max(min_y);
                    centered_location.x = centered_location.x.clamp(min_x, max_x);
                    centered_location.y = centered_location.y.clamp(min_y, max_y);

                    // Fin de un redimensionado a mano: desplazamiento animado de
                    // donde quedó al centro (mismo tamaño, el búfer se mueve).
                    if self.recenter_after_resize.remove(surface) {
                        let from = window_location;
                        let to = centered_location;
                        if from != to {
                            self.snap_transitions.insert(
                                surface.clone(),
                                SnapTransition::new(
                                    from,
                                    geometry.size,
                                    to,
                                    geometry.size,
                                    SNAP_TRANSITION_DURATION,
                                ),
                            );
                        }
                    }
                    // Hoja que cambia de tamaño (Guardar compacto ↔ expandido):
                    // el rectángulo visible pasa del tamaño anterior al nuevo.
                    if let Some((prev_loc, prev_size)) = previous_sheet_rect
                        .filter(|(_, size)| *size != geometry.size)
                    {
                        let now = Instant::now();
                        let (start_loc, start_size) = self
                            .snap_transitions
                            .get(surface)
                            .filter(|t| t.centered_reveal && !t.is_finished(now))
                            .map(|t| t.current_geometry(now))
                            .unwrap_or((prev_loc, prev_size));
                        self.snap_transitions.insert(
                            surface.clone(),
                            SnapTransition::sheet_resize(
                                start_loc,
                                start_size,
                                centered_location,
                                geometry.size,
                            ),
                        );
                    }
                    self.space
                        .map_element(window.clone(), centered_location, true);
                    self.space.raise_element(&window, true);
                    self.centered_transient_windows
                        .insert(surface.clone(), (geometry.loc, geometry.size));
                }
            }
        }
    }

    /// Mantenimiento por fotograma de las transiciones de maximizar, restaurar y anclar: descarta
    /// las terminadas y envía los tamaños aplazados. Si la transición se canceló (p. ej. al
    /// arrastrar la ventana), el tamaño pendiente se envía ya.
    pub fn update_snap_transitions(&mut self, now: Instant) {
        self.sync_shields(now);
        self.snap_transitions
            .retain(|_, trans| !trans.is_finished(now));
        let transitions = &self.snap_transitions;
        self.deferred_snap_configures.retain(|toplevel| {
            if !toplevel.alive() {
                return false;
            }
            let due = transitions
                .get(toplevel.wl_surface())
                .map_or(true, |trans| trans.configure_due(now));
            if due {
                let _ = toplevel.send_pending_configure();
            }
            !due
        });
    }

    /// Sincroniza inmediatamente el estado `Activated` de todas las ventanas en `Space`.
    pub fn sync_window_activation(&mut self, focused: Option<&WlSurface>) {
        let active_surface = self.effective_active_window_surface(focused);
        let mut active_x11_window = None;
        for win in self.space.elements() {
            let is_focused = active_surface
                .as_ref()
                .map(|s| {
                    let own = win.wl_surface();
                    own.as_deref() == Some(s) || own.is_some_and(|own| self.covered_by(&own).as_ref() == Some(s))
                })
                .unwrap_or(false);
            // Nota: `Window::set_activated` (así como `Space::raise_element(_, true)` y
            // `Space::map_element(_, _, true)`) mutan `pending_state.states` sin enviar configure.
            // Usar `toplevel.has_pending_changes()` compara `server_pending` contra el último
            // estado enviado (`current_server_state`), garantizando que nunca se pierda el
            // `xdg_toplevel.configure` de activación o desactivación.
            win.set_activated(is_focused);
            if let Some(toplevel) = win.toplevel() {
                // Un tamaño aplazado saldría aquí antes de tiempo; la activación viaja con él.
                let is_deferred = self.deferred_snap_configures.contains(toplevel);
                if !is_deferred && toplevel.has_pending_changes() {
                    let _ = toplevel.send_pending_configure();
                }
            } else if is_focused {
                if let Some(x11) = win.x11_surface() {
                    if !x11.is_override_redirect() {
                        active_x11_window = Some(win.clone());
                    }
                }
            }
        }
        if let Some(win) = active_x11_window {
            // Si la ventana X11 enfocada tiene diálogos/transients abiertos, mantenerlos siempre
            // por encima y sincronizar el orden completo de apilado con `X11Wm`.
            crate::backend::xwayland::keep_x11_transients_above(self, &win);
        }
    }

    /// Determina si una ventana debe renderizarse visualmente como activa (barra SSD y sombra),
    /// basándose en el foco real de teclado (incluyendo popups hijos y menús de la barra superior).
    pub fn is_window_visually_active(
        &self,
        window: &smithay::desktop::Window,
        kb_focus: Option<&WlSurface>,
    ) -> bool {
        let Some(main_surface) = window.wl_surface() else {
            return false;
        };
        self.effective_active_window_surface(kb_focus)
            .as_ref()
            == Some(main_surface.as_ref())
    }

    /// Cambia el foco de teclado y garantiza la actualización de `Activated` incluso cuando `focus` es `None`
    /// (Smithay no invoca `SeatHandler::focus_changed` al limpiar el foco con `None`).
    /// Indica si la sesión está bloqueada sin adquirir `layer_map_for_output` (evita interbloqueos
    /// cuando el bucle de renderizado mantiene bloqueado el `Mutex<LayerMap>` de una pantalla).
    pub fn is_session_locked(&self) -> bool {
        self.ext_session_locked
            || self
                .malus_lock_layers
                .iter()
                .any(|(_, layer)| layer.alive())
    }

    /// Verifica la salud del bloqueo `ext-session-lock-v1` y sincroniza el indicador atómico
    /// compartido con el watchdog evdev. Si el cliente lockscreen muere sin desbloquear,
    /// mantiene el estado bloqueado (pantalla negra) y relanza `malus-de-session-lock`.
    pub fn check_session_lock_liveness(&mut self) {
        self.ext_lock_surfaces.retain(|_, surf| surf.alive());
        self.malus_lock_layers.retain(|(_, layer)| layer.alive());
        if self.ext_session_locked {
            let owner_dead = self
                .ext_lock_handle
                .as_ref()
                .is_some_and(|handle| !handle.is_alive());
            if owner_dead {
                self.ext_lock_handle = None;
                self.ext_lock_client_pid = None;
                self.ext_lock_surfaces.clear();
            }
            if self.ext_lock_handle.is_none()
                && self
                    .lockscreen_respawn_at
                    .is_none_or(|ts| ts.elapsed() >= Duration::from_millis(800))
            {
                tracing::warn!(
                    "🔒 [SECURITY] Lockscreen cerrado sin unlock_and_destroy(); manteniendo sesión bloqueada y relanzando malus-de-session-lock"
                );
                self.lockscreen_respawn_at = Some(Instant::now());
                self.spawn_lockscreen_process();
            }
        }
        self.session_locked_flag
            .store(self.is_session_locked(), Ordering::SeqCst);
    }

    pub fn authorized_ext_lock_surface_for_output(&self, output_name: &str) -> Option<LockSurface> {
        self.ext_lock_surfaces
            .get(output_name)
            .filter(|ls| ls.alive())
            .cloned()
    }

    pub fn lock_focus_surface(&self) -> Option<WlSurface> {
        let mut fallback = None;
        for output in self.space.outputs() {
            if let Some(ls) = self.ext_lock_surfaces.get(&output.name()) {
                if ls.alive() {
                    if self.is_primary_output(output) {
                        return Some(ls.wl_surface().clone());
                    }
                    if fallback.is_none() {
                        fallback = Some(ls.wl_surface().clone());
                    }
                }
            }
        }
        for (output, layer) in &self.malus_lock_layers {
            if layer.alive() && layer.can_receive_keyboard_focus() {
                if self.is_primary_output(output) {
                    return Some(layer.wl_surface().clone());
                }
                if fallback.is_none() {
                    fallback = Some(layer.wl_surface().clone());
                }
            }
        }
        fallback
    }

    pub fn is_desktop_focusable_layer_surface(&self, surface: &WlSurface) -> bool {
        self.space.outputs().any(|output| {
            let layer_map = smithay::desktop::layer_map_for_output(output);
            let matched = layer_map.layers().any(|layer| {
                layer.wl_surface() == surface
                    && layer.can_receive_keyboard_focus()
                    && matches!(layer.namespace(), "malus-desktop-icons" | "malus-wallpaper")
            });
            matched
        })
    }

    pub fn desktop_icons_focus_surface(&self) -> Option<WlSurface> {
        let mut fallback = None;
        for output in self.space.outputs() {
            let layer_map = smithay::desktop::layer_map_for_output(output);
            for layer in layer_map.layers() {
                if layer.can_receive_keyboard_focus()
                    && layer.wl_surface().alive()
                    && matches!(layer.namespace(), "malus-desktop-icons" | "malus-wallpaper")
                {
                    if layer.namespace() == "malus-desktop-icons" && self.is_primary_output(output)
                    {
                        return Some(layer.wl_surface().clone());
                    }
                    if fallback.is_none() {
                        fallback = Some(layer.wl_surface().clone());
                    }
                }
            }
        }
        fallback
    }

    pub fn set_keyboard_focus_with_sync(&mut self, mut focus: Option<WlSurface>, serial: Serial) {
        if let Some(lock_surf) = self.lock_focus_surface() {
            let focusing_lock = focus.as_ref().is_some_and(|s| s == &lock_surf);
            if !focusing_lock {
                focus = Some(lock_surf);
            }
        } else if self.ext_session_locked {
            // La pantalla de bloqueo se está rehaciendo (p. ej. al cambiar los monitores): lo que
            // se escriba mientras tanto no puede llegar a una ventana del escritorio.
            focus = None;
        }
        // Una ventana con una hoja anclada (panel Abrir/Guardar) no recibe el foco: va a la
        // hoja, que vuelve a quedar encima, como en macOS.
        if let Some(f) = focus.as_ref() {
            let sheet = self
                .sheet_parents
                .iter()
                .find(|(s, p)| *p == f && s.alive())
                .map(|(s, _)| s.clone());
            if let Some(sheet) = sheet {
                if let Some(w) = self.window_for_surface(&sheet) {
                    self.space.raise_element(&w, true);
                }
                focus = Some(sheet);
            }
        }
        if let Some(f) = focus.as_ref() {
            self.keep_children_above(f);
        }
        let Some(kb) = self.seat.get_keyboard() else {
            return;
        };
        let is_none = focus.is_none();
        kb.set_focus(self, focus.clone(), serial);
        if is_none {
            self.focus_cpu_priority.set_focused_pid(None);
            set_data_device_focus(&self.display_handle, &self.seat, None);
            set_primary_focus(&self.display_handle, &self.seat, None);
            self.cursor_status = smithay::input::pointer::CursorImageStatus::default_named();
        }
        // Garantizar siempre la sincronización de `Activated` incluso si `kb.set_focus`
        // no disparó `SeatHandler::focus_changed` (foco `None` o igual al foco previo).
        self.update_topbar_preserved_window(focus.as_ref());
        self.sync_window_activation(focus.as_ref());
    }

    /// Las ventanas hijas (`set_parent`) van siempre por encima de la suya, como pide el protocolo:
    /// si no, al pulsar la de detrás la hija se queda tapada y no hay manera de volver a ella.
    fn keep_children_above(&mut self, surface: &WlSurface) {
        // La lista también evita dar vueltas si una aplicación declara padres en círculo.
        let mut family = vec![surface.clone()];
        let mut next = 0;
        while let Some(parent) = family.get(next).cloned() {
            next += 1;
            let children: Vec<smithay::desktop::Window> = self
                .space
                .elements()
                .filter(|w| w.toplevel().and_then(|t| t.parent()).is_some_and(|p| p == parent))
                .cloned()
                .collect();
            for child in children {
                let Some(own) = child.wl_surface().map(|s| s.into_owned()) else {
                    continue;
                };
                if !family.contains(&own) {
                    self.space.raise_element(&child, false);
                    family.push(own);
                }
            }
        }
    }

    /// Indica si hay un grab explícito de popup (`xdg_popup.grab`) todavía vigente.
    pub fn popup_grab_active(&self) -> bool {
        self.popup_grab
            .as_ref()
            .is_some_and(|grab| !grab.has_ended())
    }

    /// Indica si el puntero lo tiene el grab de un popup. El serial no basta para saberlo: un
    /// arrastre que sale de un menú toma el puntero con el de la misma pulsación.
    fn popup_holds_pointer(&self) -> bool {
        self.seat
            .get_pointer()
            .and_then(|pointer| {
                pointer.with_grab(|_, grab| {
                    grab.downcast_ref::<crate::grabs::RearmablePopupPointerGrab>().is_some()
                })
            })
            .unwrap_or(false)
    }

    /// Si todos los popups de `malus-top-bar` se cerraron y el foco quedó en la barra superior,
    /// devuelve inmediatamente el foco de teclado a la ventana activa conservada.
    pub fn restore_focus_from_topbar_if_idle(&mut self) {
        if self.has_live_topbar_popups() {
            return;
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let focused_on_topbar = keyboard
            .current_focus()
            .as_ref()
            .is_some_and(|s| self.is_topbar_or_topbar_popup(s));
        if !focused_on_topbar {
            return;
        }
        if let Some(preserved) = self.topbar_preserved_window.clone().filter(|s| {
            s.alive()
                && self
                    .space
                    .elements()
                    .any(|w| w.wl_surface().as_deref() == Some(s))
        }) {
            let serial = smithay::utils::SERIAL_COUNTER.next_serial();
            self.set_keyboard_focus_with_sync(Some(preserved), serial);
        }
    }

    /// Libera el grab de popup cuando el cliente ya destruyó todos sus popups
    /// y devuelve el foco de teclado a la ventana raíz sin esperar a la siguiente tecla.
    pub fn refresh_popup_grab(&mut self) {
        let Some(grab) = self.popup_grab.clone() else {
            return;
        };
        if !grab.has_ended() {
            return;
        }
        if let Some(mut g) = self.popup_grab.take() {
            let _ = g.ungrab(smithay::desktop::PopupUngrabStrategy::All);
        }
        if let Some(keyboard) = self.seat.get_keyboard() {
            let previous = grab.previous_serial().unwrap_or(grab.serial());
            if keyboard.is_grabbed()
                && (keyboard.has_grab(grab.serial()) || keyboard.has_grab(previous))
            {
                let serial = smithay::utils::SERIAL_COUNTER.next_serial();
                keyboard.unset_grab(self);
                let mut next_focus = grab.current_grab().filter(|s| s.alive());
                if next_focus
                    .as_ref()
                    .is_some_and(|s| self.is_topbar_or_topbar_popup(s))
                    && !self.has_live_topbar_popups()
                {
                    if let Some(preserved) = self.topbar_preserved_window.clone().filter(|s| {
                        s.alive()
                            && self
                                .space
                                .elements()
                                .any(|w| w.wl_surface().as_deref() == Some(s))
                    }) {
                        next_focus = Some(preserved);
                    }
                }
                keyboard.set_focus(self, next_focus.clone(), serial);
                self.update_topbar_preserved_window(next_focus.as_ref());
                self.sync_window_activation(next_focus.as_ref());
            }
        }
        if let Some(pointer) = self.seat.get_pointer() {
            let previous = grab.previous_serial().unwrap_or(grab.serial());
            if self.popup_holds_pointer()
                && (pointer.has_grab(grab.serial())
                    || pointer.has_grab(previous)
                    || self.popup_pointer_serial.is_some_and(|s| pointer.has_grab(s)))
            {
                let serial = smithay::utils::SERIAL_COUNTER.next_serial();
                pointer.unset_grab(self, serial, 0);
            }
        }
    }

    /// Busca la geometría y el namespace de una `LayerSurface` (posición relativa a su output).
    fn layer_surface_geometry(
        &self,
        surface: &WlSurface,
    ) -> Option<(Output, Rectangle<i32, Logical>, bool)> {
        self.space.outputs().find_map(|output| {
            let layer_map = layer_map_for_output(output);
            let layer = layer_map
                .layers()
                .find(|layer| layer.wl_surface() == surface)?;
            let geometry = layer_map.layer_geometry(layer)?;
            let is_dock = is_dock_namespace(&layer.namespace());
            Some((output.clone(), geometry, is_dock))
        })
    }

    /// Ajusta la geometría de un popup de ventana para que no se salga de los monitores,
    /// respetando el `constraint_adjustment` (flip/slide/resize) pedido por el cliente
    /// en su `xdg_positioner`.
    ///
    /// También cubre los popups cuyo root es una `LayerSurface` (escritorio, dock, Top Bar…),
    /// que antes quedaban sin acotar y podían aparecer fuera de la pantalla o bajo la Top Bar.
    fn unconstrain_popup(&self, popup: &PopupSurface) {
        let kind = PopupKind::Xdg(popup.clone());
        let Ok(root) = find_popup_root_surface(&kind) else {
            return;
        };

        // `target` debe expresarse en el sistema de coordenadas del padre directo del popup.
        let mut on_free_zone = false;
        let (target, root_origin) = if let Some(window) = self.window_for_surface(&root) {
            let Some(window_loc) = self.space.element_location(&window) else {
                return;
            };
            let mut outputs = self.space.outputs_for_element(&window);
            if outputs.is_empty() {
                outputs = self.space.outputs().cloned().collect();
            }
            let Some(outputs_geo) = outputs
                .iter()
                .filter_map(|output| self.space.output_geometry(output))
                .reduce(|acc, geo| acc.merge(geo))
            else {
                return;
            };
            (outputs_geo, window_loc)
        } else if let Some((output, layer_geo, is_dock)) = self.layer_surface_geometry(&root) {
            // Para layer surfaces usamos la zona útil del output (excluye Top Bar y dock)
            // en lugar de la pantalla completa, para que el menú siempre quede visible.
            let output_geo = self.space.output_geometry(&output).unwrap_or_default();
            let layer_map = smithay::desktop::layer_map_for_output(&output);
            let mut usable = self.usable_zone_from_layer_map(&output, &layer_map);
            let constraint_zone = if is_dock {
                // Los popups del propio Dock tienen un margen transparente de sombra y cola
                // (`POPOVER_SHADOW_GUTTER` + inset de cola) que se solapa intencionadamente
                // sobre el área exclusiva del Dock para que la punta quede pegada a su borde.
                // Solo deben respetar la Top Bar arriba y no salirse del monitor.
                // Con el Dock abajo, la cola y la sombra inferior se solapan con él (hasta 64 px
                // bajo el monitor). Con el Dock a un lado la burbuja no tiene cola abajo: solo se
                // tolera parte de la sombra, o el final del contenido (p. ej. «Opciones» y «Abrir
                // en Branches» de la vista de lista) quedaría fuera de la pantalla.
                let shadow_allow = 32;
                let dock_at_bottom = layer_geo.size.w >= layer_geo.size.h;
                let bottom_allow = if dock_at_bottom { 64 } else { 24 };
                let top_y = usable.loc.y.max(output_geo.loc.y);
                let bottom_y = output_geo.loc.y + output_geo.size.h + bottom_allow;
                Rectangle::new(
                    Point::from((output_geo.loc.x - shadow_allow, top_y)),
                    Size::from((
                        output_geo.size.w + shadow_allow * 2,
                        (bottom_y - top_y).max(1),
                    )),
                )
            } else {
                // La zona útil añade `dock_blur_headroom` por debajo del dock para que el
                // desenfoque de las ventanas no se corte. Un popup de una capa inferior
                // (escritorio) quedaría oculto tras el dock, así que lo recortamos al
                // área que realmente no está cubierta por capas con zona exclusiva.
                let zone = layer_map.non_exclusive_zone();
                let zone_global = Rectangle::new(
                    Point::from((
                        output_geo.loc.x + zone.loc.x,
                        output_geo.loc.y + zone.loc.y,
                    )),
                    zone.size,
                );
                if let Some(clipped) = usable.intersection(zone_global) {
                    usable = clipped;
                }
                on_free_zone = true;
                // Un popup puede solapar con su propia capa. Los menús de la Top Bar caen 1 px
                // dentro de ella (botón + offset de GTK); como la zona útil empieza bajo la barra
                // y GTK pide `resize_y`, se recortaba ese píxel del alto y la lista mostraba scroll.
                let layer_top = output_geo.loc.y + layer_geo.loc.y;
                let layer_bottom = layer_top + layer_geo.size.h;
                if layer_bottom <= usable.loc.y && layer_top < usable.loc.y {
                    usable.size.h += usable.loc.y - layer_top;
                    usable.loc.y = layer_top;
                }
                usable
            };
            let origin = Point::from((
                output_geo.loc.x + layer_geo.loc.x,
                output_geo.loc.y + layer_geo.loc.y,
            ));
            (constraint_zone, origin)
        } else {
            return;
        };

        let target =
            popup_target_in_parent_space(target, root_origin, get_popup_toplevel_coords(&kind));

        popup.with_pending_state(|state| {
            let target = if on_free_zone {
                popup_target_reaching_anchor(target, state.positioner.anchor_rect)
            } else {
                target
            };
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }

    pub fn popup_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(
        smithay::desktop::Window,
        Point<i32, Logical>,
        WlSurface,
        Point<i32, Logical>,
    )> {
        // En Mission Control las ventanas van sin menús.
        if self.expose.active || self.desktop_shown_at(point) {
            return None;
        }
        self.space.elements().rev().find_map(|window| {
            let location = self.space.element_location(window)?;
            let render_loc = location - window.geometry().loc;
            let (surface, surface_location) = window.surface_under(
                point - render_loc.to_f64(),
                smithay::desktop::WindowSurfaceType::POPUP,
            )?;
            Some((window.clone(), render_loc, surface, surface_location))
        })
    }

    fn app_switcher_item_for_surface(
        &mut self,
        surf: &WlSurface,
        is_minimized: bool,
    ) -> AppSwitcherItem {
        let window_id = self.get_or_assign_window_id(surf);
        Self::app_switcher_item(surf, window_id, is_minimized)
    }

    pub(crate) fn app_switcher_item(surf: &WlSurface, window_id: u64, is_minimized: bool) -> AppSwitcherItem {
        let (app_id_opt, title_opt) = toplevel_info(surf);
        let app_id = app_id_opt.unwrap_or_else(|| "application-x-executable".to_string());
        let title = title_opt.unwrap_or_else(|| app_id.clone());
        let icon_name = guess_icon_name(&app_id, &title);
        AppSwitcherItem {
            window_id,
            app_id,
            title,
            icon_name: Some(icon_name),
            is_minimized,
            on_screen: !is_minimized,
            fullscreen: false,
        }
    }

    /// Construye la lista de elementos para el selector visual de aplicaciones (⌘Tab)
    /// filtrando estrictamente al monitor objetivo y al escritorio activo.
    pub fn build_app_switcher_items(
        &mut self,
        target_output: Option<&Output>,
    ) -> Vec<AppSwitcherItem> {
        let mut items = Vec::new();
        // 1. Ventanas activas en el escritorio actual mapeadas en `target_output` (de más reciente a más antigua)
        let windows: Vec<_> = self
            .space
            .elements()
            .filter(|win| !crate::shield::is_shield_window(win))
            .filter(|win| {
                target_output
                    .map(|target| self.origin_output_for_window(win).as_ref() == Some(target))
                    .unwrap_or(true)
            })
            .cloned()
            .collect();
        for win in windows.into_iter().rev() {
            if let Some(surf) = win.wl_surface() {
                items.push(self.app_switcher_item_for_surface(&surf, false));
            }
        }
        // 2. Ventanas minimizadas del escritorio activo: solo aparecen en el Alt+Tab de la pantalla
        // principal, porque el Dock solo reside en dicha pantalla.
        let target_is_primary = target_output
            .map(|o| self.is_primary_output(o))
            .unwrap_or(true);
        let active_ws = self.workspaces.active_index;
        // Con el Organizador visual están en la franja de cada pantalla.
        let on_strip = target_output
            .filter(|_| self.stage.is_enabled())
            .map(|o| self.stage_recent_windows(&o.name()));
        let min_surfaces: Vec<_> = self
            .minimized_windows
            .keys()
            .filter(|_| on_strip.is_none())
            .filter(|surf| {
                let win_ws = self
                    .minimized_window_workspaces
                    .get(*surf)
                    .copied()
                    .unwrap_or(active_ws);
                should_include_minimized_in_app_switcher(target_is_primary, win_ws, active_ws)
            })
            .cloned()
            .collect();
        for surf in on_strip.unwrap_or(min_surfaces) {
            items.push(self.app_switcher_item_for_surface(&surf, true));
        }
        items
    }

    /// Conmuta el foco a la ventana especificada por su window_id (restaurando si está minimizada)
    pub fn switch_to_window(&mut self, window_id: u64) {
        tracing::info!("🔀 AppSwitcher: cambiando foco a ventana id={}", window_id);
        // Si la ventana está minimizada, restaurar con Genie Effect
        if self
            .minimized_windows
            .iter()
            .any(|(s, _)| self.window_ids.get(s) == Some(&window_id))
        {
            self.restore_window_by_id(window_id);
            return;
        }

        // Si está en space, traer al frente y enfocar
        let target = self
            .space
            .elements()
            .find(|w| {
                w.wl_surface()
                    .as_ref()
                    .and_then(|s| self.window_ids.get(s.as_ref()))
                    == Some(&window_id)
            })
            .cloned();

        if let Some(win) = target {
            self.space.raise_element(&win, true);
            if let Some(surf) = win.wl_surface() {
                let serial = smithay::utils::SERIAL_COUNTER.next_serial();
                self.set_keyboard_focus_with_sync(Some(surf.clone().into_owned()), serial);
                self.notify_active_app(Some(&surf));
            }
            return;
        }

        let surface = self.window_ids.iter().find(|(_, id)| **id == window_id).map(|(s, _)| s.clone());
        if let Some(surface) = surface {
            self.go_to_window_in_other_space(|w| w.wl_surface().as_deref() == Some(&surface));
        }
    }

    /// Alterna App Exposé filtrando por la aplicación actualmente enfocada (o Global si no hay app).
    pub fn toggle_app_expose(&mut self) {
        let app_id = self
            .get_active_window()
            .and_then(|w| w.wl_surface().and_then(|s| toplevel_info(&s).0))
            .unwrap_or_default();
        let mode = if app_id.is_empty() {
            crate::expose::ExposeMode::Global
        } else {
            crate::expose::ExposeMode::AppOnly { app_id }
        };
        self.toggle_expose(mode);
    }

    /// Alterna el modo Exposé / Mission Control (Global o filtrado por aplicación).
    pub fn toggle_expose(&mut self, mode: crate::expose::ExposeMode) {
        self.snap_layouts.close();
        if self.expose.active && self.expose.target_open {
            if self.expose.mode == mode {
                self.close_expose(None);
                return;
            }
        }
        self.open_expose(mode);
    }

    /// Calcula slots de Exposé y hitboxes de la Barra de Espacios para todos los monitores.
    fn compute_expose_slots_and_hitboxes(
        &self,
        mode: &crate::expose::ExposeMode,
    ) -> (
        Vec<crate::expose::ExposeSlot>,
        Vec<crate::expose::SpaceBarHitbox>,
    ) {
        let outputs: Vec<Output> = self.space.outputs().cloned().collect();
        let mut elements: Vec<smithay::desktop::Window> = self.space.elements().cloned().collect();
        elements.extend(self.stage_strip_windows());
        let mut slots = Vec::new();
        let mut hitboxes = Vec::new();
        let space_count = self.workspaces.count();
        let can_add = space_count < crate::workspaces::MAX_WORKSPACES;

        for output in &outputs {
            let Some(out_geo) = self.space.output_geometry(output) else {
                continue;
            };
            let usable_raw = self.usable_zone_for_output(output);
            hitboxes.extend(crate::expose::compute_spaces_bar_hitboxes(
                &output.name(),
                usable_raw,
                out_geo.size,
                space_count,
                can_add,
            ));
            let usable = crate::expose::expose_usable_zone_with_spaces_bar(usable_raw);
            let mut per_output: Vec<(
                usize,
                smithay::desktop::Window,
                u64,
                String,
                String,
                Rectangle<i32, Logical>,
            )> = Vec::new();

            for (idx, win) in elements.iter().enumerate() {
                let Some(orig_rect) = self.expose_origin(win).filter(|_| !crate::shield::is_shield_window(win)) else {
                    continue;
                };
                let center = Point::<i32, Logical>::from((
                    orig_rect.loc.x + orig_rect.size.w.max(1) / 2,
                    orig_rect.loc.y + orig_rect.size.h.max(1) / 2,
                ));
                let belongs = out_geo.contains(center)
                    || (outputs.len() == 1)
                    || (!outputs.iter().any(|o| {
                        self.space
                            .output_geometry(o)
                            .is_some_and(|g| g.contains(center))
                    }) && outputs.first() == Some(output));
                if !belongs {
                    continue;
                }

                let (raw_app, raw_title) = win
                    .wl_surface()
                    .map(|s| toplevel_info(&s))
                    .unwrap_or((None, None));
                let app_id = raw_app.unwrap_or_default();
                let norm_app = normalize_app_id(&app_id);

                if let crate::expose::ExposeMode::AppOnly {
                    app_id: ref target_app,
                } = mode
                {
                    if norm_app != normalize_app_id(target_app) {
                        continue;
                    }
                }

                let title = raw_title
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| {
                        if !app_id.is_empty() {
                            app_id.clone()
                        } else {
                            malus_de_common::i18n::t("compositor.expose.fallback_window")
                                .to_string()
                        }
                    });
                let window_id = win
                    .wl_surface()
                    .as_ref()
                    .and_then(|s| self.window_ids.get(s.as_ref()).copied())
                    .unwrap_or(0);
                per_output.push((idx, win.clone(), window_id, app_id, title, orig_rect));
            }

            let layout_input: Vec<(usize, Rectangle<i32, Logical>)> = per_output
                .iter()
                .enumerate()
                .map(|(local_i, (_, _, _, _, _, r))| (local_i, *r))
                .collect();
            let group = self.desktop_dock_cfg.mc_group_windows_by_app && *mode == crate::expose::ExposeMode::Global;
            let laid_out = if group {
                let apps: Vec<String> = per_output.iter().map(|w| normalize_app_id(&w.3)).collect();
                crate::expose::compute_grouped_layout(usable, &layout_input, &apps)
            } else {
                crate::expose::compute_expose_layout(usable, &layout_input)
            };

            for (local_i, target_rect) in laid_out {
                let (_, win, window_id, app_id, title, original_rect) = &per_output[local_i];
                slots.push(crate::expose::ExposeSlot {
                    window: win.clone(),
                    window_id: *window_id,
                    output_name: output.name(),
                    app_id: app_id.clone(),
                    title: title.clone(),
                    original_rect: *original_rect,
                    target_rect,
                    matches_filter: true,
                });
            }
        }

        (slots, hitboxes)
    }

    fn refresh_expose_layout(&mut self) {
        if !self.expose.active {
            return;
        }
        let mode = self.expose.mode.clone();
        let (slots, hitboxes) = self.compute_expose_slots_and_hitboxes(&mode);
        self.expose.slots = slots;
        self.expose.spaces_bar_hitboxes = hitboxes;
        if let Some(sel) = self.expose.selected_index {
            if sel >= self.expose.slots.len() {
                self.expose.selected_index = (!self.expose.slots.is_empty()).then_some(0);
            }
        } else {
            self.expose.selected_index = (!self.expose.slots.is_empty()).then_some(0);
        }
        self.expose.hovered_index = None;
        self.expose.quick_look_index = None;
        if !self.expose.filter_query.is_empty() {
            let q = self.expose.filter_query.clone();
            self.expose.apply_filter(q);
        }
        self.workspace_revision = self.workspace_revision.wrapping_add(1);
        self.expose.bump_revision();
    }

    /// Abre Exposé calculando el mosaico de ventanas por monitor.
    pub fn open_expose(&mut self, mode: crate::expose::ExposeMode) {
        if self.canopy.is_open() {
            self.canopy.close();
            self.ipc_broadcaster.broadcast(&IpcMessage::HideCanopy);
        }
        if self.app_switcher.is_active || self.app_switcher.deck.active || self.app_switcher.bar.is_visible() {
            self.dismiss_app_switcher_immediately();
        }

        self.show_desktop.clear();
        let previous_focus = self.get_active_window();
        let (slots, hitboxes) = self.compute_expose_slots_and_hitboxes(&mode);

        if slots.is_empty() && matches!(mode, crate::expose::ExposeMode::AppOnly { .. }) {
            if self.expose.active {
                self.close_expose(None);
            }
            return;
        }

        tracing::info!(
            "🪟 Exposé abierto ({:?}) con {} ventanas",
            mode,
            slots.len()
        );
        self.expose.open(mode, slots, previous_focus);
        self.expose.spaces_bar_hitboxes = hitboxes;
    }

    /// Cierra Exposé; si `activate_index` es `Some`, eleva y enfoca esa ventana.
    pub fn close_expose(&mut self, activate_index: Option<usize>) {
        if !self.expose.active {
            return;
        }
        let chosen_win = activate_index
            .and_then(|idx| self.expose.slots.get(idx))
            .map(|s| s.window.clone())
            .or_else(|| {
                self.expose
                    .previous_focus
                    .as_ref()
                    .filter(|w| self.space.elements().any(|e| e == *w))
                    .cloned()
            });

        self.expose.start_close();

        // Una de la franja se queda con la pantalla. Cada carta vuelve a donde está ahora su ventana.
        let from_strip = chosen_win
            .as_ref()
            .filter(|w| !self.space.elements().any(|e| e == *w))
            .and_then(|w| self.window_ids.get(w.wl_surface()?.as_ref()).copied());
        if from_strip.is_some_and(|id| self.stage_activate(id, false)) {
            let places: Vec<_> =
                self.expose.slots.iter().map(|s| self.expose_origin(&s.window)).collect();
            for (slot, place) in self.expose.slots.iter_mut().zip(places) {
                slot.original_rect = place.unwrap_or(slot.original_rect);
            }
            return;
        }

        if let Some(win) = chosen_win {
            self.space.raise_element(&win, true);
            if let Some(surf) = win.wl_surface() {
                let serial = smithay::utils::SERIAL_COUNTER.next_serial();
                self.set_keyboard_focus_with_sync(Some(surf.clone().into_owned()), serial);
            }
        }
    }

    /// Procesa eventos de teclado mientras Exposé está activo.
    pub fn handle_expose_key(
        &mut self,
        sym: smithay::input::keyboard::Keysym,
        modifiers: smithay::input::keyboard::ModifiersState,
    ) -> bool {
        if !self.expose.active || !self.expose.target_open {
            return false;
        }
        use smithay::input::keyboard::keysyms;

        if sym == keysyms::KEY_Escape.into() {
            if !self.expose.filter_query.is_empty() {
                self.expose.apply_filter(String::new());
            } else {
                self.close_expose(None);
            }
            return true;
        }

        if sym == keysyms::KEY_Return.into() || sym == keysyms::KEY_KP_Enter.into() {
            let target = self
                .expose
                .selected_index
                .or(self.expose.hovered_index)
                .filter(|&idx| self.expose.slots.get(idx).is_some_and(|s| s.matches_filter))
                .or_else(|| self.expose.slots.iter().position(|s| s.matches_filter));
            self.close_expose(target);
            return true;
        }

        if sym == keysyms::KEY_Left.into()
            || sym == keysyms::KEY_Up.into()
            || sym == keysyms::KEY_ISO_Left_Tab.into()
        {
            self.expose.move_selection(-1);
            return true;
        }
        if sym == keysyms::KEY_Right.into()
            || sym == keysyms::KEY_Down.into()
            || sym == keysyms::KEY_Tab.into()
        {
            self.expose.move_selection(1);
            return true;
        }

        if sym == keysyms::KEY_space.into() && self.expose.filter_query.is_empty() {
            let target = self.expose.selected_index.or(self.expose.hovered_index);
            if self.expose.quick_look_index == target {
                self.expose.quick_look_index = None;
            } else {
                self.expose.quick_look_index = target;
            }
            self.expose.bump_revision();
            return true;
        }

        if sym == keysyms::KEY_BackSpace.into() {
            let mut q = self.expose.filter_query.clone();
            q.pop();
            self.expose.apply_filter(q);
            return true;
        }

        if !modifiers.ctrl && !modifiers.alt && !modifiers.logo {
            if let Some(ch) = sym.key_char() {
                if !ch.is_control() {
                    let mut q = self.expose.filter_query.clone();
                    q.push(ch);
                    self.expose.apply_filter(q);
                    return true;
                }
            }
        }

        true
    }

    /// Actualiza la tarjeta resaltada o el arrastre en curso mientras Exposé está activo.
    pub fn handle_expose_pointer_motion(&mut self, point: Point<f64, Logical>) -> bool {
        if !self.expose.active || !self.expose.target_open {
            return false;
        }
        let close_hit = self.expose.hit_test_space_close(point);
        // El botón sobresale un poco de su miniatura: ahí también cuenta como estar sobre ella.
        let space_hit = close_hit
            .map(crate::expose::SpaceDropTarget::Workspace)
            .or_else(|| self.expose.hit_test_space_bar(point));
        if let Some(ref mut drag) = self.expose.dragging {
            drag.current_pointer = point;
            let dx = point.x - drag.start_pointer.x;
            let dy = point.y - drag.start_pointer.y;
            if (dx * dx + dy * dy).sqrt() >= 8.0 {
                drag.has_moved = true;
            }
            drag.hovered_target = space_hit.clone();
            self.expose.hovered_space_target = space_hit;
            self.expose.bump_revision();
            return true;
        }

        let hit = if space_hit.is_some() {
            None
        } else {
            self.expose.hit_test(point)
        };
        let prev_hover = self.expose.hovered_index;
        let prev_sel = self.expose.selected_index;
        let prev_space_hover = self.expose.hovered_space_target.clone();
        let prev_close = std::mem::replace(&mut self.expose.hovered_space_close, close_hit);
        self.expose.hovered_index = hit;
        self.expose.hovered_space_target = space_hit;
        if hit.is_some() {
            self.expose.selected_index = hit;
        }
        if self.expose.hovered_index != prev_hover
            || self.expose.selected_index != prev_sel
            || self.expose.hovered_space_target != prev_space_hover
            || prev_close != close_hit
        {
            self.expose.bump_revision();
        }
        true
    }

    /// Procesa clics y Drag & Drop en Exposé y su Barra de Espacios superior.
    pub fn handle_expose_pointer_button(
        &mut self,
        point: Point<f64, Logical>,
        button_code: u32,
        is_pressed: bool,
    ) -> bool {
        if !self.expose.active || !self.expose.target_open {
            return false;
        }
        if button_code != 0x110 {
            return true;
        }

        if is_pressed {
            if let Some(idx) = self.expose.hit_test_space_close(point) {
                self.close_workspace(idx);
                // Las miniaturas se recolocan bajo el puntero.
                self.handle_expose_pointer_motion(point);
                return true;
            }
            if let Some(space_target) = self.expose.hit_test_space_bar(point) {
                match space_target {
                    crate::expose::SpaceDropTarget::Workspace(idx) => {
                        if idx == self.workspaces.active_index {
                            self.close_expose(None);
                        } else {
                            self.switch_workspace(idx);
                        }
                    }
                    crate::expose::SpaceDropTarget::NewSpace => {
                        if let Some(new_idx) = self.workspaces.add_workspace() {
                            tracing::info!(
                                "🖥️ Nuevo espacio de trabajo creado: Escritorio {}",
                                new_idx + 1
                            );
                            self.refresh_expose_layout();
                        }
                    }
                }
                return true;
            }

            if let Some(hit) = self.expose.hit_test(point) {
                if let Some(slot) = self.expose.slots.get(hit) {
                    let t = self.expose.eased_progress();
                    let cur_rect = slot.current_rect(t);
                    self.expose.dragging = Some(crate::expose::ExposeDragState {
                        slot_index: hit,
                        window: slot.window.clone(),
                        window_id: slot.window_id,
                        orig_rect: slot.original_rect,
                        start_rect: cur_rect,
                        start_pointer: point,
                        current_pointer: point,
                        has_moved: false,
                        hovered_target: None,
                    });
                    self.expose.selected_index = Some(hit);
                    self.expose.bump_revision();
                    return true;
                }
            }

            self.close_expose(None);
            return true;
        }

        // ButtonState::Released
        if let Some(drag) = self.expose.dragging.take() {
            self.expose.hovered_space_target = None;
            if !drag.has_moved {
                self.close_expose(Some(drag.slot_index));
                return true;
            }
            let drop_target = drag
                .hovered_target
                .or_else(|| self.expose.hit_test_space_bar(point));
            match drop_target {
                Some(crate::expose::SpaceDropTarget::Workspace(target_idx)) => {
                    self.move_window_to_workspace(drag.window, drag.orig_rect.loc, target_idx);
                }
                Some(crate::expose::SpaceDropTarget::NewSpace) => {
                    if let Some(new_idx) = self.workspaces.add_workspace() {
                        self.move_window_to_workspace(drag.window, drag.orig_rect.loc, new_idx);
                    } else {
                        self.expose.bump_revision();
                    }
                }
                None => {
                    self.expose.bump_revision();
                }
            }
        }
        true
    }

    /// Cierra un escritorio. Sus ventanas pasan al activo; si se cierra el activo, se pasa al de al
    /// lado con ellas. El último no se cierra.
    pub fn close_workspace(&mut self, index: usize) {
        if self.pending_workspace_switch.is_some() {
            return;
        }
        let Some(windows) = self.workspaces.remove_workspace(index) else {
            return;
        };
        let active = self.workspaces.active_index;
        for workspace in self.minimized_window_workspaces.values_mut() {
            if *workspace == index {
                *workspace = active;
            } else if *workspace > index {
                *workspace -= 1;
            }
        }
        // Las que llegan quedan debajo de las que ya se veían.
        let already_shown: Vec<_> = self.space.elements().cloned().collect();
        for entry in windows {
            self.space.map_element(entry.window, entry.location, false);
        }
        for window in already_shown {
            self.space.raise_element(&window, false);
        }
        self.space.refresh();
        self.workspace_revision = self.workspace_revision.wrapping_add(1);
        malus_de_common::config::write_active_workspace_index(self.workspaces.active_index);
        self.notify_running_apps();
        if self.auto_tiling_enabled {
            self.relayout_auto_tiling();
        }
        self.refresh_expose_layout();
        tracing::info!("🖥️ Escritorio {} cerrado", index + 1);
    }

    /// Solicita el cambio al espacio de trabajo indicado, capturando antes el cuadro saliente
    /// para animar la transición horizontal (incluyendo cambios desde la barra de Exposé).
    pub fn switch_workspace(&mut self, target_index: usize) {
        if target_index >= self.workspaces.count() {
            return;
        }
        if target_index == self.workspaces.active_index {
            self.pending_workspace_switch = None;
            return;
        }
        self.pending_workspace_switch = Some(crate::workspace_transition::PendingWorkspaceSwitch {
            target_index,
            close_expose_immediately: self.expose.active,
        });
    }

    /// Completa un cambio de espacio pendiente tras capturar el fotograma saliente e inicia
    /// la animación de deslizamiento horizontal si hubo captura válida.
    pub fn commit_pending_workspace_switch(&mut self, captured_any_output: bool) -> bool {
        let Some(pending) = self.pending_workspace_switch.take() else {
            return false;
        };
        if pending.target_index >= self.workspaces.count()
            || pending.target_index == self.workspaces.active_index
        {
            return false;
        }
        let direction = if pending.target_index > self.workspaces.active_index {
            1.0
        } else {
            -1.0
        };
        if pending.close_expose_immediately {
            self.expose.close_immediately();
        }
        self.apply_workspace_switch(pending.target_index);
        if captured_any_output && !is_reduced_motion() {
            self.workspace_transition = Some(
                crate::workspace_transition::WorkspaceTransitionState::new(direction),
            );
        }
        true
    }

    /// Intercambia inmediatamente las ventanas del espacio saliente y entrante en `Space`.
    pub fn apply_workspace_switch(&mut self, target_index: usize) {
        if target_index >= self.workspaces.count() || target_index == self.workspaces.active_index {
            return;
        }
        let old_index = self.workspaces.active_index;
        let current_windows: Vec<(smithay::desktop::Window, Point<i32, Logical>)> = self
            .space
            .elements()
            .filter_map(|w| self.space.element_location(w).map(|loc| (w.clone(), loc)))
            .collect();

        for (win, _) in &current_windows {
            self.space.unmap_elem(win);
        }
        self.workspaces.workspaces[old_index].hidden_windows = current_windows
            .into_iter()
            .map(|(window, location)| crate::workspaces::WorkspaceWindow { window, location })
            .collect();

        let incoming = std::mem::take(&mut self.workspaces.workspaces[target_index].hidden_windows);
        let mut top_win: Option<smithay::desktop::Window> = None;
        for entry in incoming {
            self.space
                .map_element(entry.window.clone(), entry.location, false);
            top_win = Some(entry.window);
        }
        self.space.refresh();
        self.workspaces.active_index = target_index;
        self.workspace_revision = self.workspace_revision.wrapping_add(1);
        malus_de_common::config::write_active_workspace_index(target_index);

        let serial = smithay::utils::SERIAL_COUNTER.next_serial();
        let next_surf = top_win.and_then(|w| w.wl_surface().map(|s| s.into_owned()));
        self.set_keyboard_focus_with_sync(next_surf.clone(), serial);
        self.notify_active_app(next_surf.as_ref());
        self.notify_running_apps();
        if self.expose.active {
            self.refresh_expose_layout();
        }
        if self.auto_tiling_enabled {
            self.relayout_auto_tiling();
        }
        tracing::info!(
            "🖥️ Espacio cambiado: Escritorio {} -> Escritorio {}",
            old_index + 1,
            target_index + 1
        );
    }

    /// Navega al espacio de trabajo relativo (`delta`: `-1` anterior, `+1` siguiente).
    pub fn switch_workspace_delta(&mut self, delta: isize) {
        let count = self.workspaces.count() as isize;
        if count <= 1 {
            return;
        }
        let current = self
            .pending_workspace_switch
            .map(|p| p.target_index)
            .unwrap_or(self.workspaces.active_index);
        let next = (current as isize + delta).clamp(0, count - 1) as usize;
        if next != current || next != self.workspaces.active_index {
            self.switch_workspace(next);
        }
    }

    /// Mueve una ventana desde el espacio activo hacia `target_index` (reubicándola en Exposé).
    pub fn move_window_to_workspace(
        &mut self,
        window: smithay::desktop::Window,
        orig_loc: Point<i32, Logical>,
        target_index: usize,
    ) {
        if target_index >= self.workspaces.count() || target_index == self.workspaces.active_index {
            self.expose.bump_revision();
            return;
        }
        let away = window.wl_surface().and_then(|s| {
            self.minimized_window_workspaces.remove(s.as_ref());
            self.minimized_windows.remove(s.as_ref())
        });
        let loc = self
            .space
            .element_location(&window)
            .or(away.map(|(_, loc)| loc))
            .unwrap_or(orig_loc);
        self.space.unmap_elem(&window);
        self.space.refresh();
        self.workspaces.workspaces[target_index]
            .hidden_windows
            .push(crate::workspaces::WorkspaceWindow {
                window,
                location: loc,
            });
        self.workspace_revision = self.workspace_revision.wrapping_add(1);
        self.notify_running_apps();
        if self.expose.active {
            self.refresh_expose_layout();
        }
        tracing::info!("🪟 Ventana movida a Escritorio {}", target_index + 1);
    }

    /// Construye los datos resumidos de miniaturas para la Barra de Espacios en `output`.
    pub fn space_thumbnails_for_output(
        &self,
        output: &Output,
    ) -> Vec<crate::expose::SpaceThumbnailInfo> {
        let out_geo = self.space.output_geometry(output).unwrap_or_default();
        let ow = out_geo.size.w.max(1) as f64;
        let oh = out_geo.size.h.max(1) as f64;
        let to_norm =
            |loc: Point<i32, Logical>, size: Size<i32, Logical>| -> Option<(f64, f64, f64, f64)> {
                let cx = loc.x + size.w.max(1) / 2;
                let cy = loc.y + size.h.max(1) / 2;
                if self.space.outputs().count() > 1 && !out_geo.contains((cx, cy)) {
                    return None;
                }
                let nx = ((loc.x - out_geo.loc.x) as f64 / ow).clamp(0.0, 0.95);
                let ny = ((loc.y - out_geo.loc.y) as f64 / oh).clamp(0.0, 0.95);
                let nw = (size.w.max(60) as f64 / ow).clamp(0.08, 1.0);
                let nh = (size.h.max(40) as f64 / oh).clamp(0.08, 1.0);
                Some((nx, ny, nw, nh))
            };

        self.workspaces
            .workspaces
            .iter()
            .enumerate()
            .map(|(idx, ws)| {
                let is_active = idx == self.workspaces.active_index;
                let mini_rects: Vec<(f64, f64, f64, f64)> = if is_active {
                    self.space
                        .elements()
                        .filter_map(|w| {
                            let loc = self.space.element_location(w)?;
                            to_norm(loc, w.geometry().size)
                        })
                        .collect()
                } else {
                    ws.hidden_windows
                        .iter()
                        .filter_map(|entry| to_norm(entry.location, entry.window.geometry().size))
                        .collect()
                };
                let default_es = format!("Escritorio {}", idx + 1);
                let display_name = if ws.name == default_es {
                    malus_de_common::i18n::tf(
                        "compositor.expose.desktop_n",
                        &[("n", &(idx + 1).to_string())],
                    )
                } else {
                    ws.name.clone()
                };
                crate::expose::SpaceThumbnailInfo {
                    index: idx,
                    name: display_name,
                    is_active,
                    mini_rects,
                }
            })
            .collect()
    }

    /// Inicia el seguimiento de gesto multitáctil de deslizamiento (`libinput` 3+ dedos).
    pub fn handle_gesture_swipe_begin(&mut self, fingers: u32) -> bool {
        let matches_configured = fingers >= 3
            && (fingers == self.input_cfg.trackpad_swipe_spaces_fingers as u32
                || fingers == self.input_cfg.trackpad_mission_control_fingers as u32
                || fingers == self.input_cfg.trackpad_app_expose_fingers as u32
                || (fingers == 3 && self.trackpad.pages_with_three())
                || (self.expose.active && self.expose.target_open));
        if !matches_configured {
            self.swipe_gesture.active = false;
            return false;
        }
        self.swipe_gesture = SwipeGestureState {
            active: true,
            fingers,
            accum_x: 0.0,
            accum_y: 0.0,
            last_dx: 0.0,
            last_dy: 0.0,
            kind: SwipeGestureKind::Undecided,
            was_open_at_start: self.expose.active && self.expose.target_open,
            app_expose_gesture: false,
        };
        true
    }

    /// Actualiza 1:1 el progreso de Exposé o el cambio de espacio durante un deslizamiento de 3+ dedos.
    pub fn handle_gesture_swipe_update(&mut self, dx: f64, dy: f64) -> bool {
        if !self.swipe_gesture.active {
            return false;
        }
        self.swipe_gesture.accum_x += dx;
        self.swipe_gesture.accum_y += dy;
        self.swipe_gesture.last_dx = dx;
        self.swipe_gesture.last_dy = dy;

        if self.swipe_gesture.kind == SwipeGestureKind::Undecided {
            let ax = self.swipe_gesture.accum_x.abs();
            let ay = self.swipe_gesture.accum_y.abs();
            if ax.max(ay) < 10.0 {
                return true;
            }
            if ay >= ax {
                self.swipe_gesture.kind = SwipeGestureKind::ExposeVertical;
                if !self.swipe_gesture.was_open_at_start {
                    let f = self.swipe_gesture.fingers;
                    if self.swipe_gesture.accum_y < 0.0 {
                        // Deslizar arriba -> Mission Control (si coincide con el número de dedos configurado)
                        if f == self.input_cfg.trackpad_mission_control_fingers as u32 {
                            self.open_expose(crate::expose::ExposeMode::Global);
                        }
                    } else if f == self.input_cfg.trackpad_app_expose_fingers as u32 {
                        // Deslizar abajo -> App Exposé de la app activa
                        self.swipe_gesture.app_expose_gesture = true;
                        let app_id = self
                            .get_active_window()
                            .and_then(|w| w.wl_surface().and_then(|s| toplevel_info(&s).0))
                            .unwrap_or_default();
                        let mode = if app_id.is_empty() {
                            crate::expose::ExposeMode::Global
                        } else {
                            crate::expose::ExposeMode::AppOnly { app_id }
                        };
                        self.open_expose(mode);
                    }
                    if self.expose.active {
                        self.expose.begin_gesture_scrub();
                    }
                } else {
                    self.expose.begin_gesture_scrub();
                }
            } else {
                self.swipe_gesture.kind = SwipeGestureKind::WorkspaceHorizontal;
            }
        }

        if self.swipe_gesture.kind == SwipeGestureKind::ExposeVertical && self.expose.active {
            let drag_span = 140.0;
            let progress = if self.swipe_gesture.was_open_at_start {
                1.0 - (self.swipe_gesture.accum_y / drag_span)
            } else if self.swipe_gesture.app_expose_gesture {
                self.swipe_gesture.accum_y / drag_span
            } else {
                -self.swipe_gesture.accum_y / drag_span
            };
            self.expose.set_gesture_progress(progress as f32);
        }

        true
    }

    /// Finaliza el gesto de deslizamiento decidiendo confirmar o revertir según umbral y velocidad.
    pub fn handle_gesture_swipe_end(&mut self, cancelled: bool) -> bool {
        if !self.swipe_gesture.active {
            return false;
        }
        let g = std::mem::take(&mut self.swipe_gesture);
        if cancelled {
            if g.kind == SwipeGestureKind::ExposeVertical && self.expose.active {
                self.expose.finish_gesture_scrub(g.was_open_at_start);
            }
            return true;
        }

        match g.kind {
            SwipeGestureKind::ExposeVertical => {
                if self.expose.active {
                    let p = self.expose.progress;
                    let commit_open = if g.was_open_at_start {
                        !(p < 0.70 || g.last_dy > 4.0)
                    } else if g.app_expose_gesture {
                        p >= 0.30 || (g.last_dy > 4.0 && p >= 0.12)
                    } else {
                        p >= 0.30 || (g.last_dy < -4.0 && p >= 0.12)
                    };
                    if commit_open {
                        self.expose.finish_gesture_scrub(true);
                    } else {
                        self.close_expose(None);
                    }
                }
            }
            SwipeGestureKind::WorkspaceHorizontal => {
                if g.fingers == 3 && self.trackpad.pages_with_three() {
                    if g.accum_x.abs() >= 60.0 {
                        self.turn_page(g.accum_x > 0.0);
                    }
                } else if g.fingers == self.input_cfg.trackpad_swipe_spaces_fingers as u32 {
                    if g.accum_x <= -60.0 {
                        self.switch_workspace_delta(1);
                    } else if g.accum_x >= 60.0 {
                        self.switch_workspace_delta(-1);
                    }
                }
            }
            SwipeGestureKind::Undecided => {}
        }
        true
    }

    /// Pide a la aplicación bajo el puntero la página anterior (`back`) o la siguiente, con el botón que
    /// llevan los ratones para eso.
    fn turn_page(&mut self, back: bool) {
        let Some(pointer) = self.seat.get_pointer().filter(|p| !p.is_grabbed()) else {
            return;
        };
        let button = if back { crate::trackpad::BTN_BACK } else { crate::trackpad::BTN_FORWARD };
        let time = crate::desktop_on_demand::monotonic_msec();
        for state in [smithay::backend::input::ButtonState::Pressed, smithay::backend::input::ButtonState::Released] {
            let serial = smithay::utils::SERIAL_COUNTER.next_serial();
            pointer.button(self, &smithay::input::pointer::ButtonEvent { button, state, serial, time });
        }
        pointer.frame(self);
    }

    /// Botón del dispositivo `device`: con cuál hay que quedarse, o `None` si es parte de un gesto.
    pub(crate) fn trackpad_button(&mut self, device: &str, button: u32, pressed: bool) -> Option<u32> {
        use crate::trackpad::{Click, DOUBLE_TAP};
        if !pressed {
            return self.trackpad.release(button);
        }
        let contacts = self.trackpad.pads.contacts(device).filter(|_| !self.trackpad.pads.is_mouse(device));
        let Some(contacts) = contacts else {
            self.touch_mouse.clicked();
            return Some(self.trackpad.press_mouse(button, &self.input_cfg));
        };
        if button == 0x112 && contacts.is_empty() && self.zoom.on_trackpad_middle_tap(Instant::now()) {
            self.trackpad.swallow_press(button);
            return None;
        }
        match self.trackpad.press(button, &contacts, &self.input_cfg, Instant::now()) {
            Click::Deliver(button) => Some(button),
            Click::Swallow => None,
            Click::SmartZoom => {
                self.smart_zoom();
                None
            }
            Click::Wait(tap) => {
                let timer = smithay::reexports::calloop::timer::Timer::from_duration(DOUBLE_TAP);
                let waits = self.loop_handle.as_ref().is_some_and(|handle| {
                    handle
                        .insert_source(timer, move |_, _, state: &mut MalusState| {
                            state.finish_tap(tap);
                            smithay::reexports::calloop::timer::TimeoutAction::Drop
                        })
                        .is_ok()
                });
                if !waits {
                    self.finish_tap(tap);
                }
                None
            }
        }
    }

    /// Si `device` es un ratón táctil, atiende a sus dedos. libinput no cuenta nada de ellos, así que se
    /// escucha el mismo dispositivo: el aviso solo dice que hay algo nuevo, y los eventos los lee él.
    pub(crate) fn watch_touch_mouse(&mut self, device: &str) {
        use smithay::reexports::calloop::{generic::Generic, Interest, Mode, PostAction};
        let Some(handle) = self.loop_handle.clone() else {
            return;
        };
        if let Some(old) = self.touch_mouse_sources.remove(device) {
            handle.remove(old);
        }
        let Some(fd) = self.trackpad.pads.watch(device) else {
            return;
        };
        let name = device.to_string();
        // Por flancos: un dispositivo retirado avisaría sin parar.
        let source = handle.insert_source(Generic::new(fd, Interest::READ, Mode::Edge), move |_, _, state: &mut MalusState| {
            Ok(if state.touch_mouse_changed(&name) { PostAction::Continue } else { PostAction::Remove })
        });
        if let Ok(token) = source {
            self.touch_mouse_sources.insert(device.to_string(), token);
        }
    }

    /// Mira los dedos del ratón táctil `device` y hace su gesto. Devuelve si el dispositivo sigue ahí.
    fn touch_mouse_changed(&mut self, device: &str) -> bool {
        use crate::touch_mouse::Gesture;
        let Some(contacts) = self.trackpad.pads.contacts(device) else {
            return false;
        };
        let gesture = self.touch_mouse.touched(&contacts, Instant::now());
        if self.is_session_locked() || self.spatial.is_capturing_universal_control() {
            return true;
        }
        match gesture {
            Some(Gesture::SmartZoom) => self.smart_zoom(),
            Some(Gesture::MissionControl) => self.toggle_expose(crate::expose::ExposeMode::Global),
            Some(Gesture::Page { back }) => self.turn_page(back),
            Some(Gesture::Space(delta)) => self.switch_workspace_delta(delta),
            None => {}
        }
        true
    }

    /// Un desplazamiento lateral de un ratón táctil que en realidad es un gesto de dos dedos.
    pub(crate) fn touch_mouse_swallows(&self, device: &str, sideways: Option<f64>) -> bool {
        sideways.is_some_and(|amount| amount != 0.0) && self.trackpad.pads.is_mouse(device) && self.touch_mouse.swallows_sideways()
    }

    /// El segundo toque no llegó: el primero era un clic secundario.
    fn finish_tap(&mut self, tap: u64) {
        if self.trackpad.take_waiting(tap, &self.input_cfg) {
            for state in [smithay::backend::input::ButtonState::Pressed, smithay::backend::input::ButtonState::Released] {
                let input = crate::backend::drm::ButtonInput { button: crate::trackpad::BTN_RIGHT, state, time: crate::desktop_on_demand::monotonic_msec() };
                crate::backend::drm::pointer_button(self, input);
            }
        }
    }

    /// Zoom inteligente: un pellizco completo, hecho solo, sobre lo que haya bajo el puntero. Lo entiende
    /// cualquier aplicación con zoom. Sobre lo que ya amplió, vuelve al tamaño de antes.
    fn smart_zoom(&mut self) {
        use smithay::input::pointer::{GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent};
        const SCALE: f64 = 1.8;
        const STEPS: u32 = 14;
        let (Some(pointer), Some(handle)) = (self.seat.get_pointer(), self.loop_handle.clone()) else {
            return;
        };
        let Some(focus) = pointer.current_focus() else {
            return;
        };
        let closer = self.smart_zoomed.take().is_none_or(|zoomed| zoomed != focus);
        if closer {
            self.smart_zoomed = Some(focus);
        }
        let target = if closer { SCALE } else { 1.0 / SCALE };
        let serial = smithay::utils::SERIAL_COUNTER.next_serial();
        pointer.gesture_pinch_begin(self, &GesturePinchBeginEvent { serial, time: crate::desktop_on_demand::monotonic_msec(), fingers: 2 });
        let mut step = 0;
        let ended = pointer.clone();
        let started = handle.insert_source(smithay::reexports::calloop::timer::Timer::immediate(), move |_, _, state: &mut MalusState| {
            use smithay::reexports::calloop::timer::TimeoutAction;
            step += 1;
            let x = f64::from(step) / f64::from(STEPS);
            let scale = target.powf(x * x * (3.0 - 2.0 * x));
            let time = crate::desktop_on_demand::monotonic_msec();
            pointer.gesture_pinch_update(state, &GesturePinchUpdateEvent { time, delta: (0.0, 0.0).into(), scale, rotation: 0.0 });
            if step < STEPS {
                return TimeoutAction::ToDuration(Duration::from_millis(16));
            }
            let serial = smithay::utils::SERIAL_COUNTER.next_serial();
            pointer.gesture_pinch_end(state, &GesturePinchEndEvent { serial, time, cancelled: false });
            TimeoutAction::Drop
        });
        if started.is_err() {
            let serial = smithay::utils::SERIAL_COUNTER.next_serial();
            ended.gesture_pinch_end(self, &GesturePinchEndEvent { serial, time: crate::desktop_on_demand::monotonic_msec(), cancelled: true });
        }
    }

    /// Desplazamiento con dos dedos en `device`. Devuelve si es el gesto del centro de notificaciones, que no
    /// llega a las ventanas.
    pub(crate) fn trackpad_scroll(&mut self, device: &str, dx: f64, dy: f64) -> bool {
        use crate::trackpad::Scroll;
        if self.is_session_locked() {
            return false;
        }
        // Con el desplazamiento natural libinput da la vuelta al movimiento de los dedos.
        let way = if self.input_cfg.natural_scrolling { -1.0 } else { 1.0 };
        let open = !self.notification_center_glass_regions.is_empty();
        let pads = self.trackpad.pads.clone();
        match self.trackpad.scroll(dx * way, dy * way, open, || pads.contacts(device)) {
            Scroll::Pass => false,
            Scroll::Swallow => true,
            Scroll::OpenNotifications => {
                self.ipc_broadcaster.broadcast(&IpcMessage::ToggleNotificationCenter);
                true
            }
        }
    }

    /// Inicia un gesto multitáctil de pellizco de 4 dedos (Apps / Mostrar escritorio).
    pub fn handle_gesture_pinch_begin(&mut self, fingers: u32) -> bool {
        if fingers >= 4
            && (self.input_cfg.trackpad_apps_gesture || self.input_cfg.show_desktop_gesture)
        {
            self.pinch_gesture = PinchGestureState {
                active: true,
                fingers,
                last_scale: 1.0,
                triggered: false,
                desktop_was_shown: self.show_desktop.is_open(),
            };
            return true;
        }
        self.pinch_gesture.active = false;
        false
    }

    /// Actualiza un gesto de pellizco de 4 dedos: juntar abre la lista de aplicaciones, o devuelve las
    /// ventanas si se ve el escritorio; separar las aparta, siguiendo a los dedos.
    pub fn handle_gesture_pinch_update(&mut self, scale: f64) -> bool {
        if !self.pinch_gesture.active {
            return false;
        }
        self.pinch_gesture.last_scale = scale;
        if self.pinch_gesture.triggered {
            return true;
        }
        let was_shown = self.pinch_gesture.desktop_was_shown;
        if self.input_cfg.show_desktop_gesture && self.scrub_show_desktop(was_shown, scale) {
            return true;
        }
        if scale <= 0.72 && !was_shown && self.input_cfg.trackpad_apps_gesture {
            self.pinch_gesture.triggered = true;
            self.toggle_canopy_apps();
        }
        true
    }

    /// Finaliza el gesto de pellizco de 4 dedos.
    pub fn handle_gesture_pinch_end(&mut self, cancelled: bool) -> bool {
        if !self.pinch_gesture.active {
            return false;
        }
        self.finish_show_desktop_scrub(self.pinch_gesture.desktop_was_shown, cancelled);
        self.pinch_gesture = PinchGestureState::default();
        true
    }

    /// Cierra la ventana especificada por su window_id
    pub fn close_window_by_id(&mut self, window_id: u64) {
        tracing::info!("🚪 AppSwitcher: cerrando ventana id={}", window_id);
        let target = self
            .space
            .elements()
            .find(|w| {
                w.wl_surface()
                    .as_ref()
                    .and_then(|s| self.window_ids.get(s.as_ref()))
                    == Some(&window_id)
            })
            .cloned();

        if let Some(win) = target {
            self.record_close_button_hint(&win);
            if let Some(toplevel) = win.toplevel() {
                toplevel.send_close();
            } else if let Some(x11) = win.x11_surface() {
                let _ = x11.close();
            }
        } else if let Some(surf) = self
            .minimized_windows
            .keys()
            .find(|s| self.window_ids.get(*s) == Some(&window_id))
            .cloned()
        {
            if let Some((win, _)) = self.minimized_windows.remove(&surf) {
                self.minimized_window_workspaces.remove(&surf);
                self.remove_minimized_thumbnail(window_id);
                if let Some(toplevel) = win.toplevel() {
                    toplevel.send_close();
                } else if let Some(x11) = win.x11_surface() {
                    let _ = x11.close();
                }
                self.notify_minimized_windows();
            }
        }
    }

    /// Oculta / minimiza la ventana especificada por su window_id vía Genie Effect
    pub fn hide_window_by_id(&mut self, window_id: u64) {
        tracing::info!("🪟 AppSwitcher: ocultando ventana id={}", window_id);
        let target = self
            .space
            .elements()
            .find(|w| {
                w.wl_surface()
                    .as_ref()
                    .and_then(|s| self.window_ids.get(s.as_ref()))
                    == Some(&window_id)
            })
            .cloned();

        if let Some(win) = target {
            if let Some(toplevel) = win.toplevel().cloned() {
                self.minimize_toplevel(&toplevel);
            }
        }
    }

    /// Las ventanas en vivo, en cascada o en fila; si no, la barra de iconos.
    pub fn app_switcher_uses_deck(&self) -> bool {
        self.app_switcher_style != AppSwitcherStyle::Classic
    }

    pub fn tick_app_switcher(&mut self, now: Instant) {
        if self.app_switcher.deck.active {
            let _ = self.app_switcher.deck.tick(now);
        }
        // La barra solo se repinta cuando cambia algo: abierta y quieta no gasta gráfica.
        self.app_switcher.closed_dirty |= self.app_switcher.bar.tick(now);
    }

    /// Hay que repintar las pantallas porque el selector ha cambiado o se ha cerrado.
    pub fn take_app_switcher_dirty(&mut self) -> bool {
        let dirty = self.app_switcher.closed_dirty || self.app_switcher.deck.take_closed_dirty();
        self.app_switcher.closed_dirty = false;
        dirty
    }

    pub fn deck_should_render_on_output(&self, output_name: &str) -> bool {
        self.app_switcher_uses_deck() && self.app_switcher.deck.should_render_on_output(output_name)
    }

    fn collect_deck_origin_rects(&self) -> HashMap<u64, Rectangle<i32, Logical>> {
        let mut rects = HashMap::new();
        for win in self.space.elements() {
            let Some(loc) = self.space.element_location(win) else {
                continue;
            };
            let Some(surf) = win.wl_surface() else {
                continue;
            };
            let Some(&wid) = self.window_ids.get(surf.as_ref()) else {
                continue;
            };
            let ssd_top = if window_uses_ssd(win) {
                crate::ssd::SSD_TITLEBAR_HEIGHT
            } else {
                0
            };
            let sz = win.geometry().size;
            rects.insert(
                wid,
                Rectangle::new(
                    (loc.x, loc.y - ssd_top).into(),
                    (sz.w.max(1), sz.h.max(1) + ssd_top).into(),
                ),
            );
        }
        rects
    }

    fn focus_or_unminimize_for_deck_close(&mut self, window_id: u64) {
        let min_surf = self
            .minimized_windows
            .iter()
            .find(|(s, _)| self.window_ids.get(*s) == Some(&window_id))
            .map(|(s, _)| s.clone());

        // La trae ya colocada: el selector la lleva desde su carta. Lo que se aparta vuela a la franja.
        if min_surf.is_some() && self.stage_activate(window_id, false) {
            let places = self.collect_deck_origin_rects();
            for item in &mut self.app_switcher.items {
                item.is_minimized = !places.contains_key(&item.window_id);
            }
            self.app_switcher.deck.origin_rects = places;
            return;
        }

        if let Some(surf) = min_surf {
            if let Some((win, loc)) = self.minimized_windows.remove(&surf) {
                self.minimized_window_workspaces.remove(&surf);
                self.remove_minimized_thumbnail(window_id);
                self.dock_slots.remove(&window_id);
                self.space.map_element(win.clone(), loc, true);
                let serial = smithay::utils::SERIAL_COUNTER.next_serial();
                self.set_keyboard_focus_with_sync(Some(surf.clone()), serial);
                self.notify_active_app(Some(&surf));
                self.notify_running_apps();
                self.notify_minimized_windows();

                let ssd_top = if window_uses_ssd(&win) {
                    crate::ssd::SSD_TITLEBAR_HEIGHT
                } else {
                    0
                };
                let sz = win.geometry().size;
                self.app_switcher.deck.origin_rects.insert(
                    window_id,
                    Rectangle::new(
                        (loc.x, loc.y - ssd_top).into(),
                        (sz.w.max(1), sz.h.max(1) + ssd_top).into(),
                    ),
                );
                if let Some(item) = self
                    .app_switcher
                    .items
                    .iter_mut()
                    .find(|it| it.window_id == window_id)
                {
                    item.is_minimized = false;
                }
                return;
            }
        }

        self.switch_to_window(window_id);
    }

    fn target_app_switcher_output(
        &self,
        pointer_loc: Option<Point<f64, Logical>>,
    ) -> Option<Output> {
        if let Some(pt) = pointer_loc {
            if let Some(out) = self.space.outputs().find(|o| {
                self.space
                    .output_geometry(o)
                    .is_some_and(|g| g.to_f64().contains(pt))
            }) {
                return Some(out.clone());
            }
        }
        if let Some(win) = self.get_active_window() {
            if let Some(out) = self.origin_output_for_window(&win) {
                return Some(out);
            }
        }
        self.primary_output()
    }

    pub fn open_app_switcher(&mut self, reverse: bool, pointer_loc: Option<Point<f64, Logical>>) {
        let target_output = self.target_app_switcher_output(pointer_loc);
        let items = self.build_app_switcher_items(target_output.as_ref());
        if items.is_empty() {
            tracing::info!(
                "🔀 AppSwitcher: no hay ventanas abiertas en la pantalla objetivo, ignorando"
            );
            return;
        }
        let initial_idx = if items.len() > 1 {
            if reverse {
                items.len() - 1
            } else {
                1
            }
        } else {
            0
        };
        self.app_switcher.items = items;
        self.app_switcher.selected_index = initial_idx;
        self.app_switcher.is_active = true;
        self.app_switcher.closed_dirty = false;

        if self.app_switcher_uses_deck() {
            // Las ventanas en vivo salen de su sitio, no del borde.
            self.show_desktop.clear();
            let origin_rects = self.collect_deck_origin_rects();
            self.app_switcher.bar.clear();
            self.app_switcher.deck.arrangement = match self.app_switcher_style {
                AppSwitcherStyle::Row => crate::app_switcher::DeckArrangement::Row,
                _ => crate::app_switcher::DeckArrangement::Cascade,
            };
            self.app_switcher.deck.reset_on_open(
                target_output.map(|o| o.name()),
                initial_idx,
                origin_rects,
                Instant::now(),
            );
        } else {
            self.app_switcher.deck.clear();
            self.app_switcher.bar.open(target_output.map(|o| o.name()));
        }
    }

    pub fn step_app_switcher(&mut self, forward: bool) {
        let len = self.app_switcher.items.len();
        if len == 0 {
            return;
        }
        let idx = if forward {
            (self.app_switcher.selected_index + 1) % len
        } else {
            (self.app_switcher.selected_index + len - 1) % len
        };
        self.app_switcher.selected_index = idx;
        if self.app_switcher_uses_deck() {
            self.app_switcher.deck.retarget_focus(idx, Instant::now());
        } else {
            self.app_switcher.bar.touch();
        }
    }

    pub fn commit_app_switcher(&mut self) {
        let idx = self.app_switcher.selected_index;
        self.commit_app_switcher_at(idx);
    }

    pub fn commit_app_switcher_at(&mut self, index: usize) {
        let target_id = self.app_switcher.items.get(index).map(|i| i.window_id);
        let now = Instant::now();
        self.app_switcher.is_active = false;
        self.app_switcher.selected_index = index.min(self.app_switcher.items.len().saturating_sub(1));
        if self.app_switcher_uses_deck() {
            self.app_switcher
                .deck
                .retarget_focus(self.app_switcher.selected_index, now);
            if let Some(window_id) = target_id {
                self.focus_or_unminimize_for_deck_close(window_id);
            }
            self.app_switcher.deck.begin_close(now);
        } else {
            self.app_switcher.bar.close(now);
            if let Some(window_id) = target_id {
                self.switch_to_window(window_id);
            }
        }
    }

    pub fn dismiss_app_switcher(&mut self) {
        let now = Instant::now();
        self.app_switcher.is_active = false;
        if self.app_switcher_uses_deck() {
            self.app_switcher.deck.begin_close(now);
        } else {
            self.app_switcher.bar.close(now);
        }
    }

    pub fn dismiss_app_switcher_immediately(&mut self) {
        let was_deck = (self.app_switcher.is_active || self.app_switcher.deck.active)
            && self.app_switcher_uses_deck();
        self.app_switcher.is_active = false;
        self.app_switcher.deck.clear();
        self.app_switcher.bar.clear();
        if was_deck {
            self.app_switcher.closed_dirty = true;
        }
    }

    pub fn close_selected_app_switcher_window(&mut self) {
        if self.app_switcher.items.is_empty() {
            return;
        }
        let idx = self
            .app_switcher
            .selected_index
            .min(self.app_switcher.items.len() - 1);
        let target_id = self.app_switcher.items[idx].window_id;
        self.close_window_by_id(target_id);
        self.app_switcher.items.remove(idx);
        if self.app_switcher.items.is_empty() {
            self.dismiss_app_switcher();
            return;
        }
        let new_idx = idx.min(self.app_switcher.items.len() - 1);
        self.app_switcher.selected_index = new_idx;
        if self.app_switcher_uses_deck() {
            self.app_switcher
                .deck
                .retarget_focus(new_idx, Instant::now());
        } else {
            self.app_switcher.bar.touch();
        }
    }

    pub fn hide_selected_app_switcher_window(&mut self) {
        if self.app_switcher.items.is_empty() {
            return;
        }
        let idx = self
            .app_switcher
            .selected_index
            .min(self.app_switcher.items.len() - 1);
        let target_id = self.app_switcher.items[idx].window_id;
        self.hide_window_by_id(target_id);
        self.app_switcher.items[idx].is_minimized = true;
        self.app_switcher.deck.origin_rects.remove(&target_id);
    }

    pub fn deck_windows_for_render(
        &self,
    ) -> Vec<(u64, smithay::desktop::Window, Size<i32, Logical>, bool)> {
        let mut out = Vec::new();
        for win in self.space.elements() {
            if let Some(surf) = win.wl_surface() {
                if let Some(&wid) = self.window_ids.get(surf.as_ref()) {
                    let uses_ssd = window_uses_ssd(win);
                    let tb = if uses_ssd {
                        crate::ssd::SSD_TITLEBAR_HEIGHT
                    } else {
                        0
                    };
                    let sz = win.geometry().size;
                    out.push((
                        wid,
                        win.clone(),
                        Size::from((sz.w.max(1), sz.h.max(1) + tb)),
                        uses_ssd,
                    ));
                }
            }
        }
        for (surf, (win, _)) in &self.minimized_windows {
            if let Some(&wid) = self.window_ids.get(surf) {
                let uses_ssd = window_uses_ssd(win);
                let tb = if uses_ssd {
                    crate::ssd::SSD_TITLEBAR_HEIGHT
                } else {
                    0
                };
                let sz = win.geometry().size;
                out.push((
                    wid,
                    win.clone(),
                    Size::from((sz.w.max(1), sz.h.max(1) + tb)),
                    uses_ssd,
                ));
            }
        }
        out
    }

    fn deck_active_output_geometry(&self) -> Option<Rectangle<i32, Logical>> {
        let target = self
            .app_switcher
            .deck
            .output_name
            .as_deref()
            .and_then(|name| self.space.outputs().find(|o| o.name() == name))
            .or_else(|| self.space.outputs().next())?;
        self.space.output_geometry(target)
    }

    fn deck_layout_size_inputs(&self) -> Vec<(u64, Size<i32, Logical>)> {
        let windows = self.deck_windows_for_render();
        self.app_switcher
            .items
            .iter()
            .map(|item| {
                let sz = windows
                    .iter()
                    .find(|(id, ..)| *id == item.window_id)
                    .map(|(_, _, sz, _)| *sz)
                    .unwrap_or_else(|| Size::from((1080, 700)));
                (item.window_id, sz)
            })
            .collect()
    }

    /// Lo que hay de la barra de iconos bajo el puntero.
    fn app_switcher_bar_hit(&self, point: Point<f64, Logical>) -> crate::app_switcher_bar::Hit {
        let bar = &self.app_switcher.bar;
        let Some((geo, output)) = self.space.outputs().find(|o| bar.is_on_output(&o.name())).and_then(|o| {
            Some((self.space.output_geometry(o)?, o))
        }) else {
            return crate::app_switcher_bar::Hit::Outside;
        };
        let scale = output.current_scale().fractional_scale();
        let size = geo.size.to_f64().to_physical(scale).to_i32_round();
        let local = (point - geo.loc.to_f64()).to_physical(scale);
        bar.hit(size, scale, self.app_switcher.items.len(), local)
    }

    pub fn handle_app_switcher_pointer_motion(&mut self, point: Point<f64, Logical>) -> bool {
        if !self.app_switcher.is_active {
            return false;
        }
        if !self.app_switcher_uses_deck() {
            if let crate::app_switcher_bar::Hit::Icon(index) = self.app_switcher_bar_hit(point) {
                if index != self.app_switcher.selected_index {
                    self.app_switcher.selected_index = index;
                    self.app_switcher.bar.touch();
                }
            }
            return true;
        }
        self.app_switcher.deck.hovered_index = self.deck_active_output_geometry().and_then(|geo| {
            let size_inputs = self.deck_layout_size_inputs();
            let layouts = self.app_switcher.deck.layout(geo, &size_inputs);
            crate::app_switcher::hit_test_deck_card(&layouts, point)
        });
        true
    }

    pub fn handle_app_switcher_pointer_button(
        &mut self,
        point: Point<f64, Logical>,
        button_code: u32,
        is_pressed: bool,
    ) -> bool {
        if !self.app_switcher.is_active {
            return false;
        }
        if !self.app_switcher_uses_deck() {
            if is_pressed && button_code == 0x110 {
                match self.app_switcher_bar_hit(point) {
                    crate::app_switcher_bar::Hit::Icon(index) => self.commit_app_switcher_at(index),
                    crate::app_switcher_bar::Hit::Panel => {}
                    crate::app_switcher_bar::Hit::Outside => self.dismiss_app_switcher(),
                }
            }
            return true;
        }
        if is_pressed && button_code == 0x110 {
            let hit = self.deck_active_output_geometry().and_then(|geo| {
                let size_inputs = self.deck_layout_size_inputs();
                let layouts = self.app_switcher.deck.layout(geo, &size_inputs);
                crate::app_switcher::hit_test_deck_card(&layouts, point)
            });
            if let Some(idx) = hit {
                self.commit_app_switcher_at(idx);
            } else {
                self.dismiss_app_switcher();
            }
        }
        true
    }

    pub fn handle_app_switcher_axis(&mut self, delta: f64) -> bool {
        if !self.app_switcher.is_active {
            return false;
        }
        if delta.abs() > 0.01 {
            self.step_app_switcher(delta > 0.0);
        }
        true
    }
}

/// Aplica un modo de Aero Snap / Tiling a una ventana de manera atómica
pub fn snap_window(
    state: &mut MalusState,
    window: &smithay::desktop::Window,
    mode: SnapMode,
    usable_zone: Rectangle<i32, Logical>,
) {
    let placement = crate::snap_refit::SnapPlacement {
        mode,
        usable: usable_zone,
        margin: 0,
    };
    place_snapped(state, window, placement, true);
}

/// Como [`snap_window`], con margen alrededor y, si `raise` es falso, sin activar la ventana.
pub fn place_snapped(
    state: &mut MalusState,
    window: &smithay::desktop::Window,
    placement: crate::snap_refit::SnapPlacement,
    raise: bool,
) {
    let mode = placement.mode;
    let usable_zone = crate::snap_refit::zone_with_margin(placement.usable, placement.margin);
    let Some(surface) = window.wl_surface() else {
        return;
    };
    let surface = surface.into_owned();
    if mode == SnapMode::CenterRestore {
        state.snap_placements.remove(&surface);
    } else {
        state.snap_placements.insert(surface.clone(), placement);
    }

    let cur_loc = state.space.element_location(window).unwrap_or_default();
    let cur_geo = window.geometry();

    // Si ya había una transición en vuelo para esta ventana, capturamos su geometría actual como punto de partida suave
    let (start_loc, start_size) = if let Some(existing) = state.snap_transitions.get(&surface) {
        existing.current_geometry(Instant::now())
    } else {
        (cur_loc, cur_geo.size)
    };

    let is_currently_snapped = is_window_snapped(window);

    // Guardar geometría previa flotante SOLO si la ventana no estaba ya snapped y su tamaño actual es válido
    if mode != SnapMode::CenterRestore
        && !is_currently_snapped
        && cur_geo.size.w > 150
        && cur_geo.size.h > 150
    {
        state
            .window_restore_geometries
            .insert(surface.clone(), (start_loc, start_size));
    }

    let ssd_top = if window_uses_ssd(window) {
        crate::ssd::SSD_TITLEBAR_HEIGHT
    } else {
        0
    };

    let (target_loc, target_size, xdg_states) = if mode == SnapMode::CenterRestore {
        if let Some((saved_loc, saved_size)) =
            state.window_restore_geometries.get(&surface).copied()
        {
            let size_opt = if saved_size.w > 100 && saved_size.h > 100 {
                Some(saved_size)
            } else {
                None
            };
            (saved_loc, size_opt, vec![])
        } else {
            snap_target_geometry(mode, usable_zone, ssd_top)
        }
    } else {
        snap_target_geometry(mode, usable_zone, ssd_top)
    };

    let min_y = usable_zone.loc.y + ssd_top;
    let mut target_loc = target_loc;
    if target_loc.y < min_y {
        target_loc.y = min_y;
    }

    let final_target_size = target_size.unwrap_or(start_size);

    tracing::info!(
        "🪟 Aero Snap aplicado: modo={:?}, loc={:?}, size={:?}",
        mode,
        target_loc,
        target_size
    );

    // Si hay un cambio perceptible en posición o tamaño, iniciamos la transición suave
    if (start_loc != target_loc || start_size != final_target_size)
        && start_size.w > 0
        && start_size.h > 0
    {
        let mut transition = SnapTransition::new(
            start_loc,
            start_size,
            target_loc,
            final_target_size,
            SNAP_TRANSITION_DURATION,
        );
        if window.toplevel().is_some() && target_size.is_some() {
            transition = transition.synced_with_client(cur_geo.size);
        }
        state.snap_transitions.insert(surface.clone(), transition);
    } else {
        state.snap_transitions.remove(&surface);
    }

    if let Some(toplevel) = window.toplevel() {
        toplevel.with_pending_state(|top_state| {
            top_state.size = target_size;
            unset_snap_states(top_state);
            for s in xdg_states {
                top_state.states.set(s);
            }
        });
        state.send_snap_configure(toplevel);
    } else if let Some(x11) = window.x11_surface() {
        let is_max = mode == SnapMode::Maximize;
        let _ = x11.set_maximized(is_max);
        let _ = x11.configure(Some(Rectangle::new(target_loc, final_target_size)));
    }

    state.space.map_element(window.clone(), target_loc, raise);
    if raise {
        state.space.raise_element(window, true);
    }
}

/// Calcula el límite máximo de ventanas en mosaico para una pantalla según su resolución lógica.
/// - Pantallas pequeñas (`width < 2000`): 2 ventanas (ej. 1366×768, 1920×1080, 4K @ 200%)
/// - Pantallas grandes (`2000 <= width < 3200`): 3 ventanas (ej. 2560×1080, 2560×1440, 4K @ 150%)
/// - Pantallas enormes (`width >= 3200`): 6 ventanas (ej. 3440×1440, 3840×2160, 5120×1440)
pub fn auto_tiling_capacity_for_size(size: Size<i32, Logical>) -> usize {
    if size.w >= 3200 {
        6
    } else if size.w >= 2000 {
        3
    } else {
        2
    }
}

/// Destino elegido por el planificador de Auto-Tiling para una ventana recién abierta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewWindowTileTarget {
    /// Mantener en el escritorio activo y colocar en el monitor `output_idx`.
    CurrentWorkspace { output_idx: usize },
    /// Mover a un escritorio virtual existente `workspace_idx` (y cambiar a él).
    ExistingWorkspace { workspace_idx: usize },
    /// Crear un nuevo escritorio virtual en `workspace_idx` y mover ahí (y cambiar a él).
    CreateWorkspace { workspace_idx: usize },
    /// Todos los escritorios hasta `max_workspaces` están llenos: fallback en el escritorio actual
    /// sobre el monitor menos cargado para no perder la ventana.
    FallbackWorkspace { workspace_idx: usize, output_idx: usize },
}

/// Planifica dónde debe ubicarse una ventana recién abierta respetando:
/// 1) Capacidad individual de su monitor preferido;
/// 2) Resto de monitores conectados en el mismo escritorio activo;
/// 3) Desbordamiento a otro escritorio virtual (creando uno nuevo hasta `max_workspaces`).
pub fn plan_new_window_placement(
    output_capacities: &[usize],
    preferred_output_idx: usize,
    active_output_counts: &[usize],
    active_ws: usize,
    workspace_window_counts: &[usize],
    max_workspaces: usize,
) -> NewWindowTileTarget {
    if output_capacities.is_empty() {
        return NewWindowTileTarget::CurrentWorkspace { output_idx: 0 };
    }

    let pref = preferred_output_idx.min(output_capacities.len() - 1);
    if active_output_counts.get(pref).copied().unwrap_or(0) < output_capacities[pref] {
        return NewWindowTileTarget::CurrentWorkspace { output_idx: pref };
    }

    for (idx, &cap) in output_capacities.iter().enumerate() {
        if idx == pref {
            continue;
        }
        if active_output_counts.get(idx).copied().unwrap_or(0) < cap {
            return NewWindowTileTarget::CurrentWorkspace { output_idx: idx };
        }
    }

    let ws_cap: usize = output_capacities.iter().sum::<usize>().max(1);
    let ws_len = workspace_window_counts.len();

    // 1. Buscar un escritorio posterior existente con espacio disponible.
    for (ws_idx, &count) in workspace_window_counts
        .iter()
        .enumerate()
        .skip(active_ws.saturating_add(1))
    {
        if count < ws_cap {
            return NewWindowTileTarget::ExistingWorkspace {
                workspace_idx: ws_idx,
            };
        }
    }

    // 2. Si todavía podemos crear un escritorio virtual nuevo, crearlo hacia adelante.
    if ws_len < max_workspaces {
        return NewWindowTileTarget::CreateWorkspace {
            workspace_idx: ws_len,
        };
    }

    // 3. Con todos los escritorios creados, revisar escritorios anteriores con espacio libre.
    for (ws_idx, &count) in workspace_window_counts
        .iter()
        .enumerate()
        .take(active_ws.min(ws_len))
    {
        if count < ws_cap {
            return NewWindowTileTarget::ExistingWorkspace {
                workspace_idx: ws_idx,
            };
        }
    }

    // 4. Fallback seguro si todos los escritorios están llenos: monitor menos cargado del escritorio activo.
    let least_loaded = (0..output_capacities.len())
        .min_by_key(|&idx| active_output_counts.get(idx).copied().unwrap_or(0))
        .unwrap_or(0);
    NewWindowTileTarget::FallbackWorkspace {
        workspace_idx: active_ws,
        output_idx: least_loaded,
    }
}

/// Plan puro de rebalanceo del escritorio activo entre monitores y desbordamiento a otros escritorios.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebalancePlan {
    /// Para cada monitor `i`, índices de las ventanas asignadas a él.
    pub per_output: Vec<Vec<usize>>,
    /// Ventanas excedentes que deben moverse a otros escritorios: `(window_idx, target_ws_idx)`.
    pub overflow_to_workspaces: Vec<(usize, usize)>,
}

/// Rebalancea una lista ordenada de ventanas del escritorio activo respetando las capacidades
/// por pantalla (`capacities`), llenando primero monitores libres del mismo escritorio y enviando
/// el resto a escritorios virtuales disponibles (creando hasta `max_workspaces`).
pub fn plan_active_workspace_rebalance(
    capacities: &[usize],
    initial_assignments: &[usize],
    active_ws: usize,
    workspace_window_counts: &[usize],
    max_workspaces: usize,
) -> RebalancePlan {
    let mut per_output: Vec<Vec<usize>> = vec![Vec::new(); capacities.len()];
    if capacities.is_empty() || initial_assignments.is_empty() {
        return RebalancePlan {
            per_output,
            overflow_to_workspaces: Vec::new(),
        };
    }

    // Paso 1: conservar cada ventana en su monitor actual mientras no exceda su capacidad.
    let mut excess = Vec::new();
    for (win_idx, &mon_idx) in initial_assignments.iter().enumerate() {
        let m = if mon_idx < capacities.len() {
            mon_idx
        } else {
            0
        };
        if per_output[m].len() < capacities[m] {
            per_output[m].push(win_idx);
        } else {
            excess.push(win_idx);
        }
    }

    // Paso 2: repartir excedentes en otros monitores conectados del mismo escritorio.
    let mut ws_overflow = Vec::new();
    for win_idx in excess {
        if let Some(free_mon) = (0..capacities.len()).find(|&m| per_output[m].len() < capacities[m])
        {
            per_output[free_mon].push(win_idx);
        } else {
            ws_overflow.push(win_idx);
        }
    }

    // Paso 3: desbordar el remanente a otros escritorios virtuales.
    let mut overflow_to_workspaces = Vec::new();
    if !ws_overflow.is_empty() {
        let ws_cap: usize = capacities.iter().sum::<usize>().max(1);
        let mut simulated_counts = workspace_window_counts.to_vec();
        if simulated_counts.len() <= active_ws {
            simulated_counts.resize(active_ws + 1, 0);
        }

        for win_idx in ws_overflow {
            let target_ws = ((active_ws + 1)..simulated_counts.len())
                .find(|&ws| simulated_counts[ws] < ws_cap)
                .or_else(|| {
                    if simulated_counts.len() < max_workspaces {
                        simulated_counts.push(0);
                        Some(simulated_counts.len() - 1)
                    } else {
                        None
                    }
                })
                .or_else(|| (0..active_ws).find(|&ws| simulated_counts[ws] < ws_cap));

            if let Some(ws) = target_ws {
                simulated_counts[ws] += 1;
                overflow_to_workspaces.push((win_idx, ws));
            } else {
                // Todos los escritorios hasta `max_workspaces` llenos: degradar en monitor menos cargado.
                let least_loaded = (0..capacities.len())
                    .min_by_key(|&m| per_output[m].len())
                    .unwrap_or(0);
                per_output[least_loaded].push(win_idx);
            }
        }
    }

    RebalancePlan {
        per_output,
        overflow_to_workspaces,
    }
}

/// Calcula rectángulos mosaico no solapados dentro de `usable_zone` para `count` ventanas.
pub fn compute_auto_tiling_slots(
    count: usize,
    usable_zone: Rectangle<i32, Logical>,
    gap: i32,
) -> Vec<Rectangle<i32, Logical>> {
    if count == 0 {
        return Vec::new();
    }
    let ux = usable_zone.loc.x + gap;
    let uy = usable_zone.loc.y + gap;
    let uw = (usable_zone.size.w - 2 * gap).max(200);
    let uh = (usable_zone.size.h - 2 * gap).max(200);

    if count == 1 {
        return vec![Rectangle::new((ux, uy).into(), (uw, uh).into())];
    }
    if count == 2 {
        let lw = (uw - gap) / 2;
        let rw = uw - gap - lw;
        return vec![
            Rectangle::new((ux, uy).into(), (lw, uh).into()),
            Rectangle::new((ux + lw + gap, uy).into(), (rw, uh).into()),
        ];
    }
    if count == 3 {
        // En monitores ultrawide (relación >= 2.1:1) usar 3 columnas verticales equilibradas;
        // en pantallas 16:9 / 16:10 usar maestro (50% izq) + 2 apiladas (der).
        let aspect = uw as f64 / uh.max(1) as f64;
        if aspect >= 2.1 {
            let col_w = (uw - 2 * gap) / 3;
            let last_w = uw - 2 * gap - 2 * col_w;
            return vec![
                Rectangle::new((ux, uy).into(), (col_w, uh).into()),
                Rectangle::new((ux + col_w + gap, uy).into(), (col_w, uh).into()),
                Rectangle::new((ux + 2 * (col_w + gap), uy).into(), (last_w, uh).into()),
            ];
        }
        let lw = (uw - gap) / 2;
        let rw = uw - gap - lw;
        let th = (uh - gap) / 2;
        let bh = uh - gap - th;
        return vec![
            Rectangle::new((ux, uy).into(), (lw, uh).into()),
            Rectangle::new((ux + lw + gap, uy).into(), (rw, th).into()),
            Rectangle::new((ux + lw + gap, uy + th + gap).into(), (rw, bh).into()),
        ];
    }

    let cols = (count as f64).sqrt().ceil() as usize;
    let rows = count.div_ceil(cols);
    let mut rects = Vec::with_capacity(count);
    let cell_h = (uh - gap * (rows as i32 - 1)) / rows as i32;
    let mut remaining = count;
    for r in 0..rows {
        let row_cols = remaining.min(cols);
        remaining -= row_cols;
        let y = uy + r as i32 * (cell_h + gap);
        let h = if r + 1 == rows {
            uh - (y - uy)
        } else {
            cell_h
        };
        let cell_w = (uw - gap * (row_cols as i32 - 1)) / row_cols as i32;
        for c in 0..row_cols {
            let x = ux + c as i32 * (cell_w + gap);
            let w = if c + 1 == row_cols {
                uw - (x - ux)
            } else {
                cell_w
            };
            rects.push(Rectangle::new((x, y).into(), (w.max(120), h.max(120)).into()));
        }
    }
    rects
}

fn apply_tile_rect(
    state: &mut MalusState,
    window: &smithay::desktop::Window,
    rect: Rectangle<i32, Logical>,
) {
    let Some(surface) = window.wl_surface() else {
        return;
    };
    let surface = surface.into_owned();
    let cur_loc = state.space.element_location(window).unwrap_or_default();
    let cur_geo = window.geometry();
    let (start_loc, start_size) = if let Some(existing) = state.snap_transitions.get(&surface) {
        existing.current_geometry(Instant::now())
    } else {
        (cur_loc, cur_geo.size)
    };
    if !state.window_restore_geometries.contains_key(&surface)
        && !is_window_snapped(window)
        && cur_geo.size.w > 150
        && cur_geo.size.h > 150
    {
        state
            .window_restore_geometries
            .insert(surface.clone(), (start_loc, start_size));
    }

    let ssd_top = if window_uses_ssd(window) {
        crate::ssd::SSD_TITLEBAR_HEIGHT
    } else {
        0
    };
    let target_loc = Point::from((rect.loc.x, rect.loc.y + ssd_top));
    let target_size = Size::from((rect.size.w.max(120), (rect.size.h - ssd_top).max(120)));

    state.initially_placed_windows.insert(surface.clone());

    if (start_loc != target_loc || start_size != target_size)
        && start_size.w > 0
        && start_size.h > 0
    {
        let mut transition = SnapTransition::new(
            start_loc,
            start_size,
            target_loc,
            target_size,
            SNAP_TRANSITION_DURATION,
        );
        if window.toplevel().is_some() {
            transition = transition.synced_with_client(cur_geo.size);
        }
        state.snap_transitions.insert(surface.clone(), transition);
    } else {
        state.snap_transitions.remove(&surface);
    }

    if let Some(toplevel) = window.toplevel() {
        toplevel.with_pending_state(|top_state| {
            top_state.size = Some(target_size);
            unset_snap_states(top_state);
            top_state.states.set(XdgState::TiledLeft);
            top_state.states.set(XdgState::TiledRight);
            top_state.states.set(XdgState::TiledTop);
            top_state.states.set(XdgState::TiledBottom);
        });
        state.send_snap_configure(toplevel);
    } else if let Some(x11) = window.x11_surface() {
        let _ = x11.set_maximized(false);
        let _ = x11.configure(Some(Rectangle::new(target_loc, target_size)));
    }
    state.space.map_element(window.clone(), target_loc, false);
}

fn sync_window_output_and_scale(
    state: &MalusState,
    window: &smithay::desktop::Window,
    target_output: &Output,
) {
    let Some(wl_surf) = window.wl_surface() else {
        return;
    };
    let target_scale = target_output.current_scale().fractional_scale();
    let other_outputs: Vec<Output> = state
        .space
        .outputs()
        .filter(|o| *o != target_output)
        .cloned()
        .collect();
    smithay::wayland::compositor::with_surface_tree_downward(
        wl_surf.as_ref(),
        (),
        |_, _, _| smithay::wayland::compositor::TraversalAction::DoChildren(()),
        |surf, states, _| {
            for old in &other_outputs {
                old.leave(surf);
            }
            target_output.enter(surf);
            with_fractional_scale(states, |fs| {
                fs.set_preferred_scale(target_scale);
            });
        },
        |_, _, _| true,
    );
}

fn is_window_tileable(state: &MalusState, window: &smithay::desktop::Window) -> bool {
    let Some(surf) = window.wl_surface() else {
        return false;
    };
    if state.minimized_windows.contains_key(surf.as_ref()) {
        return false;
    }
    let is_fullscreen = window
        .toplevel()
        .map(|t| t.current_state().states.contains(XdgState::Fullscreen))
        .or_else(|| window.x11_surface().map(|x| x.is_fullscreen()))
        .unwrap_or(false);
    if is_fullscreen {
        return false;
    }
    if let Some(toplevel) = window.toplevel() {
        if toplevel.parent().is_some() {
            return false;
        }
        let geo = window.geometry();
        if geo.size.w <= 1 || geo.size.h <= 1 {
            return false;
        }
    }
    if let Some(x11) = window.x11_surface() {
        if x11.is_override_redirect() || crate::backend::xwayland::is_dialog_or_transient(x11) {
            return false;
        }
    }
    if let Some(id) = app_id_for_surface(surf.as_ref()) {
        let lower = id.to_lowercase();
        if lower == EMOJI_APP_ID
            || is_quicklook_identifier(&lower)
            || is_get_info_identifier(&lower)
            || is_sheet_identifier(&lower)
            || crate::shield::target(&lower).is_some()
            || lower.contains("branches.panel")
            || lower.contains("malus-de-dialogs")
        {
            return false;
        }
    }
    true
}

impl MalusState {
    fn window_client_pid(&self, window: &smithay::desktop::Window) -> Option<i32> {
        if let Some(x11) = window.x11_surface() {
            return x11.pid().map(|p| p as i32);
        }
        window
            .wl_surface()?
            .client()
            .and_then(|c| c.get_credentials(&self.display_handle).ok())
            .map(|cred| cred.pid)
    }

    fn window_final_zoom_rect(
        &self,
        window: &smithay::desktop::Window,
    ) -> Option<crate::quicklook_zoom::ZRect> {
        let loc = self.space.element_location(window)?;
        let geo = window.geometry();
        Some(crate::quicklook_zoom::ZRect {
            x: loc.x as f64,
            y: loc.y as f64,
            w: geo.size.w as f64,
            h: geo.size.h as f64,
        })
    }

    /// Traduce el rectángulo de icono que envía un cliente a coordenadas lógicas globales.
    fn resolve_quicklook_zoom_source(
        &self,
        pid: u32,
        source: malus_de_common::ipc::QuickLookZoomSource,
    ) -> Option<crate::quicklook_zoom::ZRect> {
        use malus_de_common::ipc::QuickLookZoomSpace;
        if !(source.width >= 1.0 && source.height >= 1.0 && source.x.is_finite() && source.y.is_finite()) {
            return None;
        }
        let origin: Point<f64, Logical> = match source.space {
            QuickLookZoomSpace::DesktopIcons => {
                let pointer = self.last_pointer_location;
                let mut best: Option<(u8, Point<f64, Logical>)> = None;
                for output in self.space.outputs() {
                    let Some(out_geo) = self.space.output_geometry(output) else {
                        continue;
                    };
                    let layer_map = smithay::desktop::layer_map_for_output(output);
                    for layer in layer_map.layers() {
                        if layer.namespace() != "malus-desktop-icons" {
                            continue;
                        }
                        let Some(layer_geo) = layer_map.layer_geometry(layer) else {
                            continue;
                        };
                        let rank = if pointer.is_some_and(|p| out_geo.to_f64().contains(p)) {
                            2
                        } else if self.is_primary_output(output) {
                            1
                        } else {
                            0
                        };
                        if best.as_ref().is_none_or(|(r, _)| rank > *r) {
                            best = Some((rank, (out_geo.loc + layer_geo.loc).to_f64()));
                        }
                    }
                }
                best?.1
            }
            QuickLookZoomSpace::ClientWindow => {
                let window = self.space.elements().rev().find(|w| {
                    !is_quicklook_window(w)
                        && self.window_client_pid(w) == Some(pid as i32)
                })?;
                let loc = self.space.element_location(window)?;
                (loc - window.geometry().loc).to_f64()
            }
        };
        Some(crate::quicklook_zoom::ZRect {
            x: origin.x + source.x,
            y: origin.y + source.y,
            w: source.width,
            h: source.height,
        })
    }

    pub fn handle_quicklook_zoom_request(
        &mut self,
        phase: malus_de_common::ipc::QuickLookZoomPhase,
        pid: u32,
        source: Option<malus_de_common::ipc::QuickLookZoomSource>,
        use_origin: bool,
    ) {
        use crate::quicklook_zoom::{PendingQuickLookOpen, QuickLookZoom};
        let now = Instant::now();
        let resolved = source.and_then(|s| self.resolve_quicklook_zoom_source(pid, s));
        match phase {
            malus_de_common::ipc::QuickLookZoomPhase::Open => {
                self.pending_quicklook_open = Some(PendingQuickLookOpen {
                    pid: pid as i32,
                    source: resolved,
                    at: now,
                });
            }
            malus_de_common::ipc::QuickLookZoomPhase::Close => {
                let targets: Vec<_> = self
                    .space
                    .elements()
                    .filter(|w| {
                        is_quicklook_window(w)
                            && self.window_client_pid(w) == Some(pid as i32)
                    })
                    .filter_map(|w| {
                        let surface = w.wl_surface()?.into_owned();
                        Some((surface, self.window_final_zoom_rect(w)?))
                    })
                    .collect();
                for (surface, final_rect) in targets {
                    let zoom = self
                        .quicklook_zooms
                        .entry(surface)
                        .or_insert_with(|| {
                            let mut z = QuickLookZoom::opening(None, now);
                            z.reduced_motion = is_reduced_motion();
                            z.phase = crate::quicklook_zoom::ZoomPhase::Shown;
                            z
                        });
                    let target = resolved.or(if use_origin { zoom.origin } else { None });
                    zoom.begin_close(final_rect, target, now);
                }
            }
        }
    }

    /// Registra el zoom de apertura de las ventanas de Quick Look recién mapeadas (con su primer
    /// búfer) y avanza o descarta los zooms terminados.
    pub fn sync_quicklook_zooms(&mut self, now: Instant) {
        use crate::quicklook_zoom::{QuickLookZoom, ZoomProfile, PENDING_OPEN_TTL};
        self.quicklook_zooms.retain(|s, _| s.alive());
        // Un modal oculto que se vuelve a mostrar sobre la misma `wl_surface` debe animarse otra
        // vez: su registro se olvida en cuanto deja de estar en el escritorio.
        let mapped: HashSet<WlSurface> = self
            .space
            .elements()
            .filter_map(|w| w.wl_surface().map(|s| s.into_owned()))
            .collect();
        self.quicklook_zooms
            .retain(|s, z| !z.profile.is_modal() || mapped.contains(s));
        if self
            .pending_quicklook_open
            .is_some_and(|p| now.saturating_duration_since(p.at) > PENDING_OPEN_TTL)
        {
            self.pending_quicklook_open = None;
        }
        // Quick Look crece desde el icono; el panel Abrir/Guardar y sus diálogos aparecen con el
        // mismo zoom desde su centro; los modales usan el perfil ADR 0021; y las ventanas normales
        // de aplicaciones recién mapeadas entran con `AppOpen` (escala 0,88 → 1 + elevación sutil),
        // excluyendo popups override-redirect de X11. Como las entradas no-modales permanecen en
        // `quicklook_zooms` en estado `Shown` mientras vive su `wl_surface`, cambiar de espacio o
        // restaurar desde el Dock nunca dispara falsas reaperturas.
        let fresh: Vec<_> = self
            .space
            .elements()
            .filter_map(|w| {
                let quick_look = is_quicklook_window(w);
                let profile = if quick_look || is_file_chooser_window(w) {
                    ZoomProfile::QuickLook
                } else if is_alert_window(w) {
                    ZoomProfile::Alert
                } else if Self::is_modal_window(w) {
                    ZoomProfile::Modal
                } else if w.x11_surface().is_some_and(|x| x.is_override_redirect()) {
                    return None;
                } else {
                    ZoomProfile::AppOpen
                };
                Some((w, quick_look, profile))
            })
            .filter(|(w, _, _)| {
                let geo = w.geometry();
                geo.size.w > 1 && geo.size.h > 1
            })
            .filter_map(|(w, quick_look, profile)| {
                let surface = w.wl_surface()?.into_owned();
                (!self.quicklook_zooms.contains_key(&surface))
                    .then(|| (surface, self.window_client_pid(w), quick_look, profile))
            })
            .collect();
        for (surface, pid, quick_look, profile) in fresh {
            if profile == ZoomProfile::AppOpen {
                // Si la ventana está en medio de un Genie/Snap (p. ej. restaurándose), marcarla
                // directamente en reposo para no superponer animaciones.
                let mut zoom = QuickLookZoom::app_opening(now, is_reduced_motion());
                if self.snap_transitions.contains_key(&surface)
                    || self.active_animations.iter().any(|g| g.surface == surface)
                {
                    zoom.phase = crate::quicklook_zoom::ZoomPhase::Shown;
                }
                self.quicklook_zooms.insert(surface, zoom);
                continue;
            }
            if profile.is_modal() {
                self.quicklook_zooms
                    .insert(surface, QuickLookZoom::modal_opening(profile, now, is_reduced_motion()));
                continue;
            }
            if quick_look {
                self.close_other_quicklooks(&surface, pid);
            }
            let origin = match self.pending_quicklook_open {
                Some(p) if quick_look && pid == Some(p.pid) => {
                    self.pending_quicklook_open = None;
                    p.source
                }
                _ => None,
            };
            let mut zoom = QuickLookZoom::opening(origin, now);
            zoom.reduced_motion = is_reduced_motion();
            self.quicklook_zooms.insert(surface, zoom);
        }
        for zoom in self.quicklook_zooms.values_mut() {
            zoom.advance(now);
        }
    }

    /// Solo hay un Quick Look a la vez: al aparecer `opened`, pide el cierre de los demás, estén en
    /// el Space que estén. Los de su mismo proceso ya los cierra el cliente.
    fn close_other_quicklooks(&self, opened: &WlSurface, pid: Option<i32>) {
        let hidden = self.workspaces.workspaces.iter().flat_map(|ws| ws.hidden_windows.iter().map(|w| &w.window));
        let minimized = self.minimized_windows.values().map(|(window, _)| window);
        for window in self.space.elements().chain(hidden).chain(minimized) {
            let is_other = window.wl_surface().is_some_and(|s| *s != *opened);
            if is_other && is_quicklook_window(window) && self.window_client_pid(window) != pid {
                if let Some(toplevel) = window.toplevel() {
                    toplevel.send_close();
                }
            }
        }
    }

    fn surface_client_pid(&self, surface: &WlSurface) -> Option<i32> {
        surface
            .client()
            .and_then(|c| c.get_credentials(&self.display_handle).ok())
            .map(|cred| cred.pid)
    }

    /// Popups abiertos de las ventanas y de las capas (los menús de la barra superior también
    /// anuncian su forma con `PopupArrow`).
    fn all_popup_surfaces(&self) -> Vec<WlSurface> {
        let mut roots: Vec<WlSurface> = self
            .space
            .elements()
            .filter_map(|w| w.wl_surface().map(|s| s.into_owned()))
            .collect();
        for output in self.space.outputs() {
            let layer_map = layer_map_for_output(output);
            roots.extend(layer_map.layers().map(|layer| layer.wl_surface().clone()));
        }
        roots
            .into_iter()
            .flat_map(|root| {
                smithay::desktop::PopupManager::popups_for_surface(&root)
                    .map(|(popup, _)| popup.wl_surface().clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    pub fn handle_popup_arrow_request(
        &mut self,
        pid: u32,
        arrow_height: f64,
        radius: f64,
        glass_surface: Option<u32>,
    ) {
        if !(arrow_height.is_finite() && radius.is_finite()) || arrow_height < 0.0 || arrow_height > 64.0 {
            return;
        }
        let now = Instant::now();
        let radius = radius.clamp(0.0, 64.0);
        if let Some(id) = glass_surface {
            let pid = pid as i32;
            let shape = PopupArrowShape { arrow_height, radius, tip: None, glass: true };
            self.pending_glass_popups.retain(|(p, i, ..)| (*p, *i) != (pid, id));
            // Reabierto sin destruir su superficie: la forma sigue puesta y solo se renueva.
            match self.glass_popup(pid, id) {
                Some(shown) => *shown = shape,
                None => {
                    if self.pending_glass_popups.len() >= PENDING_GLASS_POPUPS_MAX {
                        self.pending_glass_popups.remove(0);
                    }
                    self.pending_glass_popups.push((pid, id, shape, now));
                }
            }
            return;
        }
        let shape = PopupArrowShape {
            arrow_height,
            radius,
            tip: self.take_pending_popup_arrow_tip(pid as i32, now),
            glass: false,
        };
        // Si el popup ya apareció (el aviso llegó tarde), se asigna al menú visible más reciente.
        match self.popup_arrow_candidate(pid as i32, now) {
            Some(surface) => {
                self.popup_arrow_shapes.insert(surface, shape);
            }
            None => self.pending_popup_arrow = Some((pid as i32, shape, now)),
        }
    }

    /// Centro del pico del popover con flecha que muestra `pid`: se guarda en su forma (o en la
    /// que espera emparejarse, o para la que aún no ha llegado).
    pub fn handle_popup_arrow_center(
        &mut self,
        pid: u32,
        center: f64,
        base: f64,
        glass_surface: Option<u32>,
    ) {
        if !(center.is_finite() && base.is_finite()) || !(0.0..=4096.0).contains(&center) || !(0.0..=128.0).contains(&base) {
            return;
        }
        let pid = pid as i32;
        let tip = Some((center, base));
        if let Some(id) = glass_surface {
            if let Some(shape) = self.glass_popup(pid, id) {
                shape.tip = tip;
            } else if let Some((_, _, shape, _)) =
                self.pending_glass_popups.iter_mut().find(|(p, i, ..)| (*p, *i) == (pid, id))
            {
                shape.tip = tip;
            }
            return;
        }
        if let Some((p, shape, _)) = self.pending_popup_arrow.as_mut() {
            if *p == pid {
                shape.tip = tip;
                return;
            }
        }
        let shown = self
            .popup_arrow_shapes
            .keys()
            .filter(|s| s.alive() && self.surface_client_pid(s) == Some(pid))
            .max_by_key(|s| self.popup_first_seen.get(*s).copied())
            .cloned();
        match shown.and_then(|s| self.popup_arrow_shapes.get_mut(&s)) {
            Some(shape) => shape.tip = tip,
            None => self.pending_popup_arrow_tip = Some((pid, (center, base), Instant::now())),
        }
    }

    /// Tarjetas de cristal que ha anunciado `surface`: un globo de notificación o el estante.
    pub fn banner_glass(&self, surface: &WlSurface) -> Option<&[malus_de_common::ipc::GlassRegion]> {
        let id = surface.id().protocol_id();
        self.notification_banner_glass
            .iter()
            .chain(&self.shelf.glass)
            .chain(&self.onscreen_keyboard_glass)
            .find(|b| b.surface == id)
            .map(|b| b.regions.as_slice())
            .filter(|r| !r.is_empty())
    }

    /// Forma ya asignada al menú de cristal del proceso `pid` cuya `wl_surface` es la número `id`.
    fn glass_popup(&mut self, pid: i32, id: u32) -> Option<&mut PopupArrowShape> {
        let surface = self
            .popup_arrow_shapes
            .iter()
            .filter(|(s, shape)| shape.glass && s.alive() && s.id().protocol_id() == id)
            .map(|(s, _)| s)
            .find(|s| self.surface_client_pid(s) == Some(pid))
            .cloned()?;
        self.popup_arrow_shapes.get_mut(&surface)
    }

    /// Asigna a los popups abiertos las formas de cristal que los esperaban.
    fn match_glass_popups(&mut self, mapped: &HashSet<WlSurface>, now: Instant) {
        self.pending_glass_popups
            .retain(|(.., at)| now.saturating_duration_since(*at) <= GLASS_POPUP_MATCH_WINDOW);
        for (pid, id, shape, at) in std::mem::take(&mut self.pending_glass_popups) {
            let surface = mapped
                .iter()
                .find(|s| s.id().protocol_id() == id && self.surface_client_pid(s) == Some(pid));
            match surface {
                Some(surface) => {
                    self.popup_arrow_shapes.insert(surface.clone(), shape);
                }
                None => self.pending_glass_popups.push((pid, id, shape, at)),
            }
        }
    }

    /// Cola de un globo del Dock: sustituye a la anterior del mismo tamaño de cuerpo.
    pub fn handle_dock_popup_tail(
        &mut self,
        body_w: f64,
        body_h: f64,
        tail: Option<(malus_de_common::popup_arrow::Side, f64, f64, f64)>,
    ) {
        let valid = |v: f64, max: f64| v.is_finite() && (0.0..=max).contains(&v);
        if !(valid(body_w, 8192.0) && valid(body_h, 8192.0)) {
            return;
        }
        self.dock_popup_tails
            .retain(|t| (t.body_w - body_w).abs() > 0.01 || (t.body_h - body_h).abs() > 0.01);
        let Some((side, center, half, height)) = tail else {
            return;
        };
        if !(valid(center, 8192.0) && valid(half, 64.0) && valid(height, 64.0)) {
            return;
        }
        if self.dock_popup_tails.len() >= DOCK_POPUP_TAILS_MAX {
            self.dock_popup_tails.remove(0);
        }
        self.dock_popup_tails.push(DockPopupTail { body_w, body_h, side, center, half, height });
    }

    /// El Dock lo repite en cada apertura, así que un número reutilizado siempre llega al día.
    fn handle_dock_popup_kind(&mut self, pid: i32, surface: u32, kind: malus_de_common::ipc::DockPopupKind) {
        self.dock_popup_kinds.retain(|(p, s, _)| (*p, *s) != (pid, surface));
        if self.dock_popup_kinds.len() >= DOCK_POPUP_KINDS_MAX {
            self.dock_popup_kinds.remove(0);
        }
        self.dock_popup_kinds.push((pid, surface, kind));
    }

    /// Qué globo del Dock es `surface`, si lo ha anunciado.
    pub fn dock_popup_kind(&self, surface: &WlSurface) -> Option<malus_de_common::ipc::DockPopupKind> {
        let id = surface.id().protocol_id();
        let mut same_id = self.dock_popup_kinds.iter().filter(|(_, s, _)| *s == id).peekable();
        same_id.peek()?;
        let pid = self.surface_client_pid(surface)?;
        same_id.find(|(p, ..)| *p == pid).map(|(.., kind)| *kind)
    }

    /// Cola anunciada para un globo del Dock cuyo cuerpo (px físicos) es `body`.
    pub fn dock_popup_tail_for(&self, body: Rectangle<i32, smithay::utils::Physical>, scale: f64) -> Option<DockPopupTail> {
        if scale <= 0.0 {
            return None;
        }
        let (w, h) = (body.size.w as f64 / scale, body.size.h as f64 / scale);
        // El más parecido y, a igualdad, el más reciente: varios globos se llevan solo un par de px.
        let miss = |t: &DockPopupTail| (t.body_w - w).abs() + (t.body_h - h).abs();
        self.dock_popup_tails
            .iter()
            .rev()
            .filter(|t| t.fits(w, h))
            .min_by(|a, b| miss(a).total_cmp(&miss(b)))
            .copied()
    }

    fn take_pending_popup_arrow_tip(&mut self, pid: i32, now: Instant) -> Option<(f64, f64)> {
        match self.pending_popup_arrow_tip {
            Some((p, tip, at)) if p == pid && now.saturating_duration_since(at) <= POPUP_ARROW_MATCH_WINDOW => {
                self.pending_popup_arrow_tip = None;
                Some(tip)
            }
            _ => None,
        }
    }

    /// Popup visible del cliente `pid`, sin forma asignada, que pidió grab (no es un tooltip) y
    /// apareció hace poco: el más reciente.
    fn popup_arrow_candidate(&self, pid: i32, now: Instant) -> Option<WlSurface> {
        self.popup_first_seen
            .iter()
            .filter(|(s, seen)| {
                s.alive()
                    && !self.popup_arrow_shapes.contains_key(*s)
                    && self.popup_grab_requested.contains(*s)
                    && now.saturating_duration_since(**seen) <= POPUP_ARROW_MATCH_WINDOW
                    && self.surface_client_pid(s) == Some(pid)
            })
            .max_by_key(|(_, seen)| **seen)
            .map(|(s, _)| s.clone())
    }

    /// Registra los popups nuevos y les asigna la forma con flecha anunciada por su cliente.
    ///
    /// GTK reutiliza la `wl_surface` de un popover entre aperturas, así que el registro y la forma
    /// se olvidan en cuanto el popup deja de mostrarse: cada apertura se empareja de nuevo con su
    /// aviso `PopupArrow` (si no, un emparejamiento fallido duraría toda la vida del proceso).
    pub fn sync_popup_arrow_shapes(&mut self, now: Instant) {
        let mapped: HashSet<WlSurface> = self.all_popup_surfaces().into_iter().collect();
        self.popup_first_seen.retain(|s, _| mapped.contains(s));
        // La de un menú de cristal es suya mientras viva la superficie: olvidarla al cerrarse podría
        // dejarlo sin fondo si se reabre enseguida.
        self.popup_arrow_shapes
            .retain(|s, shape| mapped.contains(s) || (shape.glass && s.alive()));
        self.match_glass_popups(&mapped, now);
        self.popup_grab_requested.retain(|s| s.alive());
        if self
            .pending_popup_arrow
            .is_some_and(|(_, _, at)| now.saturating_duration_since(at) > POPUP_ARROW_MATCH_WINDOW)
        {
            self.pending_popup_arrow = None;
        }
        for surface in mapped {
            self.popup_first_seen.entry(surface).or_insert(now);
        }
        if let Some((pid, mut shape, _)) = self.pending_popup_arrow {
            if let Some(surface) = self.popup_arrow_candidate(pid, now) {
                self.pending_popup_arrow = None;
                if shape.tip.is_none() {
                    shape.tip = self.take_pending_popup_arrow_tip(pid, now);
                }
                self.popup_arrow_shapes.insert(surface, shape);
            }
        }
        if self
            .pending_popup_arrow_tip
            .is_some_and(|(_, _, at)| now.saturating_duration_since(at) > POPUP_ARROW_MATCH_WINDOW)
        {
            self.pending_popup_arrow_tip = None;
        }
    }

    pub fn quicklook_zoom_animating(&self) -> bool {
        self.quicklook_zooms.values().chain(&self.control_gallery_zoom).any(|z| z.is_animating())
            || self.gallery_windows.is_animating()
            || self.widget_sheet.is_animating()
    }

    /// Fotograma de la galería de widgets en la pantalla `output`: cuánto ha bajado, en partes de su
    /// alto, y su opacidad. El primero esconde las ventanas de esa pantalla.
    pub fn widget_gallery_frame(&mut self, output: &str, now: Instant) -> (f64, f32) {
        if self.widget_gallery_wanted && !self.widget_sheet.is_shown() {
            self.hide_windows_for_gallery(output, now);
            self.widget_sheet.set_shown(true, now);
        }
        self.widget_sheet.advance(now);
        (self.widget_sheet.offset(now), self.widget_sheet.alpha(now) as f32)
    }

    /// Fotograma de «Editar controles», que ocupa `rect` en la pantalla `output`: el zoom de los modales (ADR 0021). Es una capa y
    /// no una ventana, así que no pasa por `sync_quicklook_zooms`. `None` = en reposo. El primero esconde
    /// las ventanas de esa pantalla.
    pub fn control_gallery_frame(
        &mut self,
        output: &str,
        rect: Rectangle<i32, Logical>,
        now: Instant,
    ) -> Option<crate::quicklook_zoom::ZoomFrame> {
        use crate::quicklook_zoom::{QuickLookZoom, ZRect, ZoomPhase, ZoomProfile};
        let rect = ZRect {
            x: rect.loc.x as f64,
            y: rect.loc.y as f64,
            w: rect.size.w as f64,
            h: rect.size.h as f64,
        };
        if self.control_gallery_zoom.is_none() && !self.control_gallery_closing {
            self.hide_windows_for_gallery(output, now);
        }
        let zoom = self.control_gallery_zoom.get_or_insert_with(|| {
            QuickLookZoom::modal_opening(ZoomProfile::Gallery, now, is_reduced_motion())
        });
        if self.control_gallery_closing && !matches!(zoom.phase, ZoomPhase::Closing { .. }) {
            zoom.begin_close(rect, None, now);
        }
        zoom.advance(now);
        zoom.frame(rect, now)
    }

    fn ordered_auto_tiling_outputs(&self) -> Vec<Output> {
        let primary = self.primary_output();
        let mut outputs: Vec<Output> = self.space.outputs().cloned().collect();
        outputs.sort_by(|a, b| {
            let a_primary = primary.as_ref().is_some_and(|p| p == a);
            let b_primary = primary.as_ref().is_some_and(|p| p == b);
            b_primary
                .cmp(&a_primary)
                .then_with(|| {
                    let ga = self.space.output_geometry(a).unwrap_or_default();
                    let gb = self.space.output_geometry(b).unwrap_or_default();
                    (ga.loc.x, ga.loc.y).cmp(&(gb.loc.x, gb.loc.y))
                })
                .then_with(|| a.name().cmp(&b.name()))
        });
        outputs
    }

    fn auto_tiling_capacity_for_output(&self, output: &Output) -> usize {
        let size = self
            .space
            .output_geometry(output)
            .map(|g| g.size)
            .unwrap_or_else(|| Size::from((1920, 1080)));
        auto_tiling_capacity_for_size(size)
    }

    fn tileable_window_counts_per_workspace(
        &self,
        exclude_active: Option<&smithay::desktop::Window>,
    ) -> Vec<usize> {
        let active_ws = self.workspaces.active_index;
        self.workspaces
            .workspaces
            .iter()
            .enumerate()
            .map(|(idx, ws)| {
                if idx == active_ws {
                    self.space
                        .elements()
                        .filter(|w| {
                            exclude_active.is_none_or(|ex| ex != *w) && is_window_tileable(self, w)
                        })
                        .count()
                } else {
                    ws.hidden_windows
                        .iter()
                        .filter(|entry| is_window_tileable(self, &entry.window))
                        .count()
                }
            })
            .collect()
    }

    fn move_window_to_workspace_for_tiling(
        &mut self,
        window: smithay::desktop::Window,
        target_index: usize,
        target_loc: Point<i32, Logical>,
    ) {
        if target_index >= self.workspaces.count() || target_index == self.workspaces.active_index {
            return;
        }
        if let Some(surf) = window.wl_surface() {
            self.snap_transitions.remove(surf.as_ref());
            self.initially_placed_windows.insert(surf.into_owned());
        }
        self.space.unmap_elem(&window);
        self.workspaces.workspaces[target_index]
            .hidden_windows
            .push(crate::workspaces::WorkspaceWindow {
                window,
                location: target_loc,
            });
        self.workspace_revision = self.workspace_revision.wrapping_add(1);
    }

    /// Recalcula y aplica el mosaico automático en cada pantalla activa si `auto_tiling_enabled` está activo,
    /// respetando el límite por resolución de cada pantalla, llenando monitores secundarios antes de
    /// desbordar a otros escritorios virtuales.
    pub fn relayout_auto_tiling(&mut self) {
        if !self.auto_tiling_enabled {
            return;
        }
        let outputs = self.ordered_auto_tiling_outputs();
        if outputs.is_empty() {
            return;
        }
        let capacities: Vec<usize> = outputs
            .iter()
            .map(|o| self.auto_tiling_capacity_for_output(o))
            .collect();

        let mut tileable: Vec<smithay::desktop::Window> = self
            .space
            .elements()
            .filter(|w| is_window_tileable(self, w))
            .cloned()
            .collect();
        if tileable.is_empty() {
            return;
        }

        // Orden estable por window_id ascendente para no reordenar ventanas al cambiar el foco.
        tileable.sort_by_key(|w| {
            w.wl_surface()
                .and_then(|s| self.window_ids.get(s.as_ref()).copied())
                .unwrap_or(u64::MAX)
        });

        let initial_assignments: Vec<usize> = tileable
            .iter()
            .map(|w| {
                self.origin_output_for_window(w)
                    .and_then(|o| outputs.iter().position(|cand| cand == &o))
                    .unwrap_or(0)
            })
            .collect();

        let active_ws = self.workspaces.active_index;
        let workspace_counts = self.tileable_window_counts_per_workspace(None);
        let plan = plan_active_workspace_rebalance(
            &capacities,
            &initial_assignments,
            active_ws,
            &workspace_counts,
            crate::workspaces::MAX_WORKSPACES,
        );

        let primary_spawn_loc = self.usable_zone_for_output(&outputs[0]).loc;
        let mut moved_any_workspace = false;
        for (win_idx, target_ws) in plan.overflow_to_workspaces {
            while self.workspaces.count() <= target_ws {
                if self.workspaces.add_workspace().is_none() {
                    break;
                }
            }
            if target_ws < self.workspaces.count() && target_ws != active_ws {
                let win = tileable[win_idx].clone();
                sync_window_output_and_scale(self, &win, &outputs[0]);
                self.move_window_to_workspace_for_tiling(win, target_ws, primary_spawn_loc);
                moved_any_workspace = true;
            }
        }

        let gap = if self.desktop_dock_cfg.tiled_windows_have_margins {
            8
        } else {
            2
        };

        for (out_idx, win_indices) in plan.per_output.into_iter().enumerate() {
            if win_indices.is_empty() {
                continue;
            }
            let output = &outputs[out_idx];
            let usable = self.usable_zone_for_output(output);
            let slots = compute_auto_tiling_slots(win_indices.len(), usable, gap);
            for (win_idx, rect) in win_indices.into_iter().zip(slots.into_iter()) {
                let win = &tileable[win_idx];
                sync_window_output_and_scale(self, win, output);
                apply_tile_rect(self, win, rect);
            }
        }

        if moved_any_workspace {
            self.space.refresh();
            self.notify_running_apps();
            if self.expose.active {
                self.refresh_expose_layout();
            }
        }
        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
    }

    /// Ventana sobre la que se ancla una hoja (panel Abrir/Guardar): la que fijó xdg-foreign
    /// o, si la app no dio ventana, la que tiene el foco del teclado (y si no, la más alta).
    pub fn sheet_parent_for(
        &mut self,
        surface: &WlSurface,
        window: &smithay::desktop::Window,
    ) -> Option<WlSurface> {
        let is_sheet = app_id_for_surface(surface)
            .is_some_and(|id| is_sheet_identifier(&id.to_lowercase()));
        if !is_sheet {
            return None;
        }
        // Padre exacto por xdg-foreign (el portal pasa el handle de la ventana que lo pidió).
        if let Some(parent) = window
            .toplevel()
            .and_then(|t| t.parent())
            .filter(|p| p.alive())
        {
            if self.sheet_parents.get(surface) != Some(&parent) {
                self.sheet_parents.insert(surface.clone(), parent.clone());
            }
            return Some(parent);
        }
        if let Some(parent) = self.sheet_parents.get(surface) {
            return parent.alive().then(|| parent.clone());
        }
        let candidate = |s: &WlSurface| {
            s != surface
                && !self.minimized_windows.contains_key(s)
                && !self.shields.contains_key(s)
                && !app_id_for_surface(s).is_some_and(|id| is_sheet_identifier(&id.to_lowercase()))
        };
        // La app que lo pidió es casi siempre la que tiene el foco del teclado; la más alta de
        // la pila puede estar en otra pantalla, así que sólo se usa si no hay foco válido.
        let focused = self
            .seat
            .get_keyboard()
            .and_then(|kb| self.effective_active_window_surface(kb.current_focus().as_ref()))
            .filter(|s| candidate(s) && self.window_for_surface(s).is_some());
        let parent = match focused {
            Some(f) => f,
            None => self
                .space
                .elements()
                .rev()
                .filter(|w| *w != window)
                .filter_map(|w| w.wl_surface().map(|s| s.into_owned()))
                .find(|s| candidate(s))?,
        };
        self.sheet_parents.insert(surface.clone(), parent.clone());
        Some(parent)
    }

    /// Pares (hoja, ventana que la pidió) vigentes, para oscurecer la ventana en el render.
    pub fn live_sheet_parents(&self) -> Vec<(WlSurface, WlSurface)> {
        self.sheet_parents
            .iter()
            // Las de Tiempo en pantalla son opacas: debajo no hay nada que oscurecer.
            .filter(|(s, p)| s.alive() && p.alive() && !self.shields.contains_key(*s))
            .map(|(s, p)| (s.clone(), p.clone()))
            .collect()
    }

    /// Coloca una ventana recién abierta aplicando el límite por resolución de cada pantalla,
    /// llenando pantallas secundarias antes de pasar a otro escritorio virtual (al cual cambia automáticamente).
    pub fn place_new_window_with_auto_tiling(&mut self, window: &smithay::desktop::Window) {
        if !self.auto_tiling_enabled || !is_window_tileable(self, window) {
            return;
        }
        if let Some(surf) = window.wl_surface() {
            self.get_or_assign_window_id(surf.as_ref());
            self.initially_placed_windows.insert(surf.into_owned());
        }

        let outputs = self.ordered_auto_tiling_outputs();
        if outputs.is_empty() {
            return;
        }
        let capacities: Vec<usize> = outputs
            .iter()
            .map(|o| self.auto_tiling_capacity_for_output(o))
            .collect();

        let preferred_output_idx = self
            .origin_output_for_window(window)
            .and_then(|o| outputs.iter().position(|cand| cand == &o))
            .unwrap_or(0);

        let mut active_output_counts = vec![0usize; outputs.len()];
        for other in self.space.elements() {
            if other == window || !is_window_tileable(self, other) {
                continue;
            }
            let idx = self
                .origin_output_for_window(other)
                .and_then(|o| outputs.iter().position(|cand| cand == &o))
                .unwrap_or(0);
            active_output_counts[idx] += 1;
        }

        let active_ws = self.workspaces.active_index;
        let workspace_counts = self.tileable_window_counts_per_workspace(Some(window));
        let target = plan_new_window_placement(
            &capacities,
            preferred_output_idx,
            &active_output_counts,
            active_ws,
            &workspace_counts,
            crate::workspaces::MAX_WORKSPACES,
        );

        match target {
            NewWindowTileTarget::CurrentWorkspace { output_idx }
            | NewWindowTileTarget::FallbackWorkspace { output_idx, .. } => {
                let clamped_idx = output_idx.min(outputs.len() - 1);
                if clamped_idx != preferred_output_idx {
                    let dest_output = &outputs[clamped_idx];
                    let dest_usable = self.usable_zone_for_output(dest_output);
                    let cur_size = window.geometry().size;
                    let dest_loc = Point::from((
                        dest_usable.loc.x + ((dest_usable.size.w - cur_size.w) / 2).max(0),
                        dest_usable.loc.y + ((dest_usable.size.h - cur_size.h) / 2).max(0),
                    ));
                    sync_window_output_and_scale(self, window, dest_output);
                    self.space.map_element(window.clone(), dest_loc, false);
                    self.space.refresh();
                }
                self.relayout_auto_tiling();
            }
            NewWindowTileTarget::ExistingWorkspace { workspace_idx } => {
                let primary_loc = self.usable_zone_for_output(&outputs[0]).loc;
                sync_window_output_and_scale(self, window, &outputs[0]);
                self.move_window_to_workspace_for_tiling(
                    window.clone(),
                    workspace_idx,
                    primary_loc,
                );
                self.space.refresh();
                self.notify_running_apps();
                self.relayout_auto_tiling();
                self.switch_workspace(workspace_idx);
                tracing::info!(
                    "🧩 Auto-Tiling: pantallas llenas en Escritorio {}, nueva ventana enviada a Escritorio {}",
                    active_ws + 1,
                    workspace_idx + 1
                );
            }
            NewWindowTileTarget::CreateWorkspace { workspace_idx: _ } => {
                if let Some(new_ws) = self.workspaces.add_workspace() {
                    let primary_loc = self.usable_zone_for_output(&outputs[0]).loc;
                    sync_window_output_and_scale(self, window, &outputs[0]);
                    self.move_window_to_workspace_for_tiling(window.clone(), new_ws, primary_loc);
                    self.space.refresh();
                    self.notify_running_apps();
                    self.relayout_auto_tiling();
                    self.switch_workspace(new_ws);
                    tracing::info!(
                        "🧩 Auto-Tiling: creado Escritorio {} por desbordamiento desde Escritorio {}",
                        new_ws + 1,
                        active_ws + 1
                    );
                } else {
                    self.relayout_auto_tiling();
                }
            }
        }
    }

    /// Alterna el ordenamiento automático de ventanas (Auto-Tiling) en las pantallas activas.
    pub fn toggle_auto_tiling(&mut self) {
        self.auto_tiling_enabled = !self.auto_tiling_enabled;
        let enabled = self.auto_tiling_enabled;

        if enabled {
            self.relayout_auto_tiling();
        } else {
            let outputs: Vec<smithay::output::Output> = self.space.outputs().cloned().collect();
            let all_windows: Vec<smithay::desktop::Window> = self
                .space
                .elements()
                .filter(|w| is_window_tileable(self, w))
                .cloned()
                .collect();
            let fallback = outputs
                .first()
                .map(|o| self.usable_zone_for_output(o))
                .unwrap_or_else(|| Rectangle::new((0, 32).into(), (1920, 1000).into()));
            for win in all_windows {
                let usable = self
                    .origin_output_for_window(&win)
                    .map(|o| self.usable_zone_for_output(&o))
                    .unwrap_or(fallback);
                if let Some(x11) = win.x11_surface() {
                    if let Some(surf) = win.wl_surface() {
                        if let Some((saved_loc, saved_size)) =
                            self.window_restore_geometries.get(surf.as_ref()).copied()
                        {
                            let _ = x11.set_maximized(false);
                            let _ = x11.configure(Some(Rectangle::new(saved_loc, saved_size)));
                            self.space.map_element(win.clone(), saved_loc, false);
                        }
                    }
                } else {
                    snap_window(self, &win, SnapMode::CenterRestore, usable);
                }
            }
            self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
        }

        self.ipc_broadcaster
            .broadcast(&IpcMessage::AutoTilingChanged { enabled });
    }

    /// Evalúa las esquinas activas (`InputConfig.hot_corners`) al mover el puntero.
    pub fn check_hot_corners(&mut self, point: Point<f64, Logical>) {
        use malus_de_common::config::HotCornerAction;
        let now = Instant::now();
        if !self.input_cfg.hot_corners.enabled
            || self.is_session_locked()
            || self.ssd.grab_active
            || self.dnd_icon.is_some()
            || self.popup_grab_active()
            || self.canopy.is_open()
            || self.screenshot_ui.is_open()
        {
            self.hot_corner_hover = None;
            self.quick_note_peek.hide_immediate();
            return;
        }

        // Si la esquina flotante de Nota rápida está asomada, mantenerla visible mientras el
        // puntero siga en su zona de permanencia; al alejarse, replegarla suavemente.
        if let Some((peek_out, peek_corner)) = self
            .quick_note_peek
            .active_target()
            .map(|(o, c)| (o.to_string(), c))
        {
            let peek_output = self.space.outputs().find(|o| o.name() == peek_out).cloned();
            if let Some(out) = peek_output {
                if self.has_fullscreen_window_on_output(&out) {
                    self.quick_note_peek.hide_immediate();
                } else if let Some(geo) = self.space.output_geometry(&out) {
                    if self.quick_note_peek.update_pointer(geo, point, now) {
                        self.hot_corner_hover = Some((peek_out, peek_corner.tag(), now, true));
                        return;
                    }
                }
            } else {
                self.quick_note_peek.hide_immediate();
            }
        }

        let Some(output) = self
            .space
            .outputs()
            .find(|o| {
                self.space
                    .output_geometry(o)
                    .is_some_and(|g| g.to_f64().contains(point))
            })
            .cloned()
        else {
            self.hot_corner_hover = None;
            return;
        };
        if self.has_fullscreen_window_on_output(&output) {
            self.hot_corner_hover = None;
            return;
        }
        let Some(geo) = self.space.output_geometry(&output) else {
            self.hot_corner_hover = None;
            return;
        };
        const DEFAULT_THR: f64 = 4.0;
        const QUICK_NOTE_THR: f64 = 32.0;

        let dx_l = point.x - geo.loc.x as f64;
        let dx_r = (geo.loc.x + geo.size.w) as f64 - point.x;
        let dy_t = point.y - geo.loc.y as f64;
        let dy_b = (geo.loc.y + geo.size.h) as f64 - point.y;

        let corner_matches = |dx: f64, dy: f64, action: HotCornerAction| -> bool {
            if action == HotCornerAction::None {
                return false;
            }
            let thr = if action == HotCornerAction::QuickNote {
                QUICK_NOTE_THR
            } else {
                DEFAULT_THR
            };
            dx <= thr && dy <= thr
        };

        let hc = &self.input_cfg.hot_corners;
        let hit: Option<(&'static str, HotCornerAction)> =
            if corner_matches(dx_l, dy_t, hc.top_left) {
                Some(("tl", hc.top_left))
            } else if corner_matches(dx_r, dy_t, hc.top_right) {
                Some(("tr", hc.top_right))
            } else if corner_matches(dx_l, dy_b, hc.bottom_left) {
                Some(("bl", hc.bottom_left))
            } else if corner_matches(dx_r, dy_b, hc.bottom_right) {
                Some(("br", hc.bottom_right))
            } else {
                None
            };

        let Some((tag, action)) = hit else {
            self.hot_corner_hover = None;
            return;
        };

        let out_name = output.name();
        let other_outputs: Vec<Rectangle<i32, Logical>> = self
            .space
            .outputs()
            .filter(|o| o.name() != out_name)
            .filter_map(|o| self.space.output_geometry(o))
            .collect();
        if action != HotCornerAction::QuickNote && !is_outer_hot_corner(geo, &other_outputs, tag) {
            self.hot_corner_hover = None;
            return;
        }

        let delay = Duration::from_millis(self.input_cfg.hot_corners.delay_ms.max(50) as u64);
        match self.hot_corner_hover.as_mut() {
            Some((prev_out, prev_tag, entered, fired))
                if *prev_out == out_name && *prev_tag == tag =>
            {
                if !*fired && now.saturating_duration_since(*entered) >= delay {
                    *fired = true;
                    tracing::info!(
                        "🧭 [HotCorner] Esquina '{}' activada en {} (pos=({:.1}, {:.1}), delay={}ms) -> {:?}",
                        tag,
                        out_name,
                        point.x,
                        point.y,
                        delay.as_millis(),
                        action
                    );
                    if action == HotCornerAction::QuickNote {
                        if let Some(corner) = crate::quick_note_peek::Corner::from_tag(tag) {
                            self.quick_note_peek.show(&out_name, corner, now);
                        }
                    } else {
                        self.run_mission_action(action);
                    }
                }
            }
            _ => {
                self.hot_corner_hover = Some((out_name, tag, now, false));
            }
        }
    }

    /// Reevalúa una esquina activa pendiente de temporizador (`delay_ms`) aunque el puntero
    /// permanezca inmóvil en la esquina, y avanza la animación de la esquina de Nota rápida.
    pub fn tick_pending_hot_corner(&mut self) {
        if matches!(self.hot_corner_hover, Some((_, _, _, false))) {
            if let Some(point) = self.last_pointer_location {
                self.check_hot_corners(point);
            }
        }
        self.quick_note_peek.tick(Instant::now());
    }

    /// Atiende el clic sobre la esquina asomada de Nota rápida (consume la pulsación y abre Notas).
    pub fn handle_quick_note_peek_pointer_button(
        &mut self,
        point: Point<f64, Logical>,
        button: u32,
        is_pressed: bool,
    ) -> bool {
        if !is_pressed {
            return self.quick_note_peek.take_swallow_release();
        }
        if button != 0x110 {
            return false;
        }
        let Some((out_name, corner)) = self
            .quick_note_peek
            .active_target()
            .map(|(o, c)| (o.to_string(), c))
        else {
            return false;
        };
        let out_geo = self
            .space
            .outputs()
            .find(|o| o.name() == out_name)
            .and_then(|o| self.space.output_geometry(o));
        if let Some(geo) = out_geo {
            if self.quick_note_peek.hit_test(geo, point) {
                self.quick_note_peek.hide_immediate();
                self.quick_note_peek.set_swallow_release(true);
                self.hot_corner_hover = Some((out_name, corner.tag(), Instant::now(), true));
                self.run_malus_app("malus-de-notes", &["--quick"]);
                return true;
            }
        }
        false
    }
}

/// Determina si la esquina indicada de `output_geo` es exterior en una disposición multimonitor
/// (es decir, no colinda ni se solapa con otro monitor dentro de un margen de 8 px lógicos).
pub fn is_outer_hot_corner(
    output_geo: Rectangle<i32, Logical>,
    other_outputs: &[Rectangle<i32, Logical>],
    corner_tag: &str,
) -> bool {
    let (cx, cy) = match corner_tag {
        "tl" => (output_geo.loc.x, output_geo.loc.y),
        "tr" => (output_geo.loc.x + output_geo.size.w, output_geo.loc.y),
        "bl" => (output_geo.loc.x, output_geo.loc.y + output_geo.size.h),
        "br" => (
            output_geo.loc.x + output_geo.size.w,
            output_geo.loc.y + output_geo.size.h,
        ),
        _ => return false,
    };
    let margin = 8;
    !other_outputs.iter().any(|other| {
        *other != output_geo
            && cx >= other.loc.x - margin
            && cx <= other.loc.x + other.size.w + margin
            && cy >= other.loc.y - margin
            && cy <= other.loc.y + other.size.h + margin
    })
}

// Delegaciones de protocolos de Smithay
delegate_compositor!(MalusState);
delegate_shm!(MalusState);
delegate_dmabuf!(MalusState);
delegate_seat!(MalusState);
delegate_xdg_shell!(MalusState);
delegate_layer_shell!(MalusState);
delegate_output!(MalusState);
delegate_data_device!(MalusState);
delegate_primary_selection!(MalusState);
delegate_data_control!(MalusState);
delegate_fractional_scale!(MalusState);
delegate_viewporter!(MalusState);

impl smithay::wayland::xdg_foreign::XdgForeignHandler for MalusState {
    fn xdg_foreign_state(&mut self) -> &mut smithay::wayland::xdg_foreign::XdgForeignState {
        &mut self.xdg_foreign_state
    }
}
smithay::delegate_xdg_foreign!(MalusState);
delegate_presentation!(MalusState);
smithay::delegate_pointer_gestures!(MalusState);
delegate_xdg_decoration!(MalusState);

/// La marca `modal` la guarda Smithay en los atributos del toplevel; `is_modal_window` la lee
/// (`toplevel_is_modal`) al abrirse y al cerrarse.
impl smithay::wayland::shell::xdg::dialog::XdgDialogHandler for MalusState {
    fn modal_changed(
        &mut self,
        toplevel: smithay::wayland::shell::xdg::ToplevelSurface,
        is_modal: bool,
    ) {
        tracing::debug!(
            "🪟 [xdg-dialog] '{}' modal={is_modal}",
            toplevel_info(toplevel.wl_surface()).1.unwrap_or_default()
        );
    }
}
smithay::delegate_xdg_dialog!(MalusState);
delegate_xwayland_shell!(MalusState);

impl smithay::wayland::xwayland_shell::XWaylandShellHandler for MalusState {
    fn xwayland_shell_state(
        &mut self,
    ) -> &mut smithay::wayland::xwayland_shell::XWaylandShellState {
        &mut self.xwayland_shell_state
    }

    fn surface_associated(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        wl_surface: WlSurface,
        surface: smithay::xwayland::X11Surface,
    ) {
        crate::backend::xwayland::sync_surface_metadata(&wl_surface, &surface);
        if surface.mapped_window_id().is_some() || surface.is_override_redirect() {
            crate::backend::xwayland::map_window(self, surface);
        }
    }
}

impl smithay::xwayland::XwmHandler for MalusState {
    fn xwm_state(&mut self, xwm: smithay::xwayland::xwm::XwmId) -> &mut smithay::xwayland::X11Wm {
        self.xwayland_wms
            .get_mut(&xwm)
            .expect("X11Wm no encontrado para XwmId")
    }

    fn new_window(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        _window: smithay::xwayland::X11Surface,
    ) {
    }

    fn new_override_redirect_window(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        _window: smithay::xwayland::X11Surface,
    ) {
    }

    fn map_window_request(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
    ) {
        if let Err(err) = window.set_mapped(true) {
            tracing::warn!("⚠️ [XWM] Error en set_mapped(true): {err}");
            return;
        }
        if window.wl_surface().is_some() {
            crate::backend::xwayland::map_window(self, window);
        }
    }

    fn map_window_notify(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
    ) {
        if window.wl_surface().is_some() {
            crate::backend::xwayland::map_window(self, window);
        }
    }

    fn mapped_override_redirect_window(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
    ) {
        if window.wl_surface().is_some() {
            crate::backend::xwayland::map_window(self, window);
        }
    }

    fn unmapped_window(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
    ) {
        crate::backend::xwayland::unmap_window(self, &window);
    }

    fn destroyed_window(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
    ) {
        crate::backend::xwayland::unmap_window(self, &window);
    }

    fn configure_request(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        reorder: Option<smithay::xwayland::xwm::Reorder>,
    ) {
        let mut geo = window.geometry();
        if let Some(x) = x {
            geo.loc.x = x;
        }
        if let Some(y) = y {
            geo.loc.y = y;
        }
        if let Some(w) = w {
            geo.size.w = (w as i32).max(1);
        }
        if let Some(h) = h {
            geo.size.h = (h as i32).max(1);
        }
        if let Err(err) = window.configure(Some(geo)) {
            tracing::warn!("⚠️ [XWM] Error en configure_request: {err}");
        }
        match reorder {
            Some(smithay::xwayland::xwm::Reorder::Top) => {
                let win = self
                    .space
                    .elements()
                    .find(|w| w.x11_surface() == Some(&window))
                    .cloned();
                if let Some(win) = win {
                    let has_children =
                        !crate::backend::xwayland::transient_children_for_x11(self, &window)
                            .is_empty();
                    self.space.raise_element(&win, !has_children);
                    crate::backend::xwayland::keep_x11_transients_above(self, &win);
                } else {
                    crate::backend::xwayland::sync_x11_stacking_order(self);
                }
            }
            Some(smithay::xwayland::xwm::Reorder::Above(sibling_id)) => {
                let win = self
                    .space
                    .elements()
                    .find(|w| w.x11_surface() == Some(&window))
                    .cloned();
                if let Some(win) = win {
                    let win_pos = self.space.elements().position(|w| w == &win);
                    let sibling_pos = self
                        .space
                        .elements()
                        .position(|w| w.x11_surface().is_some_and(|x| x.window_id() == sibling_id));
                    if let (Some(wp), Some(sp)) = (win_pos, sibling_pos) {
                        if wp < sp {
                            self.space.raise_element(&win, false);
                            crate::backend::xwayland::keep_x11_transients_above(self, &win);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn configure_notify(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
        geometry: Rectangle<i32, Logical>,
        _above: Option<smithay::xwayland::xwm::X11Window>,
    ) {
        crate::backend::xwayland::update_window_location(self, &window, geometry.loc);
    }

    fn property_notify(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
        property: smithay::xwayland::xwm::WmWindowProperty,
    ) {
        if let Some(wl_surface) = window.wl_surface() {
            crate::backend::xwayland::sync_surface_metadata(&wl_surface, &window);
            if matches!(
                property,
                smithay::xwayland::xwm::WmWindowProperty::TransientFor
                    | smithay::xwayland::xwm::WmWindowProperty::WindowType
                    | smithay::xwayland::xwm::WmWindowProperty::Hints
            ) {
                crate::backend::xwayland::ensure_dialog_above_parent(self, &window);
            }
            if !window.is_override_redirect() {
                self.notify_running_apps();
                if self
                    .seat
                    .get_keyboard()
                    .and_then(|k| k.current_focus())
                    .as_ref()
                    == Some(&wl_surface)
                {
                    self.notify_active_app(Some(&wl_surface));
                }
            }
        }
    }

    fn maximize_request(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
    ) {
        crate::backend::xwayland::set_window_state(self, &window, false);
    }

    fn unmaximize_request(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
    ) {
        crate::backend::xwayland::restore_window_state(self, &window);
    }

    fn fullscreen_request(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
    ) {
        crate::backend::xwayland::set_window_state(self, &window, true);
    }

    fn unfullscreen_request(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
    ) {
        crate::backend::xwayland::restore_window_state(self, &window);
    }

    fn resize_request(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
        _button: u32,
        resize_edge: smithay::xwayland::xwm::ResizeEdge,
    ) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let Some(start_data) = pointer.grab_start_data() else {
            return;
        };
        let Some(win) = self
            .space
            .elements()
            .find(|w| w.x11_surface() == Some(&window))
            .cloned()
        else {
            return;
        };
        if is_window_snapped(&win) {
            return;
        }
        let edges = match resize_edge {
            smithay::xwayland::xwm::ResizeEdge::Top => ResizeEdge::Top,
            smithay::xwayland::xwm::ResizeEdge::Bottom => ResizeEdge::Bottom,
            smithay::xwayland::xwm::ResizeEdge::Left => ResizeEdge::Left,
            smithay::xwayland::xwm::ResizeEdge::Right => ResizeEdge::Right,
            smithay::xwayland::xwm::ResizeEdge::TopLeft => ResizeEdge::TopLeft,
            smithay::xwayland::xwm::ResizeEdge::TopRight => ResizeEdge::TopRight,
            smithay::xwayland::xwm::ResizeEdge::BottomLeft => ResizeEdge::BottomLeft,
            smithay::xwayland::xwm::ResizeEdge::BottomRight => ResizeEdge::BottomRight,
        };
        let initial_window_location = self.space.element_location(&win).unwrap_or_default();
        let initial_window_size = win.geometry().size;
        let grab = crate::grabs::ResizeSurfaceGrab {
            start_data,
            window: win.clone(),
            edges,
            initial_window_location,
            initial_window_size,
            last_window_size: initial_window_size,
        };
        self.space.raise_element(&win, true);
        crate::backend::xwayland::keep_x11_transients_above(self, &win);
        self.ssd.grab_active = true;
        self.ssd.cursor_override = true;
        self.cursor_status = smithay::input::pointer::CursorImageStatus::Named(
            crate::grabs::cursor_icon_for_resize_edge(edges),
        );
        pointer.set_grab(
            self,
            grab,
            SERIAL_COUNTER.next_serial(),
            smithay::input::pointer::Focus::Clear,
        );
    }

    fn move_request(
        &mut self,
        _xwm: smithay::xwayland::xwm::XwmId,
        window: smithay::xwayland::X11Surface,
        _button: u32,
    ) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let Some(start_data) = pointer.grab_start_data() else {
            return;
        };
        let Some(win) = self
            .space
            .elements()
            .find(|w| w.x11_surface() == Some(&window))
            .cloned()
        else {
            return;
        };
        let is_snapped = is_window_snapped(&win);
        let initial_window_location = self.space.element_location(&win).unwrap_or_default();
        let grab = crate::grabs::MoveSurfaceGrab {
            start_data,
            window: win.clone(),
            initial_window_location,
            is_snapped,
            has_dragged: false,
            left_from: None,
        };
        self.space.raise_element(&win, true);
        crate::backend::xwayland::keep_x11_transients_above(self, &win);
        self.ssd.grab_active = true;
        self.moving_window_surface = win.wl_surface().map(|s| s.into_owned());
        pointer.set_grab(
            self,
            grab,
            SERIAL_COUNTER.next_serial(),
            smithay::input::pointer::Focus::Clear,
        );
    }

    fn disconnected(&mut self, xwm: smithay::xwayland::xwm::XwmId) {
        self.xwayland_wms.remove(&xwm);
        tracing::warn!("⚠️ Conexión con X11Wm ({xwm:?}) perdida");
    }
}

pub fn effective_xdg_decoration_mode(
    requested: smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
    is_gnome: bool,
) -> smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode {
    use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
    if is_gnome {
        Mode::ClientSide
    } else {
        requested
    }
}

impl smithay::wayland::shell::xdg::decoration::XdgDecorationHandler for MalusState {
    fn new_decoration(&mut self, toplevel: smithay::wayland::shell::xdg::ToplevelSurface) {
        use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
        // Preferir barra nativa de Gnome (CSD) con controles semáforo.
        // Solo las ventanas que negocien y soliciten explícitamente ServerSide recibirán barra SSD
        // (incluyendo popups de navegadores como el selector de cuentas de Google en Brave/Chromium).
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(Mode::ClientSide);
        });
        toplevel.send_configure();
    }
    fn request_mode(
        &mut self,
        toplevel: smithay::wayland::shell::xdg::ToplevelSurface,
        mode: smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
    ) {
        use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
        let win_opt = self.window_for_surface(toplevel.wl_surface());
        let is_gnome = win_opt.as_ref().is_some_and(is_gnome_window);
        let effective_mode = effective_xdg_decoration_mode(mode, is_gnome);
        if effective_mode == Mode::ServerSide {
            if let Some(ref win) = win_opt {
                if is_browser_window(win) {
                    tracing::info!(
                        "🪟 [xdg-decoration] Concediendo barra SSD a ventana de navegador: {:?}",
                        window_title_for_ssd(win)
                    );
                }
                if let Some(loc) = self.space.element_location(win) {
                    let usable_y = self
                        .origin_output_for_window(win)
                        .or_else(|| self.primary_output())
                        .map(|o| self.usable_zone_for_output(&o).loc.y)
                        .unwrap_or(36);
                    let min_y = usable_y + crate::ssd::SSD_TITLEBAR_HEIGHT;
                    if loc.y < min_y {
                        self.space
                            .map_element(win.clone(), Point::from((loc.x, min_y + 8)), false);
                    }
                }
            }
        }
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(effective_mode);
        });
        toplevel.send_configure();
    }
    fn unset_mode(&mut self, toplevel: smithay::wayland::shell::xdg::ToplevelSurface) {
        use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(Mode::ClientSide);
        });
        toplevel.send_configure();
    }
}

pub fn is_gnome_identity(app_id: Option<&str>, title: Option<&str>) -> bool {
    if let Some(id) = app_id {
        let lower = id.to_lowercase();
        // Los navegadores externos (Brave, Chrome, Chromium, Firefox, etc.) nunca deben clasificarse
        // como apps GNOME solo porque el título de una página web diga "Configuración" o "Calendario".
        if !lower.contains("epiphany") && is_browser_identifier(id) {
            return false;
        }
        if lower.starts_with("org.gnome.")
            || lower.contains(".gnome.")
            || lower.starts_with("gnome-")
            || lower.starts_with("dev.malus.")
            || lower.starts_with("org.malus_de.")
            || lower.starts_with("org.malus.de.")
            || lower.starts_with("org.malusde.")
            || lower.starts_with("malus-de-")
            || lower.starts_with("malus_de_")
            || lower.contains("nautilus")
            || lower.contains("control-center")
            || lower.contains("malus.settings")
            || lower.contains("malus-de-settings")
            || lower.contains("malus_de_settings")
            || lower == "branches"
            || lower.contains("malus.branches")
            || lower.contains("malus-de-branches")
            || lower.contains("malus_de_branches")
            || lower.contains("ptyxis")
            || lower.contains("loupe")
            || lower.contains("baobab")
            || lower.contains("epiphany")
            || lower.contains("evince")
            || lower.contains("papers")
            || lower.contains("totem")
            || lower.contains("gedit")
            || lower.contains("texteditor")
            || lower.contains("calculator")
            || lower.contains("calendar")
            || lower.contains("systemmonitor")
            || lower.contains("weather")
            || lower.contains("clocks")
            || lower.contains("contacts")
            || lower.contains("characters")
            || lower.contains("diskutility")
            || lower.contains("file-roller")
            || lower.contains("seahorse")
        {
            return true;
        }
    }
    if let Some(t) = title {
        let lower = t.to_lowercase();
        if lower.contains("archivos")
            || lower.contains("carpetas")
            || lower.contains("ajustes del sistema")
            || lower.contains("configuración")
            || lower.contains("monitor del sistema")
            || lower.contains("calculadora")
            || lower.contains("calendario")
            || lower.contains("editor de texto")
        {
            return true;
        }
    }
    false
}

/// Identifica si una ventana pertenece al ecosistema GNOME / GTK con CSD nativo.
pub fn is_gnome_window(window: &smithay::desktop::Window) -> bool {
    let matches =
        |surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface| {
            let (app_id, title) = toplevel_info(surface);
            is_gnome_identity(app_id.as_deref(), title.as_deref())
        };
    window
        .wl_surface()
        .is_some_and(|surface| matches(surface.as_ref()))
        || window
            .toplevel()
            .is_some_and(|toplevel| matches(toplevel.wl_surface()))
}

pub fn is_nautilus_identity(app_id: Option<&str>, title: Option<&str>) -> bool {
    let app_matches = app_id.is_some_and(|id| {
        let lower = id.to_lowercase();
        lower.contains("nautilus") || lower.contains("org.gnome.nautilus")
    });
    let title_matches = title.is_some_and(|title| {
        let lower = title.to_lowercase();
        lower.contains("archivos") || lower.contains("carpetas")
    });
    app_matches || title_matches
}

/// Identifica si una ventana pertenece a Nautilus (Archivos / Finder).
pub fn is_nautilus_window(window: &smithay::desktop::Window) -> bool {
    let matches =
        |surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface| {
            let (app_id, title) = toplevel_info(surface);
            is_nautilus_identity(app_id.as_deref(), title.as_deref())
        };
    window
        .wl_surface()
        .is_some_and(|surface| matches(surface.as_ref()))
        || window
            .toplevel()
            .is_some_and(|toplevel| matches(toplevel.wl_surface()))
}

pub fn is_settings_identity(app_id: Option<&str>, title: Option<&str>) -> bool {
    let app_matches = app_id.is_some_and(|id| {
        let lower = id.to_lowercase();
        lower.contains("malus.settings")
            || lower.contains("malus-de-settings")
            || lower.contains("malus_de_settings")
            || lower.contains("gnome-control-center")
            || lower.contains("control-center")
    });
    let title_matches = title.is_some_and(|title| {
        let lower = title.to_lowercase();
        lower.contains("ajustes del sistema")
            || lower.contains("configuración")
            || lower.contains("settings")
    });
    app_matches || title_matches
}

/// Identifica si una ventana pertenece a Ajustes del Sistema (Configuración).
pub fn is_settings_window(window: &smithay::desktop::Window) -> bool {
    let matches =
        |surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface| {
            let (app_id, title) = toplevel_info(surface);
            is_settings_identity(app_id.as_deref(), title.as_deref())
        };
    window
        .wl_surface()
        .is_some_and(|surface| matches(surface.as_ref()))
        || window
            .toplevel()
            .is_some_and(|toplevel| matches(toplevel.wl_surface()))
}

pub fn x11_window_type_allows_ssd(
    window_type: Option<smithay::xwayland::xwm::WmWindowType>,
) -> bool {
    use smithay::xwayland::xwm::WmWindowType;
    matches!(
        window_type,
        None | Some(WmWindowType::Normal)
            | Some(WmWindowType::Dialog)
            | Some(WmWindowType::Utility)
    )
}

pub fn x11_window_uses_ssd(x11: &smithay::xwayland::X11Surface) -> bool {
    // En Smithay, `X11Surface::is_decorated()` devuelve `true` cuando el cliente
    // desactivó las decoraciones del WM vía `_MOTIF_WM_HINTS` (dibuja CSD).
    // Cuando devuelve `false`, la ventana espera barra de título SSD del compositor.
    !x11.is_override_redirect()
        && !x11.is_fullscreen()
        && !x11.is_decorated()
        && x11_window_type_allows_ssd(x11.window_type())
}

/// Determina si una ventana tiene activadas las decoraciones del lado del servidor (SSD) estilo macOS.
pub fn window_uses_ssd(window: &smithay::desktop::Window) -> bool {
    // Aplicaciones de GNOME / GTK / Malus con CSD nativo nunca llevan barra SSD superior.
    // Los navegadores (Brave, Chrome, Firefox, etc.) usan CSD en su ventana principal con pestañas,
    // pero SÍ reciben barra SSD cuando una ventana emergente (p. ej. selector de cuentas de Google)
    // solicita explícitamente `Mode::ServerSide` o decoraciones WM en XWayland.
    if is_gnome_window(window) {
        return false;
    }
    if let Some(toplevel) = window.toplevel() {
        let state = toplevel.current_state();
        let is_fullscreen = state.states.contains(
            smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Fullscreen,
        );
        if is_fullscreen {
            return false;
        }
        use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
        return state.decoration_mode == Some(Mode::ServerSide);
    }
    if let Some(x11) = window.x11_surface() {
        return x11_window_uses_ssd(x11);
    }
    false
}

/// Obtiene el título visible que debe mostrarse en la barra SSD de la ventana.
pub fn window_title_for_ssd(window: &smithay::desktop::Window) -> String {
    if let Some(surf) = window.wl_surface() {
        let (app_id, title) = toplevel_info(&surf);
        if let Some(t) = title {
            if !t.trim().is_empty() {
                return t;
            }
        }
        if let Some(id) = app_id {
            if !id.trim().is_empty() {
                return id;
            }
        }
    }
    if let Some(x11) = window.x11_surface() {
        let title = x11.title();
        if !title.trim().is_empty() {
            return title;
        }
        let class = x11.class();
        if !class.trim().is_empty() {
            return class;
        }
    }
    String::new()
}

impl FractionalScaleHandler for MalusState {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let scale = self.preferred_scale_for_surface(&surface);
        smithay::wayland::compositor::with_states(&surface, |states| {
            with_fractional_scale(states, |fractional_scale| {
                fractional_scale.set_preferred_scale(scale);
            });
        });
    }
}

impl MalusState {
    /// Detecta si el punto global cae sobre la barra de título SSD de alguna ventana (respetando orden Z).
    pub fn ssd_titlebar_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(
        smithay::desktop::Window,
        Point<i32, Logical>,
        crate::ssd::SsdHit,
        f64,
        f64,
        f64,
    )> {
        if self.desktop_shown_at(point) {
            return None;
        }
        for window in self.space.elements().rev() {
            let Some(loc) = self.space.element_location(window) else {
                continue;
            };
            let geo = window.geometry();
            if geo.size.w <= 0 || geo.size.h <= 0 {
                continue;
            }
            if window_uses_ssd(window) {
                let tb_x = loc.x as f64;
                let tb_y = (loc.y - crate::ssd::SSD_TITLEBAR_HEIGHT) as f64;
                let tb_w = geo.size.w as f64;
                let tb_h = crate::ssd::SSD_TITLEBAR_HEIGHT as f64;
                if point.x >= tb_x
                    && point.x <= tb_x + tb_w
                    && point.y >= tb_y
                    && point.y <= tb_y + tb_h
                {
                    let lx = point.x - tb_x;
                    let ly = point.y - tb_y;
                    if let Some(hit) = crate::ssd::hit_test_titlebar_with_layout(
                        lx,
                        ly,
                        tb_w,
                        self.ssd.buttons_right,
                    ) {
                        return Some((window.clone(), loc, hit, lx, ly, tb_w));
                    }
                }
            }
            let body_rect = Rectangle::new(loc, geo.size).to_f64();
            if body_rect.contains(point) {
                return None;
            }
        }
        None
    }

    pub fn is_pointer_on_dock_auto_hide_zone(
        point: Point<f64, Logical>,
        output_geo: Rectangle<i32, Logical>,
        position: malus_de_common::config::DockPosition,
        floating_gap: i32,
        top_bar_reserved: i32,
        headroom_px: i32,
        dock_geo: Option<Rectangle<i32, Logical>>,
    ) -> bool {
        use malus_de_common::config::DockPosition;
        let ox = output_geo.loc.x as f64;
        let oy = output_geo.loc.y as f64;
        let ow = output_geo.size.w as f64;
        let oh = output_geo.size.h as f64;
        let edge_px = 5.0;
        let gap = floating_gap.max(0) as f64;
        let top_h = top_bar_reserved.max(0) as f64;
        // Recortar la zona transparente de headroom (dejando 12 px para iconos ampliados)
        // para que al alejar el cursor del Dock éste se oculte de inmediato sin quedarse pegado.
        let trim_headroom = (headroom_px.max(0) as f64 - 12.0).max(0.0);

        let on_edge = match position {
            DockPosition::Bottom => {
                point.x >= ox
                    && point.x <= ox + ow
                    && point.y >= oy + oh - edge_px
                    && point.y <= oy + oh + 1.0
            }
            DockPosition::Left => {
                point.x >= ox - 1.0
                    && point.x <= ox + edge_px
                    && point.y >= oy + top_h
                    && point.y <= oy + oh
            }
            DockPosition::Right => {
                point.x >= ox + ow - edge_px
                    && point.x <= ox + ow + 1.0
                    && point.y >= oy + top_h
                    && point.y <= oy + oh
            }
        };
        if on_edge {
            return true;
        }

        if let Some(dg) = dock_geo {
            let is_collapsed = match position {
                DockPosition::Bottom => dg.size.h <= 12,
                DockPosition::Left | DockPosition::Right => dg.size.w <= 12,
            };
            if !is_collapsed {
                let mut x1 = dg.loc.x as f64;
                let mut y1 = dg.loc.y as f64;
                let mut x2 = x1 + dg.size.w as f64;
                let mut y2 = y1 + dg.size.h as f64;
                match position {
                    DockPosition::Bottom => {
                        y1 += trim_headroom.min((y2 - y1 - 24.0).max(0.0));
                        y2 += gap + 2.0;
                        if y1 >= oy + oh - 2.0 {
                            return false;
                        }
                    }
                    DockPosition::Left => {
                        x2 -= trim_headroom.min((x2 - x1 - 24.0).max(0.0));
                        x1 -= gap + 2.0;
                        if x2 <= ox + 2.0 {
                            return false;
                        }
                    }
                    DockPosition::Right => {
                        x1 += trim_headroom.min((x2 - x1 - 24.0).max(0.0));
                        x2 += gap + 2.0;
                        if x1 >= ox + ow - 2.0 {
                            return false;
                        }
                    }
                }
                if point.x >= x1 && point.x <= x2 && point.y >= y1 && point.y <= y2 {
                    return true;
                }
            }
        }
        false
    }

    pub fn update_dock_auto_hide_edge(&mut self, point: Point<f64, Logical>) {
        self.sync_dock_auto_hide_state_with_point(Some(point), false);
    }

    /// Si el Dock principal o alguno secundario se oculta automáticamente.
    fn any_dock_auto_hide(&self) -> bool {
        self.dock_cfg.auto_hide
            || self
                .secondary_docks()
                .iter()
                .any(|(output, _)| self.dock_layout_for_output(output).auto_hide)
    }

    pub fn refresh_dock_auto_hide_state(&mut self) {
        if !self.any_dock_auto_hide() {
            return;
        }
        self.sync_dock_auto_hide_state(false);
    }

    pub fn sync_dock_auto_hide_state(&mut self, force_broadcast: bool) {
        self.sync_dock_auto_hide_state_with_point(self.last_pointer_location, force_broadcast);
    }

    fn sync_dock_auto_hide_state_with_point(
        &mut self,
        point: Option<Point<f64, Logical>>,
        force_broadcast: bool,
    ) {
        let should_reveal = if !self.dock_cfg.auto_hide {
            true
        } else if self.is_session_locked()
            || self.ssd.grab_active
            || self.canopy.is_open()
            || self.screenshot_ui.is_open()
            || self.expose.active
        {
            false
        } else {
            let dock_pair = self.dock_surface_geometry();
            let target_output = dock_pair
                .as_ref()
                .map(|(_, o)| o.clone())
                .or_else(|| self.primary_output());
            if let Some(output) = target_output {
                if self.has_fullscreen_window_on_output(&output) {
                    false
                } else if !self.has_maximized_window_on_output(&output) {
                    // Sin ventanas maximizadas en el monitor del Dock: mantener el Dock visible
                    true
                } else if let (Some(pt), Some(output_geo)) =
                    (point, self.space.output_geometry(&output))
                {
                    let dock_geo = dock_pair.map(|(geo, _)| geo);
                    let top_bar_h = (self.usable_zone_for_output(&output).loc.y - output_geo.loc.y)
                        .max(0);
                    Self::is_pointer_on_dock_auto_hide_zone(
                        pt,
                        output_geo,
                        self.dock_cfg.position,
                        self.dock_cfg.floating_gap as i32,
                        top_bar_h,
                        self.dock_blur_headroom,
                        dock_geo,
                    )
                } else {
                    false
                }
            } else {
                true
            }
        };

        if force_broadcast || should_reveal != self.dock_auto_hide_edge_active {
            self.dock_auto_hide_edge_active = should_reveal;
            self.ipc_broadcaster
                .broadcast(&IpcMessage::DockAutoHideEdge {
                    active: should_reveal,
                    output: None,
                });
        }

        // Docks secundarios: el mismo criterio, cada uno en su pantalla.
        let blocked = self.is_session_locked()
            || self.ssd.grab_active
            || self.canopy.is_open()
            || self.screenshot_ui.is_open()
            || self.expose.active;
        for (output, dock_geo) in self.secondary_docks() {
            let name = output.name();
            let layout = self.dock_layout_for_output(&output);
            let reveal = if !layout.auto_hide {
                true
            } else if blocked || self.has_fullscreen_window_on_output(&output) {
                false
            } else if !self.has_maximized_window_on_output(&output) {
                true
            } else if let (Some(pt), Some(output_geo)) =
                (point, self.space.output_geometry(&output))
            {
                let top_bar_h =
                    (self.usable_zone_for_output(&output).loc.y - output_geo.loc.y).max(0);
                Self::is_pointer_on_dock_auto_hide_zone(
                    pt,
                    output_geo,
                    layout.position,
                    self.dock_cfg.floating_gap as i32,
                    top_bar_h,
                    self.dock_blur_headroom,
                    Some(dock_geo),
                )
            } else {
                false
            };
            if force_broadcast || self.dock_auto_hide_secondary.get(&name) != Some(&reveal) {
                self.dock_auto_hide_secondary.insert(name.clone(), reveal);
                self.ipc_broadcaster
                    .broadcast(&IpcMessage::DockAutoHideEdge {
                        active: reveal,
                        output: Some(name),
                    });
            }
        }
    }

    /// Actualiza el estado de hover de los botones semáforo SSD y el icono de redimensión perimetral.
    pub fn update_ssd_hover(&mut self, point: Point<f64, Logical>) {
        self.update_dock_auto_hide_edge(point);
        if self.ssd.grab_active {
            self.snap_layouts.close();
            return;
        }
        let occluded_by_top_ui = self.canopy.is_open()
            || self.screenshot_ui.is_open()
            || self.expose.active
            || self.popup_grab_active()
            || self.popup_under(point).is_some()
            || self.desktop_shown_at(point)
            || self.space.outputs().any(|output| {
                let Some(output_geo) = self.space.output_geometry(output) else {
                    return false;
                };
                if !output_geo.to_f64().contains(point) {
                    return false;
                }
                let output_local_point = point - output_geo.loc.to_f64();
                let layer_map = smithay::desktop::layer_map_for_output(output);
                let under_layer = layer_map
                    .layer_under(
                        smithay::wayland::shell::wlr_layer::Layer::Overlay,
                        output_local_point,
                    )
                    .or_else(|| {
                        if !self.has_fullscreen_window_on_output(output) {
                            layer_map.layer_under(
                                smithay::wayland::shell::wlr_layer::Layer::Top,
                                output_local_point,
                            )
                        } else {
                            None
                        }
                    });
                under_layer.is_some_and(|layer| {
                    layer_map.layer_geometry(layer).is_some_and(|geo| {
                        let local_point = output_local_point - geo.loc.to_f64();
                        if is_top_bar_namespace(&layer.namespace())
                            && local_point.y >= (geo.size.h as f64).max(36.0)
                        {
                            false
                        } else {
                            layer
                                .surface_under(
                                    local_point,
                                    smithay::desktop::WindowSurfaceType::all(),
                                )
                                .is_some()
                        }
                    })
                })
            });

        self.snap_layouts.update_pointer_motion(
            &self.space,
            point,
            occluded_by_top_ui,
            self.ssd.buttons_right,
            Instant::now(),
        );
        self.check_hot_corners(point);

        if !occluded_by_top_ui {
            if self.snap_layouts.contains_point(point) {
                self.cursor_status = smithay::input::pointer::CursorImageStatus::default_named();
                self.ssd.cursor_override = false;
                self.ssd.update_hover(None, 0.0, 0.0, 0.0);
                return;
            }
            if let Some((_win, edge, _loc)) = self.window_resize_edge_under(point) {
                self.ssd.cursor_override = true;
                self.ssd.update_hover(None, 0.0, 0.0, 0.0);
                self.cursor_status = smithay::input::pointer::CursorImageStatus::Named(
                    crate::grabs::cursor_icon_for_resize_edge(edge),
                );
                return;
            }
            if let Some((win, _, _, lx, ly, w)) = self.ssd_titlebar_under(point) {
                let surf = win.wl_surface().map(|s| s.into_owned());
                self.ssd.cursor_override = true;
                self.ssd.update_hover(surf, lx, ly, w);
                self.cursor_status = smithay::input::pointer::CursorImageStatus::default_named();
                return;
            }
        }

        if self.ssd.cursor_override || self.ssd.hovered_surface.is_some() {
            self.cursor_status = smithay::input::pointer::CursorImageStatus::default_named();
            self.ssd.cursor_override = false;
            self.ssd.update_hover(None, 0.0, 0.0, 0.0);
        }
    }

    /// Avanza los temporizadores de apertura/cierre por hover del menú Snap Layouts.
    pub fn tick_snap_layouts(&mut self, now: Instant) {
        if self.canopy.is_open()
            || self.screenshot_ui.is_open()
            || self.expose.active
            || self.ssd.grab_active
        {
            self.snap_layouts.close();
            return;
        }
        let outputs: Vec<Output> = self.space.outputs().cloned().collect();
        let output_zones: Vec<(String, Rectangle<i32, Logical>, Rectangle<i32, Logical>)> = outputs
            .iter()
            .filter_map(|o| {
                self.space
                    .output_geometry(o)
                    .map(|geo| (o.name(), geo, self.usable_zone_for_output(o)))
            })
            .collect();
        let space = &self.space;
        self.snap_layouts.tick(space, now, |window, anchor_center| {
            let win_output = space.outputs_for_element(window).into_iter().next();
            let chosen = output_zones
                .iter()
                .find(|(_, geo, _)| geo.contains(anchor_center))
                .or_else(|| {
                    win_output.and_then(|wo| {
                        let wname = wo.name();
                        output_zones.iter().find(|(n, _, _)| *n == wname)
                    })
                })
                .or_else(|| output_zones.first())?;
            Some((chosen.0.clone(), chosen.2))
        });
    }

    /// Determina el nombre del monitor donde debe mostrarse el HUD OSD (bajo el cursor o monitor primario).
    pub fn preferred_osd_output_name(&self) -> String {
        if let Some(pt) = self.last_pointer_location {
            if let Some(out) = self.space.outputs().find(|o| {
                self.space
                    .output_geometry(o)
                    .is_some_and(|geo| geo.to_f64().contains(pt))
            }) {
                return out.name();
            }
        }
        if let Some(win) = self.get_active_window() {
            if let Some(out) = self.space.outputs_for_element(&win).into_iter().next() {
                return out.name();
            }
        }
        self.primary_output()
            .or_else(|| self.space.outputs().next().cloned())
            .map(|o| o.name())
            .unwrap_or_else(|| "winit".to_string())
    }

    /// Avanza los temporizadores del HUD OSD y la auto-repetición de teclas de volumen/brillo mantenidas.
    pub fn tick_media_keys(&mut self, now: Instant) {
        if let Some(repeated_action) = self.media_keys.tick(now) {
            if !self.is_session_locked() || repeated_action.is_allowed_when_locked() {
                self.execute_media_key_action(repeated_action, now);
            }
        }
    }

    /// Ejecuta una acción de tecla multimedia o de función de hardware y muestra el HUD OSD correspondiente.
    pub fn execute_media_key_action(
        &mut self,
        action: crate::media_keys::MediaKeyAction,
        now: Instant,
    ) {
        use crate::media_keys::{MediaKeyAction, OsdIconKind};

        if action.closes_top_right_panels() {
            self.ipc_broadcaster
                .broadcast(&IpcMessage::HideNotificationCenter);
            self.ipc_broadcaster
                .broadcast(&IpcMessage::HideControlCenter);
        }

        let output_name = self.preferred_osd_output_name();
        match action {
            MediaKeyAction::VolumeUp { fine } => {
                let step = if fine { 2.0 } else { 5.0 };
                tracing::info!("🔊 [MEDIA KEY] Subir volumen (+{:.0}%)", step);
                self.media_keys.step_volume(
                    step,
                    output_name,
                    now,
                    self.ipc_broadcaster.clone(),
                );
            }
            MediaKeyAction::VolumeDown { fine } => {
                let step = if fine { -2.0 } else { -5.0 };
                tracing::info!("🔉 [MEDIA KEY] Bajar volumen ({:.0}%)", step);
                self.media_keys.step_volume(
                    step,
                    output_name,
                    now,
                    self.ipc_broadcaster.clone(),
                );
            }
            MediaKeyAction::VolumeMute => {
                tracing::info!("🔇 [MEDIA KEY] Alternar silencio de audio");
                self.media_keys
                    .toggle_volume_mute(output_name, now, self.ipc_broadcaster.clone());
            }
            MediaKeyAction::MicMute => {
                tracing::info!("🎙️ [MEDIA KEY] Alternar silencio de micrófono");
                self.media_keys.toggle_mic_mute(output_name, now);
            }
            MediaKeyAction::BrightnessUp { fine } => {
                let step = if fine { 2.0 } else { 5.0 };
                let next = self.media_keys.step_brightness(step, output_name, now);
                tracing::info!("☀️ [MEDIA KEY] Subir brillo (+{:.0}% -> {:.0}%)", step, next);
                self.pending_brightness_reload = true;
                self.ipc_broadcaster
                    .broadcast(&IpcMessage::ReloadDisplayBrightness);
            }
            MediaKeyAction::BrightnessDown { fine } => {
                let step = if fine { -2.0 } else { -5.0 };
                let next = self.media_keys.step_brightness(step, output_name, now);
                tracing::info!("🔅 [MEDIA KEY] Bajar brillo ({:.0}% -> {:.0}%)", step, next);
                self.pending_brightness_reload = true;
                self.ipc_broadcaster
                    .broadcast(&IpcMessage::ReloadDisplayBrightness);
            }
            MediaKeyAction::BrightnessCycle => {
                let next = self.media_keys.cycle_brightness(output_name, now);
                tracing::info!("☀️ [MEDIA KEY] Ciclar brillo (-> {:.0}%)", next);
                self.pending_brightness_reload = true;
                self.ipc_broadcaster
                    .broadcast(&IpcMessage::ReloadDisplayBrightness);
            }
            MediaKeyAction::KbdBrightnessUp { fine } => {
                let step = if fine { 10.0 } else { 25.0 };
                tracing::info!("⌨️ [MEDIA KEY] Subir luz de teclado (+{:.0}%)", step);
                self.media_keys.step_kbd_brightness(step, output_name, now);
            }
            MediaKeyAction::KbdBrightnessDown { fine } => {
                let step = if fine { -10.0 } else { -25.0 };
                tracing::info!("⌨️ [MEDIA KEY] Bajar luz de teclado ({:.0}%)", step);
                self.media_keys.step_kbd_brightness(step, output_name, now);
            }
            MediaKeyAction::KbdBrightnessToggle => {
                tracing::info!("⌨️ [MEDIA KEY] Alternar luz de teclado");
                self.media_keys.toggle_kbd_brightness(output_name, now);
            }
            MediaKeyAction::MediaPlayPause => {
                tracing::info!("⏯️ [MEDIA KEY] Reproducir / Pausar (MPRIS)");
                self.media_keys.trigger_mpris_command(
                    "PlayPause",
                    OsdIconKind::MediaPlayPause,
                    malus_de_common::i18n::t("compositor.osd.play_pause"),
                    output_name,
                    now,
                );
            }
            MediaKeyAction::MediaPause => {
                tracing::info!("⏸️ [MEDIA KEY] Pausar (MPRIS)");
                self.media_keys.trigger_mpris_command(
                    "Pause",
                    OsdIconKind::MediaPlayPause,
                    malus_de_common::i18n::t("compositor.osd.pause"),
                    output_name,
                    now,
                );
            }
            MediaKeyAction::MediaStop => {
                tracing::info!("⏹️ [MEDIA KEY] Detener (MPRIS)");
                self.media_keys.trigger_mpris_command(
                    "Stop",
                    OsdIconKind::MediaStop,
                    malus_de_common::i18n::t("compositor.osd.stopped"),
                    output_name,
                    now,
                );
            }
            MediaKeyAction::MediaNext => {
                tracing::info!("⏭️ [MEDIA KEY] Siguiente pista (MPRIS)");
                self.media_keys.trigger_mpris_command(
                    "Next",
                    OsdIconKind::MediaNext,
                    malus_de_common::i18n::t("compositor.osd.next"),
                    output_name,
                    now,
                );
            }
            MediaKeyAction::MediaPrev => {
                tracing::info!("⏮️ [MEDIA KEY] Pista anterior (MPRIS)");
                self.media_keys.trigger_mpris_command(
                    "Previous",
                    OsdIconKind::MediaPrev,
                    malus_de_common::i18n::t("compositor.osd.previous"),
                    output_name,
                    now,
                );
            }
            MediaKeyAction::Calculator => {
                tracing::info!("🧮 [MEDIA KEY] Lanzando Calculadora / Canopy");
                for bin in ["gnome-calculator", "qalculate-gtk", "kcalc", "galculator"] {
                    let mut cmd = std::process::Command::new(bin);
                    cmd.env("WAYLAND_DISPLAY", &self.socket_name);
                    malus_de_common::config::set_cursor_environment(&mut cmd);
                    if let Ok(mut child) = cmd.spawn() {
                        std::thread::spawn(move || child.wait());
                        return;
                    }
                }
                let output_name = self.output_for_canopy();
                self.canopy.toggle_notepad_on_output(output_name);
            }
            MediaKeyAction::Explorer => {
                tracing::info!("📁 [MEDIA KEY] Lanzando gestor de archivos Branches");
                let socket = self.socket_name.clone();
                std::thread::spawn(move || {
                    let local_bin = std::env::current_exe()
                        .ok()
                        .and_then(|p| p.parent().map(|d| d.join("malus-de-branches")))
                        .filter(|p| p.is_file());
                    let mut cmd = local_bin
                        .map(std::process::Command::new)
                        .unwrap_or_else(|| std::process::Command::new("malus-de-branches"));
                    cmd.env("WAYLAND_DISPLAY", &socket);
                    malus_de_common::config::set_cursor_environment(&mut cmd);
                    let _ = cmd.spawn();
                });
            }
            MediaKeyAction::Search => {
                tracing::info!("🔍 [MEDIA KEY] Tecla Search -> Alternando Canopy");
                self.toggle_canopy();
            }
            MediaKeyAction::MissionControl => {
                tracing::info!("🪟 [MEDIA KEY] Tecla Mission Control -> Alternando Exposé");
                self.toggle_expose(crate::expose::ExposeMode::Global);
            }
            MediaKeyAction::ScreenSaver => {
                tracing::info!("🔒 [MEDIA KEY] Tecla Bloqueo / Suspensión -> Bloqueando sesión");
                self.lock_session_with_reason("media-key");
            }
            MediaKeyAction::TouchpadToggle
            | MediaKeyAction::TouchpadOn
            | MediaKeyAction::TouchpadOff => {
                let mut cfg = malus_de_common::config::InputConfig::load();
                let next_enabled = match action {
                    MediaKeyAction::TouchpadOn => true,
                    MediaKeyAction::TouchpadOff => false,
                    _ => !cfg.touchpad_enabled,
                };
                cfg.touchpad_enabled = next_enabled;
                let _ = cfg.save();
                self.input_cfg = cfg;
                self.input_config_dirty = true;
                tracing::info!(
                    "🖱️ [MEDIA KEY] Touchpad {}",
                    if next_enabled { "activado" } else { "desactivado" }
                );
                self.media_keys.show_osd(
                    output_name,
                    if next_enabled {
                        OsdIconKind::TouchpadOn
                    } else {
                        OsdIconKind::TouchpadOff
                    },
                    malus_de_common::i18n::t("compositor.osd.trackpad"),
                    if next_enabled {
                        malus_de_common::i18n::t("compositor.osd.enabled")
                    } else {
                        malus_de_common::i18n::t("compositor.osd.disabled")
                    },
                    None,
                    !next_enabled,
                    now,
                );
            }
        }
    }

    /// Procesa clics del ratón sobre el menú flotante Snap Layouts.
    /// Devuelve `true` si el evento fue consumido por el menú.
    pub fn handle_snap_layouts_pointer_button(
        &mut self,
        point: Point<f64, Logical>,
        button_code: u32,
        is_pressed: bool,
    ) -> bool {
        match self
            .snap_layouts
            .handle_pointer_button(point, button_code, is_pressed)
        {
            crate::snap_layouts::SnapLayoutClickResult::Ignored => false,
            crate::snap_layouts::SnapLayoutClickResult::Consumed => true,
            crate::snap_layouts::SnapLayoutClickResult::Snap { window, mode } => {
                let target_output = self
                    .space
                    .outputs_for_element(&window)
                    .into_iter()
                    .next()
                    .or_else(|| {
                        self.space
                            .outputs()
                            .find(|o| {
                                self.space
                                    .output_geometry(o)
                                    .is_some_and(|g| g.to_f64().contains(point))
                            })
                            .cloned()
                    })
                    .or_else(|| self.space.outputs().next().cloned());
                let usable_zone = target_output
                    .as_ref()
                    .map(|o| self.usable_zone_for_output(o))
                    .unwrap_or_else(|| Rectangle::new((0, 32).into(), (1920, 1000).into()));
                snap_window(self, &window, mode, usable_zone);
                true
            }
        }
    }

    /// Procesa clics sobre la barra de título SSD (botones de cerrar, minimizar, maximizar, doble clic y arrastre).
    /// Devuelve `true` si el evento fue consumido por la decoración SSD.
    pub fn handle_ssd_pointer_button(
        &mut self,
        point: Point<f64, Logical>,
        button_code: u32,
        serial: Serial,
    ) -> bool {
        if button_code != 0x110 || self.popup_grab_active() {
            return false;
        }
        let Some((window, loc, hit, _, _, _)) = self.ssd_titlebar_under(point) else {
            return false;
        };
        self.snap_layouts.close();

        let was_already_top = self
            .space
            .elements()
            .last()
            .map(|w| w == &window)
            .unwrap_or(false);
        if !was_already_top {
            self.space.raise_element(&window, true);
        }
        if let Some(surface) = window.wl_surface() {
            if let Some(keyboard) = self.seat.get_keyboard() {
                if keyboard.current_focus().as_ref() != Some(surface.as_ref()) {
                    keyboard.set_focus(self, Some(surface.clone().into_owned()), serial);
                    self.notify_active_app(Some(&surface));
                } else {
                    self.sync_window_activation(Some(surface.as_ref()));
                }
            }
        }

        let target_output = self
            .space
            .outputs()
            .find(|o| {
                self.space
                    .output_geometry(o)
                    .map(|g| g.to_f64().contains(point))
                    .unwrap_or(false)
            })
            .or_else(|| self.space.outputs().next())
            .cloned();
        let usable_zone = target_output
            .as_ref()
            .map(|o| self.usable_zone_for_output(o))
            .unwrap_or_else(|| Rectangle::new((0, 32).into(), (1920, 1000).into()));

        match hit {
            crate::ssd::SsdHit::Button(crate::ssd::SsdButton::Close) => {
                self.record_close_button_hint(&window);
                if let Some(toplevel) = window.toplevel() {
                    toplevel.send_close();
                } else if let Some(x11) = window.x11_surface() {
                    let _ = x11.close();
                }
                true
            }
            crate::ssd::SsdHit::Button(crate::ssd::SsdButton::Minimize) => {
                if let Some(toplevel) = window.toplevel().cloned() {
                    self.minimize_toplevel(&toplevel);
                }
                true
            }
            crate::ssd::SsdHit::Button(crate::ssd::SsdButton::Maximize) => {
                let is_maximized = window
                    .toplevel()
                    .map(|t| t.current_state().states.contains(XdgState::Maximized))
                    .or_else(|| window.x11_surface().map(|x| x.is_maximized()))
                    .unwrap_or(false);
                let mode = if is_maximized {
                    SnapMode::CenterRestore
                } else {
                    SnapMode::Maximize
                };
                snap_window(self, &window, mode, usable_zone);
                true
            }
            crate::ssd::SsdHit::Titlebar => {
                let now = Instant::now();
                let is_double_click = if let Some((ref prev_surf, prev_time, prev_pt)) =
                    self.ssd.last_titlebar_click
                {
                    window.wl_surface().as_deref() == Some(prev_surf)
                        && now.saturating_duration_since(prev_time) <= Duration::from_millis(400)
                        && (point.x - prev_pt.x).hypot(point.y - prev_pt.y) <= 10.0
                } else {
                    false
                };

                if is_double_click {
                    self.ssd.last_titlebar_click = None;
                    match self.dock_cfg.titlebar_double_click_action {
                        1 => {
                            if let Some(toplevel) = window.toplevel().cloned() {
                                self.minimize_toplevel(&toplevel);
                            }
                        }
                        2 => {}
                        _ => {
                            let is_maximized = window
                                .toplevel()
                                .map(|t| t.current_state().states.contains(XdgState::Maximized))
                                .or_else(|| window.x11_surface().map(|x| x.is_maximized()))
                                .unwrap_or(false);
                            let mode = if is_maximized {
                                SnapMode::CenterRestore
                            } else {
                                SnapMode::Maximize
                            };
                            snap_window(self, &window, mode, usable_zone);
                        }
                    }
                    return true;
                }

                if let Some(surf) = window.wl_surface() {
                    self.ssd.last_titlebar_click = Some((surf.into_owned(), now, point));
                }

                if let Some(pointer) = self.seat.get_pointer() {
                    let is_snapped = is_window_snapped(&window);
                    let start_data = smithay::input::pointer::GrabStartData {
                        focus: None,
                        button: button_code,
                        location: point,
                    };
                    let grab = crate::grabs::MoveSurfaceGrab {
                        start_data,
                        window: window.clone(),
                        initial_window_location: loc,
                        is_snapped,
                        has_dragged: false,
                        left_from: None,
                    };
                    self.ssd.grab_active = true;
                    self.moving_window_surface = window.wl_surface().map(|s| s.into_owned());
                    pointer.set_grab(self, grab, serial, smithay::input::pointer::Focus::Clear);
                }
                true
            }
        }
    }

    /// Limpia referencias a `WlSurface` que ya han sido destruidas para evitar fugas de memoria a lo largo de la sesión
    pub fn cleanup_stale_surfaces(&mut self) {
        use smithay::utils::IsAlive;
        self.ssd.retain_alive();
        self.window_restore_geometries.retain(|s, _| s.alive());
        self.snap_transitions.retain(|s, _| s.alive());
        self.snap_placements.retain(|s, _| s.alive());
        self.centered_transient_windows.retain(|s, _| s.alive());
        self.recenter_after_resize.retain(|s| s.alive());
        self.transient_resizes.retain(|s, _| s.alive());
        self.sheet_parents.retain(|s, p| s.alive() && p.alive());
        self.shields.retain(|s, _| s.alive());
        self.initially_placed_windows.retain(|s| s.alive());
        self.clamped_oversized_windows.retain(|s| s.alive());
        self.minimized_windows.retain(|s, _| s.alive());
        self.minimized_window_workspaces.retain(|s, _| s.alive());
        self.cached_close_snapshots.retain(|s, _| s.alive());
        self.ext_lock_surfaces.retain(|_, surf| surf.alive());
        self.malus_lock_layers.retain(|(_, layer)| layer.alive());
        self.workspaces.retain_alive();
        let dock_slots = &mut self.dock_slots;
        let minimized_thumbnails = &mut self.minimized_window_thumbnails;
        let minimized_windows = &self.minimized_windows;
        self.window_ids.retain(|s, win_id| {
            let alive = s.alive();
            if !alive {
                dock_slots.remove(win_id);
                if let Some(path) = minimized_thumbnails.remove(win_id) {
                    let _ = std::fs::remove_file(path);
                }
            } else if !minimized_windows.contains_key(s) {
                if let Some(path) = minimized_thumbnails.remove(win_id) {
                    let _ = std::fs::remove_file(path);
                }
            }
            alive
        });
    }

    /// Determina la escala fraccionaria preferida para una superficie según el monitor en el que reside
    pub fn preferred_scale_for_surface(&self, surface: &WlSurface) -> f64 {
        let window = self.window_for_surface(surface);
        self.preferred_scale_for_surface_with_window(surface, window.as_ref())
    }

    pub fn preferred_scale_for_surface_with_window(
        &self,
        surface: &WlSurface,
        window: Option<&smithay::desktop::Window>,
    ) -> f64 {
        if let Some(window) = window {
            if let Some(win_loc) = self.space.element_location(window) {
                let win_geo = window.geometry();
                let center = Point::<i32, Logical>::from((
                    win_loc.x + (win_geo.size.w.max(1) / 2),
                    win_loc.y + (win_geo.size.h.max(1) / 2),
                ));
                for output in self.space.outputs() {
                    if let Some(geo) = self.space.output_geometry(output) {
                        if geo.contains(center) {
                            return output.current_scale().fractional_scale();
                        }
                    }
                }
                for output in self.space.outputs() {
                    if let Some(geo) = self.space.output_geometry(output) {
                        if geo.contains(win_loc) {
                            return output.current_scale().fractional_scale();
                        }
                    }
                }
            }
            if let Some(output) = self.space.outputs_for_element(window).first() {
                return output.current_scale().fractional_scale();
            }
        }

        for output in self.space.outputs() {
            let map = smithay::desktop::layer_map_for_output(output);
            if map
                .layer_for_surface(surface, smithay::desktop::WindowSurfaceType::all())
                .is_some()
            {
                return output.current_scale().fractional_scale();
            }
        }

        if let Some(output) = self.space.outputs().next() {
            output.current_scale().fractional_scale()
        } else {
            1.0
        }
    }

    /// Obtiene el monitor configurado como principal en `displays_cfg` (`primary = true`),
    /// o el primer monitor disponible en Space si no se encuentra configurado.
    pub fn primary_output_for_config(
        &self,
        displays_cfg: &malus_de_common::config::DisplaysConfig,
    ) -> Option<Output> {
        if let Some(primary_cfg) = displays_cfg.outputs.iter().find(|o| o.primary) {
            // 1. Por connector name
            if let Some(output) = self
                .space
                .outputs()
                .find(|o| o.name() == primary_cfg.connector)
            {
                return Some(output.clone());
            }
            // 2. Por descripción o modelo
            if let Some(output) = self.space.outputs().find(|o| {
                let desc = o.description();
                desc.contains(&primary_cfg.name) || desc.contains(&primary_cfg.connector)
            }) {
                return Some(output.clone());
            }
            // 3. Por geometría
            if let Some(output) = self.space.outputs().find(|o| {
                if let Some(geo) = self.space.output_geometry(o) {
                    geo.loc.x == primary_cfg.x && geo.loc.y == primary_cfg.y
                } else {
                    false
                }
            }) {
                return Some(output.clone());
            }
        }
        self.space.outputs().next().cloned()
    }

    /// Obtiene el monitor configurado como principal (`primary = true en DisplaysConfig`),
    /// o el primer monitor disponible en Space si no se encuentra configurado.
    pub fn primary_output(&self) -> Option<Output> {
        let displays_cfg = malus_de_common::config::DisplaysConfig::load();
        self.primary_output_for_config(&displays_cfg)
    }

    /// Reubica de inmediato las capas principales del shell (`malus-top-bar` y
    /// `malus-dock`) al monitor principal definido en `displays_cfg`.
    pub fn relocate_primary_shell_layers_for_config(
        &mut self,
        displays_cfg: &malus_de_common::config::DisplaysConfig,
        preserved_layers: Vec<smithay::desktop::LayerSurface>,
    ) -> bool {
        let Some(primary_output) = self.primary_output_for_config(displays_cfg) else {
            for layer in preserved_layers {
                layer.layer_surface().send_close();
            }
            return false;
        };

        let outputs: Vec<Output> = self.space.outputs().cloned().collect();
        let mut to_move: Vec<(Output, smithay::desktop::LayerSurface)> = Vec::new();
        for output in &outputs {
            if output == &primary_output {
                continue;
            }
            let map = layer_map_for_output(output);
            for layer in map.layers() {
                if is_primary_shell_layer_namespace(layer.namespace()) {
                    to_move.push((output.clone(), layer.clone()));
                }
            }
        }

        if to_move.is_empty() && preserved_layers.is_empty() {
            return false;
        }

        for (old_output, layer) in &to_move {
            let mut old_map = layer_map_for_output(old_output);
            old_map.unmap_layer(layer);
            smithay::wayland::compositor::with_surface_tree_downward(
                layer.wl_surface(),
                (),
                |_, _, _| smithay::wayland::compositor::TraversalAction::DoChildren(()),
                |wl_surf, _, _| {
                    old_output.leave(wl_surf);
                },
                |_, _, _| true,
            );
        }

        let target_scale = primary_output.current_scale().fractional_scale();
        let mut moved_layers: Vec<smithay::desktop::LayerSurface> = to_move
            .into_iter()
            .map(|(_, l)| l)
            .chain(preserved_layers)
            .collect();

        {
            let mut new_map = layer_map_for_output(&primary_output);
            for layer in &mut moved_layers {
                if layer.namespace() == "malus-top-bar" {
                    layer.layer_surface().with_pending_state(|s| {
                        s.size = None;
                    });
                }
                if let Err(err) = new_map.map_layer(layer) {
                    tracing::warn!(
                        "⚠️ No se pudo reubicar layer '{}' en '{}': {:?}",
                        layer.namespace(),
                        primary_output.name(),
                        err
                    );
                }
            }
            new_map.arrange();
            for layer in &moved_layers {
                smithay::wayland::compositor::with_surface_tree_downward(
                    layer.wl_surface(),
                    (),
                    |_, _, _| smithay::wayland::compositor::TraversalAction::DoChildren(()),
                    |wl_surf, states, _| {
                        primary_output.enter(wl_surf);
                        with_fractional_scale(states, |fs| {
                            fs.set_preferred_scale(target_scale);
                        });
                    },
                    |_, _, _| true,
                );
                layer.layer_surface().send_configure();
            }
        }

        tracing::info!(
            "🖥 Capas principales (Dock / Top Bar / Switcher) trasladadas a '{}'",
            primary_output.name()
        );
        true
    }

    pub fn relocate_primary_shell_layers(&mut self) -> bool {
        let displays_cfg = malus_de_common::config::DisplaysConfig::load();
        self.relocate_primary_shell_layers_for_config(&displays_cfg, Vec::new())
    }

    /// Migra ventanas y puntero que hayan quedado fuera de las salidas activas tras desconectar
    /// un monitor, reubicándolos dentro del área útil del monitor primario y sincronizando escala.
    pub fn migrate_orphaned_windows_and_pointer(&mut self) {
        let active_geos: Vec<Rectangle<i32, Logical>> = self
            .space
            .outputs()
            .filter_map(|o| self.space.output_geometry(o))
            .collect();
        if active_geos.is_empty() {
            return;
        }
        let Some(target_output) = self
            .primary_output()
            .or_else(|| self.space.outputs().next().cloned())
        else {
            return;
        };
        let Some(target_geo) = self.space.output_geometry(&target_output) else {
            return;
        };
        let usable = self.usable_zone_for_output(&target_output);

        let windows: Vec<_> = self.space.elements().cloned().collect();
        for win in windows {
            let Some(win_loc) = self.space.element_location(&win) else {
                continue;
            };
            let geo = win.geometry();
            let center = Point::<i32, Logical>::from((
                win_loc.x + geo.loc.x + geo.size.w.max(1) / 2,
                win_loc.y + geo.loc.y + geo.size.h.max(1) / 2,
            ));
            let on_active_output = active_geos.iter().any(|g| g.contains(center));
            if !on_active_output {
                let ssd_top = if window_uses_ssd(&win) {
                    crate::ssd::SSD_TITLEBAR_HEIGHT
                } else {
                    0
                };
                let max_bounds = max_window_size_in_usable_zone(usable, ssd_top);
                let target_size = clamp_size_to_bounds(geo.size, max_bounds);
                let centered_loc =
                    centered_window_location(usable, Rectangle::new(geo.loc, target_size), ssd_top);
                self.space.map_element(win.clone(), centered_loc, false);

                if let Some(wl_surf) = win.wl_surface() {
                    if let Some(entry) = self.window_restore_geometries.get_mut(wl_surf.as_ref()) {
                        *entry = (centered_loc, target_size);
                    }
                    let new_scale = self.preferred_scale_for_surface(&wl_surf);
                    smithay::wayland::compositor::with_states(&wl_surf, |states| {
                        smithay::wayland::fractional_scale::with_fractional_scale(states, |fs| {
                            fs.set_preferred_scale(new_scale);
                        });
                    });
                }
                if let Some(toplevel) = win.toplevel() {
                    let needs_resize = target_size.w != geo.size.w || target_size.h != geo.size.h;
                    toplevel.with_pending_state(|s| {
                        s.bounds = Some(max_bounds);
                        if needs_resize {
                            s.size = Some(target_size);
                        }
                    });
                    toplevel.send_configure();
                } else if let Some(x11) = win.x11_surface() {
                    let _ = x11.configure(Some(Rectangle::new(centered_loc, target_size)));
                }
            }
        }

        // Evitar que ventanas minimizadas en el monitor desconectado se restauren fuera de pantalla
        for (win, prev_loc) in self.minimized_windows.values_mut() {
            let geo = win.geometry();
            let center = Point::<i32, Logical>::from((
                prev_loc.x + geo.loc.x + geo.size.w.max(1) / 2,
                prev_loc.y + geo.loc.y + geo.size.h.max(1) / 2,
            ));
            if !active_geos.iter().any(|g| g.contains(center)) {
                let ssd_top = if window_uses_ssd(win) {
                    crate::ssd::SSD_TITLEBAR_HEIGHT
                } else {
                    0
                };
                let max_bounds = max_window_size_in_usable_zone(usable, ssd_top);
                let target_size = clamp_size_to_bounds(geo.size, max_bounds);
                *prev_loc =
                    centered_window_location(usable, Rectangle::new(geo.loc, target_size), ssd_top);
            }
        }

        let ptr_outside = self
            .last_pointer_location
            .is_none_or(|loc| !active_geos.iter().any(|g| g.to_f64().contains(loc)));
        if ptr_outside {
            let center = target_geo.loc.to_f64() + (target_geo.size.to_f64() / 2.0);
            self.last_pointer_location = Some(center);
            if let Some(pointer) = self.seat.get_pointer() {
                let serial = smithay::utils::SERIAL_COUNTER.next_serial();
                pointer.motion(
                    self,
                    None,
                    &smithay::input::pointer::MotionEvent {
                        location: center,
                        serial,
                        time: 0,
                    },
                );
                pointer.frame(self);
            }
        }
    }

    /// Determina si un monitor dado corresponde a la pantalla principal del entorno.
    pub fn is_primary_output(&self, output: &Output) -> bool {
        self.primary_output().as_ref() == Some(output)
    }

    /// Calcula la zona utilizable global (en coordenadas de Space) para un monitor dado
    pub fn usable_zone_for_output(&self, output: &Output) -> Rectangle<i32, Logical> {
        let layer_map = smithay::desktop::layer_map_for_output(output);
        self.usable_zone_from_layer_map(output, &layer_map)
    }

    /// Calcula la zona utilizable reutilizando un `LayerMap` ya bloqueado.
    pub fn usable_zone_from_layer_map(
        &self,
        output: &Output,
        layer_map: &smithay::desktop::LayerMap,
    ) -> Rectangle<i32, Logical> {
        let output_geo = self.space.output_geometry(output).unwrap_or_default();
        let zone = layer_map.non_exclusive_zone();

        // En Malus DE, la Top Bar solo existe en la pantalla primaria.
        // Reserva al menos su alto (igual al de la barra de macOS) salvo que la
        // Top Bar esté mapeada con `exclusive_zone = 0` (modo de ocultación
        // automática) para permitir que las ventanas lleguen al borde superior.
        let is_primary = self.is_primary_output(output);
        let top_bar_auto_hide = layer_map
            .layers()
            .find(|layer| layer.namespace() == "malus-top-bar")
            .is_some_and(|layer| {
                smithay::wayland::compositor::with_states(layer.wl_surface(), |states| {
                    let mut guard = states
                        .cached_state
                        .get::<smithay::wayland::shell::wlr_layer::LayerSurfaceCachedState>();
                    matches!(
                        guard.current().exclusive_zone,
                        smithay::wayland::shell::wlr_layer::ExclusiveZone::Neutral
                    )
                })
            });
        let top_bar_min_height = if is_primary && !top_bar_auto_hide {
            malus_de_common::config::TOP_BAR_HEIGHT
        } else {
            0
        };
        let top_offset = if zone.size.w > 0 && zone.size.h > 0 {
            if is_primary {
                zone.loc.y.max(top_bar_min_height)
            } else {
                zone.loc.y
            }
        } else {
            top_bar_min_height
        };

        let has_dock = layer_map
            .layers()
            .any(|layer| is_dock_namespace(&layer.namespace()));
        let headroom = if has_dock {
            self.dock_blur_headroom.max(0)
        } else {
            0
        };

        let width = if zone.size.w > 0 {
            zone.size.w
        } else {
            output_geo.size.w
        };

        let raw_height = if zone.size.h > 0 {
            zone.size.h - (top_offset - zone.loc.y).max(0)
        } else {
            output_geo.size.h - top_offset
        };
        let usable_height = (raw_height + headroom)
            .min(output_geo.size.h - top_offset)
            .max(100);

        Rectangle::new(
            (
                output_geo.loc.x + zone.loc.x.max(0),
                output_geo.loc.y + top_offset,
            )
                .into(),
            (width, usable_height).into(),
        )
    }

    /// Determina la pantalla (Output) de origen donde reside principalmente una ventana.
    /// Prioriza el monitor con mayor área de intersección física con la ventana (incluyendo SSD),
    /// seguido del monitor que contiene su centro o su posición actual, o la última posición del puntero.
    pub fn origin_output_for_window(&self, window: &smithay::desktop::Window) -> Option<Output> {
        let win_loc = self.space.element_location(window).unwrap_or_default();
        let win_geo = window.geometry();
        let ssd_top = if window_uses_ssd(window) {
            crate::ssd::SSD_TITLEBAR_HEIGHT
        } else {
            0
        };
        let outputs: Vec<(Output, Rectangle<i32, Logical>)> = self
            .space
            .outputs()
            .filter_map(|o| self.space.output_geometry(o).map(|g| (o.clone(), g)))
            .collect();

        if let Some(output) = resolve_origin_output_from_bounds(
            &outputs,
            win_loc,
            win_geo.size,
            ssd_top,
            self.last_pointer_location,
        ) {
            return Some(output);
        }

        // 5. Fallback a la lista de monitores de Smithay o monitor primario
        self.space
            .outputs_for_element(window)
            .into_iter()
            .next()
            .or_else(|| self.primary_output())
    }

    /// Determina si hay al menos una ventana maximizada visible sobre un monitor específico.
    pub fn has_maximized_window_on_output(&self, output: &Output) -> bool {
        if self.space.output_geometry(output).is_none() {
            return false;
        }
        for window in self.space.elements() {
            let is_maximized = window
                .toplevel()
                .map(|t| t.with_pending_state(|p| p.states.contains(XdgState::Maximized)))
                .unwrap_or_else(|| {
                    window
                        .x11_surface()
                        .map(|x| x.is_maximized())
                        .unwrap_or(false)
                });
            if is_maximized && self.origin_output_for_window(window).as_ref() == Some(output) {
                return true;
            }
        }
        false
    }

    /// Determina si hay una ventana en pantalla completa visible sobre un monitor específico.
    pub fn has_fullscreen_window_on_output(&self, output: &Output) -> bool {
        let Some(_output_geo) = self.space.output_geometry(output) else {
            return false;
        };
        // Apartada, no tapa la barra ni el Dock.
        if self.show_desktop.is_open() {
            return false;
        }
        for window in self.space.elements() {
            let is_fullscreen = window
                .toplevel()
                .map(|t| t.current_state().states.contains(XdgState::Fullscreen))
                .unwrap_or_else(|| {
                    window
                        .x11_surface()
                        .map(|x| x.is_fullscreen())
                        .unwrap_or(false)
                });
            if is_fullscreen {
                // La ventana en pantalla completa debe pertenecer estrictamente a este monitor específico.
                // Usamos `origin_output_for_window` para que una ventana en pantalla completa en un monitor
                // secundario nunca oculte la Top Bar ni el Dock del monitor principal por rozar bordes limítrofes.
                if self.origin_output_for_window(window).as_ref() == Some(output) {
                    return true;
                }
            }
        }
        false
    }

    /// Asegura que una ventana (que no esté en pantalla completa) nunca ocupe el espacio de la Top Bar.
    /// Si su coordenada Y es menor que la parte inferior de la Top Bar del monitor donde reside,
    /// ajusta su posición atómicamente para que su barra de título quede completamente visible.
    pub fn ensure_window_below_topbar(&mut self, window: &smithay::desktop::Window) {
        let is_fullscreen = window
            .toplevel()
            .map(|t| t.current_state().states.contains(XdgState::Fullscreen))
            .or_else(|| window.x11_surface().map(|s| s.is_fullscreen()))
            .unwrap_or(false);

        if is_fullscreen {
            return;
        }

        if let Some(loc) = self.space.element_location(window) {
            if let Some(output) = self.origin_output_for_window(window) {
                if !self.is_primary_output(&output) {
                    return;
                }
                let usable_zone = self.usable_zone_for_output(&output);
                let ssd_top = if window_uses_ssd(window) {
                    crate::ssd::SSD_TITLEBAR_HEIGHT
                } else {
                    0
                };
                let min_y = usable_zone.loc.y + ssd_top;
                if loc.y < min_y {
                    let clamped = Point::from((loc.x, min_y));
                    self.space.map_element(window.clone(), clamped, false);
                }
            }
        }
    }
}

/// Resuelve el monitor de origen a partir de la geometría cliente, barra SSD y última posición del puntero,
/// sin acceder al `Mutex<PointerInternal>` de Smithay (seguro bajo `PointerGrab`).
pub fn resolve_origin_output_from_bounds(
    outputs: &[(Output, Rectangle<i32, Logical>)],
    win_loc: Point<i32, Logical>,
    win_size: Size<i32, Logical>,
    ssd_top: i32,
    last_pointer_location: Option<Point<f64, Logical>>,
) -> Option<Output> {
    let win_rect = Rectangle::new(
        Point::from((win_loc.x, win_loc.y - ssd_top)),
        Size::from((win_size.w, win_size.h + ssd_top)),
    );

    // 1. Monitor con mayor área de solapamiento (cliente + barra SSD superior)
    let mut best_output = None;
    let mut max_area = 0i64;
    for (output, out_geo) in outputs {
        if let Some(intersection) = win_rect.intersection(*out_geo) {
            let area = intersection.size.w as i64 * intersection.size.h as i64;
            if area > max_area {
                max_area = area;
                best_output = Some(output.clone());
            }
        }
    }
    if best_output.is_some() {
        return best_output;
    }

    // 2. Monitor que contiene el centro de la ventana
    let center = Point::from((
        win_rect.loc.x + win_rect.size.w / 2,
        win_rect.loc.y + win_rect.size.h / 2,
    ));
    for (output, out_geo) in outputs {
        if out_geo.contains(center) {
            return Some(output.clone());
        }
    }

    // 3. Monitor que contiene la esquina superior izquierda (cliente o barra SSD)
    let ssd_top_left = Point::from((win_loc.x, win_loc.y - ssd_top));
    for (output, out_geo) in outputs {
        if out_geo.contains(win_loc) || (ssd_top > 0 && out_geo.contains(ssd_top_left)) {
            return Some(output.clone());
        }
    }

    // 4. Monitor de la última posición conocida del puntero (sin bloquear `PointerHandle`)
    if let Some(cur_loc) = last_pointer_location {
        for (output, out_geo) in outputs {
            if out_geo.to_f64().contains(cur_loc) {
                return Some(output.clone());
            }
        }
    }

    None
}

impl CompositorHandler for MalusState {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        if let Some(state) = client.get_data::<ClientState>() {
            &state.compositor_state
        } else if let Some(xwayland) = client.get_data::<smithay::xwayland::XWaylandClientData>() {
            &xwayland.compositor_state
        } else {
            panic!("Cliente Wayland sin CompositorClientState registrado")
        }
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        // Este hook se registra al crearse la `wl_surface`, antes que el `pre_commit_hook` de
        // `WlrLayerShellState` en Smithay 0.7.0. Si el cliente ya destruyó su
        // `zwlr_layer_surface_v1` (como hace GTK4 4.24 + gtk4-layer-shell al cerrar ventanas
        // mediante `destroy` seguido de `attach(null) + commit`), Smithay reinicia el estado
        // pendiente a tamaño `(0, 0)` sin anclajes y dispara un falso `Error::InvalidSize` que
        // mata la conexión Wayland del cliente (p. ej. `malus-de-notifications`).
        smithay::wayland::compositor::add_pre_commit_hook::<Self, _>(
            surface,
            |_state, _dh, surface| {
                smithay::wayland::compositor::with_states(surface, |states| {
                    let role_destroyed = states
                        .data_map
                        .get::<LayerRoleDestroyedMarker>()
                        .is_some_and(|marker| marker.0.load(Ordering::Acquire));
                    if role_destroyed {
                        let mut cached = states
                            .cached_state
                            .get::<smithay::wayland::shell::wlr_layer::LayerSurfaceCachedState>();
                        let pending = cached.pending();
                        if pending.size.w == 0 {
                            pending.size.w = 1;
                        }
                        if pending.size.h == 0 {
                            pending.size.h = 1;
                        }
                    }
                });
            },
        );
    }

    fn destroyed(&mut self, surface: &WlSurface) {
        self.colors.remove(surface);
    }

    fn commit(&mut self, surface: &WlSurface) {
        self.colors.commit(surface);
        let mut matched_outputs: Vec<String> = Vec::new();
        for output in self.space.outputs() {
            let layer_map = smithay::desktop::layer_map_for_output(output);
            if layer_map.layers().any(|l| l.wl_surface() == surface) {
                matched_outputs.push(output.name());
            };
        }
        for (out_name, ls) in &self.ext_lock_surfaces {
            if ls.wl_surface() == surface {
                matched_outputs.push(out_name.clone());
            }
        }

        let (is_buffer_removed, has_new_buffer) =
            smithay::wayland::compositor::with_states(surface, |states| {
                let mut guard = states
                    .cached_state
                    .get::<smithay::wayland::compositor::SurfaceAttributes>();
                let current = guard.current();
                (
                    matches!(
                        current.buffer,
                        Some(smithay::wayland::compositor::BufferAssignment::Removed)
                    ),
                    matches!(
                        current.buffer,
                        Some(smithay::wayland::compositor::BufferAssignment::NewBuffer(_))
                    ),
                )
            });
        if is_buffer_removed {
            if let Some(ctx_id) = self.renderer_context_id.clone() {
                if let Some(win) = self.window_for_surface(surface) {
                    if is_root_window_surface(&win, surface)
                        && self.space.element_location(&win).is_some()
                    {
                        if let Some(root_surf) = win.wl_surface() {
                            if !self.cached_close_snapshots.contains_key(root_surf.as_ref()) {
                                let layers = crate::black_hole::capture_surface_tree_snapshot(
                                    root_surf.as_ref(),
                                    ctx_id,
                                );
                                if !layers.is_empty() {
                                    self.cached_close_snapshots
                                        .insert(root_surf.into_owned(), (layers, Instant::now()));
                                }
                            }
                        }
                    }
                }
            }
        }

        smithay::backend::renderer::utils::on_commit_buffer_handler::<Self>(surface);
        self.popups.commit(surface);

        // Superficie de cursor: GTK cambia de imagen (flecha ↔ texto…) moviendo el hotspot con
        // `wl_surface.offset` en vez de repetir `set_cursor`. Smithay no lo aplica solo: sin esto
        // el hotspot se quedaba viejo y la punta dibujada no coincidía con el punto que pulsa
        // (los botones del semáforo «no respondían» hasta mover la ventana y reentrar).
        smithay::wayland::compositor::with_states(surface, |states| {
            let Some(cursor) = states
                .data_map
                .get::<smithay::input::pointer::CursorImageSurfaceData>()
            else {
                return;
            };
            let delta = states
                .cached_state
                .get::<smithay::wayland::compositor::SurfaceAttributes>()
                .current()
                .buffer_delta
                .take();
            if let Some(delta) = delta {
                cursor.lock().unwrap().hotspot -= delta;
            }
        });

        if self.dnd_icon.as_ref() == Some(surface) {
            self.dnd_icon_cache_dirty = true;
            let delta = smithay::wayland::compositor::with_states(surface, |states| {
                states
                    .cached_state
                    .get::<smithay::wayland::compositor::SurfaceAttributes>()
                    .current()
                    .buffer_delta
                    .take()
            });
            if let Some(delta) = delta {
                self.dnd_icon_offset += delta;
            }
        }
        if has_new_buffer
            && self
                .dnd_drop_hold
                .as_ref()
                .is_some_and(|(target, _, started)| {
                    target == surface && started.elapsed() >= std::time::Duration::from_millis(4)
                })
        {
            self.clear_dnd_icon();
        }

        let window = self.window_for_surface(surface);
        if matched_outputs.is_empty() {
            if let Some(ref win) = window {
                for output in self.space.outputs_for_element(win) {
                    matched_outputs.push(output.name());
                }
            }
        }
        if smithay::wayland::compositor::get_role(surface)
            == Some(smithay::wayland::seat::CURSOR_IMAGE_ROLE)
        {
            self.cursor_commit_counter = self.cursor_commit_counter.wrapping_add(1);
        } else if !matched_outputs.is_empty() && !self.expose.active {
            for out_name in matched_outputs {
                self.bump_output_commit_counter(&out_name);
            }
        } else {
            self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
        }

        // Sincronizar escala fraccionaria preferida según el monitor físico en el que reside la superficie
        let preferred_scale =
            self.preferred_scale_for_surface_with_window(surface, window.as_ref());
        smithay::wayland::compositor::with_states(surface, |states| {
            smithay::wayland::fractional_scale::with_fractional_scale(states, |fractional_scale| {
                fractional_scale.set_preferred_scale(preferred_scale);
            });
        });

        // Si es una ventana regular en Space, actualizamos sus dimensiones internas únicamente para esa ventana.
        // Solo el commit de la superficie raíz del toplevel debe evaluar colocación inicial, transients o topbar;
        // los commits de popups (menús contextuales) o subsurfaces pertenecen a `window_for_surface` vía `with_surfaces`,
        // pero nunca deben recentrar la ventana padre.
        if let Some(window) = window {
            window.on_commit();
            if is_root_window_surface(&window, surface) {
                if let Some(trans) = self.snap_transitions.get_mut(surface) {
                    trans.on_client_commit(window.geometry().size, Instant::now());
                }
                let is_shield = self.adopt_shield(surface);
                if let Some(toplevel) = window.toplevel().filter(|_| !is_shield) {
                    let sheet_parent = self.sheet_parent_for(surface, &window);
                    let is_system_action_confirmation = toplevel.parent().is_some()
                        || sheet_parent.is_some()
                        || is_system_action_confirmation_surface(surface);
                    let geometry = window.geometry();
                    // Redimensionado a mano (agarre de un borde): manda el agarre. Recentrar o
                    // animar aquí peleaba con él en cada commit y la hoja temblaba. Al soltar
                    // (primer commit sin `Resizing`) vuelve al centro con un desplazamiento.
                    let is_user_resizing = toplevel
                        .current_state()
                        .states
                        .contains(XdgState::Resizing);
                    if is_system_action_confirmation && is_user_resizing {
                        self.centered_transient_windows.remove(surface);
                        self.recenter_after_resize.insert(surface.clone());
                    } else if is_system_action_confirmation
                        && self.centered_transient_windows.get(surface)
                            != Some(&(geometry.loc, geometry.size))
                    {
                        if !self.hold_transient_resize(surface, &window, sheet_parent.is_some()) {
                            self.center_transient(surface, &window, sheet_parent);
                        }
                    } else if !is_system_action_confirmation
                        && !self.initially_placed_windows.contains(surface)
                        && geometry.size.w > 1
                        && geometry.size.h > 1
                    {
                        let states = &toplevel.current_state().states;
                        let is_snapped_state = states.contains(XdgState::Maximized)
                            || states.contains(XdgState::Fullscreen)
                            || states.contains(XdgState::TiledLeft)
                            || states.contains(XdgState::TiledRight)
                            || states.contains(XdgState::TiledTop)
                            || states.contains(XdgState::TiledBottom);
                        if self.auto_tiling_enabled && is_window_tileable(self, &window) {
                            self.initially_placed_windows.insert(surface.clone());
                            self.place_new_window_with_auto_tiling(&window);
                        } else if is_window_snapped(&window)
                            || is_snapped_state
                            || self.snap_transitions.contains_key(surface)
                            || self.minimized_windows.contains_key(surface)
                        {
                            self.initially_placed_windows.insert(surface.clone());
                        } else {
                            // Las ventanas secundarias se colocan junto al puntero que las invocó.
                            let anchor = self.secondary_window_anchor(surface);
                            let saved_pos = if anchor.is_some() {
                                anchor
                            } else if toplevel.parent().is_none() {
                                app_id_for_surface(surface)
                                    .and_then(|id| self.get_saved_window_position(&id))
                            } else {
                                None
                            };
                            let output = saved_pos
                                .and_then(|pt| {
                                    self.space
                                        .outputs()
                                        .find(|o| {
                                            self.space
                                                .output_geometry(o)
                                                .is_some_and(|g| g.contains(pt))
                                        })
                                        .cloned()
                                })
                                .or_else(|| self.origin_output_for_window(&window))
                                .or_else(|| self.primary_output());
                            if let Some(output) = output {
                                let usable = self.usable_zone_for_output(&output);
                                let ssd_top = if window_uses_ssd(&window) {
                                    crate::ssd::SSD_TITLEBAR_HEIGHT
                                } else {
                                    0
                                };
                                let max_bounds = max_window_size_in_usable_zone(usable, ssd_top);
                                if (geometry.size.w > max_bounds.w || geometry.size.h > max_bounds.h)
                                    && !self.clamped_oversized_windows.contains(surface)
                                {
                                    let clamped = clamp_size_to_bounds(geometry.size, max_bounds);
                                    tracing::info!(
                                        "📐 [commit] Ventana excede el área útil ({:?} > {:?}); acotando a {:?}",
                                        geometry.size,
                                        max_bounds,
                                        clamped
                                    );
                                    self.clamped_oversized_windows.insert(surface.clone());
                                    toplevel.with_pending_state(|s| {
                                        s.bounds = Some(max_bounds);
                                        s.size = Some(clamped);
                                    });
                                    toplevel.send_configure();
                                    let provisional_loc = if let Some(anchor) = anchor {
                                        adjacent_window_location(usable, geometry, ssd_top, anchor)
                                    } else {
                                        clamped_or_centered_window_location(
                                            usable, geometry, ssd_top, saved_pos,
                                        )
                                    };
                                    self.space
                                        .map_element(window.clone(), provisional_loc, true);
                                } else {
                                    let target_loc = if let Some(anchor) = anchor {
                                        adjacent_window_location(usable, geometry, ssd_top, anchor)
                                    } else {
                                        clamped_or_centered_window_location(
                                            usable, geometry, ssd_top, saved_pos,
                                        )
                                    };
                                    self.space.map_element(window.clone(), target_loc, true);
                                    self.initially_placed_windows.insert(surface.clone());
                                }
                            }
                        }
                    }
                }

                let is_currently_snapped = is_window_snapped(&window);

                if !is_currently_snapped {
                    self.ensure_window_below_topbar(&window);
                }

                if !is_currently_snapped && !self.snap_transitions.contains_key(surface) {
                    let geo = window.geometry();
                    let loc = self.space.element_location(&window).unwrap_or_default();
                    if geo.size.w > 150 && geo.size.h > 150 {
                        self.window_restore_geometries
                            .insert(surface.clone(), (loc, geo.size));
                    }
                }
            }
        }

        // Si la superficie pertenece a una Layer Surface (Top Bar, Dock, Notificaciones, etc.)
        let outputs: Vec<_> = self.space.outputs().cloned().collect();
        let target_output = outputs.into_iter().find(|o| {
            let map = smithay::desktop::layer_map_for_output(o);
            map.layer_for_surface(surface, smithay::desktop::WindowSurfaceType::all())
                .is_some()
        });

        if let Some(output) = target_output {
            let mut should_focus_overlay = None;
            let zone_changed = {
                let mut map = smithay::desktop::layer_map_for_output(&output);
                let prev_zone = map.non_exclusive_zone();
                map.arrange();
                let changed = map.non_exclusive_zone() != prev_zone;
                // El Dock secundario de esta pantalla pudo moverse o cambiar de tamaño.
                if self.secondary_dock_cache.contains_key(&output.name())
                    || map
                        .layer_for_surface(surface, smithay::desktop::WindowSurfaceType::TOPLEVEL)
                        .is_some_and(|l| l.namespace() == "malus-dock-secondary")
                {
                    self.cache_secondary_dock_from_map(&output, &map);
                }

                if let Some(layer) =
                    map.layer_for_surface(surface, smithay::desktop::WindowSurfaceType::TOPLEVEL)
                {
                    let initial_configure_sent =
                        smithay::wayland::compositor::with_states(layer.wl_surface(), |states| {
                            states
                                .data_map
                                .get::<smithay::wayland::shell::wlr_layer::LayerSurfaceData>()
                                .map(|d| d.lock().unwrap().initial_configure_sent)
                                .unwrap_or(false)
                        });
                    if !initial_configure_sent {
                        tracing::info!("📤 Enviando initial configure a layer surface");
                        layer.layer_surface().send_configure();
                    } else {
                        layer.layer_surface().send_pending_configure();
                    }
                    let kb_interactivity = layer.cached_state().keyboard_interactivity;
                    if should_auto_focus_overlay_layer(
                        layer.layer(),
                        kb_interactivity,
                        layer.namespace(),
                        !initial_configure_sent,
                    ) {
                        should_focus_overlay = Some(layer.wl_surface().clone());
                    }
                }
                changed
            };

            if zone_changed && self.auto_tiling_enabled {
                self.relayout_auto_tiling();
            }

            if let Some(focus_surf) = should_focus_overlay {
                let already_focused = self
                    .seat
                    .get_keyboard()
                    .and_then(|kb| kb.current_focus())
                    .as_ref()
                    == Some(&focus_surf);
                if !already_focused {
                    let serial = smithay::utils::SERIAL_COUNTER.next_serial();
                    self.set_keyboard_focus_with_sync(Some(focus_surf), serial);
                }
            }
        }
    }
}

impl BufferHandler for MalusState {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl ShmHandler for MalusState {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl DmabufHandler for MalusState {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        self.pending_dmabuf_imports.push((dmabuf, notifier));
    }
}

impl MalusState {
    /// Importa en el renderer los DMA-BUFs recién solicitados por clientes Wayland y notifica el resultado.
    pub fn process_pending_dmabuf_imports(
        &mut self,
        renderer: &mut impl smithay::backend::renderer::ImportDma,
    ) -> bool {
        if self.pending_dmabuf_imports.is_empty() {
            return false;
        }
        for (dmabuf, notifier) in self.pending_dmabuf_imports.drain(..) {
            match renderer.import_dmabuf(&dmabuf, None) {
                Ok(_) => {
                    let _ = notifier.successful::<Self>();
                }
                Err(err) => {
                    tracing::warn!("⚠️ Falló importación DMA-BUF en renderer GPU: {:?}", err);
                    notifier.failed();
                }
            }
        }
        true
    }
}

impl SeatHandler for MalusState {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        let dh = &self.display_handle;
        let client = focused.and_then(|s| {
            dh.get_client(smithay::reexports::wayland_server::Resource::id(s))
                .ok()
        });
        let is_regular_window = focused.and_then(|s| self.window_for_surface(s)).is_some();
        if focused.is_none() || is_regular_window {
            let focused_pid = client.as_ref().and_then(|client| {
                let credentials = client.get_credentials(dh).ok()?;
                (credentials.uid == rustix::process::getuid().as_raw()).then_some(credentials.pid)
            });
            self.focus_cpu_priority.set_focused_pid(focused_pid);
        }
        set_data_device_focus(dh, seat, client.clone());
        set_primary_focus(dh, seat, client);
        self.text_inputs.set_focus(focused);
        self.pointer_focus_changed();

        if focused.is_none() {
            self.cursor_status = smithay::input::pointer::CursorImageStatus::default_named();
        }

        // Actualizar el estado Activated de las ventanas cuyo foco haya cambiado realmente
        self.update_topbar_preserved_window(focused);
        self.sync_window_activation(focused);
    }
    fn cursor_image(
        &mut self,
        _seat: &Seat<Self>,
        image: smithay::input::pointer::CursorImageStatus,
    ) {
        // IMPORTANTE: Nunca invocar métodos de `PointerHandle` (`is_grabbed`, `current_location`, etc.)
        // aquí porque Smithay llama a `SeatHandler::cursor_image` desde `PointerInternal::motion` /
        // `PointerTarget::replace` mientras el `Mutex<PointerInternal>` ya está bloqueado en el mismo hilo.
        if self.ssd.grab_active || self.ssd.cursor_override || self.screenshot_ui.is_open() {
            return;
        }
        self.cursor_status = image;
    }
}

impl SelectionHandler for MalusState {
    type SelectionUserData = ();
}

impl DataDeviceHandler for MalusState {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl PrimarySelectionHandler for MalusState {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary_selection_state
    }
}

impl DataControlHandler for MalusState {
    fn data_control_state(&self) -> &DataControlState {
        &self.data_control_state
    }
}

impl ClientDndGrabHandler for MalusState {
    fn started(
        &mut self,
        source: Option<smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource>,
        icon: Option<WlSurface>,
        _seat: Seat<Self>,
    ) {
        tracing::info!("✨ [DnD] Drag iniciado con icono: {}", icon.is_some());
        self.desktop_drag_changed(true);
        self.shelf_drag_started(source.as_ref());
        self.dnd_drop_hold = None;
        self.dnd_icon = icon.clone();
        self.dnd_icon_offset = Point::from((0, 0));
        self.dnd_icon_cache = None;
        self.dnd_icon_cache_dirty = icon.is_some();
        if let Some(ref surf) = icon {
            let delta = smithay::wayland::compositor::with_states(surf, |states| {
                states
                    .cached_state
                    .get::<smithay::wayland::compositor::SurfaceAttributes>()
                    .current()
                    .buffer_delta
                    .take()
            });
            if let Some(delta) = delta {
                self.dnd_icon_offset += delta;
            }
        }
    }

    fn dropped(&mut self, target: Option<WlSurface>, validated: bool, _seat: Seat<Self>) {
        tracing::info!("✨ [DnD] Drag finalizado");
        self.desktop_drag_changed(false);
        self.shelf_drag_ended();
        if validated {
            if let (Some(target_surf), true) = (target, self.dnd_icon.is_some()) {
                // Smithay invoca `dropped` desde PointerGrab::button con PointerInternal bloqueado;
                // consultar `last_pointer_location` evita deadlock re-entrante en `seat.get_pointer()`.
                let drop_loc = self.last_pointer_location.unwrap_or_default();
                self.dnd_drop_hold = Some((target_surf, drop_loc, Instant::now()));
                return;
            }
        }
        self.clear_dnd_icon();
    }
}

impl MalusState {
    pub fn clear_dnd_icon(&mut self) {
        self.dnd_icon = None;
        self.dnd_icon_offset = Point::from((0, 0));
        self.dnd_drop_hold = None;
        self.dnd_icon_cache = None;
        self.dnd_icon_cache_dirty = false;
        self.dnd_icon_glass = None;
    }

    /// Cristal del control que se arrastra, con el icono en `loc` (px lógicos de la salida).
    pub fn dnd_icon_glass_scene(
        &self,
        loc: Point<f64, Logical>,
        scale: f64,
    ) -> Option<crate::cc_glass::Scene> {
        let region = self.dnd_icon_glass?;
        if !self.cc_glass_ready {
            return None;
        }
        let at = (loc + self.dnd_icon_offset.to_f64()).to_physical(scale).to_i32_round();
        crate::cc_glass::Scene::dragged(at, region, scale, 1.0)
    }

    pub fn active_dnd_icon_draw_location(&mut self) -> Option<Point<f64, Logical>> {
        if let Some((_, drop_loc, started)) = self.dnd_drop_hold {
            if started.elapsed() >= std::time::Duration::from_millis(200) {
                self.clear_dnd_icon();
                return None;
            }
            if self.dnd_icon.as_ref().is_some_and(|s| s.alive()) || self.dnd_icon_cache.is_some() {
                return Some(drop_loc);
            }
            self.clear_dnd_icon();
            return None;
        }
        let is_dnd_alive = self.dnd_icon.as_ref().map(|s| s.alive()).unwrap_or(false);
        if !is_dnd_alive {
            if self.dnd_icon.is_some() {
                self.clear_dnd_icon();
            }
            return None;
        }
        self.seat.get_pointer().map(|p| p.current_location())
    }
}

impl ServerDndGrabHandler for MalusState {
    fn send(&mut self, _mime_type: String, _fd: OwnedFd, _seat: Seat<Self>) {}
}

impl OutputHandler for MalusState {}

impl XdgShellHandler for MalusState {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let _ = self.get_or_assign_window_id(surface.wl_surface());
        tracing::info!("✨ Nueva ventana XDG Toplevel recibida y mapeada en Space!");
        let target_output = self
            .seat
            .get_pointer()
            .map(|p| p.current_location())
            .and_then(|loc| {
                self.space
                    .outputs()
                    .find(|o| {
                        self.space
                            .output_geometry(o)
                            .map(|g| g.to_f64().contains(loc))
                            .unwrap_or(false)
                    })
                    .cloned()
            })
            .or_else(|| self.primary_output());

        let usable_zone = if let Some(ref output) = target_output {
            output.enter(surface.wl_surface());
            let scale = output.current_scale().fractional_scale();
            smithay::wayland::compositor::with_states(surface.wl_surface(), |states| {
                with_fractional_scale(states, |fractional_scale| {
                    fractional_scale.set_preferred_scale(scale);
                });
            });
            self.usable_zone_for_output(output)
        } else {
            Rectangle::new((0, 36).into(), (1920, 1044).into())
        };

        let window = smithay::desktop::Window::new_wayland_window(surface.clone());
        window.set_activated(true);

        let max_bounds = max_window_size_in_usable_zone(usable_zone, 0);

        // Si tenemos un tamaño y/o posición recordados para esta aplicación, aplicarlos acotados al área útil;
        // si es la primera vez que se abre, se centra en pantalla y elige su tamaño natural sin exceder `bounds`.
        // Las ventanas secundarias de una app ya abierta (p. ej. "Obtener información") no heredan
        // la geometría de la ventana principal: usan su tamaño natural y se abren junto al puntero.
        let is_secondary_toplevel =
            surface.parent().is_none() && self.has_other_window_for_same_app(surface.wl_surface());
        let (initial_size, saved_pos) = if surface.parent().is_none() && !is_secondary_toplevel {
            let app_id = app_id_for_surface(surface.wl_surface());
            let size = app_id
                .as_deref()
                .and_then(|id| self.get_saved_window_size(id))
                .map(|saved| clamp_size_to_bounds(saved, max_bounds));
            let pos = app_id
                .as_deref()
                .and_then(|id| self.get_saved_window_position(id));
            (size, pos)
        } else {
            (None, None)
        };

        let anchor = if surface.parent().is_none() {
            self.secondary_window_anchor(surface.wl_surface())
        } else {
            None
        };

        let spawn_usable = anchor
            .or(saved_pos)
            .and_then(|pt| {
                self.space.outputs().find_map(|o| {
                    let g = self.space.output_geometry(o)?;
                    g.contains(pt).then(|| self.usable_zone_for_output(o))
                })
            })
            .unwrap_or(usable_zone);

        let spawn_rect =
            Rectangle::from_size(initial_size.unwrap_or_else(|| Size::from((400, 300))));
        let spawn_loc = if let Some(anchor) = anchor {
            adjacent_window_location(spawn_usable, spawn_rect, 0, anchor)
        } else {
            clamped_or_centered_window_location(spawn_usable, spawn_rect, 0, saved_pos)
        };

        surface.with_pending_state(|state| {
            state.states.set(smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State::Activated);
            use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
            // Preferir decoraciones del lado del cliente (CSD) nativas estilo Gnome por defecto.
            // Solo las ventanas que soliciten explícitamente ServerSide recibirán SSD.
            state.decoration_mode = Some(Mode::ClientSide);
            state.bounds = Some(max_bounds);
            if let Some(size) = initial_size {
                tracing::info!("📐 [State] Aplicando tamaño de ventana recordado a nueva ventana: {:?}", size);
                state.size = Some(size);
            }
        });
        surface.send_configure();
        self.space.map_element(window, spawn_loc, true);
        let prev_layer_focus = self
            .seat
            .get_keyboard()
            .and_then(|kb| kb.current_focus())
            .and_then(|prev| self.desktop_focus_of(&prev));
        if let Some(layer_surf) = prev_layer_focus {
            self.toplevel_return_layer_focus
                .insert(surface.wl_surface().clone(), layer_surf);
        }
        let serial = smithay::utils::SERIAL_COUNTER.next_serial();
        if let Some(kb) = self.seat.get_keyboard() {
            self.focus_before_toplevel = Some((surface.wl_surface().clone(), kb.current_focus()));
            kb.set_focus(self, Some(surface.wl_surface().clone()), serial);
        }
        self.notify_running_apps();
        self.notify_active_app(Some(surface.wl_surface()));
    }

    fn new_popup(&mut self, surface: PopupSurface, positioner: PositionerState) {
        tracing::trace!("✨ [XdgShell] Nueva PopupSurface recibida; registrando en PopupManager");
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        if self.popups.find_popup(surface.wl_surface()).is_none() {
            if let Err(err) = self.popups.track_popup(PopupKind::Xdg(surface.clone())) {
                tracing::warn!("⚠️ Error al registrar popup en PopupManager: {:?}", err);
            }
        }
        if surface.get_parent_surface().is_some() {
            if let Err(err) = surface.send_configure() {
                tracing::warn!("⚠️ Error al enviar configure a popup: {:?}", err);
            }
        }
        if !self
            .active_popups
            .iter()
            .any(|p| p.wl_surface() == surface.wl_surface())
        {
            self.active_popups.push(surface);
        }
    }

    fn grab(&mut self, surface: PopupSurface, seat: WlSeat, serial: Serial) {
        tracing::info!(
            "🎯 [XdgShell] grab request recibido para popup surface: {:?}",
            smithay::reexports::wayland_server::Resource::id(surface.wl_surface())
        );
        self.popup_grab_requested.insert(surface.wl_surface().clone());
        if !self
            .active_popups
            .iter()
            .any(|p| p.wl_surface() == surface.wl_surface())
        {
            self.active_popups.push(surface.clone());
        }

        let kind = PopupKind::Xdg(surface.clone());
        let root = match find_popup_root_surface(&kind) {
            Ok(root) => root,
            Err(err) => {
                tracing::warn!("⚠️ No se encontró root surface para popup grab: {:?}", err);
                return;
            }
        };

        let Some(seat) = Seat::<Self>::from_resource(&seat) else {
            tracing::warn!("⚠️ No se pudo resolver Seat desde WlSeat para popup grab");
            return;
        };

        let parent_surface = surface.get_parent_surface();
        if let Some(mut existing_grab) = self.popup_grab.clone() {
            if parent_surface.as_ref() == Some(&root) {
                let _ = existing_grab.ungrab(smithay::desktop::PopupUngrabStrategy::All);
                self.popup_grab = None;
            } else {
                while existing_grab.current_grab().as_ref() != parent_surface.as_ref() {
                    let before = existing_grab.current_grab();
                    let _ = existing_grab.ungrab(smithay::desktop::PopupUngrabStrategy::Topmost);
                    if existing_grab.current_grab() == before {
                        let _ = existing_grab.ungrab(smithay::desktop::PopupUngrabStrategy::All);
                        self.popup_grab = None;
                        break;
                    }
                }
            }
        }
        self.popups.cleanup();

        match self.popups.grab_popup::<Self>(root, kind, &seat, serial) {
            Ok(popup_grab) => {
                if let Some(keyboard) = seat.get_keyboard() {
                    keyboard.set_grab(self, PopupKeyboardGrab::new(&popup_grab), serial);
                }
                if let Some(pointer) = seat.get_pointer() {
                    pointer.set_grab(
                        self,
                        crate::grabs::RearmablePopupPointerGrab::new(&popup_grab),
                        serial,
                        smithay::input::pointer::Focus::Keep,
                    );
                    self.popup_pointer_serial = Some(serial);
                }
                self.popup_grab = Some(popup_grab);
                tracing::info!(
                    "✅ [XdgShell] Popup grab (teclado + puntero) establecido exitosamente"
                );
            }
            Err(err) => {
                tracing::warn!(
                    "⚠️ Error al registrar popup grab en PopupManager: {:?}",
                    err
                );
            }
        }
    }

    fn popup_destroyed(&mut self, surface: PopupSurface) {
        tracing::trace!("🗑️ [XdgShell] Popup surface destruida");
        let surf = surface.wl_surface();
        self.active_popups.retain(|p| p.wl_surface() != surf);
        let was_dock_popup = find_popup_root_surface(&PopupKind::Xdg(surface.clone()))
            .is_ok_and(|root| self.dock_layer_surfaces.iter().any(|s| s == &root));
        if let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(surface.clone())) {
            let _ = PopupManager::dismiss_popup(&root, &PopupKind::Xdg(surface));
        }
        if was_dock_popup {
            let still_has_dock_popup = self.active_popups.iter().any(|p| {
                p.alive()
                    && find_popup_root_surface(&PopupKind::Xdg(p.clone()))
                        .is_ok_and(|root| self.dock_layer_surfaces.iter().any(|s| s == &root))
            });
            // tracing::info!(
                // "🫧 [dock-stack] popup destruido: quedan_dock={still_has_dock_popup} open={} closing={:?}",
                // self.dock_folder_popup_open,
                // self.dock_folder_popup_closing.map(|(t, _)| t.elapsed())
            // );
            if !still_has_dock_popup {
                self.dock_folder_popup_lost_at = self
                    .dock_folder_popup_open
                    .then(|| (Instant::now(), self.dock_folder_popup_frameless));
                self.dock_folder_popup_open = false;
                self.dock_folder_popup_frameless = false;
                self.dock_folder_popup_closing = None;
            }
        }
        self.popups.cleanup();
        self.refresh_popup_grab();
        self.restore_focus_from_topbar_if_idle();
    }

    fn move_request(&mut self, surface: ToplevelSurface, seat: WlSeat, serial: Serial) {
        tracing::info!(
            "🖱️ [XdgShell] move_request recibido del cliente: serial={:?}",
            serial
        );
        let Some(seat) = Seat::<Self>::from_resource(&seat) else {
            return;
        };
        let Some(pointer) = seat.get_pointer() else {
            return;
        };

        if !pointer.has_grab(serial) {
            tracing::warn!(
                "⚠️ [XdgShell] move_request rechazado: el puntero no tiene un grab con este serial"
            );
            return;
        }

        let Some(start_data) = pointer.grab_start_data() else {
            tracing::warn!("⚠️ [XdgShell] move_request ignorado: no hay clic activo de ratón (evitando bloqueo del puntero)");
            return;
        };

        // Al arrastrar una pantalla de Tiempo en pantalla se mueve la ventana que tapa.
        let covered = self.covered_by(surface.wl_surface());
        let Some(window) = self.window_for_surface(covered.as_ref().unwrap_or(surface.wl_surface())) else {
            tracing::warn!("⚠️ [XdgShell] move_request: no se encontró ventana para la superficie");
            return;
        };

        let is_snapped = is_window_snapped(&window);

        let initial_window_location = self.space.element_location(&window).unwrap_or_default();

        let grab = crate::grabs::MoveSurfaceGrab {
            start_data,
            window: window.clone(),
            initial_window_location,
            is_snapped,
            has_dragged: false,
            left_from: None,
        };

        self.space.raise_element(&window, true);
        self.ssd.grab_active = true;
        self.moving_window_surface = window.wl_surface().map(|s| s.into_owned());
        pointer.set_grab(self, grab, serial, smithay::input::pointer::Focus::Clear);
        tracing::info!(
            "✅ [XdgShell] MoveSurfaceGrab activado exitosamente para arrastre por título!"
        );
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        seat: WlSeat,
        serial: Serial,
        edges: ResizeEdge,
    ) {
        tracing::info!(
            "📐 [XdgShell] resize_request recibido del cliente: edges={:?}",
            edges
        );
        let Some(seat) = Seat::from_resource(&seat) else {
            return;
        };
        let Some(pointer) = seat.get_pointer() else {
            return;
        };

        if !pointer.has_grab(serial) {
            tracing::warn!(
                "⚠️ resize_request rechazado: el puntero no tiene un grab con este serial"
            );
            return;
        }

        let Some(window) = self.window_for_surface(surface.wl_surface()) else {
            return;
        };

        let is_maximized_or_snapped = is_window_snapped(&window);

        if is_maximized_or_snapped {
            tracing::info!("⚠️ [XdgShell] resize_request ignorado: la ventana está maximizada, a pantalla completa o anclada");
            return;
        }

        let Some(start_data) = resize_grab_start_data(&pointer) else {
            return;
        };

        let initial_window_location = self.space.element_location(&window).unwrap_or_default();
        let initial_window_size = window.geometry().size;

        let grab = crate::grabs::ResizeSurfaceGrab {
            start_data,
            window: window.clone(),
            edges,
            initial_window_location,
            initial_window_size,
            last_window_size: initial_window_size,
        };

        self.space.raise_element(&window, true);
        self.ssd.grab_active = true;
        self.ssd.cursor_override = true;
        self.cursor_status = smithay::input::pointer::CursorImageStatus::Named(
            crate::grabs::cursor_icon_for_resize_edge(edges),
        );
        pointer.set_grab(self, grab, serial, smithay::input::pointer::Focus::Clear);
        tracing::info!(
            "✅ [XdgShell] ResizeSurfaceGrab activado exitosamente para redimensión de ventana!"
        );
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            let geometry = positioner.get_geometry();
            state.geometry = geometry;
            state.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        let _ = surface.send_repositioned(token);
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        tracing::info!("🪟 [XdgShell] maximize_request recibido del cliente");
        let Some(window) = self.window_for_surface(surface.wl_surface()) else {
            return;
        };
        let output = self
            .origin_output_for_window(&window)
            .or_else(|| self.primary_output());

        if let Some(output) = output {
            let usable_zone = self.usable_zone_for_output(&output);
            snap_window(self, &window, SnapMode::Maximize, usable_zone);
        }
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        tracing::info!("🪟 [XdgShell] unmaximize_request recibido del cliente");
        let surf = surface.wl_surface();
        let Some(window) = self.window_for_surface(surf) else {
            return;
        };
        let output = self
            .origin_output_for_window(&window)
            .or_else(|| self.primary_output());

        if let Some(output) = output {
            let usable_zone = self.usable_zone_for_output(&output);
            snap_window(self, &window, SnapMode::CenterRestore, usable_zone);
        }
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, requested_output: Option<WlOutput>) {
        tracing::info!("🖥️ [XdgShell] fullscreen_request recibido del cliente");
        let Some(window) = self.window_for_surface(surface.wl_surface()) else {
            tracing::warn!("⚠️ fullscreen_request ignorado: no se encontró la ventana");
            return;
        };
        // Siempre respetar la pantalla de origen donde reside la ventana para que los vídeos
        // o aplicaciones en pantalla completa no salten arbitrariamente al monitor primario.
        let output = self
            .origin_output_for_window(&window)
            .or_else(|| requested_output.as_ref().and_then(Output::from_resource))
            .or_else(|| self.primary_output());
        let Some(output) = output else {
            tracing::warn!("⚠️ fullscreen_request ignorado: no hay una pantalla disponible");
            return;
        };
        let Some(output_geometry) = self.space.output_geometry(&output) else {
            tracing::warn!(
                "⚠️ fullscreen_request ignorado: no se pudo obtener la geometría de pantalla"
            );
            return;
        };

        let Some(toplevel) = window.toplevel() else {
            return;
        };
        let states = &toplevel.current_state().states;
        if !states.contains(XdgState::Fullscreen) {
            if let Some(surface) = window.wl_surface() {
                let geometry = window.geometry();
                let loc = self.space.element_location(&window).unwrap_or_default();
                self.window_restore_geometries
                    .insert(surface.into_owned(), (loc, geometry.size));
            }
        }

        toplevel.with_pending_state(|state| {
            state.size = Some(output_geometry.size);
            unset_snap_states(state);
            state.states.set(XdgState::Fullscreen);
        });
        self.space
            .map_element(window.clone(), output_geometry.loc, true);
        self.space.raise_element(&window, true);
        toplevel.send_configure();
        self.notify_running_apps();
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        tracing::info!("🖥️ [XdgShell] unfullscreen_request recibido del cliente");
        let surf = surface.wl_surface();
        let Some(window) = self.window_for_surface(surf) else {
            tracing::warn!("⚠️ unfullscreen_request ignorado: no se encontró la ventana");
            return;
        };
        let Some(toplevel) = window.toplevel() else {
            return;
        };
        let is_fullscreen = toplevel.current_state().states.contains(XdgState::Fullscreen)
            || toplevel.with_pending_state(|state| state.states.contains(XdgState::Fullscreen));
        if !is_fullscreen {
            // GTK lo pide también al empezar a arrastrar una ventana maximizada: no hay nada que
            // restaurar, solo contestar. Un tamaño aplazado saldrá a su hora.
            if !self.deferred_snap_configures.contains(toplevel) {
                toplevel.send_configure();
            }
            return;
        }
        let output = self
            .origin_output_for_window(&window)
            .or_else(|| self.primary_output());
        let restore = self.window_restore_geometries.get(surf).copied();
        let (location, size) = if let Some((saved_loc, saved_size)) = restore {
            // Asegurar que la posición restaurada permanezca dentro del monitor actual
            // donde el usuario estaba visualizando la ventana a pantalla completa.
            let output_geo = output.as_ref().and_then(|o| self.space.output_geometry(o));
            let loc = if let Some(geo) = output_geo {
                if geo.contains(saved_loc) {
                    saved_loc
                } else {
                    Point::from((geo.loc.x + 80, geo.loc.y + 60))
                }
            } else {
                saved_loc
            };
            (loc, Some(saved_size))
        } else if let Some(ref output) = output {
            let output_geometry = self.space.output_geometry(output).unwrap_or_default();
            (
                Point::from((output_geometry.loc.x + 80, output_geometry.loc.y + 60)),
                None,
            )
        } else {
            (
                self.space.element_location(&window).unwrap_or_default(),
                None,
            )
        };

        toplevel.with_pending_state(|state| {
            state.size = size;
            state.states.unset(XdgState::Fullscreen);
        });
        self.space.map_element(window.clone(), location, true);
        self.space.raise_element(&window, true);
        toplevel.send_configure();
        self.notify_running_apps();
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        self.minimize_toplevel(&surface);
    }

    fn parent_changed(&mut self, surface: ToplevelSurface) {
        // Una hoja que recibe su padre exacto (xdg-foreign) después de colocarse con la
        // heurística se vuelve a centrar en el siguiente commit sobre la ventana correcta.
        let surf = surface.wl_surface();
        if self.sheet_parents.contains_key(surf) {
            self.sheet_parents.remove(surf);
            self.centered_transient_windows.remove(surf);
        }
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        tracing::info!("🗑️ [XdgShell] Ventana toplevel destruida");
        self.snap_layouts.close();
        let surf = surface.wl_surface();
        if self.shield_destroyed(surf) {
            return;
        }
        self.transient_resizes.remove(surf);
        self.centered_transient_windows.remove(surf);
        self.sheet_parents.remove(surf);
        self.initially_placed_windows.remove(surf);
        self.clamped_oversized_windows.remove(surf);
        self.secondary_window_anchors.remove(surf);

        let window = self
            .space
            .elements()
            .find(|w| w.toplevel() == Some(&surface) || w.wl_surface().as_deref() == Some(surf))
            .cloned();

        // Guardar el tamaño final no maximizado/no tiled de la aplicación.
        // Las ventanas secundarias no sobrescriben la geometría de la principal.
        // Las hojas (panel Abrir/Guardar) tampoco: su tamaño lo decide el panel.
        // Ni las de tamaño fijo: la pantalla de inicio de GIMP comparte `app_id` con su ventana
        // principal, se cierra justo antes de que esta se abra y le dejaba su tamaño.
        let is_fixed_size = window
            .as_ref()
            .is_some_and(crate::snap_layouts::window_is_fixed_size);
        if surface.parent().is_none()
            && !is_fixed_size
            && !self.has_other_window_for_same_app(surf)
        {
            if let Some(id) = app_id_for_surface(surf)
                .filter(|id| !is_sheet_identifier(&id.to_lowercase()))
            {
                let states = &surface.current_state().states;
                let is_snapped = states.contains(XdgState::Maximized)
                    || states.contains(XdgState::TiledLeft)
                    || states.contains(XdgState::TiledRight)
                    || states.contains(XdgState::TiledTop)
                    || states.contains(XdgState::TiledBottom)
                    || states.contains(XdgState::Fullscreen);

                if !is_snapped {
                    if let Some(ref win) = window {
                        let geo = win.geometry();
                        if geo.size.w >= 200 && geo.size.h >= 200 {
                            let vis_loc = self.space.element_location(win).map(|loc| loc + geo.loc);
                            tracing::info!(
                                "💾 Recordando geometría de ventana para {}: size={:?}, pos={:?}",
                                id,
                                geo.size,
                                vis_loc
                            );
                            self.save_app_window_geometry(&id, geo.size, vis_loc);
                        }
                    }
                } else if let Some((saved_loc, saved_size)) =
                    self.window_restore_geometries.get(surf).copied()
                {
                    if saved_size.w >= 200 && saved_size.h >= 200 {
                        let vis_loc = window
                            .as_ref()
                            .map(|w| saved_loc + w.geometry().loc)
                            .or(Some(saved_loc));
                        tracing::info!(
                            "💾 Recordando geometría previa no maximizada para {}: size={:?}, pos={:?}",
                            id,
                            saved_size,
                            vis_loc
                        );
                        self.save_app_window_geometry(&id, saved_size, vis_loc);
                    }
                }
            }
        }

        if let Some(ref win) = window {
            let states = &surface.current_state().states;
            let is_fullscreen = states.contains(XdgState::Fullscreen);
            let is_active = states.contains(XdgState::Activated)
                || self
                    .seat
                    .get_keyboard()
                    .and_then(|k| k.current_focus())
                    .as_ref()
                    == Some(surf);
            self.enqueue_black_hole_for_closing_window(win, surf, is_fullscreen, is_active);
        } else {
            self.close_button_hints.remove(surf);
            self.cached_close_snapshots.remove(surf);
            self.close_button_hints
                .retain(|_, (_, at, _)| at.elapsed() < std::time::Duration::from_secs(10));
        }

        self.window_restore_geometries.remove(surf);
        self.snap_transitions.remove(surf);
        self.minimized_windows.remove(surf);
        self.minimized_window_workspaces.remove(surf);
        let removed_from_ws = self.workspaces.remove_surface(surf);
        if let Some(window_id) = self.window_ids.remove(surf) {
            self.dock_slots.remove(&window_id);
            self.remove_minimized_thumbnail(window_id);
            if self.active_screen_recording.as_ref().is_some_and(|s| s.window_id == Some(window_id)) {
                self.stop_screen_recording();
            }
        }
        self.active_animations.retain(|a| &a.surface != surf);
        self.notify_minimized_windows();

        if let Some(window) = window.or(removed_from_ws) {
            self.space.unmap_elem(&window);
            if self.expose.active {
                self.refresh_expose_layout();
            }
            tracing::info!("🧹 Ventana desmapeada de Space tras destruirse");
        } else {
            tracing::warn!("⚠️ No se encontró la ventana en Space al destruir toplevel");
        }

        let return_desktop = self.toplevel_return_layer_focus.remove(surf);
        let return_layer_focus = return_desktop
            .as_ref()
            .map(|d| d.surface.clone())
            .filter(|s| s.alive() && self.is_desktop_focusable_layer_surface(s));
        // El escritorio tenía el foco, pero su ventana se ocultó por estar vacío.
        let hidden_desktop = return_desktop
            .filter(|_| return_layer_focus.is_none())
            .map(|d| d.output);
        let destroyed_is_quicklook = app_id_for_surface(surf)
            .as_deref()
            .map(str::to_lowercase)
            .is_some_and(|lower| is_quicklook_identifier(&lower));

        self.space.refresh();
        if self.auto_tiling_enabled {
            self.relayout_auto_tiling();
        }

        let serial = smithay::utils::SERIAL_COUNTER.next_serial();
        // Se cierra porque se ha abierto otro Quick Look: el foco ya es del nuevo.
        let newer_quicklook = self
            .seat
            .get_keyboard()
            .and_then(|kb| kb.current_focus())
            .filter(|focus| {
                destroyed_is_quicklook
                    && focus != surf
                    && self.space.elements().any(|w| {
                        w.wl_surface().as_deref() == Some(focus) && is_quicklook_window(w)
                    })
            });
        let (_next_win, next_surface) = if newer_quicklook.is_some() {
            (None, newer_quicklook)
        } else if destroyed_is_quicklook {
            if let Some(layer_surf) = return_layer_focus {
                (None, Some(layer_surf))
            } else if hidden_desktop.is_some() {
                (None, None)
            } else {
                let next_win = self.space.elements().rev().next().cloned();
                let next_surface = next_win
                    .as_ref()
                    .and_then(|w| w.wl_surface().map(|s| s.into_owned()))
                    .or_else(|| self.desktop_icons_focus_surface());
                (next_win, next_surface)
            }
        } else {
            let next_win = self.space.elements().rev().next().cloned();
            let next_surface = next_win
                .as_ref()
                .and_then(|w| w.wl_surface().map(|s| s.into_owned()))
                .or(return_layer_focus);
            (next_win, next_surface)
        };
        let nothing_focused = next_surface.is_none();
        self.set_keyboard_focus_with_sync(next_surface, serial);
        if let (true, Some(output)) = (nothing_focused, hidden_desktop) {
            self.focus_desktop_when_shown(output);
        }

        if let Some(pointer) = self.seat.get_pointer() {
            if pointer.is_grabbed() {
                pointer.unset_grab(self, serial, 0);
            }
            let loc = pointer.current_location();
            let new_target = self
                .window_under(loc)
                .and_then(|(win, win_loc)| {
                    let local_point = loc - win_loc.to_f64();
                    win.surface_under(local_point, smithay::desktop::WindowSurfaceType::all())
                        .map(|(s, sub_loc)| (s, (win_loc + sub_loc).to_f64()))
                })
                .or_else(|| {
                    self.space.outputs().find_map(|output| {
                        let output_geo = self.space.output_geometry(output)?;
                        if !output_geo.to_f64().contains(loc) {
                            return None;
                        }
                        let output_local = loc - output_geo.loc.to_f64();
                        let layer_map = smithay::desktop::layer_map_for_output(output);
                        let layer = layer_map
                            .layer_under(Layer::Bottom, output_local)
                            .or_else(|| layer_map.layer_under(Layer::Background, output_local))?;
                        let geo = layer_map.layer_geometry(layer)?;
                        let local = output_local - geo.loc.to_f64();
                        layer
                            .surface_under(local, smithay::desktop::WindowSurfaceType::TOPLEVEL)
                            .map(|(s, sub_loc)| (s, (output_geo.loc + geo.loc + sub_loc).to_f64()))
                    })
                });
            let motion_serial = smithay::utils::SERIAL_COUNTER.next_serial();
            pointer.motion(
                self,
                new_target,
                &smithay::input::pointer::MotionEvent {
                    location: loc,
                    serial: motion_serial,
                    time: 0,
                },
            );
            pointer.frame(self);
            tracing::info!("🧹 Foco de puntero resincronizado tras destruirse ventana");
        }

        self.notify_running_apps();
        let focused = self.seat.get_keyboard().and_then(|kb| kb.current_focus());
        self.notify_active_app(focused.as_ref());
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        if self.adopt_shield(surface.wl_surface()) {
            return;
        }
        if surface.parent().is_none() {
            if let Some(id) = app_id_for_surface(surface.wl_surface()) {
                use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
                let pending_or_current_ssd = surface.current_state().decoration_mode
                    == Some(Mode::ServerSide)
                    || surface.with_pending_state(|s| s.decoration_mode == Some(Mode::ServerSide));
                let has_other_same_browser_window = is_browser_identifier(&id)
                    && self.space.elements().any(|w| {
                        w.wl_surface().as_deref() != Some(surface.wl_surface())
                            && w.wl_surface()
                                .and_then(|s| app_id_for_surface(s.as_ref()))
                                .is_some_and(|other_id| other_id == id)
                    });
                let is_browser_ssd_popup = pending_or_current_ssd && has_other_same_browser_window;
                // Solo la ventana principal de la app restaura la geometría guardada.
                let is_secondary_window = self.has_other_window_for_same_app(surface.wl_surface());
                // Las hojas eligen su tamaño (Guardar compacto o expandido) y se centran en
                // la ventana padre: nada de tamaño recordado.
                let is_sheet = is_sheet_identifier(&id.to_lowercase());
                if !is_browser_ssd_popup && !is_secondary_window && !is_sheet {
                    if let Some(saved) = self.get_saved_window_size(&id) {
                        let win_opt = self.window_for_surface(surface.wl_surface());
                        let cur_geo = win_opt.as_ref().map(|w| w.geometry());
                        let is_unconfigured = cur_geo
                            .map(|g| g.size.w <= 200 || g.size.h <= 200)
                            .unwrap_or(true);
                        if is_unconfigured {
                            let output = win_opt
                                .as_ref()
                                .and_then(|w| self.origin_output_for_window(w))
                                .or_else(|| self.primary_output());
                            let usable = output
                                .as_ref()
                                .map(|o| self.usable_zone_for_output(o))
                                .unwrap_or_else(|| Rectangle::new((0, 36).into(), (1920, 1044).into()));
                            let ssd_top = win_opt
                                .as_ref()
                                .filter(|w| window_uses_ssd(w))
                                .map(|_| crate::ssd::SSD_TITLEBAR_HEIGHT)
                                .unwrap_or(0);
                            let max_bounds = max_window_size_in_usable_zone(usable, ssd_top);
                            let clamped = clamp_size_to_bounds(saved, max_bounds);
                            tracing::info!(
                                "📐 [app_id_changed] Aplicando tamaño recordado para {}: {:?}",
                                id,
                                clamped
                            );
                            self.initially_placed_windows.remove(surface.wl_surface());
                            surface.with_pending_state(|state| {
                                state.bounds = Some(max_bounds);
                                state.size = Some(clamped);
                            });
                            surface.send_configure();
                        }
                    }
                }
            }
        }
        self.notify_running_apps();
        let focused = self.seat.get_keyboard().and_then(|kb| kb.current_focus());
        if focused.as_ref() == Some(surface.wl_surface()) {
            self.notify_active_app(Some(surface.wl_surface()));
        }
    }

    fn title_changed(&mut self, surface: ToplevelSurface) {
        self.notify_running_apps();
        let focused = self.seat.get_keyboard().and_then(|kb| kb.current_focus());
        if focused.as_ref() == Some(surface.wl_surface()) {
            self.notify_active_app(Some(surface.wl_surface()));
        }
    }
}

impl WlrLayerShellHandler for MalusState {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        output: Option<WlOutput>,
        _layer: Layer,
        namespace: String,
    ) {
        tracing::info!("✨ Nueva Layer Surface recibida: namespace={}", namespace);
        smithay::wayland::compositor::with_states(surface.wl_surface(), |states| {
            if let Some(marker) = states.data_map.get::<LayerRoleDestroyedMarker>() {
                marker.0.store(false, Ordering::Release);
            } else {
                states
                    .data_map
                    .insert_if_missing_threadsafe(|| LayerRoleDestroyedMarker(AtomicBool::new(false)));
            }
        });
        // Las capas `malus-…` reciben trato especial (barra, dock, bloqueo…): solo se aceptan de
        // un binario de Malus, y `malus-lock` solo del de bloqueo (ADR 0024, A2).
        let layer_client = self
            .display_handle
            .get_client(smithay::reexports::wayland_server::Resource::id(
                surface.wl_surface(),
            ))
            .ok();
        let layer_allowed = layer_client.as_ref().is_some_and(|client| {
            crate::client_trust::may_create_layer(&self.display_handle, client, &namespace)
        });
        if !layer_allowed {
            tracing::warn!(
                "🚨 [SECURITY] Rechazada capa '{}' de un cliente que no es un componente de Malus",
                namespace
            );
            surface.send_close();
            return;
        }
        if namespace == "malus-lock" {
            let layer_client_pid = self
                .display_handle
                .get_client(smithay::reexports::wayland_server::Resource::id(
                    surface.wl_surface(),
                ))
                .ok()
                .and_then(|c| c.get_credentials(&self.display_handle).ok())
                .map(|cred| cred.pid);
            if let (Some(expected_pid), Some(got_pid)) =
                (self.ext_lock_client_pid, layer_client_pid)
            {
                if expected_pid != got_pid {
                    tracing::warn!(
                        "🚨 [SECURITY] Rechazada capa 'malus-lock' no autorizada del PID {} (esperado {})",
                        got_pid,
                        expected_pid
                    );
                    surface.send_close();
                    return;
                }
            }
            self.snap_layouts.close();
            self.dismiss_app_switcher_immediately();
            self.canopy.close();
            if self.expose.active {
                self.expose.active = false;
            }
            self.session_locked_flag.store(true, Ordering::SeqCst);
        }
        if is_top_bar_namespace(&namespace) {
            surface.with_pending_state(|state| {
                state.size = None;
            });
        }
        let output = output
            .as_ref()
            .and_then(Output::from_resource)
            .or_else(|| self.primary_output());

        if let Some(output) = output {
            output.enter(surface.wl_surface());
            let scale = output.current_scale().fractional_scale();
            smithay::wayland::compositor::with_states(surface.wl_surface(), |states| {
                with_fractional_scale(states, |fractional_scale| {
                    fractional_scale.set_preferred_scale(scale);
                });
            });
            let is_malus_lock = namespace == "malus-lock";
            let is_top_bar = is_top_bar_namespace(&namespace);
            let is_dock = is_dock_namespace(&namespace);
            let is_secondary_dock = namespace == "malus-dock-secondary";
            let desktop_surface = smithay::desktop::LayerSurface::new(surface, namespace);
            if is_dock && self.any_dock_auto_hide() {
                self.sync_dock_auto_hide_state(true);
            }
            if is_malus_lock {
                self.malus_lock_layers
                    .push((output.clone(), desktop_surface.clone()));
            }
            if is_top_bar {
                let topbar_wl = desktop_surface.wl_surface().clone();
                if !self.topbar_layer_surfaces.iter().any(|s| s == &topbar_wl) {
                    self.topbar_layer_surfaces.push(topbar_wl);
                }
            }
            if is_dock {
                let dock_wl = desktop_surface.wl_surface().clone();
                if !self.dock_layer_surfaces.iter().any(|s| s == &dock_wl) {
                    self.dock_layer_surfaces.push(dock_wl);
                }
            }
            let mut map = layer_map_for_output(&output);
            if is_top_bar {
                // Asegurar que `malus-top-bar` se organice siempre antes que `malus-dock` en LayerMap
                // para que un Dock lateral no recorte ni desplace horizontalmente la Top Bar.
                let docked: Vec<_> = map
                    .layers()
                    .filter(|l| is_dock_namespace(&l.namespace()))
                    .cloned()
                    .collect();
                for d in &docked {
                    map.unmap_layer(d);
                }
                let _ = map.map_layer(&desktop_surface);
                for d in &docked {
                    let _ = map.map_layer(d);
                }
            } else {
                let _ = map.map_layer(&desktop_surface);
            }
            map.arrange();
            if is_secondary_dock {
                self.cache_secondary_dock_from_map(&output, &map);
            }
            drop(map);
            // Las ventanas minimizadas de esta pantalla pasan a su Dock.
            if is_secondary_dock {
                self.dock_auto_hide_secondary.remove(&output.name());
                self.notify_minimized_windows();
                self.sync_dock_auto_hide_state(true);
            }
        }
    }

    fn new_popup(
        &mut self,
        parent: LayerSurface,
        popup: smithay::wayland::shell::xdg::PopupSurface,
    ) {
        tracing::trace!(
            "✨ [LayerShell] Nuevo Popup para Layer Surface recibido; registrando en PopupManager"
        );
        // Superficie recreada de una burbuja de carpeta que sigue abierta: restaurar su estado.
        if let Some((lost_at, frameless)) = self.dock_folder_popup_lost_at.take() {
            let is_dock_parent = self
                .dock_layer_surfaces
                .iter()
                .any(|s| s == parent.wl_surface());
            if is_dock_parent && lost_at.elapsed() < DOCK_FOLDER_POPUP_RECREATE_GRACE {
                self.dock_folder_popup_open = true;
                self.dock_folder_popup_frameless = frameless;
            }
        }
        // El protocolo wlr-layer-shell exige que estos popups se creen con
        // `xdg_surface.get_popup` y padre `NULL`, y que después se asigne la layer
        // surface con `zwlr_layer_surface.get_popup`. Por eso, cuando
        // `XdgShellHandler::new_popup` se ejecutó todavía no había root surface y no
        // pudo acotar la geometría ni enviar el configure. Es aquí, con el padre ya
        // asignado, donde hay que acotarlo para que no se salga del escritorio.
        self.unconstrain_popup(&popup);
        if self.popups.find_popup(popup.wl_surface()).is_none() {
            if let Err(err) = self.popups.track_popup(PopupKind::Xdg(popup.clone())) {
                tracing::warn!(
                    "⚠️ Error al registrar layer popup en PopupManager: {:?}",
                    err
                );
            }
        }
        if let Err(err) = popup.send_configure() {
            tracing::warn!("⚠️ Error al enviar configure a layer popup: {:?}", err);
        }
        if !self
            .active_popups
            .iter()
            .any(|p| p.wl_surface() == popup.wl_surface())
        {
            self.active_popups.push(popup);
        }
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        use smithay::utils::IsAlive;
        tracing::info!("🗑️ [LayerShell] Layer surface destruida");
        let destroyed_wl = surface.wl_surface().clone();
        smithay::wayland::compositor::with_states(&destroyed_wl, |states| {
            if let Some(marker) = states.data_map.get::<LayerRoleDestroyedMarker>() {
                marker.0.store(true, Ordering::Release);
            } else {
                states
                    .data_map
                    .insert_if_missing_threadsafe(|| LayerRoleDestroyedMarker(AtomicBool::new(true)));
            }
        });
        self.malus_lock_layers
            .retain(|(_, layer)| layer.layer_surface() != &surface && layer.alive());
        self.topbar_layer_surfaces
            .retain(|wl| wl != &destroyed_wl && wl.alive());
        // Sus ventanas minimizadas vuelven al Dock principal (ver abajo).
        let mut was_secondary_dock = false;
        self.secondary_dock_cache.retain(|_, (wl, _)| {
            let gone = wl == &destroyed_wl || !wl.alive();
            if gone {
                was_secondary_dock = true;
            }
            !gone
        });
        self.dock_layer_surfaces
            .retain(|wl| wl != &destroyed_wl && wl.alive());
        self.session_locked_flag
            .store(self.is_session_locked(), Ordering::SeqCst);
        let mut notif_black_hole_rect: Option<(Point<i32, Logical>, Size<i32, Logical>)> = None;
        let (mut gallery_gone, mut sheet_gone) = (false, false);
        let was_desktop = self.desktop_focus_of(&destroyed_wl).is_some();
        for output in self.space.outputs() {
            let mut map = layer_map_for_output(output);
            let layer = map
                .layers()
                .find(|&layer| layer.layer_surface() == &surface)
                .cloned();
            if let Some(layer) = layer {
                if layer.namespace() == "malus-notifications" {
                    if let Some(geo) = map.layer_geometry(&layer) {
                        let out_geo = self
                            .space
                            .output_geometry(output)
                            .unwrap_or_else(|| Rectangle::from_size((1920, 1080).into()));
                        // Solo activar Agujero Negro cuando el globo sigue visible en pantalla
                        // (cierre manual con ✕), no tras deslizarse fuera del borde derecho.
                        let visible_in_output = geo.loc.x < out_geo.size.w - 24
                            && geo.loc.x + geo.size.w > 24
                            && geo.loc.y < out_geo.size.h
                            && geo.loc.y + geo.size.h > 0;
                        if visible_in_output && geo.size.w >= 40 && geo.size.h >= 30 {
                            notif_black_hole_rect = Some((out_geo.loc + geo.loc, geo.size));
                        }
                    }
                }
                gallery_gone |= layer.namespace() == "malus-control-center-editor";
                sheet_gone |= layer.namespace() == "malus-widget-gallery";
                map.unmap_layer(&layer);
                tracing::info!(
                    "🧹 Layer surface desmapeada de LayerMap: namespace={}",
                    layer.namespace()
                );
            }
            map.cleanup();
        }

        if let Some((global_loc, size)) = notif_black_hole_rect {
            if self.desktop_dock_cfg.black_hole_close_effect {
                let cached_layers = self
                    .cached_close_snapshots
                    .remove(&destroyed_wl)
                    .map(|(layers, _)| layers)
                    .or_else(|| {
                        self.renderer_context_id.clone().map(|ctx_id| {
                            crate::black_hole::capture_surface_tree_snapshot(&destroyed_wl, ctx_id)
                        })
                    })
                    .unwrap_or_default();
                // Centro del botón circular ✕ en la esquina superior izquierda del globo de notificación.
                let origin_logical =
                    Point::from((global_loc.x as f64 + 11.0, global_loc.y as f64 + 11.0));
                self.pending_black_holes
                    .push(crate::black_hole::PendingBlackHoleClose {
                        effect: crate::black_hole::CloseEffect::BlackHole,
                        surface: destroyed_wl.clone(),
                        geometry: Rectangle::from_size(size),
                        location: global_loc,
                        origin_logical,
                        uses_ssd: false,
                        is_fullscreen: false,
                        is_active: true,
                        is_firefox: false,
                        // No hornear el blur opaco del fondo detrás de la tarjeta (arrastraría
                        // un bloque blanco de ventanas claras): capturar únicamente la superficie
                        // premultiplicada del globo con canal alfa limpio.
                        is_translucent: false,
                        is_branches: false,
                        is_full_translucent: false,
                        is_terminal: false,
                        custom_corner_radius: Some(
                            crate::media_keys::NOTIFICATION_CORNER_RADIUS as f32,
                        ),
                        blur_insets: (8, 8, 0, 0),
                        on_screen: None,
                        title: "Notificación".to_string(),
                        cached_layers,
                    });
            }
        }
        self.cached_close_snapshots.remove(&destroyed_wl);
        // Aunque la barra se cierre sin avisar, las ventanas vuelven.
        if gallery_gone || (sheet_gone && self.widget_sheet.is_shown()) {
            self.show_windows_after_gallery(Instant::now());
        }
        if sheet_gone {
            self.widget_sheet.reset();
            self.widget_gallery_wanted = false;
        }
        // Sus ventanas minimizadas vuelven al Dock principal.
        if was_secondary_dock {
            self.notify_minimized_windows();
        }

        let serial = smithay::utils::SERIAL_COUNTER.next_serial();
        let should_restore_focus = self
            .seat
            .get_keyboard()
            .and_then(|kb| kb.current_focus())
            .is_some_and(|focused| {
                if focused == destroyed_wl || !focused.alive() {
                    return true;
                }
                if let Some(popup) = self.popups.find_popup(&focused) {
                    return find_popup_root_surface(&popup).ok().as_ref() == Some(&destroyed_wl);
                }
                false
            });
        if should_restore_focus {
            let top_win_surface = self
                .space
                .elements()
                .last()
                .and_then(|w| w.wl_surface().map(|s| s.into_owned()));
            self.set_keyboard_focus_with_sync(top_win_surface.clone(), serial);
            self.notify_active_app(top_win_surface.as_ref());
        }

        if let Some(pointer) = self.seat.get_pointer() {
            // Un gesto hecho en otra superficie sigue: si no, al cerrarse sola la miniatura de una
            // captura se perdía lo que se estuviera arrastrando, sin que su app supiera que se soltó.
            let foreign_grab = pointer.grab_start_data().is_some_and(|start| match start.focus {
                Some((focus, _)) => {
                    let root = self.popups.find_popup(&focus).and_then(|popup| find_popup_root_surface(&popup).ok());
                    focus.alive() && focus != destroyed_wl && root.as_ref() != Some(&destroyed_wl)
                }
                None => was_desktop,
            });
            if pointer.is_grabbed() && !foreign_grab {
                pointer.unset_grab(self, serial, 0);
            }
            if pointer.current_focus().as_ref() == Some(surface.wl_surface()) {
                let loc = pointer.current_location();
                pointer.motion(
                    self,
                    None,
                    &smithay::input::pointer::MotionEvent {
                        location: loc,
                        serial,
                        time: 0,
                    },
                );
                pointer.frame(self);
                tracing::info!("🧹 Foco de puntero limpiado tras destruirse layer surface");
            }
        }
    }
}

/// Determina si una ventana minimizada debe incluirse en el App Switcher de la pantalla destino:
/// las minimizadas solo viven en el Dock (pantalla principal) y deben pertenecer al escritorio activo.
fn should_include_minimized_in_app_switcher(
    target_is_primary: bool,
    window_workspace: usize,
    active_workspace: usize,
) -> bool {
    target_is_primary && window_workspace == active_workspace
}

impl SessionLockHandler for MalusState {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        if self.ext_session_locked
            && self
                .ext_lock_handle
                .as_ref()
                .is_some_and(|handle| handle.is_alive())
        {
            tracing::warn!(
                "🔒 [SECURITY] Solicitud ext-session-lock-v1 rechazada: ya existe un bloqueo activo"
            );
            drop(confirmation);
            return;
        }

        let lock_res = confirmation.ext_session_lock().clone();
        // Solo `malus-de-session-lock` bloquea: otro cliente que bloquease podría desbloquear
        // luego, p. ej. si gana la carrera al relanzamiento tras caerse el bloqueo (ADR 0024, A2).
        let lock_client = self.display_handle.get_client(lock_res.id()).ok();
        let lock_allowed = lock_client.as_ref().is_some_and(|client| {
            crate::client_trust::may_lock_session(&self.display_handle, client)
        });
        if !lock_allowed {
            tracing::warn!(
                "🚨 [SECURITY] Solicitud ext-session-lock-v1 rechazada: el cliente no es malus-de-session-lock"
            );
            drop(confirmation);
            return;
        }
        let client_pid = self
            .display_handle
            .get_client(lock_res.id())
            .ok()
            .and_then(|client| client.get_credentials(&self.display_handle).ok())
            .map(|cred| cred.pid);

        self.ext_lock_handle = Some(lock_res);
        self.ext_lock_client_pid = client_pid;
        self.lockscreen_respawn_at = None;
        self.hide_desktop_for_lock();
        confirmation.lock();
        tracing::info!(
            "🔒 Sesión bloqueada mediante protocolo ext-session-lock-v1 (pid={:?})",
            client_pid
        );
    }

    fn unlock(&mut self) {
        self.ext_session_locked = false;
        self.ext_lock_handle = None;
        self.ext_lock_client_pid = None;
        self.ext_lock_surfaces.clear();
        self.lockscreen_respawn_at = None;
        self.session_locked_flag.store(false, Ordering::SeqCst);
        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
        self.ipc_broadcaster
            .broadcast(&IpcMessage::SessionLockChanged { locked: false });

        if let Some(top_win) = self.space.elements().last().cloned() {
            if let Some(surf) = top_win.wl_surface().map(|s| s.into_owned()) {
                self.set_keyboard_focus_with_sync(Some(surf), SERIAL_COUNTER.next_serial());
            }
        }
        tracing::info!("🔓 Sesión desbloqueada vía ext-session-lock-v1");
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        let Some(out) = Output::from_resource(&output).or_else(|| self.primary_output()) else {
            return;
        };
        let size = self
            .space
            .output_geometry(&out)
            .map(|geo| Size::from((geo.size.w.max(1) as u32, geo.size.h.max(1) as u32)))
            .unwrap_or_else(|| Size::from((1920, 1080)));

        surface.with_pending_state(|state| {
            state.size = Some(size);
        });
        surface.send_configure();

        let wl_surf = surface.wl_surface().clone();
        self.ext_lock_surfaces.insert(out.name(), surface);

        if self.is_primary_output(&out) || self.lock_focus_surface().is_none() {
            self.set_keyboard_focus_with_sync(Some(wl_surf), SERIAL_COUNTER.next_serial());
        }
    }
}

delegate_session_lock!(MalusState);

impl MalusState {
    /// Anuncia `wp_security_context_v1` con el bucle de eventos del backend, que atiende los
    /// sockets que crea cada aislamiento (ADR 0024, A2). Sin él no se anuncia: un aislamiento
    /// que lo usara y no fuera atendido se quedaría sin poder conectarse.
    pub fn enable_security_context(
        &mut self,
        handle: smithay::reexports::calloop::LoopHandle<'static, MalusState>,
    ) {
        if self.security_context_state.is_some() {
            return;
        }
        self.loop_handle = Some(handle);
        // Un cliente aislado no puede crear contextos anidados (lo exige el protocolo).
        self.security_context_state = Some(
            smithay::wayland::security_context::SecurityContextState::new::<Self, _>(
                &self.display_handle,
                |client| !crate::client_trust::is_sandboxed(client),
            ),
        );
    }
}

impl smithay::wayland::security_context::SecurityContextHandler for MalusState {
    fn context_created(
        &mut self,
        source: smithay::wayland::security_context::SecurityContextListenerSource,
        context: smithay::wayland::security_context::SecurityContext,
    ) {
        let Some(handle) = self.loop_handle.clone() else {
            return;
        };
        tracing::info!(
            "🔒 Contexto de seguridad: {:?} {:?}",
            context.sandbox_engine,
            context.app_id
        );
        let result = handle.insert_source(source, move |stream, _, state: &mut MalusState| {
            let client_state = ClientState {
                security_context: Some(context.clone()),
                ..ClientState::default()
            };
            if let Err(err) = state
                .display_handle
                .insert_client(stream, Arc::new(client_state))
            {
                tracing::warn!("No se pudo registrar un cliente aislado: {err:?}");
            }
        });
        if let Err(err) = result {
            tracing::warn!("No se pudo atender el socket del contexto de seguridad: {err}");
        }
    }
}

smithay::delegate_security_context!(MalusState);

/// Determina si una `LayerSurface` que acaba de hacer `commit` debe recibir foco de teclado
/// automáticamente:
/// - `KeyboardInteractivity::Exclusive` en `Layer::Overlay` siempre recibe foco (lockscreen,
///   herramientas de captura).
/// - `KeyboardInteractivity::OnDemand` en `Layer::Overlay` solo recibe foco en su mapeo inicial
///   (p. ej. Centro de Control para soportar Escape al abrirse), pero nunca en commits posteriores
///   ni jamás para `malus-top-bar` (evitando robar el foco a la ventana activa cuando la barra
///   actualiza el título o el menú global).
pub(crate) fn should_auto_focus_overlay_layer(
    layer: Layer,
    keyboard_interactivity: smithay::wayland::shell::wlr_layer::KeyboardInteractivity,
    namespace: &str,
    is_initial_map: bool,
) -> bool {
    use smithay::wayland::shell::wlr_layer::KeyboardInteractivity;
    if layer != Layer::Overlay {
        return false;
    }
    match keyboard_interactivity {
        KeyboardInteractivity::Exclusive => true,
        KeyboardInteractivity::OnDemand => is_initial_map && !is_top_bar_namespace(namespace),
        KeyboardInteractivity::None => false,
    }
}

fn should_skip_black_hole_for_app_id(app_id: Option<&str>) -> bool {
    let Some(id) = app_id else {
        return false;
    };
    let lower = id.to_ascii_lowercase();
    lower.contains("branches.quicklook")
        || lower.starts_with("org.malus.de.screenshot-ui")
}

/// Excluye los modales de sesión/energía (Cerrar sesión, Apagar, Reiniciar) del efecto Hoyo Negro.
fn is_power_or_session_modal(app_id: Option<&str>, title: Option<&str>) -> bool {
    let norm_title = title.unwrap_or("").trim().to_ascii_lowercase();
    if matches!(
        norm_title.as_str(),
        "apagar"
            | "apagar el equipo"
            | "reiniciar"
            | "reiniciar el equipo"
            | "cerrar sesión"
            | "cerrar sesion"
            | "salir de la sesión"
            | "salir de la sesion"
            | "shut down"
            | "shutdown"
            | "power off"
            | "restart"
            | "reboot"
            | "log out"
            | "logout"
            | "end session"
    ) {
        return true;
    }

    let app_lower = app_id.unwrap_or("").trim().to_ascii_lowercase();
    let is_malus_power_owner = app_lower == "org.malus_de.topbar"
        || app_lower == "dev.malus.topbar"
        || app_lower == "dev.malus.dialogs"
        || app_lower.contains("gnome-session");
    if is_malus_power_owner
        && matches!(
            norm_title.as_str(),
            "confirmación de acción del sistema"
                | "confirmacion de accion del sistema"
                | "system action confirmation"
        )
    {
        return true;
    }
    false
}

/// Decide si debe reproducirse el efecto Hoyo Negro al cerrarse una ventana:
/// - Nunca en utilidades excluidas (QuickLook, Preview, Screenshot UI).
/// - Nunca cuando se ejecutó un botón/tecla de acción (`ActionConfirmSuppress`).
/// - En los modales de Cerrar sesión / Apagar / Reiniciar: SÍ al cancelar/cerrar, NO al confirmar o al vencer la cuenta regresiva.
/// - En cualquier otra ventana o modal: SÍ por defecto.
fn should_play_black_hole_for_close(
    app_id: Option<&str>,
    title: Option<&str>,
    fresh_reason: Option<BlackHoleCloseReason>,
) -> bool {
    if should_skip_black_hole_for_app_id(app_id) {
        return false;
    }
    // La ventana de progreso de Branches se cierra sola al terminar: solo con su botón.
    if fresh_reason.is_none() && app_id.is_some_and(|id| is_branches_progress_identifier(&id.to_ascii_lowercase())) {
        return false;
    }
    if matches!(
        fresh_reason,
        Some(BlackHoleCloseReason::ActionConfirmSuppress)
    ) {
        return false;
    }
    if is_power_or_session_modal(app_id, title) {
        return matches!(
            fresh_reason,
            Some(
                BlackHoleCloseReason::CancelAction
                    | BlackHoleCloseReason::CompositorClose
                    | BlackHoleCloseReason::CsdCloseClick
            )
        );
    }
    true
}

/// Lanza un hilo que espera a que el shell y XWayland estén listos, restaura las ventanas de la
/// sesión anterior y, si `login_items`, abre los elementos de inicio. En una sesión anidada no se
/// abren: son los del escritorio que la contiene.
pub fn spawn_session_start_thread(socket_name: String, login_items: bool) {
    if !login_items && !malus_de_common::session_restore::has_pending_session_state() {
        return;
    }
    std::thread::spawn(move || {
        // Dar margen al arranque de wallpaper, top-bar, dock, XWayland y keyring
        std::thread::sleep(std::time::Duration::from_millis(1800));
        if std::env::var_os("DISPLAY").is_none() {
            if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") {
                let x11_file = std::path::PathBuf::from(runtime_dir).join("malus-xwayland-display");
                for _ in 0..30 {
                    if x11_file.is_file() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
        if login_items {
            malus_de_common::autostart::start_session(Some(&socket_name));
        } else {
            malus_de_common::session_restore::restore_pending_session_blocking(Some(&socket_name));
        }
    });
}

fn resize_grab_start_data(
    pointer: &smithay::input::pointer::PointerHandle<MalusState>,
) -> Option<smithay::input::pointer::GrabStartData<MalusState>> {
    let Some(start_data) = pointer.grab_start_data() else {
        tracing::warn!("⚠️ [XdgShell] resize_request ignorado: no hay clic activo de ratón");
        return None;
    };
    Some(start_data)
}

#[cfg(test)]
mod tests {
    use super::{is_browser_identifier, parse_color_scheme};

    #[test]
    fn arrow_shadow_outline_follows_the_announced_tip() {
        use super::{PopupArrowShape, ARROW_OUTLINE_POINTS};
        let mut shape = PopupArrowShape { arrow_height: 11.0, radius: 20.0, tip: None, glass: false };
        assert!(shape.shadow_outline(400, 2.0).is_none());

        // Cuerpo de 200 px lógicos a escala 2, pico de 28 px centrado en x = 80.
        shape.tip = Some((80.0, 28.0));
        let outline = shape.shadow_outline(400, 2.0).expect("el pico cabe");
        assert_eq!(outline.len(), ARROW_OUTLINE_POINTS);
        assert_eq!(outline[0], [132.0, 0.0]);
        let last = outline[ARROW_OUTLINE_POINTS - 1];
        assert!((last[0] - 188.0).abs() < 1e-3 && last[1].abs() < 1e-3);
        let top = outline.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        assert!(top < -21.0 && top >= -22.0, "punta a 11 px lógicos: {top}");

        // Un centro pegado al borde se lleva a la parte recta del lado, como en el cliente.
        shape.tip = Some((0.0, 28.0));
        assert_eq!(shape.shadow_outline(400, 2.0).unwrap()[0], [40.0, 0.0]);

        // Sin sitio entre las esquinas no hay pico que sombrear.
        assert!(shape.shadow_outline(90, 2.0).is_none());
    }

    #[test]
    fn dock_tail_outline_points_toward_the_dock() {
        use super::DockPopupTail;
        use malus_de_common::popup_arrow::Side;
        use smithay::utils::Rectangle;
        // Cuerpo de 240 × 300 px lógicos a escala 1,5 (360 × 450 físicos).
        let body = Rectangle::new((500, 400).into(), (360, 450).into());
        let mut tail = DockPopupTail {
            body_w: 240.0,
            body_h: 300.0,
            side: Side::Bottom,
            center: 100.0,
            half: 14.0,
            height: 11.0,
        };
        assert!(tail.fits(240.0, 300.5) && !tail.fits(260.0, 300.0));

        let outline = tail.shadow_outline(body, 1.5).unwrap();
        let tip = outline[outline.len() / 2];
        assert!((tip[0] - 150.0).abs() < 1e-3, "centro a 100 px lógicos: {tip:?}");
        assert!(tip[1] > 450.0 + 15.0, "la punta sale por debajo del cuerpo: {tip:?}");

        tail.side = Side::Left;
        let tip = tail.shadow_outline(body, 1.5).unwrap()[outline.len() / 2];
        assert!(tip[0] < -15.0 && (tip[1] - 150.0).abs() < 1e-3, "{tip:?}");
    }

    #[test]
    fn reduced_motion_is_read_from_the_a11y_section_only() {
        use super::parse_reduced_motion;
        assert!(parse_reduced_motion("[org/gnome/desktop/a11y/interface]\nreduced-motion='reduce'\n"));
        assert!(!parse_reduced_motion(
            "[org/gnome/desktop/a11y/interface]\nreduced-motion='no-preference'\n"
        ));
        assert!(!parse_reduced_motion("[org/gnome/desktop/interface]\nreduced-motion='reduce'\n"));
        assert!(!parse_reduced_motion(""));
    }

    #[test]
    fn quick_look_the_terminal_and_the_alerts_are_glass_all_over() {
        use super::is_full_glass;
        assert!(is_full_glass(Some("dev.malus.Branches.QuickLook"), None));
        assert!(is_full_glass(Some("dev.malus.Terminal"), Some("bash")));
        assert!(is_full_glass(Some("dev.malus.Branches"), Some("Confirmación de acción del sistema")));
        assert!(is_full_glass(Some("dev.malus.Passwords"), Some("System Action Confirmation")));
        assert!(is_full_glass(Some("org.malus_de.topbar"), Some("Apagar")));
        assert!(!is_full_glass(Some("dev.malus.Branches"), Some("Documentos")));
        assert!(!is_full_glass(Some("dev.malus.Settings"), Some("Ajustes del sistema")));
        assert!(!is_full_glass(None, None));
    }

    #[test]
    fn modal_detection_trusts_only_what_the_client_declares() {
        // Con padre Wayland (`transient_for` de GTK) o X11 modal/transitoria: modal.
        assert!(super::is_modal_props(true, false, "dev.malus.Passwords", ""));
        assert!(super::is_modal_props(false, true, "gimp", ""));
        // Diálogos propios o del sistema sin padre: por `app_id`.
        assert!(super::is_modal_props(false, false, "dev.malus.dialogs", ""));
        assert!(super::is_modal_props(false, false, "org.freedesktop.impl.portal.desktop.gtk.xdg-desktop-portal", ""));
        assert!(super::is_modal_props(false, false, "dev.malus.polkit-agent", ""));
        assert!(super::is_modal_props(false, false, "dev.malus.Branches.Share", ""));
        // Ventana normal pequeña sin padre (calculadora, ajustes compactos): no es modal,
        // aunque `is_dialog_or_modal_window` la trate como diálogo por tamaño.
        assert!(!super::is_modal_props(false, false, "org.gnome.Calculator", ""));
        // Terminales y ventanas principales sin padre: nunca.
        assert!(!super::is_modal_props(false, false, "org.gnome.Ptyxis", ""));
        assert!(!super::is_modal_props(false, false, "dev.malus.Branches", ""));
        assert!(!super::is_modal_props(false, false, "", ""));
    }

    #[test]
    fn preview_without_sidebar_is_an_opaque_window() {
        use smithay::utils::{Point, Rectangle, Size};
        use smithay::wayland::compositor::{RectangleKind, RegionAttributes};
        // Lo que declara GTK en una ventana de 880×660, con la barra lateral y sin ella.
        let geo = Rectangle::new(Point::from((0, 0)), Size::from((880, 660)));
        let region = |x: i32| RegionAttributes {
            rects: vec![(
                RectangleKind::Add,
                Rectangle::new(Point::from((x, 0)), Size::from((880 - x, 660))),
            )],
        };
        assert!(!super::opaque_reaches_left_edge(Some(&region(212)), geo));
        assert!(super::opaque_reaches_left_edge(Some(&region(0)), geo));
        assert!(!super::opaque_reaches_left_edge(None, geo), "sin región: todo puede ser translúcido");
    }

    #[test]
    fn emoji_picker_uses_the_current_anchor_instead_of_saved_geometry() {
        let id = super::normalize_app_id("dev.malus.Emoji");
        assert_eq!(id, super::EMOJI_APP_ID);
        assert!(!super::should_persist_window_geometry(&id));
    }

    #[test]
    fn quicklook_windows_do_not_persist_or_restore_geometry() {
        assert!(!super::should_persist_window_geometry(
            "dev.malus.Branches.QuickLook"
        ));
        assert!(!super::should_persist_window_geometry(
            "dev.malus.branches.quicklook"
        ));
        assert!(!super::should_persist_window_geometry("dev.malus.Preview"));
        assert!(!super::is_quicklook_identifier("dev.malus.preview"));
        assert!(super::is_malus_terminal_identifier("dev.malus.terminal"));
        assert!(super::should_persist_window_geometry("dev.malus.Terminal"));
        assert!(super::should_persist_window_geometry("dev.malus.Notes"));
        assert!(!super::should_persist_window_geometry(
            "dev.malus.Branches.Info"
        ));
        assert!(super::should_persist_window_geometry("dev.malus.Branches"));
        assert!(super::should_persist_window_geometry("org.gnome.Ptyxis"));
    }

    #[test]
    fn recognizes_browser_identifiers() {
        assert!(is_browser_identifier("google-chrome"));
        assert!(is_browser_identifier("google-chrome-stable"));
        assert!(is_browser_identifier("chromium"));
        assert!(is_browser_identifier("org.chromium.Chromium"));
        assert!(is_browser_identifier("brave-browser"));
        assert!(is_browser_identifier("firefox"));
        assert!(is_browser_identifier("org.mozilla.firefox"));
        assert!(is_browser_identifier("microsoft-edge"));
        assert!(is_browser_identifier("msedge"));
        assert!(is_browser_identifier("edge"));
        assert!(is_browser_identifier("opera"));
        assert!(is_browser_identifier("opera-stable"));
        assert!(is_browser_identifier("com.opera.browser"));
        assert!(is_browser_identifier("zen-browser"));
        assert!(is_browser_identifier("vivaldi"));
        assert!(is_browser_identifier("org.gnome.Epiphany"));

        // Asegurar que aplicaciones del sistema y palabras en español/inglés no se confundan
        assert!(!is_browser_identifier("org.gnome.Nautilus"));
        assert!(!is_browser_identifier("nautilus"));
        assert!(!is_browser_identifier("malus-de-settings"));
        assert!(!is_browser_identifier("antigravity"));
        assert!(!is_browser_identifier("code"));
        assert!(!is_browser_identifier("org.gnome.Ptyxis"));
        assert!(!is_browser_identifier("org.gnome.TextEditor"));
        assert!(!is_browser_identifier("operaciones"));
        assert!(!is_browser_identifier("knowledge"));
        assert!(!is_browser_identifier("privilege"));
        assert!(!is_browser_identifier("recuperacion"));
    }

    #[test]
    fn recognizes_gnome_identities() {
        use super::is_gnome_identity;

        // Apps comunes de GNOME
        assert!(is_gnome_identity(Some("org.gnome.TextEditor"), None));
        assert!(is_gnome_identity(Some("org.gnome.Ptyxis"), None));
        assert!(is_gnome_identity(Some("org.gnome.Calculator"), None));
        assert!(is_gnome_identity(Some("org.gnome.Calendar"), None));
        assert!(is_gnome_identity(Some("org.gnome.Loupe"), None));
        assert!(is_gnome_identity(Some("org.gnome.SystemMonitor"), None));
        assert!(is_gnome_identity(Some("org.gnome.DiskUtility"), None));
        assert!(is_gnome_identity(Some("gnome-terminal"), None));
        assert!(is_gnome_identity(Some("gnome-calculator"), None));
        assert!(is_gnome_identity(Some("org.gnome.Nautilus"), None));
        assert!(is_gnome_identity(Some("dev.malus.Settings"), None));
        assert!(is_gnome_identity(None, Some("Editor de texto")));
        assert!(is_gnome_identity(None, Some("Calculadora")));

        // Aplicaciones que NO son GNOME y SÍ pueden recibir SSD si lo solicitan
        assert!(!is_gnome_identity(Some("zapfast"), Some("ZapFast")));
        assert!(!is_gnome_identity(Some("alacritty"), Some("Alacritty")));
        assert!(!is_gnome_identity(Some("foot"), Some("Foot")));
        assert!(!is_gnome_identity(Some("code"), Some("Visual Studio Code")));

        // Navegadores externos no deben clasificarse como apps GNOME aunque el título web diga "Configuración" o "Calendario"
        assert!(!is_gnome_identity(
            Some("brave-browser"),
            Some("Configuración de cuenta de Google - Brave")
        ));
        assert!(!is_gnome_identity(
            Some("brave-origin"),
            Some("Iniciar sesión: Cuentas de Google - Brave")
        ));
        assert!(!is_gnome_identity(
            Some("google-chrome"),
            Some("Calendario de Google")
        ));
        // GNOME Web (Epiphany) y todas las apps propias de Malus DE usan CSD GTK4 nativo
        assert!(is_gnome_identity(Some("org.gnome.Epiphany"), None));
        assert!(is_gnome_identity(Some("dev.malus.Branches"), None));
        assert!(is_gnome_identity(Some("dev.malus.Clock"), None));
        assert!(is_gnome_identity(Some("dev.malus.Passwords"), None));
        assert!(is_gnome_identity(Some("dev.malus.Notes"), None));
        assert!(is_gnome_identity(Some("dev.malus.Terminal"), None));
        assert!(is_gnome_identity(Some("dev.malus.Clipboard"), None));
        assert!(is_gnome_identity(Some("dev.malus.Store"), None));
        assert!(is_gnome_identity(Some("dev.malus.Preview"), None));
    }

    #[test]
    fn browser_popups_can_negotiate_ssd_while_gnome_stays_csd() {
        use super::{effective_xdg_decoration_mode, x11_window_type_allows_ssd};
        use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
        use smithay::xwayland::xwm::WmWindowType;

        // Ventana principal de navegador pide ClientSide -> se respeta ClientSide (sin doble barra)
        assert_eq!(
            effective_xdg_decoration_mode(Mode::ClientSide, false),
            Mode::ClientSide
        );
        // Popup de navegador (p. ej. selector de cuentas Google en Brave/Chromium) pide ServerSide -> se concede SSD
        assert_eq!(
            effective_xdg_decoration_mode(Mode::ServerSide, false),
            Mode::ServerSide
        );
        // Apps GNOME con CSD nativo mantienen ClientSide aunque soliciten ServerSide
        assert_eq!(
            effective_xdg_decoration_mode(Mode::ServerSide, true),
            Mode::ClientSide
        );

        // Tipos de ventana X11 elegibles para SSD
        assert!(x11_window_type_allows_ssd(None));
        assert!(x11_window_type_allows_ssd(Some(WmWindowType::Normal)));
        assert!(x11_window_type_allows_ssd(Some(WmWindowType::Dialog)));
        assert!(x11_window_type_allows_ssd(Some(WmWindowType::Utility)));
        assert!(!x11_window_type_allows_ssd(Some(WmWindowType::PopupMenu)));
        assert!(!x11_window_type_allows_ssd(Some(WmWindowType::Tooltip)));
        assert!(!x11_window_type_allows_ssd(Some(WmWindowType::Splash)));
    }

    #[test]
    fn reads_dark_and_light_color_scheme_from_session_keyfile() {
        assert_eq!(
            parse_color_scheme("[org/gnome/desktop/interface]\ncolor-scheme='prefer-dark'\n"),
            Some(true)
        );
        assert_eq!(
            parse_color_scheme("[org/gnome/desktop/interface]\ncolor-scheme='prefer-light'\n"),
            Some(false)
        );
        assert_eq!(
            parse_color_scheme("[org/gnome/desktop/interface]\ncolor-scheme='default'\n"),
            None
        );
        assert_eq!(
            parse_color_scheme("[org/gnome/desktop/wm/preferences]\ncolor-scheme='prefer-light'\n"),
            None
        );
    }

    #[test]
    fn the_black_hole_opens_at_the_center_of_the_close_button() {
        use super::MalusState;
        use smithay::utils::{Logical, Point};

        let at = |x: f64, y: f64| Point::<f64, Logical>::from((x, y));
        let center = at(120.5, 74.0);
        // En el borde del botón también cuenta como su centro.
        assert_eq!(MalusState::close_click_origin(at(127.0, 79.0), center, true), center);
        assert_eq!(MalusState::close_click_origin(at(124.0, 71.0), center, false), center);
        // Con el botón en otro sitio, vale el clic.
        for known in [true, false] {
            assert_eq!(MalusState::close_click_origin(at(150.0, 74.0), center, known), at(150.0, 74.0));
        }
        let known = |id| MalusState::known_close_button_offset(Some(id), false, false);
        assert_eq!(known("dev.malus.branches"), Some((23.0, 26.0)));
        assert_eq!(known("dev.malus.preview"), Some((25.0, 26.0)));
        assert_eq!(known("org.gnome.Calculator"), None);
    }

    #[test]
    fn a_window_dragged_out_of_maximized_shrinks_around_the_pointer() {
        use smithay::utils::{Logical, Point, Rectangle};
        use std::time::Duration;

        let full = Rectangle::new((0, 32).into(), (1536, 740).into());
        for x in [120.0, 700.0, 1400.0] {
            let cursor = Point::from((x, 50.0));
            let mut trip = super::SnapTransition::carried_by(cursor, full, (1010, 660).into())
                .synced_with_client(full.size);
            let across = |trip: &super::SnapTransition, cursor: Point<f64, Logical>, ms: u64| {
                let rect = trip.exact_geometry(trip.start_time + Duration::from_millis(ms));
                ((cursor.x - rect.loc.x) / rect.size.w, cursor.y - rect.loc.y)
            };
            let grabbed = across(&trip, cursor, 0);
            assert_eq!(trip.exact_geometry(trip.start_time), full.to_f64(), "empieza donde estaba");
            // A mitad de camino el puntero se mueve, y la ventana va con él.
            let moved = cursor + Point::from((-90.0, 200.0));
            for (ms, at) in [(60, cursor), (110, moved), (220, moved)] {
                if at == moved && trip.target_loc.y == 32 {
                    trip.carry_to(trip.target_loc + Point::from((-90, 200)));
                }
                let now = across(&trip, at, ms);
                assert!((now.0 - grabbed.0).abs() < 0.002 && (now.1 - grabbed.1).abs() < 1.0, "{x} {ms}: {now:?}");
            }
            assert!(trip.restoring && trip.carried);
        }
    }

    #[test]
    fn snap_transition_interpolates_smoothly_with_cubic_ease_out() {
        use smithay::utils::{Point, Size};
        use std::time::Duration;

        let start_time = std::time::Instant::now();
        let trans = super::SnapTransition {
            start_time,
            duration: Duration::from_millis(220),
            start_loc: Point::from((100, 100)),
            start_size: Size::from((800, 600)),
            target_loc: Point::from((0, 32)),
            target_size: Size::from((1920, 1048)),
            centered_reveal: false,
            buffer_sync: super::SnapBufferSync::Ready,
            restoring: false,
            carried: false,
        };

        // Inicio exacto (t = 0)
        let (loc_0, sz_0) = trans.current_geometry(start_time);
        assert_eq!(loc_0, Point::from((100, 100)));
        assert_eq!(sz_0, Size::from((800, 600)));

        // Mitad de la transición (t = 110ms): curva ease-out cúbica p = 1 - (1 - 0.5)^3 = 0.875
        let (loc_half, sz_half) = trans.current_geometry(start_time + Duration::from_millis(110));
        let expected_x = (100.0_f64 + (0.0_f64 - 100.0_f64) * 0.875_f64).round() as i32;
        let expected_y = (100.0_f64 + (32.0_f64 - 100.0_f64) * 0.875_f64).round() as i32;
        let expected_w = (800.0_f64 + (1920.0_f64 - 800.0_f64) * 0.875_f64).round() as i32;
        let expected_h = (600.0_f64 + (1048.0_f64 - 600.0_f64) * 0.875_f64).round() as i32;
        assert_eq!(loc_half, Point::from((expected_x, expected_y)));
        assert_eq!(sz_half, Size::from((expected_w, expected_h)));

        // Final de la transición (t >= 220ms)
        let (loc_end, sz_end) = trans.current_geometry(start_time + Duration::from_millis(220));
        assert_eq!(loc_end, Point::from((0, 32)));
        assert_eq!(sz_end, Size::from((1920, 1048)));
        assert!(trans.is_finished(start_time + Duration::from_millis(220)));
    }

    #[test]
    fn cursor_image_and_update_ssd_hover_do_not_deadlock_while_pointer_mutex_is_locked() {
        use smithay::{
            input::{
                pointer::{
                    AxisFrame, ButtonEvent, CursorIcon, CursorImageStatus, GestureHoldBeginEvent,
                    GestureHoldEndEvent, GesturePinchBeginEvent, GesturePinchEndEvent,
                    GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
                    GestureSwipeUpdateEvent, GrabStartData, MotionEvent, PointerGrab,
                    PointerInnerHandle, RelativeMotionEvent,
                },
                SeatHandler,
            },
            reexports::wayland_server::Display,
            utils::{Logical, Point, SERIAL_COUNTER},
        };

        struct ReentrantTestGrab {
            start_data: GrabStartData<super::MalusState>,
        }

        impl PointerGrab<super::MalusState> for ReentrantTestGrab {
            fn motion(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _focus: Option<(
                    <super::MalusState as SeatHandler>::PointerFocus,
                    Point<f64, Logical>,
                )>,
                event: &MotionEvent,
            ) {
                handle.motion(data, None, event);
                let seat = data.seat.clone();
                data.cursor_image(&seat, CursorImageStatus::Named(CursorIcon::Pointer));
                data.update_ssd_hover(event.location);
            }
            fn relative_motion(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                focus: Option<(
                    <super::MalusState as SeatHandler>::PointerFocus,
                    Point<f64, Logical>,
                )>,
                event: &RelativeMotionEvent,
            ) {
                handle.relative_motion(data, focus, event);
            }
            fn button(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &ButtonEvent,
            ) {
                handle.unset_grab(self, data, event.serial, event.time, false);
                data.update_ssd_hover(handle.current_location());
            }
            fn axis(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                details: AxisFrame,
            ) {
                handle.axis(data, details);
            }
            fn frame(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
            ) {
                handle.frame(data);
            }
            fn gesture_swipe_begin(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GestureSwipeBeginEvent,
            ) {
                handle.gesture_swipe_begin(data, event);
            }
            fn gesture_swipe_update(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GestureSwipeUpdateEvent,
            ) {
                handle.gesture_swipe_update(data, event);
            }
            fn gesture_swipe_end(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GestureSwipeEndEvent,
            ) {
                handle.gesture_swipe_end(data, event);
            }
            fn gesture_pinch_begin(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GesturePinchBeginEvent,
            ) {
                handle.gesture_pinch_begin(data, event);
            }
            fn gesture_pinch_update(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GesturePinchUpdateEvent,
            ) {
                handle.gesture_pinch_update(data, event);
            }
            fn gesture_pinch_end(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GesturePinchEndEvent,
            ) {
                handle.gesture_pinch_end(data, event);
            }
            fn gesture_hold_begin(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GestureHoldBeginEvent,
            ) {
                handle.gesture_hold_begin(data, event);
            }
            fn gesture_hold_end(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GestureHoldEndEvent,
            ) {
                handle.gesture_hold_end(data, event);
            }
            fn start_data(&self) -> &GrabStartData<super::MalusState> {
                &self.start_data
            }
            fn unset(&mut self, data: &mut super::MalusState) {
                data.ssd.grab_active = false;
                data.ssd.cursor_override = false;
                let seat = data.seat.clone();
                data.cursor_image(&seat, CursorImageStatus::default_named());
            }
        }

        let display: Display<super::MalusState> = Display::new().unwrap();
        let mut state = super::MalusState::new(&display);
        let pointer = state.seat.add_pointer();
        let serial = SERIAL_COUNTER.next_serial();

        state.ssd.grab_active = true;
        pointer.set_grab(
            &mut state,
            ReentrantTestGrab {
                start_data: GrabStartData {
                    focus: None,
                    button: 0x110,
                    location: (100.0, 100.0).into(),
                },
            },
            serial,
            smithay::input::pointer::Focus::Clear,
        );

        pointer.motion(
            &mut state,
            None,
            &MotionEvent {
                location: (120.0, 120.0).into(),
                serial: SERIAL_COUNTER.next_serial(),
                time: 10,
            },
        );
        pointer.button(
            &mut state,
            &ButtonEvent {
                button: 0x110,
                state: smithay::backend::input::ButtonState::Released,
                serial: SERIAL_COUNTER.next_serial(),
                time: 20,
            },
        );
        assert!(!state.ssd.grab_active);
    }

    #[test]
    fn usable_zone_respects_top_bar_height() {
        use smithay::output::{Mode, Output, PhysicalProperties, Subpixel};
        use smithay::reexports::wayland_server::Display;
        use smithay::utils::Transform;

        let display: Display<super::MalusState> = Display::new().unwrap();
        let mut state = super::MalusState::new(&display);

        let output = Output::new(
            "test_output".to_string(),
            PhysicalProperties {
                size: (1920, 1080).into(),
                subpixel: Subpixel::Unknown,
                make: "Malus".to_string(),
                model: "Test Display".to_string(),
            },
        );
        let mode = Mode {
            size: (1920, 1080).into(),
            refresh: 60_000,
        };
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            None,
            Some((0, 0).into()),
        );
        state.space.map_output(&output, (0, 0));

        let usable = state.usable_zone_for_output(&output);
        let expected_top = malus_de_common::config::TOP_BAR_HEIGHT;
        assert!(
            usable.loc.y >= expected_top,
            "La zona utilizable debe comenzar debajo de la Top Bar (esperado >= {expected_top}, actual = {})",
            usable.loc.y
        );
    }

    #[test]
    fn fullscreen_on_secondary_does_not_affect_primary_fullscreen_state() {
        use smithay::output::{Mode, Output, PhysicalProperties, Subpixel};
        use smithay::reexports::wayland_server::Display;
        use smithay::utils::Transform;

        let display: Display<super::MalusState> = Display::new().unwrap();
        let mut state = super::MalusState::new(&display);

        // Monitor 1: Primary (0, 0) 1920x1080
        let output1 = Output::new(
            "DP-1".to_string(),
            PhysicalProperties {
                size: (1920, 1080).into(),
                subpixel: Subpixel::Unknown,
                make: "Malus".to_string(),
                model: "Primary Display".to_string(),
            },
        );
        let mode1 = Mode {
            size: (1920, 1080).into(),
            refresh: 60_000,
        };
        output1.change_current_state(
            Some(mode1),
            Some(Transform::Normal),
            None,
            Some((0, 0).into()),
        );
        state.space.map_output(&output1, (0, 0));

        // Monitor 2: Secondary (1920, 0) 1920x1080
        let output2 = Output::new(
            "HDMI-A-1".to_string(),
            PhysicalProperties {
                size: (1920, 1080).into(),
                subpixel: Subpixel::Unknown,
                make: "Malus".to_string(),
                model: "Secondary Display".to_string(),
            },
        );
        let mode2 = Mode {
            size: (1920, 1080).into(),
            refresh: 60_000,
        };
        output2.change_current_state(
            Some(mode2),
            Some(Transform::Normal),
            None,
            Some((1920, 0).into()),
        );
        state.space.map_output(&output2, (1920, 0));

        // Sin ventanas en fullscreen, ambos monitores deben reportar false
        assert!(!state.has_fullscreen_window_on_output(&output1));
        assert!(!state.has_fullscreen_window_on_output(&output2));
    }

    #[test]
    fn quitting_an_app_takes_its_windows_and_no_other() {
        assert!(super::belongs_to_app("firefox", "firefox"));
        assert!(!super::belongs_to_app("firefox-nightly", "firefox"));
        assert!(!super::belongs_to_app("vscode", "code"));
        assert!(super::belongs_to_app("dev.malus.branches.info", "dev.malus.branches"));
        assert!(super::belongs_to_app("dev.malus.branches.progress", "dev.malus.branches"));
        // Desde una ventana auxiliar se sale de su app.
        assert_eq!(super::main_app_id("dev.malus.branches.progress"), "dev.malus.branches");
        assert_eq!(super::main_app_id("dev.malus.branches"), "dev.malus.branches");
        assert_eq!(super::main_app_id("org.gnome.texteditor.devel"), "org.gnome.texteditor.devel");
        // El panel de abrir es de la app que lo pidió.
        assert_eq!(super::main_app_id("dev.malus.branches.filechooser"), "dev.malus.branches.filechooser");
        assert!(!super::belongs_to_app("dev.malus.branches.filechooser", "dev.malus.branches"));
        assert!(!super::belongs_to_app("dev.malus.branches.panel", "dev.malus.branches"));
    }

    #[test]
    fn progress_window_leaves_without_black_hole_unless_closed_by_hand() {
        let id = Some("dev.malus.Branches.Progress");
        assert!(!super::should_play_black_hole_for_close(id, None, None));
        assert!(super::should_play_black_hole_for_close(id, None, Some(super::BlackHoleCloseReason::CsdCloseClick)));
        assert!(super::should_play_black_hole_for_close(Some("dev.malus.Branches"), None, None));
    }

    #[test]
    fn test_dnd_icon_offset_calculation() {
        use smithay::utils::{Logical, Point};
        // Verificar que el cálculo de ubicación física del icono de arrastre
        // posicione la superficie compensando exactamente el hotspot (buffer_delta)
        let loc = Point::<f64, Logical>::from((250.0, 350.0));
        let hotspot_offset = Point::<i32, Logical>::from((-32, -40));
        let output_loc = Point::<i32, Logical>::from((0, 0));
        let scale = 1.0;

        let draw_x = loc.x + hotspot_offset.x as f64 - output_loc.x as f64;
        let draw_y = loc.y + hotspot_offset.y as f64 - output_loc.y as f64;
        let phys_x = (draw_x * scale).round() as i32;
        let phys_y = (draw_y * scale).round() as i32;

        // Si el puntero presionó a 32px del borde izquierdo y 40px del superior del icono (hotspot 32, 40),
        // la esquina superior izquierda del icono debe renderizarse en (250 - 32, 350 - 40) = (218, 310)
        assert_eq!(phys_x, 218);
        assert_eq!(phys_y, 310);
    }

    #[test]
    fn prepare_pointer_press_grabs_clears_residual_grabs_and_sync_none_clears_focus() {
        use smithay::{
            input::{
                keyboard::{GrabStartData as KbGrabStartData, KeyboardGrab, KeyboardInnerHandle},
                pointer::{GrabStartData, PointerGrab, PointerInnerHandle},
                SeatHandler,
            },
            reexports::wayland_server::Display,
            utils::SERIAL_COUNTER,
        };

        struct DummyKbGrab(KbGrabStartData<super::MalusState>);
        impl KeyboardGrab<super::MalusState> for DummyKbGrab {
            fn input(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut KeyboardInnerHandle<'_, super::MalusState>,
                keycode: smithay::backend::input::Keycode,
                key_state: smithay::backend::input::KeyState,
                modifiers: Option<smithay::input::keyboard::ModifiersState>,
                serial: smithay::utils::Serial,
                time: u32,
            ) {
                handle.input(data, keycode, key_state, modifiers, serial, time);
            }
            fn set_focus(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut KeyboardInnerHandle<'_, super::MalusState>,
                focus: Option<<super::MalusState as SeatHandler>::KeyboardFocus>,
                serial: smithay::utils::Serial,
            ) {
                handle.set_focus(data, focus, serial);
            }
            fn start_data(&self) -> &KbGrabStartData<super::MalusState> {
                &self.0
            }
            fn unset(&mut self, _data: &mut super::MalusState) {}
        }

        struct DummyPtrGrab(GrabStartData<super::MalusState>);
        impl PointerGrab<super::MalusState> for DummyPtrGrab {
            fn motion(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _focus: Option<(
                    <super::MalusState as SeatHandler>::PointerFocus,
                    smithay::utils::Point<f64, smithay::utils::Logical>,
                )>,
                _event: &smithay::input::pointer::MotionEvent,
            ) {
            }
            fn relative_motion(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _focus: Option<(
                    <super::MalusState as SeatHandler>::PointerFocus,
                    smithay::utils::Point<f64, smithay::utils::Logical>,
                )>,
                _event: &smithay::input::pointer::RelativeMotionEvent,
            ) {
            }
            fn button(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _event: &smithay::input::pointer::ButtonEvent,
            ) {
            }
            fn axis(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _details: smithay::input::pointer::AxisFrame,
            ) {
            }
            fn frame(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
            ) {
            }
            fn gesture_swipe_begin(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _event: &smithay::input::pointer::GestureSwipeBeginEvent,
            ) {
            }
            fn gesture_swipe_update(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _event: &smithay::input::pointer::GestureSwipeUpdateEvent,
            ) {
            }
            fn gesture_swipe_end(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _event: &smithay::input::pointer::GestureSwipeEndEvent,
            ) {
            }
            fn gesture_pinch_begin(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _event: &smithay::input::pointer::GesturePinchBeginEvent,
            ) {
            }
            fn gesture_pinch_update(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _event: &smithay::input::pointer::GesturePinchUpdateEvent,
            ) {
            }
            fn gesture_pinch_end(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _event: &smithay::input::pointer::GesturePinchEndEvent,
            ) {
            }
            fn gesture_hold_begin(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _event: &smithay::input::pointer::GestureHoldBeginEvent,
            ) {
            }
            fn gesture_hold_end(
                &mut self,
                _data: &mut super::MalusState,
                _handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _event: &smithay::input::pointer::GestureHoldEndEvent,
            ) {
            }
            fn start_data(&self) -> &GrabStartData<super::MalusState> {
                &self.0
            }
            fn unset(&mut self, _data: &mut super::MalusState) {}
        }

        let display: Display<super::MalusState> = Display::new().unwrap();
        let mut state = super::MalusState::new(&display);
        let kb = state
            .seat
            .add_keyboard(Default::default(), 200, 25)
            .unwrap();
        let ptr = state.seat.add_pointer();
        let serial = SERIAL_COUNTER.next_serial();

        kb.set_grab(
            &mut state,
            DummyKbGrab(KbGrabStartData { focus: None }),
            serial,
        );
        ptr.set_grab(
            &mut state,
            DummyPtrGrab(GrabStartData {
                focus: None,
                button: 0x110,
                location: (50.0, 50.0).into(),
            }),
            serial,
            smithay::input::pointer::Focus::Clear,
        );
        assert!(kb.is_grabbed());
        assert!(ptr.is_grabbed());

        state.prepare_pointer_press_grabs(false, SERIAL_COUNTER.next_serial(), 100);
        assert!(!kb.is_grabbed());
        assert!(!ptr.is_grabbed());

        state.cursor_status = smithay::input::pointer::CursorImageStatus::Named(
            smithay::input::pointer::CursorIcon::Pointer,
        );
        state.set_keyboard_focus_with_sync(None, SERIAL_COUNTER.next_serial());
        assert!(kb.current_focus().is_none());
        assert!(matches!(
            state.cursor_status,
            smithay::input::pointer::CursorImageStatus::Named(
                smithay::input::pointer::CursorIcon::Default
            )
        ));
    }

    #[test]
    fn snap_target_geometry_partitions_usable_zone_seamlessly() {
        let usable = smithay::utils::Rectangle::new((0, 32).into(), (1920, 1000).into());
        let ssd_top = crate::ssd::SSD_TITLEBAR_HEIGHT;

        // 2/3 + 1/3
        let (l_loc, l_sz, _) =
            super::snap_target_geometry(super::SnapMode::LeftTwoThirds, usable, 0);
        let (r_loc, r_sz, _) =
            super::snap_target_geometry(super::SnapMode::RightOneThird, usable, 0);
        assert_eq!(l_loc.x, 0);
        assert_eq!(l_sz.unwrap().w + r_sz.unwrap().w, 1920);
        assert_eq!(l_loc.x + l_sz.unwrap().w, r_loc.x);

        // 3 columnas iguales
        let (c1, s1, _) = super::snap_target_geometry(super::SnapMode::LeftThird, usable, 0);
        let (c2, s2, _) = super::snap_target_geometry(super::SnapMode::CenterThird, usable, 0);
        let (c3, s3, _) = super::snap_target_geometry(super::SnapMode::RightThird, usable, 0);
        assert_eq!(c1.x + s1.unwrap().w, c2.x);
        assert_eq!(c2.x + s2.unwrap().w, c3.x);
        assert_eq!(s1.unwrap().w + s2.unwrap().w + s3.unwrap().w, 1920);

        // 25 / 50 / 25
        let (q1, qs1, _) = super::snap_target_geometry(super::SnapMode::LeftQuarter, usable, 0);
        let (q2, qs2, _) = super::snap_target_geometry(super::SnapMode::CenterHalf, usable, 0);
        let (q3, qs3, _) = super::snap_target_geometry(super::SnapMode::RightQuarter, usable, 0);
        assert_eq!(q1.x + qs1.unwrap().w, q2.x);
        assert_eq!(q2.x + qs2.unwrap().w, q3.x);
        assert_eq!(qs1.unwrap().w, 480);
        assert_eq!(qs2.unwrap().w, 960);
        assert_eq!(qs3.unwrap().w, 480);

        // Cuartos verticales con barra SSD (sin solapamiento de barra de título)
        let (tl_loc, tl_sz, _) =
            super::snap_target_geometry(super::SnapMode::TopLeftQuarter, usable, ssd_top);
        let (bl_loc, bl_sz, _) =
            super::snap_target_geometry(super::SnapMode::BottomLeftQuarter, usable, ssd_top);
        assert_eq!(tl_loc.y - ssd_top, 32);
        assert_eq!(tl_loc.y + tl_sz.unwrap().h, bl_loc.y - ssd_top);
        assert_eq!(bl_loc.y + bl_sz.unwrap().h, 1032);

        // Mitad superior e inferior
        let (t_loc, t_sz, _) = super::snap_target_geometry(super::SnapMode::TopHalf, usable, ssd_top);
        let (b_loc, b_sz, _) = super::snap_target_geometry(super::SnapMode::BottomHalf, usable, ssd_top);
        assert_eq!((t_loc.x, t_sz.unwrap().w), (0, 1920));
        assert_eq!(t_loc.y + t_sz.unwrap().h, b_loc.y - ssd_top);
        assert_eq!(b_loc.y + b_sz.unwrap().h, 1032);
    }

    #[test]
    fn window_menu_places_every_window_once_and_centers_inside_the_usable_zone() {
        use malus_de_common::ipc::WindowPlace as P;
        for (place, n) in [(P::Left, 1), (P::Restore, 1), (P::LeftAndRight, 2), (P::BottomAndTop, 2), (P::LeftAndQuarters, 3), (P::Quarters, 4)] {
            let modes = super::snap_modes_for_place(place).unwrap();
            assert_eq!(modes.len(), n);
            assert!(modes.iter().enumerate().all(|(i, m)| !modes[..i].contains(m)));
        }
        assert!(super::snap_modes_for_place(P::Center).is_none());

        let usable = smithay::utils::Rectangle::new((0, 32).into(), (1920, 1000).into());
        assert_eq!(super::centered_location(usable, (920, 600).into(), 0), (500, 232).into());
        // Más grande que la zona útil: pegada a su esquina, con su barra a la vista.
        assert_eq!(super::centered_location(usable, (2400, 1200).into(), 28), (0, 60).into());
    }

    #[test]
    fn matches_app_target_handles_malus_branches_and_reverse_dns_ids() {
        assert!(super::matches_app_target(
            "malus-de-branches",
            Some("dev.malus.Branches"),
            Some("Escritorio")
        ));
        assert!(super::matches_app_target(
            "dev.malus.branches",
            Some("dev.malus.Branches"),
            Some("Descargas")
        ));
        assert!(super::matches_app_target(
            "gnome-text-editor",
            Some("org.gnome.TextEditor"),
            Some("notas.txt")
        ));
        assert!(!super::matches_app_target(
            "malus-de-branches",
            Some("org.gnome.Ptyxis"),
            Some("Terminal")
        ));
    }

    #[test]
    fn file_chooser_windows_get_the_opening_zoom() {
        assert!(super::is_file_chooser_identifier("dev.malus.branches.filechooser"));
        assert!(super::is_file_chooser_identifier("dev.malus.branches.panel"));
        assert!(!super::is_file_chooser_identifier("dev.malus.branches"));
        assert!(!super::is_file_chooser_identifier("dev.malus.branches.quicklook"));
        // El panel suelto no es una hoja: no oscurece ni se ancla a otra ventana.
        assert!(!super::is_sheet_identifier("dev.malus.branches.panel"));
    }

    #[test]
    fn snap_transition_growing_waits_for_the_client_buffer() {
        use smithay::utils::{Point, Size};
        use std::time::Duration;

        let small = Size::from((800, 600));
        let big = Size::from((1920, 1048));
        let requested = std::time::Instant::now();
        let mut trans = super::SnapTransition::new(
            Point::from((100, 100)),
            small,
            Point::from((0, 32)),
            big,
            super::SNAP_TRANSITION_DURATION,
        )
        .synced_with_client(small);
        assert!(trans.configure_due(requested), "al crecer, el tamaño se pide enseguida");

        // Sin búfer grande, el rectángulo (y con él el desenfoque) no se mueve.
        let waiting = requested + Duration::from_millis(60);
        trans.on_client_commit(small, waiting);
        assert_eq!(trans.current_geometry(waiting).1, small);

        // Al llegar, arranca desde el principio.
        trans.on_client_commit(big, waiting);
        assert_eq!(trans.current_geometry(waiting).1, small);
        let end = waiting + super::SNAP_TRANSITION_DURATION;
        assert_eq!(trans.current_geometry(end).1, big);
        assert!(trans.is_finished(end));
    }

    #[test]
    fn snap_transition_growing_starts_anyway_if_the_client_never_answers() {
        use smithay::utils::{Point, Size};

        let small = Size::from((800, 600));
        let trans = super::SnapTransition::new(
            Point::from((100, 100)),
            small,
            Point::from((0, 32)),
            Size::from((1920, 1048)),
            super::SNAP_TRANSITION_DURATION,
        )
        .synced_with_client(small);
        let late = std::time::Instant::now()
            + super::SNAP_BUFFER_WAIT
            + super::SNAP_TRANSITION_DURATION;
        assert!(trans.is_finished(late));
    }

    #[test]
    fn snap_transition_shrinking_keeps_the_big_buffer_until_the_end() {
        use smithay::utils::{Logical, Point, Rectangle, Size};
        use std::time::Duration;

        let small = Size::from((800, 600));
        let big = Size::from((1920, 1048));
        let mut trans = super::SnapTransition::new(
            Point::from((0, 32)),
            big,
            Point::from((100, 100)),
            small,
            super::SNAP_TRANSITION_DURATION,
        )
        .synced_with_client(big);
        let t0 = trans.start_time;
        assert!(trans.restoring);
        assert!(!trans.configure_due(t0));

        // El búfer grande cubre todo el rectángulo animado: no hace falta respaldo.
        let geo: Rectangle<i32, Logical> = Rectangle::new(Point::from((0, 0)), big);
        for ms in [0, 60, 130, 220, 260] {
            let (_, _, _, clip, _, _, win_rect) =
                trans.render_geometry(geo, Point::from((0, 0)), 1.0, t0 + Duration::from_millis(ms));
            assert_eq!(clip, Some(win_rect));
        }

        // Se le pide el tamaño nuevo cuando al marco ya no le queda casi nada por encoger.
        let asked = t0 + Duration::from_millis(190);
        assert!(!trans.configure_due(t0 + Duration::from_millis(140)));
        assert!(trans.configure_due(asked));
        assert!(trans.current_geometry(asked).1.w - small.w < 8);
        // No termina hasta que llega el búfer pequeño.
        let end = t0 + super::SNAP_TRANSITION_DURATION;
        assert!(!trans.is_finished(end));
        assert!(trans.is_finished(end + super::SNAP_BUFFER_GRACE));
        trans.on_client_commit(small, end);
        assert!(trans.is_finished(end));
    }

    #[test]
    fn a_dialog_that_resizes_itself_keeps_its_corner_until_it_stops() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut r = super::TransientResize::new(t0);
        // Ajustes de tamaño al abrirse: siempre centrado.
        assert!(!r.resized(at(10), false));
        assert!(!r.resized(at(26), false));
        // Un cambio suelto se recentra; los que le siguen de cerca dejan la esquina quieta.
        assert!(!r.resized(at(1000), false));
        assert!(r.resized(at(1016), false));
        assert!(r.resized(at(1032), false));
        assert_eq!(r.remaining(at(1062)), Duration::from_millis(60));
        assert!(r.remaining(at(1122)).is_zero());
        // Terminado: otro cambio suelto se recentra, salvo que aún volviera al centro.
        r.held = false;
        assert!(!r.resized(at(2000), false));
        assert!(r.resized(at(3000), true));
    }

    #[test]
    fn sheet_resize_reveals_fixed_buffer_around_center() {
        use smithay::utils::{Logical, Point, Rectangle, Size};

        // Guardar compacto (432×146) → expandido (914×560), ambos centrados en (716, 473).
        let trans = super::SnapTransition::sheet_resize(
            Point::from((500, 400)),
            Size::from((432, 146)),
            Point::from((259, 193)),
            Size::from((914, 560)),
        );
        assert!(trans.centered_reveal);
        // El búfer nuevo (márgenes CSD de 10 px) ya tiene el tamaño final.
        let geo: Rectangle<i32, Logical> = Rectangle::new(Point::from((10, 10)), Size::from((914, 560)));
        let t0 = trans.start_time;
        let (eloc, esize, phys_loc, clip, c_off, c_size, win_rect) =
            trans.render_geometry(geo, Point::from((0, 0)), 1.0, t0);
        assert_eq!((eloc, esize), (Point::from((500, 400)), Size::from((432, 146))));
        // Búfer quieto en su sitio final; se ve sólo el rectángulo animado.
        assert_eq!(phys_loc, Point::from((249, 183)));
        assert_eq!(win_rect, Rectangle::new(Point::from((500, 400)), Size::from((432, 146))));
        assert_eq!(clip, Some(win_rect));
        assert_eq!(phys_loc + c_off, win_rect.loc);
        assert_eq!(c_size, win_rect.size);

        // Al contraer, el rectángulo grande sobresale del búfer pequeño: el recorte es más
        // estrecho y el compositor pinta el respaldo de transición.
        let back = super::SnapTransition::sheet_resize(
            Point::from((259, 193)),
            Size::from((914, 560)),
            Point::from((500, 400)),
            Size::from((432, 146)),
        );
        let small: Rectangle<i32, Logical> = Rectangle::new(Point::from((0, 0)), Size::from((432, 146)));
        let (_, _, _, clip, _, _, win_rect) =
            back.render_geometry(small, Point::from((0, 0)), 1.0, back.start_time);
        let clip = clip.expect("recorte");
        assert_eq!(clip, Rectangle::new(Point::from((500, 400)), Size::from((432, 146))));
        assert!(clip.size.w < win_rect.size.w);
    }

    #[test]
    fn snap_transition_render_geometry_keeps_static_1_to_1_scale() {
        use smithay::utils::{Logical, Point, Rectangle, Size};
        use std::time::Duration;

        let start_time = std::time::Instant::now();
        let trans = super::SnapTransition {
            start_time,
            duration: Duration::from_millis(220),
            start_loc: Point::from((100, 100)),
            start_size: Size::from((800, 600)),
            target_loc: Point::from((0, 32)),
            target_size: Size::from((1920, 1048)),
            centered_reveal: false,
            buffer_sync: super::SnapBufferSync::Ready,
            restoring: false,
            carried: false,
        };

        let mid = start_time + Duration::from_millis(110);

        // Antes de que el cliente envíe el buffer maximizado (geo = 800x600 con márgenes CSD 26px):
        // la superficie se posiciona 1:1 (phys_loc = effective_loc - geo.loc) y se recorta a 800x600.
        let uncommited_geo =
            Rectangle::<i32, Logical>::new(Point::from((26, 26)), Size::from((800, 600)));
        let (eff_loc, eff_sz, phys_loc_before, clip_before, _, _, win_rect_before) =
            trans.render_geometry(uncommited_geo, Point::from((0, 0)), 1.0, mid);
        assert_eq!(
            phys_loc_before,
            Point::from((eff_loc.x - 26, eff_loc.y - 26))
        );
        let clip_before = clip_before.expect("debe devolver recorte en transición");
        assert_eq!(clip_before.loc, win_rect_before.loc);
        assert_eq!(clip_before.size, Size::from((800, 600)));
        assert!(eff_sz.w > 800 && eff_sz.h > 600);

        // Una vez que el cliente confirma el tamaño maximizado (geo = 1920x1048 >= effective_size):
        // el recorte coincide exactamente con win_screen_rect y mantiene escala 1:1.
        let committed_geo =
            Rectangle::<i32, Logical>::new(Point::from((0, 0)), Size::from((1920, 1048)));
        let (eff_loc2, _, phys_loc_after, clip_after, _, _, win_rect_after) =
            trans.render_geometry(committed_geo, Point::from((0, 0)), 1.0, mid);
        assert_eq!(phys_loc_after, eff_loc2.to_physical_precise_round(1.0));
        assert_eq!(clip_after, Some(win_rect_after));
    }

    #[test]
    fn app_switcher_isolates_minimized_windows_to_primary_output_and_active_workspace() {
        // Pantalla principal + mismo escritorio -> sí se incluye
        assert!(super::should_include_minimized_in_app_switcher(true, 0, 0));
        assert!(super::should_include_minimized_in_app_switcher(true, 1, 1));

        // Pantalla principal + otro escritorio -> NO se incluye
        assert!(!super::should_include_minimized_in_app_switcher(true, 0, 1));

        // Pantalla secundaria (sin Dock) -> nunca se incluyen minimizadas
        assert!(!super::should_include_minimized_in_app_switcher(
            false, 0, 0
        ));
        assert!(!super::should_include_minimized_in_app_switcher(
            false, 1, 0
        ));
    }

    #[test]
    fn ssd_corner_drag_resolves_output_without_locking_pointer_mutex() {
        use smithay::{
            input::{
                pointer::{
                    AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent,
                    GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent,
                    GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent,
                    GrabStartData, MotionEvent, PointerGrab, PointerInnerHandle,
                    RelativeMotionEvent,
                },
                SeatHandler,
            },
            output::{Mode, Output, PhysicalProperties, Subpixel},
            reexports::wayland_server::Display,
            utils::{Logical, Point, Rectangle, Size, Transform, SERIAL_COUNTER},
        };

        let display: Display<super::MalusState> = Display::new().unwrap();
        let mut state = super::MalusState::new(&display);
        let pointer = state.seat.add_pointer();

        let output = Output::new(
            "DP-1".to_string(),
            PhysicalProperties {
                size: (1920, 1080).into(),
                subpixel: Subpixel::Unknown,
                make: "Malus".to_string(),
                model: "Test".to_string(),
            },
        );
        output.change_current_state(
            Some(Mode {
                size: (1920, 1080).into(),
                refresh: 60_000,
            }),
            Some(Transform::Normal),
            None,
            Some((0, 0).into()),
        );
        state.space.map_output(&output, (0, 0));

        let outputs = vec![(
            output.clone(),
            Rectangle::new((0, 0).into(), (1920, 1080).into()),
        )];
        // Ventana SSD arrastrada a esquina inferior derecha: cliente en y=1100 >= 1080, barra SSD en [1062, 1100).
        let resolved_bottom = super::resolve_origin_output_from_bounds(
            &outputs,
            Point::from((1400, 1100)),
            Size::from((800, 600)),
            crate::ssd::SSD_TITLEBAR_HEIGHT,
            None,
        );
        assert_eq!(resolved_bottom, Some(output.clone()));

        // Ventana arrastrada completamente fuera del borde izquierdo: cae al fallback de `last_pointer_location`.
        let resolved_left = super::resolve_origin_output_from_bounds(
            &outputs,
            Point::from((-900, 50)),
            Size::from((800, 600)),
            crate::ssd::SSD_TITLEBAR_HEIGHT,
            Some(Point::from((0.0, 50.0))),
        );
        assert_eq!(resolved_left, Some(output.clone()));

        struct CornerGrab {
            start_data: GrabStartData<super::MalusState>,
            output: Output,
        }
        impl PointerGrab<super::MalusState> for CornerGrab {
            fn motion(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                _focus: Option<(
                    <super::MalusState as SeatHandler>::PointerFocus,
                    Point<f64, Logical>,
                )>,
                event: &MotionEvent,
            ) {
                data.last_pointer_location = Some(event.location);
                handle.motion(data, None, event);
                let _ = data.has_fullscreen_window_on_output(&self.output);
                data.update_ssd_hover(event.location);
            }
            fn relative_motion(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                focus: Option<(
                    <super::MalusState as SeatHandler>::PointerFocus,
                    Point<f64, Logical>,
                )>,
                event: &RelativeMotionEvent,
            ) {
                handle.relative_motion(data, focus, event);
            }
            fn button(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &ButtonEvent,
            ) {
                data.last_pointer_location = Some(handle.current_location());
                smithay::wayland::selection::data_device::ClientDndGrabHandler::dropped(
                    data,
                    None,
                    true,
                    data.seat.clone(),
                );
                handle.unset_grab(self, data, event.serial, event.time, false);
                data.update_ssd_hover(handle.current_location());
            }
            fn axis(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                details: AxisFrame,
            ) {
                handle.axis(data, details);
            }
            fn frame(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
            ) {
                handle.frame(data);
            }
            fn gesture_swipe_begin(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GestureSwipeBeginEvent,
            ) {
                handle.gesture_swipe_begin(data, event);
            }
            fn gesture_swipe_update(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GestureSwipeUpdateEvent,
            ) {
                handle.gesture_swipe_update(data, event);
            }
            fn gesture_swipe_end(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GestureSwipeEndEvent,
            ) {
                handle.gesture_swipe_end(data, event);
            }
            fn gesture_pinch_begin(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GesturePinchBeginEvent,
            ) {
                handle.gesture_pinch_begin(data, event);
            }
            fn gesture_pinch_update(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GesturePinchUpdateEvent,
            ) {
                handle.gesture_pinch_update(data, event);
            }
            fn gesture_pinch_end(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GesturePinchEndEvent,
            ) {
                handle.gesture_pinch_end(data, event);
            }
            fn gesture_hold_begin(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GestureHoldBeginEvent,
            ) {
                handle.gesture_hold_begin(data, event);
            }
            fn gesture_hold_end(
                &mut self,
                data: &mut super::MalusState,
                handle: &mut PointerInnerHandle<'_, super::MalusState>,
                event: &GestureHoldEndEvent,
            ) {
                handle.gesture_hold_end(data, event);
            }
            fn start_data(&self) -> &GrabStartData<super::MalusState> {
                &self.start_data
            }
            fn unset(&mut self, data: &mut super::MalusState) {
                data.ssd.grab_active = false;
            }
        }

        state.ssd.grab_active = true;
        pointer.set_grab(
            &mut state,
            CornerGrab {
                start_data: GrabStartData {
                    focus: None,
                    button: 0x110,
                    location: (1800.0, 1000.0).into(),
                },
                output: output.clone(),
            },
            SERIAL_COUNTER.next_serial(),
            smithay::input::pointer::Focus::Clear,
        );
        pointer.motion(
            &mut state,
            None,
            &MotionEvent {
                location: (1919.0, 1079.0).into(),
                serial: SERIAL_COUNTER.next_serial(),
                time: 10,
            },
        );
        pointer.button(
            &mut state,
            &ButtonEvent {
                button: 0x110,
                state: smithay::backend::input::ButtonState::Released,
                serial: SERIAL_COUNTER.next_serial(),
                time: 20,
            },
        );
        assert_eq!(
            state.last_pointer_location,
            Some(Point::from((1919.0, 1079.0)))
        );
        assert!(!state.ssd.grab_active);
    }

    #[test]
    fn quick_look_windows_skip_black_hole_close_effect() {
        assert!(super::should_skip_black_hole_for_app_id(Some(
            "dev.malus.Branches.QuickLook"
        )));
        assert!(super::should_skip_black_hole_for_app_id(Some(
            "org.malus.de.screenshot-ui-1234"
        )));
        assert!(!super::should_skip_black_hole_for_app_id(Some(
            "dev.malus.Preview"
        )));
        assert!(!super::should_skip_black_hole_for_app_id(Some(
            "dev.malus.Branches"
        )));
        assert!(!super::should_skip_black_hole_for_app_id(None));
    }

    #[test]
    fn close_button_offset_matches_ssd_and_csd_window_families() {
        assert_eq!(
            super::MalusState::close_button_offset_for_app_id(Some("org.test.App"), false, true),
            (crate::ssd::BTN_CLOSE_X, crate::ssd::BTN_Y)
        );
        assert_eq!(
            super::MalusState::close_button_offset_for_app_id(
                Some("dev.malus.Branches"),
                false,
                false
            ),
            (23.0, 26.0)
        );
        assert_eq!(
            super::MalusState::close_button_offset_for_app_id(
                Some("dev.malus.Settings"),
                false,
                false
            ),
            (23.0, 26.0)
        );
        assert_eq!(
            super::MalusState::close_button_offset_for_app_id(Some("antigravity"), false, false),
            (21.0, 17.5)
        );
        assert_eq!(
            super::MalusState::close_button_offset_for_app_id(Some("firefox"), true, false),
            (23.0, 18.0)
        );
        assert_eq!(
            super::MalusState::close_button_offset_for_app_id(
                Some("org.gnome.TextEditor"),
                false,
                false
            ),
            (21.0, 23.0)
        );
    }

    #[test]
    fn csd_close_zone_covers_left_and_right_headerbars() {
        assert_eq!(
            super::MalusState::is_in_csd_close_zone(20.0, 24.0, 900.0),
            Some(false)
        );
        assert_eq!(
            super::MalusState::is_in_csd_close_zone(878.0, 24.0, 900.0),
            Some(true)
        );
        assert_eq!(
            super::MalusState::is_in_csd_close_zone(450.0, 24.0, 900.0),
            None
        );
        assert_eq!(
            super::MalusState::is_in_csd_close_zone(20.0, 120.0, 900.0),
            None
        );
    }

    #[test]
    fn initial_bounds_and_clamping_respect_usable_zone_without_min_inflation() {
        use smithay::utils::{Logical, Rectangle, Size};
        let usable = Rectangle::<i32, Logical>::new((0, 36).into(), (1920, 960).into());
        assert_eq!(
            super::max_window_size_in_usable_zone(usable, 0),
            Size::from((1920, 960))
        );
        let ssd_max =
            super::max_window_size_in_usable_zone(usable, crate::ssd::SSD_TITLEBAR_HEIGHT);
        assert_eq!(
            ssd_max,
            Size::from((1920, 960 - crate::ssd::SSD_TITLEBAR_HEIGHT))
        );

        // Ventanas pequeñas mantienen el tamaño de su contenido (no se inflan a 320x240)
        assert_eq!(
            super::clamp_size_to_bounds(Size::from((210, 140)), ssd_max),
            Size::from((210, 140))
        );
        // Ventanas enormes o tamaños recordados de un monitor mayor quedan acotados al área útil
        assert_eq!(
            super::clamp_size_to_bounds(Size::from((3840, 2160)), ssd_max),
            ssd_max
        );
    }

    #[test]
    fn centered_window_location_centers_csd_and_ssd_inside_usable_zone() {
        use smithay::utils::{Logical, Point, Rectangle};
        let usable = Rectangle::<i32, Logical>::new((100, 36).into(), (1600, 900).into());

        // Ventana CSD con sombra de 24px (geometry.loc = (24, 24))
        let csd_geo = Rectangle::new((24, 24).into(), (800, 500).into());
        assert_eq!(
            super::centered_window_location(usable, csd_geo, 0),
            Point::from((100 + 400 - 24, 36 + 200 - 24))
        );

        // Ventana SSD cuya barra de título mide SSD_TITLEBAR_HEIGHT por encima de loc.y
        let ssd_h = crate::ssd::SSD_TITLEBAR_HEIGHT;
        let ssd_geo = Rectangle::new((0, 0).into(), (800, 900 - ssd_h).into());
        let loc = super::centered_window_location(usable, ssd_geo, ssd_h);
        assert_eq!(loc, Point::from((100 + 400, 36 + ssd_h)));

        // Sin posición guardada (`None`), usa la posición centrada
        assert_eq!(
            super::clamped_or_centered_window_location(usable, csd_geo, 0, None),
            Point::from((100 + 400 - 24, 36 + 200 - 24))
        );

        // Con posición visible guardada dentro del área útil, la restaura compensando sombra CSD
        assert_eq!(
            super::clamped_or_centered_window_location(
                usable,
                csd_geo,
                0,
                Some(Point::from((260, 120))),
            ),
            Point::from((260 - 24, 120 - 24))
        );

        // Si la posición guardada excede los bordes del escritorio o invade la Top Bar, se acota a `usable`
        assert_eq!(
            super::clamped_or_centered_window_location(
                usable,
                csd_geo,
                0,
                Some(Point::from((5000, -40))),
            ),
            Point::from((100 + 1600 - 800 - 24, 36 - 24))
        );
    }

    #[test]
    fn adjacent_window_location_places_secondary_windows_beside_the_pointer() {
        use smithay::utils::{Logical, Point, Rectangle};
        let usable = Rectangle::<i32, Logical>::new((0, 36).into(), (1920, 1008).into());
        let win = Rectangle::from_size((316, 720).into());

        // Cabe a la derecha del puntero.
        assert_eq!(
            super::adjacent_window_location(usable, win, 0, Point::from((100, 100))),
            Point::from((116, 100))
        );

        // Cerca del borde derecho: se coloca a la izquierda.
        assert_eq!(
            super::adjacent_window_location(usable, win, 0, Point::from((1800, 100))),
            Point::from((1468, 100))
        );

        // Cerca del borde inferior: se acota verticalmente.
        assert_eq!(
            super::adjacent_window_location(usable, win, 0, Point::from((100, 1000))),
            Point::from((116, 324))
        );

        // Compensa el offset de las sombras CSD (`win_geo.loc`).
        let win_with_shadow = Rectangle::new((-8, -8).into(), (316, 720).into());
        assert_eq!(
            super::adjacent_window_location(usable, win_with_shadow, 0, Point::from((100, 100))),
            Point::from((124, 108))
        );
    }

    #[test]
    fn a_menu_opened_next_to_the_dock_can_unfold_upwards() {
        use smithay::utils::{Point, Rectangle, Size};
        let free = Rectangle::new(Point::from((0, 26)), Size::from((1536, 670)));
        let at = |y| Rectangle::new(Point::from((760, y)), Size::from((1, 1)));
        assert_eq!(super::popup_target_reaching_anchor(free, at(400)), free);
        let reached = super::popup_target_reaching_anchor(free, at(740));
        assert_eq!((reached.loc.y, reached.loc.y + reached.size.h), (26, 741));
    }

    #[test]
    fn popup_target_is_expressed_in_the_direct_parent_space() {
        use smithay::utils::{Logical, Point, Rectangle};
        let usable = Rectangle::<i32, Logical>::new((0, 36).into(), (1920, 1008).into());

        // Popup directo de una layer surface a pantalla completa en el origen.
        assert_eq!(
            super::popup_target_in_parent_space(usable, Point::from((0, 0)), Point::from((0, 0))),
            Rectangle::new((0, 36).into(), (1920, 1008).into())
        );

        // Layer surface en un monitor secundario con origen global (1920, 0).
        let usable_secondary =
            Rectangle::<i32, Logical>::new((1920, 36).into(), (1920, 1008).into());
        assert_eq!(
            super::popup_target_in_parent_space(
                usable_secondary,
                Point::from((1920, 0)),
                Point::from((0, 0)),
            ),
            Rectangle::new((0, 36).into(), (1920, 1008).into())
        );

        // Submenú anidado: se descuenta el desplazamiento del popup padre.
        assert_eq!(
            super::popup_target_in_parent_space(
                usable,
                Point::from((0, 0)),
                Point::from((300, 40))
            ),
            Rectangle::new((-300, -4).into(), (1920, 1008).into())
        );
    }

    #[test]
    fn migrate_orphaned_windows_and_pointer_when_secondary_output_is_removed() {
        use smithay::{
            output::{Mode, Output, PhysicalProperties, Subpixel},
            reexports::wayland_server::Display,
            utils::{Point, Size, Transform},
        };

        let display: Display<super::MalusState> = Display::new().unwrap();
        let mut state = super::MalusState::new(&display);
        let _pointer = state.seat.add_pointer();

        let primary = Output::new(
            "DP-1".to_string(),
            PhysicalProperties {
                size: (600, 340).into(),
                subpixel: Subpixel::Unknown,
                make: "Malus".to_string(),
                model: "Primary".to_string(),
            },
        );
        let p_mode = Mode {
            size: (1920, 1080).into(),
            refresh: 60_000,
        };
        primary.change_current_state(
            Some(p_mode),
            Some(Transform::Normal),
            None,
            Some((0, 0).into()),
        );
        primary.set_preferred(p_mode);
        state.space.map_output(&primary, (0, 0));

        // Puntero estaba en el segundo monitor (x=2400) ya desmapeado de Space
        state.last_pointer_location = Some(Point::from((2400.0, 500.0)));
        state.migrate_orphaned_windows_and_pointer();

        assert_eq!(
            state.last_pointer_location,
            Some(Point::from((960.0, 540.0)))
        );
        assert_eq!(state.space.outputs().count(), 1);
        let _ = Size::<i32, smithay::utils::Logical>::from((0, 0));
    }

    #[test]
    fn session_lock_queries_do_not_deadlock_while_output_layer_map_is_locked() {
        use smithay::{
            output::{Mode, Output, PhysicalProperties, Subpixel},
            reexports::wayland_server::Display,
            utils::{Transform, SERIAL_COUNTER},
        };

        let display: Display<super::MalusState> = Display::new().unwrap();
        let mut state = super::MalusState::new(&display);
        let _keyboard = state
            .seat
            .add_keyboard(Default::default(), 200, 200)
            .unwrap();

        let output = Output::new(
            "DP-1".to_string(),
            PhysicalProperties {
                size: (600, 340).into(),
                subpixel: Subpixel::Unknown,
                make: "Malus".to_string(),
                model: "Primary".to_string(),
            },
        );
        let mode = Mode {
            size: (1920, 1080).into(),
            refresh: 60_000,
        };
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            None,
            Some((0, 0).into()),
        );
        output.set_preferred(mode);
        state.space.map_output(&output, (0, 0));

        // Simula el estado del bucle de renderizado DRM/Winit manteniendo bloqueado `LayerMap`
        let held_layer_map = smithay::desktop::layer_map_for_output(&output);
        assert!(!state.is_session_locked());
        assert!(state.lock_focus_surface().is_none());

        // Verificar que preparar el OSD de teclas multimedia con `LayerMap` bloqueado no cause deadlock
        let now = std::time::Instant::now();
        state.media_keys.show_osd(
            "DP-1".to_string(),
            crate::media_keys::OsdIconKind::VolumeMedium,
            "Volumen",
            "50%",
            Some(50.0),
            false,
            now,
        );
        let output_geo = state.space.output_geometry(&output).unwrap_or_default();
        let usable_zone = state.usable_zone_from_layer_map(&output, &held_layer_map);
        let osd_prepared = state.media_keys.prepare_content(
            "DP-1",
            output_geo,
            usable_zone,
            1.0,
            crate::media_keys::OsdLook::new(&state.control_center_cfg, false, true),
            now,
        );
        assert!(osd_prepared.is_some());

        state.ext_session_locked = true;
        assert!(state.is_session_locked());
        state.set_keyboard_focus_with_sync(None, SERIAL_COUNTER.next_serial());
    }

    /// En fila, un clic en una vecina la abre y uno fuera cancela. Pasar por encima no elige: la fila
    /// se movería bajo el puntero.
    #[test]
    fn app_switcher_row_opens_the_clicked_neighbour() {
        use crate::app_switcher::DeckArrangement;
        use malus_de_common::{config::AppSwitcherStyle, ipc::AppSwitcherItem};
        use smithay::output::{Mode, Output, PhysicalProperties, Scale, Subpixel};

        let display: smithay::reexports::wayland_server::Display<super::MalusState> =
            smithay::reexports::wayland_server::Display::new().unwrap();
        let mut state = super::MalusState::new(&display);
        state.app_switcher_style = AppSwitcherStyle::Row;
        let out = Output::new(
            "DP-1".to_string(),
            PhysicalProperties {
                size: (600, 340).into(),
                subpixel: Subpixel::Unknown,
                make: "Malus".to_string(),
                model: "DP-1".to_string(),
            },
        );
        let mode = Mode { size: (3840, 2160).into(), refresh: 60_000 };
        out.change_current_state(Some(mode), None, Some(Scale::Fractional(2.0)), Some((0, 0).into()));
        state.space.map_output(&out, (0, 0));

        // Sin ventana detrás cuentan como 1080 × 700: con la 1 en el centro, la 0 asoma hasta x = 380.
        let open = |state: &mut super::MalusState| {
            state.app_switcher.items = (0..3)
                .map(|i| AppSwitcherItem {
                    window_id: 9000 + i,
                    app_id: format!("app{i}"),
                    title: format!("App {i}"),
                    icon_name: None,
                    is_minimized: false,
                    on_screen: true,
                    fullscreen: false,
                })
                .collect();
            state.app_switcher.selected_index = 1;
            state.app_switcher.is_active = true;
            state.app_switcher.deck.arrangement = DeckArrangement::Row;
            let now = std::time::Instant::now();
            state.app_switcher.deck.reset_on_open(Some("DP-1".into()), 1, Default::default(), now);
        };

        open(&mut state);
        assert!(state.deck_should_render_on_output("DP-1"));
        assert!(state.handle_app_switcher_pointer_motion((370.0, 560.0).into()));
        assert_eq!(state.app_switcher.selected_index, 1);
        assert!(state.handle_app_switcher_pointer_button((370.0, 560.0).into(), 0x110, true));
        assert_eq!(state.app_switcher.selected_index, 0);
        assert!(!state.app_switcher.is_active && !state.app_switcher.deck.target_open);

        open(&mut state);
        // El hueco entre dos ventanas es fondo.
        assert!(state.handle_app_switcher_pointer_button((400.0, 560.0).into(), 0x110, true));
        assert_eq!(state.app_switcher.selected_index, 1);
        assert!(!state.app_switcher.is_active);
    }

    /// Barra de Alt+Tab en una segunda pantalla con escala: el ratón elige, solo se repinta al cambiar algo
    /// y al soltar se funde con el icono elegido.
    #[test]
    fn app_switcher_bar_follows_the_pointer_and_fades_out() {
        use malus_de_common::{config::AppSwitcherStyle, ipc::AppSwitcherItem};
        use smithay::output::{Mode, Output, PhysicalProperties, Scale, Subpixel};
        use std::time::{Duration, Instant};

        let display: smithay::reexports::wayland_server::Display<super::MalusState> =
            smithay::reexports::wayland_server::Display::new().unwrap();
        let mut state = super::MalusState::new(&display);
        state.app_switcher_style = AppSwitcherStyle::Classic;
        for (name, x) in [("DP-1", 0), ("DP-2", 1920)] {
            let out = Output::new(
                name.to_string(),
                PhysicalProperties {
                    size: (600, 340).into(),
                    subpixel: Subpixel::Unknown,
                    make: "Malus".to_string(),
                    model: name.to_string(),
                },
            );
            let mode = Mode { size: (3840, 2160).into(), refresh: 60_000 };
            out.change_current_state(Some(mode), None, Some(Scale::Fractional(2.0)), Some((x, 0).into()));
            state.space.map_output(&out, (x, 0));
        }
        let open = |state: &mut super::MalusState| {
            state.app_switcher.items = (0..4)
                .map(|i| AppSwitcherItem {
                    window_id: 9000 + i,
                    app_id: format!("app{i}"),
                    title: format!("App {i}"),
                    icon_name: None,
                    is_minimized: false,
                    on_screen: true,
                    fullscreen: false,
                })
                .collect();
            state.app_switcher.selected_index = 1;
            state.app_switcher.is_active = true;
            state.app_switcher.bar.open(Some("DP-2".into()));
            state.tick_app_switcher(Instant::now());
            assert!(state.take_app_switcher_dirty());
        };
        // Cuatro iconos: 578 × 176 puntos en el centro de DP-2.
        let icon = |i: usize| (1920.0 + 960.0 - 289.0 + 36.0 + 134.0 * i as f64 + 52.0, 540.0).into();

        open(&mut state);
        assert!(state.handle_app_switcher_pointer_motion(icon(1)));
        state.tick_app_switcher(Instant::now());
        assert!(!state.take_app_switcher_dirty(), "sin cambios no se repinta");
        state.handle_app_switcher_pointer_motion(icon(3));
        assert_eq!(state.app_switcher.selected_index, 3);
        state.handle_app_switcher_pointer_motion((960.0, 540.0).into());
        assert_eq!(state.app_switcher.selected_index, 3, "la otra pantalla no cuenta");
        state.tick_app_switcher(Instant::now());
        assert!(state.take_app_switcher_dirty());

        // El borde del panel no hace nada; fuera, se descarta.
        assert!(state.handle_app_switcher_pointer_button((1920.0 + 960.0 - 285.0, 540.0).into(), 0x110, true));
        assert!(state.app_switcher.is_active);
        assert!(state.handle_app_switcher_pointer_button((2000.0, 50.0).into(), 0x110, true));
        assert!(!state.app_switcher.is_active && state.app_switcher.bar.is_closing());

        // Un clic elige ese icono y la barra se funde.
        open(&mut state);
        assert!(state.handle_app_switcher_pointer_button(icon(2), 0x110, true));
        assert_eq!(state.app_switcher.selected_index, 2);
        assert!(!state.app_switcher.is_active && state.app_switcher.bar.is_closing());
        state.tick_app_switcher(Instant::now() + Duration::from_millis(400));
        assert!(!state.app_switcher.bar.is_visible() && state.take_app_switcher_dirty());

        // Al bloquear la sesión desaparece sin fundido.
        open(&mut state);
        state.dismiss_app_switcher_immediately();
        assert!(!state.app_switcher.bar.is_visible());
    }

    #[test]
    fn commit_ignores_non_root_surfaces_for_window_centering() {
        let state_src = include_str!("state.rs");
        assert!(state_src.contains("fn is_root_window_surface"));
        assert!(state_src.contains("if is_root_window_surface(&window, surface)"));
        assert!(state_src.contains("if is_root_window_surface(&win, surface)"));
    }

    #[test]
    fn primary_output_for_config_selects_configured_primary_display() {
        use malus_de_common::config::{DisplayOutputConfig, DisplaysConfig};
        use smithay::{
            output::{Mode, Output, PhysicalProperties, Subpixel},
            reexports::wayland_server::Display,
            utils::Transform,
        };

        let display: Display<super::MalusState> = Display::new().unwrap();
        let mut state = super::MalusState::new(&display);

        let make_out = |name: &str, x: i32| {
            let out = Output::new(
                name.to_string(),
                PhysicalProperties {
                    size: (600, 340).into(),
                    subpixel: Subpixel::Unknown,
                    make: "Malus".to_string(),
                    model: name.to_string(),
                },
            );
            let mode = Mode {
                size: (1920, 1080).into(),
                refresh: 60_000,
            };
            out.change_current_state(
                Some(mode),
                Some(Transform::Normal),
                None,
                Some((x, 0).into()),
            );
            out.set_preferred(mode);
            out
        };

        let out1 = make_out("DP-1", 0);
        let out2 = make_out("DP-2", 1920);
        state.space.map_output(&out1, (0, 0));
        state.space.map_output(&out2, (1920, 0));

        let mut cfg = DisplaysConfig::default();
        cfg.outputs = vec![
            DisplayOutputConfig {
                connector: "DP-1".to_string(),
                name: "DP-1".to_string(),
                width: 1920,
                height: 1080,
                refresh_rate: 60.0,
                modes: vec![],
                x: 0,
                y: 0,
                scale: 1.0,
                primary: false,
                brightness: 100.0,
                diagonal_inches: None,
                ..Default::default()
            },
            DisplayOutputConfig {
                connector: "DP-2".to_string(),
                name: "DP-2".to_string(),
                width: 1920,
                height: 1080,
                refresh_rate: 60.0,
                modes: vec![],
                x: 1920,
                y: 0,
                scale: 1.0,
                primary: true,
                brightness: 100.0,
                diagonal_inches: None,
                ..Default::default()
            },
        ];

        assert_eq!(
            state.primary_output_for_config(&cfg).map(|o| o.name()),
            Some("DP-2".to_string())
        );
        // Si DP-2 ya no está mapeado (desconectado), el monitor sobreviviente pasa a ser primario.
        state.space.unmap_output(&out2);
        assert_eq!(
            state.primary_output_for_config(&cfg).map(|o| o.name()),
            Some("DP-1".to_string())
        );
        assert!(super::is_primary_shell_layer_namespace("malus-top-bar"));
        assert!(super::is_primary_shell_layer_namespace("malus-dock"));
        assert!(!super::is_primary_shell_layer_namespace("malus-wallpaper"));
    }

    #[test]
    fn compute_auto_tiling_slots_partitions_without_overlap() {
        let usable = smithay::utils::Rectangle::new((0, 36).into(), (1920, 1000).into());
        assert!(super::compute_auto_tiling_slots(0, usable, 8).is_empty());

        for count in 1..=6 {
            let slots = super::compute_auto_tiling_slots(count, usable, 8);
            assert_eq!(slots.len(), count);
            for (i, a) in slots.iter().enumerate() {
                assert!(
                    usable.contains_rect(*a),
                    "slot {i} out of usable bounds: {a:?}"
                );
                for (j, b) in slots.iter().enumerate().skip(i + 1) {
                    assert!(
                        !a.overlaps(*b),
                        "slots {i} and {j} overlap for count={count}: {a:?} vs {b:?}"
                    );
                }
            }
        }

        // Ultrawide (relación >= 2.1:1): con 3 ventanas deben ser 3 columnas de altura completa.
        let ultrawide = smithay::utils::Rectangle::new((0, 36).into(), (3440, 1400).into());
        let uw_slots = super::compute_auto_tiling_slots(3, ultrawide, 8);
        assert_eq!(uw_slots.len(), 3);
        assert_eq!(uw_slots[0].size.h, uw_slots[1].size.h);
        assert_eq!(uw_slots[1].size.h, uw_slots[2].size.h);
        assert!(uw_slots[0].loc.x < uw_slots[1].loc.x);
        assert!(uw_slots[1].loc.x < uw_slots[2].loc.x);
    }

    #[test]
    fn auto_tiling_capacity_scales_with_logical_resolution() {
        use smithay::utils::Size;

        // Pantallas pequeñas (< 2000 lógico) -> 2 ventanas
        assert_eq!(super::auto_tiling_capacity_for_size(Size::from((1366, 768))), 2);
        assert_eq!(super::auto_tiling_capacity_for_size(Size::from((1920, 1080))), 2);
        assert_eq!(super::auto_tiling_capacity_for_size(Size::from((1999, 1080))), 2);

        // Pantallas grandes (2000..3199 lógico) -> 3 ventanas
        assert_eq!(super::auto_tiling_capacity_for_size(Size::from((2000, 1080))), 3);
        assert_eq!(super::auto_tiling_capacity_for_size(Size::from((2560, 1440))), 3);
        assert_eq!(super::auto_tiling_capacity_for_size(Size::from((2880, 1620))), 3);
        assert_eq!(super::auto_tiling_capacity_for_size(Size::from((3199, 1800))), 3);

        // Pantallas enormes (>= 3200 lógico) -> 6 ventanas
        assert_eq!(super::auto_tiling_capacity_for_size(Size::from((3200, 1800))), 6);
        assert_eq!(super::auto_tiling_capacity_for_size(Size::from((3440, 1440))), 6);
        assert_eq!(super::auto_tiling_capacity_for_size(Size::from((3840, 2160))), 6);
        assert_eq!(super::auto_tiling_capacity_for_size(Size::from((5120, 1440))), 6);
    }

    #[test]
    fn auto_tiling_single_monitor_overflows_by_resolution_tier() {
        use super::NewWindowTileTarget;

        // Pantalla pequeña (cap = 2): 1ª y 2ª en escritorio 0; 3ª -> escritorio 1; 5ª -> crea escritorio 2.
        assert_eq!(
            super::plan_new_window_placement(&[2], 0, &[1], 0, &[1, 0], 8),
            NewWindowTileTarget::CurrentWorkspace { output_idx: 0 }
        );
        assert_eq!(
            super::plan_new_window_placement(&[2], 0, &[2], 0, &[2, 0], 8),
            NewWindowTileTarget::ExistingWorkspace { workspace_idx: 1 }
        );
        assert_eq!(
            super::plan_new_window_placement(&[2], 0, &[2], 1, &[2, 2], 8),
            NewWindowTileTarget::CreateWorkspace { workspace_idx: 2 }
        );

        // Pantalla grande (cap = 3): hasta 3 en escritorio 0; 4ª -> escritorio 1.
        assert_eq!(
            super::plan_new_window_placement(&[3], 0, &[2], 0, &[2, 0], 8),
            NewWindowTileTarget::CurrentWorkspace { output_idx: 0 }
        );
        assert_eq!(
            super::plan_new_window_placement(&[3], 0, &[3], 0, &[3, 0], 8),
            NewWindowTileTarget::ExistingWorkspace { workspace_idx: 1 }
        );

        // Pantalla enorme (cap = 6): hasta 6 en escritorio 0; 7ª -> escritorio 1.
        assert_eq!(
            super::plan_new_window_placement(&[6], 0, &[5], 0, &[5, 0], 8),
            NewWindowTileTarget::CurrentWorkspace { output_idx: 0 }
        );
        assert_eq!(
            super::plan_new_window_placement(&[6], 0, &[6], 0, &[6, 0], 8),
            NewWindowTileTarget::ExistingWorkspace { workspace_idx: 1 }
        );
    }

    #[test]
    fn auto_tiling_fills_secondary_monitor_before_second_workspace() {
        use super::NewWindowTileTarget;

        // Monitor principal grande (cap=3) + monitor secundario pequeño (cap=2) => 5 por escritorio.
        let caps = [3, 2];

        // Ventana 4 cuando el principal está lleno (3/3) y el secundario vacío (0/2) -> monitor secundario en mismo escritorio.
        assert_eq!(
            super::plan_new_window_placement(&caps, 0, &[3, 0], 0, &[3, 0], 8),
            NewWindowTileTarget::CurrentWorkspace { output_idx: 1 }
        );
        // Ventana 5 -> llena segundo hueco del monitor secundario en el mismo escritorio.
        assert_eq!(
            super::plan_new_window_placement(&caps, 0, &[3, 1], 0, &[4, 0], 8),
            NewWindowTileTarget::CurrentWorkspace { output_idx: 1 }
        );
        // Ventana 6 -> ambos monitores llenos (3/3 y 2/2) => desborda a Escritorio 2.
        assert_eq!(
            super::plan_new_window_placement(&caps, 0, &[3, 2], 0, &[5, 0], 8),
            NewWindowTileTarget::ExistingWorkspace { workspace_idx: 1 }
        );

        // Con los 8 escritorios completamente llenos, degrada al monitor menos cargado sin perder la ventana.
        let all_full = [5; 8];
        assert_eq!(
            super::plan_new_window_placement(&caps, 0, &[3, 2], 7, &all_full, 8),
            NewWindowTileTarget::FallbackWorkspace {
                workspace_idx: 7,
                output_idx: 1
            }
        );
    }

    #[test]
    fn auto_tiling_rebalance_distributes_across_monitors_and_workspaces() {
        // Principal grande (3) + secundario pequeño (2), 7 ventanas abiertas todas en monitor 0.
        let plan = super::plan_active_workspace_rebalance(
            &[3, 2],
            &[0, 0, 0, 0, 0, 0, 0],
            0,
            &[7, 0],
            8,
        );
        assert_eq!(plan.per_output, vec![vec![0, 1, 2], vec![3, 4]]);
        assert_eq!(plan.overflow_to_workspaces, vec![(5, 1), (6, 1)]);

        // Rebalanceo masivo (12 ventanas en 2+2 monitores, 2 escritorios iniciales):
        // 4 en ws 0, 4 en ws 1, 4 en nuevo ws 2.
        let plan_many = super::plan_active_workspace_rebalance(
            &[2, 2],
            &[0; 12],
            0,
            &[12, 0],
            8,
        );
        assert_eq!(plan_many.per_output, vec![vec![0, 1], vec![2, 3]]);
        assert_eq!(
            plan_many.overflow_to_workspaces,
            vec![
                (4, 1),
                (5, 1),
                (6, 1),
                (7, 1),
                (8, 2),
                (9, 2),
                (10, 2),
                (11, 2),
            ]
        );
    }

    #[test]
    fn dock_auto_hide_zone_detects_screen_edges_and_dock_body() {
        use malus_de_common::config::DockPosition;
        let out = smithay::utils::Rectangle::new((0, 0).into(), (2560, 1440).into());
        let dock_bottom = Some(smithay::utils::Rectangle::new(
            (1000, 1320).into(),
            (560, 116).into(),
        ));
        assert!(super::MalusState::is_pointer_on_dock_auto_hide_zone(
            smithay::utils::Point::from((100.0, 1438.0)),
            out,
            DockPosition::Bottom,
            4,
            36,
            46,
            None,
        ));
        assert!(super::MalusState::is_pointer_on_dock_auto_hide_zone(
            smithay::utils::Point::from((1200.0, 1380.0)),
            out,
            DockPosition::Bottom,
            4,
            36,
            46,
            dock_bottom,
        ));
        // Zona transparente de headroom superior (y=1330) no debe retener el auto-hide
        assert!(!super::MalusState::is_pointer_on_dock_auto_hide_zone(
            smithay::utils::Point::from((1200.0, 1330.0)),
            out,
            DockPosition::Bottom,
            4,
            36,
            46,
            dock_bottom,
        ));
        assert!(!super::MalusState::is_pointer_on_dock_auto_hide_zone(
            smithay::utils::Point::from((1200.0, 900.0)),
            out,
            DockPosition::Bottom,
            4,
            36,
            46,
            dock_bottom,
        ));

        assert!(super::MalusState::is_pointer_on_dock_auto_hide_zone(
            smithay::utils::Point::from((2.0, 700.0)),
            out,
            DockPosition::Left,
            4,
            36,
            46,
            None,
        ));
        assert!(!super::MalusState::is_pointer_on_dock_auto_hide_zone(
            smithay::utils::Point::from((2.0, 20.0)),
            out,
            DockPosition::Left,
            4,
            36,
            46,
            None,
        ));
        assert!(super::MalusState::is_pointer_on_dock_auto_hide_zone(
            smithay::utils::Point::from((2558.0, 700.0)),
            out,
            DockPosition::Right,
            4,
            36,
            46,
            None,
        ));
    }

    #[test]
    fn layer_destroy_commit_guard_prevents_smithay_invalid_size_disconnect() {
        let state_src = include_str!("state.rs");
        assert!(state_src.contains("struct LayerRoleDestroyedMarker"));
        assert!(state_src.contains("fn new_surface(&mut self, surface: &WlSurface)"));
        assert!(state_src.contains("marker.0.store(true, Ordering::Release)"));
        assert!(state_src.contains("marker.0.store(false, Ordering::Release)"));
        assert!(state_src.contains("pending.size.w = 1"));
        assert!(state_src.contains("pending.size.h = 1"));
    }

    #[test]
    fn activation_sync_uses_has_pending_changes_and_move_request_validates_serial() {
        let state_src = include_str!("state.rs");
        let drm_src = include_str!("backend/drm.rs");
        let winit_src = include_str!("backend/winit.rs");
        assert!(state_src.contains("if toplevel.has_pending_changes()"));
        assert!(state_src.contains("toplevel.send_pending_configure()"));
        assert!(state_src.contains("if !pointer.has_grab(serial)"));
        assert!(state_src.contains("fn is_window_visually_active("));
        assert!(!drm_src.contains("defer_activation_configure"));
        assert!(!winit_src.contains("defer_activation_configure"));
    }

    #[test]
    fn overlay_auto_focus_never_steals_focus_on_ondemand_redraws() {
        use smithay::wayland::shell::wlr_layer::{KeyboardInteractivity, Layer};

        // `malus-top-bar` en modo Overlay (auto_hide_mode = "Nunca") nunca debe robar foco
        // ni en el mapeo inicial ni al redibujar tras ActiveAppChanged / reloj.
        assert!(!super::should_auto_focus_overlay_layer(
            Layer::Overlay,
            KeyboardInteractivity::OnDemand,
            "malus-top-bar",
            true,
        ));
        assert!(!super::should_auto_focus_overlay_layer(
            Layer::Overlay,
            KeyboardInteractivity::OnDemand,
            "malus-top-bar",
            false,
        ));

        // El Centro de Control recibe foco al abrirse (para Escape), pero nunca al repintar después.
        assert!(super::should_auto_focus_overlay_layer(
            Layer::Overlay,
            KeyboardInteractivity::OnDemand,
            "malus-control-center",
            true,
        ));
        assert!(!super::should_auto_focus_overlay_layer(
            Layer::Overlay,
            KeyboardInteractivity::OnDemand,
            "malus-control-center",
            false,
        ));

        // Capas Exclusive (pantalla de bloqueo, barra de captura) siempre reciben foco.
        assert!(super::should_auto_focus_overlay_layer(
            Layer::Overlay,
            KeyboardInteractivity::Exclusive,
            "malus-lock",
            false,
        ));
        assert!(!super::should_auto_focus_overlay_layer(
            Layer::Top,
            KeyboardInteractivity::Exclusive,
            "malus-top-bar",
            true,
        ));
        assert!(!super::should_auto_focus_overlay_layer(
            Layer::Overlay,
            KeyboardInteractivity::None,
            "malus-notifications",
            true,
        ));
    }

    #[test]
    fn shake_cursor_triggers_on_rapid_reversals_and_decays_to_normal() {
        use std::time::{Duration, Instant};

        let mut shake = super::ShakeCursorState::default();
        let t0 = Instant::now();
        assert!((shake.scale_at(t0) - 1.0).abs() < 1e-6);
        assert!(!shake.is_animating(t0));

        // Movimiento suave en una sola dirección no debe activar el agrandamiento.
        for i in 0..12 {
            let t = t0 + Duration::from_millis(i * 15);
            assert!(!shake.record_motion(35.0, 5.0, t, true));
        }
        assert!((shake.scale_at(t0 + Duration::from_millis(200)) - 1.0).abs() < 1e-6);

        // Sacudida rápida horizontal con múltiples inversiones sí debe agrandar el cursor.
        let t_shake = t0 + Duration::from_millis(800);
        let mut triggered = false;
        for i in 0..8 {
            let dir = if i % 2 == 0 { 60.0 } else { -60.0 };
            let t = t_shake + Duration::from_millis(i * 35);
            if shake.record_motion(dir, 0.0, t, true) {
                triggered = true;
            }
        }
        assert!(triggered, "sacudida rápida debe activar shake_cursor");

        let t_peak = t_shake + Duration::from_millis(400);
        assert!(shake.is_animating(t_peak));
        assert!(
            shake.scale_at(t_peak) > 2.2,
            "escala en pico debe superar 2.2x, obtenida={}",
            shake.scale_at(t_peak)
        );

        // Tras hold + shrink debe volver exactamente a 1.0x y dejar de animar.
        let t_done = t_shake + Duration::from_millis(1400);
        assert!((shake.scale_at(t_done) - 1.0).abs() < 1e-6);
        assert!(!shake.is_animating(t_done));
        shake.prune_if_finished(t_done);
        assert!(!shake.is_animating(t_done));

        // Con enabled = false debe ignorar la sacudida.
        let t_off = t_done + Duration::from_millis(500);
        for i in 0..8 {
            let dir = if i % 2 == 0 { 60.0 } else { -60.0 };
            assert!(!shake.record_motion(dir, 0.0, t_off + Duration::from_millis(i * 30), false));
        }
        assert!((shake.scale_at(t_off + Duration::from_millis(250)) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn m17_input_config_dwt_and_notification_center_ipc_roundtrip() {
        let cfg = malus_de_common::config::InputConfig::default();
        assert!(cfg.trackpad_disable_while_typing);

        let msg = malus_de_common::ipc::IpcMessage::ToggleNotificationCenter;
        let json = serde_json::to_string(&msg).expect("serializar ToggleNotificationCenter");
        let parsed: malus_de_common::ipc::IpcMessage =
            serde_json::from_str(&json).expect("deserializar ToggleNotificationCenter");
        assert!(matches!(
            parsed,
            malus_de_common::ipc::IpcMessage::ToggleNotificationCenter
        ));
    }

    #[test]
    fn black_hole_triggers_on_close_or_cancel_but_skips_accept_clicks() {
        use super::{BlackHoleCloseReason, MalusState};

        // Botón cerrar CSD (semáforo izquierdo) en ventana normal -> CsdCloseClick
        assert_eq!(
            MalusState::classify_window_click_close_reason(
                20.0, 22.0, 900.0, 650.0, false, false, false
            ),
            Some(BlackHoleCloseReason::CsdCloseClick)
        );
        // Clic dentro del cuerpo de una ventana normal -> None (NO suprime cierre por defecto)
        assert_eq!(
            MalusState::classify_window_click_close_reason(
                450.0, 320.0, 900.0, 650.0, false, false, false
            ),
            None
        );

        // Modal/diálogo de 420x220 con botones a la izquierda:
        // - Pie izquierdo ("Cancelar") -> CancelAction (sí usa hoyo negro)
        assert_eq!(
            MalusState::classify_window_click_close_reason(
                110.0, 185.0, 420.0, 220.0, false, true, false
            ),
            Some(BlackHoleCloseReason::CancelAction)
        );
        // - Pie derecho ("Aceptar" / "Guardar") -> ActionConfirmSuppress (sin hoyo negro)
        assert_eq!(
            MalusState::classify_window_click_close_reason(
                320.0, 185.0, 420.0, 220.0, false, true, false
            ),
            Some(BlackHoleCloseReason::ActionConfirmSuppress)
        );
        // - Esquina superior derecha de diálogo (botón "Abrir"/"Guardar" en HeaderBar) -> ActionConfirmSuppress
        assert_eq!(
            MalusState::classify_window_click_close_reason(
                390.0, 24.0, 420.0, 220.0, false, true, false
            ),
            Some(BlackHoleCloseReason::ActionConfirmSuppress)
        );
        // - Esquina superior izquierda de diálogo ("Cancelar" o semáforo cerrar) -> CsdCloseClick
        assert_eq!(
            MalusState::classify_window_click_close_reason(
                24.0, 24.0, 420.0, 220.0, false, true, false
            ),
            Some(BlackHoleCloseReason::CsdCloseClick)
        );
    }

    #[test]
    fn power_and_session_dialogs_are_modals_so_they_never_get_the_black_hole() {
        use super::{Point, Rectangle, Size};
        // ADR 0021: abiertos por la barra superior sin padre, se reconocen por título y cierran
        // con el zoom de modal, sea Cancelar, Escape, la X, confirmar o la cuenta atrás.
        for title in [
            "Cerrar sesión",
            "Apagar",
            "Reiniciar",
            "Shut Down",
            "Restart",
            "Log Out",
            "Confirmación de acción del sistema",
        ] {
            assert!(
                super::is_modal_props(false, false, "org.malus_de.TopBar", title),
                "'{title}' debe ser modal"
            );
        }
        // El de vaciar el basurero lo abre el Dock, también sin padre, y es de cristal.
        for title in ["Confirmación de vaciado del basurero", "Empty Trash Confirmation"] {
            assert!(super::is_modal_props(false, false, "org.malus_de.Shell", title));
            assert!(super::is_full_glass(Some("org.malus_de.Shell"), Some(title)));
        }
        // Medido en macOS: pantalla de 1440 × 900 con la barra arriba y el Dock abajo.
        let usable = Rectangle::new(Point::from((0, 33)), Size::from((1440, 778)));
        let at = super::alert_location(usable, Size::from((304, 218)));
        assert!(at.x == 568 && (at.y - 171).abs() <= 2, "{at:?}");
        // Una ventana normal de la barra superior no lo es.
        assert!(!super::is_modal_props(false, false, "org.malus_de.TopBar", "Acerca de este equipo"));
    }

    #[test]
    fn is_outer_hot_corner_skips_internal_multimonitor_edges() {
        use super::{is_outer_hot_corner, Point, Rectangle, Size};

        // 1 monitor: las 4 esquinas son exteriores.
        let single = Rectangle::from_size(Size::from((1920, 1080)));
        for tag in ["tl", "tr", "bl", "br"] {
            assert!(
                is_outer_hot_corner(single, &[], tag),
                "monitor único debe aceptar esquina {tag}"
            );
        }

        // Disposición real reportada: DP-1 (0, 487, 2560x1440) y HDMI-A-1 (2560, 0, 2909x1636)
        let dp1 = Rectangle::new(Point::from((0, 487)), Size::from((2560, 1440)));
        let hdmi = Rectangle::new(Point::from((2560, 0)), Size::from((2909, 1636)));

        assert!(is_outer_hot_corner(dp1, &[hdmi], "tl"));
        assert!(!is_outer_hot_corner(dp1, &[hdmi], "tr"));
        assert!(is_outer_hot_corner(dp1, &[hdmi], "bl"));
        assert!(is_outer_hot_corner(dp1, &[hdmi], "br"));

        assert!(is_outer_hot_corner(hdmi, &[dp1], "tl"));
        assert!(is_outer_hot_corner(hdmi, &[dp1], "tr"));
        assert!(!is_outer_hot_corner(hdmi, &[dp1], "bl"));
        assert!(is_outer_hot_corner(hdmi, &[dp1], "br"));

        // Dos monitores alineados horizontalmente
        let left = Rectangle::new(Point::from((0, 0)), Size::from((1920, 1080)));
        let right = Rectangle::new(Point::from((1920, 0)), Size::from((1920, 1080)));
        assert!(is_outer_hot_corner(left, &[right], "tl"));
        assert!(!is_outer_hot_corner(left, &[right], "tr"));
        assert!(is_outer_hot_corner(left, &[right], "bl"));
        assert!(!is_outer_hot_corner(left, &[right], "br"));
        assert!(!is_outer_hot_corner(right, &[left], "tl"));
        assert!(is_outer_hot_corner(right, &[left], "tr"));
        assert!(!is_outer_hot_corner(right, &[left], "bl"));
        assert!(is_outer_hot_corner(right, &[left], "br"));

        // Dos monitores apilados verticalmente
        let top = Rectangle::new(Point::from((0, 0)), Size::from((1920, 1080)));
        let bottom = Rectangle::new(Point::from((0, 1080)), Size::from((1920, 1080)));
        assert!(is_outer_hot_corner(top, &[bottom], "tl"));
        assert!(is_outer_hot_corner(top, &[bottom], "tr"));
        assert!(!is_outer_hot_corner(top, &[bottom], "bl"));
        assert!(!is_outer_hot_corner(top, &[bottom], "br"));
        assert!(!is_outer_hot_corner(bottom, &[top], "tl"));
        assert!(!is_outer_hot_corner(bottom, &[top], "tr"));
        assert!(is_outer_hot_corner(bottom, &[top], "bl"));
        assert!(is_outer_hot_corner(bottom, &[top], "br"));
    }

    #[test]
    fn decide_top_right_panel_dismissal_closes_panels_on_outside_clicks_only() {
        use super::MalusState;

        // Clic fuera (ventana normal, escritorio vacío, wallpaper, iconos, dock, banner)
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(None, None),
            (true, true)
        );
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(Some("malus-wallpaper"), None),
            (true, true)
        );
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(Some("malus-desktop-icons"), None),
            (true, true)
        );
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(Some("malus-dock"), None),
            (true, true)
        );
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(Some("malus-notifications"), None),
            (true, true)
        );

        // Clic dentro del Centro de Control o su editor (o popup hijo)
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(Some("malus-control-center"), None),
            (false, true)
        );
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(Some("malus-control-center-editor"), None),
            (false, true)
        );
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(None, Some("malus-control-center")),
            (false, true)
        );

        // La galería de widgets es parte del Centro de Notificaciones
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(Some("malus-widget-gallery"), None),
            (true, false)
        );
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(Some("malus-widget-editor"), None),
            (true, false)
        );

        // Clic dentro del Centro de Notificaciones (o popup hijo)
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(Some("malus-notification-center"), None),
            (true, false)
        );
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(None, Some("malus-notification-center")),
            (true, false)
        );

        // Clic sobre malus-top-bar se delega al propio cliente para evitar doble-toggle
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(Some("malus-top-bar"), None),
            (false, false)
        );
        assert_eq!(
            MalusState::decide_top_right_panel_dismissal(None, Some("malus-top-bar")),
            (false, false)
        );
    }

    #[test]
    fn resize_grab_start_data_returns_none_without_active_pointer_grab() {
        use super::{resize_grab_start_data, Display, MalusState, SeatState};

        let display = Display::<MalusState>::new().expect("wayland display");
        let mut seat_state = SeatState::<MalusState>::new();
        let mut seat = seat_state.new_wl_seat(&display.handle(), "seat-test");
        let pointer = seat.add_pointer();

        assert!(resize_grab_start_data(&pointer).is_none());
    }

    /// Cliente XDG mínimo que anota si cada `configure` recibido lo activa.
    #[derive(Default)]
    struct ConfigureLog {
        activated: bool,
        configures: Vec<bool>,
    }

    mod configure_log_client {
        use super::ConfigureLog;
        use wayland_client::globals::GlobalListContents;
        use wayland_client::protocol::{wl_compositor, wl_registry, wl_surface};
        use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};
        use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

        delegate_noop!(ConfigureLog: wl_compositor::WlCompositor);
        delegate_noop!(ConfigureLog: ignore wl_surface::WlSurface);
        delegate_noop!(ConfigureLog: ignore xdg_wm_base::XdgWmBase);

        impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ConfigureLog {
            fn event(
                _: &mut Self,
                _: &wl_registry::WlRegistry,
                _: wl_registry::Event,
                _: &GlobalListContents,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<xdg_toplevel::XdgToplevel, ()> for ConfigureLog {
            fn event(
                log: &mut Self,
                _: &xdg_toplevel::XdgToplevel,
                event: xdg_toplevel::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let xdg_toplevel::Event::Configure { states, .. } = event {
                    let activated = xdg_toplevel::State::Activated as u32;
                    log.activated = states
                        .chunks_exact(4)
                        .any(|s| u32::from_ne_bytes(s.try_into().unwrap()) == activated);
                }
            }
        }

        impl Dispatch<xdg_surface::XdgSurface, ()> for ConfigureLog {
            fn event(
                log: &mut Self,
                surface: &xdg_surface::XdgSurface,
                event: xdg_surface::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let xdg_surface::Event::Configure { serial } = event {
                    surface.ack_configure(serial);
                    log.configures.push(log.activated);
                }
            }
        }
    }

    /// Chromium se da por minimizado hasta que un `configure` lo activa: sin él, VS Code volvía a la
    /// pantalla pero no respondía.
    #[test]
    fn restoring_a_minimized_window_tells_the_client_it_is_active_again() {
        use super::{ClientState, Display, MalusState};
        use std::sync::{atomic::AtomicBool, Arc};
        use wayland_client::{globals::registry_queue_init, protocol::wl_compositor, Connection};
        use wayland_protocols::xdg::shell::client::xdg_wm_base;

        let mut display = Display::<MalusState>::new().unwrap();
        let mut state = MalusState::new(&display);
        state.seat.add_keyboard(Default::default(), 200, 200).unwrap();
        let (server, client) = std::os::unix::net::UnixStream::pair().unwrap();
        display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .unwrap();

        // El cliente espera en su hilo mientras aquí se atiende al servidor.
        fn pump<T: Send + 'static>(
            display: &mut Display<MalusState>,
            state: &mut MalusState,
            client: impl FnOnce() -> T + Send + 'static,
        ) -> T {
            let done = Arc::new(AtomicBool::new(false));
            let flag = done.clone();
            let thread = std::thread::spawn(move || {
                let out = client();
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                out
            });
            let limit = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !done.load(std::sync::atomic::Ordering::SeqCst) && !thread.is_finished() {
                assert!(std::time::Instant::now() < limit, "el cliente no responde");
                display.dispatch_clients(state).unwrap();
                display.flush_clients().unwrap();
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            thread.join().unwrap()
        }

        let (mut queue, mut log, keep) = pump(&mut display, &mut state, move || {
            let conn = Connection::from_socket(client).unwrap();
            let (globals, mut queue) = registry_queue_init::<ConfigureLog>(&conn).unwrap();
            let qh = queue.handle();
            let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=5, ()).unwrap();
            let wm: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=3, ()).unwrap();
            let surface = compositor.create_surface(&qh, ());
            let xdg = wm.get_xdg_surface(&surface, &qh, ());
            let toplevel = xdg.get_toplevel(&qh, ());
            surface.commit();
            let mut log = ConfigureLog::default();
            queue.roundtrip(&mut log).unwrap();
            queue.roundtrip(&mut log).unwrap();
            (queue, log, (conn, surface, xdg, toplevel))
        });

        let toplevel = state.xdg_shell_state.toplevel_surfaces()[0].clone();
        let surface = toplevel.wl_surface().clone();
        let focus = |state: &mut MalusState| {
            let serial = smithay::utils::SERIAL_COUNTER.next_serial();
            state.set_keyboard_focus_with_sync(Some(surface.clone()), serial);
        };
        focus(&mut state);
        let (q, mut log2) = pump(&mut display, &mut state, move || {
            queue.roundtrip(&mut log).unwrap();
            (queue, log)
        });
        queue = q;
        assert_eq!(log2.configures.last(), Some(&true), "empieza activa");
        log2.configures.clear();

        state.minimize_toplevel(&toplevel);
        let (q, mut log) = pump(&mut display, &mut state, move || {
            queue.roundtrip(&mut log2).unwrap();
            (queue, log2)
        });
        queue = q;
        assert_eq!(log.configures, [false], "minimizada, deja de estar activa");
        log.configures.clear();

        // Lo que hacen los backends al terminar la animación de vuelta.
        let (window, loc) = state.minimized_windows.remove(&surface).unwrap();
        state.space.map_element(window.clone(), loc, true);
        state.space.raise_element(&window, true);
        focus(&mut state);
        let log = pump(&mut display, &mut state, move || {
            queue.roundtrip(&mut log).unwrap();
            log
        });
        assert_eq!(log.configures, [true], "restaurada, vuelve a estar activa");
        drop(keep);
    }
}

use serde::{Deserialize, Serialize};
use std::fs::DirBuilder;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

/// Tamaño máximo permitido por mensaje IPC (64 KiB) para prevenir DoS por agotamiento de memoria.
pub const MAX_IPC_LINE_BYTES: usize = 64 * 1024;
/// Número máximo de clientes IPC simultáneos para prevenir agotamiento de hilos/descriptores.
const MAX_IPC_CLIENTS: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MinimizedWindowInfo {
    pub window_id: u64,
    pub app_id: String,
    pub title: String,
    pub icon_name: Option<String>,
    #[serde(default)]
    pub thumbnail_path: Option<String>,
    #[serde(default)]
    pub is_animating: bool,
    /// Conector de la pantalla cuyo Dock secundario muestra la ventana (`None` = el Dock
    /// principal).
    #[serde(default)]
    pub dock_output: Option<String>,
}

/// Fluidez del compositor desde la consulta anterior. Solo la mide el backend DRM.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct FrameStats {
    pub interval_ms: u64,
    pub frames: u64,
    /// Fotogramas que llegaron a la pantalla más de 1,5 refrescos después de entregarlos.
    pub late_frames: u64,
    /// CPU del bucle por fotograma: mediana, percentil 95 y máximo.
    pub cpu_p50_ms: f32,
    pub cpu_p95_ms: f32,
    pub cpu_max_ms: f32,
    /// Lo máximo que el bucle estuvo ocupado sin atender entrada.
    pub longest_block_ms: f32,
    /// Cristales de ventanas y Dock que se copiaron de lo guardado, y los que hubo que dibujar.
    #[serde(default)]
    pub glass_reused: u64,
    #[serde(default)]
    pub glass_drawn: u64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct GlassRegion {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub radius: f32,
    #[serde(default)]
    pub is_capsule: bool,
    #[serde(default)]
    pub exponent: Option<f32>,
    /// Transparencia del cristal: `0` = opaco (lo normal), `1` = invisible.
    #[serde(default)]
    pub fade: f32,
    /// `0` = tarjeta, `1` = panel de submenú del Centro de Control (y el morph entre ambos).
    #[serde(default)]
    pub panel: f32,
    /// Ratón encima (`0`–`1`).
    #[serde(default)]
    pub hover: f32,
    /// Pulsada (`0`–`1`).
    #[serde(default)]
    pub press: f32,
    /// Relleno blanco de un botón activo (`0`–`1`).
    #[serde(default)]
    pub fill: f32,
    /// Lo que crece por cada lado (ancho, alto) sin cambiar de sitio, en fracciones de píxel lógico.
    #[serde(default)]
    pub grow: [f32; 2],
    /// Cristal que conserva la luz de lo que tiene detrás, en vez de bajarla (`0`–`1`).
    #[serde(default)]
    pub clear: f32,
    #[serde(default)]
    pub material: GlassMaterial,
}

impl GlassRegion {
    /// Tarjeta de cristal visible, y no un hueco ni la región invisible que estira el telón: lo único
    /// que sabe dibujar el compositor sin los shaders del Centro de Control.
    pub fn is_plain_glass(&self) -> bool {
        self.material == GlassMaterial::Glass
            && self.fade < 0.5
            && self.width >= 4
            && self.height >= 4
    }
}

/// Dónde está un widget del escritorio, relativo a su ventana.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct WidgetSpot {
    pub id: u32,
    /// x, y, ancho y alto.
    pub rect: [i32; 4],
    pub radius: f32,
    /// El número de su cristal en la lista, si tiene.
    pub glass: Option<usize>,
}

/// Widget del escritorio que se arrastra.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct HeldWidget {
    pub id: u32,
    /// Por dónde se tiene cogido, de `0` a `1` en cada eje.
    pub grab: [f64; 2],
}

/// Lo que tarda en cerrarse un modal (ADR 0021), en milisegundos.
pub const MODAL_CLOSE_MS: u64 = 150;

/// Lo que tarda en cerrarse «Editar controles», en milisegundos.
pub const GALLERY_CLOSE_MS: u64 = 220;

/// Lo que tarda en bajar la galería de widgets, en milisegundos.
pub const WIDGET_GALLERY_CLOSE_MS: u64 = 300;

/// Cristal de un globo de notificación: sus tarjetas, de la de más atrás a la de delante, relativas a
/// la capa cuya `wl_surface` es la número `surface`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NotificationBannerGlass {
    pub surface: u32,
    pub regions: Vec<GlassRegion>,
}

/// Qué pasa con lo que se arrastra (ver [`IpcMessage::ShelfDrag`]).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ShelfDragPhase {
    Started,
    /// Se agita el puntero con ello cogido.
    Shaken,
    Ended,
}

/// De qué está hecha una [`GlassRegion`] del Centro de Control o del de Notificaciones.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GlassMaterial {
    /// Cristal con lente y filo.
    #[default]
    Glass,
    /// Celda libre en «Editar controles»: disco mate, sin lente ni filo.
    Slot,
    /// Hueco que deja (o que ocupará) el control que se arrastra.
    Vacancy,
    /// Tarjeta, píldora o botón del Centro de Notificaciones: esmerilado denso y claro.
    Card,
}

/// Sitio al que mandar la ventana activa desde el menú Ventana de una app.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WindowPlace {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    /// Toda la zona útil.
    Fill,
    /// En el centro, con el tamaño que tiene.
    Center,
    /// Al tamaño y sitio que tenía antes de colocarla.
    Restore,
    /// La activa a la izquierda y la que está detrás a la derecha; y al revés.
    LeftAndRight,
    RightAndLeft,
    TopAndBottom,
    BottomAndTop,
    /// Hasta cuatro ventanas, la activa arriba a la izquierda.
    Quarters,
    /// La activa a la izquierda y las dos de detrás en las esquinas de la derecha.
    LeftAndQuarters,
}

/// Cómo abrir la herramienta de captura del compositor.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptureStart {
    /// Con lo último que se usó.
    Last,
    Area,
    RecordScreen,
    RecordArea,
}

/// Geometría lógica de una ventana relativa a la salida (monitor) donde está.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowGeometry {
    pub output: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// `app_id` (o `WM_CLASS` en XWayland) de la ventana; lo usa el portal Abrir/Guardar para
    /// saber qué app pide el panel cuando xdg-desktop-portal no lo dice.
    #[serde(default)]
    pub app_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppSwitcherItem {
    pub window_id: u64,
    pub app_id: String,
    pub title: String,
    pub icon_name: Option<String>,
    #[serde(default)]
    pub is_minimized: bool,
    /// Está en el espacio que se ve ahora.
    #[serde(default)]
    pub on_screen: bool,
    /// Ocupa toda la pantalla.
    #[serde(default)]
    pub fullscreen: bool,
}

/// Delante del identificador de una ventana, el `app_id` de la pantalla de Tiempo en pantalla que la tapa.
pub const SHIELD_APP_ID: &str = "dev.malus.ScreenTime.Shield.";

/// Sistema de coordenadas del rectángulo de origen del zoom de Quick Look.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum QuickLookZoomSpace {
    /// Coordenadas de superficie de la capa de iconos del escritorio (`malus-desktop-icons`).
    DesktopIcons,
    /// Coordenadas de superficie de la ventana (no Quick Look) más al frente del proceso `pid`.
    ClientWindow,
}

/// Rectángulo (en píxeles lógicos) del icono desde el que Quick Look se amplía y al que vuelve.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct QuickLookZoomSource {
    pub space: QuickLookZoomSpace,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Fase de la animación de zoom de Quick Look que dibuja el compositor.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum QuickLookZoomPhase {
    /// La próxima ventana de Quick Look del proceso `pid` se abrirá ampliándose desde `source`.
    Open,
    /// La ventana de Quick Look del proceso `pid` se encoge hacia `source` y luego se oculta.
    Close,
}

/// Lente y escala por defecto de `SetControlCenterReveal` (clientes que no las envían).
fn default_reveal_lens() -> f32 {
    1.0
}

/// Dónde publica una aplicación GTK su barra de menús (`org.gtk.Menus` y `org.gtk.Actions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GtkMenuAddress {
    pub bus: String,
    pub menubar: String,
    /// Objeto con las acciones `app.*`.
    pub application: Option<String>,
    /// Objeto con las acciones `win.*`.
    pub window: Option<String>,
}

/// Un elemento de los menús de la app activa (ver [`IpcMessage::MenuItemsListed`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuItemInfo {
    pub title: String,
    /// El menú en el que está.
    pub menu: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
}

/// Mensajes IPC transmitidos por Unix Domain Socket entre el compositor y los clientes shell

/// Globos que abre el Dock (ver [`IpcMessage::DockPopupKind`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockPopupKind {
    /// Menú contextual.
    Menu,
    /// Contenido de una carpeta.
    Folder,
    /// Nombre de una app al pasar el puntero.
    Label,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IpcMessage {
    /// Invocación de Canopy (abrir / cerrar modal)
    ToggleCanopy,
    /// Lo mismo, pero directamente en la lista de aplicaciones.
    ToggleCanopyApps,
    /// Cerrar Canopy cuando se hace clic fuera de su interfaz
    HideCanopy,
    /// Minimizar u ocultar la ventana activa actualmente (⌘H)
    HideActiveWindow,
    /// Minimizar u ocultar todas las ventanas de una aplicación concreta (ej. "Ocultar" desde el Dock)
    HideApp { app_id: String },
    /// Solicitar cierre limpio (`send_close` / X11 close) de todas las ventanas de una aplicación
    QuitApp { app_id: String },
    /// Salir de la aplicación activa: cierre limpio de todas sus ventanas (⌘Q)
    QuitActiveApp,
    /// Minimizar u ocultar todas las demás ventanas excepto la aplicación activa (⌥⌘H)
    HideOtherWindows,
    /// Cerrar la ventana activa actualmente (⌘W)
    CloseActiveWindow,
    /// Colocar la ventana activa (y, si `to` es de varias, también las que tiene detrás)
    PlaceActiveWindow { to: WindowPlace },
    /// Ocultar y descartar el selector visual de aplicaciones
    HideAppSwitcher,
    /// Conmutar a una ventana específica por su identificador
    SwitchToWindow { window_id: u64 },
    /// Activar o restaurar ventana de una aplicación desde el Dock o lanzador
    ActivateApp { app_id: String },
    /// Notificación de cambio de ventana activa / enfocada
    ActiveAppChanged {
        app_id: Option<String>,
        title: Option<String>,
        #[serde(default)]
        window_id: Option<u64>,
        /// Proceso dueño de la ventana: con él la barra superior asocia los menús
        /// que se registran en `com.canonical.AppMenu.Registrar` desde una conexión
        /// D-Bus anónima (Qt).
        #[serde(default)]
        pid: Option<u32>,
        /// Identificador X11 de la ventana si es de XWayland: es el que esas apps
        /// pasan a `RegisterWindow`.
        #[serde(default)]
        x11_window: Option<u32>,
        /// Menú que la aplicación GTK publica por D-Bus (`gtk_shell1`).
        #[serde(default)]
        gtk_menu: Option<GtkMenuAddress>,
    },
    /// Notificación de lista de aplicaciones en ejecución (app_ids o títulos)
    RunningAppsChanged { running_apps: Vec<String> },
    /// Notificación de todas las ventanas abiertas y minimizadas (para el menú contextual del Dock)
    OpenWindowsChanged { windows: Vec<AppSwitcherItem> },
    /// Las pantallas se han apagado por inactividad o las ha vuelto a encender alguien (no un aviso)
    DisplaysOffChanged { off: bool },
    /// Notificación de lista de ventanas minimizadas en el Dock
    MinimizedWindowsChanged { windows: Vec<MinimizedWindowInfo> },
    /// Notificación de coordenadas de slot en el Dock para animación Genie Effect
    RegisterDockSlot {
        window_id: u64,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        /// Conector de la pantalla del Dock secundario que lo envía (`None` = Dock principal).
        #[serde(default)]
        dock_output: Option<String>,
    },
    /// Solicitud de minimización con efecto Genie
    AnimateMinimize { window_id: u64 },
    /// Solicitud de restauración con efecto Genie inverso
    AnimateRestore { window_id: u64 },
    /// Cambio de espacio de trabajo virtual
    SwitchWorkspace { index: usize },
    /// Toggle Mission Control (Exposé)
    ToggleMissionControl,
    /// Toggle Dispersión de Ventanas para Mostrar / Ocultar Escritorio (Super + D)
    ToggleShowDesktop,
    /// Mostrar u ocultar las ventanas de la app activa
    ToggleAppExpose,
    /// Apagar las pantallas ya; se encienden con cualquier actividad
    SleepDisplays,
    /// Un aviso enciende un momento las pantallas apagadas; sin actividad, se vuelven a apagar solas
    WakeDisplays,
    /// Compositor → shell: se empieza o se deja de grabar o compartir la pantalla
    ScreenSharedChanged { shared: bool },
    /// Abrir el Centro de Control en «Editar controles»
    EditControlCenter,
    /// Abrir el Centro de Notificaciones en «Editar widgets»
    EditWidgets,
    /// Lo mismo, desde el menú del escritorio: un clic en la galería lo pone en él.
    EditDesktopWidgets,
    /// Se quita un widget: el agujero negro se lo traga por su «−». `region` es su sitio y su forma
    /// dentro de la ventana del Centro de Notificaciones o, con `output`, del escritorio de esa pantalla.
    SwallowWidget {
        region: GlassRegion,
        #[serde(default)]
        output: Option<String>,
    },
    /// Alternar Centro de Notificaciones / Centro de Control (esquina activa o atajo)
    ToggleNotificationCenter,
    /// Cerrar el Centro de Notificaciones si está abierto (p. ej. al abrir el Centro de Control o mostrar OSD de volumen/brillo)
    HideNotificationCenter,
    /// Cerrar el Centro de Control si está abierto (p. ej. al llegar una notificación o mostrar OSD de volumen/brillo)
    HideControlCenter,
    /// Notificación de bloqueo / desbloqueo de sesión (`ext-session-lock-v1`)
    SessionLockChanged { locked: bool },
    /// Compositor → shell: el equipo lleva sin usarse lo elegido en Privacidad > Avanzado. Con la sesión
    /// bloqueada se cierra ya; si no, con la cuenta atrás de siempre.
    IdleLogout { locked: bool },
    /// Solicita al compositor guardar (o limpiar) la instantánea de ventanas abiertas antes de salir/reiniciar
    PrepareSessionExit {
        request_id: String,
        reopen_windows: bool,
    },
    /// Confirma que la instantánea de ventanas de sesión ya fue persistida o limpiada en disco
    SessionExitPrepared {
        request_id: String,
        saved_windows: usize,
    },
    /// Invocación del Historial Visual del Portapapeles (Super + V)
    ToggleClipboardHistory,
    /// Saca o guarda el estante de la bandeja de paso.
    ToggleShelf,
    /// Compositor → shell: se arrastra algo que cabe en la bandeja de paso. `x` e `y` son del puntero, en
    /// px lógicos de `output`.
    ShelfDrag {
        phase: ShelfDragPhase,
        output: String,
        x: f64,
        y: f64,
    },
    /// Shell → compositor: el estante se mueve con el puntero (o ya no). Mientras dure, el compositor
    /// manda [`Self::ShelfPointer`]: medido desde la propia ventana, que se mueve, temblaría.
    FollowPointerForShelf {
        on: bool,
    },
    ShelfPointer {
        output: String,
        x: f64,
        y: f64,
    },
    /// Cristal del estante, con las mismas reglas que [`Self::SetNotificationBannerGlass`].
    SetShelfGlass {
        glass: Option<NotificationBannerGlass>,
    },
    /// El gestor del portapapeles acaba de poner un elemento en la selección: el compositor
    /// envía Ctrl+V (Ctrl+Mayús+V en terminales) a la ventana activa en cuanto recupere el foco.
    PasteIntoFocusedWindow,
    /// Escribir un texto (un emoji) en la ventana activa en cuanto recupere el foco.
    InsertText { text: String },
    /// La app activa no admite que se le escriba: el gestor del portapapeles pega el texto.
    PasteText { text: String },
    /// Ajustes espera un atajo: el compositor le entrega la próxima combinación sin ejecutarla.
    CaptureShortcut { request_id: String },
    CancelShortcutCapture,
    /// Combinación pulsada, como en `shortcuts.toml`. Sin ella, se canceló con Escape.
    ShortcutCaptured {
        request_id: String,
        #[serde(default)]
        keys: Option<String>,
    },
    /// Atajo de app de Ajustes: la barra activa el elemento de menú que se llama así.
    ActivateMenuItem { title: String },
    /// Canopy se abre: la barra contesta con lo que hay en los menús de la app activa.
    MenuItemsWanted,
    /// Respuesta a [`Self::MenuItemsWanted`]. `list` la distingue de las siguientes.
    MenuItemsListed { list: u64, items: Vec<MenuItemInfo> },
    /// Activa un elemento de la última lista que mandó la barra.
    RunMenuItem { list: u64, index: usize },
    /// Invocación del Selector de Emojis y Símbolos (Super + .)
    ToggleEmojiPicker,
    /// Invocación del Menú flotante Snap Layouts (Super + Z)
    ToggleSnapLayouts,
    /// Invocación de la herramienta de captura / grabación de pantalla
    TriggerScreenshot {
        interactive: bool,
        record_video: bool,
    },
    /// Abrir la barra de herramientas de captura en un modo concreto
    OpenCaptureTools { start: CaptureStart },
    /// Inicia la grabación de pantalla con parámetros opcionales de recorte, audio y modo sin pérdidas
    StartScreenRecording {
        destination: String,
        rect: Option<(i32, i32, i32, i32)>,
        include_audio: bool,
        fps: u32,
        #[serde(default)]
        lossless: bool,
    },
    /// Detiene la grabación de pantalla activa
    StopScreenRecording,
    StopScreenCast,
    ScreenCastStatus { active: bool },
    /// Notificación periódica de estado de grabación activa
    ScreenRecordingStatus {
        is_recording: bool,
        elapsed_secs: u64,
    },
    /// Notificación de finalización de grabación de pantalla
    ScreenRecordingFinished {
        destination: String,
        success: bool,
        error: Option<String>,
    },
    /// Solicita al compositor guardar el siguiente fotograma de pantalla como PNG.
    CaptureScreenshot {
        destination: String,
        #[serde(default)]
        show_pointer: bool,
    },
    /// Solicita una captura en una salida concreta del compositor.
    CaptureScreenshotForOutput {
        destination: String,
        output_name: String,
        #[serde(default)]
        show_pointer: bool,
    },
    /// Solicita una captura del fondo de pantalla, sin ventanas ni barras.
    CaptureDesktopScreenshot {
        destination: String,
        #[serde(default)]
        output_name: Option<String>,
    },
    /// Solicita al compositor capturar una ventana aislada en PNG RGBA con fondo transparente (sin fondo ni ventanas traseras).
    CaptureWindowScreenshot {
        destination: String,
        window_id: u64,
        #[serde(default)]
        output_name: Option<String>,
    },
    /// Invocación del Extractor de Texto en Pantalla OCR (Super + Shift + T)
    TriggerOcrCapture,
    /// Conmutar entre Modo Flotante y Modo Mosaico Automático (Super + Y)
    ToggleAutoTiling,
    /// Notificación de estado activo de Auto-Tiling / Ordenamiento de ventanas
    AutoTilingChanged { enabled: bool },
    /// Conmutar Picture-in-Picture universal para la ventana activa (Super + P)
    TogglePictureInPicture,
    /// Filtrado difuso dinámico de ventanas en Mission Control al teclear
    MissionControlFilter { query: String },
    /// Disparar localizador acústico del teléfono (Hacer sonar teléfono)
    MalusLinkRingPhone,
    /// Enviar archivo al teléfono móvil emparejado (AirDrop Linux)
    MalusLinkSendFile { file_path: String },
    /// Solicitud de cambio de modo de rendimiento (power-profiles-daemon)
    SetPowerProfile {
        profile: crate::config::PowerProfile,
    },
    /// Notificación de cambio de modo de rendimiento activo
    PowerProfileChanged {
        profile: crate::config::PowerProfile,
    },
    /// Notificación de recarga de tema
    ThemeChanged { theme_name: String, is_dark: bool },
    /// Notificación de cambio del color de énfasis
    AccentColorChanged { index: usize },
    /// Notificación de cambio en el nivel de transparencia / opacidad de Liquid Glass (`[0.15, 0.95]`)
    LiquidGlassOpacityChanged { opacity: f64 },
    /// Brillo medio (`0` negro … `1` blanco) del fondo que hay detrás de los widgets del Centro de
    /// Control, medido por el compositor: la barra superior ajusta con él el tinte de legibilidad.
    BackdropLuminance {
        control_center: f32,
        /// El compositor sabe convertir en luz los textos vibrantes del Centro de Control.
        #[serde(default)]
        vibrant_text: bool,
    },
    /// Notificación de cambio de lado de los botones de ventana (`false` = izquierda macOS, `true` = derecha)
    WindowButtonsLayoutChanged { right: bool },
    /// Solicita al compositor capturar el fotograma actual antes de cambiar el tema.
    PrepareThemeTransition { request_id: String },
    /// Pide la geometría de la ventana de aplicación enfocada (p. ej. el agente de polkit, para
    /// anclar su hoja y su capa oscura sobre la app que pide la autorización).
    QueryFocusedWindow { request_id: String },
    /// Respuesta a `QueryFocusedWindow` (`None` si el foco no está en una ventana de app).
    FocusedWindowGeometry {
        request_id: String,
        geometry: Option<WindowGeometry>,
    },
    /// Pide los contadores de fluidez del compositor y los pone a cero (ADR 0027).
    QueryFrameStats { request_id: String },
    /// Respuesta a `QueryFrameStats`.
    FrameStatsReport {
        request_id: String,
        stats: FrameStats,
    },
    /// Usa o no el cristal guardado de ventanas y Dock, hasta que se cierre la sesión (ADR 0027).
    SetGlassCache { enabled: bool },
    /// Confirmación enviada cuando el fotograma anterior quedó guardado.
    ThemeTransitionPrepared { request_id: String },
    /// Solicitud de anclar una aplicación al Dock
    PinAppToDock {
        name: String,
        icon: String,
        command: String,
        #[serde(default)]
        matchers: Vec<String>,
        #[serde(default)]
        insert_at_dock_x: Option<i32>,
    },
    /// Solicitud de crear un enlace directo de aplicación en el escritorio (arrastrando desde Canopy)
    CreateDesktopAppShortcut {
        desktop_file: String,
        drop_x: f64,
        drop_y: f64,
    },
    /// Solicitud de desanclar una aplicación del Dock
    UnpinAppFromDock { name: String },
    /// Notificación de previsualización del hueco de inserción en el Dock al arrastrar un elemento (ej. desde Canopy)
    PreviewDockDropGap {
        #[serde(default)]
        dock_x: Option<i32>,
    },
    /// Notificación de inicio de arrastre de un icono del Dock para que el compositor lo dibuje pegado al cursor
    StartDockIconDrag { name: String, icon: String },
    /// Notificación de fin de arrastre de un icono del Dock (`poof = true` reproduce la animación puff al soltar fuera)
    EndDockIconDrag { poof: bool },
    /// Notifica al compositor si hay una burbuja de carpeta del Dock abierta
    DockFolderPopupState {
        open: bool,
        #[serde(default)]
        frameless: bool,
    },
    /// Notifica al compositor el inicio de la animación de cierre de la burbuja de carpeta del Dock
    DockFolderPopupClosing { duration_ms: u32 },
    /// Solicitud del compositor al Dock para cerrar con animación la burbuja de carpeta abierta
    DismissDockFolderPopup,
    /// Solicitud del compositor para enfocar la barra del Dock en modo navegación por teclado (Ctrl+F3)
    FocusDock,
    /// Notificación del Dock al compositor para devolver el foco de teclado a la ventana anterior
    ReleaseDockKeyboardFocus,
    /// Notificación de estado de borde/hover del compositor para auto-hide del Dock
    DockAutoHideEdge {
        active: bool,
        /// Conector de la pantalla del Dock secundario al que va (`None` = Dock principal).
        #[serde(default)]
        output: Option<String>,
    },
    /// Notificación o solicitud de recarga de configuración del Dock (dock.toml)
    ReloadDockConfig,
    /// Notificación o solicitud de recarga de configuración de Escritorio y Dock (desktop-dock.toml)
    ReloadDesktopDockConfig,
    /// Notificación o solicitud de recarga de configuración de entrada / esquinas activas (input.toml)
    ReloadInputConfig,
    /// Notificación o solicitud de recarga de configuración de la Barra de menús (menubar.toml)
    ReloadMenuBarConfig,
    /// Notificación o solicitud de recarga ligera de configuración visual del Centro de Control (control-center.toml)
    ReloadControlCenterConfig,
    /// Notificación o solicitud de recarga de configuración de Notificaciones (notifications.toml)
    ReloadNotificationsConfig,
    /// Solicitud de recarga en caliente de la configuración de pantallas y escalado (monitors.toml)
    ReloadDisplaysConfig,
    /// Solicitud ligera de recarga de brillo por pantalla sin reconstruir superficies ni capas shell
    ReloadDisplayBrightness,
    /// Notificación o solicitud de recarga de configuración de Fondo de pantalla (wallpaper.toml)
    ReloadWallpaperConfig,
    /// Las ayudas de accesibilidad del teclado, el puntero y la pantalla
    SetInputAids {
        aids: crate::accessibility::InputAids,
        /// Agranda ya la pantalla o la deja como estaba
        #[serde(default)]
        zoomed: Option<bool>,
    },
    /// Muestra u oculta el teclado de accesibilidad en pantalla dentro de la sesión
    SetOnScreenKeyboard {
        visible: bool,
    },
    /// Tarjeta de cristal líquido (squircle + refracción + esmerilado) del teclado en pantalla
    SetOnScreenKeyboardGlass {
        glass: Option<NotificationBannerGlass>,
    },
    /// Inyecta una pulsación o liberación de tecla (código evdev) desde el teclado en pantalla
    InjectVirtualKey {
        keycode: u32,
        pressed: bool,
    },
    /// Solicitud de cambio en vivo de la distribución de teclado XKB (ej. "latam", "es", "us")
    SetKeyboardLayout {
        layout: String,
        #[serde(default)]
        variant: String,
    },
    /// Notificación de cambio activo de la distribución de teclado
    KeyboardLayoutChanged {
        layout: String,
        #[serde(default)]
        variant: String,
    },
    /// Regiones individuales de cristal líquido con refracción GPU para el Centro de Control flotante
    SetControlCenterGlassRegions {
        regions: Vec<GlassRegion>,
        /// Presencia del modo «Editar controles» (`0`–`1`): atenúa toda la pantalla.
        #[serde(default)]
        editing: f32,
    },
    /// La ventana «Editar controles» va a mostrarse o empieza a cerrarse. El compositor la anima y
    /// desvanece las demás; al cerrar, la barra la oculta pasados [`GALLERY_CLOSE_MS`].
    ControlGalleryShown { shown: bool },
    /// Se ha activado o abierto una ventana con «Editar controles» o «Editar widgets» a la vista: quien
    /// lo enseña lo cierra.
    EndControlCenterEditing,
    /// La galería de widgets va a mostrarse o empieza a cerrarse. El compositor la hace subir desde
    /// abajo y desvanece las ventanas; al cerrar, se oculta pasados [`WIDGET_GALLERY_CLOSE_MS`].
    WidgetGalleryShown { shown: bool },
    /// Se está arrastrando un widget: la galería se aparta mientras dura.
    WidgetGalleryAside { aside: bool },
    /// Cristal de las tarjetas de la galería de «Editar controles», relativas a su ventana. `clip`
    /// (`x`, `y`, ancho y alto) es la parte de la lista que se ve: lo de fuera no se dibuja. `fade` es
    /// lo que tardan en desvanecerse junto a su borde de arriba y al de abajo.
    SetControlGalleryGlass {
        regions: Vec<GlassRegion>,
        clip: [i32; 4],
        #[serde(default)]
        fade: [f32; 2],
    },
    /// Cristal del control del Centro de Control, o del widget de la galería, que se arrastra, relativo a la esquina del icono de
    /// arrastre (`None` = el icono va sin cristal).
    SetControlCenterDragGlass {
        region: Option<GlassRegion>,
    },
    /// Progreso de la animación por capas de entrada/salida del Centro de Control (0 = oculto,
    /// 1 = visible): opacidad del telón desenfocado, opacidad de las tarjetas de cristal y fuerza
    /// de su lente (refracción y esmerilado), que el compositor anima por separado. `zoom` agranda las
    /// tarjetas con lo que llevan dentro, desde el centro del panel a media pantalla.
    SetControlCenterReveal {
        backdrop: f32,
        tiles: f32,
        #[serde(default = "default_reveal_lens")]
        lens: f32,
        #[serde(default = "default_reveal_lens")]
        zoom: f32,
    },
    /// Regiones individuales de cristal líquido (tarjetas y píldoras) del Centro de Notificaciones flotante
    SetNotificationCenterGlassRegions {
        regions: Vec<GlassRegion>,
    },
    /// Cristal de los widgets del escritorio de una pantalla, relativo a su ventana. Va sobre el fondo de
    /// pantalla, debajo de los iconos y de las ventanas.
    SetDesktopWidgetGlass {
        output: String,
        regions: Vec<GlassRegion>,
        /// Todos los widgets de esa pantalla, tengan cristal o no.
        #[serde(default)]
        widgets: Vec<WidgetSpot>,
        #[serde(default)]
        held: Option<HeldWidget>,
    },
    /// Cristal de todos los globos de notificación a la vista. Los que no estén en la lista pintan
    /// su propio relleno.
    SetNotificationBannerGlass {
        banners: Vec<NotificationBannerGlass>,
    },
    /// Compositor → shell: la ventana del escritorio (`malus-desktop-icons`) de `output` (todas si
    /// es `None`) hace falta, o deja de hacer falta. El shell no la mantiene con el escritorio
    /// vacío; se pide al pulsar sobre él o al empezar un arrastre. También se envía a cada
    /// cliente al conectar, con `needed: false`: indica que este compositor sabe pedirla.
    DesktopSurfaceNeeded {
        #[serde(default)]
        output: Option<String>,
        needed: bool,
        /// Indica que este compositor expande automáticamente una superficie compacta de
        /// `malus-desktop-icons` ante pulsaciones fuera de la caja de iconos o arrastres.
        #[serde(default)]
        compact_supported: bool,
    },
    /// Notificación de cambio de idioma activo del entorno (`"system"`, `"es"`, `"en"`)
    LanguageChanged { language: String },
    /// Animación de zoom de apertura/cierre de Quick Look (estilo macOS) dibujada por el compositor.
    /// `pid` es el proceso dueño de la ventana de Quick Look. En el cierre, si `source` falta y
    /// `use_origin` es verdadero, vuelve al icono desde el que se abrió.
    QuickLookZoom {
        phase: QuickLookZoomPhase,
        pid: u32,
        #[serde(default)]
        source: Option<QuickLookZoomSource>,
        #[serde(default)]
        use_origin: bool,
    },
    /// El próximo popup del proceso `pid` es un popover con flecha superior (estilo Finder): el
    /// compositor desenfoca, sombrea y recorta en squircle (radio `radius`) solo su cuerpo, que
    /// empieza `arrow_height` px lógicos por debajo del borde superior; la flecha la dibuja el cliente.
    PopupArrow {
        pid: u32,
        arrow_height: f64,
        radius: f64,
        /// `wl_surface` del popup (su número de objeto Wayland) si el cliente deja el cristal en
        /// manos del compositor: no pinta relleno ni filo, y el popup se reconoce por este número.
        /// Sin él, el cliente dibuja su propio relleno, y el popup es el último que abrió `pid`.
        #[serde(default)]
        glass_surface: Option<u32>,
    },
    /// Posición del pico del popover con flecha que el proceso `pid` está mostrando: su centro,
    /// en px lógicos desde el borde izquierdo del cuerpo, y el ancho de su base (perfil en
    /// [`crate::popup_arrow`]). Con ella el compositor sombrea también el pico. El cliente la
    /// manda cada vez que cambia (el popup puede moverse para caber en pantalla).
    PopupArrowCenter {
        pid: u32,
        center: f64,
        base: f64,
        /// El `glass_surface` de su `PopupArrow`.
        #[serde(default)]
        glass_surface: Option<u32>,
    },
    /// Cola de un globo del Dock (menú contextual, pila o etiqueta), para que el compositor la
    /// sombree con el cuerpo. Los popups del Dock se reconocen por el tamaño de su cuerpo
    /// (`body_w` × `body_h`, px lógicos, sin márgenes de sombra ni de cola). `tail` lleva el lado,
    /// el centro de la base (desde la esquina superior izquierda del cuerpo, a lo largo del
    /// lado), la semibase y el alto, ya colocados como los dibuja el Dock; `None`: sin cola.
    DockPopupTail {
        body_w: f64,
        body_h: f64,
        tail: Option<(crate::popup_arrow::Side, f64, f64, f64)>,
    },
    /// Qué es el globo del Dock de `pid` cuya `wl_surface` es la número `surface`. El Dock lo manda en
    /// cada apertura; de ello dependen su radio y su animación en el compositor.
    DockPopupKind {
        pid: u32,
        surface: u32,
        kind: DockPopupKind,
    },
    /// Acción enviada desde la barra de menús superior hacia la ventana activa de Branches
    BranchesMenuAction {
        action: String,
        #[serde(default)]
        arg: Option<String>,
    },
    /// Estado vivo publicado por la ventana activa de Branches para sincronizar la barra de menús
    BranchesMenuStateChanged {
        view_mode: String,
        sort_by: String,
        use_groups: bool,
        sidebar_visible: bool,
        path_bar_visible: bool,
        status_bar_visible: bool,
        tab_bar_visible: bool,
        toolbar_visible: bool,
        can_go_back: bool,
        can_go_forward: bool,
        has_selection: bool,
        has_clipboard: bool,
        can_undo: bool,
        tab_count: usize,
        is_fullscreen: bool,
        #[serde(default)]
        view_options_visible: bool,
        /// Hay copias u otras operaciones en curso («Mostrar ventana de progreso»)
        #[serde(default)]
        jobs_active: bool,
    },
    /// Actualiza la configuración de Control Universal en el compositor (ADR 0025).
    ConfigureUniversalControl {
        enabled: bool,
        push_through_edge: bool,
        left_edge_device: Option<String>,
        right_edge_device: Option<String>,
    },
    /// Crea o actualiza la Pantalla Externa Virtual (`VIRTUAL-GRAFT-1`) en el compositor (ADR 0025).
    CreateVirtualDisplay {
        session_id: String,
        target_fingerprint: String,
        width: u32,
        height: u32,
        scale: f64,
        fps: u32,
        side: crate::spatial::SpatialEdge,
        #[serde(default = "default_spatial_quality")]
        jpeg_quality: u8,
    },
    /// Destruye la Pantalla Externa Virtual activa en el compositor (ADR 0025).
    DestroyVirtualDisplay,
    /// Inicia el streaming de una ventana toplevel individual hacia otro equipo (ADR 0025).
    /// Si `window_id` es `None`, exporta la ventana actualmente enfocada.
    StartRemoteWindowStream {
        session_id: String,
        target_fingerprint: String,
        #[serde(default)]
        window_id: Option<u64>,
        fps: u32,
        #[serde(default = "default_spatial_quality")]
        jpeg_quality: u8,
    },
    /// Detiene el streaming de una ventana remota individual (o de todas si `session_id` es vacío).
    StopRemoteWindowStream {
        #[serde(default)]
        session_id: String,
    },
    /// Notificación del compositor a `malus-de-link`: el puntero cruzó el borde configurado para Control Universal.
    UniversalControlEdgeTriggered {
        edge: crate::spatial::SpatialEdge,
        target_fingerprint: String,
        normalized_y: f64,
    },
    /// Notificación del compositor a `malus-de-link`: el usuario liberó Control Universal localmente (`Ctrl+Alt+Esc`).
    UniversalControlReleased,
}

fn default_spatial_quality() -> u8 {
    80
}

/// Asegura que `dir` exista como directorio real propiedad de `uid` con permisos `0700`.
/// Usa creación atómica (`DirBuilder::mode(0o700).create`) y rechaza enlaces simbólicos o
/// carpetas propiedad de otro usuario (ADR 0024, M13).
fn ensure_private_runtime_dir(dir: &Path, uid: u32) -> bool {
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => return true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return false,
    }
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_dir() && meta.uid() == uid => {
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            true
        }
        _ => false,
    }
}

/// Obtiene la ruta canónica del socket IPC Unix de Malus DE.
/// Prefiere `XDG_RUNTIME_DIR`; si falta, solo usa un directorio `0700` propiedad del UID actual
/// y nunca devuelve una ruta bajo `/tmp` controlada por otro usuario (ADR 0024, M13).
pub fn ipc_socket_path() -> PathBuf {
    let uid = unsafe { libc::geteuid() };
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        let trimmed = runtime_dir.trim();
        if !trimmed.is_empty() {
            let dir = PathBuf::from(trimmed);
            if ensure_private_runtime_dir(&dir, uid) {
                return dir.join("malus-de-ipc.sock");
            }
            tracing::warn!(
                "⚠️ XDG_RUNTIME_DIR no es confiable ({:?}); usando respaldo privado",
                dir
            );
        }
    }
    if let Some(home) = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        let cache_root = home.join(".cache");
        let malus_cache = cache_root.join("malus-de");
        let runtime_dir = malus_cache.join("runtime");
        let _ = std::fs::create_dir_all(&malus_cache);
        if ensure_private_runtime_dir(&runtime_dir, uid) {
            return runtime_dir.join("malus-de-ipc.sock");
        }
    }
    let tmp_private = PathBuf::from(format!("/tmp/malus-de-runtime-{uid}"));
    if ensure_private_runtime_dir(&tmp_private, uid) {
        return tmp_private.join("malus-de-ipc.sock");
    }
    tracing::warn!(
        "⚠️ Directorio de respaldo IPC no confiable ({:?}); creando carpeta aleatoria privada",
        tmp_private
    );
    static FALLBACK_DIR: OnceLock<PathBuf> = OnceLock::new();
    let dir = FALLBACK_DIR.get_or_init(|| {
        crate::sandbox::create_staging_dir(&std::env::temp_dir(), "malus_ipc_runtime")
            .unwrap_or_else(|_| PathBuf::from("/nonexistent-malus-ipc"))
    });
    dir.join("malus-de-ipc.sock")
}

/// Verifica mediante `SO_PEERCRED` que el proceso conectado al socket Unix pertenece al mismo UID efectivo.
pub fn peer_matches_current_uid(stream: &UnixStream) -> bool {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc != 0 || len as usize != std::mem::size_of::<libc::ucred>() {
        return false;
    }
    let expected_uid = unsafe { libc::geteuid() };
    cred.uid == expected_uid
}

/// Conecta con el socket IPC del compositor y verifica `SO_PEERCRED` en el lado cliente
/// para impedir comunicarse con un socket plantado por otro usuario (ADR 0024, M13).
pub fn connect_ipc_socket() -> std::io::Result<UnixStream> {
    connect_verified_unix_socket(&ipc_socket_path())
}

/// Conecta con un socket Unix y exige que el servidor pertenezca al UID efectivo actual.
pub fn connect_verified_unix_socket(path: &Path) -> std::io::Result<UnixStream> {
    let stream = UnixStream::connect(path)?;
    if !peer_matches_current_uid(&stream) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "El servidor del socket Unix no pertenece al usuario actual",
        ));
    }
    Ok(stream)
}

/// Lee una línea delimitada por `\n` acotando el tamaño máximo para prevenir agotamiento de memoria.
/// Devuelve `Ok(Some(line))` si se leyó una línea válida, `Ok(None)` en EOF, o `Err(InvalidData)` si excede `max_bytes`.
fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    let mut limited = reader.by_ref().take((max_bytes + 1) as u64);
    let read = limited.read_until(b'\n', &mut buf)?;
    if read == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Mensaje IPC excede el tamaño máximo permitido",
        ));
    }
    while matches!(buf.last(), Some(b'\n' | b'\r')) {
        buf.pop();
    }
    let line = String::from_utf8(buf).map_err(|_| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "Mensaje IPC no es UTF-8")
    })?;
    Ok(Some(line))
}

/// Asegura que la ruta del socket no sea un archivo regular ni enlace simbólico antes de limpiarla.
fn remove_stale_socket_if_safe(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.file_type().is_socket() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "No se reemplazará una ruta IPC que no es socket: {}",
                        path.display()
                    ),
                ));
            }
            std::fs::remove_file(path)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

struct ActiveClientGuard {
    active_readers: Arc<AtomicUsize>,
    client_id: u64,
    clients: Arc<Mutex<Vec<(u64, UnixStream)>>>,
}

impl Drop for ActiveClientGuard {
    fn drop(&mut self) {
        self.active_readers.fetch_sub(1, Ordering::SeqCst);
        if let Ok(mut lock) = self.clients.lock() {
            lock.retain(|(id, _)| *id != self.client_id);
        }
    }
}

/// Servidor y difusor de mensajes IPC para el compositor
#[derive(Clone)]
pub struct IpcBroadcaster {
    clients: Arc<Mutex<Vec<(u64, UnixStream)>>>,
    next_client_id: Arc<AtomicU64>,
    last_active: Arc<Mutex<Option<String>>>,
    last_running: Arc<Mutex<Option<String>>>,
    last_minimized: Arc<Mutex<Option<String>>>,
    last_recording_status: Arc<Mutex<Option<String>>>,
    incoming_tx: std::sync::mpsc::Sender<IpcMessage>,
    incoming_rx: Arc<Mutex<std::sync::mpsc::Receiver<IpcMessage>>>,
    /// Aviso opcional que se invoca tras encolar un mensaje entrante, para que el bucle del
    /// compositor despierte al instante en lugar de esperar a su siguiente vuelta.
    incoming_wake: IncomingWake,
}

type IncomingWake = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

impl Default for IpcBroadcaster {
    fn default() -> Self {
        Self::new()
    }
}

impl IpcBroadcaster {
    pub fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            clients: Arc::new(Mutex::new(Vec::new())),
            next_client_id: Arc::new(AtomicU64::new(1)),
            last_active: Arc::new(Mutex::new(None)),
            last_running: Arc::new(Mutex::new(None)),
            last_minimized: Arc::new(Mutex::new(None)),
            last_recording_status: Arc::new(Mutex::new(None)),
            incoming_tx: tx,
            incoming_rx: Arc::new(Mutex::new(rx)),
            incoming_wake: Arc::new(Mutex::new(None)),
        }
    }

    /// Registra la función que despierta al consumidor de `try_recv` cuando llega un mensaje.
    /// Sustituye a la anterior, si la había.
    pub fn set_wake_callback(&self, wake: impl Fn() + Send + 'static) {
        if let Ok(mut slot) = self.incoming_wake.lock() {
            *slot = Some(Box::new(wake));
        }
    }

    /// Obtiene el siguiente mensaje IPC recibido desde algún cliente shell
    pub fn try_recv(&self) -> Option<IpcMessage> {
        self.incoming_rx.lock().unwrap().try_recv().ok()
    }

    /// Inicializa el servidor Unix Listener en un hilo dedicado en segundo plano
    pub fn start_server(&self) -> std::io::Result<()> {
        let path = ipc_socket_path();
        if let Some(parent) = path.parent() {
            let uid = unsafe { libc::geteuid() };
            if !ensure_private_runtime_dir(parent, uid) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "Directorio padre del socket IPC no confiable: {}",
                        parent.display()
                    ),
                ));
            }
        }
        remove_stale_socket_if_safe(&path)?;
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        let clients = self.clients.clone();
        let next_client_id = self.next_client_id.clone();
        let last_active = self.last_active.clone();
        let last_running = self.last_running.clone();
        let last_minimized = self.last_minimized.clone();
        let last_recording_status = self.last_recording_status.clone();
        let incoming_tx = self.incoming_tx.clone();
        let incoming_wake = self.incoming_wake.clone();
        let active_readers = Arc::new(AtomicUsize::new(0));

        thread::spawn(move || {
            tracing::info!("📡 Servidor IPC Malus DE escuchando en: {:?}", path);
            for stream in listener.incoming() {
                if let Ok(mut stream) = stream {
                    if !peer_matches_current_uid(&stream) {
                        tracing::warn!("🔒 Conexión IPC rechazada: UID de cliente no coincide");
                        continue;
                    }

                    let current = active_readers.fetch_add(1, Ordering::SeqCst);
                    if current >= MAX_IPC_CLIENTS {
                        active_readers.fetch_sub(1, Ordering::SeqCst);
                        tracing::warn!(
                            "⚠️ Conexión IPC rechazada: límite de clientes concurrentes ({}) alcanzado",
                            MAX_IPC_CLIENTS
                        );
                        continue;
                    }
                    let client_id = next_client_id.fetch_add(1, Ordering::Relaxed);
                    let guard = ActiveClientGuard {
                        active_readers: active_readers.clone(),
                        client_id,
                        clients: clients.clone(),
                    };

                    let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(20)));
                    // Este compositor pide la ventana del escritorio cuando la necesita
                    if let Ok(json) = serde_json::to_string(&IpcMessage::DesktopSurfaceNeeded {
                        output: None,
                        needed: false,
                        compact_supported: true,
                    }) {
                        let _ = stream.write_all(format!("{json}\n").as_bytes());
                    }
                    // Enviar los últimos estados conocidos al nuevo cliente conectado
                    if let Some(ref act) = *last_active.lock().unwrap() {
                        let _ = stream.write_all(act.as_bytes());
                    }
                    if let Some(ref run) = *last_running.lock().unwrap() {
                        let _ = stream.write_all(run.as_bytes());
                    }
                    if let Some(ref min) = *last_minimized.lock().unwrap() {
                        let _ = stream.write_all(min.as_bytes());
                    }
                    if let Some(ref rec) = *last_recording_status.lock().unwrap() {
                        let _ = stream.write_all(rec.as_bytes());
                    }

                    // Registrar antes de lanzar el hilo lector para que el guard pueda eliminarlo al desconectarse
                    let read_stream_res = stream.try_clone();
                    {
                        let mut lock = clients.lock().unwrap();
                        if lock.len() >= MAX_IPC_CLIENTS {
                            lock.remove(0);
                        }
                        lock.push((client_id, stream));
                    }

                    // Hilo lector para escuchar peticiones del cliente (ej. ActivateApp, ToggleCanopy)
                    if let Ok(read_stream) = read_stream_res {
                        let tx = incoming_tx.clone();
                        let wake = incoming_wake.clone();
                        thread::spawn(move || {
                            let _guard = guard;
                            let mut reader = BufReader::new(read_stream);
                            loop {
                                match read_bounded_line(&mut reader, MAX_IPC_LINE_BYTES) {
                                    Ok(Some(line)) => {
                                        if let Ok(msg) = serde_json::from_str::<IpcMessage>(&line) {
                                            if tx.send(msg).is_ok() {
                                                if let Ok(wake) = wake.lock() {
                                                    if let Some(wake) = wake.as_ref() {
                                                        wake();
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    Ok(None) => break,
                                    Err(err) => {
                                        tracing::warn!(
                                            "⚠️ Cerrando cliente IPC por error de lectura: {}",
                                            err
                                        );
                                        break;
                                    }
                                }
                            }
                        });
                    } else {
                        drop(guard);
                    }
                }
            }
        });

        Ok(())
    }

    /// Difunde un mensaje JSON a todos los clientes shell conectados (Top Bar, Dock, etc.)
    /// Trata un mensaje propio como si hubiera llegado de un cliente.
    pub fn inject(&self, msg: IpcMessage) {
        let _ = self.incoming_tx.send(msg);
    }

    pub fn broadcast(&self, msg: &IpcMessage) {
        let Ok(json) = serde_json::to_string(msg) else {
            return;
        };
        let line = format!("{}\n", json);
        let bytes = line.as_bytes();

        match msg {
            IpcMessage::ActiveAppChanged { .. } => {
                let mut guard = self.last_active.lock().unwrap();
                if guard.as_deref() == Some(line.as_str()) {
                    return;
                }
                *guard = Some(line.clone());
            }
            IpcMessage::RunningAppsChanged { .. } => {
                let mut guard = self.last_running.lock().unwrap();
                if guard.as_deref() == Some(line.as_str()) {
                    return;
                }
                *guard = Some(line.clone());
            }
            IpcMessage::MinimizedWindowsChanged { .. } => {
                let mut guard = self.last_minimized.lock().unwrap();
                if guard.as_deref() == Some(line.as_str()) {
                    return;
                }
                *guard = Some(line.clone());
            }
            IpcMessage::ScreenRecordingStatus { is_recording, .. } => {
                let mut guard = self.last_recording_status.lock().unwrap();
                if *is_recording {
                    *guard = Some(line.clone());
                } else {
                    *guard = None;
                }
            }
            IpcMessage::ScreenRecordingFinished { .. } => {
                let mut guard = self.last_recording_status.lock().unwrap();
                *guard = None;
            }
            _ => {}
        }

        let mut clients = self.clients.lock().unwrap();
        clients.retain_mut(|(_, client)| client.write_all(bytes).is_ok());
    }
}

/// Envía un mensaje IPC de un solo disparo al socket del compositor
pub fn send_ipc_message(msg: &IpcMessage) -> std::io::Result<()> {
    let mut stream = connect_ipc_socket()?;
    let json = serde_json::to_string(msg)?;
    writeln!(stream, "{}", json)?;
    Ok(())
}

pub struct IpcClient;

impl IpcClient {
    pub fn send_command(msg: IpcMessage) -> std::io::Result<()> {
        send_ipc_message(&msg)
    }

    /// Envía la petición que construye `request` con un identificador nuevo y espera hasta
    /// `timeout` la respuesta que reconozca `reply`. `None` si no llega.
    fn query<T>(
        timeout: std::time::Duration,
        request: impl FnOnce(String) -> IpcMessage,
        reply: impl Fn(IpcMessage, &str) -> Option<T>,
    ) -> std::io::Result<Option<T>> {
        let request_id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let mut stream = connect_ipc_socket()?;
        stream.set_read_timeout(Some(timeout))?;
        writeln!(stream, "{}", serde_json::to_string(&request(request_id.clone()))?)?;

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => return Ok(None),
                Ok(_) => {
                    let answer = serde_json::from_str(&line)
                        .ok()
                        .and_then(|msg| reply(msg, &request_id));
                    if answer.is_some() {
                        return Ok(answer);
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(None);
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Geometría de la ventana de aplicación enfocada, según el compositor (espera 250 ms).
    /// La próxima combinación de teclas que se pulse, que no llega a ninguna app. `None` si se
    /// cancela con Escape o pasa el plazo.
    pub fn capture_shortcut() -> std::io::Result<Option<String>> {
        let answer = Self::query(
            std::time::Duration::from_secs(13),
            |request_id| IpcMessage::CaptureShortcut { request_id },
            |msg, id| match msg {
                IpcMessage::ShortcutCaptured { request_id, keys } if request_id == id => Some(keys),
                _ => None,
            },
        )?;
        Ok(answer.flatten())
    }

    pub fn query_focused_window() -> std::io::Result<Option<WindowGeometry>> {
        let answer = Self::query(
            std::time::Duration::from_millis(250),
            |request_id| IpcMessage::QueryFocusedWindow { request_id },
            |msg, id| match msg {
                IpcMessage::FocusedWindowGeometry {
                    request_id,
                    geometry,
                } if request_id == id => Some(geometry),
                _ => None,
            },
        )?;
        Ok(answer.flatten())
    }

    /// Contadores de fluidez del compositor desde la consulta anterior, que quedan a cero.
    /// `None` si el compositor es anterior a esta consulta.
    pub fn take_frame_stats() -> std::io::Result<Option<FrameStats>> {
        Self::query(
            std::time::Duration::from_secs(1),
            |request_id| IpcMessage::QueryFrameStats { request_id },
            |msg, id| match msg {
                IpcMessage::FrameStatsReport { request_id, stats } if request_id == id => {
                    Some(stats)
                }
                _ => None,
            },
        )
    }

    pub fn prepare_theme_transition() -> std::io::Result<bool> {
        let request_id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let mut stream = connect_ipc_socket()?;
        stream.set_read_timeout(Some(std::time::Duration::from_millis(250)))?;
        let request = IpcMessage::PrepareThemeTransition {
            request_id: request_id.clone(),
        };
        let json = serde_json::to_string(&request)?;
        writeln!(stream, "{json}")?;

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => return Ok(false),
                Ok(_) => {
                    if let Ok(IpcMessage::ThemeTransitionPrepared {
                        request_id: prepared_id,
                    }) = serde_json::from_str(&line)
                    {
                        if prepared_id == request_id {
                            return Ok(true);
                        }
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(false);
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Solicita al compositor guardar (o limpiar) las ventanas abiertas de forma síncrona
    /// antes de cerrar sesión, reiniciar o apagar.
    pub fn prepare_session_exit(reopen_windows: bool) -> std::io::Result<Option<usize>> {
        let request_id = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let mut stream = connect_ipc_socket()?;
        stream.set_read_timeout(Some(std::time::Duration::from_millis(1200)))?;
        let request = IpcMessage::PrepareSessionExit {
            request_id: request_id.clone(),
            reopen_windows,
        };
        let json = serde_json::to_string(&request)?;
        writeln!(stream, "{json}")?;

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => return Ok(None),
                Ok(_) => {
                    if let Ok(IpcMessage::SessionExitPrepared {
                        request_id: prepared_id,
                        saved_windows,
                    }) = serde_json::from_str(&line)
                    {
                        if prepared_id == request_id {
                            return Ok(Some(saved_windows));
                        }
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(None);
                }
                Err(error) => return Err(error),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_arrow_without_glass_surface_still_parses() {
        // Lo que manda un cliente anterior al cristal del compositor: pinta él su relleno.
        let old = r#"{"PopupArrow":{"pid":7,"arrow_height":11.0,"radius":20.0}}"#;
        assert!(matches!(
            serde_json::from_str(old),
            Ok(IpcMessage::PopupArrow { pid: 7, glass_surface: None, .. })
        ));
        let new = IpcMessage::PopupArrowCenter { pid: 7, center: 80.0, base: 28.0, glass_surface: Some(42) };
        let json = serde_json::to_string(&new).unwrap();
        assert!(matches!(
            serde_json::from_str(&json),
            Ok(IpcMessage::PopupArrowCenter { glass_surface: Some(42), .. })
        ));
    }

    #[test]
    fn test_theme_transition_messages_round_trip() {
        let request = IpcMessage::PrepareThemeTransition {
            request_id: "request-1".to_string(),
        };
        let serialized = serde_json::to_string(&request).expect("Debe serializar");
        assert!(matches!(
            serde_json::from_str::<IpcMessage>(&serialized),
            Ok(IpcMessage::PrepareThemeTransition { request_id }) if request_id == "request-1"
        ));

        let response = IpcMessage::ThemeTransitionPrepared {
            request_id: "request-1".to_string(),
        };
        let serialized = serde_json::to_string(&response).expect("Debe serializar");
        assert!(matches!(
            serde_json::from_str::<IpcMessage>(&serialized),
            Ok(IpcMessage::ThemeTransitionPrepared { request_id }) if request_id == "request-1"
        ));
    }

    #[test]
    fn test_branches_menu_ipc_messages_round_trip() {
        let action = IpcMessage::BranchesMenuAction {
            action: "set_view_mode".to_string(),
            arg: Some("list".to_string()),
        };
        let serialized = serde_json::to_string(&action).expect("Debe serializar");
        assert!(matches!(
            serde_json::from_str::<IpcMessage>(&serialized),
            Ok(IpcMessage::BranchesMenuAction { action, arg })
                if action == "set_view_mode" && arg.as_deref() == Some("list")
        ));

        let state = IpcMessage::BranchesMenuStateChanged {
            view_mode: "columns".to_string(),
            sort_by: "date_modified".to_string(),
            use_groups: true,
            sidebar_visible: true,
            path_bar_visible: false,
            status_bar_visible: true,
            tab_bar_visible: false,
            toolbar_visible: true,
            can_go_back: true,
            can_go_forward: false,
            has_selection: true,
            has_clipboard: false,
            can_undo: true,
            tab_count: 2,
            is_fullscreen: false,
            view_options_visible: true,
            jobs_active: false,
        };
        let serialized = serde_json::to_string(&state).expect("Debe serializar");
        assert!(matches!(
            serde_json::from_str::<IpcMessage>(&serialized),
            Ok(IpcMessage::BranchesMenuStateChanged {
                view_mode,
                sort_by,
                use_groups: true,
                path_bar_visible: false,
                tab_count: 2,
                ..
            }) if view_mode == "columns" && sort_by == "date_modified"
        ));
    }

    #[test]
    fn test_minimized_windows_serialization() {
        let msg = IpcMessage::MinimizedWindowsChanged {
            windows: vec![MinimizedWindowInfo {
                window_id: 42,
                app_id: "org.gnome.Nautilus".to_string(),
                title: "Archivos — Documentos".to_string(),
                icon_name: Some("system-file-manager".to_string()),
                thumbnail_path: None,
                is_animating: true,
                dock_output: None,
            }],
        };

        let json = serde_json::to_string(&msg).expect("Debe serializar");
        let parsed: IpcMessage = serde_json::from_str(&json).expect("Debe deserializar");

        if let IpcMessage::MinimizedWindowsChanged { windows } = parsed {
            assert_eq!(windows.len(), 1);
            assert_eq!(windows[0].window_id, 42);
            assert_eq!(windows[0].app_id, "org.gnome.Nautilus");
            assert_eq!(windows[0].icon_name.as_deref(), Some("system-file-manager"));
            assert!(windows[0].is_animating);
        } else {
            panic!("Tipo de mensaje incorrecto");
        }

        let legacy_json = r#"{"window_id":43,"app_id":"app","title":"Ventana","icon_name":null}"#;
        let legacy_info: MinimizedWindowInfo =
            serde_json::from_str(legacy_json).expect("Debe aceptar la lista de ventanas anterior");
        assert_eq!(legacy_info.thumbnail_path, None);
        assert!(!legacy_info.is_animating);
    }

    #[test]
    fn test_dock_slot_and_genie_messages() {
        let slot_msg = IpcMessage::RegisterDockSlot {
            window_id: 10,
            x: 500,
            y: 980,
            width: 48,
            height: 44,
            dock_output: None,
        };
        let json = serde_json::to_string(&slot_msg).unwrap();
        assert!(json.contains("RegisterDockSlot"));

        let restore_msg = IpcMessage::AnimateRestore { window_id: 10 };
        let json_restore = serde_json::to_string(&restore_msg).unwrap();
        assert!(json_restore.contains("AnimateRestore"));
    }

    #[test]
    fn test_screenshot_request_serialization() {
        let msg = IpcMessage::CaptureScreenshot {
            destination: "/run/user/1000/malus-screenshot-test.png".to_string(),
            show_pointer: true,
        };
        let json = serde_json::to_string(&msg).expect("Serialización falló");
        let parsed: IpcMessage = serde_json::from_str(&json).expect("Deserialización falló");
        assert!(matches!(
            parsed,
            IpcMessage::CaptureScreenshot { destination, show_pointer: true }
                if destination == "/run/user/1000/malus-screenshot-test.png"
        ));
    }

    #[test]
    fn test_screenshot_output_request_serialization() {
        let msg = IpcMessage::CaptureScreenshotForOutput {
            destination: "/run/user/1000/malus-screenshot-area.png".to_string(),
            output_name: "DP-1".to_string(),
            show_pointer: false,
        };
        let json = serde_json::to_string(&msg).expect("Serialización falló");
        let parsed: IpcMessage = serde_json::from_str(&json).expect("Deserialización falló");
        assert!(matches!(
            parsed,
            IpcMessage::CaptureScreenshotForOutput {
                show_pointer: false,
                destination,
                output_name
            } if destination == "/run/user/1000/malus-screenshot-area.png"
                && output_name == "DP-1"
        ));
    }

    #[test]
    fn test_screen_recording_serialization() {
        let msg = IpcMessage::StartScreenRecording {
            destination: "/home/user/video.mp4".to_string(),
            rect: Some((100, 200, 800, 600)),
            include_audio: true,
            fps: 60,
            lossless: true,
        };
        let json = serde_json::to_string(&msg).expect("Serialización falló");
        let parsed: IpcMessage = serde_json::from_str(&json).expect("Deserialización falló");
        assert!(matches!(
            parsed,
            IpcMessage::StartScreenRecording {
                destination,
                rect: Some((100, 200, 800, 600)),
                include_audio: true,
                fps: 60,
                lossless: true,
            } if destination == "/home/user/video.mp4"
        ));

        // Retrocompatibilidad: payloads antiguos sin campo `lossless` deben deserializarse con false
        let legacy_json = r#"{"StartScreenRecording":{"destination":"/home/user/old.mp4","rect":null,"include_audio":false,"fps":30}}"#;
        let legacy_parsed: IpcMessage =
            serde_json::from_str(legacy_json).expect("Deserialización legacy falló");
        assert!(matches!(
            legacy_parsed,
            IpcMessage::StartScreenRecording {
                lossless: false,
                fps: 30,
                ..
            }
        ));

        let stop = IpcMessage::StopScreenRecording;
        let json = serde_json::to_string(&stop).expect("Serialización falló");
        let parsed: IpcMessage = serde_json::from_str(&json).expect("Deserialización falló");
        assert!(matches!(parsed, IpcMessage::StopScreenRecording));
    }

    #[test]
    fn test_read_bounded_line_rejects_oversized_payload() {
        let mut cursor = std::io::Cursor::new(b"hola\n");
        let ok = read_bounded_line(&mut cursor, 16).expect("Debe leer línea corta");
        assert_eq!(ok.as_deref(), Some("hola"));
        assert_eq!(read_bounded_line(&mut cursor, 16).unwrap(), None);

        let oversized = vec![b'A'; 128];
        let mut big_cursor = std::io::Cursor::new(oversized);
        let err = read_bounded_line(&mut big_cursor, 64).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn test_peer_matches_current_uid_on_unix_pair() {
        let (a, _b) = UnixStream::pair().expect("pair");
        assert!(peer_matches_current_uid(&a));
    }

    #[test]
    fn test_place_active_window_ipc_round_trip() {
        let json = serde_json::to_string(&IpcMessage::PlaceActiveWindow { to: WindowPlace::TopLeft }).expect("serializa");
        assert!(json.contains("top_left"));
        assert!(matches!(
            serde_json::from_str::<IpcMessage>(&json),
            Ok(IpcMessage::PlaceActiveWindow { to: WindowPlace::TopLeft })
        ));
    }

    #[test]
    fn test_hide_other_windows_ipc_round_trip() {
        let msg = IpcMessage::HideOtherWindows;
        let json = serde_json::to_string(&msg).expect("Debe serializar HideOtherWindows");
        assert!(matches!(
            serde_json::from_str::<IpcMessage>(&json),
            Ok(IpcMessage::HideOtherWindows)
        ));
    }

    #[test]
    fn test_remove_stale_socket_rejects_regular_file() {
        let tmp = std::env::temp_dir().join(format!(
            "malus-ipc-non-socket-{}",
            std::process::id()
        ));
        std::fs::write(&tmp, b"not a socket").unwrap();
        let res = remove_stale_socket_if_safe(&tmp);
        assert!(res.is_err());
        assert!(tmp.exists());
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn test_control_center_glass_regions_ipc_round_trip() {
        let msg = IpcMessage::SetControlCenterGlassRegions {
            regions: vec![
                GlassRegion {
                    x: 8,
                    y: 8,
                    width: 150,
                    height: 70,
                    radius: 35.0,
                    is_capsule: true,
                    exponent: None,
                    ..Default::default()
                },
                GlassRegion {
                    x: 168,
                    y: 8,
                    width: 150,
                    height: 150,
                    radius: 26.0,
                    is_capsule: false,
                    exponent: None,
                    ..Default::default()
                },
            ],
            editing: 0.5,
        };
        let json = serde_json::to_string(&msg).expect("serializar SetControlCenterGlassRegions");
        let parsed: IpcMessage =
            serde_json::from_str(&json).expect("deserializar SetControlCenterGlassRegions");
        match parsed {
            IpcMessage::SetControlCenterGlassRegions { regions, editing } => {
                assert_eq!((regions.len(), editing), (2, 0.5));
                assert!(regions[0].is_capsule);
                assert!(!regions[1].is_capsule);
                assert_eq!((regions[1].width, regions[1].height), (150, 150));
            }
            other => panic!("mensaje inesperado: {other:?}"),
        }
    }

    #[test]
    fn only_visible_tiles_count_as_plain_glass() {
        let tile = GlassRegion { width: 64, height: 64, ..Default::default() };
        assert!(tile.is_plain_glass());
        assert!(!GlassRegion { fade: 1.0, ..tile }.is_plain_glass());
        assert!(!GlassRegion { height: 2, ..tile }.is_plain_glass());
        for material in [GlassMaterial::Slot, GlassMaterial::Vacancy, GlassMaterial::Card] {
            assert!(!GlassRegion { material, ..tile }.is_plain_glass());
        }
    }

    #[test]
    fn notification_banner_glass_round_trips() {
        let card = GlassRegion { x: 8, y: 8, width: 372, height: 88, radius: 44.0, material: GlassMaterial::Card, ..Default::default() };
        let banners = vec![NotificationBannerGlass { surface: 31, regions: vec![card] }];
        let json = serde_json::to_string(&IpcMessage::SetNotificationBannerGlass { banners: banners.clone() }).unwrap();
        match serde_json::from_str(&json) {
            Ok(IpcMessage::SetNotificationBannerGlass { banners: parsed }) => assert_eq!(parsed, banners),
            other => panic!("mensaje inesperado: {other:?}"),
        }
    }

    #[test]
    fn test_notification_center_glass_regions_ipc_round_trip() {
        let msg = IpcMessage::SetNotificationCenterGlassRegions {
            regions: vec![
                GlassRegion {
                    x: 4,
                    y: 4,
                    width: 356,
                    height: 76,
                    radius: 26.0,
                    is_capsule: false,
                    exponent: None,
                    ..Default::default()
                },
                GlassRegion {
                    x: 110,
                    y: 94,
                    width: 118,
                    height: 32,
                    radius: 16.0,
                    is_capsule: false,
                    exponent: Some(4.2),
                    ..Default::default()
                },
            ],
        };
        let json =
            serde_json::to_string(&msg).expect("serializar SetNotificationCenterGlassRegions");
        let parsed: IpcMessage =
            serde_json::from_str(&json).expect("deserializar SetNotificationCenterGlassRegions");
        match parsed {
            IpcMessage::SetNotificationCenterGlassRegions { regions } => {
                assert_eq!(regions.len(), 2);
                assert!(!regions[0].is_capsule);
                assert!(!regions[1].is_capsule);
                assert_eq!(regions[1].exponent, Some(4.2));
                assert_eq!((regions[0].width, regions[0].height), (356, 76));
            }
            other => panic!("mensaje inesperado: {other:?}"),
        }
    }

    #[test]
    fn test_active_client_guard_removes_disconnected_client_without_evicting_others() {
        let active_readers = Arc::new(AtomicUsize::new(2));
        let (a, _a_peer) = UnixStream::pair().expect("pair a");
        let (b, _b_peer) = UnixStream::pair().expect("pair b");
        let clients = Arc::new(Mutex::new(vec![(1, a), (2, b)]));
        {
            let _guard = ActiveClientGuard {
                active_readers: active_readers.clone(),
                client_id: 2,
                clients: clients.clone(),
            };
        }
        assert_eq!(active_readers.load(Ordering::SeqCst), 1);
        let remaining: Vec<u64> = clients.lock().unwrap().iter().map(|(id, _)| *id).collect();
        assert_eq!(remaining, vec![1]);
    }

    #[test]
    fn test_quit_app_and_open_windows_ipc_round_trip() {
        let quit = IpcMessage::QuitApp {
            app_id: "dev.malus.Branches".to_string(),
        };
        let quit_json = serde_json::to_string(&quit).expect("serializar QuitApp");
        match serde_json::from_str::<IpcMessage>(&quit_json).expect("deserializar QuitApp") {
            IpcMessage::QuitApp { app_id } => assert_eq!(app_id, "dev.malus.Branches"),
            other => panic!("mensaje inesperado: {other:?}"),
        }

        let open = IpcMessage::OpenWindowsChanged {
            windows: vec![AppSwitcherItem {
                window_id: 42,
                app_id: "org.gnome.Ptyxis".to_string(),
                title: "Terminal".to_string(),
                icon_name: None,
                is_minimized: false,
                on_screen: true,
                fullscreen: false,
            }],
        };
        let open_json = serde_json::to_string(&open).expect("serializar OpenWindowsChanged");
        match serde_json::from_str::<IpcMessage>(&open_json)
            .expect("deserializar OpenWindowsChanged")
        {
            IpcMessage::OpenWindowsChanged { windows } => {
                assert_eq!(windows.len(), 1);
                assert_eq!(windows[0].window_id, 42);
                assert_eq!(windows[0].app_id, "org.gnome.Ptyxis");
            }
            other => panic!("mensaje inesperado: {other:?}"),
        }

        let hide_nc_json =
            serde_json::to_string(&IpcMessage::HideNotificationCenter).expect("serializar HideNC");
        assert!(matches!(
            serde_json::from_str::<IpcMessage>(&hide_nc_json).expect("deserializar HideNC"),
            IpcMessage::HideNotificationCenter
        ));

        let hide_cc_json =
            serde_json::to_string(&IpcMessage::HideControlCenter).expect("serializar HideCC");
        assert!(matches!(
            serde_json::from_str::<IpcMessage>(&hide_cc_json).expect("deserializar HideCC"),
            IpcMessage::HideControlCenter
        ));

        let prep = IpcMessage::PrepareSessionExit {
            request_id: "req-42".to_string(),
            reopen_windows: true,
        };
        let prep_json = serde_json::to_string(&prep).expect("serializar PrepareSessionExit");
        match serde_json::from_str::<IpcMessage>(&prep_json)
            .expect("deserializar PrepareSessionExit")
        {
            IpcMessage::PrepareSessionExit {
                request_id,
                reopen_windows,
            } => {
                assert_eq!(request_id, "req-42");
                assert!(reopen_windows);
            }
            other => panic!("mensaje inesperado: {other:?}"),
        }

        let ready = IpcMessage::SessionExitPrepared {
            request_id: "req-42".to_string(),
            saved_windows: 3,
        };
        let ready_json = serde_json::to_string(&ready).expect("serializar SessionExitPrepared");
        match serde_json::from_str::<IpcMessage>(&ready_json)
            .expect("deserializar SessionExitPrepared")
        {
            IpcMessage::SessionExitPrepared {
                request_id,
                saved_windows,
            } => {
                assert_eq!(request_id, "req-42");
                assert_eq!(saved_windows, 3);
            }
            other => panic!("mensaje inesperado: {other:?}"),
        }
    }

    #[test]
    fn ensure_private_runtime_dir_rejects_symlink_and_wrong_owner() {
        let base = crate::sandbox::create_staging_dir(&std::env::temp_dir(), "ipc_rt_test")
            .expect("crear staging");
        let uid = unsafe { libc::geteuid() };

        let good = base.join("good");
        assert!(ensure_private_runtime_dir(&good, uid));
        let mode = std::fs::symlink_metadata(&good).unwrap().mode() & 0o777;
        assert_eq!(mode, 0o700);
        // Dueño distinto debe rechazarse.
        assert!(!ensure_private_runtime_dir(&good, uid.wrapping_add(1)));

        // Enlace simbólico precreado debe rechazarse.
        let link = base.join("symlinked");
        std::os::unix::fs::symlink(&good, &link).unwrap();
        assert!(!ensure_private_runtime_dir(&link, uid));

        // Conexión verificada por SO_PEERCRED contra un socket propio debe pasar.
        let sock_path = good.join("test.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let client = connect_verified_unix_socket(&sock_path).expect("SO_PEERCRED válido");
        assert!(peer_matches_current_uid(&client));
        drop(client);
        drop(listener);

        let _ = std::fs::remove_dir_all(&base);
    }
}

use cairo::{Context, Format, ImageSurface, LinearGradient, Operator, RadialGradient};
use gio::prelude::AppInfoExt;
use malus_de_common::canopy::{fold, likeness, word_starts_with, FileKind, History, QuickKeys};
use malus_de_common::clipboard::{ClipKind, ClipboardCommand, HistoryEntry};
use malus_de_common::i18n::{current_language, t, tf, Language};
use malus_de_common::icon_tile::{is_predominantly_light, solid_tile, Paper};
use malus_de_common::ipc::MenuItemInfo;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                Kind,
            },
            gles::GlesRenderer,
            RendererSuper,
        },
    },
    input::keyboard::{keysyms, Keysym, ModifiersState},
    utils::{Logical, Physical, Point, Rectangle, Size},
};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::ffi::OsStr;
use std::fs;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{info, warn};

use crate::canopy_files::{CanopyFiles, FileEntry, Question};
use crate::canopy_loader::{malus_notes_dir, CanopyLoader, CanopyNote, Icon, IconPixels, Settings};
use crate::canopy_motion::{self, BubblePose, Bubbles, Spring};
use crate::canopy_assistant::{Assistant, Click};
use crate::canopy_notepad::{self, Calculator, Ink, Notepad, Task};
use crate::cc_glass::{CanopyGlass, CanopyLook, CanopyShape, Glass};

const WIDTH: i32 = 626;
const HEIGHT: i32 = 110;
const GUTTER: f64 = 28.0;
const SEARCH_WIDTH: f64 = 430.0;
const BUTTON_SIZE: f64 = 54.0;
const GAP: f64 = 16.0;
const SEPARATION_DURATION: Duration = Duration::from_millis(480);

// Dimensiones lógicas del lienzo unificado de Canopy en el compositor
pub const CANVAS_LOGICAL_W: i32 = 706;
pub const CANVAS_LOGICAL_H: i32 = 540;
pub const CONTENT_W: f64 = 650.0;
pub const CAPSULE_W: f64 = 426.0;
pub const CAPSULE_H: f64 = 54.0;
pub const MODE_BTN_SIZE: f64 = 48.0;
pub const MODE_BTN_GAP: f64 = 8.0;
pub const CARD_RADIUS: f64 = 30.0;
pub const SQUIRCLE_EXPONENT: f64 = 4.2;
pub const CANOPY_TOP_MARGIN: i32 = 160;
/// Botones de categoría y resultados, desde el borde de arriba de la tarjeta.
const CHIPS_TOP: f64 = 64.0;
const CHIP_H: f64 = 26.0;
const CHIP_GAP: f64 = 8.0;
const RESULTS_TOP: f64 = 102.0;
const ROW_H: f64 = 56.0;
const APPS_GRID_COLS: usize = 7;
const APPS_GRID_MARGIN_X: f64 = 18.0;
const APPS_CELL_H: f64 = 92.0;
const APPS_ICON_SIZE: i32 = 50;
const APPS_SUGGESTED_DIVIDER_H: f64 = 18.0;
const APPS_CARD_MAX_H: f64 = 480.0;
/// Cuántos resultados de cada cosa caben en «Todo».
const MAX_APPS: usize = 6;
const MAX_MENU_ITEMS: usize = 4;
const MAX_FILES: usize = 5;
/// Y cuántos cuando se ha pedido solo esa.
const MAX_ALONE: usize = 24;
/// Con menos letras, casi todo lo de los menús valdría.
const MIN_MENU_QUERY: usize = 2;
/// Alto del pie de la tarjeta cuando solo hay una cuenta.
const SUM_FOOTER_H: f64 = 36.0;
/// Radio con que dobla la lente las esquinas de la tarjeta desplegada, el de los menús.
const GLASS_LENS_RADIUS: f64 = 24.0;
/// Alcance de la fusión de los botones al recogerse, en radios: con ella los huecos entre ellos se
/// cierran y queda una sola silueta de borde ondulado.
const GLASS_BLEND: f64 = 2.1;
/// Dónde nacen las burbujas, desde el extremo de la barra separada, y su tamaño respecto al del botón.
const BUBBLE_START_X: f64 = 8.0;
const BUBBLE_START_SIZE: f64 = 0.13;
/// Desenfoque de los iconos (σ, px lógicos) cuando empiezan a verse.
const ICON_BLUR: f64 = 6.0;
/// Cuánto más ancha llega la barra al abrirse Canopy.
const APPEAR_STRETCH: f64 = 0.115;
/// Lo que tarda el alto de la tarjeta en seguir al ancho.
const CARD_HEIGHT_DELAY: Duration = Duration::from_millis(30);
const CLOSE_DURATION: Duration = Duration::from_millis(70);
/// Margen entre pulsar el icono de Aplicaciones del Dock y que llegue su orden.
const SAME_CLICK: Duration = Duration::from_millis(700);
/// Tras el cierre se sigue dibujando un momento, ya invisible, para que cada pantalla limpie el último
/// fotograma.
const CLOSE_TAIL: Duration = Duration::from_millis(60);
/// Cuánto crece al cerrarse.
const CLOSE_GROW: f64 = 0.02;

#[derive(Debug, Clone)]
pub struct CanopyControlsTransition {
    started_at: Instant,
    from: f64,
    to: f64,
}

impl CanopyControlsTransition {
    pub fn new(from: f64, to: f64, started_at: Instant) -> Self {
        Self {
            started_at,
            from: from.clamp(0.0, 1.0),
            to: to.clamp(0.0, 1.0),
        }
    }

    pub fn progress_at(&self, now: Instant) -> f64 {
        let progress = (now.saturating_duration_since(self.started_at).as_secs_f64()
            / SEPARATION_DURATION.as_secs_f64())
        .clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - progress).powi(3);
        self.from + (self.to - self.from) * eased
    }
}

#[derive(Debug, Clone)]
pub struct SmoothTransition {
    started_at: Instant,
    duration: Duration,
    from: f64,
    to: f64,
}

impl SmoothTransition {
    pub fn settled(val: f64) -> Self {
        let now = Instant::now();
        Self {
            started_at: now - Duration::from_secs(10),
            duration: Duration::from_millis(1),
            from: val,
            to: val,
        }
    }

    pub fn new(from: f64, to: f64, now: Instant, duration: Duration) -> Self {
        Self {
            started_at: now,
            duration: duration.max(Duration::from_millis(1)),
            from,
            to,
        }
    }

    pub fn retarget(&mut self, new_to: f64, now: Instant, duration: Duration) {
        if (self.to - new_to).abs() < 1e-4 {
            return;
        }
        let current = self.value_at(now);
        self.from = current;
        self.to = new_to;
        self.started_at = now;
        self.duration = duration.max(Duration::from_millis(1));
    }

    pub fn value_at(&self, now: Instant) -> f64 {
        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f64();
        let total = self.duration.as_secs_f64().max(0.001);
        let t = (elapsed / total).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        self.from + (self.to - self.from) * eased
    }

    pub fn is_animating(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started_at) < self.duration
            && (self.to - self.from).abs() > 1e-4
    }

    pub fn target(&self) -> f64 {
        self.to
    }
}

/// Devuelve `(locale_completo, codigo_idioma)` acorde al idioma activo de Malus DE (p. ej. `("es_ES", "es")`).
fn session_locale_codes() -> (String, String) {
    let active = current_language();
    let (fallback_full, lang_code) = active.locale_pair();
    let env_full = std::env::var("LC_ALL")
        .ok()
        .filter(|v| !v.trim().is_empty() && v != "C" && v != "POSIX")
        .or_else(|| {
            std::env::var("LC_MESSAGES")
                .ok()
                .filter(|v| !v.trim().is_empty() && v != "C" && v != "POSIX")
        })
        .or_else(|| {
            std::env::var("LANGUAGE")
                .ok()
                .and_then(|v| v.split(':').next().map(str::to_string))
                .filter(|v| !v.trim().is_empty() && v != "C" && v != "POSIX")
        })
        .or_else(|| std::env::var("LANG").ok().filter(|v| !v.trim().is_empty()))
        .map(|raw| {
            raw.split('.')
                .next()
                .unwrap_or(&raw)
                .split('@')
                .next()
                .unwrap_or(&raw)
                .trim()
                .to_string()
        })
        .filter(|loc| {
            loc.split(['_', '-'])
                .next()
                .is_some_and(|code| code.eq_ignore_ascii_case(lang_code))
        });
    (
        env_full.unwrap_or_else(|| fallback_full.to_string()),
        lang_code.to_string(),
    )
}

pub fn is_spanish_session() -> bool {
    current_language() == Language::Es
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanopyMode {
    Search,
    Applications,
    Files,
    Actions,
    Clipboard,
    /// Bloc de cálculo. No tiene botón propio: se llega con `Super + 5`, desde una cuenta o desde las
    /// acciones.
    Notepad,
    /// La conversación con el asistente. Se llega al preguntarle algo.
    Assistant,
}

impl CanopyMode {
    pub fn from_button_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Applications),
            1 => Some(Self::Files),
            2 => Some(Self::Actions),
            3 => Some(Self::Clipboard),
            _ => None,
        }
    }

    pub fn button_index(self) -> Option<usize> {
        match self {
            Self::Search | Self::Notepad | Self::Assistant => None,
            Self::Applications => Some(0),
            Self::Files => Some(1),
            Self::Actions => Some(2),
            Self::Clipboard => Some(3),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Search => t("compositor.canopy.mode_search_title"),
            Self::Applications => t("compositor.canopy.mode_apps_title"),
            Self::Files => t("compositor.canopy.mode_files_title"),
            Self::Actions => t("compositor.canopy.mode_actions_title"),
            Self::Clipboard => t("compositor.canopy.mode_clipboard_title"),
            Self::Notepad => t("compositor.canopy.mode_notepad_title"),
            Self::Assistant => t("assistant.title"),
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            Self::Search => t("compositor.canopy.placeholder_search"),
            Self::Applications => t("compositor.canopy.placeholder_apps"),
            Self::Files => t("compositor.canopy.placeholder_files"),
            Self::Actions => t("compositor.canopy.placeholder_actions"),
            Self::Clipboard => t("compositor.canopy.placeholder_clipboard"),
            Self::Notepad => t("compositor.canopy.calc_hint"),
            Self::Assistant => t("assistant.another"),
        }
    }

    pub fn shortcut_badge(self) -> &'static str {
        match self {
            Self::Search | Self::Assistant => "",
            Self::Applications => "⌘1",
            Self::Files => "⌘2",
            Self::Actions => "⌘3",
            Self::Clipboard => "⌘4",
            Self::Notepad => "⌘5",
        }
    }

    pub fn filter_chips(self) -> Vec<&'static str> {
        match self {
            Self::Search => vec![
                t("compositor.canopy.chip_all"),
                t("compositor.canopy.chip_apps"),
                t("compositor.canopy.chip_files"),
                t("compositor.canopy.chip_actions"),
            ],
            Self::Applications => vec![
                t("compositor.canopy.chip_all"),
                t("compositor.canopy.chip_productivity"),
                t("compositor.canopy.chip_development"),
                t("compositor.canopy.chip_media"),
                t("compositor.canopy.chip_system"),
            ],
            Self::Files => vec![
                t("compositor.canopy.chip_all"),
                t("compositor.canopy.chip_pdf"),
                t("compositor.canopy.chip_images"),
                t("compositor.canopy.chip_documents"),
                t("compositor.canopy.chip_code"),
            ],
            Self::Actions => vec![
                t("compositor.canopy.chip_all"),
                t("compositor.canopy.chip_system"),
                t("compositor.canopy.chip_quick_note"),
                t("compositor.canopy.chip_desktop"),
            ],
            Self::Clipboard => vec![
                t("compositor.canopy.chip_all"),
                t("compositor.canopy.chip_text"),
                t("compositor.canopy.chip_links"),
            ],
            Self::Notepad | Self::Assistant => Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppEntry {
    pub name: String,
    pub exec: String,
    pub desktop_file: String,
    pub icon: String,
    pub comment: String,
    pub categories: String,
    pub search_terms: String,
    /// El nombre y todo lo demás, listos para buscar en ellos.
    folded: OnceCell<Box<(String, String)>>,
}

impl AppEntry {
    /// Cuánto se parece a lo buscado: primero cuenta el nombre y, si no, lo que dice de ella.
    fn nearness(&self, query: &str) -> Option<u32> {
        let (name, rest) = &**self.folded.get_or_init(|| {
            let rest = [&self.comment, &self.exec, &self.search_terms].map(|text| fold(text)).join("\n");
            Box::new((fold(&self.name), rest))
        });
        likeness(name, query).or_else(|| word_starts_with(rest, query).then_some(10))
    }

    /// Cómo la recuerdan el historial y las teclas rápidas.
    fn target(&self) -> String {
        format!("app:{}", self.desktop_file)
    }
}

#[derive(Clone, Debug)]
pub struct ActionTemplateState {
    pub action_id: &'static str,
    pub label_prefix: &'static str,
    pub field1_placeholder: &'static str,
    pub field1_value: String,
    pub label_mid: &'static str,
    pub field2_placeholder: &'static str,
    pub field2_value: String,
    pub active_field: usize,
}

#[derive(Clone, Debug)]
pub enum ResultExecuteAction {
    LaunchDesktopApp {
        desktop_file: String,
        exec: String,
    },
    OpenFile(PathBuf),
    OpenNote(String),
    RunCommand(String),
    OpenTemplate {
        action_id: &'static str,
        label_prefix: &'static str,
        field1_placeholder: &'static str,
        default_field2: &'static str,
        label_mid: &'static str,
        field2_placeholder: &'static str,
    },
    CopyText(String),
    /// Vuelve a copiar algo del historial del portapapeles, sea texto o no.
    RestoreClip(u64),
    /// Buscarlo en internet: hasta aquí no se ha enviado nada.
    OpenUrl(String),
    /// Un elemento de la lista de menús que mandó la barra.
    RunMenuItem { list: u64, index: usize },
    OpenNotepad,
    /// Preguntárselo al asistente: hasta aquí no se ha enviado nada.
    Ask,
    ToggleTheme,
    SystemLogout,
    SystemReboot,
    SystemPowerOff,
}

#[derive(Clone, Debug)]
pub struct CanopyRowItem {
    pub title: String,
    pub subtitle: String,
    pub badge: String,
    pub icon_kind: RowIconKind,
    pub action: ResultExecuteAction,
    /// Con qué se le reconoce la próxima vez: para las teclas rápidas y para lo que más se elige. Lo que no
    /// se repite no lo tiene.
    pub target: Option<String>,
}

#[derive(Clone, Debug)]
pub enum RowIconKind {
    Calculator,
    App(String),
    File(FileKind),
    Folder,
    Action,
    Menu,
    Web,
    Assistant,
    Clipboard,
}

/// Se están escribiendo las teclas rápidas de un resultado.
#[derive(Clone, Debug)]
struct KeyEdit {
    target: String,
    title: String,
    keys: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanopyDragApp {
    pub name: String,
    pub icon: String,
    pub command: String,
    pub desktop_file: String,
    pub matchers: Vec<String>,
}

impl CanopyDragApp {
    pub fn from_desktop_entry(name: &str, icon: &str, exec: &str, desktop_file: &str) -> Self {
        let command = exec
            .split_whitespace()
            .filter(|part| !part.starts_with('%'))
            .collect::<Vec<_>>()
            .join(" ");
        let mut matchers = Vec::new();
        let mut push_unique = |val: String| {
            let trimmed = val.trim().to_string();
            if !trimmed.is_empty()
                && !matchers
                    .iter()
                    .any(|m: &String| m.eq_ignore_ascii_case(&trimmed))
            {
                matchers.push(trimmed);
            }
        };

        if let Some(stem) = Path::new(desktop_file).file_stem().and_then(|s| s.to_str()) {
            push_unique(stem.to_string());
            push_unique(stem.to_lowercase());
        }
        if let Some(first_bin) = command
            .split_whitespace()
            .next()
            .and_then(|bin| Path::new(bin).file_name())
            .and_then(|s| s.to_str())
        {
            push_unique(first_bin.to_lowercase());
        }
        push_unique(name.to_lowercase());

        Self {
            name: name.to_string(),
            icon: if icon.trim().is_empty() {
                "application-x-executable".to_string()
            } else {
                icon.to_string()
            },
            command,
            desktop_file: desktop_file.to_string(),
            matchers,
        }
    }
}

#[derive(Clone, Debug)]
struct PendingCanopyDrag {
    app: CanopyDragApp,
    row_or_cell_index: usize,
    press_loc: Point<f64, Logical>,
    current_loc: Point<f64, Logical>,
    active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CanopyPointerReleaseOutcome {
    Consumed,
    PinToDock {
        app: CanopyDragApp,
        insert_at_dock_x: Option<i32>,
    },
    CreateDesktopShortcut {
        app: CanopyDragApp,
        drop_loc: Point<f64, Logical>,
    },
}

#[derive(Clone, Debug)]
pub struct ActiveDockIconDrag {
    pub name: String,
    pub icon: String,
    pub current_loc: Point<f64, Logical>,
}

#[derive(Clone, Debug)]
pub struct DockPoofAnimation {
    pub name: String,
    pub icon: String,
    pub loc: Point<f64, Logical>,
    pub started_at: Instant,
}

const DOCK_POOF_DURATION: Duration = Duration::from_millis(380);
/// Tamaño del icono al empezar el «puff»; encoge a partir de ahí.
const POOF_ICON_SIZE: i32 = 52;

/// Todo lo que se mueve en Canopy, en un instante.
#[derive(Debug, Clone, Copy)]
struct Pose {
    bubbles: BubblePose,
    /// De barra (`0`) a tarjeta (`1`).
    expand: f64,
    /// Alto de la barra o de la tarjeta.
    height: f64,
    /// Ancho de más, respecto al de la barra entera, repartido a los dos lados.
    stretch: f64,
}

/// Canopy desvaneciéndose: se conserva su último fotograma.
#[derive(Debug, Clone)]
struct Closing {
    started_at: Instant,
    output_name: Option<String>,
    alpha: f64,
    grow: f64,
}

struct HeldKey {
    keycode: u32,
    sym: Keysym,
    modifiers: ModifiersState,
    next: Instant,
    every: Duration,
}

pub struct CanopyState {
    is_open: bool,
    closing: Option<Closing>,
    active_output_name: Option<String>,
    pub query: String,
    pub mode: CanopyMode,
    bubbles: Bubbles,
    expand_transition: SmoothTransition,
    height: Spring,
    open_transition: SmoothTransition,
    stretch: Spring,
    pub hovered_button: Option<usize>,
    pub hovered_row: Option<usize>,
    pub hovered_filter: Option<usize>,
    pub hover_armed: bool,
    pub selected_index: usize,
    pub scroll_offset: f64,
    pub active_filter: usize,
    pub active_template: Option<ActionTemplateState>,

    pub apps: Vec<AppEntry>,
    files: CanopyFiles,
    reactive_index: ReactiveCanopyIndex,
    applied_apps_version: u64,
    clips: Vec<HistoryEntry>,
    notes: Vec<CanopyNote>,
    history: History,
    /// Búsqueda anterior que se ha recuperado con la flecha, mientras siga tal cual.
    recalled: Option<(usize, String)>,
    quick_keys: QuickKeys,
    key_edit: Option<KeyEdit>,
    /// Los menús de la app activa y el número de esa lista.
    menu_items: (u64, Vec<MenuItemInfo>),
    /// Se ha pulsado Intro antes de que llegaran los archivos: se elige cuando estén.
    enter_waits: bool,
    pub canopy_cfg: malus_de_common::config::CanopyConfig,
    /// Se abrió directamente en las aplicaciones: `Escape` cierra, en vez de volver al buscador.
    apps_only: bool,
    /// Cuándo se cerró la lista de aplicaciones por un clic fuera.
    apps_clicked_away_at: Option<Instant>,
    loader: CanopyLoader,
    calculator: Calculator,
    notepad: Notepad,
    assistant: Assistant,
    /// Dónde se ha pedido pegar: lo del portapapeles llega un poco después.
    pasting: Option<CanopyMode>,
    /// Tecla que sigue pulsada, y cuándo y cada cuánto se repite.
    held_key: Option<HeldKey>,
    pending_drag: Option<PendingCanopyDrag>,
    last_dock_gap_preview: Option<i32>,
    dock_drag: Option<ActiveDockIconDrag>,
    dock_poof: Option<DockPoofAnimation>,
    drag_buffer: Option<MemoryRenderBuffer>,
    drag_buffer_size: (i32, i32),
    drag_render_signature: u64,

    visual_buffer: Option<MemoryRenderBuffer>,
    visual_buffer_size: (i32, i32),
    mask_pixels: Vec<u8>,
    mask_size: (i32, i32),
    mask_dirty: bool,
    last_render_signature: u64,
    /// Forma del cristal del último fotograma, si lo dibuja la GPU.
    glass_shape: Option<CanopyShape>,
}

impl Default for CanopyState {
    fn default() -> Self {
        Self::new()
    }
}

impl CanopyState {
    pub fn new() -> Self {
        let Settings { config: canopy_cfg, clips, history, quick_keys, notes } = Settings::load();
        let reactive_index = ReactiveCanopyIndex::start_default();
        let (applied_apps_version, apps) = reactive_index.snapshot_apps();
        Self {
            is_open: false,
            closing: None,
            active_output_name: None,
            query: String::new(),
            mode: CanopyMode::Search,
            bubbles: Bubbles::default(),
            expand_transition: SmoothTransition::settled(0.0),
            height: Spring::settled(CAPSULE_H),
            open_transition: SmoothTransition::settled(0.0),
            stretch: Spring::settled(0.0),
            hovered_button: None,
            hovered_row: None,
            hovered_filter: None,
            hover_armed: false,
            selected_index: 0,
            scroll_offset: 0.0,
            active_filter: 0,
            active_template: None,
            apps,
            files: CanopyFiles::new(),
            reactive_index,
            applied_apps_version,
            clips,
            notes,
            history,
            recalled: None,
            quick_keys,
            key_edit: None,
            menu_items: (0, Vec::new()),
            enter_waits: false,
            canopy_cfg,
            apps_only: false,
            apps_clicked_away_at: None,
            loader: CanopyLoader::new(),
            calculator: Calculator::new(),
            notepad: Notepad::default(),
            assistant: Assistant::default(),
            pasting: None,
            held_key: None,
            pending_drag: None,
            last_dock_gap_preview: None,
            dock_drag: None,
            dock_poof: None,
            drag_buffer: None,
            drag_buffer_size: (0, 0),
            drag_render_signature: 0,
            visual_buffer: None,
            visual_buffer_size: (0, 0),
            mask_pixels: Vec::new(),
            mask_size: (0, 0),
            mask_dirty: true,
            last_render_signature: 0,
            glass_shape: None,
        }
    }

    /// Abierto, o todavía desvaneciéndose: hay que seguir dibujando.
    pub fn is_visible(&self) -> bool {
        self.is_open || self.is_closing(Instant::now())
    }

    fn is_closing(&self, now: Instant) -> bool {
        self.closing.as_ref().is_some_and(|c| {
            now.saturating_duration_since(c.started_at) < CLOSE_DURATION + CLOSE_TAIL
        })
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    pub fn is_dragging_app(&self) -> bool {
        self.pending_drag.as_ref().is_some_and(|d| d.active)
    }

    pub fn has_active_drag_or_poof(&self) -> bool {
        self.is_dragging_app() || self.dock_drag.is_some() || self.dock_poof.is_some()
    }

    pub fn has_active_dock_gap_preview(&self) -> bool {
        self.last_dock_gap_preview.is_some()
    }

    pub fn clear_dock_gap_preview(&mut self) -> bool {
        if self.last_dock_gap_preview.is_some() {
            self.last_dock_gap_preview = None;
            true
        } else {
            false
        }
    }

    pub fn set_dock_gap_preview(&mut self, next: Option<i32>) -> bool {
        if self.last_dock_gap_preview != next {
            self.last_dock_gap_preview = next;
            true
        } else {
            false
        }
    }

    pub fn compute_dock_hover_gap(
        &self,
        output_geo: Rectangle<i32, Logical>,
        pointer_loc: Point<f64, Logical>,
        dock_geo: Option<Rectangle<i32, Logical>>,
    ) -> Option<i32> {
        if !self.is_dragging_app() {
            return None;
        }

        if let Some(dgeo) = dock_geo {
            let margin_x = 40.0;
            let margin_y = 32.0;
            let over_dock = pointer_loc.x >= dgeo.loc.x as f64 - margin_x
                && pointer_loc.x <= (dgeo.loc.x + dgeo.size.w) as f64 + margin_x
                && pointer_loc.y >= dgeo.loc.y as f64 - margin_y
                && pointer_loc.y <= (dgeo.loc.y + dgeo.size.h) as f64 + margin_y;
            if over_dock {
                let dock_x = (pointer_loc.x.round() as i32) - dgeo.loc.x;
                return Some(dock_x);
            }
        }

        let bottom_strip_top = (output_geo.loc.y + output_geo.size.h - 110) as f64;
        if pointer_loc.y >= bottom_strip_top {
            let dock_x = dock_geo
                .map(|dgeo| (pointer_loc.x.round() as i32) - dgeo.loc.x)
                .unwrap_or(pointer_loc.x.round() as i32);
            return Some(dock_x);
        }

        None
    }

    pub fn start_dock_icon_drag(&mut self, name: String, icon: String, loc: Point<f64, Logical>) {
        self.dock_poof = None;
        // Si se suelta fuera del Dock hará falta enseguida.
        self.loader.icon(&icon, POOF_ICON_SIZE);
        self.dock_drag = Some(ActiveDockIconDrag {
            name,
            icon,
            current_loc: loc,
        });
    }

    pub fn update_dock_drag_location(&mut self, loc: Point<f64, Logical>) {
        if let Some(ref mut drag) = self.dock_drag {
            drag.current_loc = loc;
        }
    }

    pub fn end_dock_icon_drag(&mut self, poof: bool, fallback_loc: Option<Point<f64, Logical>>) {
        if let Some(drag) = self.dock_drag.take() {
            if poof {
                self.dock_poof = Some(DockPoofAnimation {
                    name: drag.name,
                    icon: drag.icon,
                    loc: fallback_loc.unwrap_or(drag.current_loc),
                    started_at: Instant::now(),
                });
            }
        }
    }

    pub fn active_output_name(&self) -> Option<&str> {
        self.active_output_name.as_deref()
    }

    pub fn should_render_on_output(&self, output_name: &str) -> bool {
        let target = if self.is_open {
            &self.active_output_name
        } else {
            match &self.closing {
                Some(closing) if self.is_closing(Instant::now()) => &closing.output_name,
                _ => return false,
            }
        };
        target.as_deref().is_none_or(|target| target == output_name)
    }

    /// Abre Canopy reiniciando siempre a su estado compacto original:
    /// solo la barra de entrada, sin botones laterales desplegados y sin modo/búsqueda previa.
    pub fn open(&mut self) {
        let now = Instant::now();
        self.is_open = true;
        self.closing = None;
        self.apps_only = false;
        self.apps_clicked_away_at = None;
        self.query.clear();
        self.mode = CanopyMode::Search;
        self.reset_motion();
        self.open_transition = SmoothTransition::new(0.0, 1.0, now, Duration::from_millis(140));
        if !crate::state::is_reduced_motion() {
            self.stretch = Spring::settled(APPEAR_STRETCH);
            self.stretch.retarget(0.0, now, canopy_motion::APPEAR);
        }
        self.hovered_button = None;
        self.hovered_row = None;
        self.hovered_filter = None;
        self.hover_armed = false;
        self.selected_index = 0;
        self.scroll_offset = 0.0;
        self.active_filter = 0;
        self.active_template = None;
        self.pending_drag = None;
        self.last_dock_gap_preview = None;
        self.recalled = None;
        self.key_edit = None;
        self.enter_waits = false;
        // Eran de la app que estaba activa la última vez.
        self.menu_items.1.clear();
        self.request_settings();
        self.calculator.prepare();
        // Volver a intentar los que fallaron y releer los SVG `dev.malus.*`, que cambian al actualizar.
        self.loader
            .mark_stale(|name, icon| matches!(icon, Icon::Missing) || name.starts_with("dev.malus."));
        self.poll_reactive_updates();
        self.mask_dirty = true;
        self.last_render_signature = 0;
    }

    /// Relee la configuración y el portapapeles en segundo plano; mientras, valen los que hay.
    fn request_settings(&mut self) {
        if let Some(settings) = self.loader.request_settings() {
            self.apply_settings(settings);
        }
    }

    fn apply_settings(&mut self, settings: Settings) {
        self.files.scan(&settings.config);
        self.canopy_cfg = settings.config;
        self.clips = settings.clips;
        self.notes = settings.notes;
        self.history = settings.history;
        self.quick_keys = settings.quick_keys;
    }

    /// Lo que hay en los menús de la app activa, que manda la barra.
    pub fn set_menu_items(&mut self, list: u64, items: Vec<MenuItemInfo>) {
        self.menu_items = (list, items);
        self.last_render_signature = 0;
    }

    /// Qué hay que preguntarle al buscador de archivos con lo que se ve ahora.
    fn file_question(&self) -> Option<Question> {
        let query = self.query.trim().to_string();
        let (chip, limit) = match self.mode {
            CanopyMode::Files => (self.active_filter, 40),
            CanopyMode::Search if !query.is_empty() && matches!(self.active_filter, 0 | 2) => (0, MAX_ALONE),
            _ => return None,
        };
        let wanted = self.is_open && self.active_template.is_none();
        (wanted && (self.canopy_cfg.show_files || self.canopy_cfg.show_folders)).then_some(Question { query, chip, limit })
    }

    /// Aplica lo que hayan traído el hilo reactivo `inotify` y el de lecturas, sin bloquear el
    /// compositor.
    pub fn poll_reactive_updates(&mut self) -> bool {
        let mut changed = false;
        if let Some(text) = self.calculator.poll() {
            self.paste(&text);
        }
        self.assistant.poll();
        if let Some(settings) = self.loader.poll() {
            self.apply_settings(settings);
            changed = true;
        }
        let latest_apps_ver = self.reactive_index.apps_version();
        if latest_apps_ver != self.applied_apps_version {
            let (ver, apps) = self.reactive_index.snapshot_apps();
            self.apps = apps;
            self.applied_apps_version = ver;
            self.loader.mark_stale(|_, _| true);
            changed = true;
        }
        self.files.ask(self.file_question());
        changed |= self.files.poll();
        if self.enter_waits && !self.files.pending() {
            self.enter_waits = false;
            self.activate_selected(Instant::now());
        }
        if changed {
            let count = if self.mode == CanopyMode::Applications {
                self.filtered_apps().len()
            } else {
                self.current_rows().len()
            };
            if count == 0 {
                self.selected_index = 0;
            } else if self.selected_index >= count {
                self.selected_index = count - 1;
            }
            self.last_render_signature = 0;
            self.mask_dirty = true;
        }
        changed
    }

    pub fn open_on_output(&mut self, output_name: Option<String>) {
        self.active_output_name = output_name;
        self.open();
    }

    /// Abre la lista de aplicaciones, pasa a ella si Canopy está en otra cosa, o lo cierra si ya se ve.
    pub fn toggle_apps_on_output(&mut self, output_name: Option<String>) {
        let now = Instant::now();
        if self.is_open {
            if self.mode == CanopyMode::Applications {
                self.close();
            } else {
                self.query.clear();
                self.set_mode(CanopyMode::Applications, now);
            }
            return;
        }
        // El clic en el icono del Dock ya la ha cerrado, por caer fuera: que no la vuelva a abrir.
        let clicked_away = self.apps_clicked_away_at.take();
        if clicked_away.is_some_and(|at| now.saturating_duration_since(at) < SAME_CLICK) {
            return;
        }
        self.open_on_output(output_name);
        self.apps_only = true;
        self.set_mode(CanopyMode::Applications, now);
    }

    /// Abre el bloc de cálculo, o lo cierra si ya se ve.
    pub fn toggle_notepad_on_output(&mut self, output_name: Option<String>) {
        if self.is_open && self.mode == CanopyMode::Notepad {
            return self.close();
        }
        if !self.is_open {
            self.open_on_output(output_name);
        }
        self.query.clear();
        self.set_mode(CanopyMode::Notepad, Instant::now());
    }

    /// Reindexa nombres/comentarios localizados de `.desktop` e invalida la caché visual tras cambiar de idioma.
    pub fn reload_for_language_change(&mut self) {
        self.apps = index_applications();
        self.last_render_signature = 0;
        self.mask_dirty = true;
    }

    pub fn close(&mut self) {
        if !self.is_open {
            return;
        }
        let now = Instant::now();
        self.is_open = false;
        self.held_key = None;
        self.pasting = None;
        self.key_edit = None;
        self.enter_waits = false;
        self.files.ask(None);
        self.notepad.hover(None);
        self.assistant.clear();
        self.closing = Some(Closing {
            started_at: now,
            output_name: self.active_output_name.take(),
            alpha: self.open_transition.value_at(now),
            grow: if crate::state::is_reduced_motion() { 0.0 } else { CLOSE_GROW },
        });
        self.query.clear();
        self.mode = CanopyMode::Search;
        self.reset_motion();
        self.hovered_button = None;
        self.hovered_row = None;
        self.hovered_filter = None;
        self.hover_armed = false;
        self.selected_index = 0;
        self.scroll_offset = 0.0;
        self.active_filter = 0;
        self.active_template = None;
        self.pending_drag = None;
        self.last_dock_gap_preview = None;
        self.mask_dirty = true;
        self.last_render_signature = 0;
    }

    /// Barra compacta y quieta.
    fn reset_motion(&mut self) {
        self.bubbles = Bubbles::default();
        self.expand_transition = SmoothTransition::settled(0.0);
        self.height = Spring::settled(CAPSULE_H);
        self.stretch = Spring::settled(0.0);
    }

    fn pose_at(&self, now: Instant) -> Pose {
        Pose {
            bubbles: self.bubbles.pose_at(now),
            expand: self.expand_transition.value_at(now),
            height: self.height.value_at(now),
            stretch: self.stretch.value_at(now),
        }
    }

    /// La misma, con la tarjeta ya en su tamaño: para saber qué hay bajo el cursor.
    fn hit_pose_at(&self, now: Instant) -> Pose {
        let pose = self.pose_at(now);
        Pose {
            expand: pose.expand.max(self.expand_transition.target()),
            height: pose.height.max(self.height.target()),
            stretch: 0.0,
            ..pose
        }
    }

    fn is_animating(&self, now: Instant) -> bool {
        self.bubbles.is_animating(now)
            || self.expand_transition.is_animating(now)
            || self.height.is_animating(now)
            || self.open_transition.is_animating(now)
            || self.stretch.is_animating(now)
    }

    pub fn toggle(&mut self) {
        if self.is_open {
            self.close();
        } else {
            self.open();
        }
    }

    pub fn toggle_on_output(&mut self, output_name: Option<String>) {
        if self.is_open {
            self.close();
        } else {
            self.open_on_output(output_name);
        }
    }

    pub fn is_expanded(&self) -> bool {
        self.mode != CanopyMode::Search
            || !self.query.trim().is_empty()
            || self.active_template.is_some()
    }

    pub fn canvas_logical_rect(
        &self,
        output_geo: Rectangle<i32, Logical>,
    ) -> Rectangle<i32, Logical> {
        let x = output_geo.loc.x + ((output_geo.size.w - CANVAS_LOGICAL_W) / 2).max(0);
        let y = output_geo.loc.y + CANOPY_TOP_MARGIN.min((output_geo.size.h / 5).max(80));
        Rectangle::new((x, y).into(), (CANVAS_LOGICAL_W, CANVAS_LOGICAL_H).into())
    }

    fn capsule_rect_at(&self, pose: &Pose) -> (f64, f64, f64, f64, f64) {
        let extra = CONTENT_W * pose.stretch;
        let w = CONTENT_W - (CONTENT_W - CAPSULE_W) * pose.bubbles.bar + extra;
        let h = pose.height.max(1.0);
        (GUTTER - extra * 0.5, GUTTER, w, h, CARD_RADIUS.min(h * 0.5))
    }

    /// Centro y radio de cada botón.
    fn mode_button_centers_at(&self, pose: &Pose) -> [(f64, f64, f64); 4] {
        let btn_r = MODE_BTN_SIZE * 0.5;
        let start = GUTTER + CAPSULE_W + BUBBLE_START_X;
        std::array::from_fn(|i| {
            let target = GUTTER + CAPSULE_W + MODE_BTN_GAP + btn_r + i as f64 * (MODE_BTN_SIZE + MODE_BTN_GAP);
            let size = BUBBLE_START_SIZE + (1.0 - BUBBLE_START_SIZE) * pose.bubbles.size[i];
            (
                start + (target - start) * pose.bubbles.x[i],
                GUTTER + CAPSULE_H * 0.5,
                (btn_r * size).max(0.0),
            )
        })
    }

    fn sync_transitions(&mut self, now: Instant) {
        let expanded = self.is_expanded();
        let target_expand = if expanded { 1.0 } else { 0.0 };
        self.expand_transition
            .retarget(target_expand, now, Duration::from_millis(260));

        let reduced_motion = crate::state::is_reduced_motion();
        if expanded {
            self.bubbles.set_split(false, now, reduced_motion);
            self.hovered_button = None;
        }

        let target_h = if !expanded {
            CAPSULE_H
        } else if self.mode == CanopyMode::Notepad {
            self.notepad.height()
        } else if self.mode == CanopyMode::Assistant {
            self.assistant.height()
        } else if self.is_only_sum() {
            CAPSULE_H + SUM_FOOTER_H
        } else if self.mode == CanopyMode::Applications {
            let (suggested, all) = self.applications_grid_entries();
            let total_h = apps_total_height(suggested.len(), all.len());
            (RESULTS_TOP + total_h + 18.0).clamp(220.0, APPS_CARD_MAX_H)
        } else {
            let rows = self.current_rows();
            let count = rows.len();
            if count == 0 && self.files.pending() && self.height.target() != CAPSULE_H {
                // Aún no se sabe cuántos hay: que no encoja para volver a crecer.
                self.height.target()
            } else if count == 0 {
                180.0
            } else {
                (112.0 + (count.min(6) as f64) * 56.0 + 16.0).clamp(180.0, 456.0)
            }
        };
        if reduced_motion {
            if self.height.target() != target_h {
                self.height.jump(target_h);
            }
        } else {
            let delay = if self.height.target() == CAPSULE_H { CARD_HEIGHT_DELAY } else { Duration::ZERO };
            self.height.retarget_after(target_h, now, delay, canopy_motion::CARD);
        }
    }

    pub fn update_pointer_motion(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        pointer_loc: Point<f64, Logical>,
    ) {
        if !self.is_open {
            return;
        }
        let now = Instant::now();
        self.sync_transitions(now);

        if let Some(ref mut drag) = self.pending_drag {
            drag.current_loc = pointer_loc;
            let dist = (pointer_loc.x - drag.press_loc.x).hypot(pointer_loc.y - drag.press_loc.y);
            if !drag.active && dist >= 6.0 {
                drag.active = true;
            }
            if drag.active {
                return;
            }
        }

        let canvas = self.canvas_logical_rect(output_geo);
        let lx = pointer_loc.x - canvas.loc.x as f64;
        let ly = pointer_loc.y - canvas.loc.y as f64;

        let pose = self.hit_pose_at(now);
        let (cap_x, cap_y, cap_w, ..) = self.capsule_rect_at(&pose);

        if !self.is_expanded() {
            // En modo compacto, el ancho total ocupado es siempre CONTENT_W (al pasar el cursor se divide sin crecer)
            let right_bound = (cap_x + cap_w).max(GUTTER + CONTENT_W) + 6.0;
            let inside_bar = lx >= cap_x - 6.0
                && lx <= right_bound
                && ly >= cap_y - 8.0
                && ly <= cap_y + CAPSULE_H + 8.0;

            if inside_bar {
                self.hover_armed = true;
                self.bubbles.set_split(true, now, crate::state::is_reduced_motion());
            } else if self.hover_armed || self.bubbles.is_split() {
                self.bubbles.set_split(false, now, crate::state::is_reduced_motion());
                self.hovered_button = None;
            }

            let mut hit_btn = None;
            if self.buttons_ready(&pose) {
                let centers = self.mode_button_centers_at(&pose);
                for (i, (cx, cy, r)) in centers.iter().enumerate() {
                    let dx = lx - *cx;
                    let dy = ly - *cy;
                    if dx * dx + dy * dy <= (r + 3.0) * (r + 3.0) {
                        hit_btn = Some(i);
                        break;
                    }
                }
            }
            self.hovered_button = hit_btn;
            self.hovered_row = None;
            self.hovered_filter = None;
        } else if self.mode == CanopyMode::Notepad {
            self.hovered_button = None;
            self.notepad.hover(Some((lx - cap_x, ly - cap_y)));
        } else if self.mode == CanopyMode::Assistant {
            self.hovered_button = None;
            self.assistant.hover(Some((lx - cap_x, ly - cap_y)));
        } else {
            self.hovered_button = None;
            (self.hovered_filter, self.hovered_row) = self.card_hit(lx, ly, &pose);
            if let Some(idx) = self.hovered_row {
                self.selected_index = idx;
            }
        }
    }

    /// Botones de categoría de la tarjeta que empieza en `(cap_x, cap_y)`: texto, posición y ancho.
    /// La usan el dibujo y el cursor, para que coincidan.
    fn chips_at(&self, cap_x: f64, cap_y: f64) -> Vec<(&'static str, f64, f64, f64)> {
        let mut x = cap_x + 20.0;
        self.mode
            .filter_chips()
            .into_iter()
            .map(|label| {
                let w = (label.chars().count() as f64 * 7.6 + 24.0).max(48.0);
                let chip = (label, x, cap_y + CHIPS_TOP, w);
                x += w + CHIP_GAP;
                chip
            })
            .collect()
    }

    /// Botón de categoría y resultado que hay en un punto de la tarjeta.
    fn card_hit(&self, lx: f64, ly: f64, pose: &Pose) -> (Option<usize>, Option<usize>) {
        let (cap_x, cap_y, cap_w, cap_h, _) = self.capsule_rect_at(pose);
        if self.is_only_sum() {
            return (None, None);
        }
        // La separación se reparte entre los vecinos: al recorrerlos no hay huecos muertos.
        let slack = CHIP_GAP * 0.5;
        let chip = self.chips_at(cap_x, cap_y).into_iter().position(|(_, x, y, w)| {
            (x - slack..x + w + slack).contains(&lx) && (y - slack..y + CHIP_H + slack).contains(&ly)
        });
        if chip.is_some() {
            return (chip, None);
        }

        let top = cap_y + RESULTS_TOP;
        if !(top..=cap_y + cap_h - 12.0).contains(&ly) {
            return (None, None);
        }
        let rel_y = ly - top + self.scroll_offset;
        let (idx, count) = if self.mode == CanopyMode::Applications {
            let (suggested, all) = self.applications_grid_entries();
            let col_w = (cap_w - APPS_GRID_MARGIN_X * 2.0) / APPS_GRID_COLS as f64;
            let rel_x = lx - (cap_x + APPS_GRID_MARGIN_X);
            let Some(hit) = apps_hit_index(rel_x, rel_y, col_w, suggested.len(), all.len()) else {
                return (None, None);
            };
            (hit, suggested.len() + all.len())
        } else {
            if !(cap_x + 14.0..=cap_x + cap_w - 14.0).contains(&lx) {
                return (None, None);
            }
            ((rel_y / 56.0).floor() as usize, self.current_rows().len())
        };
        (None, (idx < count).then_some(idx))
    }

    /// Los botones ya se pueden pulsar: se están separando y han salido de la barra.
    fn buttons_ready(&self, pose: &Pose) -> bool {
        self.bubbles.is_split() && pose.bubbles.bar > 0.5
    }

    /// Procesa un clic izquierdo del ratón.
    /// Devuelve `true` si el clic ocurrió dentro de Canopy (o si Canopy estaba abierto y lo consumió/cerró).
    pub fn handle_pointer_button(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        pointer_loc: Point<f64, Logical>,
        button_code: u32,
    ) -> bool {
        if !self.is_open {
            return false;
        }
        let now = Instant::now();
        self.sync_transitions(now);
        self.pending_drag = None;
        self.last_dock_gap_preview = None;

        let canvas = self.canvas_logical_rect(output_geo);
        let lx = pointer_loc.x - canvas.loc.x as f64;
        let ly = pointer_loc.y - canvas.loc.y as f64;

        let pose = self.hit_pose_at(now);
        let (cap_x, cap_y, cap_w, cap_h, _) = self.capsule_rect_at(&pose);

        if !self.is_expanded() {
            // Comprobar clic en cualquiera de los 4 botones circulares de modo
            if self.buttons_ready(&pose) {
                let centers = self.mode_button_centers_at(&pose);
                for (i, (cx, cy, r)) in centers.iter().enumerate() {
                    let dx = lx - *cx;
                    let dy = ly - *cy;
                    if dx * dx + dy * dy <= (r + 3.0) * (r + 3.0) {
                        if button_code == 0x110 {
                            if let Some(target_mode) = CanopyMode::from_button_index(i) {
                                self.set_mode(target_mode, now);
                            }
                        }
                        return true;
                    }
                }
            }

            let inside_capsule =
                lx >= cap_x && lx <= cap_x + cap_w && ly >= cap_y && ly <= cap_y + cap_h;
            if inside_capsule {
                return true;
            }

            // Clic fuera de Canopy -> cerrar
            self.close();
            return false;
        }

        // Modo expandido: comprobar si el clic cayó dentro de la tarjeta squircle
        let inside_card = lx >= cap_x && lx <= cap_x + cap_w && ly >= cap_y && ly <= cap_y + cap_h;
        if !inside_card {
            let listed = self.mode == CanopyMode::Applications && button_code == 0x110;
            self.apps_clicked_away_at = listed.then_some(now);
            self.close();
            return false;
        }

        if button_code != 0x110 {
            return true;
        }

        if self.mode == CanopyMode::Notepad {
            let task = self.notepad.click(lx - cap_x, ly - cap_y, &self.calculator);
            self.run_task(task);
            self.sync_transitions(now);
            return true;
        }
        if self.mode == CanopyMode::Assistant {
            match self.assistant.click(lx - cap_x, ly - cap_y) {
                Click::None => {}
                Click::Copy(text) => copy_to_clipboard(&text),
                Click::Open(page) => {
                    open_with_default(page.as_ref());
                    self.close();
                }
            }
            return true;
        }

        // Comprobar clic en el botón de modo activo / retorno en la esquina superior derecha de la tarjeta
        let mode_badge_x = cap_x + cap_w - 52.0;
        let mode_badge_y = cap_y + 11.0;
        if lx >= mode_badge_x
            && lx <= mode_badge_x + 38.0
            && ly >= mode_badge_y
            && ly <= mode_badge_y + 34.0
        {
            self.reset_to_compact_search(now);
            return true;
        }

        // Al escribir cambia lo que hay bajo el cursor sin que se mueva: se mira otra vez.
        (self.hovered_filter, self.hovered_row) = self.card_hit(lx, ly, &pose);

        // Comprobar clic en chips de filtro
        if let Some(filter_idx) = self.hovered_filter {
            self.active_filter = filter_idx;
            self.selected_index = 0;
            self.scroll_offset = 0.0;
            return true;
        }

        let on_keys = self.hovered_row.filter(|_| lx >= cap_x + cap_w - 26.0 - self.keys_pill_width());
        self.key_edit = None;
        if let Some(idx) = on_keys {
            self.selected_index = idx;
            if self.edit_quick_keys() {
                return true;
            }
        }

        // Comprobar presión en un elemento de la cuadrícula de aplicaciones o fila de resultados
        if let Some(idx) = self.hovered_row {
            self.selected_index = idx;
            if self.mode == CanopyMode::Applications {
                let (_, apps) = self.applications_flat_entries();
                if let Some(app) = apps.get(idx) {
                    let drag_app = CanopyDragApp::from_desktop_entry(
                        &app.name,
                        &app.icon,
                        &app.exec,
                        &app.desktop_file,
                    );
                    self.pending_drag = Some(PendingCanopyDrag {
                        app: drag_app,
                        row_or_cell_index: idx,
                        press_loc: pointer_loc,
                        current_loc: pointer_loc,
                        active: false,
                    });
                    return true;
                }
            } else {
                let rows = self.current_rows();
                if let Some(row) = rows.get(idx) {
                    if let ResultExecuteAction::LaunchDesktopApp {
                        ref desktop_file,
                        ref exec,
                    } = row.action
                    {
                        let icon = match row.icon_kind {
                            RowIconKind::App(ref icon_name) => icon_name.as_str(),
                            _ => "application-x-executable",
                        };
                        let drag_app = CanopyDragApp::from_desktop_entry(
                            &row.title,
                            icon,
                            exec,
                            desktop_file,
                        );
                        self.pending_drag = Some(PendingCanopyDrag {
                            app: drag_app,
                            row_or_cell_index: idx,
                            press_loc: pointer_loc,
                            current_loc: pointer_loc,
                            active: false,
                        });
                        return true;
                    }
                }
            }
            self.activate_selected(now);
            return true;
        }

        true
    }

    /// Procesa la liberación del botón izquierdo cuando hay un clic o arrastre de aplicación pendiente en Canopy.
    pub fn handle_pointer_button_release(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        pointer_loc: Point<f64, Logical>,
        button_code: u32,
        dock_geo: Option<Rectangle<i32, Logical>>,
    ) -> Option<CanopyPointerReleaseOutcome> {
        if !self.is_open || button_code != 0x110 {
            self.pending_drag = None;
            self.last_dock_gap_preview = None;
            return None;
        }
        let pending = self.pending_drag.take()?;
        self.last_dock_gap_preview = None;
        if !pending.active {
            self.selected_index = pending.row_or_cell_index;
            self.activate_selected(Instant::now());
            return Some(CanopyPointerReleaseOutcome::Consumed);
        }

        if let Some(dgeo) = dock_geo {
            let margin_x = 40.0;
            let margin_y = 32.0;
            let over_dock = pointer_loc.x >= dgeo.loc.x as f64 - margin_x
                && pointer_loc.x <= (dgeo.loc.x + dgeo.size.w) as f64 + margin_x
                && pointer_loc.y >= dgeo.loc.y as f64 - margin_y
                && pointer_loc.y <= (dgeo.loc.y + dgeo.size.h) as f64 + margin_y;
            if over_dock {
                let dock_x = (pointer_loc.x.round() as i32) - dgeo.loc.x;
                self.close();
                return Some(CanopyPointerReleaseOutcome::PinToDock {
                    app: pending.app,
                    insert_at_dock_x: Some(dock_x),
                });
            }
        }

        let bottom_strip_top = (output_geo.loc.y + output_geo.size.h - 110) as f64;
        if pointer_loc.y >= bottom_strip_top {
            let insert_at_dock_x = dock_geo.map(|dgeo| (pointer_loc.x.round() as i32) - dgeo.loc.x);
            self.close();
            return Some(CanopyPointerReleaseOutcome::PinToDock {
                app: pending.app,
                insert_at_dock_x,
            });
        }

        let now = Instant::now();
        let canvas = self.canvas_logical_rect(output_geo);
        let lx = pointer_loc.x - canvas.loc.x as f64;
        let ly = pointer_loc.y - canvas.loc.y as f64;
        let pose = self.hit_pose_at(now);
        let (cap_x, cap_y, cap_w, cap_h, _) = self.capsule_rect_at(&pose);
        let inside_card = lx >= cap_x && lx <= cap_x + cap_w && ly >= cap_y && ly <= cap_y + cap_h;
        if !inside_card {
            self.close();
            return Some(CanopyPointerReleaseOutcome::CreateDesktopShortcut {
                app: pending.app,
                drop_loc: pointer_loc,
            });
        }

        Some(CanopyPointerReleaseOutcome::Consumed)
    }

    pub fn handle_scroll(&mut self, vertical_delta: f64) -> bool {
        if !self.is_open || !self.is_expanded() {
            return false;
        }
        if self.mode == CanopyMode::Notepad {
            self.notepad.scroll_by(vertical_delta * 28.0);
            return true;
        }
        if self.mode == CanopyMode::Assistant {
            self.assistant.scroll_by(vertical_delta * 28.0);
            return true;
        }
        let max_scroll = if self.mode == CanopyMode::Applications {
            let (suggested, all) = self.applications_grid_entries();
            let total_h = apps_total_height(suggested.len(), all.len());
            let visible_h = (self.height.target() - RESULTS_TOP - 12.0).max(120.0);
            (total_h - visible_h).max(0.0)
        } else {
            let rows = self.current_rows().len();
            ((rows as f64) * 56.0 - 320.0).max(0.0)
        };
        self.scroll_offset = (self.scroll_offset + vertical_delta * 28.0).clamp(0.0, max_scroll);
        true
    }

    pub fn set_mode(&mut self, mode: CanopyMode, now: Instant) {
        if mode != CanopyMode::Assistant {
            self.assistant.clear();
        }
        self.mode = mode;
        self.active_filter = 0;
        self.selected_index = 0;
        self.scroll_offset = 0.0;
        self.hovered_button = None;
        self.active_template = None;
        if mode == CanopyMode::Clipboard {
            self.request_settings();
        } else if matches!(mode, CanopyMode::Files | CanopyMode::Applications) {
            self.poll_reactive_updates();
        }
        self.sync_transitions(now);
    }

    pub fn reset_to_compact_search(&mut self, now: Instant) {
        self.assistant.clear();
        self.apps_only = false;
        self.query.clear();
        self.mode = CanopyMode::Search;
        self.active_filter = 0;
        self.selected_index = 0;
        self.scroll_offset = 0.0;
        self.active_template = None;
        self.hovered_row = None;
        self.hovered_filter = None;
        self.sync_transitions(now);
    }

    pub fn handle_key_press(&mut self, sym: Keysym, modifiers: ModifiersState) -> bool {
        if !self.is_open {
            return false;
        }
        let now = Instant::now();
        let raw = sym.raw();
        self.enter_waits &= matches!(raw, keysyms::KEY_Return | keysyms::KEY_KP_Enter);

        if self.key_edit.is_some() && self.type_quick_keys(sym, modifiers) {
            return true;
        }

        // Escape progresivo: si hay plantilla, modo o texto activo, vuelve a la cápsula compacta; si ya está compacta, cierra Canopy
        if raw == keysyms::KEY_Escape {
            // Antes de irse, dejar de esperar la respuesta.
            if self.assistant.stop() {
                self.sync_transitions(now);
            } else if self.active_template.is_some() {
                self.active_template = None;
                self.sync_transitions(now);
            } else if self.apps_only && self.mode == CanopyMode::Applications {
                if self.query.is_empty() {
                    self.close();
                } else {
                    self.query.clear();
                    self.set_mode(CanopyMode::Applications, now);
                }
            } else if self.is_expanded() {
                self.reset_to_compact_search(now);
            } else {
                self.close();
            }
            return true;
        }

        // Atajos rápidos de modo: Super+1..4 o Ctrl+1..4
        if modifiers.logo || modifiers.ctrl {
            match raw {
                keysyms::KEY_1 => {
                    if self.mode == CanopyMode::Applications {
                        self.reset_to_compact_search(now);
                    } else {
                        self.set_mode(CanopyMode::Applications, now);
                    }
                    return true;
                }
                keysyms::KEY_2 => {
                    if self.mode == CanopyMode::Files {
                        self.reset_to_compact_search(now);
                    } else {
                        self.set_mode(CanopyMode::Files, now);
                    }
                    return true;
                }
                keysyms::KEY_3 => {
                    if self.mode == CanopyMode::Actions {
                        self.reset_to_compact_search(now);
                    } else {
                        self.set_mode(CanopyMode::Actions, now);
                    }
                    return true;
                }
                keysyms::KEY_5 => {
                    if self.mode == CanopyMode::Notepad {
                        self.reset_to_compact_search(now);
                    } else {
                        self.set_mode(CanopyMode::Notepad, now);
                    }
                    return true;
                }
                // Preguntar sin buscarlo en la lista.
                keysyms::KEY_Return | keysyms::KEY_KP_Enter if self.mode == CanopyMode::Search && self.can_ask() => {
                    self.ask_assistant(now);
                    return true;
                }
                keysyms::KEY_c | keysyms::KEY_C if self.mode == CanopyMode::Assistant => {
                    self.copy_answer();
                    return true;
                }
                keysyms::KEY_k | keysyms::KEY_K => {
                    self.edit_quick_keys();
                    return true;
                }
                keysyms::KEY_v | keysyms::KEY_V => {
                    self.run_task(Task::Paste);
                    return true;
                }
                keysyms::KEY_4 => {
                    if self.mode == CanopyMode::Clipboard {
                        self.reset_to_compact_search(now);
                    } else {
                        self.set_mode(CanopyMode::Clipboard, now);
                    }
                    return true;
                }
                _ => {}
            }
        }

        if self.mode == CanopyMode::Notepad {
            let written = keysym_to_char(sym).filter(|_| !modifiers.ctrl && !modifiers.alt && !modifiers.logo);
            if let Some(ch) = written {
                self.notepad.insert(ch.encode_utf8(&mut [0; 4]));
            } else {
                let task = self.notepad.key(raw, modifiers, &self.calculator);
                self.run_task(task);
            }
            self.sync_transitions(now);
            return true;
        }

        if self.mode == CanopyMode::Assistant {
            match raw {
                keysyms::KEY_Return | keysyms::KEY_KP_Enter => {
                    if !self.assistant.is_running() {
                        self.ask_assistant(now);
                    }
                    return true;
                }
                keysyms::KEY_c | keysyms::KEY_C if modifiers.ctrl => {
                    self.copy_answer();
                    return true;
                }
                keysyms::KEY_Up => self.assistant.scroll_by(-28.0),
                keysyms::KEY_Down => self.assistant.scroll_by(28.0),
                keysyms::KEY_Page_Up => self.assistant.page(-1.0),
                keysyms::KEY_Page_Down => self.assistant.page(1.0),
                // Con el campo vacío no se sale: se perdería la conversación por un toque de más.
                keysyms::KEY_BackSpace if self.query.is_empty() => {}
                keysyms::KEY_Tab | keysyms::KEY_ISO_Left_Tab => {}
                _ => return self.type_text(sym, modifiers, now),
            }
            return true;
        }

        // Enter / Return -> activar elemento o ejecutar plantilla inline
        if raw == keysyms::KEY_Return || raw == keysyms::KEY_KP_Enter {
            // Nadie ha elegido buscar en internet: es lo único que hay mientras llegan los archivos.
            let early = self.files.pending()
                && self.selected_index == 0
                && self.current_rows().first().is_none_or(|row| matches!(row.icon_kind, RowIconKind::Web | RowIconKind::Assistant));
            if early && self.active_template.is_none() && !self.enter_waits {
                self.enter_waits = true;
            } else {
                self.enter_waits = false;
                self.activate_selected(now);
            }
            return true;
        }

        // Tab -> cambiar de campo en plantilla inline o aceptar autocompletado
        if raw == keysyms::KEY_Tab || raw == keysyms::KEY_ISO_Left_Tab {
            if let Some(ref mut tpl) = self.active_template {
                tpl.active_field = (tpl.active_field + 1) % 2;
                return true;
            }
            // Una cuenta sigue en el bloc.
            if self.sum().is_some() {
                self.notepad.append(self.query.trim());
                self.query.clear();
                self.set_mode(CanopyMode::Notepad, now);
                return true;
            }
            if let Some(completion) = self.inline_autocomplete() {
                self.query.push_str(&completion);
                self.selected_index = 0;
                self.sync_transitions(now);
                return true;
            }
            let chips_len = self.mode.filter_chips().len();
            if self.is_expanded() && chips_len > 1 {
                self.active_filter = (self.active_filter + 1) % chips_len;
                self.selected_index = 0;
                self.scroll_offset = 0.0;
            }
            return true;
        }

        // Backspace -> borrar carácter o salir de plantilla/modo si está vacío
        if raw == keysyms::KEY_BackSpace {
            if let Some(ref mut tpl) = self.active_template {
                let target = if tpl.active_field == 0 {
                    &mut tpl.field1_value
                } else {
                    &mut tpl.field2_value
                };
                if !target.is_empty() {
                    target.pop();
                } else {
                    self.active_template = None;
                }
                self.sync_transitions(now);
                return true;
            }
            if !self.query.is_empty() {
                self.query.pop();
                self.selected_index = 0;
                self.scroll_offset = 0.0;
                self.sync_transitions(now);
            } else if self.mode == CanopyMode::Applications && self.active_filter > 0 {
                self.active_filter = 0;
                self.selected_index = 0;
                self.scroll_offset = 0.0;
                self.sync_transitions(now);
            } else if self.mode != CanopyMode::Search {
                self.reset_to_compact_search(now);
            }
            return true;
        }

        // Navegación con flechas
        if raw == keysyms::KEY_Down {
            self.move_selection(1);
            return true;
        }
        if raw == keysyms::KEY_Up {
            if !self.recall_search(now) {
                self.move_selection(-1);
            }
            return true;
        }
        if raw == keysyms::KEY_Right {
            if self.mode == CanopyMode::Applications {
                self.move_selection(1);
                return true;
            }
            if let Some(completion) = self.inline_autocomplete() {
                self.query.push_str(&completion);
                self.selected_index = 0;
                self.sync_transitions(now);
                return true;
            }
        }
        if raw == keysyms::KEY_Left && self.mode == CanopyMode::Applications {
            self.move_selection(-1);
            return true;
        }

        self.type_text(sym, modifiers, now)
    }

    /// Entrada de texto Unicode desde Keysym, y el borrado mientras se le escribe al asistente.
    fn type_text(&mut self, sym: Keysym, modifiers: ModifiersState, now: Instant) -> bool {
        if sym.raw() == keysyms::KEY_BackSpace {
            self.query.pop();
            return true;
        }
        if !modifiers.ctrl && !modifiers.alt && !modifiers.logo {
            if let Some(ch) = keysym_to_char(sym) {
                if let Some(ref mut tpl) = self.active_template {
                    if tpl.active_field == 0 {
                        tpl.field1_value.push(ch);
                    } else {
                        tpl.field2_value.push(ch);
                    }
                } else {
                    self.query.push(ch);
                    self.selected_index = 0;
                    self.scroll_offset = 0.0;
                }
                self.sync_transitions(now);
                return true;
            }
        }

        true
    }

    /// Si lo que se ha escrito se le puede preguntar al asistente.
    fn can_ask(&self) -> bool {
        self.canopy_cfg.ask_assistant && self.active_template.is_none() && self.query.trim().chars().count() > 1
    }

    /// Le pregunta lo escrito: aquí, o en el navegador si el servicio elegido es de los de allí.
    fn ask_assistant(&mut self, now: Instant) {
        let question = std::mem::take(&mut self.query);
        let service = self.canopy_cfg.assistant;
        if let Some(url) = service.web_url(question.trim()) {
            open_with_default(url.as_ref());
            return self.close();
        }
        if self.mode != CanopyMode::Assistant {
            self.set_mode(CanopyMode::Assistant, now);
        }
        self.assistant.ask(service, self.canopy_cfg.model_for(service), &question);
        self.sync_transitions(now);
    }

    fn copy_answer(&mut self) {
        if let Some(answer) = self.assistant.copy() {
            copy_to_clipboard(&answer);
        }
    }

    /// La tecla sigue pulsada: se repite hasta [`Self::release_key`], como en cualquier ventana. `rate`
    /// son repeticiones por segundo.
    pub fn hold_key(&mut self, keycode: u32, sym: Keysym, modifiers: ModifiersState, delay: Duration, rate: u32) {
        let repeats = matches!(
            sym.raw(),
            keysyms::KEY_BackSpace | keysyms::KEY_Delete | keysyms::KEY_Up | keysyms::KEY_Down | keysyms::KEY_Left
                | keysyms::KEY_Right
        ) || keysym_to_char(sym).is_some() && !modifiers.ctrl && !modifiers.alt && !modifiers.logo;
        self.held_key = (self.is_open && repeats && rate > 0).then(|| HeldKey {
            keycode,
            sym,
            modifiers,
            next: Instant::now() + delay,
            every: Duration::from_secs(1) / rate,
        });
    }

    pub fn release_key(&mut self, keycode: u32) {
        if self.held_key.as_ref().is_some_and(|held| held.keycode == keycode) {
            self.held_key = None;
        }
    }

    fn repeat_key(&mut self, now: Instant) {
        let Some(held) = self.held_key.as_mut().filter(|held| now >= held.next) else { return };
        // Desde ahora: tras un parón no llegan todas juntas.
        held.next = now + held.every;
        let (sym, modifiers) = (held.sym, held.modifiers);
        self.handle_key_press(sym, modifiers);
    }

    fn run_task(&mut self, task: Task) {
        match task {
            Task::None => {}
            Task::Copy(text) => copy_to_clipboard(&text),
            Task::Paste => {
                self.pasting = Some(self.mode);
                self.calculator.paste();
            }
        }
    }

    fn paste(&mut self, text: &str) {
        if self.pasting.take() != Some(self.mode) {
            return;
        }
        if self.mode == CanopyMode::Notepad {
            self.notepad.insert(text);
        } else {
            // Una pregunta puede llevar pegado un párrafo entero.
            let most = if self.canopy_cfg.ask_assistant { malus_de_common::assistant::MAX_QUESTION } else { 200 };
            let words = text.split(|ch: char| ch.is_whitespace() || ch.is_control()).filter(|word| !word.is_empty());
            let line: String = words.collect::<Vec<_>>().join(" ").chars().take(most).collect();
            let field = match self.active_template.as_mut() {
                Some(tpl) if tpl.active_field == 0 => &mut tpl.field1_value,
                Some(tpl) => &mut tpl.field2_value,
                None => &mut self.query,
            };
            field.push_str(&line);
            self.selected_index = 0;
            self.scroll_offset = 0.0;
        }
        self.sync_transitions(Instant::now());
    }

    /// La respuesta a la cuenta que se ha escrito en la búsqueda.
    fn sum(&self) -> Option<malus_de_common::calc::Answer> {
        let asked = self.mode == CanopyMode::Search
            && self.active_template.is_none()
            && self.canopy_cfg.show_calculations;
        asked.then(|| self.calculator.answer(self.query.trim())).flatten()
    }

    /// Solo hay una cuenta, o el principio de una: no hacen falta ni categorías ni lista.
    fn is_only_sum(&self) -> bool {
        self.mode == CanopyMode::Search
            && self.active_template.is_none()
            && self.canopy_cfg.show_calculations
            && (self.sum().is_some() || malus_de_common::calc::looks_like_one(&self.query))
            && self.current_rows().iter().all(|row| matches!(row.icon_kind, RowIconKind::Calculator))
    }

    /// Con la barra vacía, trae la última búsqueda; y desde ella, las anteriores.
    fn recall_search(&mut self, now: Instant) -> bool {
        if self.mode != CanopyMode::Search || self.active_template.is_some() || self.selected_index > 0 {
            return false;
        }
        let next = match &self.recalled {
            _ if self.query.is_empty() => 0,
            Some((at, search)) if *search == self.query => at + 1,
            _ => return false,
        };
        if let Some(search) = self.history.searches.get(next) {
            self.query.clone_from(search);
            self.recalled = Some((next, search.clone()));
            self.scroll_offset = 0.0;
            self.sync_transitions(now);
        }
        true
    }

    /// Empieza a cambiar las teclas rápidas del resultado elegido, si puede tenerlas.
    fn edit_quick_keys(&mut self) -> bool {
        if self.mode == CanopyMode::Applications || self.active_template.is_some() {
            return false;
        }
        let row = self.current_rows().into_iter().nth(self.selected_index);
        let Some((target, title)) = row.and_then(|row| Some((row.target?, row.title))) else { return false };
        let keys = self.quick_keys.of(&target).unwrap_or_default().to_string();
        self.key_edit = Some(KeyEdit { target, title, keys });
        self.last_render_signature = 0;
        true
    }

    /// Una tecla mientras se escriben las teclas rápidas. `false` si es para otra cosa, que lo cancela.
    fn type_quick_keys(&mut self, sym: Keysym, modifiers: ModifiersState) -> bool {
        self.last_render_signature = 0;
        let Some(edit) = self.key_edit.as_mut() else { return false };
        match sym.raw() {
            keysyms::KEY_Escape => self.key_edit = None,
            keysyms::KEY_Return | keysyms::KEY_KP_Enter => {
                if let Some(KeyEdit { target, title, keys }) = self.key_edit.take() {
                    self.quick_keys.set(&target, &title, &keys);
                    self.loader.set_quick_keys(target, title, keys);
                }
            }
            keysyms::KEY_BackSpace => {
                edit.keys.pop();
            }
            keysyms::KEY_Up | keysyms::KEY_Down | keysyms::KEY_Tab | keysyms::KEY_ISO_Left_Tab => {
                self.key_edit = None;
                return false;
            }
            _ if modifiers.ctrl || modifiers.alt || modifiers.logo => {
                self.key_edit = None;
                return false;
            }
            _ => {
                if let Some(c) = keysym_to_char(sym).and_then(QuickKeys::accept) {
                    if edit.keys.chars().count() < QuickKeys::MAX_LEN {
                        edit.keys.push(c);
                    }
                }
            }
        }
        true
    }

    /// Lo que se lee en el resultado elegido, si puede tener teclas rápidas. Con el cursor, si se escriben.
    fn keys_pill_text(&self, row: &CanopyRowItem) -> Option<(String, bool)> {
        let target = row.target.as_ref()?;
        if let Some(edit) = self.key_edit.as_ref().filter(|edit| edit.target == *target) {
            return Some((edit.keys.to_uppercase(), true));
        }
        let keys = self.quick_keys.of(target).map(str::to_uppercase);
        Some((keys.unwrap_or_else(|| t("compositor.canopy.add_quick_keys").to_string()), false))
    }

    /// Ancho de la zona de las teclas en el resultado elegido, a ojo: solo es para acertar con el cursor.
    fn keys_pill_width(&self) -> f64 {
        let row = self.current_rows().into_iter().nth(self.hovered_row.unwrap_or(self.selected_index));
        let text = row.and_then(|row| self.keys_pill_text(&row));
        text.map_or(0.0, |(text, _)| (text.chars().count() as f64 * 6.6 + 18.0).max(40.0))
    }

    fn move_selection(&mut self, delta: isize) {
        if self.mode == CanopyMode::Applications {
            let (suggested_len, apps) = self.applications_flat_entries();
            let count = apps.len();
            if count == 0 {
                self.selected_index = 0;
                return;
            }
            let next = (self.selected_index as isize + delta).clamp(0, count as isize - 1) as usize;
            self.selected_index = next;
            let row_top = apps_entry_top(next, suggested_len);
            let visible_h = (self.height.target() - RESULTS_TOP - 12.0).max(120.0);
            if row_top < self.scroll_offset {
                self.scroll_offset = row_top;
            } else if row_top + APPS_CELL_H > self.scroll_offset + visible_h {
                self.scroll_offset = (row_top + APPS_CELL_H - visible_h).max(0.0);
            }
        } else {
            let count = self.current_rows().len();
            if count == 0 {
                self.selected_index = 0;
                return;
            }
            let next = (self.selected_index as isize + delta).clamp(0, count as isize - 1) as usize;
            self.selected_index = next;
            let row_top = next as f64 * 56.0;
            if row_top < self.scroll_offset {
                self.scroll_offset = row_top;
            } else if row_top + 56.0 > self.scroll_offset + 310.0 {
                self.scroll_offset = (row_top + 56.0 - 310.0).max(0.0);
            }
        }
    }

    fn activate_selected(&mut self, now: Instant) {
        if let Some(tpl) = self.active_template.clone() {
            execute_template_action(&tpl);
            self.close();
            return;
        }

        if self.mode == CanopyMode::Applications {
            let (_, apps) = self.applications_flat_entries();
            if let Some(app) = apps.get(self.selected_index) {
                launch_desktop_app(&app.desktop_file, &app.exec);
                self.close();
            }
            return;
        }

        let rows = self.current_rows();
        let Some(row) = rows.get(self.selected_index).cloned() else {
            return;
        };

        if self.mode == CanopyMode::Search {
            // Por las teclas rápidas ya se llega: no es una búsqueda que recordar.
            let by_keys = self.quick_keys.find(&self.query).is_some_and(|known| Some(&known.target) == row.target.as_ref());
            if !by_keys {
                self.history.remember(&self.query, row.target.as_deref());
                self.loader.remember(self.query.clone(), row.target.clone());
            }
        }

        match row.action {
            ResultExecuteAction::RestoreClip(id) => {
                std::thread::spawn(move || {
                    if let Err(err) = malus_de_common::clipboard::send(&ClipboardCommand::Restore { id }) {
                        warn!("⚠️ [Canopy] El portapapeles no responde: {err}");
                    }
                });
                self.close();
            }
            ResultExecuteAction::OpenUrl(url) => {
                open_with_default(url.as_ref());
                self.close();
            }
            ResultExecuteAction::RunMenuItem { list, index } => {
                // Por el socket: el compositor se lo pasa a la barra, que es quien tiene los menús.
                std::thread::spawn(move || {
                    let message = malus_de_common::ipc::IpcMessage::RunMenuItem { list, index };
                    if let Err(err) = malus_de_common::ipc::IpcClient::send_command(message) {
                        warn!("⚠️ [Canopy] No se pudo activar el elemento de menú: {err}");
                    }
                });
                self.close();
            }
            ResultExecuteAction::LaunchDesktopApp { desktop_file, exec } => {
                launch_desktop_app(&desktop_file, &exec);
                self.close();
            }
            ResultExecuteAction::OpenFile(path) => {
                open_with_default(path.as_os_str());
                self.close();
            }
            ResultExecuteAction::OpenNote(id) => {
                let mut cmd = Command::new("malus-de-notes");
                cmd.arg("--open").arg(&id);
                malus_de_common::config::apply_isolated_environment(&mut cmd);
                if let Err(err) = cmd.spawn() {
                    warn!("⚠️ [Canopy] No se pudo abrir la nota {id}: {err}");
                }
                self.close();
            }
            ResultExecuteAction::RunCommand(cmd) => {
                spawn_shell_command(&cmd);
                self.close();
            }
            ResultExecuteAction::OpenTemplate {
                action_id,
                label_prefix,
                field1_placeholder,
                default_field2,
                label_mid,
                field2_placeholder,
            } => {
                self.active_template = Some(ActionTemplateState {
                    action_id,
                    label_prefix,
                    field1_placeholder,
                    field1_value: String::new(),
                    label_mid,
                    field2_placeholder,
                    field2_value: default_field2.to_string(),
                    active_field: 0,
                });
                self.query.clear();
                self.sync_transitions(now);
            }
            // Todavía no hay respuesta que copiar.
            ResultExecuteAction::CopyText(text) if text.is_empty() => {}
            ResultExecuteAction::CopyText(text) => {
                copy_to_clipboard(&text);
                self.close();
            }
            ResultExecuteAction::Ask => self.ask_assistant(now),
            ResultExecuteAction::OpenNotepad => {
                self.query.clear();
                self.set_mode(CanopyMode::Notepad, now);
            }
            ResultExecuteAction::ToggleTheme => {
                toggle_desktop_theme();
                self.close();
            }
            ResultExecuteAction::SystemLogout => {
                malus_de_common::crash::mark_clean_session_exit();
                spawn_shell_command("malus-de-ctl logout");
                self.close();
            }
            ResultExecuteAction::SystemReboot => {
                malus_de_common::crash::mark_clean_session_exit();
                std::thread::spawn(|| {
                    let reopen = malus_de_common::session_restore::load_reopen_windows_pref();
                    if malus_de_common::ipc::IpcClient::prepare_session_exit(reopen).is_err()
                        && !reopen
                    {
                        malus_de_common::session_restore::clear_session_state();
                    }
                    let _ = std::process::Command::new("systemctl").arg("reboot").spawn();
                });
                self.close();
            }
            ResultExecuteAction::SystemPowerOff => {
                malus_de_common::crash::mark_clean_session_exit();
                std::thread::spawn(|| {
                    let reopen = malus_de_common::session_restore::load_reopen_windows_pref();
                    if malus_de_common::ipc::IpcClient::prepare_session_exit(reopen).is_err()
                        && !reopen
                    {
                        malus_de_common::session_restore::clear_session_state();
                    }
                    let _ = std::process::Command::new("systemctl")
                        .arg("poweroff")
                        .spawn();
                });
                self.close();
            }
        }
    }

    pub fn inline_autocomplete(&self) -> Option<String> {
        if self.mode != CanopyMode::Search || self.active_template.is_some() {
            return None;
        }
        // Lo que falta del primer resultado: es el que se abre con Intro.
        let written = self.query.to_lowercase();
        let length = self.query.chars().count();
        let row = self.current_rows().into_iter().next()?;
        let completes = length >= 2 && !matches!(row.icon_kind, RowIconKind::Web | RowIconKind::Assistant | RowIconKind::Calculator);
        let rest: String = row.title.chars().skip(length).collect();
        (completes && !rest.is_empty() && row.title.to_lowercase().starts_with(&written)).then_some(rest)
    }

    pub fn filtered_apps(&self) -> Vec<AppEntry> {
        let query = fold(self.query.trim());
        self.apps_like(&query)
            .into_iter()
            .filter(|app| match self.active_filter {
                1 => ["Office", "Utility", "TextEditor"].iter().any(|kind| app.categories.contains(kind)),
                2 => {
                    app.categories.contains("Development")
                        || app.categories.contains("IDE")
                        || app.name.to_lowercase().contains("code")
                        || app.name.to_lowercase().contains("terminal")
                }
                3 => ["AudioVideo", "Graphics", "Video"].iter().any(|kind| app.categories.contains(kind)),
                4 => app.categories.contains("System") || app.categories.contains("Settings"),
                _ => true,
            })
            .cloned()
            .collect()
    }

    /// Devuelve `(sugeridas, todas)` para la cuadrícula de Aplicaciones estilo Spotlight:
    /// sin búsqueda ni filtro activo, la fila superior destaca hasta 7 apps frecuentes/nativas
    /// separadas por una línea fina del listado alfabético completo.
    fn applications_grid_entries(&self) -> (Vec<AppEntry>, Vec<AppEntry>) {
        let all = self.filtered_apps();
        if !self.query.is_empty() || self.active_filter != 0 || all.len() <= APPS_GRID_COLS {
            return (Vec::new(), all);
        }
        const PREFERRED: [&str; 8] = [
            "dev.malus.settings",
            "dev.malus.notes",
            "dev.malus.branches",
            "dev.malus.terminal",
            "dev.malus.preview",
            "dev.malus.store",
            "dev.malus.clipboard",
            "dev.malus.passwords",
        ];
        let mut suggested = Vec::with_capacity(APPS_GRID_COLS);
        for pref in PREFERRED {
            if suggested.len() >= APPS_GRID_COLS {
                break;
            }
            if let Some(app) = all.iter().find(|a| {
                a.icon.eq_ignore_ascii_case(pref)
                    || a.desktop_file.to_ascii_lowercase().contains(pref)
            }) {
                if !suggested.iter().any(|s: &AppEntry| s.desktop_file == app.desktop_file) {
                    suggested.push(app.clone());
                }
            }
        }
        for app in &all {
            if suggested.len() >= APPS_GRID_COLS {
                break;
            }
            if !suggested.iter().any(|s| s.desktop_file == app.desktop_file) {
                suggested.push(app.clone());
            }
        }
        (suggested, all)
    }

    fn applications_flat_entries(&self) -> (usize, Vec<AppEntry>) {
        let (suggested, all) = self.applications_grid_entries();
        let suggested_len = suggested.len();
        let mut flat = Vec::with_capacity(suggested_len + all.len());
        flat.extend(suggested);
        flat.extend(all);
        (suggested_len, flat)
    }

    /// Las apps que se parecen a lo buscado, de la que más a la que menos. Sin nada escrito, todas.
    fn apps_like(&self, query: &str) -> Vec<&AppEntry> {
        if !self.canopy_cfg.show_apps {
            return Vec::new();
        }
        if query.is_empty() {
            return self.apps.iter().collect();
        }
        let mut found: Vec<_> = self.apps.iter().filter_map(|app| Some((app.nearness(query)?, app))).collect();
        // Estable: a igual parecido se quedan por orden alfabético.
        found.sort_by_key(|(near, _)| *near);
        found.into_iter().map(|(_, app)| app).collect()
    }

    /// El resultado al que llevaban unas teclas rápidas, si sigue estando y Ajustes deja que salga.
    fn row_for(&self, target: &str) -> Option<CanopyRowItem> {
        let (kind, id) = target.split_once(':')?;
        match kind {
            "app" => {
                let app = self.apps.iter().find(|app| app.desktop_file == id).filter(|_| self.canopy_cfg.show_apps);
                app.map(app_row)
            }
            "action" => builtin_actions().into_iter().find(|action| action.id == id).map(|action| action_row(action, true)),
            "file" => {
                // Las carpetas se apuntan con la barra al final.
                let file = FileEntry::from_path(Path::new(id), id.ends_with('/'))?;
                let shown = self.canopy_cfg.shows(file.is_dir, &file.extension) && !self.canopy_cfg.is_excluded(&file.path);
                shown.then(|| file_row(&file))
            }
            "note" => self.notes.iter().find(|note| note.id == id).map(note_row),
            _ => None,
        }
    }

    /// Notas de la app Notas cuyo título o contenido visible coincide con la búsqueda.
    fn notes_like(&self, query: &str, limit: usize) -> Vec<CanopyRowItem> {
        let mut found: Vec<(u8, u32, usize, &CanopyNote)> = self
            .notes
            .iter()
            .enumerate()
            .filter_map(|(idx, note)| {
                if let Some(near) = likeness(&note.folded_title, query) {
                    return Some((0, near, idx, note));
                }
                if !note.locked && !note.folded_summary.is_empty() && note.folded_summary.contains(query) {
                    return Some((1, 0, idx, note));
                }
                None
            })
            .collect();
        found.sort_by_key(|(tier, near, idx, _)| (*tier, *near, *idx));
        found.into_iter().take(limit).map(|(_, _, _, note)| note_row(note)).collect()
    }

    /// Elementos de los menús de la app activa que se parecen a lo buscado.
    fn menu_rows(&self, query: &str, limit: usize) -> Vec<CanopyRowItem> {
        if !self.canopy_cfg.show_menu_items || query.chars().count() < MIN_MENU_QUERY {
            return Vec::new();
        }
        let (list, items) = &self.menu_items;
        let mut found: Vec<_> = items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| Some((likeness(&fold(&item.title), query)?, index, item)))
            .collect();
        found.sort_by_key(|(near, index, _)| (*near, *index));
        let row = |(_, index, item): (u32, usize, &MenuItemInfo)| CanopyRowItem {
            title: item.title.clone(),
            subtitle: item.menu.clone(),
            badge: item.shortcut.clone().unwrap_or_else(|| t("compositor.canopy.badge_menu").to_string()),
            icon_kind: RowIconKind::Menu,
            action: ResultExecuteAction::RunMenuItem { list: *list, index },
            target: None,
        };
        found.into_iter().take(limit).map(row).collect()
    }

    fn search_rows(&self, query: &str) -> Vec<CanopyRowItem> {
        let mut rows = Vec::new();
        if query.is_empty() {
            return rows;
        }
        let shows = |chip: usize| self.active_filter == 0 || self.active_filter == chip;
        let limit = |in_all: usize| if self.active_filter == 0 { in_all } else { MAX_ALONE };
        if shows(1) {
            rows.extend(self.apps_like(query).into_iter().take(limit(MAX_APPS)).map(app_row));
        }
        if shows(3) {
            rows.extend(builtin_actions().into_iter().filter(|action| action.answers(query)).map(|action| action_row(action, true)));
            rows.extend(self.menu_rows(query, limit(MAX_MENU_ITEMS)));
        }
        let favourite = self.history.favourite(query);
        if shows(2) {
            rows.extend(self.notes_like(query, limit(3)));
            let (first, rest): (Vec<_>, Vec<_>) =
                self.files.found.iter().map(file_row).partition(|row| row.target.as_deref() == favourite);
            rows.extend(first.into_iter().chain(rest).take(limit(MAX_FILES)));
        }
        // Lo que más se elige al escribir esto, lo primero; y antes aún, lo que tiene estas teclas.
        if let Some(at) = rows.iter().position(|row| favourite.is_some() && row.target.as_deref() == favourite) {
            let row = rows.remove(at);
            rows.insert(0, row);
        }
        let quick = self.quick_keys.find(query).filter(|_| self.active_filter == 0);
        if let Some(row) = quick.and_then(|known| self.row_for(&known.target)) {
            rows.retain(|other| other.target != row.target);
            rows.insert(0, row);
        }
        if self.active_filter != 0 {
            return rows;
        }

        let sum = self.sum();
        let written = self.query.trim();
        let is_text = sum.is_none()
            && written.chars().count() > 1
            && !(self.canopy_cfg.show_calculations && malus_de_common::calc::looks_like_one(&self.query));
        if is_text && self.can_ask() {
            let service = self.canopy_cfg.assistant;
            let here = service.web_url("").is_none();
            rows.push(CanopyRowItem {
                title: tf("assistant.ask_title", &[("service", service.name()), ("query", written)]),
                subtitle: t(if here { "assistant.ask_subtitle" } else { "assistant.ask_web_subtitle" }).to_string(),
                badge: t("assistant.badge").to_string(),
                icon_kind: RowIconKind::Assistant,
                action: ResultExecuteAction::Ask,
                target: None,
            });
        }
        if is_text && self.canopy_cfg.search_web {
            let engine = self.canopy_cfg.web_engine;
            rows.push(CanopyRowItem {
                title: tf("compositor.canopy.web_title", &[("query", written)]),
                subtitle: tf("compositor.canopy.web_subtitle", &[("engine", engine.name())]),
                badge: t("compositor.canopy.badge_web").to_string(),
                icon_kind: RowIconKind::Web,
                action: ResultExecuteAction::OpenUrl(engine.url(written)),
                target: None,
            });
        }
        if let Some(answer) = sum {
            let row = CanopyRowItem {
                title: if answer.text.is_empty() { "…".into() } else { format!("= {}", answer.text) },
                subtitle: if answer.detail.is_empty() {
                    tf("compositor.canopy.calc_subtitle", &[("expr", written)])
                } else {
                    answer.detail
                },
                badge: t("compositor.canopy.badge_copy").to_string(),
                icon_kind: RowIconKind::Calculator,
                action: ResultExecuteAction::CopyText(answer.copy),
                target: None,
            };
            rows.insert(0, row);
        }
        rows
    }

    pub fn current_rows(&self) -> Vec<CanopyRowItem> {
        let query = fold(self.query.trim());
        match self.mode {
            CanopyMode::Applications | CanopyMode::Notepad | CanopyMode::Assistant => Vec::new(),
            CanopyMode::Files => self.files.found.iter().map(file_row).collect(),
            CanopyMode::Actions => builtin_actions()
                .into_iter()
                .filter(|action| {
                    let in_chip = match self.active_filter {
                        1 => action.category == "system",
                        2 => action.category == "quick_note",
                        3 => action.category == "desktop",
                        _ => true,
                    };
                    in_chip && (query.is_empty() || action.answers(&query))
                })
                .map(|action| action_row(action, false))
                .collect(),
            CanopyMode::Clipboard => self
                .clips
                .iter()
                .filter(|clip| {
                    let in_chip = match self.active_filter {
                        1 => clip.kind == ClipKind::Text,
                        2 => clip.kind == ClipKind::Link,
                        _ => true,
                    };
                    in_chip && (query.is_empty() || fold(&clip.preview).contains(&query) || fold(&clip.text).contains(&query))
                })
                .map(|clip| CanopyRowItem {
                    title: clip.preview.split_whitespace().collect::<Vec<_>>().join(" "),
                    subtitle: t("compositor.canopy.clipboard_subtitle").to_string(),
                    badge: clip.kind.label().to_string(),
                    icon_kind: RowIconKind::Clipboard,
                    action: ResultExecuteAction::RestoreClip(clip.id),
                    target: None,
                })
                .collect(),
            CanopyMode::Search => self.search_rows(&query),
        }
    }

    /// Forma del cristal para el shader (ver [`crate::cc_glass::CanopyGlass`]).
    fn glass_shape_at(&self, pose: &Pose) -> CanopyShape {
        let (x, y, w, h, r) = self.capsule_rect_at(pose);
        CanopyShape {
            card: [x, y, w, h].map(|v| v as f32),
            radius: r as f32,
            exponent: (2.0 + (SQUIRCLE_EXPONENT - 2.0) * pose.expand.clamp(0.0, 1.0)) as f32,
            lens_radius: GLASS_LENS_RADIUS.min(h * 0.5) as f32,
            buttons: pose.bubbles.visible().then(|| {
                self.mode_button_centers_at(pose)
                    .map(|(cx, cy, r)| [cx as f32, cy as f32, r as f32])
            }),
            blend: (GLASS_BLEND * pose.bubbles.fuse) as f32,
        }
    }

    /// Cristal del último [`Self::prepare_frame`] colocado en la salida, si lo dibuja la GPU.
    pub fn glass(
        &self,
        origin: Point<i32, Physical>,
        scale: f64,
        alpha: f32,
        is_dark_theme: bool,
    ) -> Option<Glass> {
        self.glass_shape.map(|shape| {
            Glass::Canopy(CanopyGlass {
                shape: grown(shape, self.close_grow(Instant::now()) as f32),
                look: CanopyLook::Menu,
                origin,
                scale: scale.max(1.0) as f32,
                dark: is_dark_theme,
                opacity: malus_de_common::config::current_liquid_glass_scale() as f32,
                alpha,
            })
        })
    }

    /// Avance del cierre, de `0` a `1`.
    fn close_progress(&self, now: Instant) -> f64 {
        self.closing.as_ref().map_or(0.0, |c| {
            (now.saturating_duration_since(c.started_at).as_secs_f64() / CLOSE_DURATION.as_secs_f64()).min(1.0)
        })
    }

    /// Escala del último fotograma mientras se cierra. Sin el cristal de la GPU no crece, porque la
    /// máscara del desenfoque no lo haría.
    fn close_grow(&self, now: Instant) -> f64 {
        let grow = self.closing.as_ref().filter(|_| self.glass_shape.is_some()).map_or(0.0, |c| c.grow);
        1.0 + grow * self.close_progress(now)
    }

    /// Prepara la capa visual de Cairo y devuelve el rectángulo físico en pantalla, los píxeles de la
    /// máscara (si cambiaron) y la opacidad. Con `gpu_glass`, el cuerpo, el filo y la sombra los pone
    /// el shader ([`Self::glass`]) y no hay máscara.
    pub fn prepare_frame(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        scale: f64,
        is_dark_theme: bool,
        gpu_glass: bool,
    ) -> Option<(Rectangle<i32, Physical>, Option<&[u8]>, (i32, i32), f32)> {
        let now = Instant::now();
        if !self.is_open && !self.is_closing(now) {
            self.closing = None;
            return None;
        }

        let scale = scale.max(1.0);
        let logical_rect = self.canvas_logical_rect(output_geo);
        let local_logical = Rectangle::new(
            (
                logical_rect.loc.x - output_geo.loc.x,
                logical_rect.loc.y - output_geo.loc.y,
            )
                .into(),
            logical_rect.size,
        );
        let phys_rect: Rectangle<i32, Physical> = local_logical.to_physical_precise_round(scale);
        let phys_w = phys_rect.size.w.max(2);
        let phys_h = phys_rect.size.h.max(2);

        if let Some(closing) = self.closing.as_ref() {
            let alpha = closing.alpha * (1.0 - self.close_progress(now));
            return Some((phys_rect, None, self.mask_size, alpha as f32));
        }

        self.poll_reactive_updates();
        self.loader.sync_theme(is_dark_theme);
        self.repeat_key(now);
        self.sync_transitions(now);

        let pose = self.pose_at(now);
        let open_t = self.open_transition.value_at(now);

        self.glass_shape = gpu_glass.then(|| self.glass_shape_at(&pose));

        let caret_blink = ((now.elapsed().as_millis() / 530) % 2) as u64;
        let animating = self.is_animating(now);

        let mut sig = 1469598103934665603u64;
        let mix = |s: &mut u64, v: u64| {
            *s ^= v;
            *s = s.wrapping_mul(1099511628211);
        };
        let glass_scale = malus_de_common::config::current_liquid_glass_scale();
        mix(&mut sig, (glass_scale * 1000.0).round() as u64);
        mix(&mut sig, (pose.bubbles.bar * 2000.0).round() as i64 as u64);
        mix(&mut sig, (pose.bubbles.icons * 2000.0).round() as u64);
        mix(&mut sig, (pose.expand * 2000.0).round() as u64);
        mix(&mut sig, (pose.height * 20.0).round() as u64);
        mix(&mut sig, (open_t * 1000.0).round() as u64);
        mix(&mut sig, self.mode as u64);
        mix(&mut sig, self.hovered_button.unwrap_or(99) as u64);
        mix(&mut sig, self.hovered_row.unwrap_or(999) as u64);
        mix(&mut sig, self.hovered_filter.unwrap_or(99) as u64);
        mix(&mut sig, self.selected_index as u64);
        mix(&mut sig, (self.scroll_offset * 10.0).round() as u64);
        mix(&mut sig, self.active_filter as u64);
        mix(&mut sig, self.applied_apps_version);
        mix(&mut sig, self.files.version());
        mix(&mut sig, self.loader.version());
        mix(&mut sig, self.calculator.version());
        mix(&mut sig, self.notepad.signature());
        mix(&mut sig, self.assistant.signature());
        mix(&mut sig, u64::from(is_dark_theme));
        mix(&mut sig, u64::from(gpu_glass));
        mix(&mut sig, current_language() as u64);
        mix(&mut sig, caret_blink);
        mix(&mut sig, phys_w as u64);
        mix(&mut sig, phys_h as u64);
        for b in self.query.as_bytes() {
            mix(&mut sig, u64::from(*b));
        }
        if let Some(ref tpl) = self.active_template {
            mix(&mut sig, tpl.active_field as u64 + 10);
            for b in tpl.field1_value.as_bytes() {
                mix(&mut sig, u64::from(*b));
            }
            for b in tpl.field2_value.as_bytes() {
                mix(&mut sig, u64::from(*b));
            }
        }

        if animating
            || sig != self.last_render_signature
            || self.visual_buffer.is_none()
            || self.visual_buffer_size != (phys_w, phys_h)
        {
            self.render_surfaces(
                phys_w,
                phys_h,
                scale,
                &pose,
                is_dark_theme,
                gpu_glass,
            );
            self.last_render_signature = sig;
            self.mask_dirty = !gpu_glass;
        }

        let mask_slice = if self.mask_dirty {
            self.mask_dirty = false;
            Some(self.mask_pixels.as_slice())
        } else {
            None
        };

        let effective_alpha = if self.is_dragging_app() {
            (open_t as f32) * 0.68
        } else {
            open_t as f32
        };

        Some((phys_rect, mask_slice, self.mask_size, effective_alpha))
    }

    pub fn create_render_element(
        &self,
        renderer: &mut GlesRenderer,
        location: Point<f64, Physical>,
        alpha: f32,
    ) -> Option<MemoryRenderBufferRenderElement<GlesRenderer>> {
        let buffer = self.visual_buffer.as_ref()?;
        // Al cerrarse crece con el cristal, alrededor de su mismo centro.
        let grow = self.close_grow(Instant::now());
        let (mut location, mut size) = (location, None);
        if let Some(shape) = self.glass_shape.filter(|_| grow > 1.0) {
            let (w, h) = self.visual_buffer_size;
            let [cx, cy] = shape_center(&shape).map(f64::from);
            let px = w as f64 / CANVAS_LOGICAL_W as f64;
            location -= Point::from((cx, cy)).upscale(px * (grow - 1.0));
            size = Some(Size::from(((w as f64 * grow).round() as i32, (h as f64 * grow).round() as i32)));
        }
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            location,
            buffer,
            Some(alpha.clamp(0.0, 1.0)),
            None,
            size,
            Kind::Unspecified,
        )
        .ok()
    }

    pub fn prepare_drag_render_element(
        &mut self,
        renderer: &mut GlesRenderer,
        output_geo: Rectangle<i32, Logical>,
        scale: f64,
        is_dark: bool,
    ) -> Option<MemoryRenderBufferRenderElement<GlesRenderer>> {
        let scale = scale.max(1.0);
        // Con Canopy cerrado (iconos del Dock) nadie más recoge los que van llegando.
        self.poll_reactive_updates();

        // 1. Si hay una animación Poof ("puff") activa tras soltar un icono fuera del Dock
        if let Some(poof) = self.dock_poof.clone() {
            let elapsed = Instant::now().saturating_duration_since(poof.started_at);
            if elapsed >= DOCK_POOF_DURATION {
                self.dock_poof = None;
                return None;
            }
            let t = (elapsed.as_secs_f64() / DOCK_POOF_DURATION.as_secs_f64()).clamp(0.0, 1.0);
            const POOF_CANVAS_LOGICAL: f64 = 128.0;
            let phys_sz = ((POOF_CANVAS_LOGICAL * scale).round() as i32).max(2);

            if let Ok(mut surface) = ImageSurface::create(Format::ARgb32, phys_sz, phys_sz) {
                if let Ok(ctx) = Context::new(&surface) {
                    ctx.scale(scale, scale);
                    ctx.set_operator(Operator::Source);
                    ctx.set_source_rgba(0.0, 0.0, 0.0, 0.0);
                    let _ = ctx.paint();
                    ctx.set_operator(Operator::Over);

                    let center = POOF_CANVAS_LOGICAL * 0.5;
                    if t < 0.34 {
                        let icon_t = (t / 0.34).clamp(0.0, 1.0);
                        let icon_scale = (1.0 - 0.68 * icon_t).max(0.12);
                        let icon_alpha = (1.0 - icon_t * icon_t).clamp(0.0, 1.0);
                        self.draw_app_icon(
                            &ctx,
                            &poof.icon,
                            &poof.name,
                            center,
                            center,
                            (POOF_ICON_SIZE, f64::from(POOF_ICON_SIZE) * icon_scale),
                            icon_alpha,
                        );
                    }
                    draw_poof_smoke_cloud(&ctx, center, t);
                }
                surface.flush();
                if let Ok(data) = surface.data() {
                    if self.drag_buffer.is_none() || self.drag_buffer_size != (phys_sz, phys_sz) {
                        self.drag_buffer = Some(MemoryRenderBuffer::new(
                            Fourcc::Argb8888,
                            Size::from((phys_sz, phys_sz)),
                            1,
                            smithay::utils::Transform::Normal,
                            None,
                        ));
                        self.drag_buffer_size = (phys_sz, phys_sz);
                    }
                    if let Some(ref mut buf) = self.drag_buffer {
                        let mut rctx = buf.render();
                        let _ = rctx.draw(|dst| {
                            if dst.len() == data.len() {
                                dst.copy_from_slice(&data);
                            }
                            Ok::<_, ()>(vec![Rectangle::from_size((phys_sz, phys_sz).into())])
                        });
                    }
                    self.drag_render_signature = 0;
                }
            }

            let buffer = self.drag_buffer.as_ref()?;
            let local_x = (poof.loc.x - output_geo.loc.x as f64) - POOF_CANVAS_LOGICAL * 0.5;
            let local_y = (poof.loc.y - output_geo.loc.y as f64) - POOF_CANVAS_LOGICAL * 0.5;
            let phys_loc = Point::from((local_x * scale, local_y * scale));

            return MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                phys_loc,
                buffer,
                Some(1.0),
                None,
                None,
                Kind::Unspecified,
            )
            .ok();
        }

        // 2. Arrastre activo desde Canopy o desde el Dock
        let (app_name, app_icon, current_loc, from_dock) =
            if let Some(drag) = self.pending_drag.as_ref().filter(|d| d.active) {
                (
                    drag.app.name.clone(),
                    drag.app.icon.clone(),
                    drag.current_loc,
                    false,
                )
            } else if let Some(ref dock_drag) = self.dock_drag {
                (
                    dock_drag.name.clone(),
                    dock_drag.icon.clone(),
                    dock_drag.current_loc,
                    true,
                )
            } else {
                return None;
            };

        const DRAG_CANVAS_LOGICAL: f64 = 88.0;
        let phys_sz = ((DRAG_CANVAS_LOGICAL * scale).round() as i32).max(2);

        let mut sig = 1469598103934665603u64;
        for b in app_icon.as_bytes().iter().chain(app_name.as_bytes()) {
            sig ^= u64::from(*b);
            sig = sig.wrapping_mul(1099511628211);
        }
        sig ^= phys_sz as u64;
        sig ^= self.loader.version() << 32;
        sig ^= u64::from(is_dark) << 16;
        sig ^= u64::from(from_dock) << 24;

        if sig != self.drag_render_signature
            || self.drag_buffer.is_none()
            || self.drag_buffer_size != (phys_sz, phys_sz)
        {
            if let Ok(mut surface) = ImageSurface::create(Format::ARgb32, phys_sz, phys_sz) {
                if let Ok(ctx) = Context::new(&surface) {
                    ctx.scale(scale, scale);
                    ctx.set_operator(Operator::Source);
                    ctx.set_source_rgba(0.0, 0.0, 0.0, 0.0);
                    let _ = ctx.paint();
                    ctx.set_operator(Operator::Over);

                    let center = DRAG_CANVAS_LOGICAL * 0.5;
                    draw_soft_drop_shadow(
                        &ctx,
                        center - 27.0,
                        center - 27.0,
                        54.0,
                        54.0,
                        14.0,
                        1.0,
                        is_dark,
                    );
                    path_squircle_rect(&ctx, center - 27.0, center - 27.0, 54.0, 54.0, 14.0);
                    if is_dark {
                        ctx.set_source_rgba(0.18, 0.19, 0.22, 0.78);
                    } else {
                        ctx.set_source_rgba(0.96, 0.97, 0.99, 0.84);
                    }
                    let _ = ctx.fill_preserve();
                    ctx.set_line_width(1.1);
                    ctx.set_source_rgba(1.0, 1.0, 1.0, if is_dark { 0.25 } else { 0.65 });
                    let _ = ctx.stroke();

                    self.loader.sync_theme(is_dark);
                    self.draw_app_icon(&ctx, &app_icon, &app_name, center, center, (44, 44.0), 0.98);
                }
                surface.flush();
                if let Ok(data) = surface.data() {
                    if self.drag_buffer.is_none() || self.drag_buffer_size != (phys_sz, phys_sz) {
                        self.drag_buffer = Some(MemoryRenderBuffer::new(
                            Fourcc::Argb8888,
                            Size::from((phys_sz, phys_sz)),
                            1,
                            smithay::utils::Transform::Normal,
                            None,
                        ));
                        self.drag_buffer_size = (phys_sz, phys_sz);
                    }
                    if let Some(ref mut buf) = self.drag_buffer {
                        let mut rctx = buf.render();
                        let _ = rctx.draw(|dst| {
                            if dst.len() == data.len() {
                                dst.copy_from_slice(&data);
                            }
                            Ok::<_, ()>(vec![Rectangle::from_size((phys_sz, phys_sz).into())])
                        });
                    }
                    self.drag_render_signature = sig;
                }
            }
        }

        let buffer = self.drag_buffer.as_ref()?;
        let local_x = (current_loc.x - output_geo.loc.x as f64) - DRAG_CANVAS_LOGICAL * 0.5;
        let local_y = (current_loc.y - output_geo.loc.y as f64) - DRAG_CANVAS_LOGICAL * 0.5;
        let phys_loc = Point::from((local_x * scale, local_y * scale));

        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            phys_loc,
            buffer,
            Some(0.96),
            None,
            None,
            Kind::Unspecified,
        )
        .ok()
    }

    fn render_surfaces(
        &mut self,
        phys_w: i32,
        phys_h: i32,
        scale: f64,
        pose: &Pose,
        is_dark: bool,
        gpu_glass: bool,
    ) {
        let expand_t = pose.expand;
        // 1. Sin el cristal de la GPU, la silueta exacta para el desenfoque (100% opaca dentro, 0% fuera)
        let mut mask_surface = None;
        if !gpu_glass {
            let Ok(surface) = ImageSurface::create(Format::ARgb32, phys_w, phys_h) else {
                return;
            };
            let Ok(mask_ctx) = Context::new(&surface) else {
                return;
            };
            mask_ctx.scale(scale, scale);
            self.draw_silhouette_shapes(&mask_ctx, pose);
            drop(mask_ctx);
            surface.flush();
            mask_surface = Some(surface);
        }

        // 2. Construir la superficie visual (sombra exterior + cuerpo Liquid Glass unificado + iconos y texto)
        let Ok(mut vis_surface) = ImageSurface::create(Format::ARgb32, phys_w, phys_h) else {
            return;
        };
        let Ok(vis_ctx) = Context::new(&vis_surface) else {
            return;
        };
        crate::ssd::apply_macos_font_options(&vis_ctx);
        vis_ctx.scale(scale, scale);
        vis_ctx.set_operator(Operator::Source);
        vis_ctx.set_source_rgba(0.0, 0.0, 0.0, 0.0);
        let _ = vis_ctx.paint();
        vis_ctx.set_operator(Operator::Over);

        let (cap_x, cap_y, cap_w, cap_h, cap_r) = self.capsule_rect_at(pose);
        let btn_vis = pose.bubbles.icons;
        let centers = self.mode_button_centers_at(pose);

        if let Some(mask) = mask_surface.as_ref() {
            // 2.1. Sombra exterior suave alrededor de cada forma activa, luego recortada dentro de la silueta
            draw_soft_drop_shadow(
                &vis_ctx, cap_x, cap_y, cap_w, cap_h, cap_r, expand_t, is_dark,
            );
            if pose.bubbles.visible() {
                for (cx, cy, r) in &centers {
                    draw_soft_circle_shadow(&vis_ctx, *cx, *cy, *r, 1.0, is_dark);
                }
            }
            // Recortar el interior de la silueta para que la sombra jamás oscurezca el cristal translúcido
            vis_ctx.save().ok();
            vis_ctx.set_operator(Operator::destination_out_operator());
            // mask_surface está en píxeles físicos
            vis_ctx.identity_matrix();
            let _ = vis_ctx.set_source_surface(mask, 0.0, 0.0);
            let _ = vis_ctx.paint();
            vis_ctx.restore().ok();
        }

        // 2.2. Rellenar el cuerpo Liquid Glass usando mask_surface como máscara unificada
        // (Cero doble mezcla alfa donde se solapan la cápsula y los círculos)
        let glass_scale = malus_de_common::config::current_liquid_glass_scale();
        let (glass_top, glass_bottom, fg_main, mut fg_muted, border_rgba) = if is_dark {
            let a_top =
                malus_de_common::config::scaled_liquid_glass_alpha(0.56, glass_scale, 0.12, 0.94);
            let a_bot =
                malus_de_common::config::scaled_liquid_glass_alpha(0.64, glass_scale, 0.15, 0.96);
            (
                [0.19, 0.20, 0.23, a_top],
                [0.12, 0.13, 0.15, a_bot],
                [0.96, 0.97, 0.99],
                [0.64, 0.66, 0.71],
                [1.0, 1.0, 1.0, 0.22],
            )
        } else {
            let a_top =
                malus_de_common::config::scaled_liquid_glass_alpha(0.64, glass_scale, 0.15, 0.95);
            let a_bot =
                malus_de_common::config::scaled_liquid_glass_alpha(0.72, glass_scale, 0.18, 0.96);
            (
                [0.97, 0.98, 0.99, a_top],
                [0.91, 0.93, 0.96, a_bot],
                [0.11, 0.12, 0.15],
                [0.42, 0.44, 0.49],
                [1.0, 1.0, 1.0, 0.65],
            )
        };

        if gpu_glass {
            // Este cristal deja pasar más fondo: el texto secundario necesita más contraste.
            fg_muted = if is_dark { [0.80, 0.81, 0.85] } else { [0.22, 0.23, 0.27] };
        }

        if let Some(mask) = mask_surface.as_ref() {
            vis_ctx.save().ok();
            let glass_grad = LinearGradient::new(0.0, cap_y, 0.0, cap_y + cap_h);
            glass_grad.add_color_stop_rgba(0.0, glass_top[0], glass_top[1], glass_top[2], glass_top[3]);
            glass_grad.add_color_stop_rgba(
                1.0,
                glass_bottom[0],
                glass_bottom[1],
                glass_bottom[2],
                glass_bottom[3],
            );
            let _ = vis_ctx.set_source(&glass_grad);
            vis_ctx.identity_matrix();
            let _ = vis_ctx.mask_surface(mask, 0.0, 0.0);
            vis_ctx.restore().ok();

            // 2.3. Borde especular Liquid Glass en la cápsula/tarjeta squircle y los 4 botones circulares
            path_card_shape(&vis_ctx, cap_x, cap_y, cap_w, cap_h, cap_r, expand_t);
            vis_ctx.set_line_width(1.15);
            vis_ctx.set_source_rgba(
                border_rgba[0],
                border_rgba[1],
                border_rgba[2],
                border_rgba[3],
            );
            let _ = vis_ctx.stroke();

            // Brillo cenital superior interno
            path_card_shape(
                &vis_ctx,
                cap_x + 1.0,
                cap_y + 1.0,
                (cap_w - 2.0).max(1.0),
                (cap_h - 2.0).max(1.0),
                (cap_r - 1.0).max(1.0),
                expand_t,
            );
            let rim_grad = LinearGradient::new(0.0, cap_y, 0.0, cap_y + 28.0);
            rim_grad.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, if is_dark { 0.24 } else { 0.55 });
            rim_grad.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.0);
            let _ = vis_ctx.set_source(&rim_grad);
            vis_ctx.set_line_width(1.0);
            let _ = vis_ctx.stroke();
        }

        // 2.4. Dibujar los 4 botones circulares y sus iconos vectoriales cuando btn_vis > 0.01
        if btn_vis > 0.01 {
            for (i, (cx, cy, r)) in centers.iter().enumerate() {
                let is_hovered = self.hovered_button == Some(i);
                if is_hovered {
                    vis_ctx.new_sub_path();
                    vis_ctx.arc(*cx, *cy, (*r - 0.5).max(0.0), 0.0, TAU);
                    vis_ctx.set_source_rgba(
                        1.0,
                        1.0,
                        1.0,
                        if is_dark { 0.14 } else { 0.38 } * btn_vis,
                    );
                    let _ = vis_ctx.fill();
                }

                if !gpu_glass {
                    vis_ctx.new_sub_path();
                    vis_ctx.arc(*cx, *cy, *r, 0.0, TAU);
                    vis_ctx.set_line_width(if is_hovered { 1.5 } else { 1.1 });
                    vis_ctx.set_source_rgba(
                        border_rgba[0],
                        border_rgba[1],
                        border_rgba[2],
                        border_rgba[3] * btn_vis * if is_hovered { 1.35 } else { 1.0 },
                    );
                    let _ = vis_ctx.stroke();
                }

                draw_focusing_icon(&vis_ctx, i, (*cx, *cy), fg_main, btn_vis, scale);
            }
        }

        // 2.5. Dibujar el contenido de la barra de búsqueda superior (lupa, texto/placeholder/plantilla, autocompletado, badge)
        if self.mode == CanopyMode::Notepad {
            let ink = Ink { main: fg_main, muted: fg_muted, dark: is_dark, alpha: expand_t.clamp(0.0, 1.0) };
            vis_ctx.save().ok();
            path_card_shape(&vis_ctx, cap_x, cap_y, cap_w, cap_h, cap_r, expand_t);
            vis_ctx.clip();
            vis_ctx.translate(cap_x, cap_y);
            self.notepad.draw(&vis_ctx, cap_w, cap_h, &self.calculator, ink);
            vis_ctx.restore().ok();
        } else {
            self.draw_search_bar_contents(&vis_ctx, cap_x, cap_y, cap_w, expand_t, fg_main, fg_muted, is_dark);
        }

        if self.mode == CanopyMode::Assistant {
            let ink = Ink { main: fg_main, muted: fg_muted, dark: is_dark, alpha: expand_t.clamp(0.0, 1.0) };
            vis_ctx.save().ok();
            path_card_shape(&vis_ctx, cap_x, cap_y, cap_w, cap_h, cap_r, expand_t);
            vis_ctx.clip();
            vis_ctx.translate(cap_x, cap_y);
            self.assistant.draw(&vis_ctx, cap_w, cap_h, ink);
            vis_ctx.restore().ok();
        }

        // 2.6. Si está expandido (expand_t > 0.05), dibujar chips de filtro y el cuerpo de resultados / cuadrícula de apps.
        // Al volver a la barra ya no hay nada que listar, y saldría «sin resultados» mientras se pliega.
        if expand_t > 0.05 && self.is_expanded() && !matches!(self.mode, CanopyMode::Notepad | CanopyMode::Assistant) {
            self.draw_expanded_contents(
                &vis_ctx, cap_x, cap_y, cap_w, cap_h, cap_r, expand_t, fg_main, fg_muted, is_dark,
            );
        }

        drop(vis_ctx);
        vis_surface.flush();

        if let Some(Ok(mask_data)) = mask_surface.as_mut().map(|m| m.data()) {
            self.mask_pixels.clear();
            self.mask_pixels.extend_from_slice(&mask_data);
            self.mask_size = (phys_w, phys_h);
        }

        if let Ok(vis_data) = vis_surface.data() {
            if self.visual_buffer.is_none() || self.visual_buffer_size != (phys_w, phys_h) {
                self.visual_buffer = Some(MemoryRenderBuffer::new(
                    Fourcc::Argb8888,
                    Size::from((phys_w, phys_h)),
                    1,
                    smithay::utils::Transform::Normal,
                    None,
                ));
                self.visual_buffer_size = (phys_w, phys_h);
            }
            if let Some(ref mut buf) = self.visual_buffer {
                let mut rctx = buf.render();
                let _ = rctx.draw(|dst| {
                    if dst.len() == vis_data.len() {
                        dst.copy_from_slice(&vis_data);
                    }
                    Ok::<_, ()>(vec![Rectangle::from_size((phys_w, phys_h).into())])
                });
            }
        };
    }

    fn draw_silhouette_shapes(&self, ctx: &Context, pose: &Pose) {
        let (cap_x, cap_y, cap_w, cap_h, cap_r) = self.capsule_rect_at(pose);
        ctx.set_source_rgba(1.0, 1.0, 1.0, 1.0);

        path_card_shape(ctx, cap_x, cap_y, cap_w, cap_h, cap_r, pose.expand);
        let _ = ctx.fill();

        if pose.bubbles.visible() {
            for (cx, cy, r) in self.mode_button_centers_at(pose) {
                ctx.new_sub_path();
                ctx.arc(cx, cy, r, 0.0, TAU);
                let _ = ctx.fill();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn draw_search_bar_contents(
        &self,
        ctx: &Context,
        cap_x: f64,
        cap_y: f64,
        cap_w: f64,
        expand_t: f64,
        fg_main: [f64; 3],
        fg_muted: [f64; 3],
        is_dark: bool,
    ) {
        let center_y = cap_y + CAPSULE_H * 0.5;
        let icon_cx = cap_x + 27.0;
        let ink = Ink { main: fg_main, muted: fg_muted, dark: is_dark, alpha: 1.0 };
        let sum = self.sum();
        if self.mode == CanopyMode::Assistant {
            draw_mode_button_icon(ctx, ICON_SPARKLE, icon_cx, center_y, fg_muted, 1.0);
        } else if self.mode == CanopyMode::Applications {
            draw_mode_button_icon(ctx, 0, icon_cx, center_y, fg_muted, 0.92);
        } else if sum.is_some() {
            canopy_notepad::draw_equals(ctx, icon_cx, center_y, ink);
        } else {
            draw_magnifying_glass(ctx, icon_cx, center_y, fg_muted, 0.92);
        }

        ctx.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
        ctx.set_font_size(17.5);

        let text_x = cap_x + 48.0;
        let text_y = center_y + 6.0;

        // Si hay una plantilla de acción parametrizada activa (ej. Create Note)
        if let Some(ref tpl) = self.active_template {
            let mut cur_x = text_x;
            ctx.set_source_rgba(fg_main[0], fg_main[1], fg_main[2], 0.95);
            ctx.move_to(cur_x, text_y);
            let _ = ctx.show_text(tpl.label_prefix);
            if let Ok(ext) = ctx.text_extents(tpl.label_prefix) {
                cur_x += ext.x_advance() + 8.0;
            }

            cur_x = draw_template_pill(
                ctx,
                cur_x,
                center_y,
                if tpl.field1_value.is_empty() {
                    tpl.field1_placeholder
                } else {
                    &tpl.field1_value
                },
                !tpl.field1_value.is_empty(),
                tpl.active_field == 0,
                fg_main,
                is_dark,
            ) + 8.0;

            ctx.set_font_size(16.0);
            ctx.set_source_rgba(fg_muted[0], fg_muted[1], fg_muted[2], 0.9);
            ctx.move_to(cur_x, text_y);
            let _ = ctx.show_text(tpl.label_mid);
            if let Ok(ext) = ctx.text_extents(tpl.label_mid) {
                cur_x += ext.x_advance() + 8.0;
            }

            let _ = draw_template_pill(
                ctx,
                cur_x,
                center_y,
                if tpl.field2_value.is_empty() {
                    tpl.field2_placeholder
                } else {
                    &tpl.field2_value
                },
                !tpl.field2_value.is_empty(),
                tpl.active_field == 1,
                fg_main,
                is_dark,
            );
            return;
        }

        // Vista previa al hacer hover sobre uno de los 4 botones circulares
        if self.query.is_empty() && self.mode == CanopyMode::Search {
            if let Some(btn_idx) = self.hovered_button {
                if let Some(preview_mode) = CanopyMode::from_button_index(btn_idx) {
                    ctx.set_source_rgba(fg_main[0], fg_main[1], fg_main[2], 0.92);
                    ctx.move_to(text_x, text_y);
                    let _ = ctx.show_text(preview_mode.title());

                    draw_shortcut_pill(
                        ctx,
                        cap_x + cap_w - 54.0,
                        center_y - 12.0,
                        38.0,
                        24.0,
                        preview_mode.shortcut_badge(),
                        fg_muted,
                        is_dark,
                    );
                    return;
                }
            }
        }

        if self.query.is_empty() {
            if self.mode == CanopyMode::Applications && self.active_filter > 0 {
                if let Some(cat_label) = self.mode.filter_chips().get(self.active_filter).copied() {
                    let adv = ctx.text_extents(cat_label).map_or(72.0, |e| e.x_advance());
                    let pill_w = adv + 18.0;
                    let pill_h = 28.0;
                    path_squircle_rect(ctx, text_x - 6.0, center_y - pill_h * 0.5, pill_w, pill_h, 9.0);
                    ctx.set_source_rgba(
                        fg_main[0],
                        fg_main[1],
                        fg_main[2],
                        if is_dark { 0.16 } else { 0.11 },
                    );
                    let _ = ctx.fill();
                    ctx.set_source_rgba(fg_main[0], fg_main[1], fg_main[2], 0.94);
                    ctx.move_to(text_x + 3.0, text_y);
                    let _ = ctx.show_text(cat_label);
                }
            } else {
                let placeholder = self.mode.placeholder();
                ctx.set_source_rgba(fg_muted[0], fg_muted[1], fg_muted[2], 0.78);
                ctx.move_to(text_x, text_y);
                let _ = ctx.show_text(placeholder);
            }
        } else {
            // Lo escrito llega hasta la respuesta; si no cabe, se ve el final, que es donde se escribe.
            let mut right = cap_x + cap_w - if self.mode.button_index().is_none() { 24.0 } else { 60.0 };
            if let Some(answer) = sum.as_ref() {
                right = canopy_notepad::draw_answer(ctx, right, center_y, answer, None, false, ink) - 20.0;
                ctx.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
            }
            let query_adv = ctx
                .text_extents(&self.query)
                .map(|e| e.x_advance())
                .unwrap_or(0.0);
            let text_x = text_x - (query_adv + 6.0 - (right - text_x)).max(0.0);
            ctx.save().ok();
            ctx.rectangle(cap_x + 46.0, cap_y, (right - cap_x - 46.0).max(0.0), CAPSULE_H);
            ctx.clip();
            ctx.set_source_rgba(fg_main[0], fg_main[1], fg_main[2], 0.96);
            ctx.move_to(text_x, text_y);
            let _ = ctx.show_text(&self.query);

            // Sugerencia de autocompletado inline en gris claro
            if let Some(completion) = self.inline_autocomplete() {
                ctx.set_source_rgba(fg_muted[0], fg_muted[1], fg_muted[2], 0.55);
                ctx.move_to(text_x + query_adv, text_y);
                let _ = ctx.show_text(&completion);
            }

            // Cursor de texto parpadeante
            let caret_x = text_x + query_adv + 1.5;
            let (red, green, blue) = malus_de_common::config::load_accent_color();
            ctx.set_source_rgba(red, green, blue, 0.92);
            ctx.set_line_width(2.0);
            ctx.move_to(caret_x, center_y - 10.0);
            ctx.line_to(caret_x, center_y + 10.0);
            let _ = ctx.stroke();
            ctx.restore().ok();
        }

        // Si estamos en un modo específico, mostrar el botón de modo activo a la derecha del encabezado.
        // Llega con la tarjeta: antes estaría encima de los iconos que se recogen.
        let alpha = ((expand_t - 0.35) / 0.65).clamp(0.0, 1.0);
        if let Some(mode_idx) = self.mode.button_index() {
            let bx = cap_x + cap_w - 33.0;
            let by = center_y;
            ctx.new_sub_path();
            ctx.arc(bx, by, 17.0, 0.0, TAU);
            ctx.set_source_rgba(0.25, 0.54, 0.98, if is_dark { 0.38 } else { 0.24 } * alpha);
            let _ = ctx.fill();
            draw_mode_button_icon(ctx, mode_idx, bx, by, fg_main, 0.95 * alpha);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_expanded_contents(
        &mut self,
        ctx: &Context,
        cap_x: f64,
        cap_y: f64,
        cap_w: f64,
        cap_h: f64,
        cap_r: f64,
        expand_t: f64,
        fg_main: [f64; 3],
        fg_muted: [f64; 3],
        is_dark: bool,
    ) {
        ctx.save().ok();
        path_card_shape(ctx, cap_x, cap_y, cap_w, cap_h, cap_r, expand_t);
        ctx.clip();

        let alpha = ((expand_t - 0.12) / 0.88).clamp(0.0, 1.0);

        // En Aplicaciones (estilo Spotlight) el cristal fluye continuo sin línea bajo el encabezado.
        if self.mode != CanopyMode::Applications {
            let sep_y = cap_y + 54.0;
            ctx.set_source_rgba(
                fg_main[0],
                fg_main[1],
                fg_main[2],
                (if is_dark { 0.09 } else { 0.08 }) * alpha,
            );
            ctx.set_line_width(1.0);
            ctx.move_to(cap_x + 18.0, sep_y);
            ctx.line_to(cap_x + cap_w - 18.0, sep_y);
            let _ = ctx.stroke();
        }

        if self.is_only_sum() {
            let ink = Ink { main: fg_main, muted: fg_muted, dark: is_dark, alpha };
            let cy = cap_y + CAPSULE_H + SUM_FOOTER_H * 0.5;
            let mut right = cap_x + cap_w - 24.0;
            let answer = self.sum();
            if answer.as_ref().is_some_and(|answer| !answer.text.is_empty()) {
                let keys = t("compositor.canopy.calc_hint_search");
                ctx.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
                ctx.set_font_size(12.0);
                let left = right - ctx.text_extents(keys).map_or(0.0, |ext| ext.x_advance());
                canopy_notepad::draw_note(ctx, keys, left, cy, right + 2.0, ink);
                right = left - 16.0;
            }
            let searching = self.query.split(|c: char| !c.is_alphabetic()).any(|word| word.chars().count() > 4);
            let hint = if searching { "compositor.canopy.no_results" } else { "compositor.canopy.calc_hint" };
            let note = answer.map_or_else(|| t(hint).to_string(), |answer| answer.detail);
            canopy_notepad::draw_note(ctx, &note, cap_x + 48.0, cy, right, ink);
            ctx.restore().ok();
            return;
        }

        // Barra de chips de filtro y título de modo
        ctx.set_font_size(12.5);
        for (idx, (label, chip_x, chip_y, chip_w)) in self.chips_at(cap_x, cap_y).into_iter().enumerate() {
            let is_active = self.active_filter == idx;
            let is_hovered = self.hovered_filter == Some(idx);

            let spotlight_apps = self.mode == CanopyMode::Applications;
            let chip_r = if spotlight_apps { CHIP_H * 0.48 } else { 10.0 };
            path_squircle_rect(ctx, chip_x, chip_y, chip_w, CHIP_H, chip_r);
            if spotlight_apps {
                if is_hovered || (is_active && idx > 0) {
                    ctx.set_source_rgba(0.10, 0.49, 0.98, (if is_hovered { 0.96 } else { 0.86 }) * alpha);
                    let _ = ctx.fill();
                    ctx.set_source_rgba(1.0, 1.0, 1.0, 0.98 * alpha);
                } else {
                    if is_dark {
                        ctx.set_source_rgba(1.0, 1.0, 1.0, (if is_active { 0.16 } else { 0.10 }) * alpha);
                    } else {
                        ctx.set_source_rgba(1.0, 1.0, 1.0, (if is_active { 0.46 } else { 0.30 }) * alpha);
                    }
                    let _ = ctx.fill();
                    ctx.set_source_rgba(fg_main[0], fg_main[1], fg_main[2], 0.88 * alpha);
                }
            } else if is_active {
                ctx.set_source_rgba(0.24, 0.53, 0.97, (if is_hovered { 0.94 } else { 0.82 }) * alpha);
                let _ = ctx.fill();
                ctx.set_source_rgba(1.0, 1.0, 1.0, 0.96 * alpha);
            } else {
                ctx.set_source_rgba(
                    fg_main[0],
                    fg_main[1],
                    fg_main[2],
                    (if is_hovered { 0.14 } else { 0.07 }) * alpha,
                );
                let _ = ctx.fill();
                ctx.set_source_rgba(fg_muted[0], fg_muted[1], fg_muted[2], 0.92 * alpha);
            }

            if let Ok(ext) = ctx.text_extents(label) {
                ctx.move_to(chip_x + (chip_w - ext.width()) * 0.5, chip_y + 17.5);
                let _ = ctx.show_text(label);
            }
        }

        // Recorte para el área desplazable de resultados
        let content_top = cap_y + RESULTS_TOP;
        let content_h = (cap_h - RESULTS_TOP - 12.0).max(0.0);
        ctx.rectangle(cap_x + 10.0, content_top, cap_w - 20.0, content_h);
        ctx.clip();

        if self.mode == CanopyMode::Applications {
            let (suggested, all) = self.applications_grid_entries();
            if suggested.is_empty() && all.is_empty() {
                draw_empty_state(
                    ctx,
                    cap_x + cap_w * 0.5,
                    content_top + content_h * 0.48,
                    t("compositor.canopy.no_results"),
                    fg_muted,
                    alpha,
                );
            } else {
                let col_w = (cap_w - APPS_GRID_MARGIN_X * 2.0) / APPS_GRID_COLS as f64;
                let icon_sz = f64::from(APPS_ICON_SIZE);
                let draw_cell = |this: &mut Self, app: &AppEntry, col: usize, cell_y: f64| {
                    if cell_y + APPS_CELL_H < content_top || cell_y > content_top + content_h {
                        return;
                    }
                    let cell_x = cap_x + APPS_GRID_MARGIN_X + col as f64 * col_w;
                    let icon_cx = cell_x + col_w * 0.5;
                    let icon_cy = cell_y + 31.0;

                    // Sombra sutil de elevación solo bajo la silueta del icono (sin recuadro al pasar el cursor).
                    let icon_r = icon_sz * (22.0 / 48.0);
                    path_squircle_rect(
                        ctx,
                        icon_cx - icon_sz * 0.5,
                        icon_cy - icon_sz * 0.5 + 2.0,
                        icon_sz,
                        icon_sz,
                        icon_r,
                    );
                    ctx.set_source_rgba(0.0, 0.0, 0.0, (if is_dark { 0.24 } else { 0.13 }) * alpha);
                    let _ = ctx.fill();

                    this.draw_app_icon(
                        ctx,
                        &app.icon,
                        &app.name,
                        icon_cx,
                        icon_cy,
                        (APPS_ICON_SIZE, icon_sz),
                        alpha,
                    );

                    ctx.select_font_face(
                        "Inter",
                        cairo::FontSlant::Normal,
                        cairo::FontWeight::Normal,
                    );
                    ctx.set_font_size(11.5);
                    ctx.set_source_rgba(fg_main[0], fg_main[1], fg_main[2], 0.92 * alpha);
                    let label = truncate_str(&app.name, 13);
                    if let Ok(ext) = ctx.text_extents(&label) {
                        ctx.move_to(icon_cx - ext.width() * 0.5, cell_y + 73.0);
                        let _ = ctx.show_text(&label);
                    }
                };

                if !suggested.is_empty() {
                    let row_y = content_top - self.scroll_offset;
                    for (col, app) in suggested.iter().enumerate() {
                        draw_cell(self, app, col, row_y);
                    }
                    let div_y = content_top + APPS_CELL_H + APPS_SUGGESTED_DIVIDER_H * 0.5 - self.scroll_offset;
                    if div_y >= content_top && div_y <= content_top + content_h {
                        ctx.set_source_rgba(
                            fg_main[0],
                            fg_main[1],
                            fg_main[2],
                            (if is_dark { 0.14 } else { 0.12 }) * alpha,
                        );
                        ctx.set_line_width(1.0);
                        ctx.move_to(cap_x + 22.0, div_y);
                        ctx.line_to(cap_x + cap_w - 22.0, div_y);
                        let _ = ctx.stroke();
                    }
                }

                let grid_y0 = if suggested.is_empty() {
                    content_top - self.scroll_offset
                } else {
                    content_top + APPS_CELL_H + APPS_SUGGESTED_DIVIDER_H - self.scroll_offset
                };
                for (idx, app) in all.iter().enumerate() {
                    let col = idx % APPS_GRID_COLS;
                    let row = idx / APPS_GRID_COLS;
                    draw_cell(self, app, col, grid_y0 + row as f64 * APPS_CELL_H);
                }

                // Barra de desplazamiento fina estilo macOS en el borde derecho
                let total_h = apps_total_height(suggested.len(), all.len());
                let max_scroll = (total_h - content_h).max(0.0);
                if max_scroll > 1.0 && content_h > 40.0 {
                    let track_pad = 6.0;
                    let track_h = (content_h - track_pad * 2.0).max(24.0);
                    let thumb_h = (track_h * (content_h / total_h)).clamp(28.0, track_h);
                    let progress = (self.scroll_offset / max_scroll).clamp(0.0, 1.0);
                    let thumb_y = content_top + track_pad + (track_h - thumb_h) * progress;
                    let thumb_w = 5.0;
                    let thumb_x = cap_x + cap_w - 13.0;
                    path_squircle_rect(ctx, thumb_x, thumb_y, thumb_w, thumb_h, thumb_w * 0.5);
                    ctx.set_source_rgba(
                        fg_main[0],
                        fg_main[1],
                        fg_main[2],
                        (if is_dark { 0.30 } else { 0.28 }) * alpha,
                    );
                    let _ = ctx.fill();
                }
            }
        } else {
            let rows = self.current_rows();
            if rows.is_empty() && self.files.pending() {
                // Todavía se está buscando.
            } else if rows.is_empty() {
                draw_empty_state(
                    ctx,
                    cap_x + cap_w * 0.5,
                    content_top + content_h * 0.48,
                    t("compositor.canopy.no_results"),
                    fg_muted,
                    alpha,
                );
            } else {
                let row_h = ROW_H;
                for (idx, row) in rows.iter().enumerate() {
                    let ry = content_top + idx as f64 * row_h - self.scroll_offset;
                    if ry + row_h < content_top || ry > content_top + content_h {
                        continue;
                    }
                    let rx = cap_x + 16.0;
                    let rw = cap_w - 32.0;

                    if idx == self.selected_index {
                        path_squircle_rect(ctx, rx, ry + 2.0, rw, row_h - 4.0, 15.0);
                        ctx.set_source_rgba(
                            0.24,
                            0.53,
                            0.97,
                            (if is_dark { 0.28 } else { 0.20 }) * alpha,
                        );
                        let _ = ctx.fill();
                    }

                    let icon_cx = rx + 28.0;
                    let icon_cy = ry + row_h * 0.5;
                    match &row.icon_kind {
                        RowIconKind::App(icon_name) => {
                            self.draw_app_icon(
                                ctx, icon_name, &row.title, icon_cx, icon_cy, (34, 34.0), alpha,
                            );
                        }
                        RowIconKind::Calculator => {
                            draw_badge_circle(
                                ctx,
                                icon_cx,
                                icon_cy,
                                17.0,
                                [0.95, 0.58, 0.16],
                                alpha,
                            );
                            ctx.set_font_size(15.0);
                            ctx.set_source_rgba(1.0, 1.0, 1.0, 0.96 * alpha);
                            ctx.move_to(icon_cx - 5.0, icon_cy + 5.0);
                            let _ = ctx.show_text("=");
                        }
                        RowIconKind::File(kind) => {
                            let color = match kind {
                                FileKind::Pdf => [0.86, 0.32, 0.30],
                                FileKind::Images => [0.56, 0.40, 0.84],
                                FileKind::Developer => [0.24, 0.62, 0.46],
                                FileKind::Spreadsheets => [0.30, 0.62, 0.36],
                                FileKind::Presentations => [0.88, 0.52, 0.24],
                                FileKind::Music => [0.86, 0.36, 0.52],
                                FileKind::Videos => [0.34, 0.42, 0.78],
                                FileKind::Documents => [0.30, 0.55, 0.88],
                                FileKind::Other => [0.48, 0.52, 0.58],
                            };
                            draw_badge_circle(ctx, icon_cx, icon_cy, 17.0, color, alpha);
                            draw_mode_button_icon(ctx, ICON_DOCUMENT, icon_cx, icon_cy, [1.0; 3], alpha);
                        }
                        RowIconKind::Folder => {
                            draw_badge_circle(ctx, icon_cx, icon_cy, 17.0, [0.26, 0.56, 0.96], alpha);
                            draw_mode_button_icon(ctx, 1, icon_cx, icon_cy, [1.0; 3], alpha);
                        }
                        RowIconKind::Action => {
                            draw_badge_circle(ctx, icon_cx, icon_cy, 17.0, [0.88, 0.32, 0.54], alpha);
                            draw_mode_button_icon(ctx, 2, icon_cx, icon_cy, [1.0; 3], alpha);
                        }
                        RowIconKind::Menu => {
                            draw_badge_circle(ctx, icon_cx, icon_cy, 17.0, [0.44, 0.48, 0.56], alpha);
                            draw_mode_button_icon(ctx, ICON_MENU, icon_cx, icon_cy, [1.0; 3], alpha);
                        }
                        RowIconKind::Web => {
                            draw_badge_circle(ctx, icon_cx, icon_cy, 17.0, [0.22, 0.60, 0.72], alpha);
                            draw_mode_button_icon(ctx, ICON_GLOBE, icon_cx, icon_cy, [1.0; 3], alpha);
                        }
                        RowIconKind::Assistant => {
                            draw_badge_circle(ctx, icon_cx, icon_cy, 17.0, [0.52, 0.42, 0.72], alpha);
                            draw_mode_button_icon(ctx, ICON_SPARKLE, icon_cx, icon_cy, [1.0; 3], alpha);
                        }
                        RowIconKind::Clipboard => {
                            draw_badge_circle(
                                ctx,
                                icon_cx,
                                icon_cy,
                                17.0,
                                [0.35, 0.62, 0.85],
                                alpha,
                            );
                            draw_mode_button_icon(ctx, 3, icon_cx, icon_cy, [1.0, 1.0, 1.0], alpha);
                        }
                    }

                    // A la derecha, qué es; en el elegido, sus teclas rápidas; y en los demás, si las tienen.
                    let chosen = idx == self.selected_index;
                    let keys = self
                        .keys_pill_text(row)
                        .filter(|_| chosen || row.target.as_ref().is_some_and(|target| self.quick_keys.of(target).is_some()));
                    let editing = keys.as_ref().is_some_and(|(_, editing)| *editing);
                    let pill = keys.map_or_else(|| row.badge.clone(), |(text, _)| text);
                    let mut right = rx + rw - 10.0;
                    if !pill.is_empty() || editing {
                        let col = if editing { fg_main } else { fg_muted };
                        right -= draw_row_pill(ctx, (right, ry + row_h * 0.5), &pill, editing, col, is_dark) + 10.0;
                    }

                    let text_x = rx + 56.0;
                    ctx.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
                    ctx.set_font_size(14.5);
                    ctx.set_source_rgba(fg_main[0], fg_main[1], fg_main[2], 0.96 * alpha);
                    ctx.move_to(text_x, ry + 24.0);
                    let _ = ctx.show_text(&fit_text(ctx, &row.title, right - text_x));

                    ctx.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
                    ctx.set_font_size(12.0);
                    ctx.set_source_rgba(fg_muted[0], fg_muted[1], fg_muted[2], 0.82 * alpha);
                    ctx.move_to(text_x, ry + 42.0);
                    let _ = ctx.show_text(&fit_text(ctx, &row.subtitle, right - text_x));
                }
            }
        }

        ctx.restore().ok();
    }

    /// Dibuja el icono a tamaño `size` a partir de su versión de `load_size` px.
    #[allow(clippy::too_many_arguments)]
    fn draw_app_icon(
        &mut self,
        ctx: &Context,
        icon_name: &str,
        app_name: &str,
        cx: f64,
        cy: f64,
        (load_size, size): (i32, f64),
        alpha: f64,
    ) {
        let icon = self.loader.icon(icon_name, load_size);
        if matches!(icon, Icon::Pending) {
            // Un hueco hasta que llegue: las iniciales de abajo son para las apps sin icono.
            return;
        }
        if let Icon::Ready(surf) = &icon {
            let sw = surf.width() as f64;
            let sh = surf.height() as f64;
            if sw > 0.0 && sh > 0.0 {
                ctx.save().ok();
                ctx.translate(cx - size * 0.5, cy - size * 0.5);
                ctx.scale(size / sw, size / sh);
                let _ = ctx.set_source_surface(surf, 0.0, 0.0);
                let _ = ctx.paint_with_alpha(alpha);
                ctx.restore().ok();
                return;
            }
        }

        // Icono vectorial de respaldo con las iniciales de la aplicación
        let hash = app_name.bytes().fold(0u32, |acc, b| {
            acc.wrapping_mul(31).wrapping_add(u32::from(b))
        });
        let palette = [
            [0.22, 0.52, 0.96],
            [0.54, 0.34, 0.92],
            [0.18, 0.68, 0.52],
            [0.92, 0.46, 0.22],
            [0.86, 0.28, 0.48],
        ];
        let col = palette[(hash as usize) % palette.len()];
        path_squircle_rect(
            ctx,
            cx - size * 0.44,
            cy - size * 0.44,
            size * 0.88,
            size * 0.88,
            size * 0.24,
        );
        ctx.set_source_rgba(col[0], col[1], col[2], 0.92 * alpha);
        let _ = ctx.fill();

        let initial = app_name
            .chars()
            .find(|c| c.is_alphanumeric())
            .unwrap_or('A')
            .to_uppercase()
            .to_string();
        ctx.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        ctx.set_font_size(size * 0.42);
        ctx.set_source_rgba(1.0, 1.0, 1.0, 0.96 * alpha);
        if let Ok(ext) = ctx.text_extents(&initial) {
            ctx.move_to(cx - ext.width() * 0.5, cy + ext.height() * 0.36);
            let _ = ctx.show_text(&initial);
        }
    }
}

trait CairoDestOutExt {
    fn destination_out_operator() -> Operator;
}

fn draw_poof_smoke_cloud(ctx: &Context, center: f64, t: f64) {
    let t = t.clamp(0.0, 1.0);
    let ease_out = 1.0 - (1.0 - t).powi(3);

    // 1. Núcleo central de nube durante el estallido inicial
    if t < 0.62 {
        let core_t = (t / 0.62).clamp(0.0, 1.0);
        let core_r = 12.0 + 22.0 * (1.0 - (1.0 - core_t).powi(2));
        let core_alpha = (1.0 - core_t.powf(1.4)) * 0.88;
        let grad = RadialGradient::new(center - 3.0, center - 3.0, 2.0, center, center, core_r);
        grad.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, core_alpha);
        grad.add_color_stop_rgba(0.62, 0.93, 0.95, 0.98, core_alpha * 0.78);
        grad.add_color_stop_rgba(1.0, 0.78, 0.82, 0.88, 0.0);
        ctx.new_sub_path();
        ctx.arc(center, center, core_r, 0.0, TAU);
        let _ = ctx.set_source(&grad);
        let _ = ctx.fill();
    }

    // 2. Motas secundarias exteriores que se dispersan rápido
    const MOTES: [(f64, f64, f64, f64); 6] = [
        (0.42, 8.0, 48.0, 8.5),
        (1.48, 7.0, 44.0, 7.5),
        (2.52, 8.0, 47.0, 8.0),
        (3.58, 7.0, 45.0, 7.5),
        (4.62, 8.0, 49.0, 8.5),
        (5.68, 7.0, 43.0, 7.0),
    ];
    for (angle, start_d, max_d, max_r) in MOTES {
        let d = start_d + (max_d - start_d) * (1.0 - (1.0 - t).powi(4));
        let r = (max_r * (1.0 - t * 0.65)).max(1.0);
        let alpha = ((t / 0.10).clamp(0.0, 1.0) * (1.0 - t).powf(1.8)).clamp(0.0, 1.0) * 0.75;
        let mx = center + angle.cos() * d;
        let my = center + angle.sin() * d;
        let grad = RadialGradient::new(mx, my, 0.5, mx, my, r);
        grad.add_color_stop_rgba(0.0, 0.98, 0.99, 1.0, alpha);
        grad.add_color_stop_rgba(0.7, 0.86, 0.89, 0.94, alpha * 0.5);
        grad.add_color_stop_rgba(1.0, 0.78, 0.82, 0.88, 0.0);
        ctx.new_sub_path();
        ctx.arc(mx, my, r, 0.0, TAU);
        let _ = ctx.set_source(&grad);
        let _ = ctx.fill();
    }

    // 3. 8 lóbulos principales de nube estilo macOS "Poof"
    const PUFFS: [(f64, f64, f64, f64); 8] = [
        (0.00, 6.0, 33.0, 20.0),
        (0.78, 5.0, 29.0, 17.5),
        (1.57, 6.0, 31.0, 19.0),
        (2.35, 5.0, 35.0, 20.5),
        (3.14, 6.0, 32.0, 19.0),
        (3.92, 5.0, 30.0, 18.0),
        (4.71, 6.0, 34.0, 20.0),
        (5.50, 5.0, 28.0, 17.0),
    ];
    for (angle, start_d, max_d, max_r) in PUFFS {
        let d = start_d + (max_d - start_d) * ease_out;
        let grow = (t / 0.26).clamp(0.0, 1.0).sqrt();
        let shrink = 1.0 - 0.36 * ((t - 0.34).max(0.0) / 0.66).powi(2);
        let r = (max_r * grow * shrink).max(1.0);
        let puff_alpha = ((t / 0.10).clamp(0.0, 1.0)
            * (1.0 - ((t - 0.16).max(0.0) / 0.84).powf(1.55)))
        .clamp(0.0, 1.0)
            * 0.94;

        let px = center + angle.cos() * d;
        let py = center + angle.sin() * d;
        let grad = RadialGradient::new(px - r * 0.24, py - r * 0.24, r * 0.08, px, py, r);
        grad.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, puff_alpha);
        grad.add_color_stop_rgba(0.54, 0.94, 0.96, 0.99, puff_alpha * 0.88);
        grad.add_color_stop_rgba(0.82, 0.78, 0.82, 0.89, puff_alpha * 0.46);
        grad.add_color_stop_rgba(1.0, 0.68, 0.73, 0.82, 0.0);

        ctx.new_sub_path();
        ctx.arc(px, py, r, 0.0, TAU);
        let _ = ctx.set_source(&grad);
        let _ = ctx.fill();
    }
}

impl CairoDestOutExt for Operator {
    fn destination_out_operator() -> Operator {
        Operator::DestOut
    }
}

fn path_rounded_rect(ctx: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let right = x + w;
    let bottom = y + h;
    ctx.new_sub_path();
    ctx.arc(right - r, y + r, r, -FRAC_PI_2, 0.0);
    ctx.arc(right - r, bottom - r, r, 0.0, FRAC_PI_2);
    ctx.arc(x + r, bottom - r, r, FRAC_PI_2, PI);
    ctx.arc(x + r, y + r, r, PI, 3.0 * FRAC_PI_2);
    ctx.close_path();
}

/// Traza un rectángulo con esquinas superelípticas (squircle macOS continuo).
/// Cuando `exponent == 2.0` equivale a arcos circulares; cuando `exponent == 4.2` produce un squircle puro.
pub(crate) fn path_superellipse_rect(ctx: &Context, x: f64, y: f64, w: f64, h: f64, r: f64, exponent: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.0 {
        ctx.rectangle(x, y, w.max(0.0), h.max(0.0));
        return;
    }
    if (exponent - 2.0).abs() < 0.02 {
        path_rounded_rect(ctx, x, y, w, h, r);
        return;
    }

    let power = 2.0 / exponent.max(2.0);
    let steps = 24usize;
    let right = x + w;
    let bottom = y + h;

    ctx.new_sub_path();
    // Esquina superior derecha: (right - r, y) -> (right, y + r)
    for i in 0..=steps {
        let t = (i as f64 / steps as f64) * FRAC_PI_2;
        let px = (right - r) + r * t.sin().powf(power);
        let py = (y + r) - r * t.cos().powf(power);
        if i == 0 {
            ctx.move_to(px, py);
        } else {
            ctx.line_to(px, py);
        }
    }
    // Esquina inferior derecha: (right, bottom - r) -> (right - r, bottom)
    for i in 0..=steps {
        let t = (i as f64 / steps as f64) * FRAC_PI_2;
        let px = (right - r) + r * t.cos().powf(power);
        let py = (bottom - r) + r * t.sin().powf(power);
        ctx.line_to(px, py);
    }
    // Esquina inferior izquierda: (x + r, bottom) -> (x, bottom - r)
    for i in 0..=steps {
        let t = (i as f64 / steps as f64) * FRAC_PI_2;
        let px = (x + r) - r * t.sin().powf(power);
        let py = (bottom - r) + r * t.cos().powf(power);
        ctx.line_to(px, py);
    }
    // Esquina superior izquierda: (x, y + r) -> (x + r, y)
    for i in 0..=steps {
        let t = (i as f64 / steps as f64) * FRAC_PI_2;
        let px = (x + r) - r * t.cos().powf(power);
        let py = (y + r) - r * t.sin().powf(power);
        ctx.line_to(px, py);
    }
    ctx.close_path();
}

fn apps_total_height(suggested_len: usize, all_len: usize) -> f64 {
    let grid_rows = all_len.div_ceil(APPS_GRID_COLS) as f64;
    if suggested_len > 0 {
        APPS_CELL_H + APPS_SUGGESTED_DIVIDER_H + grid_rows * APPS_CELL_H
    } else {
        grid_rows * APPS_CELL_H
    }
}

fn apps_entry_top(index: usize, suggested_len: usize) -> f64 {
    if suggested_len > 0 {
        if index < suggested_len {
            0.0
        } else {
            let grid_row = (index - suggested_len) / APPS_GRID_COLS;
            APPS_CELL_H + APPS_SUGGESTED_DIVIDER_H + grid_row as f64 * APPS_CELL_H
        }
    } else {
        (index / APPS_GRID_COLS) as f64 * APPS_CELL_H
    }
}

fn apps_hit_index(
    rel_x: f64,
    rel_y: f64,
    col_w: f64,
    suggested_len: usize,
    all_len: usize,
) -> Option<usize> {
    if rel_x < 0.0 || rel_y < 0.0 || col_w <= 0.0 {
        return None;
    }
    let col = (rel_x / col_w).floor();
    if !(0.0..APPS_GRID_COLS as f64).contains(&col) {
        return None;
    }
    let col = col as usize;
    if suggested_len > 0 {
        if rel_y < APPS_CELL_H {
            return (col < suggested_len).then_some(col);
        }
        if rel_y < APPS_CELL_H + APPS_SUGGESTED_DIVIDER_H {
            return None;
        }
        let grid_row = ((rel_y - APPS_CELL_H - APPS_SUGGESTED_DIVIDER_H) / APPS_CELL_H).floor() as usize;
        let idx = grid_row * APPS_GRID_COLS + col;
        return (idx < all_len).then_some(suggested_len + idx);
    }
    let grid_row = (rel_y / APPS_CELL_H).floor() as usize;
    let idx = grid_row * APPS_GRID_COLS + col;
    (idx < all_len).then_some(idx)
}

fn path_squircle_rect(ctx: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    path_superellipse_rect(ctx, x, y, w, h, r, SQUIRCLE_EXPONENT);
}

/// Traza la silueta principal de Canopy interpolando suavemente desde cápsula semicircular
/// (`expand_t == 0.0`, `exponent = 2.0`) hasta tarjeta squircle macOS (`expand_t > 0.0`, `exponent = 4.2`).
fn path_card_shape(ctx: &Context, x: f64, y: f64, w: f64, h: f64, r: f64, expand_t: f64) {
    let t = expand_t.clamp(0.0, 1.0);
    let exponent = 2.0 + (SQUIRCLE_EXPONENT - 2.0) * t;
    path_superellipse_rect(ctx, x, y, w, h, r, exponent);
}

#[allow(clippy::too_many_arguments)]
fn draw_soft_drop_shadow(
    ctx: &Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    r: f64,
    expand_t: f64,
    is_dark: bool,
) {
    let base_alpha = if is_dark { 0.055 } else { 0.036 };
    for i in 1..=5 {
        let spread = i as f64 * 3.2;
        let offset_y = i as f64 * 1.4;
        path_card_shape(
            ctx,
            x - spread,
            y - spread * 0.65 + offset_y,
            w + spread * 2.0,
            h + spread * 1.65,
            r + spread,
            expand_t,
        );
        ctx.set_source_rgba(0.0, 0.0, 0.0, base_alpha * (6 - i) as f64 / 5.0);
        let _ = ctx.fill();
    }
}

fn draw_soft_circle_shadow(ctx: &Context, cx: f64, cy: f64, r: f64, vis: f64, is_dark: bool) {
    let base_alpha = (if is_dark { 0.05 } else { 0.032 }) * vis;
    for i in 1..=4 {
        let spread = i as f64 * 2.6;
        ctx.new_sub_path();
        ctx.arc(cx, cy + i as f64 * 1.2, r + spread, 0.0, TAU);
        ctx.set_source_rgba(0.0, 0.0, 0.0, base_alpha * (5 - i) as f64 / 4.0);
        let _ = ctx.fill();
    }
}

fn draw_magnifying_glass(ctx: &Context, cx: f64, cy: f64, col: [f64; 3], alpha: f64) {
    ctx.save().ok();
    ctx.set_source_rgba(col[0], col[1], col[2], alpha);
    ctx.set_line_width(2.0);
    ctx.set_line_cap(cairo::LineCap::Round);
    ctx.new_sub_path();
    ctx.arc(cx - 1.5, cy - 1.5, 6.5, 0.0, TAU);
    let _ = ctx.stroke();
    ctx.move_to(cx + 3.4, cy + 3.4);
    ctx.line_to(cx + 8.0, cy + 8.0);
    let _ = ctx.stroke();
    ctx.restore().ok();
}

/// Los que no son de ningún botón de [`draw_mode_button_icon`].
const ICON_DOCUMENT: usize = 10;
const ICON_GLOBE: usize = 11;
const ICON_MENU: usize = 12;
const ICON_SPARKLE: usize = 13;

fn draw_mode_button_icon(ctx: &Context, index: usize, cx: f64, cy: f64, col: [f64; 3], alpha: f64) {
    ctx.save().ok();
    ctx.set_source_rgba(col[0], col[1], col[2], 0.92 * alpha);
    ctx.set_line_width(1.7);
    ctx.set_line_cap(cairo::LineCap::Round);
    ctx.set_line_join(cairo::LineJoin::Round);

    match index {
        0 => {
            // Applications: cuadrícula de 4 squircles
            for (dx, dy) in [(-4.8, -4.8), (4.8, -4.8), (-4.8, 4.8), (4.8, 4.8)] {
                path_rounded_rect(ctx, cx + dx - 3.3, cy + dy - 3.3, 6.6, 6.6, 2.0);
                let _ = ctx.stroke();
            }
        }
        1 => {
            // Files: icono de carpeta macOS
            path_rounded_rect(ctx, cx - 8.5, cy - 5.5, 17.0, 12.0, 2.5);
            let _ = ctx.stroke();
            ctx.move_to(cx - 8.0, cy - 3.0);
            ctx.line_to(cx - 2.0, cy - 3.0);
            ctx.line_to(cx, cy - 5.5);
            let _ = ctx.stroke();
        }
        2 => {
            // Actions / Shortcuts: rayo / comando rápido
            ctx.new_path();
            ctx.move_to(cx + 1.5, cy - 8.0);
            ctx.line_to(cx - 5.5, cy + 1.0);
            ctx.line_to(cx + 0.5, cy + 1.0);
            ctx.line_to(cx - 1.5, cy + 8.0);
            ctx.line_to(cx + 5.5, cy - 1.0);
            ctx.line_to(cx - 0.5, cy - 1.0);
            ctx.close_path();
            let _ = ctx.stroke();
        }
        ICON_DOCUMENT => {
            // Hoja con la esquina doblada y dos renglones
            ctx.new_path();
            ctx.move_to(cx + 1.5, cy - 7.5);
            ctx.line_to(cx - 5.5, cy - 7.5);
            ctx.line_to(cx - 5.5, cy + 7.5);
            ctx.line_to(cx + 5.5, cy + 7.5);
            ctx.line_to(cx + 5.5, cy - 3.5);
            ctx.line_to(cx + 1.5, cy - 7.5);
            ctx.line_to(cx + 1.5, cy - 3.5);
            ctx.line_to(cx + 5.5, cy - 3.5);
            for y in [0.8, 4.0] {
                ctx.move_to(cx - 2.6, cy + y);
                ctx.line_to(cx + 2.6, cy + y);
            }
            let _ = ctx.stroke();
        }
        ICON_GLOBE => {
            // Círculo, ecuador y un meridiano ovalado
            ctx.new_path();
            ctx.arc(cx, cy, 7.6, 0.0, TAU);
            ctx.move_to(cx - 7.6, cy);
            ctx.line_to(cx + 7.6, cy);
            ctx.move_to(cx, cy - 7.6);
            ctx.curve_to(cx + 4.6, cy - 4.0, cx + 4.6, cy + 4.0, cx, cy + 7.6);
            ctx.curve_to(cx - 4.6, cy + 4.0, cx - 4.6, cy - 4.0, cx, cy - 7.6);
            let _ = ctx.stroke();
        }
        ICON_SPARKLE => {
            // Destello de cuatro puntas, con otro pequeño al lado
            for (x, y, r) in [(cx - 1.4, cy + 1.2, 6.8), (cx + 6.0, cy - 5.6, 2.8)] {
                let near = r * 0.16;
                ctx.move_to(x, y - r);
                ctx.curve_to(x + near, y - near, x + near, y - near, x + r, y);
                ctx.curve_to(x + near, y + near, x + near, y + near, x, y + r);
                ctx.curve_to(x - near, y + near, x - near, y + near, x - r, y);
                ctx.curve_to(x - near, y - near, x - near, y - near, x, y - r);
                ctx.close_path();
            }
            let _ = ctx.fill();
        }
        ICON_MENU => {
            // Menú desplegado, con el primer elemento elegido
            path_rounded_rect(ctx, cx - 6.5, cy - 7.0, 13.0, 14.0, 2.6);
            let _ = ctx.stroke();
            for (y, half) in [(-3.0, 3.2), (0.2, 3.2), (3.4, 1.8)] {
                ctx.move_to(cx - 3.2, cy + y);
                ctx.line_to(cx - 3.2 + half * 2.0, cy + y);
            }
            let _ = ctx.stroke();
        }
        _ => {
            // Clipboard: portapapeles con clip superior
            path_rounded_rect(ctx, cx - 6.5, cy - 6.5, 13.0, 14.5, 2.4);
            let _ = ctx.stroke();
            path_rounded_rect(ctx, cx - 3.5, cy - 8.2, 7.0, 3.2, 1.2);
            let _ = ctx.fill();
        }
    }
    ctx.restore().ok();
}

/// Icono de un botón que aparece enfocándose: `t` de `0` (invisible y borroso) a `1` (nítido).
fn draw_focusing_icon(ctx: &Context, index: usize, (cx, cy): (f64, f64), col: [f64; 3], t: f64, scale: f64) {
    let sigma = ICON_BLUR * (1.0 - t).powf(1.5) * scale;
    let alpha = t * t * (3.0 - 2.0 * t);
    if sigma < 0.4 {
        draw_mode_button_icon(ctx, index, cx, cy, col, alpha);
        return;
    }
    let half = ((12.0 + ICON_BLUR * 3.0) * scale).ceil();
    let side = half as i32 * 2;
    let Ok(mut surface) = ImageSurface::create(Format::A8, side, side) else {
        return;
    };
    if let Ok(icon) = Context::new(&surface) {
        icon.translate(half, half);
        icon.scale(scale, scale);
        draw_mode_button_icon(&icon, index, 0.0, 0.0, [0.0; 3], 1.0);
    }
    surface.flush();
    let stride = surface.stride() as usize;
    if let Ok(mut data) = surface.data() {
        blur_alpha(&mut data, side as usize, side as usize, stride, sigma);
    }
    ctx.save().ok();
    ctx.translate(cx, cy);
    ctx.scale(1.0 / scale, 1.0 / scale);
    ctx.set_source_rgba(col[0], col[1], col[2], alpha);
    let _ = ctx.mask_surface(&surface, -half, -half);
    ctx.restore().ok();
}

/// Desenfoque gaussiano de un canal, aproximado con tres medias móviles por eje.
fn blur_alpha(data: &mut [u8], w: usize, h: usize, stride: usize, sigma: f64) {
    let radius = ((((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) * 0.5).round() as usize).max(1);
    let mut line = vec![0u32; w.max(h)];
    let mut pass = |data: &mut [u8], start: usize, step: usize, len: usize| {
        for (i, v) in line[..len].iter_mut().enumerate() {
            *v = data[start + i * step] as u32;
        }
        let window = 2 * radius as u32 + 1;
        let mut sum: u32 = line[..len.min(radius)].iter().sum();
        for i in 0..len {
            sum += if i + radius < len { line[i + radius] } else { 0 };
            data[start + i * step] = ((sum + window / 2) / window) as u8;
            sum -= if i >= radius { line[i - radius] } else { 0 };
        }
    };
    for _ in 0..3 {
        for y in 0..h {
            pass(data, y * stride, 1, w);
        }
        for x in 0..w {
            pass(data, x, stride, h);
        }
    }
}

fn shape_center(shape: &CanopyShape) -> [f32; 2] {
    let [x, y, w, h] = shape.card;
    [x + w * 0.5, y + h * 0.5]
}

/// La misma forma, `k` veces mayor alrededor del centro de la barra o la tarjeta.
fn grown(shape: CanopyShape, k: f32) -> CanopyShape {
    if k == 1.0 {
        return shape;
    }
    let [cx, cy] = shape_center(&shape);
    let [x, y, w, h] = shape.card;
    CanopyShape {
        card: [cx + (x - cx) * k, cy + (y - cy) * k, w * k, h * k],
        radius: shape.radius * k,
        lens_radius: shape.lens_radius * k,
        buttons: shape.buttons.map(|b| b.map(|[x, y, r]| [cx + (x - cx) * k, cy + (y - cy) * k, r * k])),
        ..shape
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_shortcut_pill(
    ctx: &Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    text: &str,
    col: [f64; 3],
    is_dark: bool,
) {
    path_squircle_rect(ctx, x, y, w, h, h * 0.38);
    ctx.set_source_rgba(col[0], col[1], col[2], if is_dark { 0.16 } else { 0.14 });
    let _ = ctx.fill();

    ctx.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    ctx.set_font_size(11.5);
    ctx.set_source_rgba(col[0], col[1], col[2], 0.92);
    if let Ok(ext) = ctx.text_extents(text) {
        ctx.move_to(x + (w - ext.width()) * 0.5, y + h * 0.5 + 4.2);
        let _ = ctx.show_text(text);
    }
}

/// Etiqueta de un resultado, con su borde derecho en `right`. Devuelve lo que ocupa. Con `editing` se están
/// escribiendo sus teclas rápidas: lleva cursor y, vacía, lo que hay que hacer.
fn draw_row_pill(ctx: &Context, (right, cy): (f64, f64), text: &str, editing: bool, col: [f64; 3], is_dark: bool) -> f64 {
    const H: f64 = 22.0;
    ctx.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    ctx.set_font_size(11.5);
    let advance = |text: &str| ctx.text_extents(text).map_or(0.0, |ext| ext.x_advance());
    let hint = t("compositor.canopy.type_quick_keys");
    let shown = if editing && text.is_empty() { hint } else { text };
    let w = (advance(shown) + if editing { 24.0 } else { 18.0 }).max(40.0);
    let x = right - w;
    path_squircle_rect(ctx, x, cy - H * 0.5, w, H, H * 0.38);
    ctx.set_source_rgba(col[0], col[1], col[2], if is_dark { 0.16 } else { 0.14 });
    let _ = ctx.fill();
    let text_x = if editing { x + 11.0 } else { x + (w - advance(shown)) * 0.5 };
    ctx.set_source_rgba(col[0], col[1], col[2], if shown == text { 0.92 } else { 0.5 });
    ctx.move_to(text_x, cy + 4.2);
    let _ = ctx.show_text(shown);
    if editing {
        let caret = text_x + if text.is_empty() { -2.5 } else { advance(text) + 1.5 };
        let (red, green, blue) = malus_de_common::config::load_accent_color();
        ctx.set_source_rgba(red, green, blue, 0.92);
        ctx.set_line_width(1.6);
        ctx.move_to(caret, cy - 6.5);
        ctx.line_to(caret, cy + 6.5);
        let _ = ctx.stroke();
    }
    w
}

/// El texto, recortado con puntos suspensivos si no cabe en `width` con la letra que haya puesta.
fn fit_text(ctx: &Context, text: &str, width: f64) -> String {
    let advance = |text: &str| ctx.text_extents(text).map_or(0.0, |ext| ext.x_advance());
    // Un texto copiado puede ser larguísimo: de ahí no pasa nada que quepa.
    let mut shown: String = text.chars().take(160).collect();
    if shown.len() == text.len() && advance(&shown) <= width {
        return shown;
    }
    while !shown.is_empty() && advance(&format!("{shown}…")) > width {
        shown.pop();
    }
    format!("{}…", shown.trim_end())
}

#[allow(clippy::too_many_arguments)]
fn draw_template_pill(
    ctx: &Context,
    x: f64,
    center_y: f64,
    text: &str,
    has_value: bool,
    is_focused: bool,
    fg_main: [f64; 3],
    is_dark: bool,
) -> f64 {
    ctx.set_font_size(14.5);
    let text_w = ctx.text_extents(text).map(|e| e.width()).unwrap_or(50.0);
    let pill_w = (text_w + 20.0).max(68.0);
    let pill_h = 28.0;
    let pill_y = center_y - pill_h * 0.5;

    path_squircle_rect(ctx, x, pill_y, pill_w, pill_h, 9.0);
    if is_focused {
        ctx.set_source_rgba(0.24, 0.53, 0.97, if is_dark { 0.34 } else { 0.22 });
    } else {
        ctx.set_source_rgba(fg_main[0], fg_main[1], fg_main[2], 0.12);
    }
    let _ = ctx.fill_preserve();
    ctx.set_line_width(1.2);
    let (red, green, blue) = malus_de_common::config::load_accent_color();
    ctx.set_source_rgba(red, green, blue, if is_focused { 0.85 } else { 0.25 });
    let _ = ctx.stroke();

    ctx.set_source_rgba(
        fg_main[0],
        fg_main[1],
        fg_main[2],
        if has_value { 0.96 } else { 0.58 },
    );
    ctx.move_to(x + 10.0, center_y + 5.0);
    let _ = ctx.show_text(text);

    x + pill_w
}

fn draw_badge_circle(ctx: &Context, cx: f64, cy: f64, r: f64, rgb: [f64; 3], alpha: f64) {
    ctx.new_sub_path();
    ctx.arc(cx, cy, r, 0.0, TAU);
    ctx.set_source_rgba(rgb[0], rgb[1], rgb[2], 0.88 * alpha);
    let _ = ctx.fill();
}

fn draw_empty_state(
    ctx: &Context,
    cx: f64,
    cy: f64,
    message: &str,
    fg_muted: [f64; 3],
    alpha: f64,
) {
    ctx.select_font_face("Inter", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    ctx.set_font_size(15.0);
    ctx.set_source_rgba(fg_muted[0], fg_muted[1], fg_muted[2], 0.78 * alpha);
    if let Ok(ext) = ctx.text_extents(message) {
        ctx.move_to(cx - ext.width() * 0.5, cy);
        let _ = ctx.show_text(message);
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub(crate) fn load_icon_surface(icon_name: &str, target_size: i32) -> Option<ImageSurface> {
    load_icon_pixels(icon_name, target_size)?.into_surface()
}

pub(crate) fn load_icon_pixels(icon_name: &str, target_size: i32) -> Option<IconPixels> {
    load_icon_pixels_themed(icon_name, target_size, false)
}

pub(crate) fn load_icon_pixels_themed(
    icon_name: &str,
    target_size: i32,
    dark: bool,
) -> Option<IconPixels> {
    if icon_name.is_empty() || target_size <= 0 {
        return None;
    }
    let candidates = resolve_icon_candidates(icon_name);
    if candidates.is_empty() {
        tracing::debug!("Canopy: no se encontró archivo de icono para '{icon_name}'");
        return None;
    }
    // Decodificar al menos a 128 px para que `solid_tile` e `is_predominantly_light` analicen
    // el icono con la misma precisión que el Dock.
    let load_px = target_size.max(128);
    let mut pixbuf = None;
    for path in candidates {
        match gdk_pixbuf::Pixbuf::from_file_at_scale(&path, load_px, load_px, true) {
            Ok(pb) => {
                pixbuf = Some(pb);
                break;
            }
            Err(err) => {
                tracing::warn!(
                    "Canopy: error cargando icono '{}' desde {}: {}",
                    icon_name,
                    path.display(),
                    err
                );
            }
        }
    }
    let pixbuf = pixbuf?;
    let w = pixbuf.width();
    let h = pixbuf.height();
    let stride = pixbuf.rowstride() as usize;
    let n_channels = pixbuf.n_channels() as usize;
    let has_alpha = pixbuf.has_alpha();
    let pixels = unsafe { pixbuf.pixels() };

    let mut surface = ImageSurface::create(Format::ARgb32, target_size, target_size).ok()?;
    {
        let ctx = Context::new(&surface).ok()?;
        let s = f64::from(target_size);
        let radius = s * (22.0 / 48.0);
        ctx.save().ok()?;
        path_squircle_rect(&ctx, 0.0, 0.0, s, s, radius);
        if let Some(tile) = solid_tile(pixels, w as usize, h as usize, n_channels, stride, has_alpha)
        {
            let (tw, th) = (tile.width as i32, tile.height as i32);
            let bgra = if let Some(kind) = malus_de_common::icon_tile::dynamic_tile_kind(icon_name) {
                malus_de_common::icon_tile::style_dynamic_tile_bgra(kind, &tile.bgra, dark)
            } else {
                tile.bgra
            };
            let image =
                ImageSurface::create_for_data(bgra, Format::ARgb32, tw, th, tw * 4).ok()?;
            ctx.clip();
            ctx.scale(s / f64::from(tw), s / f64::from(th));
            ctx.set_source_surface(&image, 0.0, 0.0).ok()?;
            ctx.source().set_extend(cairo::Extend::Pad);
            ctx.source().set_filter(cairo::Filter::Good);
            ctx.paint().ok()?;
        } else {
            let predominantly_light = is_predominantly_light(
                pixels,
                w as usize,
                h as usize,
                n_channels,
                stride,
                has_alpha,
            );
            let paper = Paper::for_app_icon(icon_name, dark, predominantly_light);
            let fill = LinearGradient::new(0.0, 0.0, 0.0, s);
            for (at, [r, g, b, a]) in [0.0, 1.0].into_iter().zip(paper.fill) {
                fill.add_color_stop_rgba(at, r, g, b, a);
            }
            ctx.set_source(&fill).ok()?;
            ctx.fill_preserve().ok()?;
            if let Some(top) = paper.sheen {
                let sheen = LinearGradient::new(0.0, 0.0, 0.0, s);
                for (at, a) in [(0.0, top), (0.5, 0.04), (1.0, 0.0)] {
                    sheen.add_color_stop_rgba(at, 1.0, 1.0, 1.0, a);
                }
                ctx.set_source(&sheen).ok()?;
                ctx.fill_preserve().ok()?;
            }
            if let Some(alpha) = paper.border {
                ctx.set_source_rgba(1.0, 1.0, 1.0, alpha);
                ctx.set_line_width(1.0);
                ctx.stroke_preserve().ok()?;
            }
            ctx.new_path();

            let src_stride = Format::ARgb32.stride_for_width(w as u32).ok()? as usize;
            let mut premul = vec![0u8; src_stride * h as usize];
            for y in 0..h as usize {
                let src_row = &pixels[y * stride..];
                let dst_row = &mut premul[y * src_stride..];
                for x in 0..w as usize {
                    let r = src_row[x * n_channels] as u32;
                    let g = src_row[x * n_channels + 1] as u32;
                    let b = src_row[x * n_channels + 2] as u32;
                    let a = if has_alpha && n_channels >= 4 {
                        src_row[x * n_channels + 3] as u32
                    } else {
                        255
                    };
                    let di = x * 4;
                    dst_row[di] = ((b * a + 127) / 255) as u8;
                    dst_row[di + 1] = ((g * a + 127) / 255) as u8;
                    dst_row[di + 2] = ((r * a + 127) / 255) as u8;
                    dst_row[di + 3] = a as u8;
                }
            }
            let glyph_surf =
                ImageSurface::create_for_data(premul, Format::ARgb32, w, h, src_stride as i32)
                    .ok()?;
            let scale = s * 0.80 / f64::from(w.max(h).max(1));
            ctx.translate(
                (s - f64::from(w) * scale) * 0.5,
                (s - f64::from(h) * scale) * 0.5,
            );
            ctx.scale(scale, scale);
            ctx.set_source_surface(&glyph_surf, 0.0, 0.0).ok()?;
            ctx.source().set_filter(cairo::Filter::Good);
            ctx.paint().ok()?;
        }
        ctx.restore().ok()?;

        // Filo sutil de 1 px para separar baldosas claras sobre cristal claro.
        path_squircle_rect(&ctx, 0.5, 0.5, (s - 1.0).max(1.0), (s - 1.0).max(1.0), radius);
        if dark {
            ctx.set_source_rgba(1.0, 1.0, 1.0, 0.10);
        } else {
            ctx.set_source_rgba(0.0, 0.0, 0.0, 0.09);
        }
        ctx.set_line_width(1.0);
        let _ = ctx.stroke();
    }
    surface.flush();
    let dst_stride = surface.stride() as usize;
    let data = surface.data().ok()?.to_vec();
    Some(IconPixels { data, width: target_size, height: target_size, stride: dst_stride as i32 })
}

fn resolve_icon_candidates(icon_name: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let direct = Path::new(icon_name);
    if direct.is_absolute() && direct.is_file() {
        found.push(direct.to_path_buf());
        return found;
    }

    let mut bases = vec![
        PathBuf::from("/usr/share/icons/hicolor"),
        PathBuf::from("/usr/share/icons/Adwaita"),
        PathBuf::from("/var/lib/flatpak/exports/share/icons/hicolor"),
        PathBuf::from("/usr/local/share/icons/hicolor"),
    ];
    for dir in malus_de_common::paths::other_data_dirs() {
        bases.extend(["icons/hicolor", "icons/Adwaita"].map(|theme| dir.join(theme)));
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        bases.insert(0, home.join(".local/share/icons/hicolor"));
        bases.insert(
            1,
            home.join(".local/share/flatpak/exports/share/icons/hicolor"),
        );
    }

    let subdirs = [
        "scalable/apps",
        "128x128/apps",
        "64x64/apps",
        "48x48/apps",
        "256x256/apps",
    ];
    for base in &bases {
        for sub in &subdirs {
            for ext in ["svg", "png"] {
                let candidate = base.join(sub).join(format!("{icon_name}.{ext}"));
                if candidate.is_file() && !found.contains(&candidate) {
                    found.push(candidate);
                }
            }
        }
    }

    for ext in ["svg", "png"] {
        let pixmap = malus_de_common::paths::system_data_file(&format!("pixmaps/{icon_name}.{ext}"));
        found.extend(pixmap.filter(|p| !found.contains(p)));
    }
    found
}

struct BuiltinAction {
    /// Con el que la recuerdan el historial y las teclas rápidas: no cambia con el idioma.
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    category: &'static str,
    keywords: &'static [&'static str],
    action: ResultExecuteAction,
}

impl BuiltinAction {
    fn answers(&self, query: &str) -> bool {
        fold(self.title).contains(query)
            || word_starts_with(&fold(self.subtitle), query)
            || self.keywords.iter().any(|word| word_starts_with(&fold(word), query))
    }
}

fn app_row(app: &AppEntry) -> CanopyRowItem {
    CanopyRowItem {
        title: app.name.clone(),
        subtitle: if app.comment.is_empty() {
            t("compositor.canopy.app_subtitle_fallback").to_string()
        } else {
            app.comment.clone()
        },
        badge: t("compositor.canopy.badge_app").to_string(),
        icon_kind: RowIconKind::App(app.icon.clone()),
        action: ResultExecuteAction::LaunchDesktopApp {
            desktop_file: app.desktop_file.clone(),
            exec: app.exec.clone(),
        },
        target: Some(app.target()),
    }
}

/// `mixed`: entre resultados de otras clases, donde importa más que es una acción que de qué trata.
fn action_row(action: BuiltinAction, mixed: bool) -> CanopyRowItem {
    let badge = match action.category {
        _ if mixed => t("compositor.canopy.badge_action"),
        "system" => t("compositor.canopy.chip_system"),
        "quick_note" => t("compositor.canopy.chip_quick_note"),
        _ => t("compositor.canopy.chip_desktop"),
    };
    CanopyRowItem {
        title: action.title.to_string(),
        subtitle: action.subtitle.to_string(),
        badge: badge.to_string(),
        icon_kind: RowIconKind::Action,
        action: action.action,
        target: Some(format!("action:{}", action.id)),
    }
}

fn note_row(note: &CanopyNote) -> CanopyRowItem {
    let title = if note.title.is_empty() {
        t("notes.menu_new").to_string()
    } else {
        note.title.clone()
    };
    let subtitle = if note.locked {
        t("notes.locked").to_string()
    } else if !note.summary.is_empty() {
        note.summary.clone()
    } else {
        note.folder.clone()
    };
    CanopyRowItem {
        title,
        subtitle,
        badge: t("notes.app_name").to_string(),
        icon_kind: RowIconKind::App("dev.malus.Notes".to_string()),
        action: ResultExecuteAction::OpenNote(note.id.clone()),
        target: Some(format!("note:{}", note.id)),
    }
}

fn file_row(file: &FileEntry) -> CanopyRowItem {
    let path = file.path.display();
    CanopyRowItem {
        title: file.name.clone(),
        subtitle: file.folder.clone(),
        badge: if file.is_dir { t("compositor.canopy.badge_folder").to_string() } else { file.extension.to_uppercase() },
        icon_kind: if file.is_dir { RowIconKind::Folder } else { RowIconKind::File(FileKind::of(&file.extension)) },
        action: ResultExecuteAction::OpenFile(file.path.clone()),
        target: Some(if file.is_dir { format!("file:{path}/") } else { format!("file:{path}") }),
    }
}

fn builtin_actions() -> Vec<BuiltinAction> {
    let act = |id, title, subtitle, category, keywords, action| BuiltinAction {
        id,
        title,
        subtitle,
        category,
        keywords,
        action,
    };
    vec![
        act(
            "quick_note",
            t("notes.quick_note_title"),
            t("notes.app_name"),
            "quick_note",
            &["quick note", "nota rapida", "nota rápida", "notas", "notes", "apuntes"],
            ResultExecuteAction::RunCommand("malus-de-notes --quick".to_string()),
        ),
        act(
            "create_note",
            t("compositor.canopy.action_create_note_title"),
            t("compositor.canopy.action_create_note_subtitle"),
            "quick_note",
            &["note", "nota", "crear nota", "create note", "apuntes"],
            ResultExecuteAction::OpenTemplate {
                action_id: "create_note",
                label_prefix: t("compositor.canopy.tpl_create_note_prefix"),
                field1_placeholder: t("compositor.canopy.tpl_create_note_field1"),
                default_field2: "Notes",
                label_mid: t("compositor.canopy.tpl_create_note_mid"),
                field2_placeholder: t("compositor.canopy.tpl_create_note_field2"),
            },
        ),
        act(
            "run_cmd",
            t("compositor.canopy.action_run_cmd_title"),
            t("compositor.canopy.action_run_cmd_subtitle"),
            "desktop",
            &["run", "command", "terminal", "ejecutar", "comando"],
            ResultExecuteAction::OpenTemplate {
                action_id: "run_cmd",
                label_prefix: t("compositor.canopy.tpl_run_cmd_prefix"),
                field1_placeholder: t("compositor.canopy.tpl_run_cmd_field1"),
                default_field2: t("compositor.canopy.tpl_run_cmd_default_field2"),
                label_mid: t("compositor.canopy.tpl_run_cmd_mid"),
                field2_placeholder: t("compositor.canopy.tpl_run_cmd_field2"),
            },
        ),
        act(
            "settings",
            t("compositor.canopy.action_settings_title"),
            t("compositor.canopy.action_settings_subtitle"),
            "system",
            &[
                "settings",
                "ajustes",
                "configuracion",
                "configuración",
                "preferencias",
                "system",
            ],
            ResultExecuteAction::RunCommand("malus-de-settings".to_string()),
        ),
        act(
            "notepad",
            t("compositor.canopy.action_notepad_title"),
            t("compositor.canopy.action_notepad_subtitle"),
            "quick_note",
            &[
                "calc", "calculadora", "calculator", "cuentas", "conversor", "convertir", "converter", "divisas",
                "currency", "notepad",
            ],
            ResultExecuteAction::OpenNotepad,
        ),
        act(
            "screenshot",
            t("compositor.canopy.action_screenshot_title"),
            t("compositor.canopy.action_screenshot_subtitle"),
            "desktop",
            &["screenshot", "captura", "pantalla", "foto"],
            ResultExecuteAction::RunCommand("malus-de-screenshot".to_string()),
        ),
        act(
            "toggle_theme",
            t("compositor.canopy.action_toggle_theme_title"),
            t("compositor.canopy.action_toggle_theme_subtitle"),
            "desktop",
            &[
                "dark", "light", "theme", "tema", "oscuro", "claro", "aspecto",
            ],
            ResultExecuteAction::ToggleTheme,
        ),
        act(
            "lock",
            t("compositor.canopy.action_lock_title"),
            t("compositor.canopy.action_lock_subtitle"),
            "system",
            &["lock", "bloquear", "pantalla"],
            ResultExecuteAction::RunCommand("malus-de-session-lock".to_string()),
        ),
        act(
            "logout",
            t("compositor.canopy.action_logout_title"),
            t("compositor.canopy.action_logout_subtitle"),
            "system",
            &[
                "logout",
                "log out",
                "cerrar sesion",
                "cerrar sesión",
                "salir",
            ],
            ResultExecuteAction::SystemLogout,
        ),
        act(
            "restart",
            t("compositor.canopy.action_restart_title"),
            t("compositor.canopy.action_restart_subtitle"),
            "system",
            &["restart", "reboot", "reiniciar"],
            ResultExecuteAction::SystemReboot,
        ),
        act(
            "shutdown",
            t("compositor.canopy.action_shutdown_title"),
            t("compositor.canopy.action_shutdown_subtitle"),
            "system",
            &["shutdown", "shut down", "poweroff", "apagar"],
            ResultExecuteAction::SystemPowerOff,
        ),
    ]
}

fn execute_template_action(tpl: &ActionTemplateState) {
    match tpl.action_id {
        "create_note" => {
            let text = tpl.field1_value.trim();
            if text.is_empty() {
                return;
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos());
            let id = format!("canopy-{now}-{nanos:09}");
            let base = malus_notes_dir();
            // Busca si existe una carpeta con el nombre indicado en `library.json`; si no, usa la predeterminada.
            let wanted = tpl.field2_value.trim();
            let folder = fs::read_to_string(base.join("library.json"))
                .ok()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .and_then(|v| {
                    v.get("folders")?.as_array()?.iter().find_map(|f| {
                        let name = f.get("name")?.as_str()?;
                        if name.eq_ignore_ascii_case(wanted) {
                            f.get("id")?.as_str().map(str::to_string)
                        } else {
                            None
                        }
                    })
                })
                .unwrap_or_else(|| "notes".to_string());
            let note_dir = base.join("notes").join(&id);
            if fs::create_dir_all(&note_dir).is_ok() {
                let payload = serde_json::json!({
                    "id": id,
                    "folder": folder,
                    "title": text,
                    "created": now,
                    "modified": now,
                    "quick": true,
                    "blocks": [
                        {
                            "type": "paragraph",
                            "style": "title",
                            "runs": [{ "text": text }]
                        }
                    ]
                });
                if let Ok(json) = serde_json::to_vec_pretty(&payload) {
                    let note_file = note_dir.join("note.json");
                    if fs::write(&note_file, json).is_ok() {
                        info!("📝 Nota rápida guardada en {:?}", note_file);
                    }
                }
            }
        }
        "run_cmd" => {
            let cmd = tpl.field1_value.trim();
            if !cmd.is_empty() {
                spawn_shell_command(cmd);
            }
        }
        _ => {}
    }
}

fn toggle_desktop_theme() {
    let is_currently_dark = malus_de_common::config::is_dark_mode_active();
    let to_dark = !is_currently_dark;
    malus_de_common::config::sync_system_appearance(to_dark);
    let _ = malus_de_common::ipc::IpcClient::send_command(
        malus_de_common::ipc::IpcMessage::ThemeChanged {
            theme_name: if to_dark {
                "Adwaita-dark".to_string()
            } else {
                "Adwaita".to_string()
            },
            is_dark: to_dark,
        },
    );
}

fn copy_to_clipboard(text: &str) {
    if let Ok(mut child) = Command::new("wl-copy")
        .stdin(std::process::Stdio::piped())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = std::io::Write::write_all(&mut stdin, text.as_bytes());
        }
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn open_with_default(target: &OsStr) {
    let mut cmd = Command::new("xdg-open");
    cmd.arg(target);
    apply_malus_app_env(&mut cmd);
    if let Ok(mut child) = cmd.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn launch_desktop_app(desktop_file: &str, fallback_exec: &str) {
    if Path::new(desktop_file)
        .file_name()
        .is_some_and(|name| name == "io.mpv.Mpv.desktop")
    {
        spawn_shell_command(
            "flatpak run io.mpv.Mpv --gpu-context=wayland --player-operation-mode=pseudo-gui",
        );
        return;
    }

    // Evitar gio::DesktopAppInfo::launch porque para aplicaciones con DBusActivatable=true
    // (como las de GNOME) activa el servicio vía D-Bus / systemd --user, donde XDG_CONFIG_HOME
    // y GSETTINGS_BACKEND no están aislados, haciendo que carguen los ajustes y botones de GNOME.
    if !fallback_exec.trim().is_empty() {
        spawn_shell_command(fallback_exec);
        return;
    }

    if let Some(app_info) = gio::DesktopAppInfo::from_filename(desktop_file) {
        if let Some(cmd_line) = app_info.commandline() {
            let clean = cmd_line
                .to_string_lossy()
                .split_whitespace()
                .filter(|part| !part.starts_with('%'))
                .collect::<Vec<_>>()
                .join(" ");
            if !clean.is_empty() {
                spawn_shell_command(&clean);
                return;
            }
        }
        let _ = app_info.launch(&[], None::<&gio::AppLaunchContext>);
    }
}

fn apply_malus_app_env(command: &mut Command) {
    malus_de_common::config::apply_isolated_environment(command);
}

fn spawn_shell_command(command_line: &str) {
    let parts: Vec<&str> = command_line.split_whitespace().collect();
    let Some((exe, args)) = parts.split_first() else {
        return;
    };

    let target_path_buf;
    let mut wrapped_target_bin: Option<&str> = None;
    let target_exe = if *exe == "gnome-control-center" {
        "malus-de-settings"
    } else if let Some(wrapper) = malus_de_common::config::resolve_electron_ide_wrapper(exe) {
        wrapped_target_bin = Some(*exe);
        target_path_buf = wrapper.to_string_lossy().to_string();
        &target_path_buf
    } else {
        *exe
    };

    let local_bin = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(target_exe)))
        .filter(|p| p.is_file());

    let mut command = if let Some(bin) = local_bin {
        Command::new(bin)
    } else {
        Command::new(target_exe)
    };
    command.args(args);
    apply_malus_app_env(&mut command);
    if let Some(orig_exe) = wrapped_target_bin {
        command.env("MALUS_IDE_BIN", orig_exe);
    }
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

const REACTIVE_INDEX_DEBOUNCE: Duration = Duration::from_millis(120);

struct SharedReactiveIndex {
    apps_version: AtomicU64,
    apps: Mutex<Vec<AppEntry>>,
    stop: AtomicBool,
}

#[derive(Default, Clone, Copy, Debug)]
struct WatchRole {
    is_app: bool,
    is_ancestor: bool,
}

struct ReactiveCanopyIndex {
    shared: Arc<SharedReactiveIndex>,
    wake_fd: Option<Arc<OwnedFd>>,
    worker: Option<JoinHandle<()>>,
}

impl ReactiveCanopyIndex {
    fn start_default() -> Self {
        Self::start_with_dirs(default_application_dirs(), REACTIVE_INDEX_DEBOUNCE)
    }

    fn start_with_dirs(app_dirs: Vec<PathBuf>, debounce: Duration) -> Self {
        let inotify_fd = rustix::fs::inotify::init(
            rustix::fs::inotify::CreateFlags::NONBLOCK | rustix::fs::inotify::CreateFlags::CLOEXEC,
        );
        let wake_fd = rustix::event::eventfd(
            0,
            rustix::event::EventfdFlags::NONBLOCK | rustix::event::EventfdFlags::CLOEXEC,
        );

        let mut wd_map: HashMap<i32, WatchRole> = HashMap::new();
        let mut watched_app_dirs: HashSet<PathBuf> = HashSet::new();

        let (inotify_fd, wake_fd) = match (inotify_fd, wake_fd) {
            (Ok(in_fd), Ok(ev_fd)) => {
                sync_inotify_watches(&in_fd, &app_dirs, &mut wd_map, &mut watched_app_dirs);
                (Some(in_fd), Some(Arc::new(ev_fd)))
            }
            (Err(err), _) => {
                warn!("⚠️ [Canopy] No se pudo inicializar inotify para indexación reactiva: {err:?}");
                (None, None)
            }
            (_, Err(err)) => {
                warn!("⚠️ [Canopy] No se pudo inicializar eventfd para el watcher de Canopy: {err:?}");
                (None, None)
            }
        };

        // Escaneo inicial realizado DESPUÉS de registrar los watches inotify para no perder
        // ningún cambio ocurrido durante el arranque.
        let initial_apps = index_applications_in_dirs(&app_dirs);
        let watched_count = wd_map.len();
        let initial_app_count = initial_apps.len();
        let shared = Arc::new(SharedReactiveIndex {
            apps_version: AtomicU64::new(1),
            apps: Mutex::new(initial_apps),
            stop: AtomicBool::new(false),
        });

        let worker = if let (Some(in_fd), Some(ev_fd)) = (inotify_fd, wake_fd.clone()) {
            let shared_bg = shared.clone();
            match std::thread::Builder::new()
                .name("malus-canopy-inotify".to_string())
                .spawn(move || {
                    run_reactive_inotify_loop(
                        in_fd,
                        ev_fd,
                        app_dirs,
                        wd_map,
                        watched_app_dirs,
                        shared_bg,
                        debounce,
                    );
                }) {
                Ok(handle) => {
                    info!(
                        "👁️ [Canopy] Monitoreo reactivo inotify activo ({watched_count} rutas vigiladas, {initial_app_count} apps iniciales)"
                    );
                    Some(handle)
                }
                Err(err) => {
                    warn!("⚠️ [Canopy] No se pudo iniciar el hilo inotify de Canopy: {err}");
                    None
                }
            }
        } else {
            None
        };

        Self {
            shared,
            wake_fd,
            worker,
        }
    }

    fn apps_version(&self) -> u64 {
        self.shared.apps_version.load(Ordering::Acquire)
    }

    fn snapshot_apps(&self) -> (u64, Vec<AppEntry>) {
        let guard = self.shared.apps.lock().unwrap_or_else(|e| e.into_inner());
        let version = self.shared.apps_version.load(Ordering::Acquire);
        (version, guard.clone())
    }
}

impl Drop for ReactiveCanopyIndex {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(ref wake_fd) = self.wake_fd {
            let _ = rustix::io::write(wake_fd.as_ref(), &1u64.to_ne_bytes());
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn nearest_existing_ancestor(path: &Path) -> Option<PathBuf> {
    let mut current = path.parent();
    while let Some(dir) = current {
        if dir.is_dir() {
            return Some(dir.to_path_buf());
        }
        current = dir.parent();
    }
    None
}

fn sync_inotify_watches(
    inotify_fd: &OwnedFd,
    app_dirs: &[PathBuf],
    wd_map: &mut HashMap<i32, WatchRole>,
    watched_app_dirs: &mut HashSet<PathBuf>,
) -> bool {
    use rustix::fs::inotify::{self, WatchFlags};

    let target_flags = WatchFlags::CREATE
        | WatchFlags::DELETE
        | WatchFlags::MOVED_FROM
        | WatchFlags::MOVED_TO
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::ATTRIB
        | WatchFlags::DELETE_SELF
        | WatchFlags::MOVE_SELF;
    let ancestor_flags =
        WatchFlags::CREATE | WatchFlags::MOVED_TO | WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF;

    let mut newly_watched_apps = false;
    let mut desired: HashMap<PathBuf, WatchRole> = HashMap::new();

    watched_app_dirs.retain(|d| d.is_dir());

    for dir in app_dirs {
        if dir.is_dir() {
            desired.entry(dir.clone()).or_default().is_app = true;
            if watched_app_dirs.insert(dir.clone()) {
                newly_watched_apps = true;
            }
        } else if let Some(anc) = nearest_existing_ancestor(dir) {
            desired.entry(anc).or_default().is_ancestor = true;
        }
    }

    wd_map.clear();
    for (path, role) in desired {
        let flags = if role.is_app {
            target_flags
        } else {
            ancestor_flags
        };
        if let Ok(wd) = inotify::add_watch(inotify_fd, &path, flags) {
            let entry = wd_map.entry(wd).or_default();
            entry.is_app |= role.is_app;
            entry.is_ancestor |= role.is_ancestor;
        }
    }

    newly_watched_apps
}

#[allow(clippy::too_many_arguments)]
fn run_reactive_inotify_loop(
    inotify_fd: OwnedFd,
    wake_fd: Arc<OwnedFd>,
    app_dirs: Vec<PathBuf>,
    mut wd_map: HashMap<i32, WatchRole>,
    mut watched_app_dirs: HashSet<PathBuf>,
    shared: Arc<SharedReactiveIndex>,
    debounce: Duration,
) {
    use rustix::event::{poll, PollFd, PollFlags};
    use rustix::fs::inotify::{self, ReadFlags};
    use rustix::io::Errno;

    let mut apps_dirty = false;
    let mut resync_watches = false;
    let mut debounce_deadline: Option<Instant> = None;
    let mut raw_buf = [MaybeUninit::<u8>::uninit(); 4096];

    loop {
        if shared.stop.load(Ordering::Acquire) {
            break;
        }

        let timeout_ms: i32 = match debounce_deadline {
            Some(deadline) => {
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    0
                } else {
                    rem.as_millis().clamp(1, i32::MAX as u128) as i32
                }
            }
            None => -1,
        };

        let mut poll_fds = [
            PollFd::new(&inotify_fd, PollFlags::IN),
            PollFd::new(wake_fd.as_ref(), PollFlags::IN),
        ];
        match poll(&mut poll_fds, timeout_ms) {
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(_) => break,
        }

        if shared.stop.load(Ordering::Acquire) {
            break;
        }

        if poll_fds[0].revents().contains(PollFlags::IN) {
            let mut reader = inotify::Reader::new(&inotify_fd, &mut raw_buf);
            let mut saw_relevant = false;
            loop {
                match reader.next() {
                    Ok(ev) => {
                        let flags = ev.events();
                        if flags.contains(ReadFlags::QUEUE_OVERFLOW) {
                            apps_dirty = true;
                            resync_watches = true;
                            saw_relevant = true;
                            continue;
                        }

                        let Some(role) = wd_map.get(&ev.wd()).copied() else {
                            if flags.contains(ReadFlags::IGNORED) {
                                resync_watches = true;
                                saw_relevant = true;
                            }
                            continue;
                        };

                        let self_changed = flags.intersects(
                            ReadFlags::DELETE_SELF
                                | ReadFlags::MOVE_SELF
                                | ReadFlags::IGNORED
                                | ReadFlags::UNMOUNT,
                        );
                        let name_str = ev.file_name().and_then(|c| c.to_str().ok());

                        if role.is_app {
                            if self_changed {
                                resync_watches = true;
                                apps_dirty = true;
                                saw_relevant = true;
                            } else {
                                let is_desktop = name_str.is_none_or(|name| {
                                    name.rsplit('.')
                                        .next()
                                        .is_some_and(|ext| ext.eq_ignore_ascii_case("desktop"))
                                });
                                if is_desktop || flags.contains(ReadFlags::ISDIR) {
                                    apps_dirty = true;
                                    saw_relevant = true;
                                }
                            }
                        }

                        if role.is_ancestor
                            && (self_changed
                                || flags.intersects(ReadFlags::CREATE | ReadFlags::MOVED_TO))
                        {
                            resync_watches = true;
                            saw_relevant = true;
                        }
                    }
                    Err(Errno::AGAIN) => break,
                    Err(_) => break,
                }
            }

            if saw_relevant {
                debounce_deadline = Some(Instant::now() + debounce);
            }
        }

        if debounce_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            debounce_deadline = None;
            if resync_watches {
                apps_dirty |= sync_inotify_watches(&inotify_fd, &app_dirs, &mut wd_map, &mut watched_app_dirs);
                resync_watches = false;
            }

            if apps_dirty {
                apps_dirty = false;
                let updated_apps = index_applications_in_dirs(&app_dirs);
                let count = updated_apps.len();
                if let Ok(mut guard) = shared.apps.lock() {
                    *guard = updated_apps;
                }
                shared.apps_version.fetch_add(1, Ordering::Release);
                info!(
                    "🔄 [Canopy] Índice de aplicaciones actualizado reactivamente vía inotify ({count} apps)"
                );
            }
        }
    }
}

fn default_application_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg_data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let xdg_data_dirs = std::env::var_os("XDG_DATA_DIRS");
    application_dirs_from(
        home.as_deref(),
        xdg_data_home.as_deref(),
        xdg_data_dirs.as_deref(),
    )
}

pub fn index_applications() -> Vec<AppEntry> {
    let dirs = default_application_dirs();
    index_applications_in_dirs(&dirs)
}

pub(crate) fn index_applications_in_dirs(dirs: &[PathBuf]) -> Vec<AppEntry> {
    let mut apps = Vec::new();
    let mut seen_desktop_ids = HashSet::new();
    for dir in dirs {
        if dir.exists() {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|s| s.to_str()) == Some("desktop") {
                        let desktop_id = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(|s| s.to_lowercase())
                            .unwrap_or_default();
                        if desktop_id == "dev.malus.apps.desktop" {
                            continue;
                        }
                        if !desktop_id.is_empty() && !seen_desktop_ids.insert(desktop_id) {
                            continue;
                        }
                        if let Some(app) = parse_desktop_file(&path) {
                            apps.push(app);
                        }
                    }
                }
            }
        }
    }

    apps.sort_by(|a, b| {
        let desktop_name = |p: &str| {
            Path::new(p)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(p)
                .to_lowercase()
        };
        let a_file = desktop_name(&a.desktop_file);
        let b_file = desktop_name(&b.desktop_file);
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| {
                let a_malus = a_file.starts_with("dev.malus.");
                let b_malus = b_file.starts_with("dev.malus.");
                b_malus.cmp(&a_malus)
            })
            .then_with(|| a_file.cmp(&b_file))
    });
    apps.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name) && a.exec == b.exec);
    apps
}

fn application_dirs_from(
    home: Option<&Path>,
    xdg_data_home: Option<&Path>,
    xdg_data_dirs: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let user_data_home = xdg_data_home
        .filter(|path| path.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| home.map(|path| path.join(".local/share")));

    if let Some(data_home) = user_data_home {
        dirs.push(data_home.join("applications"));
    }
    if let Some(home) = home {
        dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
    }

    let mut data_dirs: Vec<PathBuf> = xdg_data_dirs
        .filter(|dirs| !dirs.is_empty())
        .map(std::env::split_paths)
        .map(Iterator::collect)
        .unwrap_or_default();
    data_dirs.retain(|path| path.is_absolute());
    if data_dirs.is_empty() {
        data_dirs = vec![
            PathBuf::from("/usr/local/share"),
            PathBuf::from("/usr/share"),
        ];
    }
    dirs.extend(data_dirs.into_iter().map(|path| path.join("applications")));
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));

    let mut unique_dirs = Vec::with_capacity(dirs.len());
    for dir in dirs {
        if !unique_dirs.contains(&dir) {
            unique_dirs.push(dir);
        }
    }
    unique_dirs
}

fn parse_desktop_file(path: &Path) -> Option<AppEntry> {
    let content = fs::read_to_string(path).ok()?;
    let (full_locale, lang_code) = session_locale_codes();
    let name_full_key = format!("Name[{full_locale}]");
    let name_lang_key = format!("Name[{lang_code}]");
    let comment_full_key = format!("Comment[{full_locale}]");
    let comment_lang_key = format!("Comment[{lang_code}]");
    let keywords_full_key = format!("Keywords[{full_locale}]");
    let keywords_lang_key = format!("Keywords[{lang_code}]");

    let mut in_desktop_entry = false;
    let mut name_default = None;
    let mut name_lang = None;
    let mut name_full = None;
    let mut exec = None;
    let mut icon = None;
    let mut comment_default = None;
    let mut comment_lang = None;
    let mut comment_full = None;
    let mut categories = String::new();
    let mut search_terms = Vec::new();
    let mut nodisplay = false;

    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_desktop_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_desktop_entry || line.starts_with('#') || !line.contains('=') {
            continue;
        }
        let mut parts = line.splitn(2, '=');
        let key = parts.next()?.trim();
        let value = parts.next()?.trim();
        if key == "Name" && name_default.is_none() {
            name_default = Some(value.to_string());
            search_terms.push(value.to_lowercase());
        } else if key == name_full_key {
            name_full = Some(value.to_string());
            search_terms.push(value.to_lowercase());
        } else if key == name_lang_key {
            name_lang = Some(value.to_string());
            search_terms.push(value.to_lowercase());
        } else if key == "Exec" && exec.is_none() {
            let clean = value
                .split_whitespace()
                .filter(|part| !part.starts_with('%'))
                .collect::<Vec<_>>()
                .join(" ");
            exec = Some(clean);
        } else if key == "Icon" && icon.is_none() {
            icon = Some(value.to_string());
        } else if key == "Comment" && comment_default.is_none() {
            comment_default = Some(value.to_string());
        } else if key == comment_full_key {
            comment_full = Some(value.to_string());
        } else if key == comment_lang_key {
            comment_lang = Some(value.to_string());
        } else if key == "Keywords" || key == keywords_full_key || key == keywords_lang_key {
            search_terms.push(value.to_lowercase());
        } else if key == "Categories" {
            categories = value.to_string();
        } else if key == "NoDisplay" {
            nodisplay = value.eq_ignore_ascii_case("true");
        }
    }

    if nodisplay {
        return None;
    }

    let name = name_full.or(name_lang).or(name_default)?;
    let comment = comment_full
        .or(comment_lang)
        .or(comment_default)
        .unwrap_or_default();

    Some(AppEntry {
        name,
        exec: exec?,
        desktop_file: path.to_string_lossy().into_owned(),
        icon: icon.unwrap_or_else(|| "application-x-executable".to_string()),
        comment,
        categories,
        search_terms: search_terms.join(" "),
        folded: OnceCell::new(),
    })
}

fn keysym_to_char(sym: Keysym) -> Option<char> {
    if let Some(ch) = sym.key_char() {
        if !ch.is_control() {
            return Some(ch);
        }
    }
    let raw = sym.raw();
    if (0x20..=0x7e).contains(&raw) {
        return char::from_u32(raw);
    }
    None
}

pub fn create_buffer() -> MemoryRenderBuffer {
    MemoryRenderBuffer::new(
        Fourcc::Argb8888,
        Size::from((WIDTH, HEIGHT)),
        1,
        smithay::utils::Transform::Normal,
        None,
    )
}

pub fn render_controls(
    buffer: &mut MemoryRenderBuffer,
    progress: f64,
    visible_buttons: [bool; 2],
    background_rgb: [f32; 3],
) -> Result<(), String> {
    let mut surface = ImageSurface::create(Format::ARgb32, WIDTH, HEIGHT)
        .map_err(|error| format!("No se pudo crear el buffer Cairo de Canopy: {error}"))?;
    let context = Context::new(&surface)
        .map_err(|error| format!("No se pudo crear el contexto Cairo de Canopy: {error}"))?;
    context.set_operator(Operator::Source);
    context.set_source_rgba(0.0, 0.0, 0.0, 0.0);
    context.paint().map_err(|error| error.to_string())?;
    context.set_operator(Operator::Over);

    let (background, foreground) = if background_rgb[0] < 0.5 {
        (
            [
                background_rgb[0] as f64,
                background_rgb[1] as f64,
                background_rgb[2] as f64,
            ],
            [0.93, 0.93, 0.94],
        )
    } else {
        (
            [
                background_rgb[0] as f64,
                background_rgb[1] as f64,
                background_rgb[2] as f64,
            ],
            [0.18, 0.18, 0.19],
        )
    };
    let progress = progress.clamp(0.0, 1.0);
    let neck_height = BUTTON_SIZE * (1.0 - progress);
    let center_y = HEIGHT as f64 / 2.0;
    let radius = BUTTON_SIZE / 2.0;
    draw_capsule(
        &context,
        GUTTER,
        center_y - radius,
        SEARCH_WIDTH,
        BUTTON_SIZE,
        radius,
        background,
        foreground,
    )?;

    let button_positions: Vec<(usize, f64)> = visible_buttons
        .into_iter()
        .enumerate()
        .filter_map(|(index, visible)| {
            visible.then_some((
                index,
                GUTTER + SEARCH_WIDTH + GAP * (index as f64 + 1.0) + BUTTON_SIZE * index as f64,
            ))
        })
        .collect();
    for (_, button_x) in &button_positions {
        draw_circle(
            &context,
            *button_x + radius,
            center_y,
            radius,
            background,
            foreground,
            1.0,
        )?;
    }
    if neck_height > 0.0 {
        let half_neck = neck_height / 2.0;
        let tangent_offset = (radius.powi(2) - half_neck.powi(2)).max(0.0).sqrt();
        let mut previous_center = GUTTER + SEARCH_WIDTH - radius;
        for (_, button_x) in button_positions {
            let button_center = button_x + radius;
            draw_liquid_bridge(
                &context,
                previous_center + tangent_offset,
                button_center - tangent_offset,
                center_y,
                neck_height,
                background,
            )?;
            previous_center = button_center;
        }
    }

    drop(context);
    surface.flush();
    let pixels = surface
        .data()
        .map_err(|error| format!("No se pudo leer el buffer Cairo de Canopy: {error}"))?;
    let mut render_context = buffer.render();
    render_context
        .draw(|destination| {
            destination.copy_from_slice(&pixels);
            Ok::<_, ()>(vec![Rectangle::from_size((WIDTH, HEIGHT).into())])
        })
        .map_err(|_| "No se pudo actualizar el buffer visual de Canopy".to_string())
}

fn draw_liquid_bridge(
    context: &Context,
    left: f64,
    right: f64,
    center_y: f64,
    height: f64,
    background: [f64; 3],
) -> Result<(), String> {
    let half_height = height / 2.0;
    let width = right - left;
    let radius = half_height.min(width / 2.0);
    if radius <= 0.0 || width <= 0.0 {
        return Ok(());
    }
    let top = center_y - radius;
    let bottom = center_y + radius;
    context.new_path();
    context.arc(right - radius, top + radius, radius, -FRAC_PI_2, 0.0);
    context.arc(right - radius, bottom - radius, radius, 0.0, FRAC_PI_2);
    context.arc(left + radius, bottom - radius, radius, FRAC_PI_2, PI);
    context.arc(left + radius, top + radius, radius, PI, 3.0 * FRAC_PI_2);
    context.close_path();
    context.set_source_rgba(background[0], background[1], background[2], 0.42);
    context.fill().map_err(|error| error.to_string())
}

pub fn render_element(
    renderer: &mut GlesRenderer,
    buffer: &MemoryRenderBuffer,
    location: Point<f64, Physical>,
) -> Result<MemoryRenderBufferRenderElement<GlesRenderer>, <GlesRenderer as RendererSuper>::Error> {
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        location,
        buffer,
        None,
        None,
        None,
        Kind::Unspecified,
    )
}

#[allow(clippy::too_many_arguments)]
fn draw_capsule(
    context: &Context,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    radius: f64,
    background: [f64; 3],
    foreground: [f64; 3],
) -> Result<(), String> {
    let right = x + width;
    let bottom = y + height;
    context.new_sub_path();
    context.arc(right - radius, y + radius, radius, -FRAC_PI_2, 0.0);
    context.arc(right - radius, bottom - radius, radius, 0.0, FRAC_PI_2);
    context.arc(x + radius, bottom - radius, radius, FRAC_PI_2, PI);
    context.arc(x + radius, y + radius, radius, PI, 3.0 * FRAC_PI_2);
    context.close_path();
    let gradient = LinearGradient::new(x, y, x, bottom);
    gradient.add_color_stop_rgba(
        0.0,
        background[0] + 0.05,
        background[1] + 0.05,
        background[2] + 0.05,
        0.42,
    );
    gradient.add_color_stop_rgba(1.0, background[0], background[1], background[2], 0.42);
    context
        .set_source(&gradient)
        .map_err(|error| error.to_string())?;
    context.fill_preserve().map_err(|error| error.to_string())?;
    context.set_line_width(1.0);
    context.set_source_rgba(foreground[0], foreground[1], foreground[2], 0.18);
    context.stroke().map_err(|error| error.to_string())
}

fn draw_circle(
    context: &Context,
    x: f64,
    y: f64,
    radius: f64,
    background: [f64; 3],
    foreground: [f64; 3],
    opacity: f64,
) -> Result<(), String> {
    context.new_sub_path();
    context.arc(x, y, radius, 0.0, TAU);
    context.set_source_rgba(background[0], background[1], background[2], 0.42 * opacity);
    context.fill_preserve().map_err(|error| error.to_string())?;
    context.set_line_width(1.0);
    context.set_source_rgba(foreground[0], foreground[1], foreground[2], 0.14 * opacity);
    context.stroke().map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_joined_and_separated_control_shapes() {
        let mut buffer = create_buffer();
        render_controls(&mut buffer, 0.0, [true, true], [36.0 / 255.0; 3]).unwrap();
        render_controls(&mut buffer, 0.5, [true, true], [36.0 / 255.0; 3]).unwrap();
        render_controls(&mut buffer, 1.0, [true, true], [250.0 / 255.0; 3]).unwrap();
    }

    #[test]
    fn renders_only_the_selected_mode_button() {
        let mut buffer = create_buffer();
        render_controls(&mut buffer, 1.0, [true, false], [36.0 / 255.0; 3]).unwrap();
    }

    #[test]
    fn transition_preserves_its_current_progress_when_retargeted() {
        let started_at = Instant::now();
        let transition = CanopyControlsTransition::new(0.0, 1.0, started_at);
        let midpoint = started_at + SEPARATION_DURATION / 2;
        let current_progress = transition.progress_at(midpoint);
        let returning = CanopyControlsTransition::new(current_progress, 0.0, midpoint);

        assert_eq!(transition.progress_at(started_at), 0.0);
        assert_eq!(
            transition.progress_at(started_at + SEPARATION_DURATION),
            1.0
        );
        assert_eq!(returning.progress_at(midpoint), current_progress);
    }

    #[test]
    fn canopy_resets_to_compact_initial_state_when_reopened() {
        let mut canopy = CanopyState::new();
        let output_geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        canopy.open();
        assert!(canopy.is_open());
        assert_eq!(canopy.mode, CanopyMode::Search);
        assert!(canopy.query.is_empty());
        assert!(!canopy.bubbles.is_split());

        // Simular hover sobre la cápsula y seleccionar un modo
        let canvas = canopy.canvas_logical_rect(output_geo);
        canopy.update_pointer_motion(
            output_geo,
            Point::from((canvas.loc.x as f64 + 320.0, canvas.loc.y as f64 + 50.0)),
        );
        assert!(canopy.bubbles.is_split());
        canopy.set_mode(CanopyMode::Applications, Instant::now());
        canopy.query.push_str("term");
        assert!(canopy.is_expanded());

        // Cerrar y volver a abrir debe regresar exactamente a su estado original
        canopy.close();
        assert!(!canopy.is_open());
        canopy.open();
        assert!(canopy.is_open());
        assert!(!canopy.is_expanded());
        assert_eq!(canopy.mode, CanopyMode::Search);
        assert!(canopy.query.is_empty());
        assert_eq!(canopy.pose_at(Instant::now()).bubbles, BubblePose::rest(false));
        assert_eq!(canopy.hovered_button, None);
    }

    #[test]
    fn category_chips_answer_all_over_their_drawing() {
        let mut canopy = CanopyState::new();
        let output_geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        canopy.open();
        canopy.query.push_str("term");
        let canvas = canopy.canvas_logical_rect(output_geo).loc.to_f64();
        for mode in [CanopyMode::Search, CanopyMode::Applications, CanopyMode::Files, CanopyMode::Actions] {
            canopy.set_mode(mode, Instant::now());
            for (idx, (_, x, y, w)) in canopy.chips_at(GUTTER, GUTTER).into_iter().enumerate() {
                for (px, py) in [(x + 1.0, y + 1.0), (x + w * 0.5, y + CHIP_H * 0.5), (x + w - 1.0, y + CHIP_H - 1.0)] {
                    canopy.update_pointer_motion(output_geo, canvas + Point::from((px, py)));
                    assert_eq!(canopy.hovered_filter, Some(idx), "{mode:?} {px},{py}");
                    assert_eq!(canopy.hovered_row, None);
                }
                // Pulsar sin haber movido el cursor desde que salieron.
                canopy.hovered_filter = None;
                let center = canvas + Point::from((x + w * 0.5, y + CHIP_H * 0.5));
                assert!(canopy.handle_pointer_button(output_geo, center, 0x110));
                assert_eq!(canopy.active_filter, idx, "{mode:?}");
            }
        }
    }

    #[test]
    fn a_sum_is_answered_while_typing_and_goes_on_in_the_notepad() {
        let mut canopy = CanopyState::new();
        canopy.apps.clear();
        canopy.open();
        let write = |canopy: &mut CanopyState, text: &str| {
            for ch in text.chars() {
                canopy.handle_key_press(Keysym::from_char(ch), ModifiersState::default());
            }
        };
        write(&mut canopy, "12");
        // A medio escribir tampoco sale «sin resultados».
        assert!(canopy.is_only_sum() && canopy.sum().is_none());
        write(&mut canopy, "80 * 0.85");
        assert_eq!(canopy.sum().unwrap().copy, "1088");
        assert_eq!(canopy.height.target(), CAPSULE_H + SUM_FOOTER_H);
        let rows = canopy.current_rows();
        assert!(matches!(&rows[0].action, ResultExecuteAction::CopyText(text) if text == "1088"));

        canopy.handle_key_press(Keysym::from(keysyms::KEY_Tab), ModifiersState::default());
        assert!(canopy.mode == CanopyMode::Notepad && canopy.query.is_empty());
        assert_eq!(canopy.height.target(), canopy.notepad.height());
        // Al cerrar y volver, sigue ahí.
        let written = canopy.notepad.signature();
        canopy.close();
        canopy.toggle_notepad_on_output(None);
        assert_eq!(canopy.notepad.signature(), written);
        canopy.toggle_notepad_on_output(None);
        assert!(!canopy.is_open());

        canopy.open();
        canopy.canopy_cfg.show_calculations = false;
        write(&mut canopy, "2+2");
        assert!(canopy.sum().is_none() && !canopy.is_only_sum());
    }

    fn app(name: &str, comment: &str) -> AppEntry {
        AppEntry {
            name: name.into(),
            exec: String::new(),
            desktop_file: format!("/apps/{name}.desktop"),
            icon: String::new(),
            comment: comment.into(),
            categories: String::new(),
            search_terms: String::new(),
            folded: OnceCell::new(),
        }
    }

    fn press(canopy: &mut CanopyState, key: u32, modifiers: ModifiersState) {
        canopy.handle_key_press(Keysym::from(key), modifiers);
    }

    /// Canopy abierto con unas pocas apps, sin lo que haya en el equipo donde se prueba.
    fn with_apps() -> CanopyState {
        let mut canopy = CanopyState::new();
        canopy.open();
        canopy.canopy_cfg = Default::default();
        canopy.history = History::default();
        canopy.quick_keys = QuickKeys::default();
        canopy.apps = vec![app("Calendario", "Agenda y notas"), app("Mapas", "Rutas"), app("Notas", ""), app("Sónar", "")];
        canopy
    }

    fn titles(canopy: &mut CanopyState, query: &str) -> Vec<String> {
        canopy.query = query.into();
        canopy.selected_index = 0;
        canopy.current_rows().into_iter().map(|row| row.title).collect()
    }

    #[test]
    fn the_closest_name_comes_first_and_the_web_last() {
        let mut canopy = with_apps();
        let found = titles(&mut canopy, "nota");
        assert_eq!(found[..2], ["Notas", "Calendario"]);
        assert!(found.last().unwrap().contains("«nota»") || found.last().unwrap().contains("“nota”"));
        assert_eq!(titles(&mut canopy, "SONAR")[0], "Sónar");
        assert_eq!(titles(&mut canopy, "agen")[0], "Calendario");
        assert_ne!(titles(&mut canopy, "gen")[0], "Calendario", "en mitad de una palabra de la descripción, no");
        assert!(canopy.inline_autocomplete().is_none(), "ya está entero");
        canopy.query = "map".into();
        assert_eq!(canopy.inline_autocomplete().as_deref(), Some("as"));
        // Una cuenta no se busca en internet, ni nada si Ajustes no quiere.
        assert_eq!(titles(&mut canopy, "2+2").len(), 1);
        canopy.canopy_cfg.search_web = false;
        assert!(titles(&mut canopy, "xyzw").is_empty());
    }

    #[test]
    fn the_assistant_is_offered_only_if_wanted_and_asked_only_if_chosen() {
        let mut canopy = with_apps();
        let offered = |canopy: &CanopyState| canopy.current_rows().iter().position(|row| matches!(row.action, ResultExecuteAction::Ask));
        titles(&mut canopy, "capital de Islandia");
        assert_eq!(offered(&canopy), None, "de fábrica, no");
        canopy.canopy_cfg.ask_assistant = true;
        assert_eq!(offered(&canopy), Some(0), "antes que internet");
        assert_eq!(canopy.current_rows().len(), 2);
        assert!(!canopy.assistant.is_running() && canopy.inline_autocomplete().is_none());
        titles(&mut canopy, "nota");
        assert!(offered(&canopy) > Some(1), "detrás de lo que hay en el equipo");
        titles(&mut canopy, "12 USD a MXN");
        assert_eq!(offered(&canopy), None, "una cuenta no se pregunta");
    }

    #[test]
    fn the_conversation_goes_on_until_it_is_left() {
        let mut canopy = with_apps();
        canopy.canopy_cfg.ask_assistant = true;
        canopy.set_mode(CanopyMode::Assistant, Instant::now());
        let none = ModifiersState::default();
        for key in [keysyms::KEY_a, keysyms::KEY_b, keysyms::KEY_BackSpace] {
            press(&mut canopy, key, none);
        }
        assert_eq!((canopy.query.as_str(), canopy.mode), ("a", CanopyMode::Assistant));
        press(&mut canopy, keysyms::KEY_BackSpace, none);
        press(&mut canopy, keysyms::KEY_BackSpace, none);
        assert_eq!(canopy.mode, CanopyMode::Assistant, "borrar de más no la cierra");
        press(&mut canopy, keysyms::KEY_Escape, none);
        assert!(canopy.is_open() && canopy.mode == CanopyMode::Search);
    }

    #[test]
    fn what_is_chosen_most_goes_up_and_searches_come_back() {
        let mut canopy = with_apps();
        canopy.history.remember("nota", Some("app:/apps/Calendario.desktop"));
        canopy.history.remember("mapa del metro", None);
        assert_eq!(titles(&mut canopy, "not")[..2], ["Calendario", "Notas"]);

        canopy.query.clear();
        let none = ModifiersState::default();
        press(&mut canopy, keysyms::KEY_Up, none);
        assert_eq!(canopy.query, "mapa del metro");
        press(&mut canopy, keysyms::KEY_Up, none);
        assert_eq!(canopy.query, "nota");
        press(&mut canopy, keysyms::KEY_Up, none);
        assert_eq!(canopy.query, "nota", "no hay más");
        // Bajar es por los resultados, y desde ahí la flecha vuelve a ser la de siempre.
        press(&mut canopy, keysyms::KEY_Down, none);
        assert_eq!(canopy.selected_index, 1);
        press(&mut canopy, keysyms::KEY_Up, none);
        assert_eq!((canopy.selected_index, canopy.query.as_str()), (0, "nota"));
    }

    #[test]
    fn quick_keys_are_written_on_the_chosen_row_and_lead_to_it() {
        let mut canopy = with_apps();
        let none = ModifiersState::default();
        let logo = ModifiersState { logo: true, ..none };
        assert_eq!(titles(&mut canopy, "mapas")[0], "Mapas");
        press(&mut canopy, keysyms::KEY_k, logo);
        for key in [keysyms::KEY_Q, keysyms::KEY_minus, keysyms::KEY_7] {
            press(&mut canopy, key, none);
        }
        assert_eq!(canopy.query, "mapas", "lo escrito va a las teclas");
        press(&mut canopy, keysyms::KEY_Return, none);
        assert!(canopy.is_open() && canopy.key_edit.is_none());
        assert_eq!(titles(&mut canopy, "q7")[0], "Mapas");

        // Escape deja las que había; sin letras, se quitan.
        press(&mut canopy, keysyms::KEY_k, logo);
        press(&mut canopy, keysyms::KEY_BackSpace, none);
        press(&mut canopy, keysyms::KEY_Escape, none);
        assert!(canopy.is_open());
        assert_eq!(canopy.quick_keys.of("app:/apps/Mapas.desktop"), Some("q7"));
        press(&mut canopy, keysyms::KEY_k, logo);
        press(&mut canopy, keysyms::KEY_BackSpace, none);
        press(&mut canopy, keysyms::KEY_BackSpace, none);
        press(&mut canopy, keysyms::KEY_Return, none);
        assert_eq!(canopy.quick_keys.of("app:/apps/Mapas.desktop"), None);
        assert_ne!(titles(&mut canopy, "q7").first().map(String::as_str), Some("Mapas"));
    }

    #[test]
    fn menus_of_the_active_app_are_searched() {
        let mut canopy = with_apps();
        let item = |title: &str, menu: &str| MenuItemInfo { title: title.into(), menu: menu.into(), shortcut: None };
        canopy.set_menu_items(3, vec![item("Exportar como PDF…", "Archivo"), item("Duplicar", "Archivo › Más")]);
        canopy.query = "dupli".into();
        let rows = canopy.current_rows();
        assert!(matches!(rows[0].action, ResultExecuteAction::RunMenuItem { list: 3, index: 1 }));
        assert_eq!(rows[0].subtitle, "Archivo › Más");
        assert_ne!(titles(&mut canopy, "d").first().map(String::as_str), Some("Duplicar"), "con una letra, no");
        canopy.canopy_cfg.show_menu_items = false;
        assert!(!titles(&mut canopy, "dupli").contains(&"Duplicar".to_string()));
    }

    #[test]
    fn enter_waits_for_the_files_instead_of_going_to_the_web() {
        let mut canopy = with_apps();
        canopy.query = "zzzinforme".into();
        canopy.files.ask(canopy.file_question());
        assert!(canopy.files.pending());
        press(&mut canopy, keysyms::KEY_Return, ModifiersState::default());
        assert!(canopy.is_open() && canopy.enter_waits);
        // Seguir escribiendo lo olvida.
        press(&mut canopy, keysyms::KEY_a, ModifiersState::default());
        assert!(!canopy.enter_waits);
    }

    #[test]
    fn a_late_paste_does_not_land_elsewhere() {
        let mut canopy = CanopyState::new();
        canopy.open();
        canopy.pasting = Some(CanopyMode::Search);
        canopy.paste("2 +\n 3");
        assert_eq!(canopy.query, "2 + 3");
        canopy.paste("nadie lo ha pedido");
        canopy.pasting = Some(CanopyMode::Notepad);
        canopy.paste("se pidió en el bloc");
        assert_eq!(canopy.query, "2 + 3");
        canopy.pasting = Some(CanopyMode::Search);
        canopy.close();
        canopy.open();
        canopy.paste("se pidió antes de cerrar");
        assert!(canopy.query.is_empty());
    }

    #[test]
    fn a_held_key_repeats_until_it_is_released() {
        let mut canopy = CanopyState::new();
        canopy.open();
        canopy.query = "abcdef".into();
        let key = Keysym::from(keysyms::KEY_BackSpace);
        let none = ModifiersState::default();
        canopy.hold_key(14, key, none, Duration::from_millis(300), 20);
        let start = Instant::now();
        canopy.repeat_key(start);
        assert_eq!(canopy.query, "abcdef");
        canopy.repeat_key(start + Duration::from_millis(400));
        canopy.repeat_key(start + Duration::from_millis(410));
        canopy.repeat_key(start + Duration::from_millis(460));
        assert_eq!(canopy.query, "abcd");
        canopy.release_key(15);
        assert!(canopy.held_key.is_some());
        canopy.release_key(14);
        assert!(canopy.held_key.is_none());
        // Las órdenes no se repiten.
        let command = ModifiersState { logo: true, ..Default::default() };
        canopy.hold_key(46, Keysym::from(keysyms::KEY_c), command, Duration::ZERO, 20);
        assert!(canopy.held_key.is_none());
    }

    #[test]
    fn the_apps_launcher_opens_the_grid_and_closes_it() {
        let mut canopy = CanopyState::new();
        let output_geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let screen = || Some("DP-1".to_string());
        let escape = |canopy: &mut CanopyState| {
            canopy.handle_key_press(Keysym::from(keysyms::KEY_Escape), ModifiersState::default());
        };

        canopy.toggle_apps_on_output(screen());
        assert!(canopy.is_open());
        assert_eq!(canopy.mode, CanopyMode::Applications);
        assert_eq!(canopy.active_output_name(), Some("DP-1"));
        canopy.toggle_apps_on_output(screen());
        assert!(!canopy.is_open());

        // Escape borra primero lo escrito; después cierra, sin pasar por el buscador.
        canopy.toggle_apps_on_output(screen());
        canopy.query.push_str("term");
        escape(&mut canopy);
        assert!(canopy.is_open() && canopy.query.is_empty());
        assert_eq!(canopy.mode, CanopyMode::Applications);
        escape(&mut canopy);
        assert!(!canopy.is_open());

        // Desde el buscador se pasa a la lista, y Escape vuelve a él.
        canopy.open();
        canopy.query.push_str("foto");
        canopy.toggle_apps_on_output(screen());
        assert_eq!(canopy.mode, CanopyMode::Applications);
        assert!(canopy.query.is_empty());
        escape(&mut canopy);
        assert!(canopy.is_open() && canopy.mode == CanopyMode::Search);

        // Con la lista abierta, el clic en su icono del Dock la cierra y ahí se queda; el siguiente la abre.
        canopy.toggle_apps_on_output(screen());
        canopy.handle_pointer_button(output_geo, Point::from((960.0, 1070.0)), 0x110);
        assert!(!canopy.is_open());
        canopy.toggle_apps_on_output(screen());
        assert!(!canopy.is_open());
        canopy.toggle_apps_on_output(screen());
        assert!(canopy.is_open());
    }

    #[test]
    fn mask_is_strictly_zero_outside_capsule_when_buttons_are_retracted() {
        let mut canopy = CanopyState::new();
        let output_geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        canopy.open();
        canopy.stretch = Spring::settled(0.0);
        let (_, mask_opt, (mw, mh), _) = canopy
            .prepare_frame(output_geo, 1.0, true, false)
            .expect("frame prepared");
        let mask = mask_opt.expect("initial mask");
        assert_eq!((mw, mh), (CANVAS_LOGICAL_W, CANVAS_LOGICAL_H));

        // Esquina superior izquierda (en el margen de sombra fuera de la cápsula): alfa debe ser 0
        assert_eq!(mask[3], 0);
        // Margen derecho fuera de CONTENT_W (x = 695, y = 55): alfa debe ser 0
        let idx_outer_right = ((55 * mw + 695) * 4 + 3) as usize;
        assert_eq!(mask[idx_outer_right], 0);
        // Debajo de la cápsula en estado compacto (x = 350, y = 120): alfa debe ser 0
        let idx_below = ((120 * mw + 350) * 4 + 3) as usize;
        assert_eq!(mask[idx_below], 0);
        // En el estado básico (sin hover), el input es largo (CONTENT_W) y cubre tanto el centro (x = 350) como la derecha (x = 600)
        let idx_center = ((55 * mw + 350) * 4 + 3) as usize;
        assert_eq!(mask[idx_center], 255);
        let idx_right_inside = ((55 * mw + 600) * 4 + 3) as usize;
        assert_eq!(mask[idx_right_inside], 255);
    }

    #[test]
    fn gpu_glass_leaves_the_body_and_the_shadow_to_the_shader() {
        let mut canopy = CanopyState::new();
        let output_geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        canopy.open();
        canopy.stretch = Spring::settled(0.0);
        let (rect, mask, ..) = canopy.prepare_frame(output_geo, 1.0, true, true).unwrap();
        assert!(mask.is_none());
        let Some(Glass::Canopy(glass)) = canopy.glass(rect.loc, 1.0, 1.0, true) else {
            panic!("sin cristal");
        };
        assert_eq!(glass.shape.card, [GUTTER as f32, GUTTER as f32, CONTENT_W as f32, CAPSULE_H as f32]);
        let mut alpha = Vec::new();
        let buffer = canopy.visual_buffer.as_mut().unwrap();
        let _ = buffer.render().draw(|px| {
            alpha.extend(px.chunks_exact(4).map(|p| p[3]));
            Ok::<_, ()>(Vec::new())
        });
        // Ni relleno en mitad de la barra ni sombra debajo.
        assert_eq!(alpha[(55 * CANVAS_LOGICAL_W + 500) as usize], 0);
        assert_eq!(alpha[(86 * CANVAS_LOGICAL_W + 350) as usize], 0);

        // Sin el shader (o con «Reducir transparencia») vuelve la máscara, aunque nada más cambie.
        let (_, mask, ..) = canopy.prepare_frame(output_geo, 1.0, true, false).unwrap();
        assert!(mask.is_some());
        assert!(canopy.glass(rect.loc, 1.0, 1.0, true).is_none());
    }

    fn compact(split: bool) -> Pose {
        Pose { bubbles: BubblePose::rest(split), expand: 0.0, height: CAPSULE_H, stretch: 0.0 }
    }

    #[test]
    fn glass_only_fuses_the_buttons_while_they_gather() {
        let canopy = CanopyState::new();
        assert!(canopy.glass_shape_at(&compact(false)).buttons.is_none());
        let split = canopy.glass_shape_at(&compact(true));
        assert_eq!((split.blend, split.buttons.map(|b| b[0][2])), (0.0, Some(24.0)));
        let mut gathering = compact(true);
        gathering.bubbles.fuse = 1.0;
        assert!(canopy.glass_shape_at(&gathering).blend > 2.0);
        // Desplegada: tarjeta squircle, sin botones.
        let card = canopy.glass_shape_at(&Pose { expand: 1.0, height: 300.0, ..compact(false) });
        assert_eq!((card.exponent, card.radius), (4.2, CARD_RADIUS as f32));
        assert!(card.buttons.is_none());
    }

    #[test]
    fn canopy_splits_on_hover_without_growing_total_width() {
        let canopy = CanopyState::new();
        let (x0, _, w0, _, _) = canopy.capsule_rect_at(&compact(false));
        let (x1, _, w1, _, _) = canopy.capsule_rect_at(&compact(true));
        let centers_hovered = canopy.mode_button_centers_at(&compact(true));
        let last_btn_right = centers_hovered[3].0 + centers_hovered[3].2;

        assert_eq!(x0, GUTTER);
        assert_eq!(w0, CONTENT_W);
        assert_eq!(x1, GUTTER);
        assert_eq!(w1, CAPSULE_W);
        // El borde derecho total al dividirse en cápsula + 4 botones sigue siendo exactamente GUTTER + CONTENT_W
        assert!((last_btn_right - (GUTTER + CONTENT_W)).abs() < 1e-6);
        // Recogidas, las burbujas quedan escondidas dentro de la barra entera.
        for (cx, _, r) in canopy.mode_button_centers_at(&compact(false)) {
            assert!(cx + r < GUTTER + CONTENT_W - CAPSULE_H && r > 0.0);
        }
    }

    #[test]
    fn closing_keeps_the_last_frame_and_fades_it_out() {
        let mut canopy = CanopyState::new();
        let output_geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        canopy.open_on_output(Some("DP-1".to_string()));
        canopy.open_transition = SmoothTransition::settled(1.0);
        canopy.stretch = Spring::settled(0.0);
        canopy.prepare_frame(output_geo, 1.0, true, true).unwrap();
        canopy.close();
        assert!(!canopy.is_open() && canopy.is_visible());
        assert!(canopy.should_render_on_output("DP-1") && !canopy.should_render_on_output("HDMI-A-1"));
        canopy.closing.as_mut().unwrap().started_at -= CLOSE_DURATION / 2;
        let alpha = canopy.prepare_frame(output_geo, 1.0, true, true).unwrap().3;
        assert!((0.2..0.55).contains(&alpha), "{alpha}");
        // Un último fotograma invisible, y nada más.
        canopy.closing.as_mut().unwrap().started_at -= CLOSE_DURATION;
        assert_eq!(canopy.prepare_frame(output_geo, 1.0, true, true).unwrap().3, 0.0);
        canopy.closing.as_mut().unwrap().started_at -= CLOSE_TAIL;
        assert!(!canopy.is_visible());
        assert!(canopy.prepare_frame(output_geo, 1.0, true, true).is_none());
    }

    #[test]
    fn icon_blur_spreads_the_ink_without_losing_it() {
        let (w, h, stride) = (41, 41, 44);
        let mut data = vec![0u8; stride * h];
        for y in 16..25 {
            data[y * stride + 16..y * stride + 25].fill(255);
        }
        let ink = |d: &[u8]| d.iter().map(|v| *v as f64).sum::<f64>();
        let before = ink(&data);
        blur_alpha(&mut data, w, h, stride, 3.0);
        assert!((ink(&data) / before - 1.0).abs() < 0.03);
        assert!(data[20 * stride + 20] < 240 && data[20 * stride + 11] > 5);
        assert_eq!(data[20 * stride + 17], data[20 * stride + 23]);
    }

    #[test]
    fn canopy_only_renders_on_target_output() {
        let mut canopy = CanopyState::new();
        canopy.open_on_output(Some("DP-1".to_string()));
        assert!(canopy.should_render_on_output("DP-1"));
        assert!(!canopy.should_render_on_output("HDMI-A-1"));
        canopy.close();
        assert!(!canopy.should_render_on_output("HDMI-A-1"));
    }

    #[test]
    fn canopy_dragging_app_onto_dock_returns_pin_outcome() {
        let mut canopy = CanopyState::new();
        let output_geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let dock_geo = Rectangle::new((660, 1004).into(), (600, 68).into());

        canopy.open();
        canopy.apps = vec![AppEntry {
            name: "Antigravity".to_string(),
            exec: "/usr/share/antigravity/antigravity %F".to_string(),
            desktop_file: "/usr/share/applications/antigravity-ide.desktop".to_string(),
            icon: "antigravity".to_string(),
            comment: "AI IDE".to_string(),
            categories: "Development;IDE;".to_string(),
            search_terms: "antigravity ide".to_string(),
            folded: OnceCell::new(),
        }];
        canopy.set_mode(CanopyMode::Applications, Instant::now());
        canopy.hovered_row = Some(0);

        let canvas = canopy.canvas_logical_rect(output_geo);
        let press_pt = Point::from((canvas.loc.x as f64 + 60.0, canvas.loc.y as f64 + 160.0));
        assert!(canopy.handle_pointer_button(output_geo, press_pt, 0x110));
        assert!(canopy.is_open());
        assert!(!canopy.is_dragging_app());

        // Arrastrar hacia el Dock
        let drop_pt = Point::from((840.0, 1030.0));
        canopy.update_pointer_motion(output_geo, drop_pt);
        assert!(canopy.is_dragging_app());
        assert_eq!(
            canopy.compute_dock_hover_gap(output_geo, drop_pt, Some(dock_geo)),
            Some(180)
        );

        let outside_pt = Point::from((300.0, 500.0));
        assert_eq!(
            canopy.compute_dock_hover_gap(output_geo, outside_pt, Some(dock_geo)),
            None
        );

        let outcome = canopy
            .handle_pointer_button_release(output_geo, drop_pt, 0x110, Some(dock_geo))
            .expect("outcome on release");
        assert_eq!(
            outcome,
            CanopyPointerReleaseOutcome::PinToDock {
                app: CanopyDragApp {
                    name: "Antigravity".to_string(),
                    icon: "antigravity".to_string(),
                    command: "/usr/share/antigravity/antigravity".to_string(),
                    desktop_file: "/usr/share/applications/antigravity-ide.desktop".to_string(),
                    matchers: vec!["antigravity-ide".to_string(), "antigravity".to_string(),],
                },
                insert_at_dock_x: Some(180),
            }
        );
        assert!(!canopy.is_open());

        // Arrastrar hacia el escritorio (fuera de la tarjeta de Canopy y fuera del Dock)
        canopy.open_on_output(None);
        canopy.apps = vec![AppEntry {
            name: "Antigravity".to_string(),
            exec: "/usr/share/antigravity/antigravity".to_string(),
            desktop_file: "/usr/share/applications/antigravity-ide.desktop".to_string(),
            icon: "antigravity".to_string(),
            comment: "AI IDE".to_string(),
            categories: "Development;IDE;".to_string(),
            search_terms: "antigravity ide".to_string(),
            folded: OnceCell::new(),
        }];
        canopy.set_mode(CanopyMode::Applications, Instant::now());
        canopy.hovered_row = Some(0);
        assert!(canopy.handle_pointer_button(output_geo, press_pt, 0x110));
        let desktop_pt = Point::from((220.0, 260.0));
        canopy.update_pointer_motion(output_geo, desktop_pt);
        assert!(canopy.is_dragging_app());
        let desktop_outcome = canopy
            .handle_pointer_button_release(output_geo, desktop_pt, 0x110, Some(dock_geo))
            .expect("desktop drop outcome");
        assert_eq!(
            desktop_outcome,
            CanopyPointerReleaseOutcome::CreateDesktopShortcut {
                app: CanopyDragApp {
                    name: "Antigravity".to_string(),
                    icon: "antigravity".to_string(),
                    command: "/usr/share/antigravity/antigravity".to_string(),
                    desktop_file: "/usr/share/applications/antigravity-ide.desktop".to_string(),
                    matchers: vec!["antigravity-ide".to_string(), "antigravity".to_string(),],
                },
                drop_loc: desktop_pt,
            }
        );
        assert!(!canopy.is_open());
    }

    #[test]
    fn dock_icon_drag_and_poof_lifecycle() {
        let mut canopy = CanopyState::new();
        assert!(!canopy.has_active_drag_or_poof());

        canopy.start_dock_icon_drag(
            "Archivos".to_string(),
            "org.gnome.Nautilus".to_string(),
            Point::from((600.0, 1020.0)),
        );
        assert!(canopy.has_active_drag_or_poof());

        canopy.update_dock_drag_location(Point::from((620.0, 820.0)));
        canopy.end_dock_icon_drag(true, Some(Point::from((620.0, 820.0))));
        assert!(
            canopy.has_active_drag_or_poof(),
            "Al soltar fuera del Dock debe quedar activa la animación Poof"
        );

        let mut surface = ImageSurface::create(Format::ARgb32, 128, 128).unwrap();
        let ctx = Context::new(&surface).unwrap();
        draw_poof_smoke_cloud(&ctx, 64.0, 0.35);
        drop(ctx);
        surface.flush();
        let data = surface.data().unwrap();
        assert!(
            data.chunks_exact(4).any(|px| px[3] > 0),
            "La nube Poof debe dibujar píxeles visibles"
        );
    }

    #[test]
    fn reactive_inotify_indexer_detects_install_update_missing_dir_and_uninstall() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("malus-canopy-inotify-test-{unique}"));
        let app_dir = root.join("applications");
        let late_flatpak_dir = root.join("flatpak_exports/applications");
        fs::create_dir_all(&app_dir).unwrap();

        let indexer = ReactiveCanopyIndex::start_with_dirs(
            vec![app_dir.clone(), late_flatpak_dir.clone()],
            Duration::from_millis(25),
        );
        assert!(indexer.snapshot_apps().1.is_empty());

        let wait_apps = |pred: &dyn Fn(&[AppEntry]) -> bool| -> Vec<AppEntry> {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                let (_, apps) = indexer.snapshot_apps();
                if pred(&apps) {
                    return apps;
                }
                assert!(
                    Instant::now() < deadline,
                    "Timeout esperando actualización reactiva inotify de apps; estado actual: {:?}",
                    apps.iter().map(|a| &a.name).collect::<Vec<_>>()
                );
                std::thread::sleep(Duration::from_millis(15));
            }
        };

        // 1. Instalar una aplicación nueva (.desktop)
        let demo_path = app_dir.join("demo-app.desktop");
        fs::write(
            &demo_path,
            "[Desktop Entry]\nType=Application\nName=DemoApp\nExec=/usr/bin/true\n",
        )
        .unwrap();
        let apps = wait_apps(&|a| a.iter().any(|e| e.name == "DemoApp"));
        assert_eq!(apps.len(), 1);

        // 2. Actualizar el archivo .desktop existente
        fs::write(
            &demo_path,
            "[Desktop Entry]\nType=Application\nName=DemoApp Renovada\nExec=/usr/bin/true\n",
        )
        .unwrap();
        wait_apps(&|a| a.iter().any(|e| e.name == "DemoApp Renovada"));

        // 3. Crear un directorio que no existía al arrancar (p. ej. Flatpak) y añadir una app
        fs::create_dir_all(&late_flatpak_dir).unwrap();
        fs::write(
            late_flatpak_dir.join("flatpak-app.desktop"),
            "[Desktop Entry]\nType=Application\nName=FlatpakApp\nExec=/usr/bin/true\n",
        )
        .unwrap();
        wait_apps(&|a| {
            a.iter().any(|e| e.name == "DemoApp Renovada")
                && a.iter().any(|e| e.name == "FlatpakApp")
        });

        // 4. Desinstalar la primera app y confirmar que desaparece
        fs::remove_file(&demo_path).unwrap();
        let remaining = wait_apps(&|a| {
            !a.iter().any(|e| e.name == "DemoApp Renovada")
                && a.iter().any(|e| e.name == "FlatpakApp")
        });
        assert_eq!(remaining.len(), 1);

        drop(indexer);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn canopy_keeps_malus_terminal_alongside_other_terminals_with_same_name() {
        let dir = std::env::temp_dir().join(format!(
            "malus-canopy-term-dedup-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(
            dir.join("org.gnome.Ptyxis.desktop"),
            "[Desktop Entry]\nType=Application\nName=Terminal\nExec=ptyxis\nIcon=org.gnome.Ptyxis\n",
        )
        .unwrap();
        fs::write(
            dir.join("dev.malus.Terminal.desktop"),
            "[Desktop Entry]\nType=Application\nName=Terminal\nExec=malus-de-terminal\nIcon=dev.malus.Terminal\n",
        )
        .unwrap();

        let apps = index_applications_in_dirs(&[dir.clone()]);
        assert_eq!(apps.len(), 2);
        assert!(apps[0].desktop_file.ends_with("dev.malus.Terminal.desktop"));
        assert_eq!(apps[0].icon, "dev.malus.Terminal");
        assert!(apps[1].desktop_file.ends_with("org.gnome.Ptyxis.desktop"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn canopy_excludes_apps_launcher_entry() {
        let dir = std::env::temp_dir().join(format!(
            "malus-canopy-exclude-apps-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(
            dir.join("dev.malus.Apps.desktop"),
            "[Desktop Entry]\nType=Application\nName=Apps\nName[es]=Aplicaciones\nExec=malus-de-canopy --apps\nIcon=dev.malus.Apps\n",
        )
        .unwrap();
        fs::write(
            dir.join("dev.malus.Notes.desktop"),
            "[Desktop Entry]\nType=Application\nName=Notes\nExec=malus-de-notes\nIcon=dev.malus.Notes\n",
        )
        .unwrap();

        let apps = index_applications_in_dirs(&[dir.clone()]);
        assert_eq!(apps.len(), 1);
        assert!(apps[0].desktop_file.ends_with("dev.malus.Notes.desktop"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn canopy_loads_malus_terminal_and_clipboard_svg_icons() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let icons_dir = manifest_dir.join("../../data/icons");
        for file in [
            "terminal-logo.svg",
            "clipboard-logo.svg",
            "passwords-logo.svg",
            "preview-logo.svg",
            "notes-logo.svg",
            "store-logo.svg",
            "settings-logo.svg",
            "apps-logo.svg",
        ] {
            let p = icons_dir.join(file);
            let surf = load_icon_surface(p.to_str().unwrap(), 34);
            assert!(surf.is_some(), "load_icon_surface falló para {}", p.display());
            let surf = surf.unwrap();
            assert_eq!(surf.width(), 34);
            assert_eq!(surf.height(), 34);
        }
    }
}

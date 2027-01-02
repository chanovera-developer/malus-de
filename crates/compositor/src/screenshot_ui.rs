//! Interfaz de captura de pantalla: la barra flotante, su menú de opciones, la selección y la ventana
//! señalada. Aquí están el estado y la entrada; el dibujo, en [`paint`].

use cairo::{Context, Format, ImageSurface};
use malus_de_common::{
    i18n::{t, tf},
    screenshot::{ScreenshotConfig, ScreenshotDestination},
};
use smithay::{
    backend::input::ButtonState,
    input::{
        keyboard::{keysyms, Keysym, ModifiersState},
        pointer::CursorIcon,
    },
    utils::{Logical, Physical, Point, Rectangle},
};
use std::time::{Duration, Instant};
use tracing::info;

mod paint;
#[cfg(test)]
mod tests;

pub use paint::{path_squircle_rect, CaptureFrame, SCRIM_ALPHA};

/// El puntero de cámara no existe en los temas de cursores: usa un nombre que ningún programa pide y el
/// backend pone en su lugar [`paint::camera_cursor`].
pub const CAMERA_CURSOR: CursorIcon = CursorIcon::DndAsk;
pub use paint::camera_cursor;

const TOOLBAR_HEIGHT: f64 = 50.0;
/// Squircle con la misma curva visible que el radio de 20 px de macOS.
const TOOLBAR_RADIUS: f64 = 24.0;
const TOOLBAR_PADDING: f64 = 7.0;
/// De un icono de modo al siguiente; los de grabar van más separados, por el punto de la esquina.
const MODE_PITCH: f64 = 48.0;
const RECORD_PITCH: f64 = 56.0;
const MODE_PLATE: (f64, f64) = (44.0, 36.0);
const ACTION_WIDTH: f64 = 83.5;
const TOOLBAR_BOTTOM_MARGIN: f64 = 80.0;
/// La barra no puede quedar debajo de la barra superior.
const TOOLBAR_MIN_Y: f64 = 40.0;
const SCREEN_MARGIN: f64 = 10.0;

const TOOLTIP_HEIGHT: f64 = 18.0;
const TOOLTIP_GAP: f64 = 12.0;
const TOOLTIP_PAD: f64 = 12.0;
const TOOLTIP_FONT: f64 = 11.0;
const TOOLTIP_DELAY: Duration = Duration::from_millis(350);

const MENU_RADIUS: f64 = 17.0;
const MENU_PAD: f64 = 4.5;
const MENU_ROW: f64 = 24.0;
const MENU_HEADER: f64 = 25.0;
const MENU_SEPARATOR: f64 = 10.0;
const MENU_TEXT_X: f64 = 30.0;
const MENU_TEXT_RIGHT: f64 = 16.5;
const MENU_FONT: f64 = 13.0;
const MENU_HEADER_FONT: f64 = 11.0;

const MIN_SELECTION_SIZE: f64 = 10.0;
const MIN_RESIZE_HANDLE_SIZE: f64 = 24.0;
/// Alcance de los tiradores y de los bordes de la selección.
const HANDLE_REACH: f64 = 12.0;
const EDGE_REACH: f64 = 5.0;
const BADGE_HEIGHT: f64 = 20.0;
const BADGE_PAD: f64 = 13.0;
const BADGE_GAP: f64 = 20.0;
const BADGE_FONT: f64 = 11.0;

const ACTION_FADE: Duration = Duration::from_millis(320);
const TOOLBAR_FADE: Duration = Duration::from_millis(160);

fn clamp_selection_to_bounds(area: SelectionArea, sw: f64, sh: f64) -> SelectionArea {
    let sw = if sw.is_finite() && sw > 0.0 { sw } else { 1.0 };
    let sh = if sh.is_finite() && sh > 0.0 { sh } else { 1.0 };
    let min_w = MIN_SELECTION_SIZE.min(sw);
    let min_h = MIN_SELECTION_SIZE.min(sh);

    let raw_x = if area.x.is_finite() { area.x } else { 0.0 };
    let raw_y = if area.y.is_finite() { area.y } else { 0.0 };
    let raw_w = if area.width.is_finite() {
        area.width
    } else {
        min_w
    };
    let raw_h = if area.height.is_finite() {
        area.height
    } else {
        min_h
    };

    let max_x = (sw - min_w).max(0.0);
    let max_y = (sh - min_h).max(0.0);
    let x = raw_x.clamp(0.0, max_x);
    let y = raw_y.clamp(0.0, max_y);
    let max_w = (sw - x).max(min_w);
    let max_h = (sh - y).max(min_h);
    let width = raw_w.clamp(min_w, max_w);
    let height = raw_h.clamp(min_h, max_h);

    SelectionArea {
        x,
        y,
        width,
        height,
    }
}

/// Ancho del texto en la letra de la interfaz.
fn text_width(text: &str, size: f64, font: paint::Font) -> f64 {
    let Ok(surface) = ImageSurface::create(Format::ARgb32, 1, 1) else {
        return 0.0;
    };
    let Ok(ctx) = Context::new(&surface) else {
        return 0.0;
    };
    paint::set_font(&ctx, size, font);
    ctx.text_extents(text).map_or(0.0, |e| e.x_advance())
}

/// Lo que tiene que hacer el compositor después de un clic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotPointerResult {
    Ignored,
    Consumed,
    TriggerAction,
    StopRecording,
    /// Elegir la carpeta de «Otra ubicación…».
    ChooseFolder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotUiMode {
    CaptureFull,
    CaptureWindow,
    CaptureArea,
    OcrArea,
    RecordFull,
    RecordWindow,
    RecordArea,
}

impl ScreenshotUiMode {
    const ALL: [Self; 7] = [
        Self::CaptureFull,
        Self::CaptureWindow,
        Self::CaptureArea,
        Self::OcrArea,
        Self::RecordFull,
        Self::RecordWindow,
        Self::RecordArea,
    ];

    pub fn is_video(&self) -> bool {
        matches!(self, Self::RecordFull | Self::RecordWindow | Self::RecordArea)
    }

    pub fn is_area(&self) -> bool {
        matches!(self, Self::CaptureArea | Self::RecordArea | Self::OcrArea)
    }

    /// Se elige señalando una ventana.
    pub fn picks_window(&self) -> bool {
        matches!(self, Self::CaptureWindow | Self::RecordWindow)
    }

    pub fn is_ocr(&self) -> bool {
        matches!(self, Self::OcrArea)
    }

    /// Nombre con el que se recuerda en los ajustes.
    fn as_str(self) -> &'static str {
        match self {
            Self::CaptureFull => "full",
            Self::CaptureWindow => "window",
            Self::CaptureArea => "area",
            Self::OcrArea => "ocr",
            Self::RecordFull => "record-full",
            Self::RecordWindow => "record-window",
            Self::RecordArea => "record-area",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == name)
    }

    fn tip(self) -> &'static str {
        t(match self {
            Self::CaptureFull => "compositor.screenshot.tip_full",
            Self::CaptureWindow => "compositor.screenshot.tip_window",
            Self::CaptureArea => "compositor.screenshot.tip_area",
            Self::OcrArea => "compositor.screenshot.tip_ocr",
            Self::RecordFull => "compositor.screenshot.tip_record_full",
            Self::RecordWindow => "compositor.screenshot.tip_record_window",
            Self::RecordArea => "compositor.screenshot.tip_record_area",
        })
    }
}

/// Lo que se captura al pulsar en el modo de ventana.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureTarget {
    Window(u64),
    /// El Dock o la barra superior: se recorta de la pantalla.
    Layer,
    /// El fondo de pantalla, sin nada encima.
    Desktop,
}

/// Lo que hay bajo el puntero en el modo de ventana.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoveredTarget {
    pub target: CaptureTarget,
    /// Respecto a la esquina de la pantalla, y recortado a ella.
    pub rect: Rectangle<i32, Logical>,
    pub radius: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct SelectionArea {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl SelectionArea {
    fn contains(&self, x: f64, y: f64) -> bool {
        (self.x..=self.x + self.width).contains(&x) && (self.y..=self.y + self.height).contains(&y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HandleType {
    None,
    MoveBox,
    MoveToolbar,
    NorthWest,
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
    NewSelection,
}

impl HandleType {
    const RESIZE: [Self; 8] = [
        Self::NorthWest,
        Self::North,
        Self::NorthEast,
        Self::East,
        Self::SouthEast,
        Self::South,
        Self::SouthWest,
        Self::West,
    ];

    /// Dónde está en la selección: -1, 0 o 1 en cada eje, del borde izquierdo o superior al contrario.
    fn side(self) -> Option<(f64, f64)> {
        Some(match self {
            Self::NorthWest => (-1.0, -1.0),
            Self::North => (0.0, -1.0),
            Self::NorthEast => (1.0, -1.0),
            Self::East => (1.0, 0.0),
            Self::SouthEast => (1.0, 1.0),
            Self::South => (0.0, 1.0),
            Self::SouthWest => (-1.0, 1.0),
            Self::West => (-1.0, 0.0),
            _ => return None,
        })
    }

    fn position(self, r: SelectionArea) -> Option<(f64, f64)> {
        let (sx, sy) = self.side()?;
        Some((r.x + r.width * (sx + 1.0) * 0.5, r.y + r.height * (sy + 1.0) * 0.5))
    }

    /// Tirador, borde o interior de la selección que hay en el punto; fuera, empieza una nueva.
    fn at(r: SelectionArea, x: f64, y: f64) -> Self {
        for handle in Self::RESIZE {
            let (hx, hy) = handle.position(r).unwrap_or_default();
            if (x - hx).hypot(y - hy) <= HANDLE_REACH {
                return handle;
            }
        }
        let along_x = (r.x..=r.x + r.width).contains(&x);
        let along_y = (r.y..=r.y + r.height).contains(&y);
        for (handle, distance, along) in [
            (Self::West, x - r.x, along_y),
            (Self::East, x - r.x - r.width, along_y),
            (Self::North, y - r.y, along_x),
            (Self::South, y - r.y - r.height, along_x),
        ] {
            if along && distance.abs() <= EDGE_REACH {
                return handle;
            }
        }
        if r.contains(x, y) {
            Self::MoveBox
        } else {
            Self::NewSelection
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolbarItem {
    Close,
    Mode(ScreenshotUiMode),
    StopRecording,
    Options,
    Action,
}

/// Lo que va en la barra, de izquierda a derecha y desde su borde.
struct ToolbarLayout {
    /// Elemento, `x` y ancho.
    items: Vec<(ToolbarItem, f64, f64)>,
    separators: [f64; 2],
    /// Con el botón de capturar.
    full_width: f64,
    /// Sin él.
    compact_width: f64,
}

impl ToolbarLayout {
    fn new(is_recording: bool) -> Self {
        use ScreenshotUiMode::*;
        let mut items = vec![(ToolbarItem::Close, 12.5, 20.0)];
        let mode = |center: f64, mode| (ToolbarItem::Mode(mode), center - MODE_PLATE.0 * 0.5, MODE_PLATE.0);
        let mut center = 63.5;
        for m in [CaptureFull, CaptureWindow, CaptureArea, OcrArea] {
            items.push(mode(center, m));
            center += MODE_PITCH;
        }
        let first = center - MODE_PITCH + 30.5;
        let second = if is_recording {
            items.push((ToolbarItem::StopRecording, first + 21.0, 28.0));
            first + 71.0
        } else {
            for (i, m) in [RecordFull, RecordWindow, RecordArea].into_iter().enumerate() {
                items.push(mode(first + 37.5 + RECORD_PITCH * i as f64, m));
            }
            first + 69.5 + RECORD_PITCH * 2.0
        };
        items.push((ToolbarItem::Options, second + 7.0, 87.0));
        items.push((ToolbarItem::Action, second + 98.5, ACTION_WIDTH));
        Self {
            items,
            separators: [first, second],
            full_width: second + 98.5 + ACTION_WIDTH + TOOLBAR_PADDING,
            compact_width: second + 101.0,
        }
    }

    fn slot(&self, wanted: ToolbarItem) -> Option<(f64, f64)> {
        self.items.iter().find(|(item, ..)| *item == wanted).map(|(_, x, w)| (*x, *w))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuItem {
    Save(ScreenshotDestination),
    OtherFolder,
    Timer(u32),
    Thumbnail,
    RememberSelection,
    Pointer,
    Microphone,
    Lossless,
}

enum MenuRow {
    Header(&'static str),
    Item(MenuItem, String),
    Separator,
}

impl MenuRow {
    fn height(&self) -> f64 {
        match self {
            Self::Header(_) => MENU_HEADER,
            Self::Item(..) => MENU_ROW,
            Self::Separator => MENU_SEPARATOR,
        }
    }
}

/// Valor que va hacia 0 o 1 con el tiempo.
#[derive(Clone, Copy)]
struct Fade {
    from: f64,
    to: f64,
    start: Option<Instant>,
    length: Duration,
}

impl Fade {
    fn new(value: f64, length: Duration) -> Self {
        Self { from: value, to: value, start: None, length }
    }

    fn value(&self, now: Instant) -> f64 {
        let Some(start) = self.start else {
            return self.to;
        };
        let t = now.saturating_duration_since(start).as_secs_f64() / self.length.as_secs_f64();
        if t >= 1.0 {
            return self.to;
        }
        // Arranca y frena con suavidad.
        self.from + (self.to - self.from) * (t * t * (3.0 - 2.0 * t))
    }

    fn go(&mut self, to: f64, now: Instant) {
        if self.to != to {
            *self = Self { from: self.value(now), to, start: Some(now), length: self.length };
        }
    }

    fn jump(&mut self, to: f64) {
        *self = Self::new(to, self.length);
    }
}

pub struct ScreenshotUiState {
    pub is_open: bool,
    pub mode: ScreenshotUiMode,
    pub config: ScreenshotConfig,
    pub show_options_menu: bool,
    pub target_output: Option<String>,
    pub selection: SelectionArea,
    pub target: Option<HoveredTarget>,
    pub is_recording: bool,
    /// Radio de las esquinas de las ventanas, para señalarlas con su forma.
    pub window_radius: f64,
    /// Se pulsó con Alt: la ventana se captura sin sombra.
    pub without_shadow: bool,
    config_changed: bool,

    // Posición arrastrable de la barra flotante (coordenadas lógicas relativas al monitor)
    toolbar_pos: Option<(f64, f64)>,

    // Estado de interacción
    pointer: (f64, f64),
    active_handle: HandleType,
    drag_start_pointer: (f64, f64),
    drag_start_area: SelectionArea,
    drag_start_toolbar: (f64, f64),
    hovered_item: Option<ToolbarItem>,
    /// Desde cuándo está el puntero sobre `hovered_item`, para la etiqueta.
    hovered_since: Instant,
    hovered_menu_item: Option<MenuItem>,

    /// Cuánto asoma el botón de capturar.
    action: Fade,
    /// La barra se aparta mientras se arrastra la selección por encima.
    toolbar_alpha: Fade,

    painted: paint::Painted,
}

impl ScreenshotUiState {
    pub fn new() -> Self {
        let selection = SelectionArea { x: 200.0, y: 180.0, width: 800.0, height: 520.0 };
        Self {
            is_open: false,
            mode: ScreenshotUiMode::CaptureArea,
            config: ScreenshotConfig::default(),
            show_options_menu: false,
            target_output: None,
            selection,
            target: None,
            is_recording: false,
            window_radius: 0.0,
            without_shadow: false,
            config_changed: false,
            toolbar_pos: None,
            pointer: (-1.0, -1.0),
            active_handle: HandleType::None,
            drag_start_pointer: (0.0, 0.0),
            drag_start_area: selection,
            drag_start_toolbar: (0.0, 0.0),
            hovered_item: None,
            hovered_since: Instant::now(),
            hovered_menu_item: None,
            action: Fade::new(1.0, ACTION_FADE),
            toolbar_alpha: Fade::new(1.0, TOOLBAR_FADE),
            painted: paint::Painted::default(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// Pone los ajustes guardados. Va antes de abrir.
    pub fn apply_config(&mut self, config: ScreenshotConfig) {
        if let Some(mode) = config.mode.as_deref().and_then(ScreenshotUiMode::parse) {
            self.mode = mode;
        }
        if let Some([x, y, width, height]) = config.selection {
            self.selection = SelectionArea { x, y, width, height };
        }
        self.toolbar_pos = config.toolbar.map(|[x, y]| (x, y));
        self.config = config;
        self.config_changed = false;
    }

    /// Los ajustes, si hay algo nuevo que guardar.
    pub fn take_changed_config(&mut self) -> Option<ScreenshotConfig> {
        std::mem::take(&mut self.config_changed).then(|| {
            let r = self.selection;
            self.config.selection =
                self.config.remember_selection.then_some([r.x, r.y, r.width, r.height]);
            self.config.toolbar = self.toolbar_pos.map(|(x, y)| [x, y]);
            self.config.clone()
        })
    }

    pub fn open_with_mode(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        output_name: String,
        mode: ScreenshotUiMode,
    ) {
        self.mode = mode;
        self.open(output_geo, output_name);
    }

    pub fn open(&mut self, output_geo: Rectangle<i32, Logical>, output_name: String) {
        self.is_open = true;
        self.target_output = Some(output_name);
        self.show_options_menu = false;
        self.hovered_item = None;
        self.hovered_menu_item = None;
        self.target = None;
        self.without_shadow = false;
        self.active_handle = HandleType::None;
        self.pointer = (-1.0, -1.0);
        // Mientras se graba, el botón de detener ocupa el sitio de los modos de grabación.
        if self.is_recording && self.mode.is_video() {
            self.mode = ScreenshotUiMode::CaptureArea;
        }
        self.action.jump(f64::from(u8::from(self.has_action())));
        self.toolbar_alpha.jump(1.0);

        let sw = (output_geo.size.w as f64).max(1.0);
        let sh = (output_geo.size.h as f64).max(1.0);
        let min_w = MIN_SELECTION_SIZE.min(sw);
        let min_h = MIN_SELECTION_SIZE.min(sh);
        let r = self.selection;
        let usable = [r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite())
            && r.width > min_w
            && r.height > min_h
            && r.x < sw - min_w
            && r.y < sh - min_h
            && r.x + r.width > min_w
            && r.y + r.height > min_h;
        if !self.config.remember_selection || !usable {
            let init_w = (sw * 0.55).min(960.0).max(320.0).min(sw);
            let init_h = (sh * 0.50).min(640.0).max(240.0).min(sh);
            self.selection = SelectionArea {
                x: ((sw - init_w) * 0.5).max(0.0).round(),
                y: ((sh - init_h) * 0.5 - 20.0)
                    .max(40.0)
                    .min((sh - init_h).max(0.0))
                    .round(),
                width: init_w.round(),
                height: init_h.round(),
            };
        }
        self.selection = clamp_selection_to_bounds(self.selection, sw, sh);
        info!("Barra de captura abierta en una pantalla de {sw} × {sh}");
    }

    pub fn clamped_selection(&self, output_geo: Rectangle<i32, Logical>) -> SelectionArea {
        clamp_selection_to_bounds(
            self.selection,
            output_geo.size.w as f64,
            output_geo.size.h as f64,
        )
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.show_options_menu = false;
        self.hovered_item = None;
        self.hovered_menu_item = None;
        self.target = None;
        self.active_handle = HandleType::None;
        self.painted = paint::Painted::default();
        malus_de_common::memory::release_free_heap();
        info!("Barra de captura cerrada");
    }

    pub fn should_render_on_output(&self, output_name: &str) -> bool {
        self.is_open
            && self.target_output.as_deref().is_none_or(|target| target == output_name)
    }

    /// Destino que se usará: el elegido, si vale para lo que se va a capturar.
    pub fn destination(&self) -> ScreenshotDestination {
        let video = self.mode.is_video();
        match self.config.destination.unwrap_or(ScreenshotDestination::Desktop) {
            ScreenshotDestination::Folder if self.config.folder.is_none() => ScreenshotDestination::Desktop,
            d if video && self.config.directory(d, video).is_none() => ScreenshotDestination::Screenshots,
            d => d,
        }
    }

    /// El botón de capturar solo sobra en los modos de ventana cuando no hay ninguna señalada.
    fn has_action(&self) -> bool {
        !self.mode.picks_window() || self.target.is_some()
    }

    fn set_mode(&mut self, mode: ScreenshotUiMode) {
        self.show_options_menu = false;
        if self.mode != mode {
            self.mode = mode;
            self.target = None;
            self.config.mode = Some(mode.as_str().to_string());
            self.config_changed = true;
        }
    }

    fn layout(&self) -> ToolbarLayout {
        ToolbarLayout::new(self.is_recording)
    }

    /// Con el botón de capturar entero: es lo que decide dónde cabe la barra.
    fn full_toolbar_rect(&self, sw: f64, sh: f64) -> (f64, f64, f64, f64) {
        let (w, h) = (self.layout().full_width, TOOLBAR_HEIGHT);
        let max_x = (sw - w - SCREEN_MARGIN).max(SCREEN_MARGIN);
        let max_y = (sh - h - SCREEN_MARGIN).max(TOOLBAR_MIN_Y);
        let (x, y) = self
            .toolbar_pos
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .unwrap_or(((sw - w) * 0.5, sh - h - TOOLBAR_BOTTOM_MARGIN));
        (
            x.clamp(SCREEN_MARGIN, max_x).round(),
            y.clamp(TOOLBAR_MIN_Y.min(max_y), max_y).round(),
            w,
            h,
        )
    }

    fn toolbar_rect(&self, sw: f64, sh: f64, now: Instant) -> (f64, f64, f64, f64) {
        let (x, y, full, h) = self.full_toolbar_rect(sw, sh);
        let compact = self.layout().compact_width;
        (x, y, compact + (full - compact) * self.action.value(now), h)
    }

    /// Elemento de la barra que hay en el punto; `Some(None)` si es un hueco de la barra.
    fn toolbar_hit(&self, x: f64, y: f64, (sw, sh): (f64, f64), now: Instant) -> Option<Option<ToolbarItem>> {
        let (bx, by, bw, bh) = self.toolbar_rect(sw, sh, now);
        if !(bx..=bx + bw).contains(&x) || !(by..=by + bh).contains(&y) {
            return None;
        }
        let inside = (by + TOOLBAR_PADDING..=by + bh - TOOLBAR_PADDING).contains(&y);
        let rel = x - bx;
        Some(self.layout().items.into_iter().find_map(|(item, ix, iw)| {
            let shown = item != ToolbarItem::Action || self.has_action();
            (inside && shown && (ix..=ix + iw).contains(&rel)).then_some(item)
        }))
    }

    fn menu_rows(&self) -> Vec<MenuRow> {
        use ScreenshotDestination as D;
        let video = self.mode.is_video();
        let mut rows = Vec::new();
        let item = |item, key: &'static str| MenuRow::Item(item, t(key).to_string());
        if !self.mode.is_ocr() {
            rows.push(MenuRow::Header(t("compositor.screenshot.menu_save_to")));
            rows.push(item(MenuItem::Save(D::Desktop), "compositor.screenshot.dest_desktop"));
            rows.push(item(MenuItem::Save(D::Documents), "compositor.screenshot.dest_documents"));
            let folder = if video {
                "compositor.screenshot.dest_recordings"
            } else {
                "compositor.screenshot.dest_screenshots"
            };
            rows.push(item(MenuItem::Save(D::Screenshots), folder));
            if !video {
                rows.push(item(MenuItem::Save(D::Clipboard), "compositor.screenshot.dest_clipboard"));
                rows.push(item(MenuItem::Save(D::Mail), "compositor.screenshot.dest_mail"));
                rows.push(item(MenuItem::Save(D::Preview), "compositor.screenshot.dest_preview"));
            }
            if let Some(name) = self.config.folder.as_deref().and_then(|p| p.file_name()) {
                rows.push(MenuRow::Item(
                    MenuItem::Save(D::Folder),
                    shorten(&name.to_string_lossy(), 26),
                ));
            }
            rows.push(item(MenuItem::OtherFolder, "compositor.screenshot.dest_other"));
            rows.push(MenuRow::Separator);
        }
        rows.push(MenuRow::Header(t("compositor.screenshot.menu_timer")));
        rows.push(item(MenuItem::Timer(0), "compositor.screenshot.timer_none"));
        rows.push(item(MenuItem::Timer(5), "compositor.screenshot.timer_5s"));
        rows.push(item(MenuItem::Timer(10), "compositor.screenshot.timer_10s"));
        rows.push(MenuRow::Separator);
        rows.push(MenuRow::Header(t("compositor.screenshot.menu_options")));
        if !self.mode.is_ocr() {
            rows.push(item(MenuItem::Thumbnail, "compositor.screenshot.opt_thumbnail"));
        }
        rows.push(item(MenuItem::RememberSelection, "compositor.screenshot.opt_remember_selection"));
        if video {
            rows.push(MenuRow::Separator);
            rows.push(MenuRow::Header(t("compositor.screenshot.menu_record")));
            rows.push(item(MenuItem::Microphone, "compositor.screenshot.opt_record_mic"));
            rows.push(item(MenuItem::Lossless, "compositor.screenshot.opt_lossless_video"));
        } else if !self.mode.is_ocr() {
            rows.push(MenuRow::Separator);
            rows.push(MenuRow::Header(t("compositor.screenshot.menu_capture")));
            rows.push(item(MenuItem::Pointer, "compositor.screenshot.opt_pointer"));
        }
        rows
    }

    fn is_checked(&self, item: MenuItem) -> bool {
        match item {
            MenuItem::Save(destination) => self.destination() == destination,
            MenuItem::OtherFolder => false,
            MenuItem::Timer(seconds) => self.config.timer_seconds == seconds,
            MenuItem::Thumbnail => self.config.floating_thumbnail,
            MenuItem::RememberSelection => self.config.remember_selection,
            MenuItem::Pointer => self.config.show_pointer,
            MenuItem::Microphone => self.config.record_microphone,
            MenuItem::Lossless => self.config.lossless_video,
        }
    }

    fn choose_menu_item(&mut self, item: MenuItem) -> ScreenshotPointerResult {
        let config = &mut self.config;
        match item {
            MenuItem::Save(destination) => config.destination = Some(destination),
            MenuItem::OtherFolder => return ScreenshotPointerResult::ChooseFolder,
            MenuItem::Timer(seconds) => config.timer_seconds = seconds,
            MenuItem::Thumbnail => config.floating_thumbnail ^= true,
            MenuItem::RememberSelection => config.remember_selection ^= true,
            MenuItem::Pointer => config.show_pointer ^= true,
            MenuItem::Microphone => config.record_microphone ^= true,
            MenuItem::Lossless => config.lossless_video ^= true,
        }
        self.config_changed = true;
        ScreenshotPointerResult::Consumed
    }

    /// El menú sale del texto «Opciones» y tapa media barra, como en macOS.
    fn menu_rect(&self, sw: f64, sh: f64) -> (f64, f64, f64, f64) {
        let rows = self.menu_rows();
        let widest = rows
            .iter()
            .map(|row| match row {
                MenuRow::Header(text) => text_width(text, MENU_HEADER_FONT, paint::Font::Bold),
                MenuRow::Item(_, text) => text_width(text, MENU_FONT, paint::Font::Normal),
                MenuRow::Separator => 0.0,
            })
            .fold(0.0, f64::max);
        let w = (MENU_TEXT_X + widest + MENU_TEXT_RIGHT).ceil();
        let h = MENU_PAD * 2.0 + rows.iter().map(MenuRow::height).sum::<f64>();
        let (bx, by, _, bh) = self.full_toolbar_rect(sw, sh);
        let options = self.layout().slot(ToolbarItem::Options).map_or(0.0, |(x, _)| x);
        let x = (bx + options).clamp(SCREEN_MARGIN, (sw - w - SCREEN_MARGIN).max(SCREEN_MARGIN));
        let middle = by + bh * 0.5;
        let y = if middle - 5.0 - h >= SCREEN_MARGIN {
            middle - 5.0 - h
        } else {
            (middle + 5.0).min((sh - h - SCREEN_MARGIN).max(SCREEN_MARGIN))
        };
        (x.round(), y.round(), w, h)
    }

    /// Fila del menú en el punto; `Some(None)` si es una cabecera o un separador.
    fn menu_hit(&self, x: f64, y: f64, sw: f64, sh: f64) -> Option<Option<MenuItem>> {
        if !self.show_options_menu {
            return None;
        }
        let (mx, my, mw, mh) = self.menu_rect(sw, sh);
        if !(mx..=mx + mw).contains(&x) || !(my..=my + mh).contains(&y) {
            return None;
        }
        let mut top = my + MENU_PAD;
        for row in self.menu_rows() {
            let bottom = top + row.height();
            if (top..bottom).contains(&y) {
                return Some(match row {
                    MenuRow::Item(item, _) => Some(item),
                    _ => None,
                });
            }
            top = bottom;
        }
        Some(None)
    }

    /// Etiqueta del elemento señalado: texto y rectángulo.
    fn tooltip(&self, sw: f64, sh: f64, now: Instant) -> Option<(&'static str, (f64, f64, f64, f64))> {
        let item = self.hovered_item?;
        let waited = now.saturating_duration_since(self.hovered_since) >= TOOLTIP_DELAY;
        if !waited || self.show_options_menu || self.active_handle != HandleType::None {
            return None;
        }
        let text = match item {
            ToolbarItem::Close => t("compositor.screenshot.tip_close"),
            ToolbarItem::Mode(mode) => mode.tip(),
            ToolbarItem::StopRecording => t("compositor.screenshot.tip_stop"),
            ToolbarItem::Options | ToolbarItem::Action => return None,
        };
        let (ix, iw) = self.layout().slot(item)?;
        let (bx, by, _, bh) = self.full_toolbar_rect(sw, sh);
        let w = (text_width(text, TOOLTIP_FONT, paint::Font::Normal) + TOOLTIP_PAD * 2.0).ceil();
        let x = (bx + ix + (iw - w) * 0.5).clamp(SCREEN_MARGIN, (sw - w - SCREEN_MARGIN).max(SCREEN_MARGIN));
        let above = by - TOOLTIP_GAP - TOOLTIP_HEIGHT;
        let y = if above >= SCREEN_MARGIN { above } else { by + bh + TOOLTIP_GAP };
        Some((text, (x.round(), y, w, TOOLTIP_HEIGHT)))
    }

    /// Medidas de la selección, junto al tirador que se arrastra y por fuera de ella.
    fn badge(&self, sw: f64, sh: f64) -> Option<(String, (f64, f64, f64, f64))> {
        if !self.mode.is_area() {
            return None;
        }
        let r = clamp_selection_to_bounds(self.selection, sw, sh);
        let handle = match self.active_handle {
            HandleType::NewSelection => {
                let right = self.pointer.0 >= self.drag_start_pointer.0;
                let below = self.pointer.1 >= self.drag_start_pointer.1;
                match (right, below) {
                    (true, true) => HandleType::SouthEast,
                    (true, false) => HandleType::NorthEast,
                    (false, true) => HandleType::SouthWest,
                    (false, false) => HandleType::NorthWest,
                }
            }
            handle => handle,
        };
        let (side_x, side_y) = handle.side()?;
        let (hx, hy) = handle.position(r)?;
        let (width, height) = (r.width.round() as i32, r.height.round() as i32);
        let text = if self.mode.is_ocr() {
            tf(
                "compositor.screenshot.ocr_dimensions_badge",
                &[("width", &width.to_string()), ("height", &height.to_string())],
            )
        } else {
            format!("{width} × {height}")
        };
        let w = (text_width(&text, BADGE_FONT, paint::Font::Mono) + BADGE_PAD * 2.0).ceil();
        let h = BADGE_HEIGHT;
        // Si por fuera no cabe, por dentro.
        let place = |at: f64, side: f64, size: f64, limit: f64| {
            let outer = at + side * (BADGE_GAP + size * 0.5) - size * 0.5;
            let inner = at - side * (BADGE_GAP + size * 0.5) - size * 0.5;
            let fits = outer >= 0.0 && outer + size <= limit;
            (if fits { outer } else { inner }).clamp(0.0, (limit - size).max(0.0)).round()
        };
        // En las esquinas basta con apartarla en vertical.
        let side_x = if side_y != 0.0 { 0.0 } else { side_x };
        Some((text, (place(hx, side_x, w, sw), place(hy, side_y, h, sh), w, h)))
    }

    /// Dónde está el puntero, y qué hay debajo de él en el modo de ventana.
    pub fn update_pointer_motion(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        point: Point<f64, Logical>,
        target: Option<HoveredTarget>,
    ) {
        self.pointer_motion_at(output_geo, point, target, Instant::now());
    }

    fn pointer_motion_at(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        point: Point<f64, Logical>,
        target: Option<HoveredTarget>,
        now: Instant,
    ) {
        if !self.is_open {
            return;
        }
        let lx = point.x - output_geo.loc.x as f64;
        let ly = point.y - output_geo.loc.y as f64;
        let sw = output_geo.size.w as f64;
        let sh = output_geo.size.h as f64;
        if sw <= 0.0 || sh <= 0.0 {
            return;
        }
        self.pointer = (lx, ly);

        match self.active_handle {
            HandleType::None => {}
            HandleType::MoveToolbar => {
                self.toolbar_pos = Some((
                    self.drag_start_toolbar.0 + lx - self.drag_start_pointer.0,
                    self.drag_start_toolbar.1 + ly - self.drag_start_pointer.1,
                ));
                // Se queda con lo que cabe, para que al volver no haya que deshacer lo de más.
                let (x, y, ..) = self.full_toolbar_rect(sw, sh);
                self.toolbar_pos = Some((x, y));
                return;
            }
            _ => {
                self.drag_selection(lx, ly, sw, sh);
                self.update_toolbar_alpha(sw, sh, now);
                return;
            }
        }

        let menu = self.menu_hit(lx, ly, sw, sh);
        self.hovered_menu_item = menu.flatten();
        let toolbar = if menu.is_some() { None } else { self.toolbar_hit(lx, ly, (sw, sh), now) };
        let item = toolbar.flatten();
        if self.hovered_item != item {
            self.hovered_item = item;
            self.hovered_since = now;
        }
        // Sobre la barra sigue señalado lo último: si no, el botón de capturar huiría del puntero.
        if menu.is_none() && toolbar.is_none() {
            self.target = target.filter(|_| self.mode.picks_window());
        }
        self.action.go(f64::from(u8::from(self.has_action())), now);
    }

    fn drag_selection(&mut self, lx: f64, ly: f64, sw: f64, sh: f64) {
        let offset_x = lx - self.drag_start_pointer.0;
        let offset_y = ly - self.drag_start_pointer.1;
        let orig = clamp_selection_to_bounds(self.drag_start_area, sw, sh);
        match self.active_handle {
            HandleType::MoveBox => {
                self.selection.x = (orig.x + offset_x).clamp(0.0, (sw - orig.width).max(0.0));
                self.selection.y = (orig.y + offset_y).clamp(0.0, (sh - orig.height).max(0.0));
            }
            HandleType::NewSelection => {
                let sx = self.drag_start_pointer.0.clamp(0.0, sw);
                let sy = self.drag_start_pointer.1.clamp(0.0, sh);
                let cur_x = lx.clamp(0.0, sw);
                let cur_y = ly.clamp(0.0, sh);
                self.selection = SelectionArea {
                    x: sx.min(cur_x),
                    y: sy.min(cur_y),
                    width: (sx - cur_x).abs().max(MIN_SELECTION_SIZE),
                    height: (sy - cur_y).abs().max(MIN_SELECTION_SIZE),
                };
            }
            handle => {
                let Some((side_x, side_y)) = handle.side() else {
                    return;
                };
                // Cada eje por su cuenta: se mueve el lado del tirador y el otro se queda.
                let resize = |side: f64, start: f64, size: f64, offset: f64, limit: f64| {
                    let end = (start + size).clamp(0.0, limit);
                    if side < 0.0 {
                        let max_start = (end - MIN_RESIZE_HANDLE_SIZE).max(0.0);
                        let start = (start + offset).clamp(0.0, max_start);
                        (start, (end - start).max(MIN_SELECTION_SIZE.min(limit)))
                    } else if side > 0.0 {
                        let room = (limit - start).max(0.0);
                        (start, (size + offset).clamp(MIN_RESIZE_HANDLE_SIZE.min(room), room))
                    } else {
                        (start, size)
                    }
                };
                let (x, width) = resize(side_x, orig.x, orig.width, offset_x, sw);
                let (y, height) = resize(side_y, orig.y, orig.height, offset_y, sh);
                self.selection = SelectionArea { x, y, width, height };
            }
        }
        self.selection = clamp_selection_to_bounds(self.selection, sw, sh);
    }

    /// La barra desaparece al mover la selección o hacer una nueva, y al redimensionarla si estorba.
    fn update_toolbar_alpha(&mut self, sw: f64, sh: f64, now: Instant) {
        let hidden = match self.active_handle {
            HandleType::None | HandleType::MoveToolbar => false,
            HandleType::MoveBox | HandleType::NewSelection => true,
            handle => {
                let (x, y, w, h) = self.full_toolbar_rect(sw, sh);
                let near = |from: f64, size: f64, at: f64| (from - 24.0..=from + size + 24.0).contains(&at);
                let r = self.selection;
                let (side_x, side_y) = handle.side().unwrap_or_default();
                let crosses = |a: f64, a_len: f64, b: f64, b_len: f64| a < b + b_len && b < a + a_len;
                let edge_x = if side_x < 0.0 { r.x } else { r.x + r.width };
                let edge_y = if side_y < 0.0 { r.y } else { r.y + r.height };
                (side_x != 0.0 && near(x, w, edge_x) && crosses(y, h, r.y, r.height))
                    || (side_y != 0.0 && near(y, h, edge_y) && crosses(x, w, r.x, r.width))
            }
        };
        self.toolbar_alpha.go(if hidden { 0.0 } else { 1.0 }, now);
    }

    pub fn handle_pointer_button(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        point: Point<f64, Logical>,
        state: ButtonState,
        alt: bool,
    ) -> ScreenshotPointerResult {
        self.pointer_button_at(output_geo, point, state, alt, Instant::now())
    }

    fn pointer_button_at(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        point: Point<f64, Logical>,
        state: ButtonState,
        alt: bool,
        now: Instant,
    ) -> ScreenshotPointerResult {
        if !self.is_open {
            return ScreenshotPointerResult::Ignored;
        }
        let lx = point.x - output_geo.loc.x as f64;
        let ly = point.y - output_geo.loc.y as f64;
        let sw = output_geo.size.w as f64;
        let sh = output_geo.size.h as f64;

        if state != ButtonState::Pressed {
            if self.active_handle == HandleType::None {
                return ScreenshotPointerResult::Ignored;
            }
            self.active_handle = HandleType::None;
            self.config_changed = true;
            self.toolbar_alpha.go(1.0, now);
            return ScreenshotPointerResult::Consumed;
        }

        // Ignorar clics fuera del monitor donde está abierta la barra (p. ej. en otro monitor)
        if sw <= 0.0 || sh <= 0.0 || lx < 0.0 || lx > sw || ly < 0.0 || ly > sh {
            self.show_options_menu = false;
            self.hovered_menu_item = None;
            return ScreenshotPointerResult::Ignored;
        }
        self.pointer = (lx, ly);

        // 1. Menú de opciones: al elegir se cierra; fuera de él, también, y el clic no hace nada más.
        if self.show_options_menu {
            let result = match self.menu_hit(lx, ly, sw, sh) {
                Some(Some(item)) => self.choose_menu_item(item),
                Some(None) => return ScreenshotPointerResult::Consumed,
                None => ScreenshotPointerResult::Consumed,
            };
            self.show_options_menu = false;
            self.hovered_menu_item = None;
            return result;
        }

        // 2. Barra: los huecos sirven para arrastrarla.
        if let Some(item) = self.toolbar_hit(lx, ly, (sw, sh), now) {
            self.hovered_since = now;
            match item {
                Some(ToolbarItem::Close) => self.close(),
                Some(ToolbarItem::Mode(mode)) => {
                    self.set_mode(mode);
                    self.action.go(f64::from(u8::from(self.has_action())), now);
                }
                Some(ToolbarItem::StopRecording) => return ScreenshotPointerResult::StopRecording,
                Some(ToolbarItem::Options) => self.show_options_menu = true,
                Some(ToolbarItem::Action) => return ScreenshotPointerResult::TriggerAction,
                None => {
                    let (x, y, ..) = self.full_toolbar_rect(sw, sh);
                    self.active_handle = HandleType::MoveToolbar;
                    self.drag_start_pointer = (lx, ly);
                    self.drag_start_toolbar = (x, y);
                }
            }
            return ScreenshotPointerResult::Consumed;
        }

        // 3. Pantalla: en los modos sin selección, el clic captura.
        if !self.mode.is_area() {
            if !self.has_action() {
                return ScreenshotPointerResult::Consumed;
            }
            self.without_shadow = alt;
            return ScreenshotPointerResult::TriggerAction;
        }
        let r = clamp_selection_to_bounds(self.selection, sw, sh);
        self.active_handle = HandleType::at(r, lx, ly);
        if self.active_handle == HandleType::NewSelection {
            self.selection = clamp_selection_to_bounds(
                SelectionArea {
                    x: lx,
                    y: ly,
                    width: MIN_SELECTION_SIZE,
                    height: MIN_SELECTION_SIZE,
                },
                sw,
                sh,
            );
        }
        self.drag_start_pointer = (lx, ly);
        self.drag_start_area = clamp_selection_to_bounds(self.selection, sw, sh);
        self.update_toolbar_alpha(sw, sh, now);
        ScreenshotPointerResult::Consumed
    }

    /// Devuelve `true` si hay que capturar.
    pub fn handle_key_press(&mut self, sym: Keysym, _modifiers: ModifiersState) -> bool {
        if !self.is_open {
            return false;
        }
        match sym.raw() {
            keysyms::KEY_Escape if self.show_options_menu => {
                self.show_options_menu = false;
                self.hovered_menu_item = None;
            }
            keysyms::KEY_Escape => self.close(),
            keysyms::KEY_Return | keysyms::KEY_KP_Enter => return self.has_action(),
            // Espacio alterna entre el área y la ventana, igual que en macOS.
            keysyms::KEY_space if self.active_handle == HandleType::None => {
                match self.mode {
                    ScreenshotUiMode::CaptureArea => self.set_mode(ScreenshotUiMode::CaptureWindow),
                    ScreenshotUiMode::CaptureWindow => self.set_mode(ScreenshotUiMode::CaptureArea),
                    ScreenshotUiMode::RecordArea => self.set_mode(ScreenshotUiMode::RecordWindow),
                    ScreenshotUiMode::RecordWindow => self.set_mode(ScreenshotUiMode::RecordArea),
                    _ => {}
                }
                self.action.go(f64::from(u8::from(self.has_action())), Instant::now());
            }
            _ => {}
        }
        false
    }

    /// Puntero que toca según lo que hay debajo.
    pub fn cursor(&self, output_geo: Rectangle<i32, Logical>) -> CursorIcon {
        let (sw, sh) = (output_geo.size.w as f64, output_geo.size.h as f64);
        let (x, y) = self.pointer;
        let dragging = self.active_handle != HandleType::None;
        if self.active_handle == HandleType::MoveToolbar
            || !(0.0..=sw).contains(&x)
            || !(0.0..=sh).contains(&y)
        {
            return CursorIcon::Default;
        }
        if !dragging
            && (self.menu_hit(x, y, sw, sh).is_some()
                || self.toolbar_hit(x, y, (sw, sh), Instant::now()).is_some())
        {
            return CursorIcon::Default;
        }
        if !self.mode.is_area() {
            return if self.has_action() { CAMERA_CURSOR } else { CursorIcon::Default };
        }
        let handle = if dragging {
            self.active_handle
        } else {
            HandleType::at(clamp_selection_to_bounds(self.selection, sw, sh), x, y)
        };
        match handle {
            HandleType::North | HandleType::South => CursorIcon::NsResize,
            HandleType::East | HandleType::West => CursorIcon::EwResize,
            HandleType::NorthWest | HandleType::SouthEast => CursorIcon::NwseResize,
            HandleType::NorthEast | HandleType::SouthWest => CursorIcon::NeswResize,
            HandleType::MoveBox if dragging => CursorIcon::Grabbing,
            HandleType::MoveBox => CursorIcon::Grab,
            HandleType::NewSelection => CursorIcon::Crosshair,
            HandleType::MoveToolbar | HandleType::None => CursorIcon::Default,
        }
    }
}

/// Corta los nombres largos con puntos suspensivos.
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut short: String = text.chars().take(max - 1).collect();
    short.push('…');
    short
}

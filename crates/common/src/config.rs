use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
#[cfg(not(test))]
use std::time::SystemTime;

/// Alto lógico de la barra de menús en píxeles.
///
/// La barra de menús de macOS mide 24 pt; usar el mismo valor mantiene las
/// proporciones de la interfaz idénticas a las de referencia. Lo consumen la
/// propia Top Bar y el compositor (zona utilizable, OSD de teclas multimedia).
pub const TOP_BAR_HEIGHT: i32 = 28;

/// Configuración global de Malus DE
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MalusConfig {
    pub appearance: AppearanceConfig,
    pub dock: DockConfig,
    pub top_bar: TopBarConfig,
    pub input: InputConfig,
    pub tiling: TilingConfig,
    pub link: LinkConfig,
    pub power: PowerConfig,
    pub displays: DisplaysConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppearanceConfig {
    pub theme: String,
    pub dark_mode: bool,
    pub button_layout_left: bool,
    pub acrylic_blur: bool,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            theme: "default-light".to_string(),
            dark_mode: false,
            button_layout_left: true,
            acrylic_blur: true,
        }
    }
}

impl AppearanceConfig {
    /// Formato de botones de ventana para GNOME / GTK:
    /// - Izquierda (macOS): `close,minimize,maximize:`
    /// - Derecha (Windows/GNOME): `:minimize,maximize,close`
    pub fn button_layout_string(&self) -> &'static str {
        if self.button_layout_left {
            "close,minimize,maximize:"
        } else {
            ":minimize,maximize,close"
        }
    }
}

/// Reglas CSS compartidas de controles de ventana macOS (Traffic Lights, idénticas al SSD)
pub const MALUS_GTK_CSS_WINDOWCONTROLS_COMMON: &str =
    include_str!("styles/windowcontrols-common.css");

/// Reglas CSS de controles de ventana macOS (Traffic Lights) para tema Claro
pub const MALUS_GTK_CSS_WINDOWCONTROLS_LIGHT: &str =
    include_str!("styles/windowcontrols-light.css");

/// Reglas CSS de controles de ventana macOS (Traffic Lights) para tema Oscuro
pub const MALUS_GTK_CSS_WINDOWCONTROLS_DARK: &str = include_str!("styles/windowcontrols-dark.css");

/// Reglas CSS de Malus DE para controles de ventana estilo macOS y recortes squircle
pub const MALUS_GTK_CSS_SQUIRCLE_RULES: &str = include_str!("styles/squircle-rules.css");

fn malus_gtk_css_popup(dark: bool) -> String {
    let scale = current_liquid_glass_scale();
    let dark_alpha = scaled_liquid_glass_alpha(0.78, scale, 0.14, 0.96);
    let light_alpha = scaled_liquid_glass_alpha(0.76, scale, 0.14, 0.96);
    let raw = if dark {
        include_str!("styles/popup-dark.css")
    } else {
        include_str!("styles/popup-light.css")
    };
    raw.replace(
        "rgba(30, 30, 36, 0.78)",
        &format!("rgba(30, 30, 36, {dark_alpha:.2})"),
    )
    .replace(
        "rgba(244, 246, 250, 0.76)",
        &format!("rgba(244, 246, 250, {light_alpha:.2})"),
    )
}

/// Opacidad base del deslizador «Liquid Glass» en Ajustes → Aspecto (`0.55`).
pub const DEFAULT_LIQUID_GLASS_OPACITY: f64 = 0.55;

/// Ruta canónica del archivo de preferencias de Aspecto (`~/.config/malus-de/appearance-settings.toml`).
pub fn appearance_settings_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let p = PathBuf::from(&xdg);
        if p.file_name().is_some_and(|n| n == "malus-de") {
            return p.join("appearance-settings.toml");
        }
        return p.join("malus-de").join("appearance-settings.toml");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config/malus-de/appearance-settings.toml")
}

pub const ACCENT_COLORS: [(&str, (f64, f64, f64)); 9] = [
    ("Multicolor", (0.04, 0.52, 1.0)),
    ("Azul", (0.0, 0.48, 1.0)),
    ("Morado", (0.58, 0.30, 0.86)),
    ("Rosa", (0.96, 0.31, 0.62)),
    ("Rojo", (0.88, 0.24, 0.24)),
    ("Naranja", (0.96, 0.52, 0.14)),
    ("Amarillo", (0.96, 0.78, 0.12)),
    ("Verde", (0.38, 0.73, 0.28)),
    ("Grafito", (0.55, 0.55, 0.58)),
];

/// Índice reservado en `appearance-settings.toml` para el color de énfasis personalizado.
pub const CUSTOM_ACCENT_COLOR_IDX: usize = ACCENT_COLORS.len();

/// Color hexadecimal por defecto para la muestra de color personalizado.
pub const DEFAULT_CUSTOM_ACCENT_HEX: &str = "#00C7BE";

const DEFAULT_CUSTOM_ACCENT_RGB: (f64, f64, f64) = (0.0, 199.0 / 255.0, 190.0 / 255.0);

/// Parsea una cadena `#RRGGBB` o `RRGGBB` a canales RGB normalizados en `[0.0, 1.0]`.
pub fn parse_hex_rgb(raw: &str) -> Option<(f64, f64, f64)> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0))
}

/// Formatea un color RGB normalizado en `[0.0, 1.0]` como `#RRGGBB` en mayúsculas.
pub fn format_rgb_hex((red, green, blue): (f64, f64, f64)) -> String {
    let r = (red.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (green.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (blue.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}", r, g, b)
}

/// Resuelve el color RGB activo para un índice de acento (`0..=8` predefinidos o `9` personalizado).
pub fn resolve_accent_color_rgb(index: usize) -> (f64, f64, f64) {
    if index == CUSTOM_ACCENT_COLOR_IDX {
        load_custom_accent_color()
    } else {
        ACCENT_COLORS[index.min(ACCENT_COLORS.len() - 1)].1
    }
}

/// Acento de Ajustes como `#rrggbb`.
fn load_accent_color_hex() -> String {
    let (r, g, b) = resolve_accent_color_rgb(load_accent_color_index());
    let channel = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", channel(r), channel(g), channel(b))
}

/// Genera las definiciones CSS `@define-color accent_bg_color/accent_fg_color` a partir de un RGB.
pub fn accent_color_css_from_rgb((red, green, blue): (f64, f64, f64)) -> String {
    let channels = [
        (red.clamp(0.0, 1.0) * 255.0).round() as u8,
        (green.clamp(0.0, 1.0) * 255.0).round() as u8,
        (blue.clamp(0.0, 1.0) * 255.0).round() as u8,
    ];
    // El texto sobre fondos de énfasis (menús, botones, selecciones) es siempre blanco, como en macOS.
    let foreground = "#ffffff";
    format!(
        "@define-color accent_bg_color #{:02x}{:02x}{:02x};\n@define-color accent_fg_color {};\n",
        channels[0], channels[1], channels[2], foreground
    )
}

pub fn accent_color_css(index: usize) -> String {
    accent_color_css_from_rgb(resolve_accent_color_rgb(index))
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ParsedAppearanceSettings {
    accent_color_idx: usize,
    custom_accent_rgb: (f64, f64, f64),
    sidebar_icon_size_idx: usize,
    tint_windows_with_wallpaper: bool,
    tint_content_pane: bool,
    window_buttons_right: bool,
    icon_widget_style_idx: usize,
    folder_color_idx: usize,
    liquid_glass_opacity: f64,
    /// `None` si el usuario nunca lo ha elegido.
    reduce_transparency: Option<bool>,
}

impl Default for ParsedAppearanceSettings {
    fn default() -> Self {
        Self {
            accent_color_idx: 0,
            custom_accent_rgb: DEFAULT_CUSTOM_ACCENT_RGB,
            sidebar_icon_size_idx: 1,
            tint_windows_with_wallpaper: false,
            tint_content_pane: false,
            window_buttons_right: false,
            icon_widget_style_idx: 0,
            folder_color_idx: 0,
            liquid_glass_opacity: DEFAULT_LIQUID_GLASS_OPACITY,
            reduce_transparency: None,
        }
    }
}

impl ParsedAppearanceSettings {
    fn parse(raw: &str) -> Self {
        let mut parsed = Self::default();
        if let Ok(settings) = toml::from_str::<toml::Value>(raw) {
            if let Some(idx) = settings
                .get("accent_color_idx")
                .and_then(toml::Value::as_integer)
                .and_then(|i| usize::try_from(i).ok())
                .filter(|i| *i <= CUSTOM_ACCENT_COLOR_IDX)
            {
                parsed.accent_color_idx = idx;
            }
            if let Some(rgb) = settings
                .get("custom_accent_hex")
                .and_then(toml::Value::as_str)
                .and_then(parse_hex_rgb)
            {
                parsed.custom_accent_rgb = rgb;
            }
            if let Some(idx) = settings
                .get("sidebar_icon_size_idx")
                .and_then(toml::Value::as_integer)
                .and_then(|i| usize::try_from(i).ok())
                .filter(|i| *i < 3)
            {
                parsed.sidebar_icon_size_idx = idx;
            }
            if let Some(v) = settings
                .get("tint_windows_with_wallpaper")
                .and_then(toml::Value::as_bool)
            {
                parsed.tint_windows_with_wallpaper = v;
            }
            if let Some(v) = settings
                .get("tint_content_pane")
                .and_then(toml::Value::as_bool)
            {
                parsed.tint_content_pane = v;
            }
            if let Some(v) = settings
                .get("window_buttons_right")
                .and_then(toml::Value::as_bool)
            {
                parsed.window_buttons_right = v;
            }
            if let Some(idx) = settings
                .get("icon_widget_style_idx")
                .and_then(toml::Value::as_integer)
                .and_then(|i| usize::try_from(i).ok())
                .filter(|i| *i < 4)
            {
                parsed.icon_widget_style_idx = idx;
            }
            if let Some(idx) = settings
                .get("folder_color_idx")
                .and_then(toml::Value::as_integer)
                .and_then(|i| usize::try_from(i).ok())
                .filter(|i| *i < 4)
            {
                parsed.folder_color_idx = idx;
            }
            if let Some(v) = settings
                .get("liquid_glass_opacity")
                .and_then(toml::Value::as_float)
                .or_else(|| {
                    settings
                        .get("liquid_glass_opacity")
                        .and_then(toml::Value::as_integer)
                        .map(|i| i as f64)
                })
            {
                parsed.liquid_glass_opacity = v.clamp(0.15, 0.95);
            }
            if let Some(v) = settings
                .get("reduce_transparency")
                .and_then(toml::Value::as_bool)
            {
                parsed.reduce_transparency = Some(v);
            }
            return parsed;
        }

        // Respaldo tolerante línea a línea si el archivo tiene sintaxis parcial
        for line in raw.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("liquid_glass_opacity") {
                if let Some(val_str) = rest.trim_start().strip_prefix('=') {
                    if let Ok(v) = val_str.trim().parse::<f64>() {
                        parsed.liquid_glass_opacity = v.clamp(0.15, 0.95);
                    }
                }
            } else if let Some(rest) = trimmed.strip_prefix("reduce_transparency") {
                if let Some(val) = rest.trim_start().strip_prefix('=') {
                    parsed.reduce_transparency = Some(val.trim() == "true");
                }
            } else if let Some(rest) = trimmed.strip_prefix("window_buttons_right") {
                if let Some(val) = rest.trim_start().strip_prefix('=') {
                    parsed.window_buttons_right = val.trim() == "true";
                }
            }
        }
        parsed
    }
}

#[cfg(not(test))]
struct AppearanceCacheState {
    path: PathBuf,
    checked_at: Instant,
    mtime: Option<SystemTime>,
    len: Option<u64>,
    settings: ParsedAppearanceSettings,
    invalidated: bool,
}

#[cfg(not(test))]
static APPEARANCE_CACHE: OnceLock<Mutex<Option<AppearanceCacheState>>> = OnceLock::new();

/// Invalida la caché en memoria de `appearance-settings.toml` para forzar lectura inmediata.
pub fn invalidate_appearance_settings_cache() {
    #[cfg(not(test))]
    {
        let lock = APPEARANCE_CACHE.get_or_init(|| Mutex::new(None));
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(state) = guard.as_mut() {
            state.invalidated = true;
        }
    }
}

fn load_cached_appearance_settings() -> ParsedAppearanceSettings {
    let path = appearance_settings_path();
    #[cfg(test)]
    {
        return std::fs::read_to_string(&path)
            .map(|raw| ParsedAppearanceSettings::parse(&raw))
            .unwrap_or_default();
    }
    #[cfg(not(test))]
    {
        const CACHE_TTL: Duration = Duration::from_millis(150);
        let lock = APPEARANCE_CACHE.get_or_init(|| Mutex::new(None));
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if let Some(ref state) = *guard {
            if !state.invalidated
                && state.path == path
                && state.checked_at.elapsed() < CACHE_TTL
            {
                return state.settings;
            }
        }

        let (mtime, len) = std::fs::metadata(&path)
            .ok()
            .map(|m| (m.modified().ok(), Some(m.len())))
            .unwrap_or((None, None));

        if let Some(ref mut state) = *guard {
            if !state.invalidated
                && state.path == path
                && state.mtime == mtime
                && state.len == len
            {
                state.checked_at = Instant::now();
                return state.settings;
            }
        }

        let settings = std::fs::read_to_string(&path)
            .map(|raw| ParsedAppearanceSettings::parse(&raw))
            .unwrap_or_default();
        *guard = Some(AppearanceCacheState {
            path,
            checked_at: Instant::now(),
            mtime,
            len,
            settings,
            invalidated: false,
        });
        settings
    }
}

pub fn load_accent_color_index() -> usize {
    load_cached_appearance_settings().accent_color_idx
}

pub fn load_custom_accent_color() -> (f64, f64, f64) {
    load_cached_appearance_settings().custom_accent_rgb
}

pub fn load_custom_accent_hex() -> String {
    format_rgb_hex(load_custom_accent_color())
}

/// Acento impuesto en este proceso, por encima de `appearance-settings.toml` (la galería de
/// `malus-de-ui` lo usa para previsualizar acentos sin tocar la configuración del sistema).
static ACCENT_OVERRIDE: Mutex<Option<(f64, f64, f64)>> = Mutex::new(None);

/// Impone (`Some`) o retira (`None`) el acento de este proceso; no escribe nada en disco.
pub fn set_accent_override(rgb: Option<(f64, f64, f64)>) {
    *ACCENT_OVERRIDE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = rgb;
}

pub fn load_accent_color() -> (f64, f64, f64) {
    if let Some(rgb) = *ACCENT_OVERRIDE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
    {
        return rgb;
    }
    let settings = load_cached_appearance_settings();
    if settings.accent_color_idx == CUSTOM_ACCENT_COLOR_IDX {
        settings.custom_accent_rgb
    } else {
        ACCENT_COLORS[settings.accent_color_idx.min(ACCENT_COLORS.len() - 1)].1
    }
}

/// Métricas de tamaño para barras laterales unificadas (`Pequeños`, `Medianos`, `Grandes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidebarSizeMetrics {
    pub icon_px: i32,
    pub font_px: i32,
    pub row_min_height: i32,
    pub row_pad_v: i32,
    pub row_height: i32,
}

/// Indice del tamaño de íconos en la barra lateral (`0 = Pequeños`, `1 = Medianos`, `2 = Grandes`).
pub fn load_sidebar_icon_size_index() -> usize {
    load_cached_appearance_settings().sidebar_icon_size_idx
}

/// Devuelve las métricas de píxeles para `0 = Pequeños`, `1 = Medianos`, `2 = Grandes`.
pub fn sidebar_icon_metrics(index: usize) -> SidebarSizeMetrics {
    match index.min(2) {
        0 => SidebarSizeMetrics {
            icon_px: 14,
            font_px: 12,
            row_min_height: 18,
            row_pad_v: 3,
            row_height: 26,
        },
        2 => SidebarSizeMetrics {
            icon_px: 20,
            font_px: 14,
            row_min_height: 24,
            row_pad_v: 5,
            row_height: 35,
        },
        _ => SidebarSizeMetrics {
            icon_px: 16,
            font_px: 13,
            row_min_height: 22,
            row_pad_v: 5,
            row_height: 31,
        },
    }
}

/// Métricas de barra lateral activas según `appearance-settings.toml`.
pub fn load_sidebar_icon_metrics() -> SidebarSizeMetrics {
    sidebar_icon_metrics(load_sidebar_icon_size_index())
}

/// Indica si las barras laterales deben recibir un tinte sutil con el color de énfasis.
pub fn load_tint_windows_with_wallpaper() -> bool {
    load_cached_appearance_settings().tint_windows_with_wallpaper
}

/// Indica si el panel principal de contenido debe recibir un tinte suave con el color de énfasis.
pub fn load_tint_content_pane() -> bool {
    load_cached_appearance_settings().tint_content_pane
}

/// Degradado CSS (`background-image`) para teñir sutilmente las barras laterales con `@accent_bg_color`.
pub fn sidebar_tint_background_image_css(enabled: bool) -> &'static str {
    if enabled {
        "linear-gradient(to bottom, alpha(@accent_bg_color, 0.085), alpha(@accent_bg_color, 0.085))"
    } else {
        "none"
    }
}

/// Degradado CSS (`background-image`) para teñir suavemente el panel de contenido con `@accent_bg_color`.
pub fn content_pane_tint_background_image_css(enabled: bool) -> &'static str {
    if enabled {
        "linear-gradient(to bottom, alpha(@accent_bg_color, 0.080), alpha(@accent_bg_color, 0.080))"
    } else {
        "none"
    }
}

/// Degradado CSS (`background-image`) para teñir tarjetas y subsecciones grisáceas con `@accent_bg_color`.
pub fn content_subsection_tint_background_image_css(enabled: bool) -> &'static str {
    if enabled {
        "linear-gradient(to bottom, alpha(@accent_bg_color, 0.080), alpha(@accent_bg_color, 0.080))"
    } else {
        "none"
    }
}

/// Ancho (px lógicos) de la barra lateral esmerilada de Branches y Ajustes. El compositor
/// desenfoca y aplica el reflejo de cristal exactamente sobre esta franja.
pub const GLASS_SIDEBAR_WIDTH: i32 = 212;

/// Degradado CSS (`background-image`) para paneles de contenido con barra lateral flotante de ancho `sidebar_px`:
/// mantiene `[0..sidebar_px]` transparente y pinta `[sidebar_px..100%]` con `@view_bg_color` (y un tinte suave opcional).
pub fn content_pane_split_background_image_css(sidebar_px: u32, enabled: bool) -> String {
    if enabled {
        format!(
            "linear-gradient(to right, transparent {sidebar_px}px, alpha(@accent_bg_color, 0.080) {sidebar_px}px), \
             linear-gradient(to right, transparent {sidebar_px}px, @view_bg_color {sidebar_px}px)"
        )
    } else {
        format!(
            "linear-gradient(to right, transparent {sidebar_px}px, @view_bg_color {sidebar_px}px)"
        )
    }
}

/// Genera CSS compartido para escalar barras laterales (`.malus-sidebar-*`, Branches y Ajustes)
/// y sincronizar el tinte sutil de barras laterales, paneles de contenido y velos esmerilados.
pub fn sidebar_icon_size_css(index: usize) -> String {
    let m = sidebar_icon_metrics(index);
    let side_tinted = load_tint_windows_with_wallpaper();
    let content_tinted = load_tint_content_pane();
    let tint_bg = sidebar_tint_background_image_css(side_tinted);
    let content_tint_bg = content_pane_tint_background_image_css(content_tinted);
    let content_veil_bg = if content_tinted {
        "linear-gradient(to bottom, alpha(@accent_bg_color, 0.077) 0%, alpha(@accent_bg_color, 0.062) 38%, alpha(@accent_bg_color, 0.030) 72%, alpha(@accent_bg_color, 0.0) 100%), \
         linear-gradient(to bottom, alpha(@view_bg_color, 0.96) 0%, alpha(@view_bg_color, 0.78) 38%, alpha(@view_bg_color, 0.38) 72%, alpha(@view_bg_color, 0.0) 100%)"
    } else {
        "linear-gradient(to bottom, alpha(@view_bg_color, 0.96) 0%, alpha(@view_bg_color, 0.78) 38%, alpha(@view_bg_color, 0.38) 72%, alpha(@view_bg_color, 0.0) 100%)"
    };
    let sidebar_veil_bg = if side_tinted {
        "linear-gradient(to bottom, alpha(@accent_bg_color, 0.066) 0%, alpha(@accent_bg_color, 0.044) 44%, alpha(@accent_bg_color, 0.017) 76%, alpha(@accent_bg_color, 0.0) 100%), \
         linear-gradient(to bottom, alpha(@window_bg_color, 0.78) 0%, alpha(@window_bg_color, 0.52) 44%, alpha(@window_bg_color, 0.20) 76%, alpha(@window_bg_color, 0.0) 100%)"
    } else {
        "linear-gradient(to bottom, alpha(@window_bg_color, 0.78) 0%, alpha(@window_bg_color, 0.52) 44%, alpha(@window_bg_color, 0.20) 76%, alpha(@window_bg_color, 0.0) 100%)"
    };
    format!(
        ".malus-sidebar-pane {{ \
             background-image: {tint}; \
         }} \
         .malus-content-pane {{ \
             background-image: {content_tint}; \
         }} \
         .malus-frosted-header-veil-sidebar {{ \
             background-image: {sidebar_veil}; \
         }} \
         .malus-frosted-header-veil-content {{ \
             background-image: {content_veil}; \
         }} \
         .malus-sidebar-row, .branches-sidebar-row-content, .sidebar-btn {{ \
             font-size: {fp}px; min-height: {mh}px; padding: {pv}px 10px; \
         }} \
         list.branches-sidebar > row.branches-sidebar-row {{ \
             padding: 0; min-height: 0; \
         }} \
         .malus-sidebar-icon, .branches-sidebar-icon, .settings-sidebar-icon {{ \
             -gtk-icon-size: {ip}px; min-width: {ip}px; min-height: {ip}px; \
         }} \
         .malus-sidebar-label, .branches-sidebar-label, .settings-sidebar-label {{ \
             font-size: {fp}px; \
         }}",
        tint = tint_bg,
        content_tint = content_tint_bg,
        sidebar_veil = sidebar_veil_bg,
        content_veil = content_veil_bg,
        fp = m.font_px,
        mh = m.row_min_height,
        pv = m.row_pad_v,
        ip = m.icon_px,
    )
}

/// Indice del estilo de iconos y widgets configurado en Ajustes de Aspecto.
/// 0 = Predeterminado, 1 = Obscuro, 2 = Transparente, 3 = Teñido.
pub fn load_icon_widget_style_index() -> usize {
    load_cached_appearance_settings().icon_widget_style_idx
}

/// Indice del color de carpetas configurado en Ajustes de Aspecto.
/// 0 = Automatico, 1 = Azul clasico, 2 = Color de enfasis, 3 = Grafito.
pub fn load_folder_color_index() -> usize {
    load_cached_appearance_settings().folder_color_idx
}

/// Resuelve el color RGB (`[0.0, 1.0]`) para tintar las carpetas según
/// `folder_color_idx` (`0 = Automático`, `1 = Azul clásico`, `2 = Color de énfasis`, `3 = Grafito`)
/// y `accent_color_idx`.
pub fn resolve_folder_tint_rgb(folder_color_idx: usize, accent_color_idx: usize) -> (f64, f64, f64) {
    let accent_idx = accent_color_idx.min(CUSTOM_ACCENT_COLOR_IDX);
    match folder_color_idx.min(3) {
        // Azul clásico de macOS / Colloid (#60c0f0 -> azul claro clásico de carpeta)
        1 => (0.376, 0.753, 0.941),
        // Color de énfasis explícito (incluye personalizado)
        2 => resolve_accent_color_rgb(accent_idx),
        // Grafito neutro
        3 => (0.55, 0.55, 0.58),
        // Automático: azul clásico si el énfasis es Multicolor, o sigue el énfasis elegido
        _ => {
            if accent_idx == 0 {
                (0.376, 0.753, 0.941)
            } else {
                resolve_accent_color_rgb(accent_idx)
            }
        }
    }
}

/// Color RGB actual de carpetas según `appearance-settings.toml`.
pub fn load_folder_tint_rgb() -> (f64, f64, f64) {
    let s = load_cached_appearance_settings();
    resolve_folder_tint_rgb(s.folder_color_idx, s.accent_color_idx)
}

/// Color hexadecimal `#rrggbb` actual para tintar los SVG de carpetas.
pub fn load_folder_tint_hex() -> String {
    let (r, g, b) = load_folder_tint_rgb();
    format!(
        "#{:02x}{:02x}{:02x}",
        (r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (b.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

pub fn folder_color_css(index: usize) -> String {
    let (red, green, blue) = resolve_folder_tint_rgb(index, load_accent_color_index());
    format!(
        "image.branches-folder-icon {{ color: rgb({:.0}%, {:.0}%, {:.0}%); }}",
        red * 100.0,
        green * 100.0,
        blue * 100.0,
    )
}

/// Lee el nivel de opacidad de Liquid Glass configurado en `appearance-settings.toml` (`[0.15, 0.95]`).
pub fn load_liquid_glass_opacity() -> f64 {
    load_cached_appearance_settings().liquid_glass_opacity
}

/// Disposición macOS predeterminada (botones a la izquierda: cerrar, minimizar, maximizar).
pub const WINDOW_BUTTONS_LAYOUT_LEFT: &str = "close,minimize,maximize:";

/// Disposición a la derecha solicitada por el usuario (minimizar, maximizar, cerrar).
pub const WINDOW_BUTTONS_LAYOUT_RIGHT: &str = ":minimize,maximize,close";

/// Devuelve el string GTK / GSettings `button-layout` correspondiente a `buttons_right`.
pub fn window_decoration_layout_for(buttons_right: bool) -> &'static str {
    if buttons_right {
        WINDOW_BUTTONS_LAYOUT_RIGHT
    } else {
        WINDOW_BUTTONS_LAYOUT_LEFT
    }
}

/// Indica si el usuario activó «Mostrar los botones del lado derecho» en `appearance-settings.toml`.
pub fn load_window_buttons_right() -> bool {
    load_cached_appearance_settings().window_buttons_right
}

/// Devuelve el `gtk-decoration-layout` / `button-layout` activo según `appearance-settings.toml`.
pub fn active_window_decoration_layout() -> &'static str {
    window_decoration_layout_for(load_window_buttons_right())
}

/// «Reducir transparencia» (todo sólido, sin blur): lo que haya elegido el usuario en
/// `appearance-settings.toml` y, si no ha elegido nada, activado solo donde no hay GPU.
pub fn load_reduce_transparency() -> bool {
    load_cached_appearance_settings()
        .reduce_transparency
        .unwrap_or_else(crate::software_rendering::active)
}

/// Guarda «Reducir transparencia» sin tocar el resto de `appearance-settings.toml`.
pub fn save_reduce_transparency(active: bool) -> std::io::Result<()> {
    let path = appearance_settings_path();
    let raw = std::fs::read_to_string(&path).unwrap_or_default();
    let mut settings: toml::Table = toml::from_str(&raw).map_err(std::io::Error::other)?;
    settings.insert("reduce_transparency".into(), active.into());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, toml::to_string_pretty(&settings).map_err(std::io::Error::other)?)?;
    invalidate_appearance_settings_cache();
    Ok(())
}

/// Factor de escala que fuerza opacidad total (modo «Reducir transparencia»).
pub const SOLID_GLASS_SCALE: f64 = 1000.0;

/// Factor multiplicativo relativo a la opacidad predeterminada (`0.55` -> `1.0`).
/// Con «Reducir transparencia» activo devuelve [`SOLID_GLASS_SCALE`] (superficies sólidas).
pub fn liquid_glass_scale_for(opacity: f64) -> f64 {
    if load_reduce_transparency() {
        return SOLID_GLASS_SCALE;
    }
    (opacity.clamp(0.15, 0.95) / DEFAULT_LIQUID_GLASS_OPACITY).clamp(0.25, 1.85)
}

/// Brillo medio del fondo que se supone hasta que el compositor mide el real.
pub const DEFAULT_BACKDROP_LUMA: f64 = 0.5;

/// Opacidad del tinte negro de legibilidad del cristal (widgets del Centro de Control y OSD de
/// volumen/brillo), según el brillo medio de lo que hay detrás (`0` negro … `1` blanco). Como en
/// macOS Tahoe, el cristal se oscurece más sobre fondos claros para que el texto se lea.
pub fn glass_legibility_tint(dark: bool, backdrop_luma: f64) -> f64 {
    let l = if backdrop_luma.is_finite() { backdrop_luma.clamp(0.0, 1.0) } else { DEFAULT_BACKDROP_LUMA };
    if dark {
        0.14 + 0.18 * l
    } else {
        0.05 + 0.11 * l
    }
}

/// Factor multiplicativo actual de Liquid Glass leído desde `appearance-settings.toml`.
pub fn current_liquid_glass_scale() -> f64 {
    let s = load_cached_appearance_settings();
    if load_reduce_transparency() {
        return SOLID_GLASS_SCALE;
    }
    (s.liquid_glass_opacity.clamp(0.15, 0.95) / DEFAULT_LIQUID_GLASS_OPACITY).clamp(0.25, 1.85)
}

/// Escala un valor alfa base según el factor de Liquid Glass manteniéndolo dentro de `[min_a, max_a]`.
/// Si el factor es [`SOLID_GLASS_SCALE`] devuelve alfa `1.0` (totalmente sólido).
pub fn scaled_liquid_glass_alpha(base_alpha: f64, scale: f64, min_a: f64, max_a: f64) -> f64 {
    if scale >= SOLID_GLASS_SCALE {
        return 1.0;
    }
    (base_alpha * scale).clamp(min_a, max_a)
}

/// Alfa del tinte de las barras laterales, Quick Look y los avisos. Es ligero porque el compositor ya acota
/// el brillo de lo que hay detrás (`WindowGlass`); con la opacidad al máximo queda casi liso, y con
/// «Reducir transparencia», opaco.
pub fn sidebar_glass_alpha(scale: f64) -> f64 {
    const BASE: f64 = 0.50;
    const MAX: f64 = 0.96;
    // El deslizador llega a 0,95 / 0,55 de la opacidad predeterminada.
    const TOP: f64 = 0.95 / DEFAULT_LIQUID_GLASS_OPACITY;
    if scale >= SOLID_GLASS_SCALE {
        1.0
    } else if scale <= 1.0 {
        (BASE * scale).max(0.12)
    } else {
        BASE + (MAX - BASE) * ((scale - 1.0) / (TOP - 1.0)).min(1.0)
    }
}

pub const MALUS_GTK_CSS_SIDEBAR_COMMON: &str = include_str!("styles/sidebar-common.css");

pub const MALUS_GTK_CSS_SIDEBAR_LIGHT: &str = include_str!("styles/sidebar-light.css");

pub const MALUS_GTK_CSS_SIDEBAR_DARK: &str = include_str!("styles/sidebar-dark.css");

/// Reglas CSS de Mozilla Firefox para controles de ventana estilo semáforo macOS (`userChrome.css`)
pub const MALUS_FIREFOX_USER_CHROME_CSS: &str = include_str!("styles/firefox-userchrome.css");

/// Genera la hoja de estilos CSS completa de Malus DE (controles macOS + recortes squircle + paneles translúcidos) para GTK 4 / Libadwaita
pub fn get_malus_gtk_css(dark: bool) -> String {
    let (controls, sidebar) = if dark {
        (
            MALUS_GTK_CSS_WINDOWCONTROLS_DARK,
            MALUS_GTK_CSS_SIDEBAR_DARK,
        )
    } else {
        (
            MALUS_GTK_CSS_WINDOWCONTROLS_LIGHT,
            MALUS_GTK_CSS_SIDEBAR_LIGHT,
        )
    };
    format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        accent_color_css(load_accent_color_index()),
        MALUS_GTK_CSS_SQUIRCLE_RULES,
        crate::field_css::gtk4_field_css(&load_accent_color_hex(), if dark { "#1d1d20" } else { "#ffffff" }),
        MALUS_GTK_CSS_SIDEBAR_COMMON,
        malus_gtk_css_popup(dark),
        sidebar,
        MALUS_GTK_CSS_WINDOWCONTROLS_COMMON,
        controls,
    )
}

/// Hoja de estilos CSS nativa y válida para GTK 3 (Firefox, LibreOffice, GIMP, diálogos GTK3)
pub fn get_malus_gtk3_css(dark: bool) -> String {
    let scale = current_liquid_glass_scale();
    let dark_popup_alpha = scaled_liquid_glass_alpha(0.78, scale, 0.14, 0.96);
    let light_popup_alpha = scaled_liquid_glass_alpha(0.76, scale, 0.14, 0.96);
    let popup_bg_owned = if dark {
        format!("rgba(30, 30, 36, {dark_popup_alpha:.2})")
    } else {
        format!("rgba(244, 246, 250, {light_popup_alpha:.2})")
    };
    let (
        bg_color,
        fg_color,
        sidebar_bg,
        border_color,
        popup_bg,
        popup_fg,
        popup_sep,
    ) = if dark {
        (
            "rgb(30, 30, 34)",
            "rgb(255, 255, 255)",
            "rgb(30, 30, 34)",
            "rgba(255, 255, 255, 0.08)",
            popup_bg_owned.as_str(),
            "#f4f4f5",
            "rgba(255, 255, 255, 0.10)",
        )
    } else {
        (
            "rgb(246, 246, 248)",
            "rgb(0, 0, 0)",
            "rgb(246, 246, 248)",
            "rgba(0, 0, 0, 0.08)",
            popup_bg_owned.as_str(),
            "#1d1d1f",
            "rgba(0, 0, 0, 0.08)",
        )
    };

    let accent_colors = accent_color_css(load_accent_color_index());
    let accent_bg = accent_colors
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("@define-color accent_bg_color "))
        .unwrap_or("#0a85ff;")
        .trim_end_matches(';')
        .to_string();
    let accent_fg = accent_colors
        .lines()
        .nth(1)
        .and_then(|line| line.strip_prefix("@define-color accent_fg_color "))
        .unwrap_or("#ffffff;")
        .trim_end_matches(';')
        .to_string();

    let fields = crate::field_css::gtk3_field_css(&load_accent_color_hex());
    format!("{}\n{fields}", include_str!("styles/gtk3.css"))
        .replace("__BG_COLOR__", bg_color)
        .replace("__FG_COLOR__", fg_color)
        .replace("__SIDEBAR_BG__", sidebar_bg)
        .replace("__ACCENT_BG_COLOR__", &accent_bg)
        .replace("__ACCENT_FG_COLOR__", &accent_fg)
        .replace("__BORDER_COLOR__", border_color)
        .replace("__POPUP_BG__", popup_bg)
        .replace("__POPUP_FG__", popup_fg)
        .replace("__POPUP_SEP__", popup_sep)
}

/// Escribe en `dir` la hoja de GTK 3 y las imágenes a las que se refiere.
fn write_gtk3_css(dir: &Path, css: &str) {
    for (name, svg) in crate::field_css::gtk3_field_files(&load_accent_color_hex()) {
        let _ = write_file_atomic_if_changed(&dir.join(name), &svg);
    }
    let _ = write_file_atomic_if_changed(&dir.join("gtk.css"), css);
}

fn set_gtk_decoration_layout_for(config_dir: &Path, buttons_right: bool) -> std::io::Result<()> {
    let layout_line = format!(
        "gtk-decoration-layout={}",
        window_decoration_layout_for(buttons_right)
    );

    for version in ["gtk-3.0", "gtk-4.0"] {
        let settings_path = config_dir.join(version).join("settings.ini");
        if let Some(parent) = settings_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = match std::fs::read_to_string(&settings_path) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        let mut lines = content.lines().map(str::to_string).collect::<Vec<_>>();

        let settings_start = lines.iter().position(|line| line.trim() == "[Settings]");
        let Some(mut start) = settings_start else {
            if !lines.is_empty() && !lines.last().map(|line| line.is_empty()).unwrap_or(false) {
                lines.push(String::new());
            }
            lines.push("[Settings]".to_string());
            lines.push(layout_line.clone());
            std::fs::write(settings_path, lines.join("\n") + "\n")?;
            continue;
        };

        start += 1;
        let end = lines[start..]
            .iter()
            .position(|line| line.trim().starts_with('['))
            .map(|offset| start + offset)
            .unwrap_or(lines.len());
        if let Some(index) = (start..end).find(|&index| {
            lines[index]
                .trim_start()
                .starts_with("gtk-decoration-layout=")
        }) {
            lines[index] = layout_line.clone();
        } else {
            lines.insert(end, layout_line.clone());
        }
        std::fs::write(settings_path, lines.join("\n") + "\n")?;
    }

    Ok(())
}

fn set_gtk_decoration_layout(config_dir: &Path) -> std::io::Result<()> {
    set_gtk_decoration_layout_for(config_dir, load_window_buttons_right())
}

static ATOMIC_TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Escribe un archivo de forma atómica (temporal en el mismo directorio + `rename`)
/// únicamente si el contenido difiere del actual. Devuelve `true` si el archivo cambió.
pub fn write_file_atomic_if_changed(path: &Path, content: &str) -> std::io::Result<bool> {
    if let Ok(existing) = std::fs::read_to_string(path) {
        if existing == content {
            return Ok(false);
        }
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let seq = ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("malus");
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    if let Err(err) = std::fs::write(&tmp_path, content) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(true)
}

/// Actualiza o inserta pares `clave=valor` por sección dentro de un archivo INI/keyfile
/// y lo persiste atómicamente solo cuando hubo cambios reales.
pub fn upsert_keyfile_entries(
    keyfile_path: &Path,
    updates: &[(&str, &[(&str, &str)])],
) -> std::io::Result<bool> {
    let existing = match std::fs::read_to_string(keyfile_path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err),
    };

    let mut sections: Vec<(Option<String>, Vec<String>)> = Vec::new();
    let mut current_header: Option<String> = None;
    let mut current_lines: Vec<String> = Vec::new();

    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
            if current_header.is_some() || !current_lines.is_empty() {
                sections.push((current_header.take(), std::mem::take(&mut current_lines)));
            }
            current_header = Some(trimmed[1..trimmed.len() - 1].to_string());
        } else if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with(';')
            || trimmed.contains('=')
        {
            current_lines.push(line.to_string());
        }
    }
    if current_header.is_some() || !current_lines.is_empty() {
        sections.push((current_header, current_lines));
    }

    for &(section_name, kv_pairs) in updates {
        let target_idx = sections
            .iter()
            .position(|(hdr, _)| hdr.as_deref() == Some(section_name));

        let idx = match target_idx {
            Some(i) => i,
            None => {
                if let Some((_, prev_lines)) = sections.last_mut() {
                    if !prev_lines.last().is_some_and(|l| l.trim().is_empty()) {
                        prev_lines.push(String::new());
                    }
                }
                sections.push((Some(section_name.to_string()), Vec::new()));
                sections.len() - 1
            }
        };

        let lines = &mut sections[idx].1;
        for &(key, val) in kv_pairs {
            let formatted = format!("{key}={val}");
            if let Some(pos) = lines.iter().position(|l| {
                let t = l.trim_start();
                t.strip_prefix(key)
                    .is_some_and(|rest| rest.trim_start().starts_with('='))
            }) {
                lines[pos] = formatted;
            } else {
                let insert_at = lines
                    .iter()
                    .rposition(|l| !l.trim().is_empty())
                    .map_or(0, |last_non_empty| last_non_empty + 1);
                lines.insert(insert_at, formatted);
            }
        }
    }

    let mut out = Vec::new();
    for (hdr, lines) in sections {
        if let Some(name) = hdr {
            out.push(format!("[{name}]"));
        }
        out.extend(lines);
    }

    let content = if out.is_empty() {
        String::new()
    } else {
        out.join("\n") + "\n"
    };

    write_file_atomic_if_changed(keyfile_path, &content)
}

fn update_gtk_ini_appearance(
    ini_path: &Path,
    dark_val: &str,
    gtk_theme: &str,
    icon_theme: &str,
) -> std::io::Result<bool> {
    let layout = active_window_decoration_layout();
    upsert_keyfile_entries(
        ini_path,
        &[(
            "Settings",
            &[
                ("gtk-decoration-layout", layout),
                ("gtk-application-prefer-dark-theme", dark_val),
                ("gtk-theme-name", gtk_theme),
                ("gtk-icon-theme-name", icon_theme),
            ],
        )],
    )
}

fn propagate_isolated_portal_environment_once(malus_config_dir: &Path) {
    if std::env::var_os("MALUS_ISOLATED_ENV_READY").is_some() {
        return;
    }

    let sentinel_path = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .map(|dir| dir.join("malus-isolated-env-ready"));

    if sentinel_path.as_ref().is_some_and(|p| p.exists()) {
        std::env::set_var("MALUS_ISOLATED_ENV_READY", "1");
        return;
    }

    std::env::set_var("MALUS_ISOLATED_ENV_READY", "1");
    if let Some(ref sentinel) = sentinel_path {
        let _ = std::fs::write(sentinel, b"1\n");
    }

    let config_dir = malus_config_dir.to_path_buf();
    let _ = std::thread::Builder::new()
        .name("malus-portal-env".to_string())
        .spawn(move || {
            let freetype_props = std::env::var("FREETYPE_PROPERTIES")
                .unwrap_or_else(|_| DEFAULT_FREETYPE_PROPERTIES.to_string());
            let _ = std::process::Command::new("dbus-update-activation-environment")
                .args([
                    "--systemd",
                    &format!("XDG_CONFIG_HOME={}", config_dir.display()),
                    "GSETTINGS_BACKEND=keyfile",
                    &format!("FREETYPE_PROPERTIES={freetype_props}"),
                ])
                .status();
            let _ = std::process::Command::new("systemctl")
                .args([
                    "--user",
                    "import-environment",
                    "XDG_CONFIG_HOME",
                    "GSETTINGS_BACKEND",
                    "FREETYPE_PROPERTIES",
                    "WAYLAND_DISPLAY",
                    "DISPLAY",
                ])
                .status();
            let _ = std::process::Command::new("systemctl")
                .args(["--user", "unset-environment", "GTK_USE_PORTAL"])
                .status();
            let has_display = std::env::var_os("WAYLAND_DISPLAY").is_some()
                || std::env::var_os("DISPLAY").is_some();
            if has_display {
                let _ = std::process::Command::new("systemctl")
                    .args([
                        "--user",
                        "restart",
                        "xdg-desktop-portal-gtk",
                        "xdg-desktop-portal",
                    ])
                    .status();
            }
        });
}

pub const DEFAULT_SYSTEM_FONT_NAME: &str = "Inter 11";
const DEFAULT_KEYFILE_FONT_NAME: &str = "'Inter 11'";
pub const DEFAULT_FREETYPE_PROPERTIES: &str =
    "truetype:interpreter-version=40 cff:no-stem-darkening=0 autofitter:no-stem-darkening=0";

fn is_unset_or_legacy_default_font(val: &str) -> bool {
    let cleaned = val.trim().trim_matches(|c| c == '\'' || c == '"').trim();
    cleaned.is_empty()
        || cleaned == "Adwaita Sans"
        || cleaned.starts_with("Adwaita Sans ")
        || cleaned == "Cantarell"
        || cleaned.starts_with("Cantarell ")
        || cleaned == "Sans"
        || cleaned.starts_with("Sans ")
}

fn read_section_key_value(path: &Path, section_name: &str, key: &str) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let mut in_section = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_section = &trimmed[1..trimmed.len() - 1] == section_name;
            continue;
        }
        if in_section {
            if let Some(rest) = trimmed.strip_prefix(key) {
                let rest = rest.trim_start();
                if let Some(val) = rest.strip_prefix('=') {
                    return Some(val.trim().to_string());
                }
            }
        }
    }
    None
}

/// Asegura que la fuente predeterminada del entorno Malus DE sea `Inter 11`
/// en el keyfile de GSettings y en `settings.ini` de GTK3/GTK4 cuando no está definida
/// o conserva valores heredados por defecto (`Adwaita Sans`, `Cantarell`, `Sans`).
pub fn ensure_default_font_settings(
    keyfile_path: &Path,
    gtk3_ini: &Path,
    gtk4_ini: &Path,
) -> std::io::Result<()> {
    if keyfile_path.exists() {
        let mut updates: Vec<(&str, &str)> = Vec::new();
        let needs_font =
            read_section_key_value(keyfile_path, "org/gnome/desktop/interface", "font-name")
                .is_none_or(|v| is_unset_or_legacy_default_font(&v));
        let needs_doc_font = read_section_key_value(
            keyfile_path,
            "org/gnome/desktop/interface",
            "document-font-name",
        )
        .is_none_or(|v| is_unset_or_legacy_default_font(&v));
        if needs_font {
            updates.push(("font-name", DEFAULT_KEYFILE_FONT_NAME));
        }
        if needs_doc_font {
            updates.push(("document-font-name", DEFAULT_KEYFILE_FONT_NAME));
        }
        for (key, default_val) in [
            ("font-antialiasing", "'grayscale'"),
            ("font-hinting", "'slight'"),
            ("font-rgba-order", "'rgb'"),
            ("font-rendering", "'manual'"),
        ] {
            let current = read_section_key_value(keyfile_path, "org/gnome/desktop/interface", key);
            let missing_or_auto = current.is_none()
                || (key == "font-rendering"
                    && current
                        .as_deref()
                        .is_some_and(|v| v.trim().trim_matches('\'') == "automatic"));
            if missing_or_auto {
                updates.push((key, default_val));
            }
        }
        if !updates.is_empty() {
            let _ =
                upsert_keyfile_entries(keyfile_path, &[("org/gnome/desktop/interface", &updates)])?;
        }
    }

    for (is_gtk4, ini_path) in [(false, gtk3_ini), (true, gtk4_ini)] {
        if ini_path.exists() {
            let mut gtk_updates: Vec<(&str, &str)> = Vec::new();
            let needs_gtk_font = read_section_key_value(ini_path, "Settings", "gtk-font-name")
                .is_none_or(|v| is_unset_or_legacy_default_font(&v));
            if needs_gtk_font {
                gtk_updates.push(("gtk-font-name", DEFAULT_SYSTEM_FONT_NAME));
            }
            for (key, default_val) in [
                ("gtk-xft-antialias", "1"),
                ("gtk-xft-hinting", "1"),
                ("gtk-xft-hintstyle", "hintslight"),
                ("gtk-xft-rgba", "none"),
            ] {
                if read_section_key_value(ini_path, "Settings", key).is_none() {
                    gtk_updates.push((key, default_val));
                }
            }
            if is_gtk4
                && read_section_key_value(ini_path, "Settings", "gtk-hint-font-metrics").is_none()
            {
                gtk_updates.push(("gtk-hint-font-metrics", "1"));
            }
            if !gtk_updates.is_empty() {
                let _ = upsert_keyfile_entries(ini_path, &[("Settings", &gtk_updates)])?;
            }
        }
    }

    Ok(())
}

pub const DEFAULT_ICON_THEME_DARK: &str = "Malus-Dark";
pub const DEFAULT_ICON_THEME_LIGHT: &str = "Malus";

fn is_unset_or_legacy_default_icon_theme(value: &str) -> bool {
    let clean = value.trim().trim_matches('\'').trim_matches('"');
    clean.is_empty() || clean.eq_ignore_ascii_case("Adwaita")
}

fn ensure_default_icon_theme_settings(
    keyfile_path: &Path,
    gtk3_ini: &Path,
    gtk4_ini: &Path,
    is_dark: bool,
) -> std::io::Result<()> {
    let default_theme = if is_dark {
        DEFAULT_ICON_THEME_DARK
    } else {
        DEFAULT_ICON_THEME_LIGHT
    };
    let quoted_theme = format!("'{}'", default_theme);

    if keyfile_path.exists() {
        let needs_icon_theme =
            read_section_key_value(keyfile_path, "org/gnome/desktop/interface", "icon-theme")
                .is_none_or(|v| is_unset_or_legacy_default_icon_theme(&v));
        if needs_icon_theme {
            let _ = upsert_keyfile_entries(
                keyfile_path,
                &[(
                    "org/gnome/desktop/interface",
                    &[("icon-theme", quoted_theme.as_str())],
                )],
            )?;
        }
    }

    for ini_path in [gtk3_ini, gtk4_ini] {
        if ini_path.exists() {
            let needs_icon_theme =
                read_section_key_value(ini_path, "Settings", "gtk-icon-theme-name")
                    .is_none_or(|v| is_unset_or_legacy_default_icon_theme(&v));
            if needs_icon_theme {
                let _ = upsert_keyfile_entries(
                    ini_path,
                    &[("Settings", &[("gtk-icon-theme-name", default_theme)])],
                )?;
            }
        }
    }

    Ok(())
}

/// Configura Fontconfig aislado en `$XDG_CONFIG_HOME/fontconfig/conf.d/10-malus-inter.conf`
/// para que `sans-serif`, `sans` y `system-ui` prefieran `Inter` dentro de Malus DE
/// y utilicen suavizado en escala de grises + hinting vertical ligero estilo macOS,
/// sin modificar la configuración global de GNOME del usuario.
pub fn ensure_isolated_fontconfig_inter(malus_config_dir: &Path) -> std::io::Result<()> {
    let conf_dir = malus_config_dir.join("fontconfig").join("conf.d");
    std::fs::create_dir_all(&conf_dir)?;
    let conf_path = conf_dir.join("10-malus-inter.conf");
    let content = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <!-- Fuente predeterminada del entorno Malus DE: Inter -->
  <alias>
    <family>sans-serif</family>
    <prefer>
      <family>Inter</family>
    </prefer>
  </alias>
  <alias>
    <family>sans</family>
    <prefer>
      <family>Inter</family>
    </prefer>
  </alias>
  <alias>
    <family>system-ui</family>
    <prefer>
      <family>Inter</family>
    </prefer>
  </alias>

  <!-- Renderizado estilo macOS: suavizado en escala de grises sin fringing RGB,
       hinting vertical ligero (autofitter con stem darkening) y métricas horizontales puras -->
  <match target="font">
    <edit name="antialias" mode="assign">
      <bool>true</bool>
    </edit>
    <edit name="hinting" mode="assign">
      <bool>true</bool>
    </edit>
    <edit name="hintstyle" mode="assign">
      <const>hintslight</const>
    </edit>
    <edit name="autohint" mode="assign">
      <bool>true</bool>
    </edit>
    <edit name="rgba" mode="assign">
      <const>none</const>
    </edit>
    <edit name="lcdfilter" mode="assign">
      <const>lcddefault</const>
    </edit>
    <edit name="embeddedbitmap" mode="assign">
      <bool>false</bool>
    </edit>
  </match>
</fontconfig>
"#;
    write_file_atomic_if_changed(&conf_path, content)?;
    Ok(())
}

pub fn titlebar_double_click_gtk_action(action: u8) -> &'static str {
    match action {
        1 => "minimize",
        2 => "none",
        _ => "toggle-maximize",
    }
}

pub fn sync_titlebar_double_click_action(config_dir: &Path, action: u8) -> std::io::Result<()> {
    let gtk_action = titlebar_double_click_gtk_action(action);
    for version in ["gtk-3.0", "gtk-4.0"] {
        let ini_path = config_dir.join(version).join("settings.ini");
        upsert_keyfile_entries(
            &ini_path,
            &[(
                "Settings",
                &[("gtk-titlebar-double-click", gtk_action)],
            )],
        )?;
    }

    let keyfile_path = config_dir.join("glib-2.0/settings/keyfile");
    let quoted = format!("'{gtk_action}'");
    upsert_keyfile_entries(
        &keyfile_path,
        &[(
            "org/gnome/desktop/wm/preferences",
            &[("action-double-click-titlebar", quoted.as_str())],
        )],
    )?;

    Ok(())
}

pub fn ensure_keyfile_button_layout_for(
    keyfile_path: &Path,
    buttons_right: bool,
) -> std::io::Result<()> {
    if !keyfile_path.exists() {
        return Ok(());
    }
    let quoted = format!("'{}'", window_decoration_layout_for(buttons_right));
    upsert_keyfile_entries(
        keyfile_path,
        &[(
            "org/gnome/desktop/wm/preferences",
            &[("button-layout", quoted.as_str())],
        )],
    )
    .map(|_| ())
}

pub fn ensure_keyfile_button_layout(keyfile_path: &Path) -> std::io::Result<()> {
    ensure_keyfile_button_layout_for(keyfile_path, load_window_buttons_right())
}

pub fn set_gsettings_button_layout(config_dir: &Path) {
    let keyfile_path = config_dir.join("glib-2.0/settings/keyfile");
    if let Err(error) = ensure_keyfile_button_layout(&keyfile_path) {
        tracing::warn!("No se pudo escribir el layout de botones en keyfile: {error}");
    }
}

/// Aplica el layout de botones de ventana (`buttons_right = false` -> `close,minimize,maximize:`,
/// `buttons_right = true` -> `:minimize,maximize,close`) en GTK3/GTK4, GSettings keyfile y Firefox.
pub fn apply_window_buttons_layout(buttons_right: bool) {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let malus_config_dir = PathBuf::from(&home).join(".config").join("malus-de");
    let layout = window_decoration_layout_for(buttons_right);
    let quoted = format!("'{layout}'");

    if let Err(error) = set_gtk_decoration_layout_for(&malus_config_dir, buttons_right) {
        tracing::warn!("No se pudo actualizar gtk-decoration-layout en settings.ini: {error}");
    }

    let keyfile_path = malus_config_dir.join("glib-2.0/settings/keyfile");
    if let Err(error) = upsert_keyfile_entries(
        &keyfile_path,
        &[(
            "org/gnome/desktop/wm/preferences",
            &[("button-layout", quoted.as_str())],
        )],
    ) {
        tracing::warn!("No se pudo actualizar button-layout en keyfile: {error}");
    }

    setup_firefox_configuration_for(&malus_config_dir, buttons_right);

    let _ = std::process::Command::new("gsettings")
        .args([
            "set",
            "org.gnome.desktop.wm.preferences",
            "button-layout",
            layout,
        ])
        .env("XDG_CONFIG_HOME", &malus_config_dir)
        .env("GSETTINGS_BACKEND", "keyfile")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Inicializa el entorno de configuración aislado para Malus DE en `$HOME/.config/malus-de`.
/// Configura el backend `keyfile` de GSettings y los archivos `settings.ini` de GTK3/GTK4
/// con el layout de botones a la macOS (`close,minimize,maximize:`) sin alterar dconf del host.
pub fn setup_isolated_session_environment() -> std::io::Result<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let malus_config_dir = PathBuf::from(&home).join(".config").join("malus-de");

    std::env::set_var("XDG_CONFIG_HOME", &malus_config_dir);
    std::env::set_var("GSETTINGS_BACKEND", "keyfile");
    std::env::remove_var("GTK_USE_PORTAL");
    if std::env::var_os("FREETYPE_PROPERTIES").is_none() {
        std::env::set_var("FREETYPE_PROPERTIES", DEFAULT_FREETYPE_PROPERTIES);
    }

    // Ruta rápida: si `malus-session` (o el compositor) ya dejó inicializado el entorno aislado,
    // evitamos repetir escrituras de CSS, Electron, Firefox y MIME en cada daemon del shell.
    if std::env::var_os("MALUS_ISOLATED_ENV_READY").is_some()
        && malus_config_dir.join("glib-2.0/settings/keyfile").is_file()
        && malus_config_dir.join("gtk-4.0/gtk.css").is_file()
    {
        if std::env::var_os("XCURSOR_THEME").is_none() || std::env::var_os("XCURSOR_SIZE").is_none()
        {
            let (cursor_theme, cursor_size) = load_cursor_config();
            std::env::set_var("XCURSOR_THEME", &cursor_theme);
            std::env::set_var("XCURSOR_SIZE", cursor_size.to_string());
        }
        if std::env::var_os("XCURSOR_PATH").is_none() {
            let user_icons_dir = PathBuf::from(&home).join(".local/share/icons");
            let dot_icons_dir = PathBuf::from(&home).join(".icons");
            let xcursor_path = format!(
                "{}:{}:{}:{}:/usr/share/icons",
                user_icons_dir.display(),
                dot_icons_dir.display(),
                crate::paths::data_dir().join("cursors").display(),
                concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/cursors")
            );
            std::env::set_var("XCURSOR_PATH", xcursor_path);
        }
        return Ok(malus_config_dir);
    }

    // 1. Directorio glib-2.0/settings para el backend GSettings keyfile (preservar si ya existe)
    let keyfile_dir = malus_config_dir.join("glib-2.0").join("settings");
    std::fs::create_dir_all(&keyfile_dir)?;
    let keyfile_path = keyfile_dir.join("keyfile");
    let button_layout = active_window_decoration_layout();
    if !keyfile_path.exists() {
        let keyfile_content = format!(
            "[org/gnome/desktop/wm/preferences]\nbutton-layout='{button_layout}'\n\n[org/gnome/desktop/interface]\ncolor-scheme='prefer-light'\ncursor-theme='macOS'\ncursor-size=24\ndocument-font-name='Inter 11'\nfont-antialiasing='grayscale'\nfont-hinting='slight'\nfont-name='Inter 11'\nfont-rendering='manual'\nfont-rgba-order='rgb'\nicon-theme='Malus'\ngtk-theme='Adwaita'\n\n[org/gnome/settings-daemon/plugins/xsettings]\noverrides={{'Gtk/ShellShowsAppMenu': <1>, 'Gtk/ShellShowsMenubar': <1>}}\n"
        );
        write_file_atomic_if_changed(&keyfile_path, &keyfile_content)?;
    } else {
        let _ = ensure_keyfile_button_layout(&keyfile_path);
    }

    // 1.1. Configuración de portales para Malus DE (~/.config/malus-de/xdg-desktop-portal/portals.conf)
    // Dirigir Settings hacia xdg-desktop-portal-gtk para evitar contaminación desde el host GNOME.
    // Abrir/Guardar va al backend propio (`malus-de-portal`, ADR 0016) y, si falta, a GTK.
    let portal_dir = malus_config_dir.join("xdg-desktop-portal");
    let _ = std::fs::create_dir_all(&portal_dir);
    let portal_content = r#"[preferred]
default=gtk;
org.freedesktop.impl.portal.FileChooser=malus;gtk;
org.freedesktop.impl.portal.Settings=gtk;
org.freedesktop.impl.portal.Secret=gnome-keyring;
"#;
    let _ = write_file_atomic_if_changed(&portal_dir.join("portals.conf"), portal_content);
    let _ = write_file_atomic_if_changed(&portal_dir.join("malus-portals.conf"), portal_content);
    let _ = write_file_atomic_if_changed(&portal_dir.join("Malus-portals.conf"), portal_content);

    // 1.2. Propagar variables de entorno aisladas a D-Bus/systemd solo una vez por sesión y sin bloquear UI
    propagate_isolated_portal_environment_once(&malus_config_dir);

    let (cursor_theme, cursor_size) = load_cursor_config();

    // 2. Archivos settings.ini para GTK3 y GTK4 (preservar configuraciones existentes del usuario)
    let gtk3_dir = malus_config_dir.join("gtk-3.0");
    std::fs::create_dir_all(&gtk3_dir)?;
    let gtk3_ini = gtk3_dir.join("settings.ini");
    if !gtk3_ini.exists() {
        let gtk_ini_content = format!(
            "[Settings]\ngtk-decoration-layout={}\ngtk-application-prefer-dark-theme=0\ngtk-cursor-theme-name={}\ngtk-cursor-theme-size={}\ngtk-font-name={}\ngtk-xft-antialias=1\ngtk-xft-hinting=1\ngtk-xft-hintstyle=hintslight\ngtk-xft-rgba=none\ngtk-theme-name=Adwaita\ngtk-icon-theme-name={}\n",
            button_layout, cursor_theme, cursor_size, DEFAULT_SYSTEM_FONT_NAME, DEFAULT_ICON_THEME_LIGHT
        );
        write_file_atomic_if_changed(&gtk3_ini, &gtk_ini_content)?;
    }

    let gtk4_dir = malus_config_dir.join("gtk-4.0");
    std::fs::create_dir_all(&gtk4_dir)?;
    let gtk4_ini = gtk4_dir.join("settings.ini");
    if !gtk4_ini.exists() {
        let gtk_ini_content = format!(
            "[Settings]\ngtk-decoration-layout={}\ngtk-application-prefer-dark-theme=0\ngtk-cursor-theme-name={}\ngtk-cursor-theme-size={}\ngtk-font-name={}\ngtk-xft-antialias=1\ngtk-xft-hinting=1\ngtk-xft-hintstyle=hintslight\ngtk-xft-rgba=none\ngtk-hint-font-metrics=1\ngtk-theme-name=Adwaita\ngtk-icon-theme-name={}\n",
            button_layout, cursor_theme, cursor_size, DEFAULT_SYSTEM_FONT_NAME, DEFAULT_ICON_THEME_LIGHT
        );
        write_file_atomic_if_changed(&gtk4_ini, &gtk_ini_content)?;
    }

    let _ = ensure_default_font_settings(&keyfile_path, &gtk3_ini, &gtk4_ini);
    let _ = ensure_isolated_fontconfig_inter(&malus_config_dir);

    set_gtk_decoration_layout(&malus_config_dir)?;
    set_gsettings_button_layout(&malus_config_dir);

    // 2.1. Hojas de estilo GTK exclusivas de Malus DE (generar y escribir solo la activa)
    let is_dark = is_dark_mode_active();
    let _ = ensure_default_icon_theme_settings(&keyfile_path, &gtk3_ini, &gtk4_ini, is_dark);
    let active_gtk3 = get_malus_gtk3_css(is_dark);
    let active_css = get_malus_gtk_css(is_dark);

    // GTK 3
    write_gtk3_css(&gtk3_dir, &active_gtk3);

    // GTK 4
    let _ = write_file_atomic_if_changed(&gtk4_dir.join("gtk.css"), &active_css);
    let gtk4_dark_path = gtk4_dir.join("gtk-dark.css");
    if is_dark {
        let _ = write_file_atomic_if_changed(&gtk4_dark_path, &active_css);
    } else if !gtk4_dark_path.exists() {
        let _ = write_file_atomic_if_changed(&gtk4_dark_path, &get_malus_gtk_css(true));
    }

    // 3. Configuración de monitores y escalado fraccionario (~/.config/malus-de/monitors.toml)
    let monitors_path = malus_config_dir.join("monitors.toml");
    if !monitors_path.exists() {
        let displays_cfg = DisplaysConfig::load();
        if let Ok(toml_str) = toml::to_string_pretty(&displays_cfg) {
            let header = "# Configuración de Pantallas y Monitores para Malus DE\n# Soporte nativo para múltiples pantallas 4K con escalado fraccionario independiente.\n\n";
            let _ = std::fs::write(&monitors_path, format!("{}{}", header, toml_str));
        }
    }

    // 4. Configuración del Dock (~/.config/malus-de/dock.toml)
    let dock_path = malus_config_dir.join("dock.toml");
    let dock_cfg = DockConfig::load_or_create_default();
    if !dock_path.exists() {
        let _ = dock_cfg.save();
    }
    let _ = sync_titlebar_double_click_action(
        &malus_config_dir,
        dock_cfg.titlebar_double_click_action,
    );

    // 5. Configuración de Teclado y Entrada (~/.config/malus-de/input.toml)
    let input_path = malus_config_dir.join("input.toml");
    if !input_path.exists() {
        let input_cfg = InputConfig::load();
        let _ = input_cfg.save();
    }

    // 6. Configuración de editores Electron (Antigravity IDE, Code) para controles a la izquierda
    setup_electron_ide_configurations(&malus_config_dir);

    // 7. Configuración de Mozilla Firefox (controles semáforo macOS vía userChrome.css)
    setup_firefox_configuration(&malus_config_dir);

    // 8. Asociaciones MIME por defecto (paquetes .rpm, flatpak, etc. hacia GNOME Software)
    setup_default_mime_applications(&malus_config_dir);

    // 8b. Asegurar el fondo de pantalla predeterminado integrado si el usuario aún no configuró uno
    ensure_default_wallpaper(&malus_config_dir);

    // 9. Asegurar que el tema de cursores macOS integrado esté disponible en el entorno del usuario
    let bundled_cursor_dirs = [
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/cursors")),
        crate::paths::data_dir().join("cursors"),
    ];
    let user_icons_dir = PathBuf::from(&home).join(".local/share/icons");
    let dot_icons_dir = PathBuf::from(&home).join(".icons");
    let _ = std::fs::create_dir_all(&user_icons_dir);
    let _ = std::fs::create_dir_all(&dot_icons_dir);
    for variant in ["macOS", "macOS-White"] {
        if let Some(src_dir) = bundled_cursor_dirs
            .iter()
            .map(|base| base.join(variant))
            .find(|p| p.join("cursors").is_dir())
        {
            for target_base in [&user_icons_dir, &dot_icons_dir] {
                let dst = target_base.join(variant);
                if !dst.exists() {
                    #[cfg(unix)]
                    let _ = std::os::unix::fs::symlink(&src_dir, &dst);
                }
            }
        }
    }

    // Exportar variables de cursor para los procesos iniciados desde Malus DE
    let xcursor_path = format!(
        "{}:{}:{}:{}:/usr/share/icons",
        user_icons_dir.display(),
        dot_icons_dir.display(),
        crate::paths::data_dir().join("cursors").display(),
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/cursors")
    );
    std::env::set_var("XCURSOR_PATH", xcursor_path);
    std::env::set_var("XCURSOR_THEME", &cursor_theme);
    std::env::set_var("XCURSOR_SIZE", cursor_size.to_string());

    Ok(malus_config_dir)
}

/// Nombre del archivo de fondo de pantalla predeterminado integrado en el proyecto (Pexels License).
pub const DEFAULT_WALLPAPER_FILENAME: &str = "pexels-jbarbozameca-41027443.webp";

/// Directorio de caché compartido legible por el usuario `greeter` (fondos y estado de último inicio).
pub const GREETER_CACHE_DIR: &str = "/var/cache/malus-de/greeter";

/// Resuelve el fondo de pantalla cacheado para el greeter (primero específico del usuario,
/// luego global en `/var/cache/malus-de/greeter/`, y por último el fondo empaquetado).
pub fn resolve_greeter_wallpaper_path(username: Option<&str>) -> Option<PathBuf> {
    let cache_dir = Path::new(GREETER_CACHE_DIR);
    let exts = ["png", "jpg", "jpeg", "webp", "svg"];
    if let Some(user) = username.map(str::trim).filter(|u| !u.is_empty()) {
        let safe_user: String = user
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            .collect();
        if !safe_user.is_empty() {
            for ext in exts {
                let candidate = cache_dir.join(format!("wallpaper-{safe_user}.{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    for ext in exts {
        let candidate = cache_dir.join(format!("wallpaper.{ext}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    default_bundled_wallpaper_path()
}

/// Resuelve la ruta al fondo de pantalla predeterminado integrado en el repositorio o instalado en el sistema.
pub fn default_bundled_wallpaper_path() -> Option<PathBuf> {
    let candidates = [
        PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/wallpapers/pexels-jbarbozameca-41027443.webp"
        )),
        crate::paths::data_dir().join("wallpapers").join(DEFAULT_WALLPAPER_FILENAME),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

/// Instala el fondo de pantalla predeterminado en `~/.config/malus-de/wallpaper.webp`
/// cuando no existe ningún fondo configurado por el usuario ni se eligió explícitamente el degradado.
pub fn ensure_default_wallpaper(malus_config_dir: &Path) {
    if malus_config_dir.join(".wallpaper-gradient").exists() {
        return;
    }
    let has_custom = ["png", "jpg", "jpeg", "webp", "svg"].iter().any(|ext| {
        malus_config_dir
            .join(format!("wallpaper.{}", ext))
            .is_file()
    });
    if has_custom {
        return;
    }
    if let Some(bundled) = default_bundled_wallpaper_path() {
        let _ = std::fs::create_dir_all(malus_config_dir);
        let _ = std::fs::copy(bundled, malus_config_dir.join("wallpaper.webp"));
    }
}

/// Configura los editores basados en VS Code / Electron (Antigravity, Antigravity IDE, Code) para que utilicen
/// la barra personalizada pero con controles custom (`"window.controlsStyle": "custom"`), permitiendo
/// que los controles de ventana respeten la posición y estética de macOS en Malus DE.
pub fn setup_electron_ide_configurations(malus_config_dir: &Path) {
    let ide_names = [
        "Antigravity",
        "Antigravity IDE",
        "Code",
        "Code - OSS",
        "VSCodium",
    ];
    for ide_name in ide_names {
        let user_dir = malus_config_dir.join(ide_name).join("User");
        let settings_path = user_dir.join("settings.json");

        if !settings_path.exists() {
            let _ = std::fs::create_dir_all(&user_dir);
            let default_settings = serde_json::json!({
                "window.titleBarStyle": "custom",
                "window.controlsStyle": "custom"
            });
            if let Ok(content) = serde_json::to_string_pretty(&default_settings) {
                let _ = std::fs::write(&settings_path, content);
            }
        } else if let Ok(existing) = std::fs::read_to_string(&settings_path) {
            if let Ok(mut json) = serde_json::from_str::<serde_json::Value>(&existing) {
                let mut modified = false;
                if let Some(obj) = json.as_object_mut() {
                    if obj.get("window.controlsStyle").and_then(|v| v.as_str()) != Some("custom") {
                        obj.insert(
                            "window.controlsStyle".to_string(),
                            serde_json::Value::String("custom".to_string()),
                        );
                        modified = true;
                    }
                    if obj.get("window.titleBarStyle").and_then(|v| v.as_str()) != Some("custom") {
                        obj.insert(
                            "window.titleBarStyle".to_string(),
                            serde_json::Value::String("custom".to_string()),
                        );
                        modified = true;
                    }
                }
                if modified {
                    if let Ok(content) = serde_json::to_string_pretty(&json) {
                        let _ = std::fs::write(&settings_path, content);
                    }
                }
            }
        }
    }
}

/// Resuelve la ruta al wrapper de Malus DE para editores basados en Electron
/// (Antigravity IDE, VS Code, Code - OSS, VSCodium).
pub fn resolve_electron_ide_wrapper(exe: &str) -> Option<PathBuf> {
    let is_antigravity = exe == "antigravity-ide"
        || exe == "antigravity"
        || exe.ends_with("/antigravity-ide")
        || exe.ends_with("/antigravity");

    let is_vscode = exe == "code"
        || exe == "code-oss"
        || exe == "vscode"
        || exe == "codium"
        || exe == "vscodium"
        || exe.ends_with("/code")
        || exe.ends_with("/code-oss")
        || exe.ends_with("/codium")
        || exe.ends_with("/vscodium");

    if !is_antigravity && !is_vscode {
        return None;
    }

    let home = std::env::var("HOME").ok().map(PathBuf::from);
    let bin_dir = crate::paths::bin_dir();
    let mut candidate_paths = Vec::new();

    if is_antigravity {
        if let Some(h) = &home {
            candidate_paths.push(h.join(".local/bin/antigravity-ide-wrapper"));
        }
        candidate_paths.push(bin_dir.join("antigravity-ide-wrapper"));
    }

    if is_vscode {
        if let Some(h) = &home {
            candidate_paths.push(h.join(".local/bin/code-wrapper"));
        }
        candidate_paths.push(bin_dir.join("code-wrapper"));
    }

    // Wrappers unificados de Malus DE
    if let Some(h) = &home {
        candidate_paths.push(h.join(".local/bin/malus-ide-wrapper"));
    }
    candidate_paths.push(bin_dir.join("malus-ide-wrapper"));

    for path in candidate_paths {
        if path.is_file() {
            return Some(path);
        }
    }

    None
}

/// Configura los perfiles de Mozilla Firefox para que utilicen los controles de ventana
/// semáforo de Malus DE según el lado elegido (`buttons_right = false` izquierda macOS,
/// `buttons_right = true` derecha en orden minimizar, maximizar, cerrar).
pub fn setup_firefox_configuration_for(malus_config_dir: &Path, buttons_right: bool) {
    let mut candidate_dirs = Vec::new();

    // 1. Perfiles bajo el XDG_CONFIG_HOME aislado de Malus DE (~/.config/malus-de/mozilla/firefox)
    let isolated_firefox_dir = malus_config_dir.join("mozilla").join("firefox");
    candidate_dirs.push(isolated_firefox_dir.clone());

    // 2. Perfiles estándar del host (~/.mozilla/firefox)
    if let Ok(home) = std::env::var("HOME") {
        let host_firefox_dir = PathBuf::from(home).join(".mozilla").join("firefox");
        if host_firefox_dir != isolated_firefox_dir {
            candidate_dirs.push(host_firefox_dir);
        }
    }

    let mut configured_any_profile = false;

    for base_dir in &candidate_dirs {
        if !base_dir.exists() {
            continue;
        }

        // Buscar perfiles definidos en profiles.ini si existe
        let mut profile_subdirs = Vec::new();
        let profiles_ini_path = base_dir.join("profiles.ini");
        if let Ok(content) = std::fs::read_to_string(&profiles_ini_path) {
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with("Path=") {
                    let rel_path = trimmed.trim_start_matches("Path=").trim();
                    if !rel_path.is_empty() {
                        profile_subdirs.push(base_dir.join(rel_path));
                    }
                }
            }
        }

        // Escanear también todas las carpetas hijas por si hay perfiles no registrados en profiles.ini
        if let Ok(entries) = std::fs::read_dir(base_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && !profile_subdirs.contains(&path) {
                    let is_profile = path.join("prefs.js").exists()
                        || path.join("compatibility.ini").exists()
                        || path.join("times.json").exists()
                        || path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| n.contains(".default") || n.contains(".release"))
                            .unwrap_or(false);
                    if is_profile {
                        profile_subdirs.push(path);
                    }
                }
            }
        }

        for profile_dir in profile_subdirs {
            apply_firefox_profile_styles_for(&profile_dir, buttons_right);
            configured_any_profile = true;
        }
    }

    // 3. Si es una instalación limpia de Malus DE donde aún no se ha abierto Firefox por primera vez,
    // pre-crear un perfil default inicial con los estilos ya inyectados
    if !configured_any_profile {
        let default_profile_dir = isolated_firefox_dir.join("default-release");
        let _ = std::fs::create_dir_all(&default_profile_dir);
        apply_firefox_profile_styles_for(&default_profile_dir, buttons_right);

        let initial_profiles_ini = r#"[General]
StartWithLastProfile=1
Version=2

[Profile0]
Name=default-release
IsRelative=1
Path=default-release
Default=1

[InstallMalusDE]
Default=default-release
Locked=1
"#;
        let _ = std::fs::write(
            isolated_firefox_dir.join("profiles.ini"),
            initial_profiles_ini,
        );
    }
}

pub fn setup_firefox_configuration(malus_config_dir: &Path) {
    setup_firefox_configuration_for(malus_config_dir, load_window_buttons_right());
}

/// Genera el `userChrome.css` de Firefox con los botones semáforo a la izquierda (macOS)
/// o a la derecha en orden minimizar, maximizar, cerrar.
pub fn firefox_user_chrome_css_for(buttons_right: bool) -> String {
    if !buttons_right {
        return MALUS_FIREFOX_USER_CHROME_CSS.to_string();
    }
    format!(
        "{}\n/* Disposición de botones a la derecha: minimizar, maximizar, cerrar */\n#TabsToolbar .titlebar-buttonbox-container {{\n    -moz-box-ordinal-group: 100 !important;\n    order: 100 !important;\n    margin-left: 14px !important;\n    margin-right: 16px !important;\n    justify-content: flex-end !important;\n}}\n.titlebar-buttonbox > .titlebar-min,\n:root:-moz-window-inactive .titlebar-buttonbox:hover > .titlebar-min,\n:root[inactive] .titlebar-buttonbox:hover > .titlebar-min {{\n    -moz-box-ordinal-group: 1 !important;\n    order: 1 !important;\n}}\n.titlebar-buttonbox > .titlebar-max,\n.titlebar-buttonbox > .titlebar-restore,\n:root:-moz-window-inactive .titlebar-buttonbox:hover > .titlebar-max,\n:root:-moz-window-inactive .titlebar-buttonbox:hover > .titlebar-restore,\n:root[inactive] .titlebar-buttonbox:hover > .titlebar-max,\n:root[inactive] .titlebar-buttonbox:hover > .titlebar-restore {{\n    -moz-box-ordinal-group: 2 !important;\n    order: 2 !important;\n}}\n.titlebar-buttonbox > .titlebar-close,\n:root:-moz-window-inactive .titlebar-buttonbox:hover > .titlebar-close,\n:root[inactive] .titlebar-buttonbox:hover > .titlebar-close {{\n    -moz-box-ordinal-group: 3 !important;\n    order: 3 !important;\n}}\n",
        MALUS_FIREFOX_USER_CHROME_CSS
    )
}

/// Aplica o actualiza `chrome/userChrome.css` y la preferencia en `user.js` para un perfil específico de Firefox.
pub fn apply_firefox_profile_styles_for(profile_dir: &Path, buttons_right: bool) {
    let chrome_dir = profile_dir.join("chrome");
    let _ = std::fs::create_dir_all(&chrome_dir);
    let user_chrome_path = chrome_dir.join("userChrome.css");
    let target_css = firefox_user_chrome_css_for(buttons_right);

    let should_write_css = match std::fs::read_to_string(&user_chrome_path) {
        Ok(existing) => existing != target_css,
        Err(_) => true,
    };

    if should_write_css {
        let _ = std::fs::write(&user_chrome_path, target_css);
        tracing::info!(
            "🎨 [Firefox] userChrome.css actualizado en: {:?}",
            user_chrome_path
        );
    }

    let user_js_path = profile_dir.join("user.js");
    let pref_line = "user_pref(\"toolkit.legacyUserProfileCustomizations.stylesheets\", true);";

    if user_js_path.exists() {
        if let Ok(content) = std::fs::read_to_string(&user_js_path) {
            if !content.contains("toolkit.legacyUserProfileCustomizations.stylesheets") {
                let new_content = format!("{}\n{}\n", content.trim_end(), pref_line);
                let _ = std::fs::write(&user_js_path, new_content);
            }
        }
    } else {
        let content = format!(
            "// Malus DE - Configuración de interfaz de ventana\n{}\n",
            pref_line
        );
        let _ = std::fs::write(&user_js_path, content);
    }
}

pub fn apply_firefox_profile_styles(profile_dir: &Path) {
    apply_firefox_profile_styles_for(profile_dir, load_window_buttons_right());
}

/// Lo que Vista Previa abre de forma predeterminada: PDF, imágenes y modelos 3D. Textos y
/// documentos de oficina los abre también, pero no se los quita a su editor.
const PREVIEW_DEFAULTS: &[&str] = &[
    "application/pdf",
    "image/png",
    "image/apng",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/tiff",
    "image/bmp",
    "image/vnd.microsoft.icon",
    "image/x-win-bitmap",
    "image/heif",
    "image/avif",
    "image/jxl",
    "image/jp2",
    "image/x-jp2-codestream",
    "image/jpx",
    "image/jpm",
    "image/vnd.adobe.photoshop",
    "image/x-psb",
    "image/x-exr",
    "image/vnd.radiance",
    "image/x-tga",
    "image/x-sgi",
    "image/x-rgb",
    "image/x-pict",
    "image/x-macpaint",
    "image/x-quicktime",
    "image/x-xbitmap",
    "image/x-xpixmap",
    "image/x-xwindowdump",
    "image/vnd.zbrush.pcx",
    "image/x-portable-pixmap",
    "image/x-portable-graymap",
    "image/x-portable-bitmap",
    "image/x-portable-anymap",
    "image/x-pfm",
    "image/x-phm",
    "image/vnd.ms-dds",
    "image/x-cmu-raster",
    "image/x-sun-raster",
    "application/fits",
    "image/qoi",
    "image/x-photo-cd",
    "image/vnd.wap.wbmp",
    "image/g3fax",
    "image/x-adobe-dng",
    "image/x-canon-cr2",
    "image/x-canon-cr3",
    "image/x-canon-crw",
    "image/x-nikon-nef",
    "image/x-nikon-nrw",
    "image/x-sony-arw",
    "image/x-sony-sr2",
    "image/x-sony-srf",
    "image/x-fuji-raf",
    "image/x-olympus-orf",
    "image/x-panasonic-rw2",
    "image/x-panasonic-rw",
    "image/x-pentax-pef",
    "image/x-samsung-srw",
    "image/x-sigma-x3f",
    "image/x-hasselblad-3fr",
    "image/x-epson-erf",
    "image/x-minolta-mrw",
    "image/x-leaf-mos",
    "image/x-mamiya-mef",
    "image/x-phaseone-iiq",
    "image/x-kodak-kdc",
    "image/x-kodak-dcr",
    "image/x-kodak-k25",
    "image/svg+xml",
    "image/svg+xml-compressed",
    "image/x-icns",
    "image/heic",
    "image/x-icon",
    "model/stl",
    "model/gltf+json",
    "model/gltf-binary",
    "model/obj",
    "model/vnd.usdz+zip",
    "model/vnd.usd",
    "model/x-ply",
    "model/x-alembic",
    "model/x-materialx",
    "model/x-openvdb",
    "model/vnd.collada+xml",
    "model/x-gaussian-splat",
];

/// Configura las asociaciones MIME por defecto en `mimeapps.list` para que
/// los orígenes y apps de Flatpak (.flatpakrepo, .flatpakref) se abran con la Tienda, y los paquetes
/// sueltos (.rpm, .flatpak, .deb) con GNOME Software, al hacer doble clic.
pub fn setup_default_mime_applications(malus_config_dir: &Path) {
    let mime_path = malus_config_dir.join("mimeapps.list");
    let default_package_associations: &[(&str, &str)] = &[
        ("inode/directory", "dev.malus.Branches.desktop"),
        ("x-scheme-handler/trash", "dev.malus.Branches.desktop"),
        (
            "application/x-rpm",
            "gnome-software-local-file-packagekit.desktop",
        ),
        (
            "application/x-redhat-package-manager",
            "gnome-software-local-file-packagekit.desktop",
        ),
        (
            "application/vnd.flatpak",
            "gnome-software-local-file-flatpak.desktop",
        ),
        (
            "application/vnd.flatpak.ref",
            "dev.malus.Store.desktop",
        ),
        (
            "application/vnd.flatpak.repo",
            "dev.malus.Store.desktop",
        ),
        (
            "application/x-deb",
            "gnome-software-local-file-packagekit.desktop",
        ),
        (
            "application/x-app-package",
            "gnome-software-local-file-packagekit.desktop",
        ),
    ];

    let content = std::fs::read_to_string(&mime_path).unwrap_or_default();
    let mut default_apps: Vec<String> = Vec::new();
    let mut added_associations: Vec<String> = Vec::new();
    let mut other_sections: Vec<(String, Vec<String>)> = Vec::new();
    let mut current_section = "";

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            current_section = trimmed;
            if current_section != "[Default Applications]"
                && current_section != "[Added Associations]"
            {
                other_sections.push((current_section.to_string(), Vec::new()));
            }
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if current_section == "[Default Applications]" {
            default_apps.push(trimmed.to_string());
        } else if current_section == "[Added Associations]" {
            added_associations.push(trimmed.to_string());
        } else if let Some((_, list)) = other_sections.last_mut() {
            list.push(trimmed.to_string());
        }
    }

    for (mime, app) in default_package_associations {
        let prefix = format!("{}=", mime);
        if let Some(existing) = default_apps
            .iter_mut()
            .find(|entry| entry.starts_with(&prefix))
        {
            // Lo que apuntaba a la app de GNOME pasa a la propia.
            let replaced = match *app {
                "dev.malus.Branches.desktop" => "org.gnome.Nautilus.desktop",
                "dev.malus.Store.desktop" => "gnome-software-local-file-flatpak.desktop",
                _ => "",
            };
            if !replaced.is_empty() && existing.contains(replaced) {
                *existing = format!("{}={}", mime, app);
            }
        } else {
            default_apps.push(format!("{}={}", mime, app));
        }
        let added_entry = format!("{}={};", mime, app);
        if !added_associations
            .iter()
            .any(|entry| entry.starts_with(&prefix))
        {
            added_associations.push(added_entry);
        }
    }

    // Solo si no hay ya una elegida: aquí manda lo que haya puesto el usuario.
    for mime in PREVIEW_DEFAULTS {
        let prefix = format!("{mime}=");
        if !default_apps.iter().any(|entry| entry.starts_with(&prefix)) {
            default_apps.push(format!("{prefix}dev.malus.Preview.desktop"));
        }
    }

    let mut new_content = String::from("[Default Applications]\n");
    for entry in &default_apps {
        new_content.push_str(entry);
        new_content.push('\n');
    }
    new_content.push_str("\n[Added Associations]\n");
    for entry in &added_associations {
        new_content.push_str(entry);
        new_content.push('\n');
    }
    for (sec, list) in &other_sections {
        new_content.push('\n');
        new_content.push_str(sec);
        new_content.push('\n');
        for entry in list {
            new_content.push_str(entry);
            new_content.push('\n');
        }
    }

    let _ = std::fs::write(&mime_path, new_content);
}

pub fn load_cursor_config() -> (String, u32) {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(home).join(".config"));
    let settings_path = config_home.join("glib-2.0/settings/keyfile");
    let settings = std::fs::read_to_string(settings_path).unwrap_or_default();
    let (configured_theme, configured_size) = parse_cursor_config(&settings);
    let theme = configured_theme
        .filter(|value| {
            !value.is_empty()
                && value != "Adwaita"
                && value != "AdwaitaLegacy"
                && value != "default"
        })
        .or_else(|| {
            std::env::var("XCURSOR_THEME").ok().filter(|value| {
                !value.is_empty()
                    && value != "Adwaita"
                    && value != "AdwaitaLegacy"
                    && value != "default"
            })
        })
        .unwrap_or_else(|| "macOS".to_string());
    let size = configured_size
        .or_else(|| std::env::var("XCURSOR_SIZE").ok()?.parse::<u32>().ok())
        .unwrap_or(24)
        .clamp(1, 128);
    (theme, size)
}

fn parse_cursor_config(settings: &str) -> (Option<String>, Option<u32>) {
    let mut in_interface_section = false;
    let mut theme = None;
    let mut size = None;

    for line in settings.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            in_interface_section = line == "[org/gnome/desktop/interface]";
        } else if in_interface_section {
            if let Some(value) = line.strip_prefix("cursor-theme=") {
                theme = Some(value.trim().trim_matches('\'').to_string());
            } else if let Some(value) = line.strip_prefix("cursor-size=") {
                size = value.trim().parse::<u32>().ok();
            }
        }
    }
    (theme, size)
}

pub fn set_cursor_environment(command: &mut std::process::Command) {
    let (theme, size) = load_cursor_config();
    command
        .env("XCURSOR_THEME", theme)
        .env("XCURSOR_SIZE", size.to_string());
}

/// Aplica el entorno completamente aislado de Malus DE a cualquier subproceso o aplicación lanzada.
/// Garantiza que ninguna aplicación herede ni consulte dconf/GSettings del host GNOME.
pub fn apply_isolated_environment(command: &mut std::process::Command) {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let malus_config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&home).join(".config/malus-de"));
    set_cursor_environment(command);
    command.env("XDG_CONFIG_HOME", &malus_config_dir);
    command.env("GSETTINGS_BACKEND", "keyfile");
    command.env("XDG_CURRENT_DESKTOP", "Malus:GNOME");
    command.env("GDK_BACKEND", "wayland");
    command.env("WARP_ENABLE_WAYLAND", "1");
    let freetype_props = std::env::var("FREETYPE_PROPERTIES")
        .unwrap_or_else(|_| DEFAULT_FREETYPE_PROPERTIES.to_string());
    command.env("FREETYPE_PROPERTIES", freetype_props);
    command.env_remove("GTK_USE_PORTAL");
    if let Ok(wayland_disp) = std::env::var("WAYLAND_DISPLAY") {
        command.env("WAYLAND_DISPLAY", wayland_disp);
    }
    let x11_display = std::env::var("DISPLAY")
        .ok()
        .filter(|d| !d.trim().is_empty())
        .or_else(|| {
            std::env::var("XDG_RUNTIME_DIR").ok().and_then(|rt| {
                std::fs::read_to_string(PathBuf::from(rt).join("malus-xwayland-display"))
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
        });
    if let Some(display) = x11_display {
        command.env("DISPLAY", display);
    }
    if let Ok(xdg_rt) = std::env::var("XDG_RUNTIME_DIR") {
        command.env("XDG_RUNTIME_DIR", xdg_rt);
    }
}

#[cfg(not(test))]
struct DarkModeCacheState {
    config_dir: PathBuf,
    checked_at: Instant,
    keyfile_meta: (Option<SystemTime>, Option<u64>),
    gtk4_meta: (Option<SystemTime>, Option<u64>),
    is_dark: bool,
    invalidated: bool,
}

#[cfg(not(test))]
static DARK_MODE_CACHE: OnceLock<Mutex<Option<DarkModeCacheState>>> = OnceLock::new();

/// Invalida la caché en memoria del modo claro/oscuro de Malus DE.
pub fn invalidate_dark_mode_cache() {
    #[cfg(not(test))]
    {
        let lock = DARK_MODE_CACHE.get_or_init(|| Mutex::new(None));
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(state) = guard.as_mut() {
            state.invalidated = true;
        }
    }
}

fn read_dark_mode_from_disk(malus_config_dir: &Path) -> bool {
    // 1. Keyfile aislado de Malus DE
    let keyfile_path = malus_config_dir.join("glib-2.0/settings/keyfile");
    if let Ok(content) = std::fs::read_to_string(&keyfile_path) {
        if content.contains("color-scheme='prefer-dark'") {
            return true;
        } else if content.contains("color-scheme='prefer-light'") {
            return false;
        }
    }

    // 2. Settings.ini de GTK4 / GTK3 aislado de Malus DE
    let gtk4_ini = malus_config_dir.join("gtk-4.0/settings.ini");
    if let Ok(content) = std::fs::read_to_string(&gtk4_ini) {
        if content.contains("gtk-application-prefer-dark-theme=1") {
            return true;
        } else if content.contains("gtk-application-prefer-dark-theme=0") {
            return false;
        }
    }

    // Valor predeterminado en Malus DE: modo claro
    false
}

/// Consulta el modo oscuro actual exclusivamente desde la configuración aislada de Malus DE.
/// NUNCA consulta dconf ni GSettings del host GNOME para evitar contaminación mutua.
pub fn is_dark_mode_active() -> bool {
    let malus_config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home).join(".config/malus-de")
        });

    #[cfg(test)]
    {
        return read_dark_mode_from_disk(&malus_config_dir);
    }
    #[cfg(not(test))]
    {
        const CACHE_TTL: Duration = Duration::from_millis(150);
        let lock = DARK_MODE_CACHE.get_or_init(|| Mutex::new(None));
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if let Some(ref state) = *guard {
            if !state.invalidated
                && state.config_dir == malus_config_dir
                && state.checked_at.elapsed() < CACHE_TTL
            {
                return state.is_dark;
            }
        }

        let meta_of = |p: &Path| {
            std::fs::metadata(p)
                .ok()
                .map(|m| (m.modified().ok(), Some(m.len())))
                .unwrap_or((None, None))
        };
        let keyfile_meta = meta_of(&malus_config_dir.join("glib-2.0/settings/keyfile"));
        let gtk4_meta = meta_of(&malus_config_dir.join("gtk-4.0/settings.ini"));

        if let Some(ref mut state) = *guard {
            if !state.invalidated
                && state.config_dir == malus_config_dir
                && state.keyfile_meta == keyfile_meta
                && state.gtk4_meta == gtk4_meta
            {
                state.checked_at = Instant::now();
                return state.is_dark;
            }
        }

        let is_dark = read_dark_mode_from_disk(&malus_config_dir);
        *guard = Some(DarkModeCacheState {
            config_dir: malus_config_dir,
            checked_at: Instant::now(),
            keyfile_meta,
            gtk4_meta,
            is_dark,
            invalidated: false,
        });
        is_dark
    }
}

/// Sincroniza el modo claro/oscuro EXCLUSIVAMENTE dentro del entorno aislado de Malus DE
/// (~/.config/malus-de). NUNCA modifica dconf del host, ni GSettings global, ni ~/.config/gtk-*.0
/// del sistema anfitrión, garantizando independencia bidireccional absoluta frente a GNOME.
pub fn sync_system_appearance(to_dark: bool) {
    invalidate_dark_mode_cache();
    let target = if to_dark {
        "prefer-dark"
    } else {
        "prefer-light"
    };
    let color_scheme_val = format!("'{}'", target);
    let dark_val = if to_dark { "1" } else { "0" };
    let gtk_theme_target = "Adwaita";
    let icon_theme_target = if to_dark {
        DEFAULT_ICON_THEME_DARK
    } else {
        DEFAULT_ICON_THEME_LIGHT
    };
    let icon_theme_quoted = format!("'{}'", icon_theme_target);
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let malus_config_dir = std::path::PathBuf::from(&home).join(".config/malus-de");

    // 1. Mantener variables de entorno aisladas en el proceso actual
    std::env::set_var("XDG_CONFIG_HOME", &malus_config_dir);
    std::env::set_var("GSETTINGS_BACKEND", "keyfile");

    // 2. Actualizar keyfile en una sola escritura atómica (dispara GLib/portal en ~0.4 ms sin subprocesos)
    let keyfile_path = malus_config_dir.join("glib-2.0/settings/keyfile");
    let button_layout_quoted = format!("'{}'", active_window_decoration_layout());
    let _ = upsert_keyfile_entries(
        &keyfile_path,
        &[
            (
                "org/gnome/desktop/interface",
                &[
                    ("color-scheme", color_scheme_val.as_str()),
                    ("gtk-theme", "'Adwaita'"),
                    ("icon-theme", icon_theme_quoted.as_str()),
                ],
            ),
            (
                "org/gnome/desktop/wm/preferences",
                &[("button-layout", button_layout_quoted.as_str())],
            ),
        ],
    );

    // 3. Actualizar settings.ini de GTK3 y GTK4 en una sola pasada atómica por archivo
    for ini_path in [
        malus_config_dir.join("gtk-3.0/settings.ini"),
        malus_config_dir.join("gtk-4.0/settings.ini"),
    ] {
        let _ = update_gtk_ini_appearance(&ini_path, dark_val, gtk_theme_target, icon_theme_target);
    }

    // 4. Generar y escribir únicamente la hoja CSS activa (y gtk-dark.css solo si hace falta)
    let active_gtk3 = get_malus_gtk3_css(to_dark);
    let active_gtk4 = get_malus_gtk_css(to_dark);

    write_gtk3_css(&malus_config_dir.join("gtk-3.0"), &active_gtk3);
    let _ = write_file_atomic_if_changed(&malus_config_dir.join("gtk-4.0/gtk.css"), &active_gtk4);
    let gtk4_dark_path = malus_config_dir.join("gtk-4.0/gtk-dark.css");
    if to_dark {
        let _ = write_file_atomic_if_changed(&gtk4_dark_path, &active_gtk4);
    } else if !gtk4_dark_path.exists() {
        let _ = write_file_atomic_if_changed(&gtk4_dark_path, &get_malus_gtk_css(true));
    }
}

/// Configuración de una aplicación anclada en el Dock
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DockAppConfig {
    pub name: String,
    pub icon: String,
    pub command: String,
    #[serde(default)]
    pub matchers: Vec<String>,
    #[serde(default)]
    pub icon_appearance: DockIconAppearance,
}

impl DockAppConfig {
    /// El lanzador que abre la lista de aplicaciones de Canopy.
    pub fn canopy_apps() -> Self {
        Self {
            name: "Aplicaciones".to_string(),
            icon: "dev.malus.Apps".to_string(),
            command: "malus-de-canopy --apps".to_string(),
            matchers: vec!["dev.malus.Apps".to_string()],
            icon_appearance: DockIconAppearance::Auto,
        }
    }

    /// Abre Canopy, que no tiene ventana: nunca está «en ejecución».
    pub fn opens_canopy(&self) -> bool {
        self.command
            .split_whitespace()
            .next()
            .and_then(|exe| Path::new(exe).file_name())
            .is_some_and(|exe| exe == "malus-de-canopy")
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockIconAppearance {
    #[default]
    Auto,
    DockBackground,
    Native,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockFolderSortBy {
    Name,
    #[default]
    DateAdded,
    DateModified,
    DateCreated,
    Kind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockFolderDisplayAs {
    Folder,
    #[default]
    Stack,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockFolderViewAs {
    Fan,
    Grid,
    List,
    #[default]
    Automatic,
}

/// Configuración de una carpeta (Pila / Stack) anclada en la sección derecha del Dock.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DockFolderConfig {
    pub path: String,
    #[serde(default)]
    pub sort_by: DockFolderSortBy,
    #[serde(default)]
    pub display_as: DockFolderDisplayAs,
    #[serde(default)]
    pub view_as: DockFolderViewAs,
}

impl DockFolderConfig {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            sort_by: DockFolderSortBy::default(),
            display_as: DockFolderDisplayAs::default(),
            view_as: DockFolderViewAs::default(),
        }
    }

    pub fn display_name(&self) -> String {
        let p = Path::new(&self.path);
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| self.path.clone())
    }
}

impl DockAppConfig {
    fn is_malus_terminal_entry(&self) -> bool {
        self.command.to_lowercase().contains("malus-de-terminal")
            || self.icon.eq_ignore_ascii_case("dev.malus.terminal")
            || self.matchers.iter().any(|m| {
                m.eq_ignore_ascii_case("dev.malus.terminal")
                    || m.eq_ignore_ascii_case("malus-de-terminal")
            })
    }

    pub fn matches(&self, identifier: &str) -> bool {
        let id_lower = identifier.to_lowercase();
        let id_is_malus_terminal =
            id_lower == "dev.malus.terminal" || id_lower == "malus-de-terminal";
        if id_is_malus_terminal {
            return self.is_malus_terminal_entry();
        }
        if self.is_malus_terminal_entry() {
            return false;
        }
        if self.name.to_lowercase() == id_lower {
            return true;
        }
        for m in &self.matchers {
            if id_lower.contains(&m.to_lowercase()) {
                return true;
            }
        }
        false
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DockConfig {
    pub position: DockPosition,
    pub style: DockStyle,
    pub icon_size: u32,
    pub magnification_enabled: bool,
    pub magnification_max_size: u32,
    pub floating_gap: u32,
    pub corner_radius: u32,
    pub corner_radius_top: Option<u32>,
    pub corner_radius_bottom: Option<u32>,
    pub background_opacity: f32,
    pub blur_strength: u32,
    pub blur_enabled: bool,
    pub refraction_enabled: bool,
    pub refraction_intensity: f32,
    pub genie_effect: bool,
    pub indicator_style: DockIndicatorStyle,
    pub app_switcher_style: AppSwitcherStyle,
    pub auto_hide: bool,
    pub animate_opening: bool,
    pub show_indicators: bool,
    pub show_recent_apps: bool,
    pub minimize_to_app_icon: bool,
    pub titlebar_double_click_action: u8,
    /// Mostrar también un Dock en cada pantalla secundaria (con las mismas apps; las ventanas
    /// minimizadas van al Dock de su pantalla).
    #[serde(default)]
    pub show_on_secondary_displays: bool,
    pub apps: Vec<DockAppConfig>,
    #[serde(default)]
    pub folders: Vec<DockFolderConfig>,
    /// Ocultación, ampliación y posición propias del Dock de cada pantalla secundaria, por
    /// identidad de pantalla (ver [`menubar_display_key`]). El Dock principal usa los campos
    /// generales; uno secundario sin entrada propia los hereda.
    #[serde(default)]
    pub displays: std::collections::BTreeMap<String, DockDisplayLayout>,
}

/// Ajustes propios del Dock de una pantalla secundaria.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockDisplayLayout {
    pub auto_hide: bool,
    pub magnification_enabled: bool,
    pub position: DockPosition,
}

/// Pantalla del Dock de este proceso (`None` = Dock principal): con ella, `DockConfig` carga y
/// guarda la ocultación, la ampliación y la posición de ese Dock.
static DOCK_VIEW_DISPLAY: OnceLock<String> = OnceLock::new();

/// Indica que este proceso es el Dock de la pantalla secundaria `key`.
pub fn set_dock_view_display(key: String) {
    // Sus ajustes pasan a ser propios desde el primer momento (partiendo de los del principal),
    // para que cambiar los del principal no lo arrastre.
    let raw = DockConfig::load_raw_or_create_default();
    if !raw.displays.contains_key(&key) {
        let _ = DockConfig::save_display_layout(&key, raw.layout_for_display(&key));
    }
    let _ = DOCK_VIEW_DISPLAY.set(key);
}

/// Estilo visual del selector de aplicaciones (`Alt+Tab` / `Super+Tab`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppSwitcherStyle {
    /// Tarjetas vivas en cascada 3D sobre el escritorio desenfocado (predeterminado).
    #[default]
    Deck,
    /// Barra de iconos como la de macOS Tahoe. La dibuja el compositor.
    Classic,
    /// Ventanas vivas a tamaño real, en fila y sin taparse.
    Row,
}

const DOCK_BOUNCE_HEADROOM: u32 = 28;
/// Lo más que se amplían los iconos desde Ajustes.
pub const DOCK_MAX_MAGNIFICATION: u32 = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockPosition {
    Bottom,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockStyle {
    Floating,
    Panel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockIndicatorStyle {
    Dot,
    Dash,
    Glow,
}

fn default_dock_downloads_folder() -> Option<DockFolderConfig> {
    let make_folder = |p: PathBuf| DockFolderConfig {
        path: p.to_string_lossy().into_owned(),
        sort_by: DockFolderSortBy::DateAdded,
        display_as: DockFolderDisplayAs::Stack,
        view_as: DockFolderViewAs::Grid,
    };
    let home = std::env::var("HOME").ok().map(PathBuf::from)?;
    let user_dirs = home.join(".config/user-dirs.dirs");
    if let Ok(content) = std::fs::read_to_string(user_dirs) {
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("XDG_DOWNLOAD_DIR") {
                if let Some(val) = rest.trim().strip_prefix('=') {
                    let unquoted = val.trim().trim_matches('"');
                    let expanded = unquoted.replace("$HOME", &home.to_string_lossy());
                    let p = PathBuf::from(expanded);
                    if p.is_dir() {
                        return Some(make_folder(p));
                    }
                }
            }
        }
    }
    for name in ["Descargas", "Downloads"] {
        let p = home.join(name);
        if p.is_dir() {
            return Some(make_folder(p));
        }
    }
    None
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            position: DockPosition::Bottom,
            style: DockStyle::Floating,
            icon_size: 54,
            magnification_enabled: true,
            magnification_max_size: 78,
            floating_gap: 4,
            corner_radius: 48,
            corner_radius_top: Some(48),
            corner_radius_bottom: Some(48),
            background_opacity: DEFAULT_DOCK_BACKGROUND_OPACITY,
            blur_strength: 24,
            blur_enabled: false,
            refraction_enabled: true,
            refraction_intensity: DEFAULT_DOCK_REFRACTION_INTENSITY,
            genie_effect: true,
            indicator_style: DockIndicatorStyle::Dot,
            app_switcher_style: AppSwitcherStyle::Deck,
            auto_hide: false,
            animate_opening: true,
            show_indicators: true,
            show_recent_apps: false,
            minimize_to_app_icon: false,
            titlebar_double_click_action: 0,
            show_on_secondary_displays: false,
            displays: std::collections::BTreeMap::new(),
            apps: vec![
                DockAppConfig {
                    name: "Branches".to_string(),
                    icon: "dev.malus.Branches".to_string(),
                    command: "malus-de-branches".to_string(),
                    matchers: vec![
                        "dev.malus.Branches".into(),
                        "malus-de-branches".into(),
                        "branches".into(),
                    ],
                    icon_appearance: DockIconAppearance::Auto,
                },
                DockAppConfig::canopy_apps(),
                DockAppConfig {
                    name: "Terminal".to_string(),
                    icon: "dev.malus.Terminal".to_string(),
                    command: "malus-de-terminal".to_string(),
                    matchers: vec![
                        "dev.malus.Terminal".into(),
                        "dev.malus.terminal".into(),
                        "malus-de-terminal".into(),
                        "terminal".into(),
                    ],
                    icon_appearance: DockIconAppearance::Auto,
                },
                DockAppConfig {
                    name: "Ajustes del Sistema".to_string(),
                    icon: "dev.malus.Settings".to_string(),
                    command: "malus-de-settings".to_string(),
                    matchers: vec![
                        "dev.malus.Settings".into(),
                        "dev.malus.settings".into(),
                        "malus-de-settings".into(),
                        "ajustes del sistema".into(),
                        "ajustes".into(),
                        "settings".into(),
                    ],
                    icon_appearance: DockIconAppearance::Auto,
                },
            ],
            folders: default_dock_downloads_folder().into_iter().collect(),
        }
    }
}

/// Exponente superelíptico continuo del Dock (n=3.7: squircle ligeramente más suave que 4.2 sin invadir los iconos laterales).
pub const DOCK_SQUIRCLE_EXPONENT: f32 = 3.7;

/// Opacidad de fondo predeterminada del Dock (independiente de la transparencia global Liquid Glass).
pub const DEFAULT_DOCK_BACKGROUND_OPACITY: f32 = 0.0;

/// Intensidad óptica predeterminada del lente de refracción Liquid Glass del Dock (`0.10..=1.50`).
pub const DEFAULT_DOCK_REFRACTION_INTENSITY: f32 = 0.65;

impl DockConfig {
    /// Grosor de la barra del Dock: los iconos y el margen de sus lados.
    pub fn bar_size(&self) -> i32 {
        let edge = (f64::from(self.icon_size) * 0.308).round().clamp(10.0, 32.0) as i32;
        self.icon_size as i32 + edge * 2
    }

    /// Lo que le quita a la pantalla por su lado: nada si se oculta solo.
    pub fn reserved(&self) -> i32 {
        if self.auto_hide { 0 } else { self.bar_size() + self.floating_gap as i32 }
    }

    /// Opacidad del color de fondo del Dock acotada al rango válido (`0.0` = totalmente transparente, `0.95` = casi sólido).
    pub fn clamped_background_opacity(&self) -> f32 {
        self.background_opacity.clamp(0.0, 0.95)
    }

    /// Indica si el desenfoque clásico del Dock está efectivamente activo (excluyente con `refraction_enabled`).
    pub fn effective_blur_enabled(&self) -> bool {
        self.blur_enabled && !self.refraction_enabled
    }

    /// Indica si la capa de refracción Liquid Glass del Dock está activa (excluyente con el blur clásico).
    pub fn effective_refraction_enabled(&self) -> bool {
        self.refraction_enabled
    }

    /// Intensidad calibrada del lente de refracción del Dock (`0.10` = sutil, `0.65` = equilibrado, `1.50` = fuerte).
    pub fn clamped_refraction_intensity(&self) -> f32 {
        self.refraction_intensity.clamp(0.10, 1.50)
    }
    /// Alto reservado sobre el Dock para la ampliación y el rebote de los iconos. No depende de la
    /// ampliación elegida: si cambiara con ella, la superficie se redimensionaría a cada paso del
    /// rango y el Dock daría saltos hasta llegar el siguiente fotograma.
    pub fn headroom_height(&self) -> u32 {
        self.magnification_max_size
            .saturating_sub(self.icon_size)
            .max(DOCK_MAX_MAGNIFICATION)
            .saturating_add(DOCK_BOUNCE_HEADROOM)
    }

    /// Radio squircle automático proporcional al tamaño de icono (macOS Tahoe).
    pub fn auto_dock_corner_radius(&self) -> f32 {
        (36.0 * (self.icon_size as f32 + 16.0) / 64.0).clamp(24.0, 62.0)
    }

    /// Radios squircle efectivos `(superior, inferior)` del contenedor del Dock en píxeles lógicos.
    /// Si `corner_radius_top` o `corner_radius_bottom` no están definidos, usan el valor proporcional
    /// automático (`auto_dock_corner_radius`).
    pub fn dock_corner_radii(&self) -> (f32, f32) {
        let auto = self.auto_dock_corner_radius();
        let top = self
            .corner_radius_top
            .map(|r| (r as f32).clamp(0.0, 62.0))
            .unwrap_or(auto);
        let bottom = self
            .corner_radius_bottom
            .map(|r| (r as f32).clamp(0.0, 62.0))
            .unwrap_or(auto);
        (top, bottom)
    }

    /// Radio squircle exterior del contenedor del Dock (máximo entre superior e inferior).
    pub fn dock_corner_radius(&self) -> f32 {
        let (top, bottom) = self.dock_corner_radii();
        top.max(bottom)
    }

    /// Determina la ruta canónica del archivo `dock.toml`
    pub fn config_path() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let p1 = PathBuf::from(&xdg).join("dock.toml");
            let p2 = PathBuf::from(&xdg).join("malus-de").join("dock.toml");
            if p1.exists() {
                return p1;
            }
            if p2.exists() {
                return p2;
            }
            if PathBuf::from(&xdg).ends_with("malus-de") {
                return p1;
            } else {
                return p2;
            }
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home)
            .join(".config")
            .join("malus-de")
            .join("dock.toml")
    }

    /// Ajustes propios del Dock de la pantalla `key` (o los generales si no tiene).
    pub fn layout_for_display(&self, key: &str) -> DockDisplayLayout {
        self.displays.get(key).copied().unwrap_or(DockDisplayLayout {
            auto_hide: self.auto_hide,
            magnification_enabled: self.magnification_enabled,
            position: self.position,
        })
    }

    /// La configuración vista desde el Dock de la pantalla `key` (`None` = principal).
    pub fn for_display(&self, key: Option<&str>) -> Self {
        let mut cfg = self.clone();
        if let Some(k) = key {
            let layout = self.layout_for_display(k);
            cfg.auto_hide = layout.auto_hide;
            cfg.magnification_enabled = layout.magnification_enabled;
            cfg.position = layout.position;
        }
        cfg
    }

    /// Carga la configuración desde `dock.toml`, o crea el archivo con la configuración
    /// predeterminada si no existe. En el Dock de una pantalla secundaria, con sus propios
    /// ajustes de ocultación, ampliación y posición.
    pub fn load_or_create_default() -> Self {
        let raw = Self::load_raw_or_create_default();
        match DOCK_VIEW_DISPLAY.get() {
            Some(key) => raw.for_display(Some(key)),
            None => raw,
        }
    }

    fn load_raw_or_create_default() -> Self {
        let path = Self::config_path();
        if path.exists() {
            if let Ok(content) = std::fs::read_to_string(&path) {
                if let Ok(cfg) = toml::from_str::<DockConfig>(&content) {
                    return cfg;
                }
            }
        }
        let default_cfg = Self::default();
        let _ = default_cfg.write_to_disk();
        default_cfg
    }

    /// Guarda la configuración en `dock.toml`. En el Dock de una pantalla secundaria, su
    /// ocultación, ampliación y posición van a su entrada de `displays` y los generales (los
    /// del Dock principal) no cambian.
    pub fn save(&self) -> std::io::Result<()> {
        let raw = Self::load_raw_or_create_default();
        let Some(key) = DOCK_VIEW_DISPLAY.get() else {
            // Dock principal o Ajustes: los Docks secundarios guardan los suyos, que pueden ser
            // más recientes que los que este proceso tiene en memoria.
            let mut out = self.clone();
            out.displays = raw.displays;
            return out.write_to_disk();
        };
        let mut out = self.clone();
        out.displays = raw.displays.clone();
        out.displays.insert(
            key.clone(),
            DockDisplayLayout {
                auto_hide: self.auto_hide,
                magnification_enabled: self.magnification_enabled,
                position: self.position,
            },
        );
        out.auto_hide = raw.auto_hide;
        out.magnification_enabled = raw.magnification_enabled;
        out.position = raw.position;
        out.write_to_disk()
    }

    /// Guarda solo los ajustes propios del Dock de la pantalla secundaria `key` (desde Ajustes).
    pub fn save_display_layout(key: &str, layout: DockDisplayLayout) -> std::io::Result<()> {
        let mut raw = Self::load_raw_or_create_default();
        raw.displays.insert(key.to_string(), layout);
        raw.write_to_disk()
    }

    fn write_to_disk(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
            let _ = sync_titlebar_double_click_action(parent, self.titlebar_double_click_action);
        }
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración del Dock de Malus DE\n# Personalización de tamaño de iconos, magnificación, gap flotante y aplicaciones ancladas.\n# icon_appearance por aplicación: auto, dock_background o native.\n\n";
        std::fs::write(path, format!("{}{}", header, toml_str))
    }

    /// Ancla una aplicación al final del dock si no está ya presente
    pub fn pin_app(&mut self, app: DockAppConfig) -> bool {
        self.pin_app_at(app, None)
    }

    /// Ancla una aplicación en una posición específica del dock (o la reubica si ya estaba anclada)
    pub fn pin_app_at(&mut self, app: DockAppConfig, index: Option<usize>) -> bool {
        if let Some(existing_idx) = self.apps.iter().position(|a| {
            if !a.command.is_empty() && !app.command.is_empty() {
                a.command == app.command
            } else {
                a.name.eq_ignore_ascii_case(&app.name)
            }
        }) {
            if let Some(target) = index {
                let clamped = target.min(self.apps.len().saturating_sub(1));
                return self.move_app(existing_idx, clamped);
            }
            return false;
        }
        match index {
            Some(target) => {
                let insert_idx = target.min(self.apps.len());
                self.apps.insert(insert_idx, app);
            }
            None => {
                self.apps.push(app);
            }
        }
        true
    }

    /// Desancla una aplicación del dock por su nombre
    pub fn unpin_app(&mut self, name: &str) -> bool {
        let prev_len = self.apps.len();
        self.apps.retain(|a| !a.name.eq_ignore_ascii_case(name));
        self.apps.len() < prev_len
    }

    /// Desancla una aplicación específica distinguiendo por comando cuando comparten nombre
    pub fn unpin_app_entry(&mut self, name: &str, command: &str) -> bool {
        let prev_len = self.apps.len();
        if !command.is_empty() {
            self.apps
                .retain(|a| !(a.name.eq_ignore_ascii_case(name) && a.command == command));
        }
        if self.apps.len() == prev_len {
            self.apps.retain(|a| !a.name.eq_ignore_ascii_case(name));
        }
        self.apps.len() < prev_len
    }

    /// Mueve una aplicación de posición (reordenar)
    pub fn move_app(&mut self, from_idx: usize, to_idx: usize) -> bool {
        if from_idx < self.apps.len() && to_idx < self.apps.len() && from_idx != to_idx {
            let item = self.apps.remove(from_idx);
            self.apps.insert(to_idx, item);
            true
        } else {
            false
        }
    }

    /// Ancla una carpeta en la sección derecha del Dock (o la reubica si ya estaba anclada).
    pub fn pin_folder_at(&mut self, path: &Path, index: Option<usize>) -> bool {
        let normalized = path
            .to_string_lossy()
            .trim_end_matches('/')
            .to_string();
        let canonical = if normalized.is_empty() {
            "/".to_string()
        } else {
            normalized
        };
        if let Some(existing_idx) = self.folders.iter().position(|f| {
            let f_norm = f.path.trim_end_matches('/');
            let f_key = if f_norm.is_empty() { "/" } else { f_norm };
            f_key == canonical
        }) {
            if let Some(target) = index {
                let clamped = target.min(self.folders.len().saturating_sub(1));
                return self.move_folder(existing_idx, clamped);
            }
            return false;
        }
        let folder_cfg = DockFolderConfig::new(canonical);
        match index {
            Some(target) => {
                let insert_idx = target.min(self.folders.len());
                self.folders.insert(insert_idx, folder_cfg);
            }
            None => self.folders.push(folder_cfg),
        }
        true
    }

    /// Elimina una carpeta anclada del Dock por su ruta (o por nombre visible si coincide).
    pub fn unpin_folder(&mut self, path_or_name: &str) -> bool {
        let prev_len = self.folders.len();
        let needle = path_or_name.trim_end_matches('/');
        self.folders.retain(|f| {
            let f_norm = f.path.trim_end_matches('/');
            f_norm != needle && !f.display_name().eq_ignore_ascii_case(path_or_name)
        });
        self.folders.len() < prev_len
    }

    /// Reordena una carpeta anclada dentro de la sección de carpetas del Dock.
    pub fn move_folder(&mut self, from_idx: usize, to_idx: usize) -> bool {
        if from_idx < self.folders.len() && to_idx < self.folders.len() && from_idx != to_idx {
            let item = self.folders.remove(from_idx);
            self.folders.insert(to_idx, item);
            true
        } else {
            false
        }
    }

    /// Actualiza las opciones de orden/visualización de una carpeta anclada.
    pub fn update_folder(
        &mut self,
        path: &str,
        mutate: impl FnOnce(&mut DockFolderConfig),
    ) -> bool {
        let needle = path.trim_end_matches('/');
        if let Some(folder) = self
            .folders
            .iter_mut()
            .find(|f| f.path.trim_end_matches('/') == needle)
        {
            mutate(folder);
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopBarConfig {
    pub height: u32,
    pub global_menu: bool,
    pub clock_show_seconds: bool,
}

impl Default for TopBarConfig {
    fn default() -> Self {
        Self {
            height: 28,
            global_menu: true,
            clock_show_seconds: false,
        }
    }
}

/// Configuración persistente de la Barra de menús y Centro de control (~/.config/malus-de/menubar.toml).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MenuBarConfig {
    /// 0 = Sólo en pantalla completa, 1 = Siempre, 2 = En escritorio solamente, 3 = Nunca
    pub auto_hide_mode: u8,
    /// Mostrar fondo tintado traslúcido en la barra de menús superior
    pub show_background: bool,
    /// Cantidad máxima de documentos, apps y servidores recientes (0..=50)
    pub recent_items_count: u32,
    /// Mostrar sugerencias en la galería de controles
    pub show_gallery_suggestions: bool,

    // Opciones de reloj
    /// 0 = Al haber espacio, 1 = Siempre, 2 = Nunca
    pub clock_show_date: u8,
    pub clock_show_day_of_week: bool,
    pub clock_24h: bool,
    pub clock_show_am_pm: bool,
    pub clock_show_seconds: bool,
    pub clock_flash_separators: bool,
    /// Reloj de agujas en vez de cifras.
    #[serde(default)]
    pub clock_analog: bool,
    /// Decir la hora en voz alta.
    #[serde(default)]
    pub clock_announce: bool,
    /// 0 = cada hora, 1 = cada media hora, 2 = cada cuarto de hora.
    #[serde(default)]
    pub clock_announce_interval: u8,
    /// Voz que la dice; vacía, la del sistema.
    #[serde(default)]
    pub clock_voice: String,
    /// Velocidad y volumen de la voz, de −100 a 100.
    #[serde(default)]
    pub clock_voice_rate: i32,
    #[serde(default)]
    pub clock_voice_volume: i32,

    // Opciones de batería
    pub battery_show_percentage: bool,
    /// Modo de energía en el menú de la batería: 0 = siempre, 1 = solo si no es el equilibrado.
    #[serde(default)]
    pub battery_energy_mode: u8,

    // Visibilidad y modo de cada control en la barra de menús (no cambian el Centro de Control)
    pub canopy: bool,
    pub wifi: bool,
    pub bluetooth: bool,
    pub battery: bool,
    pub airdrop: bool,
    pub focus: bool,
    /// 0 = Mostrar siempre, 1 = Mostrar cuando se haya activado
    pub focus_mode: u8,
    pub screen_mirroring: bool,
    pub screen_mirroring_mode: u8,
    pub display: bool,
    pub display_mode: u8,
    pub sound: bool,
    pub sound_mode: u8,
    pub now_playing: bool,
    pub now_playing_mode: u8,
    pub fast_user_switching: bool,
    /// 0 = Nombre completo, 1 = Nombre de la cuenta, 2 = Ícono
    pub fast_user_switching_mode: u8,
    pub input_source: bool,
    pub time_machine: bool,
    pub keyboard_brightness: bool,
    pub timer: bool,
    pub timer_mode: u8,
    pub weather: bool,
    pub power_profile: bool,
    pub window_tiling: bool,
    /// Botón del Organizador visual.
    #[serde(default)]
    pub stage_manager: bool,
    #[serde(default)]
    pub dark_mode: bool,
    #[serde(default)]
    pub desktop_finder: bool,
    /// Icono del historial del portapapeles en la barra de menús.
    #[serde(default)]
    pub clipboard: bool,
    /// Mostrar también una barra de menús (sin menú global) en las pantallas secundarias.
    #[serde(default)]
    pub show_on_secondary_displays: bool,
    /// Controles puestos en la barra que no tienen su propio interruptor arriba, en su orden.
    #[serde(default)]
    pub pinned_controls: Vec<ControlWidgetKind>,
    /// Ajustes propios de la barra de cada pantalla secundaria, por identidad de pantalla
    /// (ver [`menubar_display_key`]). La barra principal usa los campos de arriba.
    /// Debe ir al final: TOML exige los valores simples antes que las tablas.
    #[serde(default)]
    pub secondary_bars: std::collections::BTreeMap<String, SecondaryMenuBarConfig>,
}

/// Ajustes de la barra de menús de una pantalla secundaria.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecondaryMenuBarConfig {
    /// Nombre legible de la pantalla (para Ajustes cuando no está conectada).
    pub name: String,
    /// Mismo significado que [`MenuBarConfig::auto_hide_mode`].
    pub auto_hide_mode: u8,
    pub show_background: bool,
}

impl Default for SecondaryMenuBarConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            auto_hide_mode: 0,
            show_background: false,
        }
    }
}

/// Identidad estable de una pantalla para recordar los ajustes de su barra de menús:
/// fabricante y modelo (sobrevive a cambiar de puerto); si no se conocen, el conector.
pub fn menubar_display_key(manufacturer: Option<&str>, model: Option<&str>, connector: Option<&str>) -> String {
    let clean = |v: Option<&str>| v.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    match (clean(manufacturer), clean(model)) {
        (Some(a), Some(b)) => format!("{a} {b}"),
        (None, Some(b)) => b,
        (Some(a), None) => match clean(connector) {
            Some(c) => format!("{a} {c}"),
            None => a,
        },
        (None, None) => clean(connector).unwrap_or_else(|| "pantalla".to_string()),
    }
}

impl MenuBarConfig {
    /// Ajustes de la barra de la pantalla secundaria `key` (por defecto, los de la principal).
    pub fn secondary_bar(&self, key: &str) -> SecondaryMenuBarConfig {
        self.secondary_bars.get(key).cloned().unwrap_or_else(|| SecondaryMenuBarConfig {
            name: String::new(),
            auto_hide_mode: self.auto_hide_mode,
            show_background: self.show_background,
        })
    }

    /// Modo de ocultación de la barra `key` (`None` = la principal).
    pub fn auto_hide_for(&self, key: Option<&str>) -> u8 {
        match key {
            None => self.auto_hide_mode,
            Some(k) => self.secondary_bar(k).auto_hide_mode,
        }
    }

    /// Cambia el modo de ocultación de la barra `key` (`None` = la principal).
    pub fn set_auto_hide_for(&mut self, key: Option<&str>, mode: u8, name: &str) {
        match key {
            None => self.auto_hide_mode = mode,
            Some(k) => {
                let mut bar = self.secondary_bar(k);
                bar.auto_hide_mode = mode;
                if !name.is_empty() {
                    bar.name = name.to_string();
                }
                self.secondary_bars.insert(k.to_string(), bar);
            }
        }
    }
}

impl Default for MenuBarConfig {
    fn default() -> Self {
        Self {
            auto_hide_mode: 0,
            show_background: false,
            recent_items_count: 10,
            show_gallery_suggestions: true,
            clock_show_date: 1,
            clock_show_day_of_week: true,
            clock_24h: true,
            clock_show_am_pm: false,
            clock_show_seconds: false,
            clock_flash_separators: false,
            clock_analog: false,
            clock_announce: false,
            clock_announce_interval: 0,
            clock_voice: String::new(),
            clock_voice_rate: 0,
            clock_voice_volume: 0,
            battery_show_percentage: true,
            battery_energy_mode: 0,
            canopy: false,
            wifi: false,
            bluetooth: false,
            battery: false,
            airdrop: false,
            focus: false,
            focus_mode: 1,
            screen_mirroring: false,
            screen_mirroring_mode: 1,
            display: false,
            display_mode: 1,
            sound: false,
            sound_mode: 1,
            now_playing: false,
            now_playing_mode: 1,
            fast_user_switching: false,
            fast_user_switching_mode: 2,
            input_source: false,
            time_machine: false,
            keyboard_brightness: false,
            timer: false,
            timer_mode: 1,
            weather: false,
            power_profile: false,
            window_tiling: false,
            stage_manager: false,
            dark_mode: false,
            desktop_finder: false,
            clipboard: false,
            show_on_secondary_displays: false,
            pinned_controls: Vec::new(),
            secondary_bars: std::collections::BTreeMap::new(),
        }
    }
}

impl MenuBarConfig {
    /// Si al llegar a ese minuto toca decir la hora.
    pub fn announces_at(&self, minute: u32) -> bool {
        let every = match self.clock_announce_interval {
            1 => 30,
            2 => 15,
            _ => 60,
        };
        self.clock_announce && minute % every == 0
    }

    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/menubar.toml")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::config_path())
            .ok()
            .and_then(|content| toml::from_str::<MenuBarConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración de Barra de menús y Centro de control de Malus DE\n\n";
        std::fs::write(path, format!("{header}{toml_str}"))
    }

    /// Genera la cadena de formato `strftime` para el reloj de la barra superior.
    pub fn clock_strftime_format(&self, blink_sep_visible: bool) -> String {
        let mut date_parts = Vec::new();
        if self.clock_show_day_of_week {
            date_parts.push("%a");
        }
        if self.clock_show_date != 2 {
            date_parts.push("%-d %b");
        }
        let sep = if self.clock_flash_separators && !blink_sep_visible {
            " "
        } else {
            ":"
        };
        let mut time_part = if self.clock_24h {
            format!("%H{sep}%M")
        } else {
            format!("%-I{sep}%M")
        };
        if self.clock_show_seconds {
            time_part.push_str(&format!("{sep}%S"));
        }
        if !self.clock_24h && self.clock_show_am_pm {
            time_part.push_str(" %p");
        }
        if date_parts.is_empty() {
            time_part
        } else {
            format!("{}  {time_part}", date_parts.join(" "))
        }
    }

    pub fn is_widget_in_tray(&self, kind: ControlWidgetKind) -> bool {
        match kind {
            ControlWidgetKind::Wifi => self.wifi,
            ControlWidgetKind::Bluetooth => self.bluetooth,
            ControlWidgetKind::AirDrop => self.airdrop,
            ControlWidgetKind::NowPlaying => self.now_playing && self.now_playing_mode == 0,
            ControlWidgetKind::StageManager => self.stage_manager,
            ControlWidgetKind::ScreenMirroring => {
                self.screen_mirroring && self.screen_mirroring_mode == 0
            }
            ControlWidgetKind::DarkMode => self.dark_mode,
            ControlWidgetKind::DesktopFinder => self.desktop_finder,
            ControlWidgetKind::Clipboard => self.clipboard,
            ControlWidgetKind::Focus => self.focus && self.focus_mode == 0,
            ControlWidgetKind::Display => self.display && self.display_mode == 0,
            ControlWidgetKind::Sound => self.sound,
            ControlWidgetKind::Battery => self.battery,
            ControlWidgetKind::FastUserSwitching => self.fast_user_switching,
            ControlWidgetKind::KeyboardBrightness => self.keyboard_brightness,
            ControlWidgetKind::PowerProfile => self.power_profile,
            ControlWidgetKind::Timer => self.timer && self.timer_mode == 0,
            _ => self.pinned_controls.contains(&kind),
        }
    }

    pub fn set_widget_in_tray(&mut self, kind: ControlWidgetKind, visible: bool) {
        match kind {
            ControlWidgetKind::Wifi => self.wifi = visible,
            ControlWidgetKind::Bluetooth => self.bluetooth = visible,
            ControlWidgetKind::AirDrop => self.airdrop = visible,
            ControlWidgetKind::NowPlaying => {
                self.now_playing = visible;
                if visible {
                    self.now_playing_mode = 0;
                }
            }
            ControlWidgetKind::StageManager => self.stage_manager = visible,
            ControlWidgetKind::ScreenMirroring => {
                self.screen_mirroring = visible;
                if visible {
                    self.screen_mirroring_mode = 0;
                }
            }
            ControlWidgetKind::DarkMode => self.dark_mode = visible,
            ControlWidgetKind::DesktopFinder => self.desktop_finder = visible,
            ControlWidgetKind::Clipboard => self.clipboard = visible,
            ControlWidgetKind::Focus => {
                self.focus = visible;
                if visible {
                    self.focus_mode = 0;
                }
            }
            ControlWidgetKind::Display => {
                self.display = visible;
                if visible {
                    self.display_mode = 0;
                }
            }
            ControlWidgetKind::Sound => {
                self.sound = visible;
                if visible {
                    self.sound_mode = 0;
                }
            }
            ControlWidgetKind::Battery => self.battery = visible,
            ControlWidgetKind::FastUserSwitching => self.fast_user_switching = visible,
            ControlWidgetKind::KeyboardBrightness => self.keyboard_brightness = visible,
            ControlWidgetKind::PowerProfile => self.power_profile = visible,
            ControlWidgetKind::Timer => {
                self.timer = visible;
                if visible {
                    self.timer_mode = 0;
                }
            }
            _ => {
                self.pinned_controls.retain(|k| *k != kind);
                if visible {
                    self.pinned_controls.push(kind);
                }
            }
        }
    }
}

pub use crate::controls::{ControlCategory, ControlWidgetKind, SUGGESTED_CONTROLS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlWidgetEntry {
    pub kind: ControlWidgetKind,
    pub col: u8,
    pub row: u8,
    pub col_span: u8,
    pub row_span: u8,
}

impl ControlWidgetEntry {
    pub fn overlaps(&self, other: &Self) -> bool {
        self.col < other.col + other.col_span
            && self.col + self.col_span > other.col
            && self.row < other.row + other.row_span
            && self.row + self.row_span > other.row
    }
}

/// Opacidad de fondo predeterminada de los widgets del Centro de Control (independiente del deslizador global).
pub const DEFAULT_CONTROL_CENTER_BACKGROUND_OPACITY: f32 = 0.0;

/// Fuerza de la lente de las tarjetas del Centro de Control y de los globos de volumen y brillo cuando
/// no las dibuja `cc_glass`.
pub const CONTROL_CENTER_LENS: f32 = 0.65;

/// Disposición persistente de la cuadrícula de 4 columnas y apariencia Liquid Glass del Centro de Control (`~/.config/malus-de/control-center.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlCenterConfig {
    pub background_opacity: f32,
    /// Lanzador (`.desktop`) que abre el control «Abrir app».
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_app: Option<PathBuf>,
    pub widgets: Vec<ControlWidgetEntry>,
}

impl Default for ControlCenterConfig {
    fn default() -> Self {
        Self {
            background_opacity: DEFAULT_CONTROL_CENTER_BACKGROUND_OPACITY,
            open_app: None,
            widgets: vec![
                ControlWidgetEntry {
                    kind: ControlWidgetKind::Wifi,
                    col: 0,
                    row: 0,
                    col_span: 2,
                    row_span: 1,
                },
                ControlWidgetEntry {
                    kind: ControlWidgetKind::NowPlaying,
                    col: 2,
                    row: 0,
                    col_span: 2,
                    row_span: 2,
                },
                ControlWidgetEntry {
                    kind: ControlWidgetKind::Bluetooth,
                    col: 0,
                    row: 1,
                    col_span: 2,
                    row_span: 1,
                },
                ControlWidgetEntry {
                    kind: ControlWidgetKind::AirDrop,
                    col: 0,
                    row: 2,
                    col_span: 2,
                    row_span: 1,
                },
                ControlWidgetEntry {
                    kind: ControlWidgetKind::Clipboard,
                    col: 2,
                    row: 2,
                    col_span: 2,
                    row_span: 1,
                },
                ControlWidgetEntry {
                    kind: ControlWidgetKind::DarkMode,
                    col: 0,
                    row: 3,
                    col_span: 1,
                    row_span: 1,
                },
                ControlWidgetEntry {
                    kind: ControlWidgetKind::ScreenMirroring,
                    col: 1,
                    row: 3,
                    col_span: 1,
                    row_span: 1,
                },
                ControlWidgetEntry {
                    kind: ControlWidgetKind::Focus,
                    col: 2,
                    row: 3,
                    col_span: 2,
                    row_span: 1,
                },
                ControlWidgetEntry {
                    kind: ControlWidgetKind::Display,
                    col: 0,
                    row: 4,
                    col_span: 4,
                    row_span: 1,
                },
                ControlWidgetEntry {
                    kind: ControlWidgetKind::Sound,
                    col: 0,
                    row: 5,
                    col_span: 4,
                    row_span: 1,
                },
            ],
        }
    }
}

impl ControlCenterConfig {
    pub const GRID_COLS: u8 = 4;

    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/control-center.toml")
    }

    pub fn load() -> Self {
        let parsed = std::fs::read_to_string(Self::config_path())
            .ok()
            .and_then(|c| toml::from_str::<ControlCenterConfig>(&c).ok());
        match parsed {
            Some(mut cfg) => {
                if cfg.widgets.is_empty() {
                    cfg.widgets = Self::default().widgets;
                }
                cfg
            }
            None => Self::default(),
        }
    }

    /// Opacidad del color de fondo de los widgets del Centro de Control acotada al rango válido (`0.0` = totalmente transparente, `0.95` = casi sólido).
    pub fn clamped_background_opacity(&self) -> f32 {
        self.background_opacity.clamp(0.0, 0.95)
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Disposición de controles del Centro de Control de Malus DE\n\n";
        std::fs::write(path, format!("{header}{toml_str}"))
    }

    pub fn contains(&self, kind: ControlWidgetKind) -> bool {
        self.widgets.iter().any(|w| w.kind == kind)
    }

    /// Indica si la celda `(col, row)` está ocupada por algún control del Centro de Control.
    pub fn is_cell_occupied(&self, col: u8, row: u8) -> bool {
        self.widgets.iter().any(|w| {
            col >= w.col
                && col < w.col + w.col_span
                && row >= w.row
                && row < w.row + w.row_span
        })
    }

    fn slot_free(&self, col: u8, row: u8, col_span: u8, row_span: u8, ignore: Option<ControlWidgetKind>) -> bool {
        if col + col_span > Self::GRID_COLS {
            return false;
        }
        for w in &self.widgets {
            if Some(w.kind) == ignore {
                continue;
            }
            let x_overlap = col < w.col + w.col_span && col + col_span > w.col;
            let y_overlap = row < w.row + w.row_span && row + row_span > w.row;
            if x_overlap && y_overlap {
                return false;
            }
        }
        true
    }

    /// Añade un widget al primer hueco libre de la cuadrícula de 4 columnas.
    pub fn add_widget(&mut self, kind: ControlWidgetKind) -> bool {
        if self.contains(kind) {
            return false;
        }
        let (col_span, row_span) = kind.default_span();
        for row in 0..32u8 {
            for col in 0..=Self::GRID_COLS.saturating_sub(col_span) {
                if self.slot_free(col, row, col_span, row_span, None) {
                    self.widgets.push(ControlWidgetEntry {
                        kind,
                        col,
                        row,
                        col_span,
                        row_span,
                    });
                    return true;
                }
            }
        }
        false
    }

    pub fn remove_widget(&mut self, kind: ControlWidgetKind) -> bool {
        let before = self.widgets.len();
        self.widgets.retain(|w| w.kind != kind);
        let changed = self.widgets.len() != before;
        if changed {
            self.repack_upward();
        }
        changed
    }

    /// Elimina un widget sin recompactar el resto de la cuadrícula (ideal durante el modo edición
    /// para conservar los huecos vacíos exactos donde estaba el control).
    pub fn remove_widget_preserve_layout(&mut self, kind: ControlWidgetKind) -> bool {
        let before = self.widgets.len();
        self.widgets.retain(|w| w.kind != kind);
        self.widgets.len() != before
    }

    /// Compacta widgets hacia las filas más altas disponibles sin provocar solapamientos.
    pub fn repack_upward(&mut self) {
        self.compact_empty_rows();
        self.widgets.sort_by_key(|w| (w.row, w.col));
        let mut packed: Vec<ControlWidgetEntry> = Vec::with_capacity(self.widgets.len());
        for mut w in self.widgets.drain(..) {
            'search: for r in 0..=w.row {
                // Primero intentar mantener su misma columna si cabe arriba
                if Self::slot_free_in(&packed, w.col, r, w.col_span, w.row_span) {
                    w.row = r;
                    break 'search;
                }
                // Si hay una fila estrictamente superior con espacio en otra columna, aprovecharla
                if r < w.row {
                    for c in 0..=Self::GRID_COLS.saturating_sub(w.col_span) {
                        if Self::slot_free_in(&packed, c, r, w.col_span, w.row_span) {
                            w.col = c;
                            w.row = r;
                            break 'search;
                        }
                    }
                }
            }
            packed.push(w);
        }
        self.widgets = packed;
        self.compact_empty_rows();
    }

    fn slot_free_in(
        items: &[ControlWidgetEntry],
        col: u8,
        row: u8,
        col_span: u8,
        row_span: u8,
    ) -> bool {
        if col + col_span > Self::GRID_COLS {
            return false;
        }
        for w in items {
            let x_overlap = col < w.col + w.col_span && col + col_span > w.col;
            let y_overlap = row < w.row + w.row_span && row + row_span > w.row;
            if x_overlap && y_overlap {
                return false;
            }
        }
        true
    }

    /// Pone `kind` con su esquina en `(target_col, target_row)` (o lo añade si no estaba) y aparta
    /// lo que haya debajo, conservando los demás huecos de la rejilla.
    pub fn place_widget_at(&mut self, kind: ControlWidgetKind, target_col: u8, target_row: u8) -> bool {
        let before = self.widgets.iter().find(|w| w.kind == kind).copied();
        let (col_span, row_span) =
            before.map_or(kind.default_span(), |w| (w.col_span, w.row_span));
        self.settle(
            ControlWidgetEntry {
                kind,
                col: target_col.min(Self::GRID_COLS.saturating_sub(col_span)),
                row: target_row,
                col_span,
                row_span,
            },
            before,
        );
        true
    }

    /// Cambia el tamaño de `kind` a uno de [`ControlWidgetKind::sizes`], apartando lo que estorbe.
    pub fn resize_widget(&mut self, kind: ControlWidgetKind, (col_span, row_span): (u8, u8)) -> bool {
        let Some(before) = self.widgets.iter().find(|w| w.kind == kind).copied() else {
            return false;
        };
        if (before.col_span, before.row_span) == (col_span, row_span)
            || !kind.sizes().contains(&(col_span, row_span))
        {
            return false;
        }
        let col = before.col.min(Self::GRID_COLS.saturating_sub(col_span));
        self.settle(ControlWidgetEntry { col, col_span, row_span, ..before }, None);
        true
    }

    /// Fija `moved` donde está y recoloca lo que pisa, como macOS: al hueco contiguo si lo hay; si
    /// no, al sitio que deja `moved` (`before`) cuando son del mismo tamaño; y si tampoco, hacia
    /// abajo, empujando a su vez a lo que encuentre.
    fn settle(&mut self, moved: ControlWidgetEntry, before: Option<ControlWidgetEntry>) {
        self.widgets.retain(|w| w.kind != moved.kind);
        let mut displaced: Vec<ControlWidgetEntry> =
            self.widgets.iter().filter(|w| w.overlaps(&moved)).copied().collect();
        displaced.sort_by_key(|w| (w.row, w.col));
        self.widgets.retain(|w| !w.overlaps(&moved));
        self.widgets.push(moved);
        let mut fixed = vec![moved];
        while !displaced.is_empty() {
            let mut item = displaced.remove(0);
            let free = |cfg: &Self, waiting: &[ControlWidgetEntry], col: u8, row: u8| {
                let there = ControlWidgetEntry { col, row, ..item };
                col + item.col_span <= Self::GRID_COLS
                    && !cfg.widgets.iter().chain(waiting).any(|w| w.overlaps(&there))
            };
            let near = [(0i8, -1i8), (-1, 0), (1, 0), (0, 1)].into_iter().find_map(|(dc, dr)| {
                let (c, r) = (item.col.checked_add_signed(dc)?, item.row.checked_add_signed(dr)?);
                free(self, &displaced, c, r).then_some((c, r))
            });
            let swap = before
                .filter(|b| (b.col_span, b.row_span) == (item.col_span, item.row_span))
                .map(|b| (b.col, b.row))
                .filter(|&(c, r)| free(self, &displaced, c, r));
            if let Some((col, row)) = near.or(swap) {
                (item.col, item.row) = (col, row);
            } else {
                while fixed.iter().any(|f| f.overlaps(&item)) {
                    item.row += 1;
                }
                displaced.extend(self.widgets.iter().filter(|w| w.overlaps(&item)).copied());
                displaced.sort_by_key(|w| (w.row, w.col));
                self.widgets.retain(|w| !w.overlaps(&item));
                fixed.push(item);
            }
            self.widgets.push(item);
        }
    }

    pub fn max_row_end(&self) -> u8 {
        self.widgets
            .iter()
            .map(|w| w.row + w.row_span)
            .max()
            .unwrap_or(0)
    }

    pub fn compact_empty_rows(&mut self) -> bool {
        let mut changed = false;
        loop {
            let max_r = self.max_row_end();
            let mut empty_row = None;
            for r in 0..max_r {
                let occupied = self
                    .widgets
                    .iter()
                    .any(|w| r >= w.row && r < w.row + w.row_span);
                if !occupied {
                    empty_row = Some(r);
                    break;
                }
            }
            let Some(er) = empty_row else {
                break;
            };
            changed = true;
            for w in &mut self.widgets {
                if w.row > er {
                    w.row -= 1;
                }
            }
        }
        changed
    }
}

/// Métricas de celda y caja calculadas a partir de un tamaño de icono lógico.
/// Compartidas entre la superficie de Escritorio y Branches para mantener proporciones idénticas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IconGridMetrics {
    pub icon_size: i32,
    pub box_width: i32,
    pub box_height: i32,
    pub spacing: i32,
}

impl IconGridMetrics {
    pub const DEFAULT_GRID_SPACING: i32 = 8;

    pub fn from_icon_size(icon_size: i32, extra_spacing: i32) -> Self {
        let icon_size = icon_size.max(16);
        let box_width = (icon_size + 44).max(72);
        let box_height = (icon_size + 54).max(82);
        let spacing = (Self::DEFAULT_GRID_SPACING + extra_spacing).max(4);
        Self {
            icon_size,
            box_width,
            box_height,
            spacing,
        }
    }

    pub fn cell_width(&self) -> i32 {
        self.box_width + self.spacing
    }

    pub fn cell_height(&self) -> i32 {
        self.box_height + self.spacing
    }
}

/// Configuración persistente de Escritorio, Organizador visual, Widgets, Ventanas y Mission Control
/// (`~/.config/malus-de/desktop-dock.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopDockConfig {
    // Escritorio y Organizador visual
    pub show_items_on_desktop: bool,
    pub show_items_in_stage_manager: bool,
    /// 0 = Siempre, 1 = Sólo en el organizador visual
    pub click_wallpaper_shows_desktop: u8,
    pub stage_manager_enabled: bool,
    pub stage_manager_recent_apps: bool,
    /// 0 = Todas a la vez, 1 = Una a la vez
    pub stage_manager_app_windows: u8,

    // Widgets
    pub widgets_on_desktop: bool,
    pub widgets_in_stage_manager: bool,
    /// 0 = Automáticamente, 1 = Siempre, 2 = Nunca
    pub dim_widgets_on_desktop: u8,

    // Ventanas
    /// 0 = Nunca, 1 = Siempre, 2 = En pantalla completa. Ver [`DesktopDockConfig::opens_in_tab`].
    pub prefer_tabs_mode: u8,
    pub ask_to_keep_changes: bool,
    pub close_windows_on_quit: bool,
    pub black_hole_close_effect: bool,
    /// Las ventanas se deforman como gelatina al arrastrarlas.
    pub jelly_windows: bool,
    /// De 0 (suave) a 100 (exagerada).
    pub jelly_windows_strength: u8,
    pub drag_to_edges_tile: bool,
    pub drag_to_top_maximize: bool,
    pub option_drag_tile: bool,
    pub tiled_windows_have_margins: bool,

    // Mission Control
    pub mc_auto_rearrange_spaces: bool,
    pub mc_switch_to_space_with_app: bool,
    pub mc_group_windows_by_app: bool,
    pub mc_displays_have_separate_spaces: bool,
    pub mc_drag_to_top_for_expose: bool,
    pub mission_control_key: MissionKey,
    pub app_windows_key: MissionKey,
    pub show_desktop_key: MissionKey,
}

/// Tecla de una acción de Mission Control: su combinación de siempre, una de función o un
/// modificador pulsado y soltado solo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MissionKey {
    #[default]
    Default,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    RightShift,
    RightControl,
    RightOption,
    RightCommand,
    LeftShift,
    LeftControl,
    LeftOption,
    LeftCommand,
    None,
}

impl MissionKey {
    /// Todas, en el orden del menú de Ajustes.
    pub const ALL: [Self; 22] = [
        Self::Default,
        Self::F1,
        Self::F2,
        Self::F3,
        Self::F4,
        Self::F5,
        Self::F6,
        Self::F7,
        Self::F8,
        Self::F9,
        Self::F10,
        Self::F11,
        Self::F12,
        Self::RightShift,
        Self::RightControl,
        Self::RightOption,
        Self::RightCommand,
        Self::LeftShift,
        Self::LeftControl,
        Self::LeftOption,
        Self::LeftCommand,
        Self::None,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|k| *k == self).unwrap_or(0)
    }

    /// Número de la tecla de función.
    pub fn function_number(self) -> Option<u32> {
        (1..=12).contains(&self.index()).then(|| self.index() as u32)
    }
}

impl Default for DesktopDockConfig {
    fn default() -> Self {
        Self {
            show_items_on_desktop: true,
            show_items_in_stage_manager: false,
            click_wallpaper_shows_desktop: 0,
            stage_manager_enabled: false,
            stage_manager_recent_apps: false,
            stage_manager_app_windows: 0,
            widgets_on_desktop: true,
            widgets_in_stage_manager: true,
            dim_widgets_on_desktop: 0,
            prefer_tabs_mode: 2,
            ask_to_keep_changes: false,
            close_windows_on_quit: true,
            black_hole_close_effect: true,
            jelly_windows: false,
            jelly_windows_strength: 30,
            drag_to_edges_tile: true,
            drag_to_top_maximize: true,
            option_drag_tile: true,
            tiled_windows_have_margins: false,
            mc_auto_rearrange_spaces: true,
            mc_switch_to_space_with_app: true,
            mc_group_windows_by_app: false,
            mc_displays_have_separate_spaces: true,
            mc_drag_to_top_for_expose: true,
            mission_control_key: MissionKey::Default,
            app_windows_key: MissionKey::Default,
            show_desktop_key: MissionKey::Default,
        }
    }
}

impl DesktopDockConfig {
    /// La intensidad de la gelatina, de 0 a 1.
    pub fn jelly_strength(&self) -> f64 {
        f64::from(self.jelly_windows_strength.min(100)) / 100.0
    }

    /// Si un documento nuevo va a una pestaña de la ventana que ya hay en vez de a otra ventana.
    pub fn opens_in_tab(&self, window_is_fullscreen: bool) -> bool {
        match self.prefer_tabs_mode {
            0 => false,
            1 => true,
            _ => window_is_fullscreen,
        }
    }

    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/desktop-dock.toml")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::config_path())
            .ok()
            .and_then(|content| toml::from_str::<DesktopDockConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración de Escritorio, Ventanas y Mission Control de Malus DE\n\n";
        std::fs::write(path, format!("{header}{toml_str}"))
    }
}

/// Modo de fondo de pantalla activo en Malus DE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperMode {
    #[default]
    Image,
    DynamicPair,
    Gradient,
    SolidColor,
}

/// Modo de ajuste / encuadre para fondos de pantalla basados en imagen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperFitMode {
    #[default]
    Fill,
    Fit,
    Stretch,
    Center,
}

impl WallpaperFitMode {
    pub fn as_index(self) -> usize {
        match self {
            Self::Fill => 0,
            Self::Fit => 1,
            Self::Stretch => 2,
            Self::Center => 3,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Fit,
            2 => Self::Stretch,
            3 => Self::Center,
            _ => Self::Fill,
        }
    }
}

/// Directorio canónico de configuración de Malus DE para el fondo de pantalla
/// (respeta `XDG_CONFIG_HOME` dentro de sesiones aisladas o `~/.config/malus-de`).
pub fn malus_wallpaper_config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home).join(".config/malus-de")
        })
}

/// Parsea un color hexadecimal `#RRGGBB` o `RRGGBB` en componentes RGB `[0..255]`.
pub fn parse_wallpaper_hex_color(hex: &str) -> Option<(u8, u8, u8)> {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&trimmed[0..2], 16).ok()?;
    let g = u8::from_str_radix(&trimmed[2..4], 16).ok()?;
    let b = u8::from_str_radix(&trimmed[4..6], 16).ok()?;
    Some((r, g, b))
}

/// Normaliza una cadena hexadecimal a formato `#RRGGBB` en mayúsculas.
pub fn normalize_wallpaper_hex_color(hex: &str) -> Option<String> {
    let (r, g, b) = parse_wallpaper_hex_color(hex)?;
    Some(format!("#{:02X}{:02X}{:02X}", r, g, b))
}

/// Configuración persistente de Fondo de pantalla de Malus DE (`~/.config/malus-de/wallpaper.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WallpaperConfig {
    pub mode: WallpaperMode,
    pub fit_mode: WallpaperFitMode,
    pub image_path: Option<String>,
    pub light_image_path: Option<String>,
    pub dark_image_path: Option<String>,
    pub color_hex: String,
    pub active_title: Option<String>,
    pub show_on_all_spaces: bool,
    pub custom_photos: Vec<String>,
    pub custom_colors: Vec<String>,
}

impl Default for WallpaperConfig {
    fn default() -> Self {
        Self {
            mode: WallpaperMode::Image,
            fit_mode: WallpaperFitMode::Fill,
            image_path: None,
            light_image_path: None,
            dark_image_path: None,
            color_hex: "#4DA6C2".to_string(),
            active_title: None,
            show_on_all_spaces: true,
            custom_photos: Vec::new(),
            custom_colors: Vec::new(),
        }
    }
}

impl WallpaperConfig {
    pub fn config_path_in(dir: &Path) -> PathBuf {
        dir.join("wallpaper.toml")
    }

    pub fn config_path() -> PathBuf {
        Self::config_path_in(&malus_wallpaper_config_dir())
    }

    pub fn load_in(dir: &Path) -> Self {
        let path = Self::config_path_in(dir);
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(parsed) = toml::from_str::<Self>(&content) {
                return parsed;
            }
        }
        let mut cfg = Self::default();
        if dir.join(".wallpaper-gradient").exists() {
            cfg.mode = WallpaperMode::Gradient;
            cfg.active_title = Some("Degradado Aurora".to_string());
        }
        cfg
    }

    pub fn load() -> Self {
        Self::load_in(&malus_wallpaper_config_dir())
    }

    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración de Fondo de pantalla de Malus DE\n\n";
        std::fs::write(Self::config_path_in(dir), format!("{header}{toml_str}"))
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_in(&malus_wallpaper_config_dir())
    }
}

pub fn set_default_web_browser_desktop(desktop_id: &str) -> bool {
    std::process::Command::new("xdg-settings")
        .args(["set", "default-web-browser", desktop_id])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn get_default_web_browser_desktop() -> Option<String> {
    let out = std::process::Command::new("xdg-settings")
        .args(["get", "default-web-browser"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let trimmed = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopIconsConfig {
    /// Mostrar los archivos de la carpeta de escritorio sobre el fondo de pantalla
    pub show_icons: bool,
    /// Tamaño de los iconos en píxeles lógicos (32-96)
    pub icon_size: u32,
    /// Alinear la cuadrícula a la columna izquierda (por defecto derecha, estilo macOS)
    pub align_left: bool,
    /// Imantar los iconos a una rejilla invisible al soltarlos
    pub snap_to_grid: bool,
    /// Agrupar automáticamente los archivos en pilas por categoría (macOS Stacks)
    pub use_stacks: bool,
    /// Ordenación y apilado propios de cada pantalla secundaria, por identidad de pantalla
    /// (ver [`menubar_display_key`]). La principal usa los campos de arriba.
    /// Debe ir al final: TOML exige los valores simples antes que las tablas.
    pub displays: std::collections::BTreeMap<String, DesktopDisplayLayout>,
}

/// Ordenación y apilado de la rejilla de iconos de una pantalla secundaria.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopDisplayLayout {
    pub align_left: bool,
    pub snap_to_grid: bool,
    pub use_stacks: bool,
}

impl Default for DesktopDisplayLayout {
    fn default() -> Self {
        Self {
            align_left: false,
            snap_to_grid: false,
            use_stacks: false,
        }
    }
}

impl Default for DesktopIconsConfig {
    fn default() -> Self {
        Self {
            show_icons: true,
            icon_size: Self::DEFAULT_ICON_SIZE,
            align_left: false,
            snap_to_grid: false,
            use_stacks: false,
            displays: std::collections::BTreeMap::new(),
        }
    }
}

impl DesktopIconsConfig {
    /// La configuración vista desde la rejilla de la pantalla `display` (`None` = principal):
    /// la de la pantalla secundaria sustituye a la ordenación y el apilado generales; si aún no
    /// tiene, hereda los de la principal.
    pub fn for_display(&self, display: Option<&str>) -> Self {
        let mut cfg = self.clone();
        if let Some(layout) = display.and_then(|k| self.displays.get(k)) {
            cfg.align_left = layout.align_left;
            cfg.snap_to_grid = layout.snap_to_grid;
            cfg.use_stacks = layout.use_stacks;
        }
        cfg
    }

    /// Guarda `view` (la configuración vista desde la pantalla `display`): su ordenación y
    /// apilado van a esa pantalla; el tamaño y la visibilidad de los iconos son comunes.
    pub fn save_for_display(view: &Self, display: Option<&str>) -> std::io::Result<()> {
        let mut cfg = Self::load();
        cfg.show_icons = view.show_icons;
        cfg.icon_size = view.icon_size;
        match display {
            None => {
                cfg.align_left = view.align_left;
                cfg.snap_to_grid = view.snap_to_grid;
                cfg.use_stacks = view.use_stacks;
            }
            Some(k) => {
                cfg.displays.insert(
                    k.to_string(),
                    DesktopDisplayLayout {
                        align_left: view.align_left,
                        snap_to_grid: view.snap_to_grid,
                        use_stacks: view.use_stacks,
                    },
                );
            }
        }
        cfg.save()
    }

    pub const DEFAULT_ICON_SIZE: u32 = 63;
    pub const MIN_ICON_SIZE: u32 = 32;
    pub const MAX_ICON_SIZE: u32 = 96;

    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/desktop.toml")
    }

    /// Carga la configuración (o la predeterminada si no existe o es inválida)
    pub fn load() -> Self {
        std::fs::read_to_string(Self::config_path())
            .ok()
            .and_then(|content| toml::from_str::<DesktopIconsConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Superficie de Escritorio de Malus DE (archivos de ~/Escritorio)\n\n";
        std::fs::write(path, format!("{}{}", header, toml_str))
    }

    /// Tamaño de icono acotado al rango soportado
    pub fn clamped_icon_size(&self) -> i32 {
        self.icon_size
            .clamp(Self::MIN_ICON_SIZE, Self::MAX_ICON_SIZE) as i32
    }

    /// Métricas de celda de cuadrícula derivadas del tamaño configurado
    pub fn icon_grid_metrics(&self) -> IconGridMetrics {
        IconGridMetrics::from_icon_size(self.clamped_icon_size(), 0)
    }
}

/// Configuración persistente de Branches (tamaño de carpetas/iconos y vistas, estilo macOS Finder).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BranchesConfig {
    /// Tamaño de iconos/carpetas en Vista de Iconos en píxeles lógicos (por defecto 64, estandarizado con el Escritorio)
    pub icon_size: u32,
    /// Espaciado adicional de cuadrícula en Vista de Iconos (0 = estándar del Escritorio, máx. 48)
    pub grid_spacing: u32,
    /// Tamaño de texto de etiquetas en Vista de Iconos en px (10-16)
    pub text_size: u32,
    /// Tamaño de iconos en Vista de Lista en píxeles lógicos (16-32)
    pub list_icon_size: u32,
    /// Mostrar archivos ocultos por defecto al abrir carpetas
    pub show_hidden: bool,
    /// Mostrar discos duros internos en el escritorio
    pub show_hard_disks_on_desktop: bool,
    /// Mostrar discos externos/USB en el escritorio
    pub show_external_disks_on_desktop: bool,
    /// Mostrar discos CD, DVD y dispositivos multimedia en el escritorio
    pub show_optical_media_on_desktop: bool,
    /// Mostrar servidores de red conectados en el escritorio
    pub show_connected_servers_on_desktop: bool,
    /// Ubicación inicial al abrir nuevas ventanas de Branches:
    /// `"recents"`, `"desktop"`, `"documents"`, `"downloads"`, `"home"`, `"computer"`, o una ruta absoluta.
    pub new_window_target: String,
    /// Sincronizar las carpetas Escritorio y Documentos en la nube
    pub sync_desktop_and_documents: bool,
    /// Abrir carpetas en pestañas en vez de en ventanas nuevas
    pub open_folders_in_tabs: bool,
    /// Sugerir nombres de archivos al renombrar, guardar y editar
    pub suggest_file_names: bool,
    /// Etiquetas favoritas (hasta 7) mostradas en acceso rápido en los menús contextuales de Branches
    pub favorite_tags: Vec<String>,
    /// Teñir el color de los iconos de carpetas según el color de su etiqueta principal
    pub tint_folders_by_tags: bool,
    /// Elementos visibles en la barra lateral de Branches
    pub sidebar_show_recents: bool,
    pub sidebar_show_shared: bool,
    pub sidebar_show_applications: bool,
    pub sidebar_show_desktop: bool,
    pub sidebar_show_documents: bool,
    pub sidebar_show_downloads: bool,
    pub sidebar_show_videos: bool,
    pub sidebar_show_music: bool,
    pub sidebar_show_pictures: bool,
    pub sidebar_show_cloud_storage: bool,
    pub sidebar_show_home: bool,
    pub sidebar_show_computer: bool,
    pub sidebar_show_hard_disks: bool,
    pub sidebar_show_external_disks: bool,
    pub sidebar_show_optical_media: bool,
    pub sidebar_show_malus_link: bool,
    pub sidebar_show_local_network: bool,
    pub sidebar_show_connected_servers: bool,
    pub sidebar_show_trash: bool,
    pub sidebar_show_recent_tags: bool,
    /// Opciones avanzadas de Branches
    pub show_all_filename_extensions: bool,
    pub warn_before_changing_extension: bool,
    pub warn_before_removing_from_cloud: bool,
    pub warn_before_emptying_trash: bool,
    pub remove_trash_after_30_days: bool,
    pub keep_folders_on_top_in_windows: bool,
    pub keep_folders_on_top_on_desktop: bool,
    /// Alcance al realizar una búsqueda: `"computer"`, `"current_folder"` o `"previous_scope"`
    pub search_scope: String,
    /// Visibilidad persistente de las barras de la ventana de Branches (menú Visualización)
    pub show_sidebar: bool,
    pub show_path_bar: bool,
    pub show_status_bar: bool,
    pub show_tab_bar: bool,
    pub show_toolbar: bool,
    /// Mostrar información extra en texto azul bajo los elementos en Vista de Iconos (estilo macOS Finder)
    pub show_item_info: bool,
    /// Orden y conjunto personalizado de elementos de la barra de herramientas de Branches
    pub toolbar_items: Vec<String>,
    /// Modo de visualización de la barra de herramientas: `"icon_only"`, `"icon_and_text"` o `"text_only"`
    pub toolbar_display_mode: String,
    /// Modo preferido al explorar subcarpetas (`""`, `"icons"`, `"list"`, `"columns"`, `"gallery"`)
    pub browse_in_view_mode: String,
    /// Posición de la etiqueta en Vista como íconos: `"bottom"` o `"right"`
    pub icon_label_position: String,
    /// Mostrar miniaturas de vista previa en Vista como íconos
    pub icon_show_preview: bool,
    /// Fondo de Vista como íconos: `"default"`, `"color"` o `"image"`
    pub icon_bg_mode: String,
    /// Color de fondo hexadecimal para Vista como íconos cuando `icon_bg_mode == "color"`
    pub icon_bg_color: String,
    /// Ruta de imagen de fondo para Vista como íconos cuando `icon_bg_mode == "image"`
    pub icon_bg_image: String,
    /// Tamaño del texto en Vista como lista (10..=16)
    pub list_text_size: u32,
    /// Columnas visibles en Vista como lista
    pub list_col_date_modified: bool,
    pub list_col_date_created: bool,
    pub list_col_date_last_opened: bool,
    pub list_col_date_added: bool,
    pub list_col_size: bool,
    pub list_col_kind: bool,
    pub list_col_tags: bool,
    /// Usar fechas relativas («Hoy», «Ayer») en Vista como lista
    pub list_use_relative_dates: bool,
    /// Calcular el tamaño total recursivo de carpetas en Vista como lista
    pub list_calculate_all_sizes: bool,
    /// Mostrar miniaturas de vista previa en Vista como lista
    pub list_show_icon_preview: bool,
    /// Tamaño del texto en Vista como columnas (10..=16)
    pub column_text_size: u32,
    /// Mostrar iconos junto a los nombres en Vista como columnas
    pub column_show_icons: bool,
    /// Mostrar miniaturas de vista previa en Vista como columnas
    pub column_show_icon_preview: bool,
    /// Mostrar la columna derecha de vista previa en Vista como columnas
    pub column_show_preview_column: bool,
    /// Ajustar automáticamente el ancho de cada columna al nombre de los archivos
    pub column_auto_resize: bool,
    /// Tamaño de miniatura en Vista como galería: `"small"`, `"medium"` o `"large"`
    pub gallery_thumb_size: String,
    /// Mostrar la columna derecha de vista previa en Vista como galería
    pub gallery_show_preview_column: bool,
    /// Mostrar miniaturas de vista previa en Vista como galería
    pub gallery_show_icon_preview: bool,
    /// Mostrar el nombre de archivo bajo cada miniatura en la tira de Vista como galería
    pub gallery_show_filename: bool,
    /// Abrir carpetas automáticamente al mantener archivos arrastrados sobre ellas (Spring-loaded folders)
    pub spring_loaded_folders: bool,
    /// Retardo en milisegundos para abrir carpetas al arrastrar encima (default: 600 ms)
    pub spring_loaded_delay_ms: u32,
    /// Altura persistida en píxeles del panel de terminal incrustada (120..=560)
    pub terminal_drawer_height: u32,
}

impl Default for BranchesConfig {
    fn default() -> Self {
        Self {
            icon_size: Self::DEFAULT_ICON_SIZE,
            grid_spacing: 0,
            text_size: 12,
            list_icon_size: 18,
            show_hidden: false,
            show_hard_disks_on_desktop: false,
            show_external_disks_on_desktop: false,
            show_optical_media_on_desktop: false,
            show_connected_servers_on_desktop: false,
            new_window_target: Self::TARGET_HOME.to_string(),
            sync_desktop_and_documents: false,
            open_folders_in_tabs: true,
            suggest_file_names: true,
            favorite_tags: Self::default_favorite_tags(),
            tint_folders_by_tags: true,
            sidebar_show_recents: true,
            sidebar_show_shared: true,
            sidebar_show_applications: true,
            sidebar_show_desktop: true,
            sidebar_show_documents: true,
            sidebar_show_downloads: true,
            sidebar_show_videos: false,
            sidebar_show_music: false,
            sidebar_show_pictures: true,
            sidebar_show_cloud_storage: false,
            sidebar_show_home: true,
            sidebar_show_computer: false,
            sidebar_show_hard_disks: true,
            sidebar_show_external_disks: true,
            sidebar_show_optical_media: true,
            sidebar_show_malus_link: true,
            sidebar_show_local_network: true,
            sidebar_show_connected_servers: true,
            sidebar_show_trash: true,
            sidebar_show_recent_tags: true,
            show_all_filename_extensions: false,
            warn_before_changing_extension: true,
            warn_before_removing_from_cloud: true,
            warn_before_emptying_trash: true,
            remove_trash_after_30_days: false,
            keep_folders_on_top_in_windows: false,
            keep_folders_on_top_on_desktop: false,
            search_scope: Self::SEARCH_SCOPE_COMPUTER.to_string(),
            show_sidebar: true,
            show_path_bar: true,
            show_status_bar: true,
            show_tab_bar: false,
            show_toolbar: true,
            show_item_info: true,
            toolbar_items: Self::default_toolbar_items(),
            toolbar_display_mode: Self::TOOLBAR_DISPLAY_ICON_ONLY.to_string(),
            browse_in_view_mode: String::new(),
            icon_label_position: "bottom".to_string(),
            icon_show_preview: true,
            icon_bg_mode: "default".to_string(),
            icon_bg_color: "#ffffff".to_string(),
            icon_bg_image: String::new(),
            list_text_size: 13,
            list_col_date_modified: true,
            list_col_date_created: false,
            list_col_date_last_opened: false,
            list_col_date_added: false,
            list_col_size: true,
            list_col_kind: true,
            list_col_tags: false,
            list_use_relative_dates: true,
            list_calculate_all_sizes: false,
            list_show_icon_preview: true,
            column_text_size: 13,
            column_show_icons: true,
            column_show_icon_preview: true,
            column_show_preview_column: true,
            column_auto_resize: false,
            gallery_thumb_size: "medium".to_string(),
            gallery_show_preview_column: true,
            gallery_show_icon_preview: true,
            gallery_show_filename: false,
            spring_loaded_folders: true,
            spring_loaded_delay_ms: 600,
            terminal_drawer_height: 343,
        }
    }
}

impl BranchesConfig {
    pub const DEFAULT_ICON_SIZE: u32 = 70;
    pub const MIN_ICON_SIZE: u32 = 32;
    pub const MAX_ICON_SIZE: u32 = 128;
    pub const MIN_GRID_SPACING: u32 = 0;
    pub const MAX_GRID_SPACING: u32 = 48;
    pub const MIN_TEXT_SIZE: u32 = 10;
    pub const MAX_TEXT_SIZE: u32 = 16;
    pub const MIN_LIST_ICON_SIZE: u32 = 16;
    pub const MAX_LIST_ICON_SIZE: u32 = 32;
    pub const MAX_FAVORITE_TAGS: usize = 7;

    pub const TARGET_RECENTS: &'static str = "recents";
    pub const TARGET_DESKTOP: &'static str = "desktop";
    pub const TARGET_DOCUMENTS: &'static str = "documents";
    pub const TARGET_DOWNLOADS: &'static str = "downloads";
    pub const TARGET_HOME: &'static str = "home";
    pub const TARGET_COMPUTER: &'static str = "computer";

    pub const SEARCH_SCOPE_COMPUTER: &'static str = "computer";
    pub const SEARCH_SCOPE_CURRENT_FOLDER: &'static str = "current_folder";
    pub const SEARCH_SCOPE_PREVIOUS: &'static str = "previous_scope";

    pub const TOOLBAR_DISPLAY_ICON_ONLY: &'static str = "icon_only";
    pub const TOOLBAR_DISPLAY_ICON_AND_TEXT: &'static str = "icon_and_text";
    pub const TOOLBAR_DISPLAY_TEXT_ONLY: &'static str = "text_only";

    pub const KNOWN_TOOLBAR_ITEM_IDS: &'static [&'static str] = &[
        "back_forward",
        "title",
        "path",
        "group",
        "view",
        "split",
        "action",
        "eject",
        "space",
        "flexible_space",
        "new_folder",
        "delete",
        "connect",
        "get_info",
        "search",
        "quick_look",
        "share",
        "tags",
        "malus_link",
        "terminal",
        "hidden_files",
        "new_tab",
    ];

    pub fn default_toolbar_items() -> Vec<String> {
        vec![
            "back_forward".to_string(),
            "title".to_string(),
            "flexible_space".to_string(),
            "view".to_string(),
            "terminal".to_string(),
            "group".to_string(),
            "share".to_string(),
            "tags".to_string(),
            "action".to_string(),
            "search".to_string(),
        ]
    }

    pub fn is_known_toolbar_item_id(id: &str) -> bool {
        Self::KNOWN_TOOLBAR_ITEM_IDS.contains(&id)
    }

    pub fn is_repeatable_toolbar_item_id(id: &str) -> bool {
        matches!(id, "space" | "flexible_space")
    }

    pub fn normalized_toolbar_items(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for raw in &self.toolbar_items {
            let id = raw.trim();
            if !Self::is_known_toolbar_item_id(id) {
                continue;
            }
            if !Self::is_repeatable_toolbar_item_id(id) && out.iter().any(|existing| existing == id)
            {
                continue;
            }
            out.push(id.to_string());
        }
        if out.is_empty() {
            return Self::default_toolbar_items();
        }
        if !out.iter().any(|id| id == "title") {
            let insert_at = if out.first().is_some_and(|id| id == "back_forward") {
                1
            } else {
                0
            };
            out.insert(insert_at, "title".to_string());
        }
        out
    }

    pub fn normalized_toolbar_display_mode(&self) -> &'static str {
        match self.toolbar_display_mode.trim() {
            Self::TOOLBAR_DISPLAY_ICON_AND_TEXT => Self::TOOLBAR_DISPLAY_ICON_AND_TEXT,
            Self::TOOLBAR_DISPLAY_TEXT_ONLY => Self::TOOLBAR_DISPLAY_TEXT_ONLY,
            _ => Self::TOOLBAR_DISPLAY_ICON_ONLY,
        }
    }

    pub fn default_favorite_tags() -> Vec<String> {
        vec![
            "red".to_string(),
            "orange".to_string(),
            "yellow".to_string(),
            "green".to_string(),
            "blue".to_string(),
            "purple".to_string(),
            "gray".to_string(),
        ]
    }

    pub fn config_path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
                PathBuf::from(home).join(".config")
            });
        if base.ends_with("malus-de") {
            base.join("branches.toml")
        } else {
            base.join("malus-de/branches.toml")
        }
    }

    /// Carga la configuración de Branches (o la predeterminada si no existe o es inválida)
    pub fn load() -> Self {
        std::fs::read_to_string(Self::config_path())
            .ok()
            .and_then(|content| toml::from_str::<BranchesConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración de Branches (Explorador de Archivos de Malus DE)\n\n";
        std::fs::write(path, format!("{}{}", header, toml_str))
    }

    pub fn clamped_icon_size(&self) -> i32 {
        self.icon_size
            .clamp(Self::MIN_ICON_SIZE, Self::MAX_ICON_SIZE) as i32
    }

    pub fn clamped_grid_spacing(&self) -> i32 {
        self.grid_spacing
            .clamp(Self::MIN_GRID_SPACING, Self::MAX_GRID_SPACING) as i32
    }

    pub fn clamped_text_size(&self) -> i32 {
        self.text_size
            .clamp(Self::MIN_TEXT_SIZE, Self::MAX_TEXT_SIZE) as i32
    }

    pub fn clamped_list_icon_size(&self) -> i32 {
        self.list_icon_size
            .clamp(Self::MIN_LIST_ICON_SIZE, Self::MAX_LIST_ICON_SIZE) as i32
    }

    pub fn icon_grid_metrics(&self) -> IconGridMetrics {
        IconGridMetrics::from_icon_size(self.clamped_icon_size(), self.clamped_grid_spacing())
    }
}

fn default_keyboard_layout() -> String {
    "latam".to_string()
}

fn default_keyboard_model() -> String {
    "pc105".to_string()
}

fn default_keyboard_repeat_rate() -> i32 {
    25
}

fn default_keyboard_repeat_delay_ms() -> i32 {
    400
}

fn default_trackpad_speed() -> f64 {
    0.0
}

fn default_trackpad_secondary_click() -> String {
    "two_fingers".to_string()
}

fn default_mouse_secondary_click() -> String {
    "right".to_string()
}

fn default_three_fingers() -> u8 {
    3
}

fn default_zero_fingers() -> u8 {
    0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct InputConfig {
    /// Distribución de teclado XKB activa ("latam" = Español Latinoamericano, "es" = Español España, "us" = Inglés EE. UU.)
    #[serde(default = "default_keyboard_layout")]
    pub keyboard_layout: String,
    /// Variante XKB opcional (ej. "" o "deadtilde")
    #[serde(default)]
    pub keyboard_variant: String,
    /// Modelo físico de teclado XKB (por defecto "pc105")
    #[serde(default = "default_keyboard_model")]
    pub keyboard_model: String,
    /// Opciones XKB adicionales (ej. Some("grp:alt_shift_toggle"))
    #[serde(default)]
    pub keyboard_options: Option<String>,
    /// Velocidad de repetición de tecla (caracteres/segundo; 0 = desactivada).
    #[serde(default = "default_keyboard_repeat_rate")]
    pub keyboard_repeat_rate: i32,
    /// Espera inicial antes de repetir una tecla (milisegundos).
    #[serde(default = "default_keyboard_repeat_delay_ms")]
    pub keyboard_repeat_delay_ms: i32,
    /// Modo de tecla principal de comandos:
    /// - `true` (por defecto, estilo macOS): los comandos del sistema usan `Super (⌘)` y el compositor
    ///   traduce `Super + tecla` a `Ctrl + tecla` en apps Linux (`Ctrl + Shift + C/V/...` en terminales).
    /// - `false` (modo Linux estándar): usa `Ctrl` directamente sin traducción `Super → Ctrl`.
    #[serde(default = "default_true")]
    pub use_super_as_command: bool,
    pub natural_scrolling: bool,
    pub shake_to_find_cursor: bool,
    /// Mostrar el puntero en el plano de cursor de la gráfica, sin redibujar la pantalla.
    #[serde(default = "default_true")]
    pub hardware_cursor: bool,
    pub show_desktop_gesture: bool,
    #[serde(default = "default_true")]
    pub touchpad_enabled: bool,
    /// Velocidad del cursor del trackpad en rango libinput (`-1.0..=1.0`, `0.0` = predeterminada).
    #[serde(default = "default_trackpad_speed")]
    pub trackpad_speed: f64,
    /// Presionar (tocar) con 1 dedo para hacer clic (`libinput` tap-to-click).
    #[serde(default = "default_true")]
    pub trackpad_tap_to_click: bool,
    /// Desactivar el trackpad automáticamente mientras se escribe (`libinput` DWT).
    #[serde(default = "default_true")]
    pub trackpad_disable_while_typing: bool,
    /// Modo de clic secundario: `"off"`, `"two_fingers"`, `"bottom_right"`, `"bottom_left"`.
    #[serde(default = "default_trackpad_secondary_click")]
    pub trackpad_secondary_click: String,
    /// Habilita el gesto de pellizco con 2 dedos para aumentar o reducir el zoom.
    #[serde(default = "default_true")]
    pub trackpad_pinch_zoom: bool,
    /// Habilita el componente de rotación en gestos multitáctiles con 2 dedos.
    #[serde(default = "default_true")]
    pub trackpad_rotate_gesture: bool,
    /// Dedos para cambiar de espacio deslizando horizontalmente (`0` = desactivado, `3`, `4`).
    #[serde(default = "default_three_fingers")]
    pub trackpad_swipe_spaces_fingers: u8,
    /// Dedos para abrir Mission Control deslizando hacia arriba (`0` = desactivado, `3`, `4`).
    #[serde(default = "default_three_fingers")]
    pub trackpad_mission_control_fingers: u8,
    /// Dedos para abrir App Exposé deslizando hacia abajo (`0` = desactivado, `3`, `4`).
    #[serde(default = "default_zero_fingers")]
    pub trackpad_app_expose_fingers: u8,
    /// Gesto de juntar pulgar y 3 dedos (pinch-in de 4 dedos) para abrir la lista de aplicaciones.
    #[serde(default = "default_true")]
    pub trackpad_apps_gesture: bool,
    /// Velocidad del cursor del mouse en rango libinput (`-1.0..=1.0`, `0.0` = predeterminada).
    #[serde(default = "default_trackpad_speed")]
    pub mouse_speed: f64,
    /// Desplazamiento natural para la rueda / superficie del mouse.
    #[serde(default = "default_true")]
    pub mouse_natural_scrolling: bool,
    /// Clic secundario del mouse: `"off"`, `"right"` (diestro), `"left"` (zurdo).
    #[serde(default = "default_mouse_secondary_click")]
    pub mouse_secondary_click: String,
    /// Aceleración del puntero del mouse (`true` = Adaptive, `false` = Flat en libinput).
    #[serde(default = "default_true")]
    pub mouse_pointer_acceleration: bool,
    #[serde(default)]
    pub hot_corners: HotCornersConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HotCornersConfig {
    pub enabled: bool,
    pub delay_ms: u32,
    pub top_left: HotCornerAction,
    pub top_right: HotCornerAction,
    pub bottom_left: HotCornerAction,
    pub bottom_right: HotCornerAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotCornerAction {
    None,
    MissionControl,
    /// Las ventanas de la app activa.
    AppWindows,
    NotificationCenter,
    ShowDesktop,
    /// La lista de aplicaciones.
    Apps,
    /// Apaga las pantallas.
    DisplaySleep,
    LockScreen,
}

impl Default for HotCornersConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            delay_ms: 250,
            top_left: HotCornerAction::None,
            top_right: HotCornerAction::None,
            bottom_left: HotCornerAction::None,
            bottom_right: HotCornerAction::None,
        }
    }
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            keyboard_layout: default_keyboard_layout(),
            keyboard_variant: String::new(),
            keyboard_model: default_keyboard_model(),
            keyboard_options: None,
            keyboard_repeat_rate: default_keyboard_repeat_rate(),
            keyboard_repeat_delay_ms: default_keyboard_repeat_delay_ms(),
            use_super_as_command: true,
            natural_scrolling: true,
            shake_to_find_cursor: true,
            hardware_cursor: true,
            show_desktop_gesture: true,
            touchpad_enabled: true,
            trackpad_speed: default_trackpad_speed(),
            trackpad_tap_to_click: true,
            trackpad_disable_while_typing: true,
            trackpad_secondary_click: default_trackpad_secondary_click(),
            trackpad_pinch_zoom: true,
            trackpad_rotate_gesture: true,
            trackpad_swipe_spaces_fingers: default_three_fingers(),
            trackpad_mission_control_fingers: default_three_fingers(),
            trackpad_app_expose_fingers: default_zero_fingers(),
            trackpad_apps_gesture: true,
            mouse_speed: default_trackpad_speed(),
            mouse_natural_scrolling: true,
            mouse_secondary_click: default_mouse_secondary_click(),
            mouse_pointer_acceleration: true,
            hot_corners: HotCornersConfig::default(),
        }
    }
}

impl InputConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/input.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if path.exists() {
            if let Ok(content) = std::fs::read_to_string(&path) {
                if let Ok(mut cfg) = toml::from_str::<InputConfig>(&content) {
                    if cfg.keyboard_layout.trim().is_empty() {
                        cfg.keyboard_layout = "latam".to_string();
                    }
                    return cfg;
                }
            }
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración de Teclado y Entrada para Malus DE\n# Soporte nativo para Español Latinoamericano (latam), Español (es) e Inglés (us).\n\n";
        std::fs::write(path, format!("{}{}", header, toml_str))
    }

    /// La distribución activa, como fuente de entrada.
    pub fn input_source(&self) -> crate::keyboard_layouts::InputSource {
        crate::keyboard_layouts::InputSource::new(&self.keyboard_layout, &self.keyboard_variant)
    }

    pub fn layout_display_name(&self) -> String {
        self.input_source().display_name()
    }

    pub fn layout_short_badge(&self) -> String {
        self.input_source().badge()
    }
}

/// Entrada de sustitución de texto (`reemplazar` -> `por`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextReplacementEntry {
    pub trigger: String,
    pub replacement: String,
}

/// Forma de las comillas que se ponen solas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QuoteStyle {
    /// “abc” o ‘abc’.
    #[default]
    Curly,
    /// «abc» o ‹abc›.
    Angle,
    /// „abc“ o ‚abc‘.
    Low,
    /// Sin cambios.
    Straight,
}

impl QuoteStyle {
    pub const ALL: [Self; 4] = [Self::Curly, Self::Angle, Self::Low, Self::Straight];

    /// Apertura y cierre, para comillas dobles o simples.
    pub fn marks(self, double: bool) -> (char, char) {
        match (self, double) {
            (Self::Curly, true) => ('“', '”'),
            (Self::Curly, false) => ('‘', '’'),
            (Self::Angle, true) => ('«', '»'),
            (Self::Angle, false) => ('‹', '›'),
            (Self::Low, true) => ('„', '“'),
            (Self::Low, false) => ('‚', '‘'),
            (Self::Straight, true) => ('"', '"'),
            (Self::Straight, false) => ('\'', '\''),
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
}

/// Lo que hace una tecla modificadora.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModifierRole {
    CapsLock,
    Control,
    Option,
    Command,
    Escape,
    Globe,
    Nothing,
}

impl ModifierRole {
    /// En el orden del menú de Ajustes.
    pub const ALL: [Self; 7] = [
        Self::CapsLock,
        Self::Control,
        Self::Option,
        Self::Command,
        Self::Escape,
        Self::Globe,
        Self::Nothing,
    ];
}

/// Teclas modificadoras de un teclado, por el nombre con el que se presenta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModifierMap {
    pub keyboard: String,
    pub caps_lock: ModifierRole,
    pub control: ModifierRole,
    pub option: ModifierRole,
    pub command: ModifierRole,
    pub globe: ModifierRole,
}

impl Default for ModifierMap {
    fn default() -> Self {
        Self {
            keyboard: String::new(),
            caps_lock: ModifierRole::CapsLock,
            control: ModifierRole::Control,
            option: ModifierRole::Option,
            command: ModifierRole::Command,
            globe: ModifierRole::Globe,
        }
    }
}

impl ModifierMap {
    pub fn for_keyboard(name: &str) -> Self {
        Self { keyboard: name.to_string(), ..Self::default() }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::for_keyboard(&self.keyboard)
    }
}

/// Preferencias extendidas del panel «Teclado» (`~/.config/malus-de/keyboard.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyboardPrefsConfig {
    pub adjust_backlight_low_light: bool,
    pub backlight_level_pct: u8,
    /// Índice de tiempo de apagado de iluminación: 0..=5 (5 = Nunca).
    pub backlight_idle_idx: u8,
    /// Acción tecla Globo/Fn: 0 = Cambiar fuente, 1 = Mostrar emojis y símbolos, 2 = Dictado, 3 = Nada.
    pub globe_key_action_idx: u8,
    pub keyboard_navigation: bool,
    /// Las teclas F1, F2… actúan como tales; si no, hacen lo que llevan dibujado las de Apple.
    /// Sin elegir, lo que haga el teclado por sí solo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standard_function_keys: Option<bool>,
    pub auto_capitalize: bool,
    pub period_with_double_space: bool,
    pub smart_quotes_and_dashes: bool,
    pub double_quotes: QuoteStyle,
    pub single_quotes: QuoteStyle,
    pub dictation_enabled: bool,
    pub dictation_language: String,
    pub dictation_mic_source: String,
    pub dictation_shortcut_idx: u8,
    // Las tablas van al final: TOML no admite valores sueltos detrás.
    pub text_replacements: Vec<TextReplacementEntry>,
    /// Fuentes de entrada elegidas. Vacío: solo la activa.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<crate::keyboard_layouts::InputSource>,
    /// Solo los teclados con algún cambio.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub modifiers: Vec<ModifierMap>,
}

impl Default for KeyboardPrefsConfig {
    fn default() -> Self {
        Self {
            adjust_backlight_low_light: true,
            backlight_level_pct: 65,
            backlight_idle_idx: 5,
            globe_key_action_idx: 1,
            keyboard_navigation: true,
            standard_function_keys: None,
            auto_capitalize: false,
            period_with_double_space: false,
            smart_quotes_and_dashes: false,
            double_quotes: QuoteStyle::Curly,
            single_quotes: QuoteStyle::Curly,
            dictation_enabled: false,
            dictation_language: "Español (México)".to_string(),
            dictation_mic_source: "Automático".to_string(),
            dictation_shortcut_idx: 0,
            text_replacements: vec![TextReplacementEntry {
                trigger: "omw".to_string(),
                replacement: "¡Ya voy en camino!".to_string(),
            }],
            sources: Vec::new(),
            modifiers: Vec::new(),
        }
    }
}

impl KeyboardPrefsConfig {
    /// Las fuentes de entrada, con la activa siempre entre ellas.
    pub fn input_sources(&self, input: &InputConfig) -> Vec<crate::keyboard_layouts::InputSource> {
        let active = input.input_source();
        let mut sources = self.sources.clone();
        if !sources.contains(&active) {
            sources.insert(0, active);
        }
        sources
    }

    /// La que sigue (o precede) a la activa. `None` si no hay otra.
    pub fn neighbour_source(
        &self,
        input: &InputConfig,
        forward: bool,
    ) -> Option<crate::keyboard_layouts::InputSource> {
        let sources = self.input_sources(input);
        let at = sources.iter().position(|s| *s == input.input_source())?;
        let step = if forward { 1 } else { sources.len() - 1 };
        (sources.len() > 1).then(|| sources[(at + step) % sources.len()].clone())
    }

    pub fn modifier_map(&self, keyboard: &str) -> ModifierMap {
        self.modifiers
            .iter()
            .find(|m| m.keyboard == keyboard)
            .cloned()
            .unwrap_or_else(|| ModifierMap::for_keyboard(keyboard))
    }

    pub fn set_modifier_map(&mut self, map: ModifierMap) {
        self.modifiers.retain(|m| m.keyboard != map.keyboard);
        if !map.is_default() {
            self.modifiers.push(map);
        }
    }

    /// Segundos sin usar el teclado hasta apagar su luz.
    pub fn backlight_idle_secs(&self) -> Option<u64> {
        [5, 10, 30, 60, 300].get(self.backlight_idle_idx as usize).copied()
    }

    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/keyboard.toml")
    }

    pub fn load_in(dir: &Path) -> Self {
        let path = dir.join("keyboard.toml");
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<KeyboardPrefsConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<KeyboardPrefsConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        let _ = std::fs::create_dir_all(dir);
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Preferencias de Teclado de Malus DE\n\n";
        write_file_atomic_if_changed(
            &dir.join("keyboard.toml"),
            &format!("{header}{toml_str}"),
        )
        .map(|_| ())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            return self.save_in(parent);
        }
        Ok(())
    }
}

/// Preferencias extendidas del panel «Trackpad» (`~/.config/malus-de/trackpad.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackpadPrefsConfig {
    /// Firmeza de clic Force Touch: `0 = Ligero`, `1 = Medio`, `2 = Firme`.
    pub click_firmness_idx: u8,
    pub silent_click: bool,
    pub force_click_haptic: bool,
    /// Consultar y detectores de datos: `0 = Desactivado`, `1 = Hacer clic fuerte con 1 dedo`, `2 = Presionar con 3 dedos`.
    pub lookup_data_detectors_idx: u8,
    pub smart_zoom: bool,
    /// Cambiar de página: `0 = Desactivado`, `1 = Ir a la izquierda o la derecha con 2 dedos`, `2 = Deslizar con 3 dedos`, `3 = Deslizar con 2 o 3 dedos`.
    pub swipe_pages_idx: u8,
    pub notification_center_gesture: bool,
}

impl Default for TrackpadPrefsConfig {
    fn default() -> Self {
        Self {
            click_firmness_idx: 1,
            silent_click: false,
            force_click_haptic: true,
            lookup_data_detectors_idx: 1,
            smart_zoom: true,
            swipe_pages_idx: 1,
            notification_center_gesture: true,
        }
    }
}

impl TrackpadPrefsConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/trackpad.toml")
    }

    pub fn load_in(dir: &Path) -> Self {
        let path = dir.join("trackpad.toml");
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<TrackpadPrefsConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<TrackpadPrefsConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        let _ = std::fs::create_dir_all(dir);
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Preferencias de Trackpad de Malus DE\n\n";
        write_file_atomic_if_changed(
            &dir.join("trackpad.toml"),
            &format!("{header}{toml_str}"),
        )
        .map(|_| ())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            return self.save_in(parent);
        }
        Ok(())
    }
}

/// Preferencias extendidas del panel «Mouse» (`~/.config/malus-de/mouse.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MousePrefsConfig {
    /// Zoom inteligente (presionar dos veces con 1 dedo en superficie táctil de mouse).
    pub smart_zoom: bool,
    /// Cambiar de página: `0 = Desactivado`, `1 = 1 dedo`, `2 = 2 dedos`, `3 = 1 o 2 dedos`.
    pub swipe_pages_idx: u8,
    /// Cambiar entre apps en pantalla completa (ir a la izquierda o derecha con 2 dedos).
    pub swipe_fullscreen_apps: bool,
    /// Mission Control (presionar dos veces con 2 dedos).
    pub mission_control_double_tap: bool,
}

impl Default for MousePrefsConfig {
    fn default() -> Self {
        Self {
            smart_zoom: false,
            swipe_pages_idx: 0,
            swipe_fullscreen_apps: true,
            mission_control_double_tap: true,
        }
    }
}

impl MousePrefsConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/mouse.toml")
    }

    pub fn load_in(dir: &Path) -> Self {
        let path = dir.join("mouse.toml");
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<MousePrefsConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<MousePrefsConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        let _ = std::fs::create_dir_all(dir);
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Preferencias de Mouse de Malus DE\n\n";
        write_file_atomic_if_changed(
            &dir.join("mouse.toml"),
            &format!("{header}{toml_str}"),
        )
        .map(|_| ())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            return self.save_in(parent);
        }
        Ok(())
    }
}

/// Tamaños de papel que se pueden elegir: su clave en `printers.toml`, que es la de los controladores de
/// CUPS, y su nombre normalizado (PWG 5101.1), que entienden CUPS y GTK.
pub const PAPER_SIZES: [(&str, &str); 14] = [
    ("Letter", "na_letter_8.5x11in"),
    ("Legal", "na_legal_8.5x14in"),
    ("A4", "iso_a4_210x297mm"),
    ("A5", "iso_a5_148x210mm"),
    ("B5", "jis_b5_182x257mm"),
    ("ISOB5", "iso_b5_176x250mm"),
    ("Env10", "na_number-10_4.125x9.5in"),
    ("EnvDL", "iso_dl_110x220mm"),
    ("Tabloid", "na_ledger_11x17in"),
    ("A3", "iso_a3_297x420mm"),
    ("12x18", "na_arch-b_12x18in"),
    ("roc16k", "roc_16k_7.75x10.75in"),
    ("EnvChou3", "jpn_chou3_120x235mm"),
    ("SuperB", "na_super-b_13x19in"),
];

/// Valor de `default_printer` para «Última impresora utilizada».
pub const LAST_USED_PRINTER: &str = "last_used";

/// Preferencias del panel «Impresoras y escáneres» (`~/.config/malus-de/printers.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintersConfig {
    /// `"last_used"` («Última impresora utilizada») o el nombre exacto de una cola CUPS.
    pub default_printer: String,
    /// Clave del tamaño de papel predeterminado ([`PAPER_SIZES`]).
    pub default_paper_size: String,
}

impl Default for PrintersConfig {
    fn default() -> Self {
        Self {
            default_printer: LAST_USED_PRINTER.to_string(),
            default_paper_size: "Letter".to_string(),
        }
    }
}

impl PrintersConfig {
    /// Posición en [`PAPER_SIZES`] del papel predeterminado; Carta si la clave no está.
    pub fn paper_index(&self) -> usize {
        PAPER_SIZES.iter().position(|(key, _)| key.eq_ignore_ascii_case(&self.default_paper_size)).unwrap_or(0)
    }

    /// El papel predeterminado como lo llama GTK (`iso_a4`): el nombre normalizado sin las medidas.
    pub fn paper_name(&self) -> &'static str {
        let (_, name) = PAPER_SIZES[self.paper_index()];
        name.rsplit_once('_').map_or(name, |(name, _)| name)
    }

    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/printers.toml")
    }

    pub fn load_in(dir: &Path) -> Self {
        let path = dir.join("printers.toml");
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<PrintersConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<PrintersConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        let _ = std::fs::create_dir_all(dir);
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Preferencias de Impresoras y escáneres de Malus DE\n\n";
        write_file_atomic_if_changed(
            &dir.join("printers.toml"),
            &format!("{header}{toml_str}"),
        )
        .map(|_| ())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            return self.save_in(parent);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TilingConfig {
    pub enabled: bool,
    pub gaps: u32,
    pub default_layout: TilingLayout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TilingLayout {
    BinaryTree,
    Columns,
}

impl Default for TilingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            gaps: 12,
            default_layout: TilingLayout::BinaryTree,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkConfig {
    pub device_name: String,
    pub auto_clipboard: bool,
    pub pause_on_call: bool,
    pub sync_notifications: bool,
}

impl Default for LinkConfig {
    fn default() -> Self {
        Self {
            device_name: "Malus Linux".to_string(),
            auto_clipboard: true,
            pause_on_call: true,
            sync_notifications: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerConfig {
    pub default_profile: PowerProfile,
    pub auto_power_saver_on_low_battery: bool,
    pub low_battery_threshold: u8,
    pub reduce_effects_on_power_saver: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerProfile {
    Performance,
    Balanced,
    PowerSaver,
}

impl Default for PowerConfig {
    fn default() -> Self {
        Self {
            default_profile: PowerProfile::Balanced,
            auto_power_saver_on_low_battery: true,
            low_battery_threshold: 20,
            reduce_effects_on_power_saver: true,
        }
    }
}

impl Default for MalusConfig {
    fn default() -> Self {
        Self {
            appearance: AppearanceConfig::default(),
            dock: DockConfig::default(),
            top_bar: TopBarConfig::default(),
            input: InputConfig::default(),
            tiling: TilingConfig::default(),
            link: LinkConfig::default(),
            power: PowerConfig::default(),
            displays: DisplaysConfig::default(),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_master_scale() -> f64 {
    1.0
}

fn default_brightness() -> f64 {
    80.0
}

fn default_screen_corner_radius() -> f64 {
    32.0
}

fn default_window_corner_radius() -> f64 {
    32.0
}

/// Perfil guardado para una combinación específica de monitores conectados
/// (p. ej. `"DP-1+HDMI-A-1"` frente a `"DP-1"`), preservando disposición horizontal (`x`),
/// altura vertical (`y`), escala, resolución/Hz, monitor principal, brillo y enlace 1:1.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayTopologyProfile {
    /// Clave canónica ordenada de conectores normalizados (p. ej. `"DP-1+HDMI-A-1"`).
    pub key: String,
    #[serde(default = "default_true")]
    pub linked_physical_1to1: bool,
    #[serde(default = "default_master_scale")]
    pub master_scale: f64,
    #[serde(default)]
    pub outputs: Vec<DisplayOutputConfig>,
}

/// Configuración multi-monitor con escalado fraccionario independiente y Enlace Físico 1:1
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplaysConfig {
    /// Activa el enlace matemático 1:1 para que ventanas y textos midan los mismos milímetros físicos en todos los monitores
    #[serde(default = "default_true")]
    pub linked_physical_1to1: bool,
    /// Escala maestra aplicada al monitor principal (1.0 = 100%, 1.666667 = 166.7%, 2.0 = 200%)
    #[serde(default = "default_master_scale")]
    pub master_scale: f64,
    /// Nivel de brillo de pantalla configurado (5.0 a 100.0)
    #[serde(default = "default_brightness")]
    pub brightness: f64,
    /// Mostrar las resoluciones de pantalla en forma de lista en lugar de miniaturas visuales
    #[serde(default)]
    pub show_resolutions_as_list: bool,
    /// Radio de curvatura squircle de las esquinas del escritorio (en puntos lógicos, ej. 24.0 o 32.0). 0.0 desactiva el recorte.
    #[serde(default = "default_screen_corner_radius")]
    pub screen_corner_radius: f64,
    /// Radio de curvatura squircle de las ventanas (en puntos lógicos, ej. 32.0). 0.0 desactiva el recorte.
    #[serde(default = "default_window_corner_radius")]
    pub window_corner_radius: f64,
    /// Lista de pantallas activas actualmente conectadas
    pub outputs: Vec<DisplayOutputConfig>,
    /// Historial de perfiles por combinación de monitores conectados (recuerda disposición, escala y altura al reconectar)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved_profiles: Vec<DisplayTopologyProfile>,
    /// Memoria individual por conector (respaldo de escala/resolución/brillo si se conecta en una combinación nueva)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remembered_outputs: Vec<DisplayOutputConfig>,
}

fn default_output_brightness() -> f64 {
    100.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayOutputConfig {
    pub connector: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub refresh_rate: f64,
    #[serde(default)]
    pub modes: Vec<DisplayModeConfig>,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub primary: bool,
    /// Nivel de brillo por pantalla (5.0 a 100.0)
    #[serde(default = "default_output_brightness")]
    pub brightness: f64,
    /// Diagonal física real del panel en pulgadas (permite corregir datos genéricos de EDID)
    #[serde(default)]
    pub diagonal_inches: Option<f64>,
}

/// Indica si un conector físico corresponde a un panel integrado.
pub fn is_builtin_connector_name(connector: &str) -> bool {
    let bare = connector
        .split_once('-')
        .and_then(|(prefix, rest)| prefix.starts_with("card").then_some(rest))
        .unwrap_or(connector);
    let low = bare.to_lowercase();
    low.starts_with("edp") || low.starts_with("lvds") || low.starts_with("dsi")
}

/// Indica si `/sys/class/backlight` expone al menos un dispositivo de brillo hardware válido.
/// Cacheado en memoria (TTL 30 s) para evitar escanear sysfs en cada fotograma del compositor.
pub fn system_has_sysfs_backlight() -> bool {
    static SYSFS_BACKLIGHT_CACHE: OnceLock<Mutex<Option<(Instant, bool)>>> = OnceLock::new();
    const CACHE_TTL: Duration = Duration::from_secs(30);

    let lock = SYSFS_BACKLIGHT_CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((checked_at, cached)) = *guard {
        if checked_at.elapsed() < CACHE_TTL {
            return cached;
        }
    }

    let detected = (|| {
        let Ok(entries) = std::fs::read_dir("/sys/class/backlight") else {
            return false;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if let Ok(max_str) = std::fs::read_to_string(p.join("max_brightness")) {
                if max_str.trim().parse::<f64>().is_ok_and(|v| v > 0.0)
                    && p.join("brightness").exists()
                {
                    return true;
                }
            }
        }
        false
    })();

    *guard = Some((Instant::now(), detected));
    detected
}

/// Indica si el brillo de la salida se gestiona por backlight sysfs o por el compositor.
pub fn connector_has_hardware_backlight(connector: &str) -> bool {
    is_builtin_connector_name(connector) && system_has_sysfs_backlight()
}

/// Lee el porcentaje actual de brillo desde `/sys/class/backlight` (`5.0..=100.0`), si existe.
pub fn read_sysfs_backlight_pct() -> Option<f64> {
    let entries = std::fs::read_dir("/sys/class/backlight").ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let cur_path = path.join("brightness");
        let max_path = path.join("max_brightness");
        if let (Ok(cur_str), Ok(max_str)) = (
            std::fs::read_to_string(&cur_path),
            std::fs::read_to_string(&max_path),
        ) {
            if let (Ok(cur), Ok(max)) = (
                cur_str.trim().parse::<f64>(),
                max_str.trim().parse::<f64>(),
            ) {
                if max > 0.0 {
                    return Some((cur / max * 100.0).clamp(5.0, 100.0));
                }
            }
        }
    }
    None
}

/// Lee el brillo actual desde `/sys/class/backlight` o, en su defecto, desde `monitors.toml`.
pub fn read_hardware_or_config_brightness() -> f64 {
    if let Some(hw) = read_sysfs_backlight_pct() {
        return hw;
    }
    DisplaysConfig::load().brightness.clamp(5.0, 100.0)
}

/// Escribe un valor crudo de brillo en un dispositivo sysfs (`backlight` o `leds`),
/// usando `org.freedesktop.login1.Session.SetBrightness` vía `gdbus` cuando el usuario
/// no tiene permisos de escritura directa en `/sys/class/...`.
pub fn write_sysfs_or_logind_brightness(
    subsystem: &str,
    dev_name: &str,
    brightness_path: &std::path::Path,
    raw_value: u64,
) -> bool {
    if std::fs::write(brightness_path, raw_value.to_string()).is_ok() {
        return true;
    }
    for session_path in [
        "/org/freedesktop/login1/session/auto",
        "/org/freedesktop/login1/session/self",
    ] {
        if std::process::Command::new("gdbus")
            .args([
                "call",
                "--system",
                "--dest",
                "org.freedesktop.login1",
                "--object-path",
                session_path,
                "--method",
                "org.freedesktop.login1.Session.SetBrightness",
                subsystem,
                dev_name,
                &raw_value.to_string(),
            ])
            .output()
            .is_ok_and(|out| out.status.success())
        {
            return true;
        }
    }
    false
}

/// Aplica el porcentaje de brillo (`5.0..=100.0`) a todos los controladores en `/sys/class/backlight`
/// (vía escritura directa, `systemd-logind` SetBrightness o `brightnessctl`).
pub fn apply_hardware_backlight_pct(pct: f64) {
    let clamped = pct.clamp(5.0, 100.0);
    let mut applied_any = false;
    if let Ok(entries) = std::fs::read_dir("/sys/class/backlight") {
        for entry in entries.flatten() {
            let path = entry.path();
            let dev_name = entry.file_name().to_string_lossy().to_string();
            let cur_path = path.join("brightness");
            let max_path = path.join("max_brightness");
            if let Ok(max_str) = std::fs::read_to_string(&max_path) {
                if let Ok(max) = max_str.trim().parse::<f64>() {
                    if max > 0.0 {
                        let target = ((clamped / 100.0) * max).round().max(1.0) as u64;
                        if write_sysfs_or_logind_brightness(
                            "backlight",
                            &dev_name,
                            &cur_path,
                            target,
                        ) {
                            applied_any = true;
                        }
                    }
                }
            }
        }
    }
    if !applied_any {
        let _ = std::process::Command::new("brightnessctl")
            .args(["set", &format!("{}%", clamped.round() as u32)])
            .output();
    }
}

/// Actualiza el brillo en `DisplaysConfig` (`monitors.toml`) para todas las salidas activas y
/// dispara la actualización de hardware en un hilo en segundo plano.
pub fn set_global_and_outputs_brightness(pct: f64) {
    let clamped = pct.clamp(5.0, 100.0);
    let mut cfg = DisplaysConfig::load();
    cfg.brightness = clamped;
    for out in &mut cfg.outputs {
        out.brightness = clamped;
    }
    let _ = cfg.save();

    std::thread::spawn(move || {
        apply_hardware_backlight_pct(clamped);
    });
}

fn find_kbd_backlight_sysfs() -> Option<(String, PathBuf)> {
    let entries = std::fs::read_dir("/sys/class/leds").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.contains("kbd_backlight") {
            return Some((name, entry.path()));
        }
    }
    None
}

/// Lee el porcentaje actual (`0.0..=100.0`) de la retroiluminación de teclado si el hardware existe.
pub fn read_keyboard_backlight_pct() -> Option<f64> {
    let (_, dir) = find_kbd_backlight_sysfs()?;
    let cur = std::fs::read_to_string(dir.join("brightness"))
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()?;
    let max = std::fs::read_to_string(dir.join("max_brightness"))
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()?;
    if max <= 0.0 {
        return None;
    }
    Some((cur / max * 100.0).clamp(0.0, 100.0))
}

/// Incrementa o reduce la retroiluminación de teclado en `delta_pct` y devuelve el nuevo porcentaje.
pub fn step_keyboard_backlight_pct(delta_pct: f64) -> Option<f64> {
    let (dev_name, dir) = find_kbd_backlight_sysfs()?;
    let cur_path = dir.join("brightness");
    let cur = std::fs::read_to_string(&cur_path)
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()?;
    let max = std::fs::read_to_string(dir.join("max_brightness"))
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()?;
    if max <= 0.0 {
        return None;
    }
    let cur_pct = (cur / max * 100.0).clamp(0.0, 100.0);
    let next_pct = (cur_pct + delta_pct).clamp(0.0, 100.0);
    let mut target = ((next_pct / 100.0) * max).round() as u64;
    if delta_pct > 0.0 && target == (cur.round() as u64) && (cur.round() as u64) < (max.round() as u64) {
        target += 1;
    } else if delta_pct < 0.0 && target == (cur.round() as u64) && target > 0 {
        target -= 1;
    }
    let final_pct = (target as f64 / max * 100.0).clamp(0.0, 100.0);
    std::thread::spawn(move || {
        let _ = write_sysfs_or_logind_brightness("leds", &dev_name, &cur_path, target);
    });
    Some(final_pct)
}

/// Pone la retroiluminación del teclado en un porcentaje. No hace nada si no tiene.
pub fn set_keyboard_backlight_pct(pct: f64) {
    let Some((dev_name, dir)) = find_kbd_backlight_sysfs() else { return };
    let max = std::fs::read_to_string(dir.join("max_brightness"))
        .ok()
        .and_then(|text| text.trim().parse::<f64>().ok())
        .unwrap_or(0.0);
    let target = (pct.clamp(0.0, 100.0) / 100.0 * max).round() as u64;
    std::thread::spawn(move || {
        let _ = write_sysfs_or_logind_brightness("leds", &dev_name, &dir.join("brightness"), target);
    });
}

/// Alterna el encendido/apagado de la retroiluminación de teclado y devuelve el nuevo porcentaje.
pub fn toggle_keyboard_backlight_pct() -> Option<f64> {
    let (dev_name, dir) = find_kbd_backlight_sysfs()?;
    let cur_path = dir.join("brightness");
    let cur = std::fs::read_to_string(&cur_path)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    let max = std::fs::read_to_string(dir.join("max_brightness"))
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    if max == 0 {
        return None;
    }
    let target = if cur > 0 { 0 } else { max };
    let final_pct = (target as f64 / max as f64 * 100.0).clamp(0.0, 100.0);
    std::thread::spawn(move || {
        let _ = write_sysfs_or_logind_brightness("leds", &dev_name, &cur_path, target);
    });
    Some(final_pct)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DisplayModeConfig {
    pub width: u32,
    pub height: u32,
    pub refresh_rate: f64,
}

impl DisplayOutputConfig {
    /// Obtiene la diagonal física configurada o detectada por EDID en pulgadas, si se conoce.
    pub fn effective_diagonal(&self) -> Option<f64> {
        self.diagonal_inches.filter(|&d| d > 0.0)
    }

    /// Calcula la densidad física de píxeles por pulgada (PPI) si se conoce la diagonal real.
    pub fn ppi(&self) -> Option<f64> {
        let diag = self.effective_diagonal()?;
        let diag_px = ((self.width as f64).powi(2) + (self.height as f64).powi(2)).sqrt();
        Some(diag_px / diag)
    }

    /// Dimensiones físicas aproximadas del panel en milímetros si se conoce la diagonal real.
    pub fn physical_size_mm(&self) -> Option<(f64, f64)> {
        let ppi = self.ppi()?;
        let w_mm = (self.width as f64 / ppi) * 25.4;
        let h_mm = (self.height as f64 / ppi) * 25.4;
        Some((w_mm, h_mm))
    }

    /// Calcula una escala inicial coherente a partir de la densidad PPI detectada
    /// (tomando ~109 PPI como referencia 1x), ajustada a incrementos de 0.25 en [1.0, 2.0].
    pub fn recommended_scale(width: u32, height: u32, diagonal_inches: Option<f64>) -> f64 {
        if let Some(diag) = diagonal_inches.filter(|&d| d > 0.0) {
            let diag_px = ((width as f64).powi(2) + (height as f64).powi(2)).sqrt();
            let ppi = diag_px / diag;
            let raw = (ppi / 109.0).clamp(1.0, 2.0);
            ((raw * 4.0).round() / 4.0).clamp(1.0, 2.0)
        } else if width >= 3840 {
            2.0
        } else {
            1.0
        }
    }

    /// Resolución lógica en el espacio virtual del compositor
    pub fn logical_size(&self) -> (i32, i32) {
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        (
            (self.width as f64 / s).round() as i32,
            (self.height as f64 / s).round() as i32,
        )
    }
}

impl Default for DisplaysConfig {
    fn default() -> Self {
        Self {
            linked_physical_1to1: false,
            master_scale: 1.0,
            brightness: 100.0,
            show_resolutions_as_list: false,
            screen_corner_radius: 32.0,
            window_corner_radius: 32.0,
            outputs: Vec::new(),
            saved_profiles: Vec::new(),
            remembered_outputs: Vec::new(),
        }
    }
}

/// Radio de ventana impuesto en este proceso, por encima de `monitors.toml` (ver
/// [`DisplaysConfig::set_window_corner_radius_override`]).
static WINDOW_CORNER_RADIUS_OVERRIDE: std::sync::Mutex<Option<f64>> = std::sync::Mutex::new(None);

static WINDOW_CORNER_RADIUS_CACHE: std::sync::OnceLock<
    std::sync::Mutex<(std::time::Instant, f64)>,
> = std::sync::OnceLock::new();

impl DisplaysConfig {
    pub const DEFAULT_WINDOW_CORNER_RADIUS: f64 = 32.0;
    pub const MIN_WINDOW_CORNER_RADIUS: f64 = 0.0;
    pub const MAX_WINDOW_CORNER_RADIUS: f64 = 48.0;

    /// Devuelve el radio squircle activo de las ventanas (en puntos lógicos, `0.0..=48.0`),
    /// sincronizado con `monitors.toml` mediante una caché ligera en memoria (~150 ms) para
    /// que los modales y hojas ancladas igualen siempre la curvatura de su ventana padre.
    pub fn current_window_corner_radius() -> f64 {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};

        if let Some(radius) = *WINDOW_CORNER_RADIUS_OVERRIDE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            return radius;
        }

        let ttl = Duration::from_millis(150);
        if let Some(mutex) = WINDOW_CORNER_RADIUS_CACHE.get() {
            if let Ok(guard) = mutex.lock() {
                if guard.0.elapsed() < ttl {
                    return guard.1;
                }
            }
        }

        let radius = Self::load()
            .window_corner_radius
            .clamp(Self::MIN_WINDOW_CORNER_RADIUS, Self::MAX_WINDOW_CORNER_RADIUS);
        let now = Instant::now();
        let mutex = WINDOW_CORNER_RADIUS_CACHE.get_or_init(|| Mutex::new((now, radius)));
        if let Ok(mut guard) = mutex.lock() {
            *guard = (now, radius);
        }
        radius
    }

    /// Impone (`Some`) o retira (`None`) el radio de ventana de este proceso, sin escribir en
    /// disco: la galería de `malus-de-ui` lo usa para previsualizar radios.
    pub fn set_window_corner_radius_override(radius: Option<f64>) {
        *WINDOW_CORNER_RADIUS_OVERRIDE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = radius
            .map(|r| r.clamp(Self::MIN_WINDOW_CORNER_RADIUS, Self::MAX_WINDOW_CORNER_RADIUS));
    }

    /// Actualiza inmediatamente el radio squircle en caché (usado al guardar desde Ajustes).
    pub fn cache_window_corner_radius(radius: f64) {
        use std::sync::Mutex;
        use std::time::Instant;

        let clamped =
            radius.clamp(Self::MIN_WINDOW_CORNER_RADIUS, Self::MAX_WINDOW_CORNER_RADIUS);
        let now = Instant::now();
        let mutex = WINDOW_CORNER_RADIUS_CACHE.get_or_init(|| Mutex::new((now, clamped)));
        if let Ok(mut guard) = mutex.lock() {
            *guard = (now, clamped);
        }
    }

    /// Carga la configuración de monitores desde `~/.config/malus-de/monitors.toml`,
    /// o como fallback parsea `~/.config/monitors.xml` de GNOME.
    pub fn load() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let toml_path = PathBuf::from(&home).join(".config/malus-de/monitors.toml");
        if toml_path.exists() {
            if let Ok(content) = std::fs::read_to_string(&toml_path) {
                if let Ok(mut config) = toml::from_str::<DisplaysConfig>(&content) {
                    config.recalculate_layout();
                    return config;
                }
            }
        }

        // Fallback: intentar parsear ~/.config/monitors.xml
        let xml_path = PathBuf::from(&home).join(".config/monitors.xml");
        if xml_path.exists() {
            if let Ok(content) = std::fs::read_to_string(&xml_path) {
                if let Some(mut config) = Self::from_gnome_xml(&content) {
                    if config.linked_physical_1to1 {
                        config.apply_1to1_link();
                    } else {
                        config.recalculate_layout();
                    }
                    return config;
                }
            }
        }

        Self::default()
    }

    /// Recalcula las coordenadas lógicas X e Y de las pantallas para mantenerlas adyacentes
    /// sin huecos muertos ni solapamientos cuando cambia la escala o el orden horizontal.
    pub fn recalculate_layout(&mut self) {
        if self.outputs.is_empty() {
            return;
        }

        let primary_idx = self.outputs.iter().position(|o| o.primary).unwrap_or(0);
        for (idx, output) in self.outputs.iter_mut().enumerate() {
            output.primary = idx == primary_idx;
        }
        self.master_scale = self.outputs[primary_idx].scale;

        // Ordenar índices de izquierda a derecha según su coordenada X actual
        let mut order: Vec<usize> = (0..self.outputs.len()).collect();
        order.sort_by_key(|&idx| (self.outputs[idx].x, !self.outputs[idx].primary));

        let mut cursor_x: i32 = 0;
        for idx in order {
            self.outputs[idx].x = cursor_x;
            let (lw, _) = self.outputs[idx].logical_size();
            cursor_x += lw.max(100);
        }

        // Normalizar coordenadas verticales Y para que al menos un monitor toque el borde superior (y = 0)
        if let Some(min_y) = self.outputs.iter().map(|o| o.y).min() {
            for o in &mut self.outputs {
                o.y = (o.y - min_y).max(0);
            }
        }
    }

    /// Devuelve el preset enlazado activo (Some(1), Some(2), o None)
    pub fn current_linked_preset(&self) -> Option<u8> {
        if !self.linked_physical_1to1 || self.outputs.is_empty() {
            return None;
        }
        let primary_scale = self.outputs.iter().find(|output| output.primary)?.scale;
        if (primary_scale - 1.5).abs() < 0.015 {
            Some(1)
        } else if (primary_scale - 1.333333).abs() < 0.015 {
            Some(2)
        } else {
            None
        }
    }

    /// Sincroniza la escala proporcional 1:1 del resto de monitores que tengan PPI conocido
    /// respecto al monitor `ref_idx`. Los paneles sin diagonal conocida conservan su escala.
    fn sync_linked_scales_from(&mut self, ref_idx: usize) {
        let Some(ref_ppi) = self.outputs.get(ref_idx).and_then(|o| o.ppi()) else {
            return;
        };
        let ref_scale = self.outputs[ref_idx].scale;
        for i in 0..self.outputs.len() {
            if i == ref_idx {
                continue;
            }
            if let Some(i_ppi) = self.outputs[i].ppi() {
                let linked = (ref_scale * (i_ppi / ref_ppi)).clamp(0.75, 3.0);
                self.outputs[i].scale = (linked * 10000.0).round() / 10000.0;
            }
        }
    }

    /// Aplica un preset de escala enlazada a partir de la pantalla principal.
    pub fn apply_linked_preset(&mut self, preset: u8) {
        let scale = match preset {
            1 => 1.5,
            2 => 1.333333,
            _ => return,
        };
        self.linked_physical_1to1 = true;
        self.master_scale = scale;
        if self.outputs.is_empty() {
            return;
        }
        let primary_idx = self
            .outputs
            .iter()
            .position(|output| output.primary)
            .unwrap_or(0);
        self.outputs[primary_idx].scale = scale;
        self.sync_linked_scales_from(primary_idx);
        self.recalculate_layout();
    }

    /// Aplica el enlace físico 1:1 sincronizando la escala de todos los monitores
    /// según su densidad de píxeles (PPI) real respecto al monitor primario.
    pub fn apply_1to1_link(&mut self) {
        if !self.linked_physical_1to1 || self.outputs.is_empty() {
            self.recalculate_layout();
            return;
        }

        // Si ya coincide con un preset, mantenerlo exacto
        if let Some(preset) = self.current_linked_preset() {
            self.apply_linked_preset(preset);
            return;
        }

        let primary_idx = self.outputs.iter().position(|o| o.primary).unwrap_or(0);
        let primary_scale = self.master_scale.clamp(0.75, 3.0);
        self.master_scale = (primary_scale * 10000.0).round() / 10000.0;
        self.outputs[primary_idx].scale = self.master_scale;
        self.sync_linked_scales_from(primary_idx);
        self.recalculate_layout();
    }

    /// Actualiza la escala maestra unificada y recalcula ambas pantallas 1:1
    pub fn set_master_scale(&mut self, new_scale: f64) {
        let clamped = (new_scale.clamp(0.75, 3.0) * 10000.0).round() / 10000.0;
        self.master_scale = clamped;
        if self.linked_physical_1to1 {
            self.apply_1to1_link();
        } else {
            if let Some(p) = self.outputs.iter_mut().find(|o| o.primary) {
                p.scale = clamped;
            }
            self.recalculate_layout();
        }
    }

    /// Ajusta la escala de una pantalla específica por su índice.
    /// Si `linked_physical_1to1` está activo, ajusta proporcionalmente todas las demás pantallas según su PPI.
    pub fn set_output_scale(&mut self, output_idx: usize, new_scale: f64) {
        if output_idx >= self.outputs.len() {
            return;
        }
        let clamped = (new_scale.clamp(0.75, 3.0) * 10000.0).round() / 10000.0;
        self.outputs[output_idx].scale = clamped;

        if self.linked_physical_1to1 {
            self.sync_linked_scales_from(output_idx);
            let primary_idx = self.outputs.iter().position(|o| o.primary).unwrap_or(0);
            self.master_scale = self.outputs[primary_idx].scale;
        } else if self.outputs[output_idx].primary {
            self.master_scale = clamped;
        }

        self.recalculate_layout();
    }

    /// Ajusta una pantalla sin modificar la escala de las demás.
    pub fn set_output_scale_independent(&mut self, output_idx: usize, new_scale: f64) {
        if output_idx >= self.outputs.len() {
            return;
        }
        self.linked_physical_1to1 = false;
        self.set_output_scale(output_idx, new_scale);
    }

    /// Intercambia el orden horizontal (Izquierda <-> Derecha) de los monitores
    pub fn swap_horizontal_order(&mut self) {
        if self.outputs.len() < 2 {
            return;
        }
        let mut order: Vec<usize> = (0..self.outputs.len()).collect();
        order.sort_by_key(|&idx| (self.outputs[idx].x, !self.outputs[idx].primary));
        order.reverse();

        let mut cursor_x = 0;
        for idx in order {
            self.outputs[idx].x = cursor_x;
            let (lw, _) = self.outputs[idx].logical_size();
            cursor_x += lw.max(100);
        }
    }

    /// Aplica un modo de alineación vertical entre las pantallas ("top", "center", "bottom", "desk")
    pub fn set_vertical_alignment(&mut self, mode: &str) {
        if self.outputs.is_empty() {
            return;
        }
        let max_h = self
            .outputs
            .iter()
            .map(|o| o.logical_size().1)
            .max()
            .unwrap_or(1080);

        match mode {
            "top" => {
                for o in &mut self.outputs {
                    o.y = 0;
                }
            }
            "center" => {
                for o in &mut self.outputs {
                    let (_, lh) = o.logical_size();
                    o.y = ((max_h - lh) / 2).max(0);
                }
            }
            "bottom" => {
                for o in &mut self.outputs {
                    let (_, lh) = o.logical_size();
                    o.y = (max_h - lh).max(0);
                }
            }
            "desk" => {
                for (i, o) in self.outputs.iter_mut().enumerate() {
                    if o.primary || i == 0 {
                        o.y = 519;
                    } else {
                        o.y = 0;
                    }
                }
            }
            _ => {}
        }
        self.recalculate_layout();
    }

    /// Desplaza verticalmente un monitor específico en `delta_y` píxeles lógicos
    pub fn adjust_vertical_offset(&mut self, output_idx: usize, delta_y: i32) {
        if output_idx >= self.outputs.len() {
            return;
        }
        self.outputs[output_idx].y += delta_y;
        if let Some(min_y) = self.outputs.iter().map(|o| o.y).min() {
            for o in &mut self.outputs {
                o.y = (o.y - min_y).clamp(0, 4320);
            }
        }
    }

    /// Define qué monitor es la pantalla principal
    pub fn set_primary_output(&mut self, primary_idx: usize) {
        if primary_idx >= self.outputs.len() {
            return;
        }
        for (i, o) in self.outputs.iter_mut().enumerate() {
            o.primary = i == primary_idx;
        }
        self.master_scale = self.outputs[primary_idx].scale;
        if self.linked_physical_1to1 {
            self.apply_1to1_link();
        } else {
            self.recalculate_layout();
        }
    }

    /// Guarda la configuración actual en `$HOME/.config/malus-de/monitors.toml`
    /// Normaliza el nombre de conector DRM quitando prefijos como `card0-` o `card1-`.
    pub fn normalize_connector_name(connector: &str) -> &str {
        if let Some((prefix, rest)) = connector.split_once('-') {
            if let Some(num) = prefix.strip_prefix("card") {
                if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
                    return rest;
                }
            }
        }
        connector
    }

    /// Calcula una clave canónica determinista para un conjunto de conectores (p. ej. `"DP-1+HDMI-A-1"`).
    pub fn topology_key<'a>(connectors: impl IntoIterator<Item = &'a str>) -> String {
        let mut names: Vec<&'a str> = connectors
            .into_iter()
            .map(Self::normalize_connector_name)
            .filter(|s| !s.is_empty())
            .collect();
        names.sort_unstable();
        names.dedup();
        names.join("+")
    }

    /// Guarda una instantánea compacta (sin lista redundante de modos hardware) de la topología
    /// actualmente activa en `saved_profiles` y de cada pantalla en `remembered_outputs`.
    pub fn snapshot_current_profile(&mut self) {
        if self.outputs.is_empty() {
            return;
        }
        let key = Self::topology_key(self.outputs.iter().map(|o| o.connector.as_str()));
        if key.is_empty() {
            return;
        }

        let compact_outputs: Vec<DisplayOutputConfig> = self
            .outputs
            .iter()
            .map(|o| {
                let mut c = o.clone();
                c.modes.clear();
                c
            })
            .collect();

        let profile = DisplayTopologyProfile {
            key: key.clone(),
            linked_physical_1to1: self.linked_physical_1to1,
            master_scale: self.master_scale,
            outputs: compact_outputs.clone(),
        };

        if let Some(existing) = self.saved_profiles.iter_mut().find(|p| p.key == key) {
            *existing = profile;
        } else {
            self.saved_profiles.push(profile);
            const MAX_PROFILES: usize = 16;
            if self.saved_profiles.len() > MAX_PROFILES {
                let excess = self.saved_profiles.len() - MAX_PROFILES;
                self.saved_profiles.drain(0..excess);
            }
        }

        for out in compact_outputs {
            let norm = Self::normalize_connector_name(&out.connector).to_string();
            if let Some(existing) = self
                .remembered_outputs
                .iter_mut()
                .find(|o| Self::normalize_connector_name(&o.connector).eq_ignore_ascii_case(&norm))
            {
                *existing = out;
            } else {
                self.remembered_outputs.push(out);
                const MAX_REMEMBERED: usize = 16;
                if self.remembered_outputs.len() > MAX_REMEMBERED {
                    let excess = self.remembered_outputs.len() - MAX_REMEMBERED;
                    self.remembered_outputs.drain(0..excess);
                }
            }
        }
    }

    /// Busca un perfil guardado para la clave de topología exacta (p. ej. `"DP-1+HDMI-A-1"`).
    pub fn find_topology_profile(&self, key: &str) -> Option<&DisplayTopologyProfile> {
        self.saved_profiles.iter().find(|p| p.key == key)
    }

    /// Busca la última configuración recordada de un conector individual (respaldo si cambia la combinación).
    pub fn find_remembered_output(&self, connector: &str) -> Option<&DisplayOutputConfig> {
        let norm = Self::normalize_connector_name(connector);
        self.remembered_outputs
            .iter()
            .find(|o| Self::normalize_connector_name(&o.connector).eq_ignore_ascii_case(norm))
    }

    pub fn save(&self) -> std::io::Result<()> {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let toml_path = PathBuf::from(&home).join(".config/malus-de/monitors.toml");
        if let Some(parent) = toml_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut persisted = self.clone();
        persisted.snapshot_current_profile();
        let toml_str = toml::to_string_pretty(&persisted)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración de Pantallas y Monitores para Malus DE\n# Soporte nativo para múltiples pantallas 4K con Enlace Físico 1:1.\n\n";
        std::fs::write(toml_path, format!("{}{}", header, toml_str))?;
        Self::cache_window_corner_radius(self.window_corner_radius);
        Ok(())
    }

    /// Parsea la configuración de pantallas desde el formato XML de GNOME
    pub fn from_gnome_xml(xml: &str) -> Option<Self> {
        let config_blocks: Vec<&str> = xml.split("<configuration>").collect();
        let active_block = config_blocks.last()?;
        let parts: Vec<&str> = active_block.split("<logicalmonitor>").collect();
        if parts.len() <= 1 {
            return None;
        }

        let mut outputs = Vec::new();
        let mut master_scale = 1.666667;

        for part in &parts[1..] {
            let x = extract_tag_value(part, "x")
                .and_then(|v| v.parse::<i32>().ok())
                .unwrap_or(0);
            let y = extract_tag_value(part, "y")
                .and_then(|v| v.parse::<i32>().ok())
                .unwrap_or(0);
            let scale = extract_tag_value(part, "scale")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(1.0);
            let primary = extract_tag_value(part, "primary")
                .map(|v| v == "yes")
                .unwrap_or(false);
            let connector =
                extract_tag_value(part, "connector").unwrap_or_else(|| "default".to_string());
            let product = extract_tag_value(part, "product").unwrap_or_else(|| connector.clone());
            let width = extract_tag_value(part, "width")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(3840);
            let height = extract_tag_value(part, "height")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(2160);
            let rate = extract_tag_value(part, "rate")
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(60.0);

            // No inferir pulgadas por marca/modelo (evita tratar portátiles o paneles desconocidos como 27").
            // DRM/EDID rellenará `diagonal_inches` al inicializar la salida física.
            let diagonal_inches = None;

            if primary {
                master_scale = scale;
            }

            outputs.push(DisplayOutputConfig {
                connector,
                name: product,
                width,
                height,
                refresh_rate: rate,
                modes: vec![DisplayModeConfig {
                    width,
                    height,
                    refresh_rate: rate,
                }],
                x,
                y,
                scale,
                primary,
                brightness: 100.0,
                diagonal_inches,
            });
        }

        if outputs.is_empty() {
            None
        } else {
            let mut cfg = DisplaysConfig {
                linked_physical_1to1: true,
                master_scale,
                brightness: 80.0,
                show_resolutions_as_list: false,
                screen_corner_radius: 32.0,
                window_corner_radius: 32.0,
                outputs,
                saved_profiles: Vec::new(),
                remembered_outputs: Vec::new(),
            };
            cfg.apply_1to1_link();
            Some(cfg)
        }
    }

    /// Busca la configuración de un monitor por nombre de conector (p. ej. "DP-1" o "HDMI-A-1")
    pub fn find_for_connector(&self, connector: &str) -> Option<&DisplayOutputConfig> {
        let norm = Self::normalize_connector_name(connector);
        self.outputs
            .iter()
            .find(|o| Self::normalize_connector_name(&o.connector).eq_ignore_ascii_case(norm))
    }

    /// Devuelve la configuración del monitor marcado como principal (`primary = true`),
    /// o la primera salida disponible si ninguna está marcada.
    pub fn primary_output(&self) -> Option<&DisplayOutputConfig> {
        self.outputs
            .iter()
            .find(|o| o.primary)
            .or_else(|| self.outputs.first())
    }
}

impl DisplayOutputConfig {
    /// Comprueba si un monitor GDK coincide con esta salida por conector, modelo, descripción o geometría.
    pub fn matches_monitor_identity(
        &self,
        connector: Option<&str>,
        model: Option<&str>,
        description: Option<&str>,
        x: i32,
        y: i32,
    ) -> bool {
        if let Some(conn) = connector.map(str::trim).filter(|c| !c.is_empty()) {
            let norm = conn
                .trim_start_matches("card1-")
                .trim_start_matches("card0-");
            let self_norm = self
                .connector
                .trim_start_matches("card1-")
                .trim_start_matches("card0-");
            if !self_norm.is_empty() {
                return self_norm.eq_ignore_ascii_case(norm);
            }
        }
        if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) {
            if (!self.name.is_empty() && m == self.name)
                || (!self.connector.is_empty() && m == self.connector)
            {
                return true;
            }
        }
        if let Some(d) = description.map(str::trim).filter(|d| !d.is_empty()) {
            if (!self.name.is_empty() && d.contains(&self.name))
                || (!self.connector.is_empty() && d.contains(&self.connector))
            {
                return true;
            }
        }
        x == self.x && y == self.y
    }
}

fn extract_tag_value(xml_snippet: &str, tag: &str) -> Option<String> {
    let open_tag = format!("<{}>", tag);
    let close_tag = format!("</{}>", tag);
    let start = xml_snippet.find(&open_tag)? + open_tag.len();
    let end = xml_snippet[start..].find(&close_tag)? + start;
    Some(xml_snippet[start..end].trim().to_string())
}

fn default_canopy_clipboard_minutes() -> u64 {
    480
}

/// Configuración del buscador rápido **Canopy** (`~/.config/malus-de/canopy.toml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CanopyConfig {
    #[serde(default = "default_true")]
    pub show_apps: bool,
    #[serde(default = "default_true")]
    pub show_files: bool,
    #[serde(default = "default_true")]
    pub show_folders: bool,
    #[serde(default = "default_true")]
    pub show_clipboard: bool,
    /// Tiempo que el historial del portapapeles permanece disponible en Canopy (minutos: 30, 480 o 10080).
    #[serde(default = "default_canopy_clipboard_minutes")]
    pub clipboard_retention_minutes: u64,
}

impl Default for CanopyConfig {
    fn default() -> Self {
        Self {
            show_apps: true,
            show_files: true,
            show_folders: true,
            show_clipboard: true,
            clipboard_retention_minutes: default_canopy_clipboard_minutes(),
        }
    }
}

impl CanopyConfig {
    pub fn config_path() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let p = PathBuf::from(&xdg);
            if p.file_name().is_some_and(|n| n == "malus-de") {
                return p.join("canopy.toml");
            }
            return p.join("malus-de").join("canopy.toml");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/canopy.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(parsed) = toml::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        let raw = toml::to_string_pretty(self).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
        })?;
        write_file_atomic_if_changed(&path, &raw)?;
        Ok(())
    }

    /// Borra el archivo persistido del historial del portapapeles de Malus DE.
    pub fn clear_clipboard_history() -> std::io::Result<()> {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
                PathBuf::from(home).join(".local/share")
            });
        let history_path = data_home.join("malus-de/clipboard-history.dat");
        match std::fs::remove_file(history_path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        }
    }
}

/// Cuándo mostrar el texto de vista previa en las notificaciones.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum NotificationPreviewMode {
    Always,
    #[default]
    WhenUnlocked,
    Never,
}

/// Estilo de alerta de notificación por aplicación.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum NotificationAlertStyle {
    None,
    #[default]
    Banners,
    Alerts,
}

/// Preferencias de notificación por aplicación.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppNotificationRule {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub style: NotificationAlertStyle,
    #[serde(default = "default_true")]
    pub sound: bool,
    /// Muestra el contador rojo (globo push) en el ícono de la aplicación en el Dock.
    #[serde(default = "default_true")]
    pub badge_icon: bool,
    /// `None` hereda la opción global `preview_mode`.
    #[serde(default)]
    pub preview_override: Option<NotificationPreviewMode>,
}

impl Default for AppNotificationRule {
    fn default() -> Self {
        Self {
            enabled: true,
            style: NotificationAlertStyle::Banners,
            sound: true,
            badge_icon: true,
            preview_override: None,
        }
    }
}

impl AppNotificationRule {
    /// Resumen compacto estilo macOS (ej. «Tiras, Sonidos, Globos» o «Desactivadas»).
    pub fn summary_label(&self) -> String {
        if !self.enabled {
            return crate::i18n::t("config_ui.notif_disabled").to_string();
        }
        let mut parts = Vec::new();
        match self.style {
            NotificationAlertStyle::None => {}
            NotificationAlertStyle::Banners => parts.push(crate::i18n::t("config_ui.notif_banners")),
            NotificationAlertStyle::Alerts => parts.push(crate::i18n::t("config_ui.notif_alerts")),
        }
        if self.sound {
            parts.push(crate::i18n::t("config_ui.notif_sounds"));
        }
        if self.badge_icon {
            parts.push(crate::i18n::t("config_ui.notif_badges"));
        }
        if parts.is_empty() {
            crate::i18n::t("config_ui.notif_silent").to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// Opacidad de fondo predeterminada de las notificaciones (independiente del deslizador global).
pub const DEFAULT_NOTIFICATIONS_BACKGROUND_OPACITY: f32 = 0.475;

/// Intensidad óptica predeterminada del lente de refracción Liquid Glass en notificaciones (`0.10..=1.50`).
pub const DEFAULT_NOTIFICATIONS_REFRACTION_INTENSITY: f32 = 0.65;

/// Configuración de Notificaciones de Malus DE (`~/.config/malus-de/notifications.toml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NotificationsConfig {
    pub preview_mode: NotificationPreviewMode,
    pub background_opacity: f32,
    pub blur_enabled: bool,
    pub refraction_enabled: bool,
    pub refraction_intensity: f32,
    pub app_rules: std::collections::BTreeMap<String, AppNotificationRule>,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Self {
            preview_mode: NotificationPreviewMode::default(),
            background_opacity: DEFAULT_NOTIFICATIONS_BACKGROUND_OPACITY,
            blur_enabled: false,
            refraction_enabled: true,
            refraction_intensity: DEFAULT_NOTIFICATIONS_REFRACTION_INTENSITY,
            app_rules: std::collections::BTreeMap::new(),
        }
    }
}

impl NotificationsConfig {
    /// Opacidad del color de fondo de las notificaciones (`0.0` = totalmente transparente, `0.95` = casi sólido).
    pub fn clamped_background_opacity(&self) -> f32 {
        self.background_opacity.clamp(0.0, 0.95)
    }

    /// Indica si el fondo esmerilado clásico está activo (excluyente con `refraction_enabled`).
    pub fn effective_blur_enabled(&self) -> bool {
        self.blur_enabled && !self.refraction_enabled
    }

    /// Indica si la capa de refracción de luz Liquid Glass está activa (excluyente con el blur clásico).
    pub fn effective_refraction_enabled(&self) -> bool {
        self.refraction_enabled
    }

    /// Intensidad calibrada del lente de refracción (`0.10` = sutil, `0.65` = equilibrado, `1.50` = fuerte).
    pub fn clamped_refraction_intensity(&self) -> f32 {
        self.refraction_intensity.clamp(0.10, 1.50)
    }
    pub fn config_path() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let p = PathBuf::from(&xdg);
            if p.file_name().is_some_and(|n| n == "malus-de") {
                return p.join("notifications.toml");
            }
            return p.join("malus-de").join("notifications.toml");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/notifications.toml")
    }

    pub fn normalize_app_key(app_name: &str) -> String {
        app_name.trim().to_ascii_lowercase()
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(parsed) = toml::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        let raw = toml::to_string_pretty(self).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
        })?;
        write_file_atomic_if_changed(&path, &raw)?;
        Ok(())
    }

    pub fn rule_for_app(&self, app_name: &str) -> AppNotificationRule {
        let key = Self::normalize_app_key(app_name);
        if let Some(rule) = self.app_rules.get(&key) {
            return rule.clone();
        }
        self.app_rules
            .iter()
            .find(|(k, _)| !k.is_empty() && (key.contains(k.as_str()) || k.contains(key.as_str())))
            .map(|(_, r)| r.clone())
            .unwrap_or_default()
    }

    pub fn set_rule_for_app(&mut self, app_name: &str, rule: AppNotificationRule) {
        let key = Self::normalize_app_key(app_name);
        if !key.is_empty() {
            self.app_rules.insert(key, rule);
        }
    }

    pub fn effective_preview_mode(&self, app_name: &str) -> NotificationPreviewMode {
        self.rule_for_app(app_name)
            .preview_override
            .unwrap_or(self.preview_mode)
    }
}

fn default_focus_start_hour() -> u8 {
    22
}

fn default_focus_end_hour() -> u8 {
    7
}

fn default_true_flag() -> bool {
    true
}

/// Horario automático opcional para un modo de Enfoque (soporta franjas nocturnas como 22:00 → 07:00).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FocusSchedule {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_focus_start_hour")]
    pub start_hour: u8,
    #[serde(default)]
    pub start_minute: u8,
    #[serde(default = "default_focus_end_hour")]
    pub end_hour: u8,
    #[serde(default)]
    pub end_minute: u8,
}

impl Default for FocusSchedule {
    fn default() -> Self {
        Self {
            enabled: false,
            start_hour: 22,
            start_minute: 0,
            end_hour: 7,
            end_minute: 0,
        }
    }
}

impl FocusSchedule {
    pub fn is_active_at(&self, hour: u8, minute: u8) -> bool {
        if !self.enabled {
            return false;
        }
        let now = u16::from(hour.min(23)) * 60 + u16::from(minute.min(59));
        let start = u16::from(self.start_hour.min(23)) * 60 + u16::from(self.start_minute.min(59));
        let end = u16::from(self.end_hour.min(23)) * 60 + u16::from(self.end_minute.min(59));
        if start == end {
            return true;
        }
        if start < end {
            now >= start && now < end
        } else {
            now >= start || now < end
        }
    }

    pub fn summary_label(&self) -> String {
        format!(
            "{:02}:{:02} – {:02}:{:02}",
            self.start_hour.min(23),
            self.start_minute.min(59),
            self.end_hour.min(23),
            self.end_minute.min(59)
        )
    }
}

/// Configuración de un perfil de Enfoque individual (ej. «No molestar», «Menos interrupciones» o personalizado).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FocusModeConfig {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub color: String,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default = "default_true_flag")]
    pub allow_urgent: bool,
    #[serde(default)]
    pub silence_badges: bool,
    #[serde(default)]
    pub dim_lock_screen: bool,
    #[serde(default)]
    pub allowed_apps: Vec<String>,
    #[serde(default)]
    pub schedule: FocusSchedule,
}

impl FocusModeConfig {
    pub fn default_modes() -> Vec<Self> {
        vec![
            Self {
                id: "do-not-disturb".to_string(),
                name: crate::i18n::t("config_ui.focus_dnd").to_string(),
                icon: "weather-clear-night-symbolic".to_string(),
                color: "indigo".to_string(),
                builtin: true,
                allow_urgent: false,
                silence_badges: false,
                dim_lock_screen: false,
                allowed_apps: Vec::new(),
                schedule: FocusSchedule::default(),
            },
            Self {
                id: "reduce-interruptions".to_string(),
                name: crate::i18n::t("config_ui.focus_reduce_interruptions").to_string(),
                icon: "starred-symbolic".to_string(),
                color: "purple".to_string(),
                builtin: true,
                allow_urgent: true,
                silence_badges: false,
                dim_lock_screen: false,
                allowed_apps: Vec::new(),
                schedule: FocusSchedule::default(),
            },
        ]
    }

    /// Devuelve el nombre visible localizado para los modos integrados o el nombre personalizado.
    pub fn display_name(&self) -> &str {
        match self.id.as_str() {
            "do-not-disturb" => crate::i18n::t("config_ui.focus_dnd"),
            "reduce-interruptions" => crate::i18n::t("config_ui.focus_reduce_interruptions"),
            _ => self.name.as_str(),
        }
    }

    pub fn allows_app(&self, app_name: &str, desktop_entry: &str) -> bool {
        let name_key = NotificationsConfig::normalize_app_key(app_name);
        let entry_key = NotificationsConfig::normalize_app_key(desktop_entry);
        self.allowed_apps.iter().any(|allowed| {
            let a = NotificationsConfig::normalize_app_key(allowed);
            if a.is_empty() {
                return false;
            }
            (!name_key.is_empty() && (name_key == a || name_key.contains(&a) || a.contains(&name_key)))
                || (!entry_key.is_empty()
                    && (entry_key == a || entry_key.contains(&a) || a.contains(&entry_key)))
        })
    }
}

/// Configuración global de Enfoque de Malus DE (`~/.config/malus-de/focus.toml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FocusConfig {
    #[serde(default)]
    pub active_focus_id: Option<String>,
    /// Hasta cuándo dura `active_focus_id` (segundos Unix); sin valor, hasta que se apague.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_until: Option<i64>,
    #[serde(default = "default_true_flag")]
    pub share_across_devices: bool,
    #[serde(default = "default_true_flag")]
    pub share_focus_status: bool,
    #[serde(default = "FocusModeConfig::default_modes")]
    pub modes: Vec<FocusModeConfig>,
}

impl Default for FocusConfig {
    fn default() -> Self {
        Self {
            active_focus_id: None,
            active_until: None,
            share_across_devices: true,
            share_focus_status: true,
            modes: FocusModeConfig::default_modes(),
        }
    }
}

fn unix_now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Próxima vez que el reloj local marque `hour`:00, en segundos Unix.
pub fn next_local_hour_unix(hour: u8) -> i64 {
    let now = unix_now_secs();
    unsafe {
        let t = now as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return now + 3600;
        }
        (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) = (hour as i32, 0, 0, -1);
        let at = libc::mktime(&mut tm) as i64;
        if at > now {
            return at;
        }
        tm.tm_mday += 1;
        tm.tm_isdst = -1;
        libc::mktime(&mut tm) as i64
    }
}

fn current_local_hour_minute() -> (u8, u8) {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if !libc::localtime_r(&now, &mut tm).is_null() {
            return (
                tm.tm_hour.clamp(0, 23) as u8,
                tm.tm_min.clamp(0, 59) as u8,
            );
        }
    }
    (0, 0)
}

impl FocusConfig {
    pub fn config_path() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let p = PathBuf::from(&xdg);
            if p.file_name().is_some_and(|n| n == "malus-de") {
                return p.join("focus.toml");
            }
            return p.join("malus-de").join("focus.toml");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/focus.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(mut parsed) = toml::from_str::<Self>(&raw) {
                parsed.ensure_builtin_modes();
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        let raw = toml::to_string_pretty(self).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
        })?;
        write_file_atomic_if_changed(&path, &raw)?;
        Ok(())
    }

    pub fn ensure_builtin_modes(&mut self) {
        for builtin in FocusModeConfig::default_modes() {
            if !self.modes.iter().any(|m| m.id == builtin.id) {
                self.modes.insert(0, builtin);
            }
        }
    }

    pub fn mode_by_id(&self, id: &str) -> Option<&FocusModeConfig> {
        self.modes.iter().find(|m| m.id == id)
    }

    pub fn mode_by_id_mut(&mut self, id: &str) -> Option<&mut FocusModeConfig> {
        self.modes.iter_mut().find(|m| m.id == id)
    }

    pub fn active_mode_at(&self, hour: u8, minute: u8) -> Option<&FocusModeConfig> {
        let expired = self.active_until.is_some_and(|until| until <= unix_now_secs());
        if let Some(id) = self.active_focus_id.as_deref().filter(|_| !expired) {
            if let Some(mode) = self.mode_by_id(id) {
                return Some(mode);
            }
        }
        self.modes
            .iter()
            .find(|m| m.schedule.is_active_at(hour, minute))
    }

    pub fn active_mode_now(&self) -> Option<&FocusModeConfig> {
        let (hour, minute) = current_local_hour_minute();
        self.active_mode_at(hour, minute)
    }

    pub fn is_active_now(&self) -> bool {
        self.active_mode_now().is_some()
    }

    /// Devuelve `(silenciar_banner_y_sonido, silenciar_globo_en_dock)` para la hora dada.
    pub fn should_silence_notification_at(
        &self,
        app_name: &str,
        desktop_entry: &str,
        urgency: u8,
        hour: u8,
        minute: u8,
    ) -> (bool, bool) {
        let Some(mode) = self.active_mode_at(hour, minute) else {
            return (false, false);
        };
        if mode.allow_urgent && urgency >= 2 {
            return (false, false);
        }
        if mode.allows_app(app_name, desktop_entry) {
            return (false, false);
        }
        (true, mode.silence_badges)
    }

    pub fn should_silence_notification(
        &self,
        app_name: &str,
        desktop_entry: &str,
        urgency: u8,
    ) -> (bool, bool) {
        let (hour, minute) = current_local_hour_minute();
        self.should_silence_notification_at(app_name, desktop_entry, urgency, hour, minute)
    }

    pub fn add_custom_mode(&mut self, name: &str, icon: &str, color: &str) -> String {
        let clean_name = name.trim();
        let display_name = if clean_name.is_empty() {
            crate::i18n::t("config_ui.focus_custom")
        } else {
            clean_name
        };
        let base_slug: String = display_name
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        let slug_root = if base_slug.is_empty() {
            "custom".to_string()
        } else {
            base_slug
        };
        let mut candidate = slug_root.clone();
        let mut counter = 2usize;
        while self.modes.iter().any(|m| m.id == candidate) {
            candidate = format!("{slug_root}-{counter}");
            counter += 1;
        }
        self.modes.push(FocusModeConfig {
            id: candidate.clone(),
            name: display_name.to_string(),
            icon: icon.to_string(),
            color: color.to_string(),
            builtin: false,
            allow_urgent: true,
            silence_badges: false,
            dim_lock_screen: false,
            allowed_apps: Vec::new(),
            schedule: FocusSchedule::default(),
        });
        candidate
    }

    pub fn remove_custom_mode(&mut self, id: &str) -> bool {
        let Some(pos) = self.modes.iter().position(|m| m.id == id && !m.builtin) else {
            return false;
        };
        self.modes.remove(pos);
        if self.active_focus_id.as_deref() == Some(id) {
            self.active_focus_id = None;
        }
        true
    }
}

/// Configuración e historial local de Tiempo en pantalla (`~/.config/malus-de/screentime.toml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScreenTimeConfig {
    #[serde(default = "default_true_flag")]
    pub activity_tracking: bool,
    #[serde(default = "default_true_flag")]
    pub share_across_devices: bool,
    #[serde(default)]
    pub passcode_hash: Option<String>,
    #[serde(default)]
    pub always_allowed_apps: Vec<String>,
    #[serde(default)]
    pub blocked_apps: Vec<String>,
    #[serde(default)]
    pub schedule_enabled: bool,
    #[serde(default)]
    pub schedule_start_hour: u8,
    #[serde(default)]
    pub schedule_start_minute: u8,
    #[serde(default = "default_screentime_end_hour")]
    pub schedule_end_hour: u8,
    #[serde(default = "default_screentime_end_minute")]
    pub schedule_end_minute: u8,
    /// `0` = Sin límite; `1..=23` = Hasta N horas diarias para "Todo".
    #[serde(default)]
    pub all_limit_hours: u8,
    #[serde(default = "default_true_flag")]
    pub adjust_to_schedule: bool,
    #[serde(default)]
    pub content_restrictions_enabled: bool,
    #[serde(default)]
    pub communication_safety_enabled: bool,
    #[serde(default)]
    pub improve_communication_safety: bool,
    /// Minutos de uso registrados por fecha `YYYY-MM-DD`.
    #[serde(default)]
    pub daily_minutes: std::collections::BTreeMap<String, u32>,
}

fn default_screentime_end_hour() -> u8 {
    23
}

fn default_screentime_end_minute() -> u8 {
    59
}

impl Default for ScreenTimeConfig {
    fn default() -> Self {
        Self {
            activity_tracking: true,
            share_across_devices: true,
            passcode_hash: None,
            always_allowed_apps: Vec::new(),
            blocked_apps: Vec::new(),
            schedule_enabled: false,
            schedule_start_hour: 0,
            schedule_start_minute: 0,
            schedule_end_hour: 23,
            schedule_end_minute: 59,
            all_limit_hours: 0,
            adjust_to_schedule: true,
            content_restrictions_enabled: false,
            communication_safety_enabled: false,
            improve_communication_safety: false,
            daily_minutes: std::collections::BTreeMap::new(),
        }
    }
}

fn local_date_key_with_offset_days(offset_days: i64) -> (String, &'static str) {
    const DAY_KEYS: [&str; 7] = [
        "config_ui.day_sun",
        "config_ui.day_mon",
        "config_ui.day_tue",
        "config_ui.day_wed",
        "config_ui.day_thu",
        "config_ui.day_fri",
        "config_ui.day_sat",
    ];
    unsafe {
        let now = libc::time(std::ptr::null_mut()) + offset_days * 86_400;
        let mut tm: libc::tm = std::mem::zeroed();
        if !libc::localtime_r(&now, &mut tm).is_null() {
            let year = tm.tm_year + 1900;
            let month = (tm.tm_mon + 1).clamp(1, 12);
            let day = tm.tm_mday.clamp(1, 31);
            let wday = (tm.tm_wday as usize) % 7;
            return (
                format!("{year:04}-{month:02}-{day:02}"),
                crate::i18n::t(DAY_KEYS[wday]),
            );
        }
    }
    ("1970-01-01".to_string(), crate::i18n::t("config_ui.day_mon"))
}

fn system_uptime_minutes() -> u32 {
    if let Ok(raw) = std::fs::read_to_string("/proc/uptime") {
        if let Some(first) = raw.split_whitespace().next() {
            if let Ok(secs) = first.parse::<f64>() {
                return ((secs / 60.0).floor().max(0.0) as u32).min(24 * 60);
            }
        }
    }
    0
}

fn hash_passcode_fnv1a(pin: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in pin.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

impl ScreenTimeConfig {
    pub fn config_path() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let p = PathBuf::from(&xdg);
            if p.file_name().is_some_and(|n| n == "malus-de") {
                return p.join("screentime.toml");
            }
            return p.join("malus-de").join("screentime.toml");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/screentime.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(parsed) = toml::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        let raw = toml::to_string_pretty(self).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
        })?;
        write_file_atomic_if_changed(&path, &raw)?;
        Ok(())
    }

    /// Actualiza los minutos de hoy usando el tiempo activo del sistema (acotado al día actual)
    /// si el registro de actividad está habilitado.
    pub fn sync_today_from_uptime(&mut self) {
        if !self.activity_tracking {
            return;
        }
        let (today_key, _) = local_date_key_with_offset_days(0);
        let up_mins = system_uptime_minutes();
        let entry = self.daily_minutes.entry(today_key).or_insert(0);
        if up_mins > *entry {
            *entry = up_mins;
        }
    }

    /// Devuelve 7 pares `(letra_dia, minutos)` de los últimos 7 días terminando en hoy.
    pub fn last_7_days_bars(&self) -> Vec<(&'static str, u32)> {
        (-6..=0)
            .map(|offset| {
                let (key, letter) = local_date_key_with_offset_days(offset);
                let mins = if self.activity_tracking {
                    self.daily_minutes.get(&key).copied().unwrap_or(0)
                } else {
                    0
                };
                (letter, mins)
            })
            .collect()
    }

    pub fn average_daily_minutes(&self) -> u32 {
        if !self.activity_tracking {
            return 0;
        }
        let bars = self.last_7_days_bars();
        let sum: u32 = bars.iter().map(|(_, m)| *m).sum();
        let active_days = bars.iter().filter(|(_, m)| *m > 0).count().max(1) as u32;
        sum / active_days
    }

    pub fn format_minutes_es(minutes: u32) -> String {
        if minutes == 0 {
            return crate::i18n::t("config_ui.duration_zero").to_string();
        }
        let hours = minutes / 60;
        let rem = minutes % 60;
        match (hours, rem) {
            (0, m) => crate::i18n::tf("config_ui.duration_min", &[("m", &m.to_string())]),
            (h, 0) => crate::i18n::tf("config_ui.duration_hr", &[("h", &h.to_string())]),
            (h, m) => crate::i18n::tf(
                "config_ui.duration_hr_min",
                &[("h", &h.to_string()), ("m", &m.to_string())],
            ),
        }
    }

    pub fn limit_summary_label(&self) -> String {
        if self.all_limit_hours == 0 {
            crate::i18n::t("config_ui.limit_none").to_string()
        } else {
            crate::i18n::tf(
                "config_ui.limit_up_to_hours",
                &[("hours", &self.all_limit_hours.min(23).to_string())],
            )
        }
    }

    pub fn set_passcode(&mut self, pin: &str) -> bool {
        let trimmed = pin.trim();
        if trimmed.len() != 4 || !trimmed.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        self.passcode_hash = Some(hash_passcode_fnv1a(trimmed));
        true
    }

    pub fn verify_passcode(&self, pin: &str) -> bool {
        self.passcode_hash
            .as_deref()
            .is_some_and(|stored| stored == hash_passcode_fnv1a(pin.trim()))
    }

    pub fn clear_passcode(&mut self) {
        self.passcode_hash = None;
    }

    pub fn has_passcode(&self) -> bool {
        self.passcode_hash.is_some()
    }
}

/// Modo de visualización de la ventana de inicio de sesión al cambiar de usuario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginWindowMode {
    #[default]
    UserList,
    NameAndPassword,
}

/// Configuración persistente de «Pantalla bloqueada» (`~/.config/malus-de/lockscreen.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LockScreenConfig {
    /// Segundos de inactividad en batería antes de apagar pantalla (`0` = Nunca).
    pub battery_display_off_secs: u32,
    /// Segundos de inactividad con adaptador de corriente antes de apagar pantalla (`0` = Nunca).
    pub ac_display_off_secs: u32,
    /// Segundos tras apagar pantalla para pedir contraseña (`0` = Inmediatamente, `-1` = Nunca).
    pub require_password_after_secs: i32,
    /// Mostrar pistas de contraseña en pantalla bloqueada.
    pub show_password_hints: bool,
    /// Texto opcional de pista de contraseña.
    pub password_hint: String,
    /// Mostrar mensaje personalizado en la pantalla bloqueada.
    pub show_lock_message: bool,
    /// Texto del mensaje personalizado en la pantalla bloqueada.
    pub lock_message: String,
    /// Mostrar actividades en vivo con dispositivo bloqueado.
    pub show_live_activities: bool,
    /// Qué muestra la ventana de inicio de sesión al cambiar de usuario.
    pub login_window_mode: LoginWindowMode,
    /// Mostrar los botones Reposo, Reiniciar y Apagar en la pantalla bloqueada.
    pub show_power_buttons: bool,
}

impl Default for LockScreenConfig {
    fn default() -> Self {
        Self {
            battery_display_off_secs: 120,
            ac_display_off_secs: 600,
            require_password_after_secs: 300,
            show_password_hints: false,
            password_hint: String::new(),
            show_lock_message: false,
            lock_message: String::new(),
            show_live_activities: true,
            login_window_mode: LoginWindowMode::UserList,
            show_power_buttons: true,
        }
    }
}

impl LockScreenConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/lockscreen.toml")
    }

    pub fn load_in(dir: &Path) -> Self {
        let path = dir.join("lockscreen.toml");
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<LockScreenConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<LockScreenConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        let _ = std::fs::create_dir_all(dir);
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración de Pantalla bloqueada de Malus DE\n\n";
        write_file_atomic_if_changed(&dir.join("lockscreen.toml"), &format!("{header}{toml_str}"))
            .map(|_| ())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            self.save_in(parent)?;
            self.sync_gsettings_keyfile(parent);
            return Ok(());
        }
        Ok(())
    }

    /// Sincroniza retardos de inactividad y bloqueo dentro del keyfile aislado de Malus DE.
    pub fn sync_gsettings_keyfile(&self, malus_config_dir: &Path) {
        let keyfile_path = malus_config_dir.join("glib-2.0/settings/keyfile");
        let idle_val = format!("uint32 {}", self.ac_display_off_secs);
        let lock_enabled = if self.require_password_after_secs >= 0 {
            "true"
        } else {
            "false"
        };
        let lock_delay = format!("uint32 {}", self.require_password_after_secs.max(0));
        let _ = upsert_keyfile_entries(
            &keyfile_path,
            &[
                (
                    "org/gnome/desktop/session",
                    &[("idle-delay", idle_val.as_str())],
                ),
                (
                    "org/gnome/desktop/screensaver",
                    &[
                        ("lock-enabled", lock_enabled),
                        ("lock-delay", lock_delay.as_str()),
                    ],
                ),
            ],
        );
    }

    /// Devuelve el mensaje visible en pantalla bloqueada si está habilitado y no vacío.
    pub fn effective_lock_message(&self) -> Option<&str> {
        if !self.show_lock_message {
            return None;
        }
        let trimmed = self.lock_message.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    /// Devuelve la pista de contraseña visible si está habilitada y no vacía.
    pub fn effective_password_hint(&self) -> Option<&str> {
        if !self.show_password_hints {
            return None;
        }
        let trimmed = self.password_hint.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }
}

/// Configuración persistente de «Privacidad y seguridad» (`~/.config/malus-de/privacy.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacyConfig {
    /// 0 = App Store, 1 = App Store y desarrolladores conocidos, 2 = Cualquier fuente.
    pub allow_apps_from: u8,
    /// Advertencia de contenido íntimo.
    pub sensitive_content_warning: bool,
    /// Reporte de Apple Intelligence / IA.
    pub intelligence_report: bool,
    /// Modo hermético.
    pub lockdown_mode: bool,
    /// Requerir contraseña de administrador para ajustes de todo el sistema.
    pub require_admin_for_system_prefs: bool,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            allow_apps_from: 1,
            sensitive_content_warning: true,
            intelligence_report: true,
            lockdown_mode: false,
            require_admin_for_system_prefs: false,
        }
    }
}

impl PrivacyConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/privacy.toml")
    }

    pub fn load_in(dir: &Path) -> Self {
        let path = dir.join("privacy.toml");
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<PrivacyConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<PrivacyConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        let _ = std::fs::create_dir_all(dir);
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración de Privacidad y seguridad de Malus DE\n\n";
        write_file_atomic_if_changed(&dir.join("privacy.toml"), &format!("{header}{toml_str}"))
            .map(|_| ())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            return self.save_in(parent);
        }
        Ok(())
    }
}

/// Configuración persistente de «Biometría y contraseña» (`~/.config/malus-de/biometrics.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BiometricsConfig {
    /// Usar biometría (fprintd / PAM) para desbloquear el equipo.
    pub unlock_with_biometrics: bool,
    /// Usar biometría para pagos.
    pub biometrics_for_payments: bool,
    /// Usar biometría para compras en tiendas de apps.
    pub biometrics_for_store_purchases: bool,
    /// Usar biometría para autorrellenar contraseñas.
    pub biometrics_for_autofill: bool,
    /// Usar biometría para el cambio rápido de usuario.
    pub biometrics_for_fast_user_switch: bool,
}

impl Default for BiometricsConfig {
    fn default() -> Self {
        Self {
            unlock_with_biometrics: true,
            biometrics_for_payments: true,
            biometrics_for_store_purchases: true,
            biometrics_for_autofill: true,
            biometrics_for_fast_user_switch: true,
        }
    }
}

impl BiometricsConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/biometrics.toml")
    }

    pub fn load_in(dir: &Path) -> Self {
        let path = dir.join("biometrics.toml");
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<BiometricsConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<BiometricsConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        let _ = std::fs::create_dir_all(dir);
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración de Biometría y contraseña de Malus DE\n\n";
        write_file_atomic_if_changed(
            &dir.join("biometrics.toml"),
            &format!("{header}{toml_str}"),
        )
        .map(|_| ())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            return self.save_in(parent);
        }
        Ok(())
    }
}

/// Cuenta de Internet guardada localmente en Malus DE (`~/.config/malus-de/internet-accounts.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InternetAccountEntry {
    pub id: String,
    pub provider: String,
    pub display_name: String,
    pub email_or_user: String,
    pub server_url: String,
    pub enabled: bool,
    pub sync_mail: bool,
    pub sync_contacts: bool,
    pub sync_calendars: bool,
    pub sync_notes: bool,
    pub sync_files: bool,
}

impl Default for InternetAccountEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            provider: "other".to_string(),
            display_name: String::new(),
            email_or_user: String::new(),
            server_url: String::new(),
            enabled: true,
            sync_mail: true,
            sync_contacts: true,
            sync_calendars: true,
            sync_notes: false,
            sync_files: false,
        }
    }
}

impl InternetAccountEntry {
    pub fn enabled_services_summary(&self) -> String {
        if !self.enabled {
            return crate::i18n::t("config_ui.account_inactive").to_string();
        }
        let mut active = Vec::new();
        if self.sync_mail {
            active.push(crate::i18n::t("config_ui.service_mail"));
        }
        if self.sync_contacts {
            active.push(crate::i18n::t("config_ui.service_contacts"));
        }
        if self.sync_calendars {
            active.push(crate::i18n::t("config_ui.service_calendars"));
        }
        if self.sync_notes {
            active.push(crate::i18n::t("config_ui.service_notes"));
        }
        if self.sync_files {
            active.push(crate::i18n::t("config_ui.service_files"));
        }
        if active.is_empty() {
            crate::i18n::t("config_ui.account_no_services").to_string()
        } else {
            active.join(", ")
        }
    }
}

/// Configuración persistente de «Cuentas de Internet» (`~/.config/malus-de/internet-accounts.toml`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InternetAccountsConfig {
    pub accounts: Vec<InternetAccountEntry>,
}

impl InternetAccountsConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/internet-accounts.toml")
    }

    pub fn load_in(dir: &Path) -> Self {
        let path = dir.join("internet-accounts.toml");
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<InternetAccountsConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<InternetAccountsConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        let _ = std::fs::create_dir_all(dir);
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración de Cuentas de Internet de Malus DE\n\n";
        write_file_atomic_if_changed(
            &dir.join("internet-accounts.toml"),
            &format!("{header}{toml_str}"),
        )
        .map(|_| ())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            return self.save_in(parent);
        }
        Ok(())
    }

    pub fn add_account(&mut self, mut entry: InternetAccountEntry) -> String {
        if entry.id.trim().is_empty() {
            let seq = ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            entry.id = format!("acc-{}-{}-{}", entry.provider, ts, seq);
        }
        let id = entry.id.clone();
        self.accounts.push(entry);
        id
    }

    pub fn remove_account(&mut self, id: &str) -> bool {
        let before = self.accounts.len();
        self.accounts.retain(|a| a.id != id);
        self.accounts.len() < before
    }
}

/// Metadatos seguros de una tarjeta guardada para autorrelleno (solo últimos 4 dígitos).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WalletCardEntry {
    pub id: String,
    pub label: String,
    pub brand: String,
    pub last4: String,
    pub holder: String,
    pub expiry: String,
}

impl Default for WalletCardEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: "Tarjeta".to_string(),
            brand: "Tarjeta".to_string(),
            last4: "0000".to_string(),
            holder: String::new(),
            expiry: String::new(),
        }
    }
}

/// Configuración persistente de «Wallet» (`~/.config/malus-de/wallet.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WalletConfig {
    pub autofill_cards: Vec<WalletCardEntry>,
    pub shipping_addresses: Vec<String>,
    pub default_shipping_idx: usize,
    pub emails: Vec<String>,
    pub default_email_idx: usize,
    pub phones: Vec<String>,
    pub default_phone_idx: usize,
    pub add_orders_to_wallet: bool,
}

impl Default for WalletConfig {
    fn default() -> Self {
        Self {
            autofill_cards: Vec::new(),
            shipping_addresses: Vec::new(),
            default_shipping_idx: 0,
            emails: Vec::new(),
            default_email_idx: 0,
            phones: Vec::new(),
            default_phone_idx: 0,
            add_orders_to_wallet: true,
        }
    }
}

impl WalletConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/wallet.toml")
    }

    pub fn load_in(dir: &Path) -> Self {
        let path = dir.join("wallet.toml");
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<WalletConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|content| toml::from_str::<WalletConfig>(&content).ok())
            .unwrap_or_default()
    }

    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        let _ = std::fs::create_dir_all(dir);
        let toml_str = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let header = "# Configuración de Wallet de Malus DE\n\n";
        write_file_atomic_if_changed(&dir.join("wallet.toml"), &format!("{header}{toml_str}"))
            .map(|_| ())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            return self.save_in(parent);
        }
        Ok(())
    }

    pub fn detect_card_brand(raw_digits: &str) -> &'static str {
        let digits: String = raw_digits.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.starts_with('4') {
            "Visa"
        } else if digits.starts_with("34") || digits.starts_with("37") {
            "American Express"
        } else if digits.len() >= 2 {
            let p2: u32 = digits[..2].parse().unwrap_or(0);
            if (51..=55).contains(&p2) {
                "Mastercard"
            } else {
                crate::i18n::t("config_ui.card_generic")
            }
        } else {
            crate::i18n::t("config_ui.card_generic")
        }
    }

    pub fn add_autofill_card(&mut self, mut card: WalletCardEntry) -> String {
        if card.id.trim().is_empty() {
            let seq = ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            card.id = format!("card-{}-{}", card.last4, seq);
        }
        let id = card.id.clone();
        self.autofill_cards.push(card);
        id
    }

    pub fn remove_autofill_card(&mut self, id: &str) -> bool {
        let before = self.autofill_cards.len();
        self.autofill_cards.retain(|c| c.id != id);
        self.autofill_cards.len() < before
    }
}

/// Preferencias persistentes del panel Sonido (`~/.config/malus-de/sound.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoundConfig {
    /// Nombre del sonido de alerta seleccionado (ej. "Boop", "Glass", "Pop").
    #[serde(default = "default_alert_sound")]
    pub alert_sound: String,
    /// Nombre interno del dispositivo PipeWire para efectos, o vacío para seguir la salida elegida.
    #[serde(default)]
    pub effects_device: String,
    /// Volumen de reproducción de alertas (0.0 ..= 100.0).
    #[serde(default = "default_alert_volume")]
    pub alert_volume: f64,
    /// Reproducir sonido de arranque (reservado / por implementar en sesión).
    #[serde(default = "default_true")]
    pub play_startup_sound: bool,
    /// Reproducir efectos sonoros de la interfaz (reservado / por implementar).
    #[serde(default = "default_true")]
    pub play_ui_sound_effects: bool,
    /// Emitir sonido al cambiar el volumen con teclas de hardware (reservado / por implementar).
    #[serde(default)]
    pub volume_change_feedback: bool,
}

fn default_alert_sound() -> String {
    "Boop".to_string()
}

fn default_alert_volume() -> f64 {
    85.0
}

impl Default for SoundConfig {
    fn default() -> Self {
        Self {
            alert_sound: default_alert_sound(),
            effects_device: String::new(),
            alert_volume: default_alert_volume(),
            play_startup_sound: true,
            play_ui_sound_effects: true,
            volume_change_feedback: false,
        }
    }
}

impl SoundConfig {
    pub fn config_path() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let p = PathBuf::from(&xdg);
            if p.file_name().is_some_and(|n| n == "malus-de") {
                return p.join("sound.toml");
            }
            return p.join("malus-de").join("sound.toml");
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/sound.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(mut parsed) = toml::from_str::<Self>(&raw) {
                parsed.alert_volume = parsed.alert_volume.clamp(0.0, 100.0);
                if parsed.alert_sound.trim().is_empty() {
                    parsed.alert_sound = default_alert_sound();
                }
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        let raw = toml::to_string_pretty(self).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
        })?;
        write_file_atomic_if_changed(&path, &raw)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_tint_follows_the_opacity_slider() {
        assert_eq!(sidebar_glass_alpha(SOLID_GLASS_SCALE), 1.0);
        assert!((sidebar_glass_alpha(1.0) - 0.50).abs() < 1e-9);
        assert!((sidebar_glass_alpha(0.95 / DEFAULT_LIQUID_GLASS_OPACITY) - 0.96).abs() < 1e-9);
        let steps: Vec<f64> = (3..=19).map(|i| sidebar_glass_alpha(i as f64 * 0.05 / DEFAULT_LIQUID_GLASS_OPACITY)).collect();
        assert!(steps.windows(2).all(|w| w[0] < w[1]), "{steps:?}");
    }

    static I18N_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn notifications_config_rules_and_summary_labels_work() {
        let _guard = I18N_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::i18n::set_language(crate::i18n::Language::Es);

        let mut cfg = NotificationsConfig::default();
        assert_eq!(cfg.preview_mode, NotificationPreviewMode::WhenUnlocked);
        assert_eq!(
            cfg.rule_for_app("Branches").summary_label(),
            "Tiras, Sonidos, Globos"
        );
        crate::i18n::set_language(crate::i18n::Language::En);
        assert_eq!(
            cfg.rule_for_app("Branches").summary_label(),
            "Banners, Sounds, Badges"
        );
        crate::i18n::set_language(crate::i18n::Language::Es);

        cfg.set_rule_for_app(
            "Firefox",
            AppNotificationRule {
                enabled: false,
                style: NotificationAlertStyle::Alerts,
                sound: false,
                badge_icon: false,
                preview_override: Some(NotificationPreviewMode::Never),
            },
        );
        assert!(!cfg.rule_for_app("firefox").enabled);
        assert!(!cfg.rule_for_app("firefox").badge_icon);
        assert_eq!(cfg.rule_for_app("Firefox").summary_label(), "Desactivadas");
        crate::i18n::set_language(crate::i18n::Language::En);
        assert_eq!(cfg.rule_for_app("Firefox").summary_label(), "Off");
        crate::i18n::set_language(crate::i18n::Language::Es);
        assert_eq!(
            cfg.effective_preview_mode("firefox"),
            NotificationPreviewMode::Never
        );

        let raw = toml::to_string_pretty(&cfg).unwrap();
        let parsed: NotificationsConfig = toml::from_str(&raw).unwrap();
        assert_eq!(parsed, cfg);

        // Apariencia aislada de notificaciones (opacidad, blur XOR refracción e intensidad)
        assert!((parsed.clamped_background_opacity() - DEFAULT_NOTIFICATIONS_BACKGROUND_OPACITY).abs() < 1e-5);
        assert!(!parsed.effective_blur_enabled());
        assert!(parsed.effective_refraction_enabled());
        assert!((parsed.clamped_refraction_intensity() - DEFAULT_NOTIFICATIONS_REFRACTION_INTENSITY).abs() < 1e-5);

        let mut blur_cfg = NotificationsConfig::default();
        blur_cfg.blur_enabled = true;
        blur_cfg.refraction_enabled = false;
        assert!(blur_cfg.effective_blur_enabled());
        assert!(!blur_cfg.effective_refraction_enabled());

        let mut refract_cfg = NotificationsConfig::default();
        refract_cfg.background_opacity = 1.4;
        refract_cfg.blur_enabled = true;
        refract_cfg.refraction_enabled = true;
        refract_cfg.refraction_intensity = 2.5;
        assert!((refract_cfg.clamped_background_opacity() - 0.95).abs() < 1e-5);
        assert!(!refract_cfg.effective_blur_enabled());
        assert!(refract_cfg.effective_refraction_enabled());
        assert!((refract_cfg.clamped_refraction_intensity() - 1.50).abs() < 1e-5);
        refract_cfg.background_opacity = -0.5;
        refract_cfg.refraction_intensity = 0.0;
        assert!((refract_cfg.clamped_background_opacity() - 0.0).abs() < 1e-5);
        assert!((refract_cfg.clamped_refraction_intensity() - 0.10).abs() < 1e-5);
    }

    #[test]
    fn sound_config_defaults_and_toml_roundtrip() {
        let cfg = SoundConfig::default();
        assert_eq!(cfg.alert_sound, "Boop");
        assert!(cfg.effects_device.is_empty());
        assert!((cfg.alert_volume - 85.0).abs() < f64::EPSILON);
        assert!(cfg.play_startup_sound);
        assert!(cfg.play_ui_sound_effects);
        assert!(!cfg.volume_change_feedback);

        let custom = SoundConfig {
            alert_sound: "Glass".to_string(),
            effects_device: "alsa_output.pci-0000_00_1f.3.analog-stereo".to_string(),
            alert_volume: 62.0,
            play_startup_sound: false,
            play_ui_sound_effects: true,
            volume_change_feedback: true,
        };
        let raw = toml::to_string_pretty(&custom).unwrap();
        let parsed: SoundConfig = toml::from_str(&raw).unwrap();
        assert_eq!(parsed, custom);
    }

    #[test]
    fn canopy_config_defaults_and_toml_roundtrip() {
        let cfg = CanopyConfig::default();
        assert!(cfg.show_apps);
        assert!(cfg.show_files);
        assert!(cfg.show_folders);
        assert!(cfg.show_clipboard);
        assert_eq!(cfg.clipboard_retention_minutes, 480);

        let serialized = toml::to_string_pretty(&CanopyConfig {
            show_apps: true,
            show_files: false,
            show_folders: true,
            show_clipboard: false,
            clipboard_retention_minutes: 30,
        })
        .unwrap();
        let parsed: CanopyConfig = toml::from_str(&serialized).unwrap();
        assert!(!parsed.show_files);
        assert!(!parsed.show_clipboard);
        assert_eq!(parsed.clipboard_retention_minutes, 30);
    }

    #[test]
    fn accent_color_css_tracks_palette_and_always_uses_white_foreground() {
        assert_eq!(
            accent_color_css(1),
            "@define-color accent_bg_color #007aff;\n@define-color accent_fg_color #ffffff;\n"
        );
        assert_eq!(
            accent_color_css(6),
            "@define-color accent_bg_color #f5c71f;\n@define-color accent_fg_color #ffffff;\n"
        );
        assert_eq!(accent_color_css(usize::MAX), accent_color_css(8));
    }

    #[test]
    fn dock_headroom_does_not_follow_the_magnification() {
        let with = |magnification_max_size| {
            DockConfig { icon_size: 48, magnification_max_size, ..DockConfig::default() }.headroom_height()
        };
        assert_eq!([with(48), with(62), with(96)], [76; 3]);
        // Editada a mano por encima de lo que deja Ajustes, sigue cabiendo.
        assert_eq!(with(140), 120);
    }

    #[test]
    fn documents_open_in_tabs_as_chosen() {
        let with = |prefer_tabs_mode| DesktopDockConfig { prefer_tabs_mode, ..Default::default() };
        let opens = |mode| [false, true].map(|fullscreen| with(mode).opens_in_tab(fullscreen));
        assert_eq!([opens(0), opens(1), opens(2)], [[false, false], [true, true], [false, true]]);
    }

    #[test]
    fn displays_config_promotes_remaining_output_and_matches_by_connector_strictly() {
        let dp1 = DisplayOutputConfig {
            connector: "DP-1".to_string(),
            name: String::new(),
            width: 3840,
            height: 2160,
            refresh_rate: 60.0,
            modes: vec![],
            x: 0,
            y: 0,
            scale: 2.0,
            primary: true,
            brightness: 100.0,
            diagonal_inches: Some(24.0),
        };
        let hdmi = DisplayOutputConfig {
            connector: "HDMI-A-1".to_string(),
            name: "Mi Monitor".to_string(),
            width: 3840,
            height: 2160,
            refresh_rate: 60.0,
            modes: vec![],
            x: 1920,
            y: 0,
            scale: 1.5,
            primary: false,
            brightness: 100.0,
            diagonal_inches: Some(27.0),
        };

        // Even at (0, 0), HDMI-A-1 must never match DP-1 by stale coordinates when connector is present.
        assert!(!dp1.matches_monitor_identity(Some("HDMI-A-1"), None, Some("HDMI-A-1"), 0, 0));
        assert!(dp1.matches_monitor_identity(Some("card1-DP-1"), None, None, 0, 0));

        let mut cfg = DisplaysConfig::default();
        cfg.outputs = vec![hdmi];
        cfg.recalculate_layout();
        let promoted = cfg.primary_output().expect("remaining output promoted");
        assert_eq!(promoted.connector, "HDMI-A-1");
        assert!(promoted.primary);
        assert_eq!((promoted.x, promoted.y), (0, 0));
        assert!((cfg.master_scale - 1.5).abs() < f64::EPSILON);
    }

    #[test]
    fn cursor_config_reads_values_from_interface_section_only() {
        let settings = "[org/example]\ncursor-theme='wrong'\ncursor-size=99\n\
[org/gnome/desktop/interface]\ncursor-theme='Adwaita'\ncursor-size=32\n";

        assert_eq!(
            parse_cursor_config(settings),
            (Some("Adwaita".to_string()), Some(32))
        );
    }

    #[test]
    fn test_gtk_decoration_layout_is_set_left_without_dropping_settings() {
        let config_dir =
            std::env::temp_dir().join(format!("malus-de-gtk-settings-test-{}", std::process::id()));
        let gtk3_dir = config_dir.join("gtk-3.0");
        let gtk4_dir = config_dir.join("gtk-4.0");
        std::fs::create_dir_all(&gtk3_dir).unwrap();
        std::fs::create_dir_all(&gtk4_dir).unwrap();
        std::fs::write(
            gtk3_dir.join("settings.ini"),
            "[Settings]\ngtk-decoration-layout=:close\ncustom-option=true\n",
        )
        .unwrap();
        std::fs::write(
            gtk4_dir.join("settings.ini"),
            "[Settings]\ncustom-option=true\n",
        )
        .unwrap();

        set_gtk_decoration_layout(&config_dir).unwrap();

        for version in ["gtk-3.0", "gtk-4.0"] {
            let settings =
                std::fs::read_to_string(config_dir.join(version).join("settings.ini")).unwrap();
            assert!(settings.contains("gtk-decoration-layout=close,minimize,maximize:"));
            assert!(settings.contains("custom-option=true"));
        }

        set_gtk_decoration_layout_for(&config_dir, true).unwrap();
        for version in ["gtk-3.0", "gtk-4.0"] {
            let settings =
                std::fs::read_to_string(config_dir.join(version).join("settings.ini")).unwrap();
            assert!(settings.contains("gtk-decoration-layout=:minimize,maximize,close"));
            assert!(settings.contains("custom-option=true"));
        }
        std::fs::remove_dir_all(config_dir).unwrap();
    }

    #[test]
    fn test_window_buttons_right_layout_and_parsing() {
        assert_eq!(
            window_decoration_layout_for(false),
            "close,minimize,maximize:"
        );
        assert_eq!(
            window_decoration_layout_for(true),
            ":minimize,maximize,close"
        );
        assert!(ParsedAppearanceSettings::parse("window_buttons_right = true\n").window_buttons_right);
        assert!(!ParsedAppearanceSettings::parse("window_buttons_right = false\n").window_buttons_right);
        assert!(!ParsedAppearanceSettings::parse("").window_buttons_right);
        let ff_right = firefox_user_chrome_css_for(true);
        assert!(ff_right.contains("order: 100 !important;"));
        assert!(ff_right.contains(".titlebar-min"));
        assert!(ff_right.contains(".titlebar-close"));
    }

    #[test]
    fn test_nautilus_windowcontrols_preserve_traffic_lights_colors() {
        for dark in [false, true] {
            let css = get_malus_gtk_css(dark);
            assert!(css.contains("window.view .sidebar-pane windowcontrols > button.close"));
            assert!(css.contains("window.view .sidebar-pane windowcontrols > button.minimize"));
            assert!(css.contains("window.view .sidebar-pane windowcontrols > button.maximize"));
            for top in ["#fb6157", "#f8b027", "#55c725"] {
                assert!(css.contains(&format!("background-image: linear-gradient(to bottom, {top} 0%")));
            }
            // 14 px cada 23 px.
            assert!(css.contains("border-spacing: 9px;"));
            assert!(css.contains("min-width: 14px;"));
            assert!(css.contains("-gtk-icon-source: none;"));
            assert!(!css.contains("MALUS_GTK_CSS"));

            let gtk3 = get_malus_gtk3_css(dark);
            for top in ["#fb6157", "#f8b027", "#55c725"] {
                assert!(gtk3.contains(&format!("background-image: linear-gradient(to bottom, {top} 0%")));
            }
            assert!(!gtk3.contains("__"));
        }
    }

    #[test]
    fn test_gtk4_sidebar_is_solid_and_menus_keep_their_background() {
        let css = get_malus_gtk_css(false);

        assert!(!css.contains("window.view.background"));
        assert!(css.contains("window.view overlay-split-view > .sidebar-pane"));
        assert!(css.contains("background-color: rgb(246, 246, 248);"));
        assert!(!css.contains("rgba(246, 246, 248, 0.82)"));
        assert!(!css.contains("rgba(30, 30, 34, 0.82)"));
        assert!(!css.contains("window.view .sidebar-pane *"));
        assert!(css.contains("window.view popover > contents"));
        assert!(
            css.rfind("window.view popover > contents").unwrap()
                > css.find("window.view popover > contents").unwrap()
        );
        assert!(css.contains("border-radius: 0;\n    margin: 0;\n    padding: 4px;"));
        assert!(css.contains("min-height: 24px;\n    padding: 3px 8px;"));
        assert!(!css.contains("background-color: alpha(@window_bg_color, 0.84);"));
        assert!(!css.contains("\nwindow.background {\n"));
        assert!(!css.contains("\n.sidebar-pane,\n"));
    }

    #[test]
    fn nautilus_popup_background_overrides_transparency_in_both_themes() {
        let scale = current_liquid_glass_scale();
        let dark_alpha = scaled_liquid_glass_alpha(0.78, scale, 0.14, 0.96);
        let light_alpha = scaled_liquid_glass_alpha(0.76, scale, 0.14, 0.96);
        let dark_bg = format!("background-color: rgba(30, 30, 36, {dark_alpha:.2});");
        let light_bg = format!("background-color: rgba(244, 246, 250, {light_alpha:.2});");

        for (dark, background, opposite_media, opposite_bg) in [
            (
                true,
                dark_bg.as_str(),
                "@media (prefers-color-scheme: light)",
                light_bg.as_str(),
            ),
            (
                false,
                light_bg.as_str(),
                "@media (prefers-color-scheme: dark)",
                dark_bg.as_str(),
            ),
        ] {
            let css = get_malus_gtk_css(dark);
            let squircle_rule = css.find("window.view popover > contents").unwrap();
            let media_idx = css.find(opposite_media).unwrap();

            assert!(media_idx > squircle_rule);
            assert!(css[squircle_rule..media_idx].contains(background));
            assert!(css[media_idx..].contains(opposite_bg));
            assert!(css.contains("@define-color accent_bg_color #0a85ff;"));
            assert!(css.contains("background-color: @accent_bg_color;"));
        }
    }

    #[test]
    fn gtk4_popup_menu_states_use_the_active_accent_in_both_themes() {
        for dark in [true, false] {
            let css = get_malus_gtk_css(dark);

            assert!(css.contains("popover modelbutton:hover:not(:disabled)"));
            assert!(css.contains("popover modelbutton:selected:not(:disabled)"));
            assert!(css.contains("background-color: @accent_bg_color;"));
            assert!(css.contains("color: @accent_fg_color;"));
        }
    }

    #[test]
    fn popup_background_and_border_follow_the_active_theme_in_both_gtk_versions() {
        let scale = current_liquid_glass_scale();
        let dark_alpha = scaled_liquid_glass_alpha(0.78, scale, 0.14, 0.96);
        let light_alpha = scaled_liquid_glass_alpha(0.76, scale, 0.14, 0.96);
        let dark_bg = format!("rgba(30, 30, 36, {dark_alpha:.2})");
        let light_bg = format!("rgba(244, 246, 250, {light_alpha:.2})");

        let dark_gtk4 = get_malus_gtk_css(true);
        let light_gtk4 = get_malus_gtk_css(false);
        let dark_gtk3 = get_malus_gtk3_css(true);
        let light_gtk3 = get_malus_gtk3_css(false);

        for (css, bg, fg) in [
            (&dark_gtk4, dark_bg.as_str(), "#f4f4f5"),
            (&light_gtk4, light_bg.as_str(), "#1d1d1f"),
            (&dark_gtk3, dark_bg.as_str(), "#f4f4f5"),
            (&light_gtk3, light_bg.as_str(), "#1d1d1f"),
        ] {
            assert!(css.contains(&format!("background-color: {bg};")));
            assert!(css.contains(&format!("color: {fg};")));
            assert!(css.contains("border: none;"));
            assert!(css.contains("box-shadow: none;"));
            assert!(css.contains("padding: 4px;"));
            assert!(css.contains("@define-color accent_bg_color #0a85ff;"));
            assert!(css.contains("background-color: @accent_bg_color;"));
        }
    }

    #[test]
    fn gtk3_menu_text_is_readable_in_apps_with_their_own_theme() {
        // GIMP pone `* { color }`: lo que no se nombre aquí conserva el color de la aplicación
        // sobre el fondo de menú de Malus (letra clara sobre fondo claro).
        for (dark, fg) in [(true, "#f4f4f5"), (false, "#1d1d1f")] {
            let css = get_malus_gtk3_css(dark);
            let color_of = |selector: &str| {
                css.split('}')
                    .filter_map(|rule| rule.split_once('{'))
                    .filter(|(selectors, _)| selectors.split(',').any(|s| s.trim() == selector))
                    .flat_map(|(_, body)| body.split(';'))
                    .find_map(|line| line.trim().strip_prefix("color: ").map(str::to_owned))
            };
            for node in ["label", "cellview", "accelerator", "arrow", "check", "radio"] {
                assert_eq!(color_of(&format!("menu menuitem {node}")).as_deref(), Some(fg));
                assert_eq!(
                    color_of(&format!("menu menuitem:disabled {node}")),
                    Some(format!("alpha({fg}, 0.42)"))
                );
            }
        }
    }

    #[test]
    fn gtk3_titlebar_buttons_match_the_compositor_ones() {
        // 14 px del botón + 3 de margen + 6 de la caja = 23.
        for dark in [true, false] {
            let css = get_malus_gtk3_css(dark);
            let start = css.find("headerbar.default-decoration {").unwrap();
            let end = css.find("/* Fondo plano sólido").unwrap();
            let block = &css[start..end];
            assert!(block.contains("margin: 0 0 0 3px;"));
            // El icono de 16 px no puede agrandar el botón.
            assert!(block.contains("margin: -1px;"));
            // GTK 3 no carga imágenes `data:`: los glifos no pueden depender de ellas.
            for button in ["close", "minimize", "maximize"] {
                assert!(block.contains(&format!("button.titlebutton.{button}:hover")));
            }
            assert!(!block.contains("url("));
        }
    }

    #[test]
    fn liquid_glass_scale_and_alpha_clamp_cleanly() {
        assert!((liquid_glass_scale_for(0.55) - 1.0).abs() < 1e-6);
        assert!(liquid_glass_scale_for(0.20) < 1.0);
        assert!(liquid_glass_scale_for(0.90) > 1.0);
        let low = scaled_liquid_glass_alpha(0.72, liquid_glass_scale_for(0.15), 0.12, 0.96);
        let high = scaled_liquid_glass_alpha(0.72, liquid_glass_scale_for(0.95), 0.12, 0.96);
        assert!(low < 0.72 && low >= 0.12);
        assert!(high > 0.72 && high <= 0.96);
    }

    #[test]
    fn test_gtk3_sidebar_background_is_opaque() {
        let css = get_malus_gtk3_css(false);

        assert!(css.contains("@define-color sidebar_bg_color rgb(246, 246, 248);"));
        assert!(css.contains(
            "placessidebar,\nplacessidebar.view {\n    background-color: rgb(246, 246, 248);"
        ));
    }

    #[test]
    fn test_standardized_branches_pill_slider_in_gtk4_and_gtk3() {
        for dark in [false, true] {
            let gtk4 = get_malus_gtk_css(dark);
            let gtk3 = get_malus_gtk3_css(dark);
            for css in [&gtk4, &gtk3] {
                assert!(css.contains("scale:not(.vertical) trough"));
                assert!(css.contains("min-height: 3px;"));
                assert!(css.contains("background-color: @accent_bg_color;"));
                assert!(css.contains("min-width: 16px;"));
                assert!(css.contains("min-height: 10px;"));
                assert!(css.contains("margin: -4px 0;"));
                assert!(css.contains("background-color: #f4f4f6;"));
            }
            assert!(gtk4.contains("scale:not(.vertical).marks-after:not(.marks-before) trough > slider"));
            assert!(gtk4.contains("transform: none;"));
        }
    }

    #[test]
    fn test_content_pane_soft_tint_helpers_and_parsing() {
        let default_parsed = ParsedAppearanceSettings::parse("");
        assert!(!default_parsed.tint_content_pane);
        assert_eq!(default_parsed.reduce_transparency, None);
        for (raw, chosen) in [("true", true), ("false", false)] {
            let parsed = ParsedAppearanceSettings::parse(&format!("reduce_transparency = {raw}\n"));
            assert_eq!(parsed.reduce_transparency, Some(chosen));
        }

        let enabled_parsed = ParsedAppearanceSettings::parse("tint_content_pane = true\n");
        assert!(enabled_parsed.tint_content_pane);

        assert_eq!(content_pane_tint_background_image_css(false), "none");
        let flat = content_pane_tint_background_image_css(true);
        assert!(flat.contains("alpha(@accent_bg_color, 0.080)"));
        assert!(sidebar_tint_background_image_css(true).contains("alpha(@accent_bg_color, 0.085)"));
        assert!(content_subsection_tint_background_image_css(true).contains("alpha(@accent_bg_color, 0.080)"));
        assert_eq!(content_subsection_tint_background_image_css(false), "none");

        let split_off = content_pane_split_background_image_css(212, false);
        assert!(split_off.contains("transparent 212px, @view_bg_color 212px"));
        assert!(!split_off.contains("@accent_bg_color"));

        let split_on = content_pane_split_background_image_css(212, true);
        assert!(split_on.contains("alpha(@accent_bg_color, 0.080) 212px"));
        assert!(split_on.contains("transparent 212px, @view_bg_color 212px"));
    }

    #[test]
    fn test_custom_accent_color_parsing_and_css() {
        let parsed = ParsedAppearanceSettings::parse(
            "accent_color_idx = 9\ncustom_accent_hex = \"#e85d04\"\n",
        );
        assert_eq!(parsed.accent_color_idx, CUSTOM_ACCENT_COLOR_IDX);
        assert_eq!(format_rgb_hex(parsed.custom_accent_rgb), "#E85D04");

        let css = accent_color_css_from_rgb(parsed.custom_accent_rgb);
        assert!(css.contains("@define-color accent_bg_color #e85d04;"));
        assert!(css.contains("@define-color accent_fg_color #ffffff;"));

        assert!(parse_hex_rgb("invalid").is_none());
        assert_eq!(
            format_rgb_hex(parse_hex_rgb("00c7be").expect("valid hex")),
            "#00C7BE"
        );
    }

    #[test]
    fn test_dock_config_default_serialization() {
        let default_cfg = DockConfig::default();
        let toml_str = toml::to_string_pretty(&default_cfg).expect("Serialización falló");
        let parsed: DockConfig = toml::from_str(&toml_str).expect("Deserialización falló");
        assert_eq!(parsed.apps.len(), 4);
        assert_eq!(parsed.apps.iter().filter(|app| app.opens_canopy()).count(), 1);
        assert_eq!(parsed.icon_size, 54);
        assert_eq!(parsed.magnification_max_size, 78);
        assert_eq!(parsed.floating_gap, 4);
        assert_eq!(parsed.corner_radius, 48);
        assert_eq!(parsed.position, DockPosition::Bottom);
        assert!(!parsed.blur_enabled);
        assert!(!parsed.effective_blur_enabled());
        assert!(parsed.refraction_enabled);
        assert!(parsed.effective_refraction_enabled());
        assert!((parsed.clamped_refraction_intensity() - DEFAULT_DOCK_REFRACTION_INTENSITY).abs() < 1e-5);

        let mut linked = parsed.clone();
        linked.refraction_enabled = true;
        linked.refraction_intensity = 3.0;
        assert!(linked.effective_refraction_enabled());
        assert!(!linked.effective_blur_enabled());
        assert!((linked.clamped_refraction_intensity() - 1.50).abs() < 1e-5);
        linked.refraction_intensity = 0.0;
        assert!((linked.clamped_refraction_intensity() - 0.10).abs() < 1e-5);
        linked.refraction_enabled = false;
        linked.blur_enabled = true;
        assert!(!linked.effective_refraction_enabled());
        assert!(linked.effective_blur_enabled());
    }

    #[test]
    fn test_dock_config_partial_deserialization() {
        let partial_toml = r#"
            icon_size = 56
            magnification_enabled = false
            floating_gap = 14

            [[apps]]
            name = "Test App"
            icon = "test-icon"
            command = "test-cmd"
            matchers = ["testapp"]
        "#;
        let parsed: DockConfig =
            toml::from_str(partial_toml).expect("Deserialización parcial falló");
        assert_eq!(parsed.icon_size, 56);
        assert!(!parsed.magnification_enabled);
        assert_eq!(parsed.floating_gap, 14);
        assert_eq!(parsed.corner_radius, 48); // default
        assert!(parsed.animate_opening);
        assert!(parsed.show_indicators);
        assert!(!parsed.show_recent_apps);
        assert!(!parsed.auto_hide);
        assert!(!parsed.minimize_to_app_icon);
        assert_eq!(parsed.apps.len(), 1);
        assert_eq!(parsed.apps[0].name, "Test App");
        assert_eq!(parsed.apps[0].icon_appearance, DockIconAppearance::Auto);
    }

    #[test]
    fn test_dock_app_icon_appearance_override() {
        let config = r#"
            [[apps]]
            name = "Native Icon"
            icon = "native-icon"
            command = "native-app"
            icon_appearance = "native"
        "#;

        let parsed: DockConfig = toml::from_str(config).expect("Deserialización falló");
        assert_eq!(parsed.apps[0].icon_appearance, DockIconAppearance::Native);

        let serialized = toml::to_string(&parsed).expect("Serialización falló");
        let reparsed: DockConfig = toml::from_str(&serialized).expect("Deserialización falló");
        assert_eq!(reparsed.apps[0].icon_appearance, DockIconAppearance::Native);
    }

    #[test]
    fn test_dock_config_pin_unpin_move() {
        let mut cfg = DockConfig::default();
        let initial_count = cfg.apps.len();

        // Pin new app
        let new_app = DockAppConfig {
            name: "Spotify".to_string(),
            icon: "spotify".to_string(),
            command: "spotify".to_string(),
            matchers: vec!["spotify".into()],
            icon_appearance: DockIconAppearance::Auto,
        };
        assert!(cfg.pin_app(new_app.clone()));
        assert_eq!(cfg.apps.len(), initial_count + 1);
        // Duplicate pin should return false
        assert!(!cfg.pin_app(new_app));

        // Move app
        let last_idx = cfg.apps.len() - 1;
        assert!(cfg.move_app(last_idx, 0));
        assert_eq!(cfg.apps[0].name, "Spotify");

        // Unpin app
        assert!(cfg.unpin_app("Spotify"));
        assert_eq!(cfg.apps.len(), initial_count);
        assert!(!cfg.unpin_app("NonExistentApp"));
    }

    #[test]
    fn test_dock_app_config_matches() {
        let app = DockAppConfig {
            name: "Terminal".to_string(),
            icon: "utilities-terminal".to_string(),
            command: "ptyxis -s".to_string(),
            matchers: vec![
                "ptyxis".into(),
                "terminal".into(),
                "org.gnome.ptyxis".into(),
            ],
            icon_appearance: DockIconAppearance::Auto,
        };

        assert!(app.matches("Terminal"));
        assert!(app.matches("ptyxis"));
        assert!(app.matches("org.gnome.ptyxis.something"));
        assert!(!app.matches("firefox"));
        assert!(!app.matches("dev.malus.Terminal"));
        assert!(!app.matches("malus-de-terminal"));

        // Anclar Malus Terminal aunque exista otro "Terminal" (Ptyxis) con distinto comando
        let mut cfg = DockConfig::default();
        cfg.apps = vec![app.clone()];
        let malus_term = DockAppConfig {
            name: "Terminal".to_string(),
            icon: "dev.malus.Terminal".to_string(),
            command: "malus-de-terminal".to_string(),
            matchers: vec![
                "dev.malus.Terminal".into(),
                "dev.malus.terminal".into(),
                "malus-de-terminal".into(),
            ],
            icon_appearance: DockIconAppearance::Auto,
        };
        assert!(malus_term.matches("dev.malus.Terminal"));
        assert!(!malus_term.matches("org.gnome.Ptyxis"));
        assert!(cfg.pin_app(malus_term.clone()));
        assert_eq!(cfg.apps.len(), 2);
        assert!(!cfg.pin_app(malus_term));
    }

    #[test]
    fn test_dock_config_load_or_create_default() {
        let cfg = DockConfig::load_or_create_default();
        assert!(!cfg.apps.is_empty());
        assert_eq!(DockConfig::default().apps.len(), 4);
        assert!(cfg.icon_size > 0);
    }

    #[test]
    fn test_displays_config_brightness() {
        let mut cfg = DisplaysConfig::default();
        assert_eq!(cfg.brightness, 100.0);
        cfg.brightness = 95.0;
        let toml_str = toml::to_string(&cfg).unwrap();
        let parsed: DisplaysConfig = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed.brightness, 95.0);
    }

    #[test]
    fn test_displays_config_1to1_and_arrangement() {
        let mut cfg = DisplaysConfig::default();
        assert!(!cfg.linked_physical_1to1);
        cfg.linked_physical_1to1 = true;
        cfg.outputs = vec![
            DisplayOutputConfig {
                connector: "DP-1".to_string(),
                name: "Monitor 27".to_string(),
                width: 3840,
                height: 2160,
                refresh_rate: 60.0,
                modes: Vec::new(),
                x: 0,
                y: 0,
                scale: 1.5,
                primary: true,
                brightness: 100.0,
                diagonal_inches: Some(27.0),
            },
            DisplayOutputConfig {
                connector: "HDMI-A-1".to_string(),
                name: "Monitor 24".to_string(),
                width: 3840,
                height: 2160,
                refresh_rate: 60.0,
                modes: Vec::new(),
                x: 2560,
                y: 0,
                scale: 1.5,
                primary: false,
                brightness: 100.0,
                diagonal_inches: Some(24.0),
            },
        ];
        cfg.outputs[0].diagonal_inches = Some(27.0);
        cfg.outputs[1].diagonal_inches = Some(24.0);
        assert!(cfg.linked_physical_1to1);
        cfg.set_output_scale(0, 1.5);
        // Monitor 0 is 27" 4K (163.18 PPI) -> scale 1.50 (logical width 2560)
        // Monitor 1 is 24" 4K (183.58 PPI) -> scale 1.50 * (27/24) = 1.6875 (logical width 2276)
        assert!((cfg.outputs[0].scale - 1.5).abs() < 0.001);
        assert!((cfg.outputs[1].scale - 1.6875).abs() < 0.001);
        assert_eq!(cfg.outputs[0].x, 0);
        assert_eq!(cfg.outputs[1].x, 2560);

        // Swap horizontal order
        cfg.swap_horizontal_order();
        assert_eq!(cfg.outputs[1].x, 0);
        assert_eq!(cfg.outputs[0].x, 2276);

        // Editing an individual output automatically unlinks the scales.
        cfg.set_output_scale_independent(1, 2.0);
        assert!(!cfg.linked_physical_1to1);
        assert!((cfg.outputs[1].scale - 2.0).abs() < 0.001);
        assert!((cfg.outputs[0].scale - 1.5).abs() < 0.001);
    }

    #[test]
    fn test_input_config_latam_default() {
        let cfg = InputConfig::default();
        assert_eq!(cfg.keyboard_layout, "latam");
        assert_eq!(cfg.layout_short_badge(), "LA");
        assert!(cfg.use_super_as_command);

        let parsed_default: InputConfig = toml::from_str("keyboard_layout = \"es\"\n").unwrap();
        assert!(parsed_default.use_super_as_command);

        let parsed_ctrl: InputConfig =
            toml::from_str("keyboard_layout = \"es\"\nuse_super_as_command = false\n").unwrap();
        assert!(!parsed_ctrl.use_super_as_command);
    }

    #[test]
    fn test_displays_config_screen_corner_radius_default() {
        let cfg = DisplaysConfig::default();
        assert!(cfg.outputs.is_empty());
        assert_eq!(cfg.screen_corner_radius, 32.0);
        assert_eq!(cfg.window_corner_radius, 32.0);
        DisplaysConfig::cache_window_corner_radius(18.0);
        assert_eq!(DisplaysConfig::current_window_corner_radius(), 18.0);
        DisplaysConfig::cache_window_corner_radius(99.0);
        assert_eq!(
            DisplaysConfig::current_window_corner_radius(),
            DisplaysConfig::MAX_WINDOW_CORNER_RADIUS
        );
        DisplaysConfig::cache_window_corner_radius(-5.0);
        assert_eq!(
            DisplaysConfig::current_window_corner_radius(),
            DisplaysConfig::MIN_WINDOW_CORNER_RADIUS
        );
        DisplaysConfig::cache_window_corner_radius(DisplaysConfig::DEFAULT_WINDOW_CORNER_RADIUS);
    }

    #[test]
    fn test_display_connector_matching_is_exact() {
        let mut cfg = DisplaysConfig::default();
        cfg.outputs.push(DisplayOutputConfig {
            connector: "DP-1".to_string(),
            name: "DisplayPort".to_string(),
            width: 1920,
            height: 1080,
            refresh_rate: 60.0,
            modes: Vec::new(),
            x: 0,
            y: 0,
            scale: 1.0,
            primary: true,
            brightness: 100.0,
            diagonal_inches: None,
        });
        assert!(cfg.find_for_connector("card0-DP-1").is_some());
        assert!(cfg.find_for_connector("DP-2").is_none());
    }

    #[test]
    fn test_unknown_diagonal_does_not_assume_27_inches_or_distort_1to1_link() {
        let mut cfg = DisplaysConfig::default();
        cfg.outputs = vec![
            DisplayOutputConfig {
                connector: "DP-1".to_string(),
                name: "Monitor 27".to_string(),
                width: 3840,
                height: 2160,
                refresh_rate: 60.0,
                modes: Vec::new(),
                x: 0,
                y: 0,
                scale: 1.5,
                primary: true,
                brightness: 100.0,
                diagonal_inches: Some(27.0),
            },
            DisplayOutputConfig {
                connector: "eDP-1".to_string(),
                name: "Laptop Panel".to_string(),
                width: 1920,
                height: 1080,
                refresh_rate: 60.0,
                modes: Vec::new(),
                x: 2560,
                y: 0,
                scale: 1.25,
                primary: false,
                brightness: 100.0,
                diagonal_inches: None,
            },
        ];

        assert_eq!(cfg.outputs[1].effective_diagonal(), None);
        assert_eq!(cfg.outputs[1].ppi(), None);
        assert_eq!(cfg.outputs[1].physical_size_mm(), None);

        cfg.set_output_scale(0, 1.5);
        // Al desconocerse la diagonal de eDP-1, no debe recalcular su escala asumiendo 27".
        assert!((cfg.outputs[1].scale - 1.25).abs() < 0.001);
    }

    #[test]
    fn test_recommended_scale_from_detected_ppi() {
        assert_eq!(
            DisplayOutputConfig::recommended_scale(3840, 2160, Some(27.0)),
            1.5
        );
        assert_eq!(
            DisplayOutputConfig::recommended_scale(1920, 1080, Some(15.6)),
            1.25
        );
        assert_eq!(
            DisplayOutputConfig::recommended_scale(1920, 1080, Some(24.0)),
            1.0
        );
        assert_eq!(
            DisplayOutputConfig::recommended_scale(5120, 2880, Some(27.0)),
            2.0
        );
        assert_eq!(
            DisplayOutputConfig::recommended_scale(1920, 1080, None),
            1.0
        );
        assert_eq!(
            DisplayOutputConfig::recommended_scale(3840, 2160, None),
            2.0
        );
    }

    #[test]
    fn test_legacy_display_config_without_modes_still_loads() {
        let legacy = r#"
connector = "DP-1"
name = "DisplayPort"
width = 3840
height = 2160
refresh_rate = 60.0
x = 0
y = 0
scale = 2.0
primary = true
"#;
        let output: DisplayOutputConfig = toml::from_str(legacy).unwrap();
        assert!(output.modes.is_empty());
        assert_eq!(output.width, 3840);
    }

    #[test]
    fn test_setup_electron_ide_configurations_creates_and_updates_settings() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let config_dir = std::env::temp_dir().join(format!("malus-test-ide-{}", unique));
        let _ = std::fs::remove_dir_all(&config_dir);
        std::fs::create_dir_all(&config_dir).unwrap();

        // 1. Probar creación limpia
        setup_electron_ide_configurations(&config_dir);

        let antigravity_settings = config_dir.join("Antigravity IDE/User/settings.json");
        assert!(antigravity_settings.exists());
        let content: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&antigravity_settings).unwrap()).unwrap();
        assert_eq!(content["window.titleBarStyle"], "custom");
        assert_eq!(content["window.controlsStyle"], "custom");

        // 2. Probar actualización preservando otras configuraciones del usuario
        let code_user_dir = config_dir.join("Code/User");
        std::fs::create_dir_all(&code_user_dir).unwrap();
        let code_settings = code_user_dir.join("settings.json");
        std::fs::write(
            &code_settings,
            r#"{"editor.fontSize": 14, "window.controlsStyle": "native"}"#,
        )
        .unwrap();

        setup_electron_ide_configurations(&config_dir);

        let updated: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&code_settings).unwrap()).unwrap();
        assert_eq!(updated["editor.fontSize"], 14);
        assert_eq!(updated["window.controlsStyle"], "custom");
        assert_eq!(updated["window.titleBarStyle"], "custom");

        let codium_settings = config_dir.join("VSCodium/User/settings.json");
        assert!(codium_settings.exists());

        let _ = std::fs::remove_dir_all(&config_dir);
    }

    #[test]
    fn test_resolve_electron_ide_wrapper() {
        assert!(resolve_electron_ide_wrapper("firefox").is_none());
        assert!(resolve_electron_ide_wrapper("nautilus").is_none());
        // Debe reconocer comandos válidos si existe el wrapper en ~/.local/bin o /usr/local/bin
        if let Some(wrapper) = resolve_electron_ide_wrapper("antigravity-ide") {
            assert!(wrapper.to_string_lossy().contains("wrapper"));
        }
        if let Some(wrapper) = resolve_electron_ide_wrapper("code") {
            assert!(wrapper.to_string_lossy().contains("wrapper"));
        }
    }

    #[test]
    fn test_setup_firefox_configuration_creates_and_updates_profiles() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let config_dir = std::env::temp_dir().join(format!("malus-test-firefox-{}", unique));
        let _ = std::fs::remove_dir_all(&config_dir);
        std::fs::create_dir_all(&config_dir).unwrap();

        // 1. Probar inicialización limpia (sin perfiles previos)
        setup_firefox_configuration(&config_dir);

        let default_css = config_dir.join("mozilla/firefox/default-release/chrome/userChrome.css");
        assert!(default_css.exists());
        let css_content = std::fs::read_to_string(&default_css).unwrap();
        assert!(css_content.contains("Malus DE - macOS Traffic Light Controls for Mozilla Firefox"));
        assert!(css_content.contains(".titlebar-close"));

        let default_user_js = config_dir.join("mozilla/firefox/default-release/user.js");
        assert!(default_user_js.exists());
        let user_js_content = std::fs::read_to_string(&default_user_js).unwrap();
        assert!(user_js_content.contains("toolkit.legacyUserProfileCustomizations.stylesheets"));

        // 2. Probar actualización en perfil existente
        let custom_profile = config_dir.join("mozilla/firefox/custom.profile");
        std::fs::create_dir_all(&custom_profile).unwrap();
        let custom_prefs = custom_profile.join("prefs.js");
        std::fs::write(&custom_prefs, "// Dummy prefs\n").unwrap();
        let custom_user_js = custom_profile.join("user.js");
        std::fs::write(&custom_user_js, "user_pref(\"browser.startup.page\", 3);\n").unwrap();

        setup_firefox_configuration(&config_dir);

        let custom_css = custom_profile.join("chrome/userChrome.css");
        assert!(custom_css.exists());
        let updated_user_js = std::fs::read_to_string(&custom_user_js).unwrap();
        assert!(updated_user_js.contains("browser.startup.page"));
        assert!(updated_user_js.contains("toolkit.legacyUserProfileCustomizations.stylesheets"));

        let _ = std::fs::remove_dir_all(&config_dir);
    }

    #[test]
    fn test_setup_default_mime_applications_registers_package_managers_and_preserves_user_apps() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let config_dir = std::env::temp_dir().join(format!("malus-test-mime-{}", unique));
        let _ = std::fs::remove_dir_all(&config_dir);
        std::fs::create_dir_all(&config_dir).unwrap();

        // 1. Inicializar con archivo preexistente que contiene preferencias de usuario
        let initial_mime = r#"[Default Applications]
text/html=brave-origin.desktop
image/png=org.gnome.Loupe.desktop
inode/directory=org.gnome.Nautilus.desktop

[Added Associations]
image/png=org.gnome.Loupe.desktop;
"#;
        std::fs::write(config_dir.join("mimeapps.list"), initial_mime).unwrap();

        setup_default_mime_applications(&config_dir);

        let content = std::fs::read_to_string(config_dir.join("mimeapps.list")).unwrap();
        // Verificar que preserva las asociaciones existentes del usuario
        assert!(content.contains("text/html=brave-origin.desktop"));
        assert!(content.contains("image/png=org.gnome.Loupe.desktop"));
        // Vista Previa solo ocupa los huecos: lo que ya tenía aplicación no se toca
        assert!(!content.contains("image/png=dev.malus.Preview.desktop"));
        assert!(content.contains("application/pdf=dev.malus.Preview.desktop"));
        assert!(content.contains("model/obj=dev.malus.Preview.desktop"));
        // Verificar que establece Branches como predeterminado para carpetas y papelera
        assert!(content.contains("inode/directory=dev.malus.Branches.desktop"));
        assert!(content.contains("x-scheme-handler/trash=dev.malus.Branches.desktop"));
        // Verificar que agrega las asociaciones de paquetes hacia GNOME Software
        assert!(content.contains("application/x-rpm=gnome-software-local-file-packagekit.desktop"));
        assert!(content.contains(
            "application/x-redhat-package-manager=gnome-software-local-file-packagekit.desktop"
        ));
        assert!(
            content.contains("application/vnd.flatpak=gnome-software-local-file-flatpak.desktop")
        );
        assert!(content
            .contains("application/vnd.flatpak.ref=dev.malus.Store.desktop"));
        assert!(content
            .contains("application/vnd.flatpak.repo=dev.malus.Store.desktop"));
        assert!(content.contains("application/x-deb=gnome-software-local-file-packagekit.desktop"));

        let _ = std::fs::remove_dir_all(&config_dir);
    }

    #[test]
    fn test_ensure_keyfile_button_layout_enforces_left_traffic_lights() {
        let temp_dir = std::env::temp_dir().join("malus_test_keyfile_isolation");
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();
        let keyfile_path = temp_dir.join("keyfile");

        // Caso 1: Archivo con sección GNOME modificada por GNOME Tweaks (controles a la derecha)
        let gnometweaks_content = r#"[org/gnome/desktop/wm/preferences]
button-layout=':minimize,maximize,close'

[org/gnome/desktop/interface]
color-scheme='prefer-dark'
gtk-theme='Adwaita'
"#;
        std::fs::write(&keyfile_path, gnometweaks_content).unwrap();

        ensure_keyfile_button_layout(&keyfile_path).unwrap();

        let updated = std::fs::read_to_string(&keyfile_path).unwrap();
        assert!(updated.contains("button-layout='close,minimize,maximize:'"));
        assert!(!updated.contains(":minimize,maximize,close"));
        assert!(updated.contains("color-scheme='prefer-dark'"));
        assert!(updated.contains("gtk-theme='Adwaita'"));

        // Caso 2: Archivo sin sección de wm preferences
        let no_wm_content = r#"[org/gnome/desktop/interface]
color-scheme='prefer-dark'
"#;
        std::fs::write(&keyfile_path, no_wm_content).unwrap();
        ensure_keyfile_button_layout(&keyfile_path).unwrap();

        let updated2 = std::fs::read_to_string(&keyfile_path).unwrap();
        assert!(updated2.contains("[org/gnome/desktop/wm/preferences]"));
        assert!(updated2.contains("button-layout='close,minimize,maximize:'"));
        assert!(updated2.contains("color-scheme='prefer-dark'"));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_write_file_atomic_if_changed_skips_unchanged_and_updates_modified() {
        let temp_dir = std::env::temp_dir().join("malus_test_atomic_write");
        let _ = std::fs::remove_dir_all(&temp_dir);
        let file_path = temp_dir.join("sub").join("config.css");

        // Primera escritura: crea directorios padre y devuelve true
        assert!(write_file_atomic_if_changed(&file_path, "body { color: white; }\n").unwrap());
        assert_eq!(
            std::fs::read_to_string(&file_path).unwrap(),
            "body { color: white; }\n"
        );

        // Contenido idéntico: no-op, devuelve false y no deja archivos temporales
        assert!(!write_file_atomic_if_changed(&file_path, "body { color: white; }\n").unwrap());

        // Contenido distinto: actualiza atómicamente y devuelve true
        assert!(write_file_atomic_if_changed(&file_path, "body { color: black; }\n").unwrap());
        assert_eq!(
            std::fs::read_to_string(&file_path).unwrap(),
            "body { color: black; }\n"
        );

        let left_tmp = std::fs::read_dir(temp_dir.join("sub"))
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().contains(".tmp."));
        assert!(!left_tmp);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_upsert_keyfile_entries_preserves_unrelated_keys_and_skips_noop() {
        let temp_dir = std::env::temp_dir().join("malus_test_upsert_keyfile");
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();
        let keyfile_path = temp_dir.join("keyfile");

        let initial = r#"[org/gnome/desktop/wm/preferences]
button-layout='close,minimize,maximize:'
focus-mode='click'

[org/gnome/desktop/interface]
cursor-theme='macOS'
color-scheme='prefer-light'

[org/gnome/settings-daemon/plugins/xsettings]
overrides={'Gtk/ShellShowsAppMenu': <1>}
"#;
        std::fs::write(&keyfile_path, initial).unwrap();

        let changed = upsert_keyfile_entries(
            &keyfile_path,
            &[(
                "org/gnome/desktop/interface",
                &[
                    ("color-scheme", "'prefer-dark'"),
                    ("gtk-theme", "'Adwaita'"),
                ],
            )],
        )
        .unwrap();
        assert!(changed);

        let after = std::fs::read_to_string(&keyfile_path).unwrap();
        assert!(after.contains("color-scheme='prefer-dark'"));
        assert!(after.contains("gtk-theme='Adwaita'"));
        assert!(after.contains("cursor-theme='macOS'"));
        assert!(after.contains("focus-mode='click'"));
        assert!(after.contains("overrides={'Gtk/ShellShowsAppMenu': <1>}"));

        // Segunda llamada idéntica: devuelve false (sin reescritura ni inotify extra)
        let changed_again = upsert_keyfile_entries(
            &keyfile_path,
            &[(
                "org/gnome/desktop/interface",
                &[
                    ("color-scheme", "'prefer-dark'"),
                    ("gtk-theme", "'Adwaita'"),
                ],
            )],
        )
        .unwrap();
        assert!(!changed_again);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_ensure_default_icon_theme_settings_upgrades_adwaita_and_preserves_custom() {
        let temp_dir = std::env::temp_dir().join("malus_test_icon_theme_defaults");
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();
        let keyfile = temp_dir.join("keyfile");
        let gtk3 = temp_dir.join("gtk3.ini");
        let gtk4 = temp_dir.join("gtk4.ini");

        std::fs::write(
            &keyfile,
            "[org/gnome/desktop/interface]\nicon-theme='Adwaita'\n",
        )
        .unwrap();
        std::fs::write(&gtk3, "[Settings]\ngtk-icon-theme-name=Adwaita\n").unwrap();
        std::fs::write(&gtk4, "[Settings]\ngtk-theme-name=Adwaita\n").unwrap();

        ensure_default_icon_theme_settings(&keyfile, &gtk3, &gtk4, true).unwrap();

        assert!(std::fs::read_to_string(&keyfile)
            .unwrap()
            .contains("icon-theme='Malus-Dark'"));
        assert!(std::fs::read_to_string(&gtk3)
            .unwrap()
            .contains("gtk-icon-theme-name=Malus-Dark"));
        assert!(std::fs::read_to_string(&gtk4)
            .unwrap()
            .contains("gtk-icon-theme-name=Malus-Dark"));

        // Preserva tema personalizado del usuario
        std::fs::write(
            &keyfile,
            "[org/gnome/desktop/interface]\nicon-theme='Papirus'\n",
        )
        .unwrap();
        ensure_default_icon_theme_settings(&keyfile, &gtk3, &gtk4, false).unwrap();
        assert!(std::fs::read_to_string(&keyfile)
            .unwrap()
            .contains("icon-theme='Papirus'"));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn dock_config_defaults_app_switcher_style_to_deck_when_missing() {
        let toml_without_field = r#"
position = "bottom"
style = "floating"
icon_size = 48
magnification_enabled = true
magnification_max_size = 62
floating_gap = 4
corner_radius = 24
background_opacity = 0.7
blur_strength = 24
genie_effect = true
indicator_style = "dot"
apps = []
"#;
        let parsed: DockConfig = toml::from_str(toml_without_field).unwrap();
        assert_eq!(parsed.app_switcher_style, AppSwitcherStyle::Deck);

        let toml_classic = format!("{toml_without_field}app_switcher_style = \"classic\"\n");
        let parsed_classic: DockConfig = toml::from_str(&toml_classic).unwrap();
        assert_eq!(parsed_classic.app_switcher_style, AppSwitcherStyle::Classic);

        let toml_row = format!("{toml_without_field}app_switcher_style = \"row\"\n");
        let parsed_row: DockConfig = toml::from_str(&toml_row).unwrap();
        assert_eq!(parsed_row.app_switcher_style, AppSwitcherStyle::Row);
    }

    #[test]
    fn test_ensure_default_font_settings_and_fontconfig_inter() {
        let temp_dir = std::env::temp_dir().join("malus_test_font_inter");
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();

        let keyfile_path = temp_dir.join("keyfile");
        let gtk3_ini = temp_dir.join("gtk3.ini");
        let gtk4_ini = temp_dir.join("gtk4.ini");

        // Caso 1: keyfile sin font-name y gtk3 con valor legado "Adwaita Sans 11"
        std::fs::write(
            &keyfile_path,
            "[org/gnome/desktop/interface]\ncolor-scheme='prefer-dark'\n",
        )
        .unwrap();
        std::fs::write(&gtk3_ini, "[Settings]\ngtk-font-name=Adwaita Sans 11\n").unwrap();
        // Caso 2: gtk4 ya tiene una fuente personalizada del usuario, debe preservarse
        std::fs::write(&gtk4_ini, "[Settings]\ngtk-font-name=IBM Plex Sans 10\n").unwrap();

        ensure_default_font_settings(&keyfile_path, &gtk3_ini, &gtk4_ini).unwrap();
        ensure_isolated_fontconfig_inter(&temp_dir).unwrap();

        let kf_after = std::fs::read_to_string(&keyfile_path).unwrap();
        assert!(kf_after.contains("font-name='Inter 11'"));
        assert!(kf_after.contains("document-font-name='Inter 11'"));
        assert!(kf_after.contains("font-antialiasing='grayscale'"));
        assert!(kf_after.contains("font-hinting='slight'"));
        assert!(kf_after.contains("font-rendering='manual'"));
        assert!(kf_after.contains("font-rgba-order='rgb'"));

        let gtk3_after = std::fs::read_to_string(&gtk3_ini).unwrap();
        assert!(gtk3_after.contains("gtk-font-name=Inter 11"));
        assert!(gtk3_after.contains("gtk-xft-hintstyle=hintslight"));
        assert!(gtk3_after.contains("gtk-xft-rgba=none"));
        assert!(!gtk3_after.contains("gtk-hint-font-metrics=1"));

        let gtk4_after = std::fs::read_to_string(&gtk4_ini).unwrap();
        assert!(gtk4_after.contains("gtk-font-name=IBM Plex Sans 10"));
        assert!(gtk4_after.contains("gtk-xft-hintstyle=hintslight"));
        assert!(gtk4_after.contains("gtk-hint-font-metrics=1"));

        let fc_conf = temp_dir.join("fontconfig/conf.d/10-malus-inter.conf");
        let fc_content = std::fs::read_to_string(&fc_conf).unwrap();
        assert!(fc_content.contains("<family>Inter</family>"));
        assert!(fc_content.contains("<family>sans-serif</family>"));
        assert!(fc_content.contains("<const>hintslight</const>"));
        assert!(fc_content.contains("<const>none</const>"));
        assert!(fc_content.contains("<bool>true</bool>"));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn branches_config_defaults_match_desktop_icon_size_and_metrics() {
        let branches = BranchesConfig::default();
        let desktop = DesktopIconsConfig::default();

        assert_eq!(branches.icon_size, 70);
        assert_eq!(desktop.icon_size, 63);
        assert_eq!(branches.new_window_target, BranchesConfig::TARGET_HOME);
        assert!(branches.sidebar_show_pictures);
        assert!(!branches.sidebar_show_cloud_storage);
        assert_eq!(branches.terminal_drawer_height, 343);
        assert!(branches.icon_grid_metrics().icon_size >= desktop.icon_grid_metrics().icon_size);

        let custom = BranchesConfig {
            icon_size: 200,
            grid_spacing: 60,
            text_size: 20,
            list_icon_size: 8,
            show_hidden: true,
            ..BranchesConfig::default()
        };
        assert_eq!(
            custom.clamped_icon_size(),
            BranchesConfig::MAX_ICON_SIZE as i32
        );
        assert_eq!(
            custom.clamped_grid_spacing(),
            BranchesConfig::MAX_GRID_SPACING as i32
        );
        assert_eq!(
            custom.clamped_text_size(),
            BranchesConfig::MAX_TEXT_SIZE as i32
        );
        assert_eq!(
            custom.clamped_list_icon_size(),
            BranchesConfig::MIN_LIST_ICON_SIZE as i32
        );
    }

    #[test]
    fn branches_toolbar_config_normalizes_items_and_display_mode() {
        let def = BranchesConfig::default();
        assert_eq!(def.normalized_toolbar_items(), BranchesConfig::default_toolbar_items());
        assert_eq!(
            def.normalized_toolbar_display_mode(),
            BranchesConfig::TOOLBAR_DISPLAY_ICON_ONLY
        );

        let custom = BranchesConfig {
            toolbar_items: vec![
                "back_forward".to_string(),
                "unknown_widget".to_string(),
                "space".to_string(),
                "space".to_string(),
                "eject".to_string(),
                "eject".to_string(),
                "flexible_space".to_string(),
                "flexible_space".to_string(),
            ],
            toolbar_display_mode: "icon_and_text".to_string(),
            ..BranchesConfig::default()
        };
        assert_eq!(
            custom.normalized_toolbar_items(),
            vec![
                "back_forward",
                "title",
                "space",
                "space",
                "eject",
                "flexible_space",
                "flexible_space",
            ]
        );
        assert_eq!(
            custom.normalized_toolbar_display_mode(),
            BranchesConfig::TOOLBAR_DISPLAY_ICON_AND_TEXT
        );

        let empty = BranchesConfig {
            toolbar_items: vec![],
            toolbar_display_mode: "invalid".to_string(),
            ..BranchesConfig::default()
        };
        assert_eq!(empty.normalized_toolbar_items(), BranchesConfig::default_toolbar_items());
        assert_eq!(
            empty.normalized_toolbar_display_mode(),
            BranchesConfig::TOOLBAR_DISPLAY_ICON_ONLY
        );
    }

    #[test]
    fn default_bundled_wallpaper_exists_and_seeds_new_config_dir() {
        let bundled = default_bundled_wallpaper_path()
            .expect("El wallpaper predeterminado empaquetado debe existir en assets/wallpapers/");
        assert!(bundled.is_file());
        assert_eq!(
            bundled.file_name().and_then(|n| n.to_str()),
            Some(DEFAULT_WALLPAPER_FILENAME)
        );

        let temp_dir = std::env::temp_dir().join(format!(
            "malus-wallpaper-seed-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&temp_dir).unwrap();

        ensure_default_wallpaper(&temp_dir);
        assert!(temp_dir.join("wallpaper.webp").is_file());

        // Si el usuario eligió explícitamente el degradado, no debe sobrescribirse
        let _ = std::fs::remove_file(temp_dir.join("wallpaper.webp"));
        std::fs::write(temp_dir.join(".wallpaper-gradient"), "aurora\n").unwrap();
        ensure_default_wallpaper(&temp_dir);
        assert!(!temp_dir.join("wallpaper.webp").exists());

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn resolve_folder_tint_rgb_follows_mode_and_accent() {
        // Automático con Multicolor (0) -> azul cielo Colloid (#60c0f0)
        assert_eq!(resolve_folder_tint_rgb(0, 0), (0.376, 0.753, 0.941));
        // Automático con Morado (2) -> sigue al acento
        assert_eq!(resolve_folder_tint_rgb(0, 2), ACCENT_COLORS[2].1);
        // Azul clásico siempre azul
        assert_eq!(resolve_folder_tint_rgb(1, 4), (0.376, 0.753, 0.941));
        // Color de énfasis explícito
        assert_eq!(resolve_folder_tint_rgb(2, 5), ACCENT_COLORS[5].1);
        // Grafito
        assert_eq!(resolve_folder_tint_rgb(3, 5), (0.55, 0.55, 0.58));
    }

    #[test]
    fn sidebar_icon_metrics_and_css_scale_cleanly() {
        let small = sidebar_icon_metrics(0);
        let medium = sidebar_icon_metrics(1);
        let large = sidebar_icon_metrics(2);

        assert_eq!(small.icon_px, 14);
        assert_eq!(medium.icon_px, 16);
        assert_eq!(large.icon_px, 20);
        assert!(small.row_height < medium.row_height && medium.row_height < large.row_height);

        let css_large = sidebar_icon_size_css(2);
        assert!(css_large.contains(".malus-sidebar-icon"));
        assert!(css_large.contains("-gtk-icon-size: 20px;"));
        assert!(css_large.contains("font-size: 14px;"));
    }

    #[test]
    fn menubar_config_defaults_roundtrip_and_clock_format() {
        let def = MenuBarConfig::default();
        assert_eq!(def.auto_hide_mode, 0);
        assert!(!def.show_background);
        assert_eq!(def.recent_items_count, 10);
        assert!(def.show_gallery_suggestions);
        assert!(!def.canopy && !def.wifi && !def.battery && !def.bluetooth && !def.airdrop);

        let serialized = toml::to_string_pretty(&def).unwrap();
        let parsed: MenuBarConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(def, parsed);

        assert_eq!(def.clock_strftime_format(true), "%a %-d %b  %H:%M");
        let mut sec_12h = def;
        sec_12h.clock_24h = false;
        sec_12h.clock_show_am_pm = true;
        sec_12h.clock_show_seconds = true;
        sec_12h.clock_flash_separators = true;
        assert_eq!(sec_12h.clock_strftime_format(true), "%a %-d %b  %-I:%M:%S %p");
        assert_eq!(sec_12h.clock_strftime_format(false), "%a %-d %b  %-I %M %S %p");
    }

    #[test]
    fn desktop_dock_and_dock_config_defaults_roundtrip_cleanly() {
        let dock_def = DockConfig::default();
        assert!(!dock_def.auto_hide);
        assert!(dock_def.animate_opening);
        assert!(dock_def.show_indicators);
        assert!(!dock_def.show_recent_apps);
        assert!(!dock_def.minimize_to_app_icon);
        assert_eq!(dock_def.titlebar_double_click_action, 0);
        assert!((dock_def.dock_corner_radius() - 48.0).abs() < f32::EPSILON);
        assert_eq!(dock_def.dock_corner_radii(), (48.0, 48.0));
        let mut dock_auto = dock_def.clone();
        dock_auto.corner_radius_top = None;
        dock_auto.corner_radius_bottom = None;
        let mut dock_large = dock_auto.clone();
        dock_large.icon_size = 96;
        assert!(dock_large.dock_corner_radius() > dock_auto.dock_corner_radius());
        let mut dock_classic = dock_def.clone();
        dock_classic.floating_gap = 0;
        dock_classic.corner_radius_top = Some(12);
        dock_classic.corner_radius_bottom = Some(0);
        assert_eq!(dock_classic.dock_corner_radii(), (12.0, 0.0));
        let dock_classic_toml = toml::to_string_pretty(&dock_classic).unwrap();
        let dock_classic_parsed: DockConfig = toml::from_str(&dock_classic_toml).unwrap();
        assert_eq!(dock_classic_parsed.floating_gap, 0);
        assert_eq!(dock_classic_parsed.dock_corner_radii(), (12.0, 0.0));

        let dd_def = DesktopDockConfig::default();
        assert!(dd_def.show_items_on_desktop);
        assert!(dd_def.black_hole_close_effect);
        assert!(!dd_def.show_items_in_stage_manager);
        assert!(dd_def.drag_to_edges_tile && dd_def.drag_to_top_maximize);
        assert!(!dd_def.tiled_windows_have_margins);
        let serialized = toml::to_string_pretty(&dd_def).unwrap();
        let parsed: DesktopDockConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(dd_def, parsed);
        let keys = DesktopDockConfig { show_desktop_key: MissionKey::F11, app_windows_key: MissionKey::RightOption, ..Default::default() };
        let text = toml::to_string(&keys).unwrap();
        assert!(text.contains("show_desktop_key = \"f11\"") && text.contains("app_windows_key = \"right_option\""));
        assert_eq!(toml::from_str::<DesktopDockConfig>(&text).unwrap(), keys);
        assert_eq!((MissionKey::F11.function_number(), MissionKey::LeftShift.function_number()), (Some(11), None));
        let legacy_parsed: DesktopDockConfig = toml::from_str("show_items_on_desktop = false\n").unwrap();
        assert!(legacy_parsed.black_hole_close_effect);
        assert!(!legacy_parsed.jelly_windows);
        assert_eq!(legacy_parsed.jelly_strength(), 0.3);
        let too_much: DesktopDockConfig = toml::from_str("jelly_windows_strength = 250").unwrap();
        assert_eq!(too_much.jelly_strength(), 1.0);
    }

    #[test]
    fn syncs_titlebar_double_click_action_to_gtk_and_wm_preferences() {
        let dir = std::env::temp_dir().join(format!(
            "malus-dblclick-test-{}-{}",
            std::process::id(),
            super::ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();

        for (code, expected) in [(0, "toggle-maximize"), (1, "minimize"), (2, "none")] {
            super::sync_titlebar_double_click_action(&dir, code).unwrap();
            let gtk3 = std::fs::read_to_string(dir.join("gtk-3.0/settings.ini")).unwrap();
            let gtk4 = std::fs::read_to_string(dir.join("gtk-4.0/settings.ini")).unwrap();
            let keyfile =
                std::fs::read_to_string(dir.join("glib-2.0/settings/keyfile")).unwrap();
            assert!(gtk3.contains(&format!("gtk-titlebar-double-click={expected}")));
            assert!(gtk4.contains(&format!("gtk-titlebar-double-click={expected}")));
            assert!(keyfile.contains("[org/gnome/desktop/wm/preferences]"));
            assert!(keyfile.contains(&format!("action-double-click-titlebar='{expected}'")));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wallpaper_config_parses_hex_and_persists_in_dir() {
        assert_eq!(parse_wallpaper_hex_color("#4da6c2"), Some((0x4D, 0xA6, 0xC2)));
        assert_eq!(parse_wallpaper_hex_color("000000"), Some((0, 0, 0)));
        assert_eq!(parse_wallpaper_hex_color("bad"), None);
        assert_eq!(
            normalize_wallpaper_hex_color("6c6ea0"),
            Some("#6C6EA0".to_string())
        );

        let dir = std::env::temp_dir().join(format!(
            "malus-wallpaper-cfg-test-{}-{}",
            std::process::id(),
            super::ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(dir.join(".wallpaper-gradient"), b"1").unwrap();
        let migrated = WallpaperConfig::load_in(&dir);
        assert_eq!(migrated.mode, WallpaperMode::Gradient);

        let mut cfg = WallpaperConfig::default();
        cfg.mode = WallpaperMode::SolidColor;
        cfg.fit_mode = WallpaperFitMode::Fit;
        cfg.color_hex = "#C86B6C".to_string();
        cfg.custom_colors.push("#123456".to_string());
        cfg.custom_photos.push("/tmp/foto.png".to_string());
        cfg.save_in(&dir).unwrap();

        let loaded = WallpaperConfig::load_in(&dir);
        assert_eq!(loaded, cfg);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn display_output_brightness_defaults_to_100_and_external_skips_sysfs() {
        let toml_src = r#"
            connector = "DP-1"
            name = "Mi Monitor"
            width = 2560
            height = 1440
            refresh_rate = 60.0
            x = 0
            y = 0
            scale = 1.0
            primary = true
        "#;
        let parsed: DisplayOutputConfig = toml::from_str(toml_src).unwrap();
        assert_eq!(parsed.brightness, 100.0);
        assert!(is_builtin_connector_name("card0-eDP-1"));
        assert!(!is_builtin_connector_name("card0-DP-1"));
        assert!(!connector_has_hardware_backlight("DP-1"));
        assert!(!connector_has_hardware_backlight("HDMI-A-1"));
    }

    #[test]
    fn focus_config_schedule_allowed_apps_urgent_and_custom_modes_work() {
        let mut cfg = FocusConfig::default();
        assert_eq!(cfg.modes.len(), 2);
        assert_eq!(cfg.should_silence_notification_at("Firefox", "firefox", 1, 12, 0), (false, false));

        // Activar No molestar manualmente (silencia normales y urgentes por defecto)
        cfg.active_focus_id = Some("do-not-disturb".to_string());
        cfg.mode_by_id_mut("do-not-disturb")
            .unwrap()
            .allowed_apps
            .push("Signal".to_string());
        cfg.mode_by_id_mut("do-not-disturb").unwrap().silence_badges = true;

        assert_eq!(cfg.should_silence_notification_at("Firefox", "firefox", 1, 12, 0), (true, true));
        assert_eq!(cfg.should_silence_notification_at("Signal", "signal-desktop", 1, 12, 0), (false, false));

        // Horario nocturno 22:00 -> 07:00 en Menos interrupciones (permite urgentes)
        cfg.active_focus_id = None;
        let ri = cfg.mode_by_id_mut("reduce-interruptions").unwrap();
        ri.schedule.enabled = true;
        ri.schedule.start_hour = 22;
        ri.schedule.end_hour = 7;

        assert_eq!(cfg.should_silence_notification_at("Firefox", "firefox", 1, 23, 30), (true, false));
        assert_eq!(cfg.should_silence_notification_at("Firefox", "firefox", 2, 23, 30), (false, false));
        assert_eq!(cfg.should_silence_notification_at("Firefox", "firefox", 1, 14, 0), (false, false));

        // Crear y eliminar enfoque personalizado; los integrados no se eliminan
        let custom_id = cfg.add_custom_mode("Trabajo", "applications-office-symbolic", "blue");
        assert!(cfg.mode_by_id(&custom_id).is_some());
        assert!(!cfg.remove_custom_mode("do-not-disturb"));
        assert!(cfg.remove_custom_mode(&custom_id));
        assert!(cfg.mode_by_id(&custom_id).is_none());
    }

    #[test]
    fn screentime_config_usage_limits_and_passcode_work() {
        let _guard = I18N_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::i18n::set_language(crate::i18n::Language::Es);

        let mut cfg = ScreenTimeConfig::default();
        assert_eq!(ScreenTimeConfig::format_minutes_es(0), "0 min");
        assert_eq!(ScreenTimeConfig::format_minutes_es(45), "45 min");
        assert_eq!(ScreenTimeConfig::format_minutes_es(120), "2 h");
        assert_eq!(ScreenTimeConfig::format_minutes_es(224), "3 h 44 min");

        assert_eq!(cfg.limit_summary_label(), "Sin límite");
        cfg.all_limit_hours = 18;
        assert_eq!(cfg.limit_summary_label(), "Hasta 18 h");
        cfg.all_limit_hours = 30;
        assert_eq!(cfg.limit_summary_label(), "Hasta 23 h");

        crate::i18n::set_language(crate::i18n::Language::En);
        assert_eq!(ScreenTimeConfig::format_minutes_es(120), "2 hr");
        assert_eq!(ScreenTimeConfig::format_minutes_es(224), "3 hr 44 min");
        assert_eq!(cfg.limit_summary_label(), "Up to 23 hr");
        cfg.all_limit_hours = 0;
        assert_eq!(cfg.limit_summary_label(), "No Limit");
        crate::i18n::set_language(crate::i18n::Language::Es);

        // Barras semanales y promedio diario
        let (today_key, _) = local_date_key_with_offset_days(0);
        let (prev_key, _) = local_date_key_with_offset_days(-1);
        cfg.daily_minutes.insert(today_key, 120);
        cfg.daily_minutes.insert(prev_key, 60);
        let bars = cfg.last_7_days_bars();
        assert_eq!(bars.len(), 7);
        assert_eq!(bars[5].1, 60);
        assert_eq!(bars[6].1, 120);
        assert_eq!(cfg.average_daily_minutes(), 90);

        // Desactivar seguimiento de actividad devuelve 0 en barras y promedio
        cfg.activity_tracking = false;
        assert_eq!(cfg.average_daily_minutes(), 0);
        assert!(cfg.last_7_days_bars().iter().all(|(_, m)| *m == 0));

        // Código de 4 dígitos
        assert!(!cfg.has_passcode());
        assert!(!cfg.set_passcode("12"));
        assert!(!cfg.set_passcode("abcd"));
        assert!(cfg.set_passcode("4829"));
        assert!(cfg.has_passcode());
        assert!(cfg.verify_passcode("4829"));
        assert!(!cfg.verify_passcode("0000"));
        cfg.clear_passcode();
        assert!(!cfg.has_passcode());
        assert!(!cfg.verify_passcode("4829"));
    }

    #[test]
    fn lockscreen_config_defaults_roundtrip_and_helpers_work() {
        let mut cfg = LockScreenConfig::default();
        assert_eq!(cfg.battery_display_off_secs, 120);
        assert_eq!(cfg.ac_display_off_secs, 600);
        assert_eq!(cfg.require_password_after_secs, 300);
        assert!(!cfg.show_password_hints);
        assert!(!cfg.show_lock_message);
        assert!(cfg.show_live_activities);
        assert_eq!(cfg.login_window_mode, LoginWindowMode::UserList);
        assert!(cfg.show_power_buttons);
        assert_eq!(cfg.effective_lock_message(), None);
        assert_eq!(cfg.effective_password_hint(), None);

        cfg.show_lock_message = true;
        cfg.lock_message = "  Si lo encuentras llama al 555-0100  ".to_string();
        assert_eq!(
            cfg.effective_lock_message(),
            Some("Si lo encuentras llama al 555-0100")
        );

        cfg.show_password_hints = true;
        cfg.password_hint = "Nombre de mi mascota".to_string();
        assert_eq!(cfg.effective_password_hint(), Some("Nombre de mi mascota"));

        cfg.login_window_mode = LoginWindowMode::NameAndPassword;
        cfg.show_power_buttons = false;

        let dir = std::env::temp_dir().join(format!(
            "malus-lockscreen-cfg-test-{}-{}",
            std::process::id(),
            super::ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        cfg.save_in(&dir).unwrap();
        let loaded = LockScreenConfig::load_in(&dir);
        assert_eq!(loaded, cfg);

        cfg.sync_gsettings_keyfile(&dir);
        let keyfile = std::fs::read_to_string(dir.join("glib-2.0/settings/keyfile")).unwrap();
        assert!(keyfile.contains("idle-delay=uint32 600"));
        assert!(keyfile.contains("lock-enabled=true"));
        assert!(keyfile.contains("lock-delay=uint32 300"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn privacy_config_defaults_and_roundtrip_work() {
        let mut cfg = PrivacyConfig::default();
        assert_eq!(cfg.allow_apps_from, 1);
        assert!(cfg.sensitive_content_warning);
        assert!(cfg.intelligence_report);
        assert!(!cfg.lockdown_mode);
        assert!(!cfg.require_admin_for_system_prefs);

        cfg.allow_apps_from = 2;
        cfg.sensitive_content_warning = false;
        cfg.lockdown_mode = true;
        cfg.require_admin_for_system_prefs = true;

        let dir = std::env::temp_dir().join(format!(
            "malus-privacy-cfg-test-{}-{}",
            std::process::id(),
            super::ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        cfg.save_in(&dir).unwrap();
        assert_eq!(PrivacyConfig::load_in(&dir), cfg);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn biometrics_config_defaults_and_roundtrip_work() {
        let mut cfg = BiometricsConfig::default();
        assert!(cfg.unlock_with_biometrics);
        assert!(cfg.biometrics_for_payments);
        assert!(cfg.biometrics_for_store_purchases);
        assert!(cfg.biometrics_for_autofill);
        assert!(cfg.biometrics_for_fast_user_switch);

        cfg.unlock_with_biometrics = false;
        cfg.biometrics_for_autofill = false;

        let dir = std::env::temp_dir().join(format!(
            "malus-biometrics-cfg-test-{}-{}",
            std::process::id(),
            super::ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        cfg.save_in(&dir).unwrap();
        assert_eq!(BiometricsConfig::load_in(&dir), cfg);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn internet_accounts_config_crud_and_summary_work() {
        let _guard = I18N_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::i18n::set_language(crate::i18n::Language::Es);

        let mut cfg = InternetAccountsConfig::default();
        let entry = InternetAccountEntry {
            provider: "google".to_string(),
            display_name: "Google".to_string(),
            email_or_user: "cristian@example.com".to_string(),
            sync_mail: true,
            sync_contacts: true,
            sync_calendars: true,
            sync_notes: false,
            sync_files: true,
            ..InternetAccountEntry::default()
        };
        assert_eq!(
            entry.enabled_services_summary(),
            "Correo, Contactos, Calendarios, Archivos"
        );
        crate::i18n::set_language(crate::i18n::Language::En);
        assert_eq!(
            entry.enabled_services_summary(),
            "Mail, Contacts, Calendars, Files"
        );
        crate::i18n::set_language(crate::i18n::Language::Es);

        let id = cfg.add_account(entry);
        assert_eq!(cfg.accounts.len(), 1);

        let dir = std::env::temp_dir().join(format!(
            "malus-accounts-cfg-test-{}-{}",
            std::process::id(),
            super::ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        cfg.save_in(&dir).unwrap();
        let loaded = InternetAccountsConfig::load_in(&dir);
        assert_eq!(loaded, cfg);

        assert!(cfg.remove_account(&id));
        assert!(cfg.accounts.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wallet_config_crud_and_brand_detection_work() {
        let _guard = I18N_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::i18n::set_language(crate::i18n::Language::Es);

        assert_eq!(WalletConfig::detect_card_brand("4111 1111"), "Visa");
        assert_eq!(WalletConfig::detect_card_brand("5200 1234"), "Mastercard");
        assert_eq!(WalletConfig::detect_card_brand("3714 4963"), "American Express");
        assert_eq!(WalletConfig::detect_card_brand("9999"), "Tarjeta");
        crate::i18n::set_language(crate::i18n::Language::En);
        assert_eq!(WalletConfig::detect_card_brand("9999"), "Card");
        crate::i18n::set_language(crate::i18n::Language::Es);

        let mut cfg = WalletConfig::default();
        let id = cfg.add_autofill_card(WalletCardEntry {
            label: "Débito principal".to_string(),
            brand: "Visa".to_string(),
            last4: "4242".to_string(),
            holder: "Cristian Vera".to_string(),
            expiry: "12/28".to_string(),
            ..WalletCardEntry::default()
        });
        cfg.shipping_addresses.push("Av. Principal 123".to_string());
        cfg.emails.push("cristian@example.com".to_string());
        cfg.phones.push("921 124 3148".to_string());

        let dir = std::env::temp_dir().join(format!(
            "malus-wallet-cfg-test-{}-{}",
            std::process::id(),
            super::ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        cfg.save_in(&dir).unwrap();
        assert_eq!(WalletConfig::load_in(&dir), cfg);

        assert!(cfg.remove_autofill_card(&id));
        assert!(cfg.autofill_cards.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keyboard_prefs_config_roundtrip_and_replacements_work() {
        let mut cfg = KeyboardPrefsConfig::default();
        assert!(cfg.adjust_backlight_low_light);
        assert_eq!(cfg.backlight_idle_idx, 5);
        assert_eq!(cfg.globe_key_action_idx, 1);
        assert!(!cfg.dictation_enabled);

        cfg.keyboard_navigation = false;
        cfg.sources = vec![crate::keyboard_layouts::InputSource::new("us", "intl")];
        cfg.set_modifier_map(ModifierMap { globe: ModifierRole::Nothing, ..ModifierMap::for_keyboard("Teclado") });
        cfg.text_replacements.push(TextReplacementEntry {
            trigger: "@@".to_string(),
            replacement: "correo@ejemplo.com".to_string(),
        });

        let dir = std::env::temp_dir().join(format!(
            "malus-keyboard-cfg-test-{}-{}",
            std::process::id(),
            super::ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        cfg.save_in(&dir).unwrap();
        assert_eq!(KeyboardPrefsConfig::load_in(&dir), cfg);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn input_sources_always_include_the_active_one() {
        use crate::keyboard_layouts::InputSource;
        let mut prefs = KeyboardPrefsConfig::default();
        let mut input = InputConfig { keyboard_layout: "latam".into(), ..Default::default() };
        let latam = InputSource::new("latam", "");
        let us = InputSource::new("us", "");
        assert_eq!(prefs.input_sources(&input), [latam.clone()]);
        assert_eq!(prefs.neighbour_source(&input, true), None);

        prefs.sources = vec![us.clone()];
        assert_eq!(prefs.input_sources(&input), [latam.clone(), us.clone()]);
        prefs.sources = vec![latam.clone(), us.clone(), InputSource::new("es", "cat")];
        assert_eq!(prefs.neighbour_source(&input, true), Some(us));
        assert_eq!(prefs.neighbour_source(&input, false), Some(InputSource::new("es", "cat")));
        (input.keyboard_layout, input.keyboard_variant) = ("es".into(), "cat".into());
        assert_eq!(prefs.neighbour_source(&input, true), Some(latam));
    }

    #[test]
    fn only_changed_keyboards_keep_a_modifier_map() {
        let mut prefs = KeyboardPrefsConfig::default();
        let mut map = prefs.modifier_map("Teclado A");
        assert!(map.is_default());
        map.caps_lock = ModifierRole::Escape;
        prefs.set_modifier_map(map.clone());
        assert_eq!(prefs.modifier_map("Teclado A").caps_lock, ModifierRole::Escape);
        assert!(prefs.modifier_map("Teclado B").is_default());
        map.caps_lock = ModifierRole::CapsLock;
        prefs.set_modifier_map(map);
        assert!(prefs.modifiers.is_empty());
    }

    #[test]
    fn trackpad_prefs_config_roundtrip_and_input_defaults_work() {
        let icfg = InputConfig::default();
        assert!(icfg.natural_scrolling);
        assert!(icfg.trackpad_tap_to_click);
        assert_eq!(icfg.trackpad_secondary_click, "two_fingers");
        assert!(icfg.trackpad_pinch_zoom);
        assert!(icfg.trackpad_rotate_gesture);
        assert_eq!(icfg.trackpad_swipe_spaces_fingers, 3);
        assert_eq!(icfg.trackpad_mission_control_fingers, 3);
        assert_eq!(icfg.trackpad_app_expose_fingers, 0);
        assert!(icfg.trackpad_apps_gesture);
        assert!(icfg.show_desktop_gesture);

        let mut cfg = TrackpadPrefsConfig::default();
        assert_eq!(cfg.click_firmness_idx, 1);
        assert!(!cfg.silent_click);
        assert!(cfg.force_click_haptic);
        assert_eq!(cfg.lookup_data_detectors_idx, 1);
        assert!(cfg.smart_zoom);
        assert_eq!(cfg.swipe_pages_idx, 1);
        assert!(cfg.notification_center_gesture);

        cfg.click_firmness_idx = 2;
        cfg.silent_click = true;
        cfg.swipe_pages_idx = 0;

        let dir = std::env::temp_dir().join(format!(
            "malus-trackpad-cfg-test-{}-{}",
            std::process::id(),
            super::ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        cfg.save_in(&dir).unwrap();
        assert_eq!(TrackpadPrefsConfig::load_in(&dir), cfg);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mouse_prefs_config_roundtrip_and_input_defaults_work() {
        let icfg = InputConfig::default();
        assert_eq!(icfg.mouse_speed, 0.0);
        assert!(icfg.mouse_natural_scrolling);
        assert_eq!(icfg.mouse_secondary_click, "right");
        assert!(icfg.mouse_pointer_acceleration);

        let mut cfg = MousePrefsConfig::default();
        assert!(!cfg.smart_zoom);
        assert_eq!(cfg.swipe_pages_idx, 0);
        assert!(cfg.swipe_fullscreen_apps);
        assert!(cfg.mission_control_double_tap);

        cfg.smart_zoom = true;
        cfg.swipe_pages_idx = 2;
        cfg.mission_control_double_tap = false;

        let dir = std::env::temp_dir().join(format!(
            "malus-mouse-cfg-test-{}-{}",
            std::process::id(),
            super::ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        cfg.save_in(&dir).unwrap();
        assert_eq!(MousePrefsConfig::load_in(&dir), cfg);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn printers_config_roundtrip_and_defaults_work() {
        let mut cfg = PrintersConfig::default();
        assert_eq!(cfg.default_printer, "last_used");
        assert_eq!(cfg.paper_name(), "na_letter");
        cfg.default_paper_size = "env10".to_string();
        assert_eq!(cfg.paper_name(), "na_number-10");
        cfg.default_paper_size = "Executive".to_string();
        assert_eq!(cfg.paper_index(), 0);
        cfg.default_paper_size = "Letter".to_string();
        assert_eq!(cfg.default_paper_size, "Letter");

        cfg.default_printer = "HP_LaserJet_Pro".to_string();
        cfg.default_paper_size = "A4".to_string();

        let dir = std::env::temp_dir().join(format!(
            "malus-printers-cfg-test-{}-{}",
            std::process::id(),
            super::ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        cfg.save_in(&dir).unwrap();
        assert_eq!(PrintersConfig::load_in(&dir), cfg);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn control_center_config_default_layout_and_dnd_operations_work() {
        let mut cfg = ControlCenterConfig::default();
        // Disposición predeterminada actual: incluye Portapapeles y excluye StageManager y DesktopFinder.
        for &kind in ControlWidgetKind::ALL {
            use ControlWidgetKind::*;
            let expected = matches!(
                kind,
                Wifi | Bluetooth | AirDrop | NowPlaying | Clipboard | DarkMode | ScreenMirroring
                    | Focus | Display | Sound
            );
            assert_eq!(
                cfg.contains(kind),
                expected,
                "{kind:?} en la disposición por defecto"
            );
        }
        assert_eq!(cfg.widgets.len(), 10);
        assert!(cfg.contains(ControlWidgetKind::Wifi));
        assert!(cfg.contains(ControlWidgetKind::Clipboard));
        assert!(cfg.contains(ControlWidgetKind::Sound));
        assert_eq!(cfg.max_row_end(), 6);

        // Quitar y volver a añadir un widget
        assert!(cfg.remove_widget(ControlWidgetKind::DarkMode));
        assert!(!cfg.contains(ControlWidgetKind::DarkMode));
        assert!(!cfg.remove_widget(ControlWidgetKind::DarkMode));
        assert!(cfg.add_widget(ControlWidgetKind::DarkMode));
        assert!(cfg.contains(ControlWidgetKind::DarkMode));

        // Un widget opcional no incluido se añade y luego se quita sin tocar la disposición de serie.
        assert!(cfg.add_widget(ControlWidgetKind::StageManager));
        assert!(cfg.contains(ControlWidgetKind::StageManager));
        assert!(cfg.remove_widget(ControlWidgetKind::StageManager));

        // Colocar un widget sobre otro intercambia / reposiciona limpiamente
        cfg.place_widget_at(ControlWidgetKind::DarkMode, 2, 2);
        let dark_entry = cfg
            .widgets
            .iter()
            .find(|w| w.kind == ControlWidgetKind::DarkMode)
            .expect("DarkMode presente");
        assert_eq!((dark_entry.col, dark_entry.row), (2, 2));

        // Roundtrip TOML
        let raw = toml::to_string(&cfg).expect("serializar ControlCenterConfig");
        let parsed: ControlCenterConfig =
            toml::from_str(&raw).expect("deserializar ControlCenterConfig");
        assert_eq!(parsed, cfg);

        // Apariencia: solo la opacidad; las claves retiradas de versiones anteriores se ignoran.
        let mut old = toml::from_str::<ControlCenterConfig>(
            "background_opacity = 1.5\nblur_enabled = true\nrefraction_enabled = false\nrefraction_intensity = 3.0\n",
        )
        .expect("configuración anterior");
        assert!((old.clamped_background_opacity() - 0.95).abs() < 1e-5);
        old.background_opacity = -0.2;
        assert_eq!(old.clamped_background_opacity(), 0.0);

        // Toggle bidireccional en MenuBarConfig para todos los controles
        let mut mb = MenuBarConfig::default();
        for &kind in ControlWidgetKind::ALL {
            mb.set_widget_in_tray(kind, true);
            assert!(mb.is_widget_in_tray(kind), "{kind:?} debe quedar en tray");
            mb.set_widget_in_tray(kind, false);
            assert!(
                !mb.is_widget_in_tray(kind),
                "{kind:?} debe retirarse del tray"
            );
        }

        // Rejilla completa en modo edición: quitar o mover deja huecos editables.
        let mut cc_edit = ControlCenterConfig::default();
        assert!(cc_edit.remove_widget_preserve_layout(ControlWidgetKind::Bluetooth));
        assert!(!cc_edit.is_cell_occupied(0, 1));
        assert!(!cc_edit.is_cell_occupied(1, 1));
        assert!(cc_edit.is_cell_occupied(2, 1)); // NowPlaying sigue en (2..4, 0..2)
        assert!(cc_edit.place_widget_at(ControlWidgetKind::Bluetooth, 0, 1));
        // Mover Bluetooth a la fila 6 deja libres las celdas (0, 1) y (1, 1) sin colapsar
        assert!(cc_edit.place_widget_at(ControlWidgetKind::Bluetooth, 0, 6));
        assert!(!cc_edit.is_cell_occupied(0, 1));
        assert!(!cc_edit.is_cell_occupied(1, 1));
        assert!(cc_edit.is_cell_occupied(0, 6));
        assert!(cc_edit.is_cell_occupied(1, 6));
    }

    #[test]
    fn control_center_moves_and_resizes_push_neighbours_like_macos() {
        use ControlWidgetKind::*;
        let at = |cfg: &ControlCenterConfig, kind| {
            let w = cfg.widgets.iter().find(|w| w.kind == kind).expect("presente");
            (w.col, w.row, w.col_span, w.row_span)
        };
        let no_overlap = |cfg: &ControlCenterConfig| {
            for (i, a) in cfg.widgets.iter().enumerate() {
                assert!(a.col + a.col_span <= ControlCenterConfig::GRID_COLS, "{a:?}");
                for b in &cfg.widgets[i + 1..] {
                    assert!(!a.overlaps(b), "{a:?} pisa {b:?}");
                }
            }
        };
        let base = ControlCenterConfig::default();

        // El desplazado ocupa el hueco contiguo que deja el que se mueve.
        let mut cfg = base.clone();
        cfg.place_widget_at(Wifi, 0, 1);
        assert_eq!((at(&cfg, Wifi), at(&cfg, Bluetooth)), ((0, 1, 2, 1), (0, 0, 2, 1)));
        no_overlap(&cfg);

        // Mismo tamaño y lejos: se intercambian.
        let mut cfg = base.clone();
        cfg.place_widget_at(Wifi, 2, 3);
        assert_eq!((at(&cfg, Wifi), at(&cfg, Focus)), ((2, 3, 2, 1), (0, 0, 2, 1)));
        no_overlap(&cfg);

        // Sin hueco al lado: hacia abajo, empujando las filas siguientes.
        let mut cfg = base.clone();
        cfg.place_widget_at(Wifi, 0, 4);
        assert_eq!((at(&cfg, Display), at(&cfg, Sound)), ((0, 5, 4, 1), (0, 6, 4, 1)));
        no_overlap(&cfg);

        // Crecer a 2×2 baja lo de debajo; volver a encoger no exige nada.
        let mut cfg = base.clone();
        assert!(cfg.resize_widget(Bluetooth, (2, 2)));
        assert_eq!((at(&cfg, Bluetooth), at(&cfg, AirDrop)), ((0, 1, 2, 2), (0, 3, 2, 1)));
        no_overlap(&cfg);
        assert!(cfg.resize_widget(Bluetooth, (1, 1)));
        assert!(!cfg.resize_widget(Bluetooth, (4, 1)), "tamaño no admitido");

        // Una columna que no cabe se corrige hacia la izquierda.
        let mut cfg = base.clone();
        assert!(cfg.resize_widget(Display, (2, 1)));
        cfg.place_widget_at(Display, 3, 7);
        assert_eq!(at(&cfg, Display), (2, 7, 2, 1));
        assert!(cfg.resize_widget(Display, (4, 1)));
        assert_eq!(at(&cfg, Display), (0, 7, 4, 1));

        // Cualquier movimiento desde la disposición de serie queda sin solapamientos.
        for w in &base.widgets {
            assert!(w.kind.sizes().contains(&w.kind.default_span()));
            for (col, row) in (0..4).flat_map(|c| (0..8).map(move |r| (c, r))) {
                let mut cfg = base.clone();
                cfg.place_widget_at(w.kind, col, row);
                no_overlap(&cfg);
                assert_eq!(cfg.widgets.len(), base.widgets.len());
                for &size in w.kind.sizes() {
                    let mut sized = cfg.clone();
                    sized.resize_widget(w.kind, size);
                    no_overlap(&sized);
                }
            }
        }
    }

    #[test]
    fn dock_folder_config_pin_reorder_update_and_roundtrip() {
        let mut cfg = DockConfig::default();
        assert_eq!(cfg.apps[0].command, "malus-de-branches");
        assert_eq!(cfg.apps[0].name, "Branches");
        cfg.folders.clear();

        assert!(cfg.pin_folder_at(Path::new("/home/user/Descargas/"), None));
        assert!(cfg.pin_folder_at(Path::new("/home/user/Documentos"), Some(0)));
        // Duplicado (con o sin barra final) no se vuelve a insertar
        assert!(!cfg.pin_folder_at(Path::new("/home/user/Descargas"), None));
        assert_eq!(cfg.folders.len(), 2);
        assert_eq!(cfg.folders[0].path, "/home/user/Documentos");
        assert_eq!(cfg.folders[1].path, "/home/user/Descargas");
        assert_eq!(cfg.folders[1].display_name(), "Descargas");

        // Reordenar
        assert!(cfg.move_folder(0, 1));
        assert_eq!(cfg.folders[0].path, "/home/user/Descargas");
        assert_eq!(cfg.folders[1].path, "/home/user/Documentos");

        // Actualizar preferencias de visualización
        assert!(cfg.update_folder("/home/user/Descargas", |f| {
            f.sort_by = DockFolderSortBy::Name;
            f.display_as = DockFolderDisplayAs::Folder;
            f.view_as = DockFolderViewAs::Grid;
        }));
        assert_eq!(cfg.folders[0].sort_by, DockFolderSortBy::Name);
        assert_eq!(cfg.folders[0].display_as, DockFolderDisplayAs::Folder);
        assert_eq!(cfg.folders[0].view_as, DockFolderViewAs::Grid);

        // Roundtrip TOML
        let raw = toml::to_string(&cfg).expect("serializar DockConfig con folders");
        let parsed: DockConfig = toml::from_str(&raw).expect("deserializar DockConfig con folders");
        assert_eq!(parsed.folders, cfg.folders);

        // Desanclar por ruta o nombre
        assert!(cfg.unpin_folder("/home/user/Documentos/"));
        assert_eq!(cfg.folders.len(), 1);
        assert!(cfg.unpin_folder("Descargas"));
        assert!(cfg.folders.is_empty());
    }

    #[test]
    fn dock_display_layouts_are_independent_and_roundtrip() {
        let mut cfg = DockConfig::default();
        cfg.auto_hide = false;
        cfg.position = DockPosition::Bottom;
        // Sin entrada propia, el Dock secundario hereda los ajustes del principal.
        let inherited = cfg.layout_for_display("Dell U2720Q");
        assert!(!inherited.auto_hide);
        assert_eq!(inherited.position, DockPosition::Bottom);

        cfg.displays.insert(
            "Dell U2720Q".to_string(),
            DockDisplayLayout {
                auto_hide: true,
                magnification_enabled: false,
                position: DockPosition::Left,
            },
        );
        let view = cfg.for_display(Some("Dell U2720Q"));
        assert!(view.auto_hide);
        assert_eq!(view.position, DockPosition::Left);
        assert!(!cfg.for_display(None).auto_hide);

        let raw = toml::to_string(&cfg).expect("serializar DockConfig con displays");
        let parsed: DockConfig = toml::from_str(&raw).expect("deserializar DockConfig con displays");
        assert_eq!(parsed.displays, cfg.displays);
    }

    #[test]
    fn hot_corners_default_is_disabled_and_none() {
        let cfg = HotCornersConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.delay_ms, 250);
        assert_eq!(cfg.top_left, HotCornerAction::None);
        assert_eq!(cfg.top_right, HotCornerAction::None);
        assert_eq!(cfg.bottom_left, HotCornerAction::None);
        assert_eq!(cfg.bottom_right, HotCornerAction::None);
    }

    #[test]
    fn displays_topology_profile_remembers_arrangement_scale_and_height_across_hotplug() {
        let dp1 = DisplayOutputConfig {
            connector: "DP-1".to_string(),
            name: "DP-1".to_string(),
            width: 3840,
            height: 2160,
            refresh_rate: 60.0,
            modes: vec![DisplayModeConfig {
                width: 3840,
                height: 2160,
                refresh_rate: 60.0,
            }],
            x: 0,
            y: 487,
            scale: 1.5,
            primary: true,
            brightness: 85.0,
            diagonal_inches: Some(27.0),
        };
        let hdmi1 = DisplayOutputConfig {
            connector: "HDMI-A-1".to_string(),
            name: "HDMI-A-1".to_string(),
            width: 3840,
            height: 2160,
            refresh_rate: 60.0,
            modes: vec![],
            x: 2560,
            y: 0,
            scale: 1.71,
            primary: false,
            brightness: 92.0,
            diagonal_inches: Some(24.0),
        };

        let mut cfg = DisplaysConfig {
            linked_physical_1to1: false,
            master_scale: 1.5,
            outputs: vec![dp1.clone(), hdmi1.clone()],
            ..Default::default()
        };
        cfg.snapshot_current_profile();

        // Serializar y recargar (simulando monitors.toml en disco)
        let toml_str = toml::to_string_pretty(&cfg).expect("serializar DisplaysConfig");
        let mut reloaded: DisplaysConfig =
            toml::from_str(&toml_str).expect("deserializar DisplaysConfig");

        // Simular desconexión de HDMI-A-1 -> queda solo DP-1 en (0, 0)
        reloaded.outputs = vec![DisplayOutputConfig {
            x: 0,
            y: 0,
            scale: 1.25,
            primary: true,
            ..dp1.clone()
        }];
        reloaded.recalculate_layout();
        reloaded.snapshot_current_profile();

        // El perfil de 2 monitores debe permanecer intacto junto al perfil individual
        let key_dual = DisplaysConfig::topology_key(["HDMI-A-1", "card1-DP-1"]);
        assert_eq!(key_dual, "DP-1+HDMI-A-1");
        let prof = reloaded
            .find_topology_profile(&key_dual)
            .expect("perfil dual preservado");
        assert!(!prof.linked_physical_1to1);
        assert_eq!(prof.outputs.len(), 2);
        let saved_dp1 = prof
            .outputs
            .iter()
            .find(|o| o.connector == "DP-1")
            .expect("DP-1 en perfil dual");
        let saved_hdmi = prof
            .outputs
            .iter()
            .find(|o| o.connector == "HDMI-A-1")
            .expect("HDMI-A-1 en perfil dual");
        assert_eq!((saved_dp1.x, saved_dp1.y), (0, 487));
        assert!((saved_dp1.scale - 1.5).abs() < 1e-6);
        assert!(saved_dp1.primary);
        assert_eq!((saved_hdmi.x, saved_hdmi.y), (2560, 0));
        assert!((saved_hdmi.scale - 1.71).abs() < 1e-6);
        assert!(!saved_hdmi.primary);
        assert!(saved_dp1.modes.is_empty());

        // Memoria individual también recuerda HDMI-A-1 aunque ya no esté en outputs activos
        let rem_hdmi = reloaded
            .find_remembered_output("HDMI-A-1")
            .expect("HDMI-A-1 en remembered_outputs");
        assert!((rem_hdmi.scale - 1.71).abs() < 1e-6);
        assert!((rem_hdmi.brightness - 92.0).abs() < 1e-6);
    }
}

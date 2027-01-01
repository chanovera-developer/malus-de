//! Motor extensible de iconos vivos (Live Icons / Widgets) para el Dock de Malus DE.
//!
//! Cada icono vivo se superpone sobre su `Overlay` en el Dock mediante un `DrawingArea`
//! escalable con la lupa (magnificación) y con coste cero en reposo: cuando la aplicación
//! no está en ejecución, el Dock está oculto o las animaciones del sistema están desactivadas,
//! se muestra el icono SVG estático y no queda ningún temporizador activo.

use gtk4::cairo::{Context, FontSlant, FontWeight, LineCap, LineJoin, LinearGradient};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{DrawingArea, Image, Overlay};
use malus_de_common::config::{
    current_liquid_glass_scale, load_accent_color, load_icon_widget_style_index,
    load_reduce_transparency, scaled_liquid_glass_alpha, DockAppConfig,
};
use malus_de_common::icon_tile::TerminalIconPalette;
use std::cell::RefCell;
use std::f64::consts::TAU;
use std::time::{Duration, Instant};

/// Clase CSS compartida por todos los lienzos de iconos vivos del Dock para que la lupa,
/// la alineación por posición (Bottom/Left/Right) y el repintado los reconozcan automáticamente.
pub const LIVE_ICON_CSS_CLASS: &str = "dock-live-icon-overlay";

/// Cadencia base del reloj compartido de iconos vivos (~60 FPS para el rebote mecánico del Reloj;
/// la Terminal repinta a la mitad de cadencia ~30 FPS).
const TICK_INTERVAL_MS: u64 = 16;

/// Duración del salto + rebote mecánico amortiguado del segundero en cada segundo.
const CLOCK_TICK_SETTLE_SECS: f64 = 0.26;
/// Amortiguamiento subamortiguado (`ζ = 0.40` → sobreimpulso ~25 % y contrarrebote ~6 %).
const CLOCK_TICK_ZETA: f64 = 0.40;
/// Instante del primer pico de sobreimpulso tras el salto de segundo (`72 ms`).
const CLOCK_TICK_PEAK_SECS: f64 = 0.072;

/// Duración total del ciclo de barrido de refresco (segundos):
/// 4,60 s bajando despacio de arriba a abajo + 1,15 s de pausa limpia antes de reaparecer arriba.
const SWEEP_ACTIVE_SECS: f64 = 4.60;
const SWEEP_PAUSE_SECS: f64 = 1.15;
const SWEEP_CYCLE_SECS: f64 = SWEEP_ACTIVE_SECS + SWEEP_PAUSE_SECS;

/// Ciclo clásico de parpadeo de cursor de terminal (~530 ms encendido / ~530 ms apagado).
const CURSOR_BLINK_PERIOD_SECS: f64 = 1.06;
const CURSOR_FADE_SECS: f64 = 0.045;

/// Altura normalizada (en fracción del lado del icono) de la franja alta uniforme de flickering.
const FLICKER_BAND_HEIGHT_NORM: f64 = 0.46;

/// Tipos de iconos vivos / widgets soportados por el Dock.
/// Pensado para extenderse con futuros widgets (Reloj, Calendario, Clima, Batería, etc.).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LiveIconKind {
    /// Terminal (`dev.malus.Terminal`): cursor `_` parpadeante y efecto muaré / flickering
    /// con franja gruesa uniforme bajando de arriba a abajo cuando la app está abierta.
    Terminal,
    /// Reloj (`dev.malus.Clock`): esfera squircle minimalista con 60 marcas perimetrales y 12/3/6/9,
    /// siempre activa en el Dock con barrido continuo fluido y colores adaptados al tema del sistema.
    Clock,
}

/// Paleta cromática del icono vivo de Reloj, derivada del tema claro/oscuro y del estilo de iconos
/// de Ajustes › Aspecto (Predeterminado, Obscuro, Transparente o Teñido con el color de énfasis).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClockPalette {
    pub bg_top: [f64; 4],
    pub bg_bot: [f64; 4],
    pub sheen_top: Option<f64>,
    pub border: [f64; 4],
    pub minute_tick: [f64; 4],
    pub hour_tick: [f64; 4],
    pub hands: [f64; 4],
    pub second_hand: [f64; 4],
}

impl ClockPalette {
    /// Calcula la paleta para el modo `dark`, estilo de icono (`0`=Predeterminado, `1`=Obscuro,
    /// `2`=Transparente, `3`=Teñido), color de énfasis `(r, g, b)` y opciones de transparencia.
    pub fn resolve(
        dark: bool,
        style_idx: usize,
        accent: (f64, f64, f64),
        reduce_transparency: bool,
        glass_scale: f64,
    ) -> Self {
        let light_palette = Self {
            bg_top: [1.0, 1.0, 1.0, 1.0],
            bg_bot: [0.961, 0.961, 0.969, 1.0],
            sheen_top: None,
            border: [0.0, 0.0, 0.0, 0.09],
            minute_tick: [0.784, 0.784, 0.804, 1.0],
            hour_tick: [0.322, 0.322, 0.337, 1.0],
            hands: [0.047, 0.047, 0.055, 1.0],
            second_hand: [0.961, 0.608, 0.176, 1.0],
        };
        let dark_palette = Self {
            bg_top: [0.118, 0.118, 0.133, 1.0],
            bg_bot: [0.071, 0.071, 0.082, 1.0],
            sheen_top: None,
            border: [1.0, 1.0, 1.0, 0.14],
            minute_tick: [0.290, 0.290, 0.314, 1.0],
            hour_tick: [0.847, 0.847, 0.871, 1.0],
            hands: [0.961, 0.961, 0.969, 1.0],
            second_hand: [1.0, 0.584, 0.0, 1.0],
        };

        match style_idx {
            // Obscuro: siempre esfera oscura
            1 => dark_palette,
            // Transparente: cristal líquido (o gris sólido con Reducir transparencia)
            2 => {
                let (fill, sheen, border_a) = if reduce_transparency {
                    let f = if dark {
                        [0.22, 0.23, 0.26, 1.0]
                    } else {
                        [0.78, 0.79, 0.82, 1.0]
                    };
                    (f, None, 0.22)
                } else {
                    let alpha = scaled_liquid_glass_alpha(
                        if dark { 0.48 } else { 0.42 },
                        glass_scale,
                        0.18,
                        0.88,
                    );
                    let f = if dark {
                        [0.12, 0.13, 0.16, alpha]
                    } else {
                        [0.96, 0.97, 0.99, alpha]
                    };
                    (f, Some(if dark { 0.20 } else { 0.34 }), if dark { 0.28 } else { 0.52 })
                };
                if dark {
                    Self {
                        bg_top: fill,
                        bg_bot: fill,
                        sheen_top: sheen,
                        border: [1.0, 1.0, 1.0, border_a],
                        minute_tick: [1.0, 1.0, 1.0, 0.30],
                        hour_tick: [1.0, 1.0, 1.0, 0.86],
                        hands: [1.0, 1.0, 1.0, 0.98],
                        second_hand: [1.0, 0.584, 0.0, 1.0],
                    }
                } else {
                    Self {
                        bg_top: fill,
                        bg_bot: fill,
                        sheen_top: sheen,
                        border: [1.0, 1.0, 1.0, border_a],
                        minute_tick: [0.08, 0.08, 0.10, 0.30],
                        hour_tick: [0.08, 0.08, 0.10, 0.76],
                        hands: [0.05, 0.05, 0.06, 0.95],
                        second_hand: [0.961, 0.560, 0.10, 1.0],
                    }
                }
            }
            // Teñido: fondo en el color de énfasis activo con contraste automático
            3 => {
                let (r, g, b) = accent;
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let top = [(r * 1.12).min(1.0), (g * 1.12).min(1.0), (b * 1.12).min(1.0), 1.0];
                let bot = [r * 0.78, g * 0.78, b * 0.78, 1.0];
                // Si el acento es naranja/amarillo brillante, el segundero contrasta en oscuro/blanco.
                let is_warm_orange = r > 0.75 && g > 0.35 && b < 0.35;
                if lum > 0.62 {
                    Self {
                        bg_top: top,
                        bg_bot: bot,
                        sheen_top: Some(0.16),
                        border: [0.0, 0.0, 0.0, 0.14],
                        minute_tick: [0.06, 0.06, 0.08, 0.32],
                        hour_tick: [0.06, 0.06, 0.08, 0.78],
                        hands: [0.05, 0.05, 0.06, 0.96],
                        second_hand: if is_warm_orange {
                            [1.0, 1.0, 1.0, 0.96]
                        } else {
                            [1.0, 0.52, 0.0, 1.0]
                        },
                    }
                } else {
                    Self {
                        bg_top: top,
                        bg_bot: bot,
                        sheen_top: Some(0.16),
                        border: [1.0, 1.0, 1.0, 0.26],
                        minute_tick: [1.0, 1.0, 1.0, 0.34],
                        hour_tick: [1.0, 1.0, 1.0, 0.86],
                        hands: [1.0, 1.0, 1.0, 0.98],
                        second_hand: if is_warm_orange {
                            [0.10, 0.10, 0.12, 0.95]
                        } else {
                            [1.0, 0.64, 0.12, 1.0]
                        },
                    }
                }
            }
            // Predeterminado: sigue el tema claro / oscuro del sistema
            _ if dark => dark_palette,
            _ => light_palette,
        }
    }

    /// Invalida la caché de estilo para aplicar al instante cambios de tema/acento.
    pub fn invalidate_cache() {
        CLOCK_STYLE_CACHE.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }

    /// Paleta activa actual (cachea lecturas de configuración cada ~400 ms).
    pub fn current() -> Self {
        let (dark, style_idx, accent, reduce_t, glass_scale) = current_style_snapshot();
        Self::resolve(dark, style_idx, accent, reduce_t, glass_scale)
    }
}

/// Lee la configuración visual compartida (tema, estilo de icono, acento, transparencia)
/// con caché de 400 ms e invalidación instantánea desde [`notify_theme_changed`].
fn current_style_snapshot() -> (bool, usize, (f64, f64, f64), bool, f64) {
    CLOCK_STYLE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let stale = cache
            .as_ref()
            .is_none_or(|(ts, _, _, _, _, _)| ts.elapsed() >= Duration::from_millis(400));
        if stale {
            let dark = libadwaita::StyleManager::default().is_dark();
            let fresh = (
                Instant::now(),
                dark,
                load_icon_widget_style_index(),
                load_accent_color(),
                load_reduce_transparency(),
                current_liquid_glass_scale(),
            );
            *cache = Some(fresh);
        }
        let (_, d, s, a, r, g) = cache.expect("cache inicializada");
        (d, s, a, r, g)
    })
}

fn current_terminal_palette() -> TerminalIconPalette {
    let (dark, style_idx, accent, reduce_t, glass_scale) = current_style_snapshot();
    TerminalIconPalette::resolve(dark, style_idx, accent, reduce_t, glass_scale)
}

impl LiveIconKind {
    /// Devuelve `true` si el icono vivo debe animarse siempre en el Dock aunque la app esté cerrada.
    pub fn always_active(self) -> bool {
        matches!(self, LiveIconKind::Clock)
    }
}

/// Estado instantáneo de ángulos (radianes en sentido horario desde las 12) del icono vivo de Reloj.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClockLiveFrame {
    pub hour_angle: f64,
    pub minute_angle: f64,
    pub second_angle: f64,
}

/// Curva escalonada con rebote mecánico amortiguado (tipo mecanismo de cuarzo real):
/// en `subsec = 0.0` el segundero aún está en el segundo anterior (`0.0`), salta rápido
/// sobrepasando la marca (`~1.25` a los `72 ms`), rebota levemente hacia atrás (`~0.94` a los
/// `144 ms`) y queda totalmente quieto en `1.0` a partir de `260 ms` hasta el siguiente segundo.
pub fn stepped_second_progress(subsec: f64) -> f64 {
    let t = subsec.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= CLOCK_TICK_SETTLE_SECS {
        return 1.0;
    }
    let sqrt_term = (1.0 - CLOCK_TICK_ZETA * CLOCK_TICK_ZETA).sqrt();
    let omega_d = std::f64::consts::PI / CLOCK_TICK_PEAK_SECS;
    let omega_n = omega_d / sqrt_term;
    let decay = (-CLOCK_TICK_ZETA * omega_n * t).exp();
    let raw = 1.0
        - decay
            * ((omega_d * t).cos() + (CLOCK_TICK_ZETA / sqrt_term) * (omega_d * t).sin());
    let tail_start = CLOCK_TICK_SETTLE_SECS - 0.03;
    if t > tail_start {
        let u = (t - tail_start) / 0.03;
        let smooth = u * u * (3.0 - 2.0 * u);
        raw + (1.0 - raw) * smooth
    } else {
        raw
    }
}

impl ClockLiveFrame {
    /// Calcula los ángulos de hora, minuto y segundero escalonado con rebote a partir de `HH:MM:SS.µs`.
    pub fn from_hms(hour: u32, minute: u32, second: u32, microsecond: u32) -> Self {
        let subsec = (microsecond as f64 / 1_000_000.0).clamp(0.0, 0.999_999);
        let sec_linear = second.min(59) as f64 + subsec;
        let sec_stepped = (second.min(59) as f64 - 1.0 + stepped_second_progress(subsec))
            .rem_euclid(60.0);
        let min_f = minute.min(59) as f64 + sec_linear / 60.0;
        let hour_f = (hour % 12) as f64 + min_f / 60.0;
        Self {
            hour_angle: (hour_f / 12.0) * TAU,
            minute_angle: (min_f / 60.0) * TAU,
            second_angle: (sec_stepped / 60.0) * TAU,
        }
    }

    /// Lee la hora local actual del sistema con precisión de microsegundos para barrido continuo.
    pub fn now_local() -> Self {
        if let Ok(dt) = glib::DateTime::now_local() {
            Self::from_hms(
                dt.hour().max(0) as u32,
                dt.minute().max(0) as u32,
                dt.second().max(0) as u32,
                dt.microsecond().max(0) as u32,
            )
        } else {
            Self::from_hms(10, 9, 30, 0)
        }
    }
}

/// Estado instantáneo calculado para un fotograma del icono vivo de la Terminal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalLiveFrame {
    /// Opacidad del cursor `_` en `[0.0, 1.0]` (parpadeo rítmico).
    pub cursor_alpha: f64,
    /// Centro vertical normalizado de la franja de refresco (`0.0` = borde superior, `1.0` = inferior),
    /// o `None` durante la breve pausa tras salir por abajo y antes de reaparecer arriba.
    pub band_center_y: Option<f64>,
    /// Micro-oscilación de parpadeo tipo cámara (flickering) en `[-1.0, 1.0]`.
    pub flicker_shimmer: f64,
    /// Fase espacial para las micro-líneas de interferencia muaré.
    pub moire_phase: f64,
}

impl TerminalLiveFrame {
    /// Calcula el fotograma exacto para un tiempo transcurrido `elapsed_secs`.
    pub fn at(elapsed_secs: f64) -> Self {
        let t = elapsed_secs.max(0.0);

        // 1. Parpadeo del cursor '_' con borde suave de fósforo de 45 ms
        let blink_t = t % CURSOR_BLINK_PERIOD_SECS;
        let half = CURSOR_BLINK_PERIOD_SECS * 0.5;
        let cursor_alpha = if blink_t < half - CURSOR_FADE_SECS {
            1.0
        } else if blink_t < half {
            1.0 - (blink_t - (half - CURSOR_FADE_SECS)) / CURSOR_FADE_SECS
        } else if blink_t < CURSOR_BLINK_PERIOD_SECS - CURSOR_FADE_SECS {
            0.0
        } else {
            (blink_t - (CURSOR_BLINK_PERIOD_SECS - CURSOR_FADE_SECS)) / CURSOR_FADE_SECS
        }
        .clamp(0.0, 1.0);

        // 2. Franja alta uniforme bajando despacio desde fuera arriba (-0.28) hasta salir abajo (+1.28),
        //    desaparece durante SWEEP_PAUSE_SECS y vuelve a aparecer desde arriba.
        let cycle_t = t % SWEEP_CYCLE_SECS;
        let band_center_y = if cycle_t < SWEEP_ACTIVE_SECS {
            let p = cycle_t / SWEEP_ACTIVE_SECS;
            Some(-0.28 + p * 1.56)
        } else {
            None
        };

        // 3. Micro-flickering sutil y fase muaré lenta
        let flicker_shimmer = (t * TAU * 9.0).sin();
        let moire_phase = t * 1.4;

        Self {
            cursor_alpha,
            band_center_y,
            flicker_shimmer,
            moire_phase,
        }
    }
}

struct LiveIconSlot {
    kind: LiveIconKind,
    matchers: Vec<String>,
    area: glib::WeakRef<DrawingArea>,
    static_icon: glib::WeakRef<Image>,
    static_backdrop: glib::WeakRef<gtk4::Widget>,
    is_running: bool,
}

impl LiveIconSlot {
    fn should_animate(&self, anim_ok: bool) -> bool {
        anim_ok && (self.kind.always_active() || self.is_running)
    }

    fn sync_static_opacity(&self, show_live: bool) {
        let target_op = if show_live { 0.0 } else { 1.0 };
        if let Some(img) = self.static_icon.upgrade() {
            if (img.opacity() - target_op).abs() > 0.01 {
                img.set_opacity(target_op);
            }
        }
        if let Some(bg) = self.static_backdrop.upgrade() {
            if (bg.opacity() - target_op).abs() > 0.01 {
                bg.set_opacity(target_op);
            }
        }
    }
}

#[derive(Default)]
struct LiveIconStore {
    slots: Vec<LiveIconSlot>,
    timer_active: bool,
    started_at: Option<Instant>,
    tick_counter: u8,
    last_clock_second: Option<i32>,
    clock_settled: bool,
}

type ClockStyleSnapshot = (Instant, bool, usize, (f64, f64, f64), bool, f64);

thread_local! {
    static STORE: RefCell<LiveIconStore> = RefCell::new(LiveIconStore::default());
    static CLOCK_STYLE_CACHE: RefCell<Option<ClockStyleSnapshot>> = const { RefCell::new(None) };
}

/// Detecta si un lanzador del Dock tiene un icono vivo asociado.
pub fn detect_live_icon(app_cfg: &DockAppConfig, resolved_icon_name: &str) -> Option<LiveIconKind> {
    let icon_lower = resolved_icon_name.to_lowercase();
    let cfg_icon_lower = app_cfg.icon.to_lowercase();
    let cmd_lower = app_cfg.command.to_lowercase();

    let is_clock = icon_lower.contains("dev.malus.clock")
        || icon_lower.contains("clock-logo")
        || cfg_icon_lower.contains("dev.malus.clock")
        || cmd_lower.contains("malus-de-clock")
        || app_cfg.matchers.iter().any(|m| {
            let ml = m.to_lowercase();
            ml.contains("dev.malus.clock")
                || ml.contains("malus-de-clock")
                || ml.contains("malus_de_clock")
        });
    if is_clock {
        return Some(LiveIconKind::Clock);
    }

    let is_terminal = icon_lower.contains("dev.malus.terminal")
        || cfg_icon_lower.contains("dev.malus.terminal")
        || cmd_lower.contains("malus-de-terminal")
        || app_cfg.matchers.iter().any(|m| {
            let ml = m.to_lowercase();
            ml.contains("dev.malus.terminal") || ml.contains("malus-de-terminal")
        });

    if is_terminal {
        Some(LiveIconKind::Terminal)
    } else {
        None
    }
}

/// Evalúa si alguna app en ejecución coincide con los `matchers` del slot.
pub fn matches_running_apps(matchers: &[String], running_apps: &[String]) -> bool {
    running_apps.iter().any(|running| {
        let r_lower = running.to_lowercase();
        matchers.iter().any(|m| {
            let m_lower = m.to_lowercase();
            !m_lower.is_empty() && r_lower.contains(&m_lower)
        })
    })
}

fn animations_enabled() -> bool {
    gtk4::Settings::default()
        .map(|s| s.is_gtk_enable_animations())
        .unwrap_or(true)
}

fn elapsed_secs() -> f64 {
    STORE.with(|cell| {
        let mut st = cell.borrow_mut();
        let start = *st.started_at.get_or_insert_with(Instant::now);
        start.elapsed().as_secs_f64()
    })
}

/// Adjunta un lienzo de icono vivo al `Overlay` del botón del Dock si la app lo soporta.
/// Debe llamarse antes de `progress::attach_download_progress_overlay` para que insignias
/// y anillos de progreso queden siempre encima del icono vivo.
pub fn attach_live_icon_overlay(
    overlay: &Overlay,
    static_icon: &Image,
    app_cfg: &DockAppConfig,
    resolved_icon_name: &str,
    icon_size: i32,
    is_running: bool,
) {
    let Some(kind) = detect_live_icon(app_cfg, resolved_icon_name) else {
        return;
    };

    let area = DrawingArea::new();
    area.add_css_class(LIVE_ICON_CSS_CLASS);
    area.set_size_request(icon_size, icon_size);
    area.set_halign(gtk4::Align::Center);
    area.set_valign(gtk4::Align::End);
    area.set_can_target(false);
    area.set_overflow(gtk4::Overflow::Visible);

    // Localizar el lienzo estático `dock-icon-shadow` (usado por `FilledSquircle` / `ContainerBackdrop`)
    // para ocultarlo también cuando el icono vivo está activo (evita fugas en modo Transparente).
    let static_backdrop = {
        let mut found = None;
        let mut child = overlay.first_child();
        while let Some(c) = child {
            if c.has_css_class("dock-icon-shadow") {
                found = Some(c);
                break;
            }
            child = c.next_sibling();
        }
        found
    };

    let active_now = animations_enabled() && (kind.always_active() || is_running);
    area.set_visible(active_now);
    static_icon.set_opacity(if active_now { 0.0 } else { 1.0 });
    if let Some(ref bg) = static_backdrop {
        bg.set_opacity(if active_now { 0.0 } else { 1.0 });
    }

    if kind == LiveIconKind::Clock {
        tracing::info!(
            "🕐 [Dock] Icono vivo de Reloj adjuntado (icon={}, active_now={})",
            resolved_icon_name,
            active_now
        );
    }

    area.set_draw_func(move |_, cr, width, height| {
        if width <= 0 || height <= 0 {
            return;
        }
        match kind {
            LiveIconKind::Terminal => {
                let frame = TerminalLiveFrame::at(elapsed_secs());
                let palette = current_terminal_palette();
                draw_terminal_live_icon(cr, width as f64, height as f64, frame, palette);
            }
            LiveIconKind::Clock => {
                let frame = ClockLiveFrame::now_local();
                let palette = ClockPalette::current();
                draw_clock_live_icon(cr, width as f64, height as f64, frame, palette);
            }
        }
    });

    overlay.add_overlay(&area);
    overlay.set_measure_overlay(&area, false);

    let mut matchers = app_cfg.matchers.clone();
    if matchers.is_empty() {
        matchers.push(resolved_icon_name.to_string());
    }

    let area_weak = area.downgrade();
    let static_weak = static_icon.downgrade();
    let backdrop_weak = static_backdrop
        .as_ref()
        .map(|w| w.downgrade())
        .unwrap_or_default();
    STORE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.slots.retain(|slot| slot.area.upgrade().is_some());
        st.slots.push(LiveIconSlot {
            kind,
            matchers,
            area: area_weak,
            static_icon: static_weak,
            static_backdrop: backdrop_weak,
            is_running,
        });
    });

    ensure_animation_timer_state();
}

/// Notifica al motor de iconos vivos que cambió el tema o el estilo de iconos para repintar al instante.
pub fn notify_theme_changed() {
    ClockPalette::invalidate_cache();
    STORE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.clock_settled = false;
        st.slots.retain(|slot| slot.area.upgrade().is_some());
        for slot in &st.slots {
            if let Some(area) = slot.area.upgrade() {
                if area.is_visible() {
                    area.queue_draw();
                }
            }
        }
    });
}

/// Actualiza el estado vivo/estático de todos los iconos vivos registrados cuando cambia
/// la lista de aplicaciones en ejecución.
pub fn notify_running_apps_changed(running_apps: &[String]) {
    let anim_ok = animations_enabled();
    STORE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.slots.retain(|slot| slot.area.upgrade().is_some());
        for slot in &mut st.slots {
            let running = matches_running_apps(&slot.matchers, running_apps);
            slot.is_running = running;
            let show_live = slot.should_animate(anim_ok);
            if let Some(area) = slot.area.upgrade() {
                if area.is_visible() != show_live {
                    area.set_visible(show_live);
                }
                if show_live {
                    area.queue_draw();
                }
            }
            slot.sync_static_opacity(show_live);
        }
    });

    ensure_animation_timer_state();
}

/// Arranca o detiene el temporizador compartido: solo corre mientras haya al menos un icono vivo
/// activo (`always_active || is_running`, con animaciones activas). Si no, no consume CPU.
fn ensure_animation_timer_state() {
    let anim_ok = animations_enabled();
    let should_run = anim_ok
        && STORE.with(|cell| {
            let mut st = cell.borrow_mut();
            st.slots.retain(|slot| slot.area.upgrade().is_some());
            st.slots.iter().any(|slot| slot.should_animate(anim_ok))
        });

    if !should_run {
        STORE.with(|cell| {
            cell.borrow_mut().started_at = None;
        });
        return;
    }

    let need_spawn = STORE.with(|cell| {
        let mut st = cell.borrow_mut();
        if st.timer_active {
            false
        } else {
            st.timer_active = true;
            if st.started_at.is_none() {
                st.started_at = Some(Instant::now());
            }
            true
        }
    });

    if !need_spawn {
        return;
    }

    glib::timeout_add_local(Duration::from_millis(TICK_INTERVAL_MS), || {
        let anim_ok = animations_enabled();
        let clock_now = glib::DateTime::now_local().ok().map(|dt| {
            (
                dt.second(),
                (dt.microsecond().max(0) as f64 / 1_000_000.0).clamp(0.0, 0.999_999),
            )
        });
        let keep_running = STORE.with(|cell| {
            let mut st = cell.borrow_mut();
            st.slots.retain(|slot| slot.area.upgrade().is_some());
            st.tick_counter = st.tick_counter.wrapping_add(1);
            let terminal_tick = st.tick_counter.is_multiple_of(2);

            let (clock_should_draw, clock_next_sec, clock_next_settled) = match clock_now {
                Some((sec, subsec)) => {
                    let bouncing = subsec <= CLOCK_TICK_SETTLE_SECS;
                    let draw = bouncing
                        || st.last_clock_second != Some(sec)
                        || !st.clock_settled;
                    (draw, Some(sec), !bouncing)
                }
                None => (true, st.last_clock_second, false),
            };

            let mut any_active = false;
            let mut drew_clock = false;
            for slot in &st.slots {
                let show_live = slot.should_animate(anim_ok);
                if let Some(area) = slot.area.upgrade() {
                    if area.is_visible() != show_live {
                        area.set_visible(show_live);
                    }
                    if show_live {
                        any_active = true;
                        // Solo repintar si el Dock está visible/mapeado (pausa gratis en auto-hide)
                        if area.is_mapped() {
                            match slot.kind {
                                LiveIconKind::Clock => {
                                    if clock_should_draw {
                                        area.queue_draw();
                                        drew_clock = true;
                                    }
                                }
                                LiveIconKind::Terminal => {
                                    if terminal_tick {
                                        area.queue_draw();
                                    }
                                }
                            }
                        }
                    }
                }
                slot.sync_static_opacity(show_live);
            }

            if drew_clock {
                st.last_clock_second = clock_next_sec;
                st.clock_settled = clock_next_settled;
            }

            if !any_active {
                st.timer_active = false;
                st.started_at = None;
                st.last_clock_second = None;
                st.clock_settled = false;
            }
            any_active
        });

        if keep_running {
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    });
}

/// Dibuja el icono vivo de la Terminal (sin borde, estilo macOS) a cualquier tamaño `(width × height)`:
/// - Squircle oficial `n = 4.2` adaptado en vivo a *Estilo de íconos y widgets* (`TerminalIconPalette`).
/// - Franja gruesa uniforme de flickering / efecto muaré desplazándose suavemente de arriba a abajo.
/// - Prompt `>_` de alto contraste con parpadeo real del cursor `_`.
pub fn draw_terminal_live_icon(
    cr: &Context,
    width: f64,
    height: f64,
    frame: TerminalLiveFrame,
    palette: TerminalIconPalette,
) {
    let side = width.min(height).max(1.0);
    let ox = (width - side) * 0.5;
    let oy = (height - side) * 0.5;
    let s = side / 512.0;

    let _ = cr.save();
    cr.translate(ox, oy);

    // 1. Recorte en el squircle canónico de Malus DE
    let squircle_r = super::dock_squircle_radius(side, side);
    super::squircle_path(cr, side, side, squircle_r);
    cr.clip();

    // 2. Fondo adaptado al estilo activo (Predeterminado, Obscuro, Transparente o Teñido)
    let bg = LinearGradient::new(0.0, 0.0, 0.0, side);
    bg.add_color_stop_rgba(
        0.0,
        palette.bg_top[0],
        palette.bg_top[1],
        palette.bg_top[2],
        palette.bg_top[3],
    );
    bg.add_color_stop_rgba(
        1.0,
        palette.bg_bot[0],
        palette.bg_bot[1],
        palette.bg_bot[2],
        palette.bg_bot[3],
    );
    let _ = cr.set_source(&bg);
    cr.rectangle(0.0, 0.0, side, side);
    let _ = cr.fill();

    if let Some(sheen) = palette.sheen_top {
        let g = LinearGradient::new(0.0, 0.0, 0.0, side * 0.5);
        g.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, sheen);
        g.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.0);
        let _ = cr.set_source(&g);
        cr.rectangle(0.0, 0.0, side, side * 0.5);
        let _ = cr.fill();
    }

    // 3. Efecto muaré / flickering: franja alta, uniforme y sutil armonizada con la paleta
    if let Some(center_norm) = frame.band_center_y {
        let band_h = side * FLICKER_BAND_HEIGHT_NORM;
        let cy = center_norm * side;
        let y0 = cy - band_h * 0.5;
        let y1 = cy + band_h * 0.5;

        let [sr, sg, sb] = palette.sweep_rgb;
        let plateau_alpha = (0.072 + 0.007 * frame.flicker_shimmer).clamp(0.058, 0.088);
        let band = LinearGradient::new(0.0, y0, 0.0, y1);
        band.add_color_stop_rgba(0.00, sr, sg, sb, 0.0);
        band.add_color_stop_rgba(0.09, sr, sg, sb, plateau_alpha);
        band.add_color_stop_rgba(0.91, sr, sg, sb, plateau_alpha);
        band.add_color_stop_rgba(1.00, sr, sg, sb, 0.0);
        let _ = cr.set_source(&band);
        cr.rectangle(0.0, y0.max(0.0), side, (y1.min(side) - y0.max(0.0)).max(0.0));
        let _ = cr.fill();

        // Micro-líneas horizontales tipo muaré muy sutiles acompañando la franja
        let pitch = (side / 28.0).max(2.0);
        let line_w = (pitch * 0.34).clamp(0.65, 1.5);
        cr.set_line_width(line_w);
        let mut y = pitch * 0.5;
        while y < side {
            let dist = (y - cy).abs();
            let half_flat = band_h * 0.42;
            let in_band = if dist <= half_flat {
                1.0
            } else {
                (1.0 - (dist - half_flat) / (band_h * 0.14)).clamp(0.0, 1.0)
            };
            let beat = 0.5 + 0.5 * ((y / pitch) * 0.85 - frame.moire_phase).sin();
            let alpha = 0.014 + in_band * (0.026 * beat);
            cr.set_source_rgba(sr, sg, sb, alpha);
            cr.move_to(0.0, y);
            cr.line_to(side, y);
            let _ = cr.stroke();
            y += pitch;
        }
    }

    // 4. Prompt clásico macOS `>_` en esquina superior izquierda
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    let stroke_w = 29.0 * s;

    cr.set_line_width(stroke_w);
    cr.set_source_rgba(
        palette.prompt[0],
        palette.prompt[1],
        palette.prompt[2],
        palette.prompt[3],
    );
    cr.move_to(88.0 * s, 112.0 * s);
    cr.line_to(166.0 * s, 173.0 * s);
    cr.line_to(88.0 * s, 234.0 * s);
    let _ = cr.stroke();

    // Cursor `_` parpadeante
    if frame.cursor_alpha > 0.005 {
        let cx = 196.0 * s;
        let cy = 218.0 * s;
        let cw = 92.0 * s;
        let ch = 25.0 * s;
        let cr_rad = (5.0 * s).min(ch * 0.5);

        rounded_rect_path(cr, cx, cy, cw, ch, cr_rad);
        cr.set_source_rgba(
            palette.prompt[0],
            palette.prompt[1],
            palette.prompt[2],
            palette.prompt[3] * frame.cursor_alpha,
        );
        let _ = cr.fill();
    }

    // 5. Filo fino diagonal característico de la Terminal en el borde squircle
    let ra = palette.rim_alpha;
    let rim_main = LinearGradient::new(0.0, 0.0, side, side);
    rim_main.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, 0.74 * ra);
    rim_main.add_color_stop_rgba(0.22, 0.894, 0.925, 1.0, 0.22 * ra);
    rim_main.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.055 * ra);
    rim_main.add_color_stop_rgba(0.78, 0.863, 0.910, 1.0, 0.19 * ra);
    rim_main.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, 0.58 * ra);
    super::squircle_path(cr, side, side, squircle_r);
    let _ = cr.set_source(&rim_main);
    cr.set_line_width((5.5 * s).max(1.2));
    let _ = cr.stroke();

    let rim_soft = LinearGradient::new(side, 0.0, 0.0, side);
    rim_soft.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, 0.15 * ra);
    rim_soft.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.0);
    rim_soft.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, 0.13 * ra);
    super::squircle_path(cr, side, side, squircle_r);
    let _ = cr.set_source(&rim_soft);
    cr.set_line_width((3.0 * s).max(0.8));
    let _ = cr.stroke();

    let _ = cr.restore();
}

/// Distancia radial desde el centro al contorno de una superelipse concéntrica de semiancho `r`
/// y exponente `n = 4.2` a lo largo del ángulo horario `ang` (`0` = 12 en punto).
fn squircle_radial_limit(ang: f64, half_extent: f64) -> f64 {
    const N: f64 = 4.2;
    let (s, c) = ang.sin_cos();
    let denom = (s.abs().powf(N) + c.abs().powf(N)).powf(1.0 / N);
    half_extent / denom.max(1e-6)
}

/// Dibuja el icono vivo minimalista de Reloj a cualquier tamaño `(width × height)` adaptándose en
/// vivo al tema claro/oscuro y estilo de iconos del sistema (`ClockPalette`):
/// - Squircle canónico con 60 marcas perimetrales siguiendo la superelipse `n = 4.2` (índices
///   diagonales largos hacia las esquinas, cardinales medios y 48 marcas cortas de minuto).
/// - Números geométricos `12`, `3`, `6`, `9`.
/// - Manecillas de hora y minuto con cuello estrecho y paleta redondeada.
/// - Segundero naranja de barrido continuo en tiempo real.
pub fn draw_clock_live_icon(
    cr: &Context,
    width: f64,
    height: f64,
    frame: ClockLiveFrame,
    palette: ClockPalette,
) {
    let side = width.min(height).max(1.0);
    let ox = (width - side) * 0.5;
    let oy = (height - side) * 0.5;
    let s = side / 512.0;

    let _ = cr.save();
    cr.translate(ox, oy);

    // 1. Recorte en el squircle canónico n = 4.2 del Dock
    let squircle_r = super::dock_squircle_radius(side, side);
    super::squircle_path(cr, side, side, squircle_r);
    cr.clip();

    // 2. Fondo del squircle (degradado vertical + brillo superior opcional en cristal/teñido)
    let bg = LinearGradient::new(0.0, 0.0, 0.0, side);
    bg.add_color_stop_rgba(
        0.0,
        palette.bg_top[0],
        palette.bg_top[1],
        palette.bg_top[2],
        palette.bg_top[3],
    );
    bg.add_color_stop_rgba(
        1.0,
        palette.bg_bot[0],
        palette.bg_bot[1],
        palette.bg_bot[2],
        palette.bg_bot[3],
    );
    let _ = cr.set_source(&bg);
    cr.rectangle(0.0, 0.0, side, side);
    let _ = cr.fill();

    if let Some(top_a) = palette.sheen_top {
        let sheen = LinearGradient::new(0.0, 0.0, 0.0, side);
        sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, top_a);
        sheen.add_color_stop_rgba(0.5, 1.0, 1.0, 1.0, 0.04);
        sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.0);
        let _ = cr.set_source(&sheen);
        cr.rectangle(0.0, 0.0, side, side);
        let _ = cr.fill();
    }

    // Trabajar en el espacio vectorial 512×512 idéntico a `data/icons/clock-logo.svg`.
    let _ = cr.save();
    cr.scale(s, s);
    let cx = 256.0;
    let cy = 256.0;
    cr.set_line_cap(LineCap::Round);

    // 3. 60 marcas perimetrales siguiendo la superelipse interior
    for i in 0..60 {
        let ang = f64::from(i) * TAU / 60.0;
        let (sn, cs) = ang.sin_cos();
        let r_out = squircle_radial_limit(ang, 228.0);
        let (r_in, sw, col) = if i % 15 == 0 {
            (r_out - 46.0, 9.0, palette.hour_tick)
        } else if i % 5 == 0 {
            (r_out - 74.0, 9.0, palette.hour_tick)
        } else {
            (r_out - 30.0, 7.0, palette.minute_tick)
        };
        cr.set_source_rgba(col[0], col[1], col[2], col[3]);
        cr.set_line_width(sw);
        cr.move_to(cx + sn * r_in, cy - cs * r_in);
        cr.line_to(cx + sn * r_out, cy - cs * r_out);
        let _ = cr.stroke();
    }

    // 4. Números cardinales 12, 3, 6, 9 centrados ópticamente
    cr.select_font_face("Sans", FontSlant::Normal, FontWeight::Bold);
    cr.set_font_size(68.0);
    cr.set_source_rgba(
        palette.hour_tick[0],
        palette.hour_tick[1],
        palette.hour_tick[2],
        palette.hour_tick[3],
    );
    for (txt, tx, ty) in [
        ("12", 256.0, 132.0),
        ("3", 394.0, 256.0),
        ("6", 256.0, 384.0),
        ("9", 118.0, 256.0),
    ] {
        if let Ok(ext) = cr.text_extents(txt) {
            let x = tx - ext.width() * 0.5 - ext.x_bearing();
            let y = ty - ext.height() * 0.5 - ext.y_bearing();
            cr.move_to(x, y);
            let _ = cr.show_text(txt);
        }
    }

    // 5. Manecillas de horas y minutos (cuello fino + paleta redondeada)
    let draw_baton = |cr: &Context, ang: f64, r_tip: f64| {
        let (sn, cs) = ang.sin_cos();
        cr.set_line_width(11.0);
        cr.move_to(cx, cy);
        cr.line_to(cx + sn * 34.0, cy - cs * 34.0);
        let _ = cr.stroke();

        cr.set_line_width(23.0);
        cr.move_to(cx + sn * 34.0, cy - cs * 34.0);
        cr.line_to(cx + sn * r_tip, cy - cs * r_tip);
        let _ = cr.stroke();
    };
    cr.set_source_rgba(
        palette.hands[0],
        palette.hands[1],
        palette.hands[2],
        palette.hands[3],
    );
    draw_baton(cr, frame.hour_angle, 114.0);
    draw_baton(cr, frame.minute_angle, 166.0);

    // Eje central
    cr.arc(cx, cy, 15.0, 0.0, TAU);
    let _ = cr.fill();

    // 6. Segundero naranja de barrido continuo
    let (ss, sc) = frame.second_angle.sin_cos();
    cr.set_source_rgba(
        palette.second_hand[0],
        palette.second_hand[1],
        palette.second_hand[2],
        palette.second_hand[3],
    );
    cr.set_line_width(12.0);
    cr.move_to(cx + ss * -38.0, cy - sc * -38.0);
    cr.line_to(cx + ss * 216.0, cy - sc * 216.0);
    let _ = cr.stroke();

    let _ = cr.restore();

    // 7. Filo sutil siguiendo el contorno squircle
    super::squircle_path(cr, side, side, squircle_r);
    cr.set_source_rgba(
        palette.border[0],
        palette.border[1],
        palette.border[2],
        palette.border[3],
    );
    cr.set_line_width((4.0 * s).max(1.0));
    let _ = cr.stroke();

    let _ = cr.restore();
}

fn rounded_rect_path(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let half_pi = std::f64::consts::FRAC_PI_2;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -half_pi, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, half_pi);
    cr.arc(x + r, y + h - r, r, half_pi, std::f64::consts::PI);
    cr.arc(x + r, y + r, r, std::f64::consts::PI, 3.0 * half_pi);
    cr.close_path();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_app(name: &str, icon: &str, command: &str, matchers: &[&str]) -> DockAppConfig {
        DockAppConfig {
            name: name.to_string(),
            icon: icon.to_string(),
            command: command.to_string(),
            matchers: matchers.iter().map(|s| s.to_string()).collect(),
            icon_appearance: Default::default(),
        }
    }

    #[test]
    fn detects_malus_terminal_as_live_icon() {
        let term = sample_app(
            "Terminal",
            "dev.malus.Terminal",
            "malus-de-terminal",
            &["dev.malus.Terminal", "malus-de-terminal"],
        );
        assert_eq!(
            detect_live_icon(&term, "dev.malus.Terminal"),
            Some(LiveIconKind::Terminal)
        );

        let clock = sample_app(
            "Reloj",
            "dev.malus.Clock",
            "malus-de-clock",
            &["dev.malus.Clock", "malus-de-clock"],
        );
        assert_eq!(
            detect_live_icon(&clock, "dev.malus.Clock"),
            Some(LiveIconKind::Clock)
        );
        assert_eq!(
            detect_live_icon(
                &clock,
                "/usr/share/icons/hicolor/scalable/apps/dev.malus.Clock.svg"
            ),
            Some(LiveIconKind::Clock)
        );
        assert!(LiveIconKind::Clock.always_active());
        assert!(!LiveIconKind::Terminal.always_active());

        let branches = sample_app(
            "Branches",
            "dev.malus.Branches",
            "malus-de-branches",
            &["dev.malus.Branches"],
        );
        assert_eq!(detect_live_icon(&branches, "dev.malus.Branches"), None);
    }

    #[test]
    fn clock_live_frame_computes_stepped_bounce_angles() {
        // En `subsec = 0.0`, el segundero aún parte de la marca anterior (`59 -> 0`) sin salto.
        let noon_start = ClockLiveFrame::from_hms(12, 0, 0, 0);
        assert!(noon_start.hour_angle.abs() < 1e-9);
        assert!(noon_start.minute_angle.abs() < 1e-9);
        assert!((noon_start.second_angle - (59.0 / 60.0) * TAU).abs() < 1e-9);

        // En el pico de rebote (`72 ms`), sobrepasa la marca de las 12.
        let noon_peak = ClockLiveFrame::from_hms(12, 0, 0, 72_000);
        assert!(noon_peak.second_angle > 0.0 && noon_peak.second_angle < (0.5 / 60.0) * TAU);
        assert!(stepped_second_progress(CLOCK_TICK_PEAK_SECS) > 1.2);

        // En el contrarrebote (`144 ms`), retrocede ligeramente por debajo de `1.0`.
        assert!(stepped_second_progress(CLOCK_TICK_PEAK_SECS * 2.0) < 0.98);

        // Pasado el tiempo de asentamiento (`500 ms`), el segundero descansa exacto en la marca 30.
        let mid = ClockLiveFrame::from_hms(3, 15, 30, 500_000);
        let expected_sec = (30.0 / 60.0) * TAU;
        let expected_min = ((15.0 + 30.5 / 60.0) / 60.0) * TAU;
        let expected_hr = ((3.0 + (15.0 + 30.5 / 60.0) / 60.0) / 12.0) * TAU;
        assert!((mid.second_angle - expected_sec).abs() < 1e-9);
        assert!((mid.minute_angle - expected_min).abs() < 1e-9);
        assert!((mid.hour_angle - expected_hr).abs() < 1e-9);
    }

    #[test]
    fn clock_palette_adapts_to_light_dark_and_tinted_styles() {
        let light = ClockPalette::resolve(false, 0, (0.04, 0.52, 1.0), false, 1.0);
        let dark = ClockPalette::resolve(true, 0, (0.04, 0.52, 1.0), false, 1.0);
        let forced_dark = ClockPalette::resolve(false, 1, (0.04, 0.52, 1.0), false, 1.0);
        let tinted_blue = ClockPalette::resolve(false, 3, (0.04, 0.52, 1.0), false, 1.0);
        let clear = ClockPalette::resolve(true, 2, (0.04, 0.52, 1.0), false, 1.0);

        assert!(light.bg_top[0] > 0.95 && light.hands[0] < 0.1);
        assert!(dark.bg_top[0] < 0.2 && dark.hands[0] > 0.9);
        assert_eq!(dark, forced_dark);
        assert!(tinted_blue.bg_top[2] > 0.9 && tinted_blue.hands[0] > 0.9);
        assert!(clear.bg_top[3] < 0.95);
    }

    #[test]
    fn terminal_sweep_enters_top_exits_bottom_pauses_and_loops() {
        let start = TerminalLiveFrame::at(0.0);
        let mid = TerminalLiveFrame::at(SWEEP_ACTIVE_SECS * 0.5);
        let end_active = TerminalLiveFrame::at(SWEEP_ACTIVE_SECS - 0.02);
        let pause = TerminalLiveFrame::at(SWEEP_ACTIVE_SECS + 0.25);
        let restarted = TerminalLiveFrame::at(SWEEP_CYCLE_SECS + 0.01);

        assert!(start.band_center_y.unwrap() < 0.0);
        assert!((mid.band_center_y.unwrap() - 0.5).abs() < 0.02);
        assert!(end_active.band_center_y.unwrap() > 1.0);
        assert!(pause.band_center_y.is_none());
        assert!(restarted.band_center_y.unwrap() < 0.0);
    }

    #[test]
    fn terminal_cursor_blinks_on_and_off() {
        let on = TerminalLiveFrame::at(0.10);
        let off = TerminalLiveFrame::at(CURSOR_BLINK_PERIOD_SECS * 0.75);
        let back_on = TerminalLiveFrame::at(CURSOR_BLINK_PERIOD_SECS + 0.10);

        assert!((on.cursor_alpha - 1.0).abs() < 1e-6);
        assert!(off.cursor_alpha < 1e-6);
        assert!((back_on.cursor_alpha - 1.0).abs() < 1e-6);
    }

    #[test]
    fn running_matcher_is_case_insensitive() {
        let matchers = vec!["dev.malus.Terminal".to_string()];
        assert!(matches_running_apps(
            &matchers,
            &["dev.malus.terminal".to_string()]
        ));
        assert!(!matches_running_apps(
            &matchers,
            &["dev.malus.Branches".to_string()]
        ));
    }
}

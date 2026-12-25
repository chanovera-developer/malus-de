//! Motor extensible de iconos vivos (Live Icons / Widgets) para el Dock de Malus DE.
//!
//! Cada icono vivo se superpone sobre su `Overlay` en el Dock mediante un `DrawingArea`
//! escalable con la lupa (magnificación) y con coste cero en reposo: cuando la aplicación
//! no está en ejecución, el Dock está oculto o las animaciones del sistema están desactivadas,
//! se muestra el icono SVG estático y no queda ningún temporizador activo.

use gtk4::cairo::{Context, LineCap, LineJoin, LinearGradient};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{DrawingArea, Image, Overlay};
use malus_de_common::config::DockAppConfig;
use std::cell::RefCell;
use std::f64::consts::TAU;
use std::time::{Duration, Instant};

/// Clase CSS compartida por todos los lienzos de iconos vivos del Dock para que la lupa,
/// la alineación por posición (Bottom/Left/Right) y el repintado los reconozcan automáticamente.
pub const LIVE_ICON_CSS_CLASS: &str = "dock-live-icon-overlay";

/// Cadencia del reloj compartido de iconos vivos (~30 FPS: fluido y muy ligero).
const TICK_INTERVAL_MS: u64 = 33;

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
    matchers: Vec<String>,
    area: glib::WeakRef<DrawingArea>,
    static_icon: glib::WeakRef<Image>,
    is_running: bool,
}

#[derive(Default)]
struct LiveIconStore {
    slots: Vec<LiveIconSlot>,
    timer_active: bool,
    started_at: Option<Instant>,
}

thread_local! {
    static STORE: RefCell<LiveIconStore> = RefCell::new(LiveIconStore::default());
}

/// Detecta si un lanzador del Dock tiene un icono vivo asociado.
pub fn detect_live_icon(app_cfg: &DockAppConfig, resolved_icon_name: &str) -> Option<LiveIconKind> {
    let is_terminal = resolved_icon_name.eq_ignore_ascii_case("dev.malus.Terminal")
        || app_cfg.command.contains("malus-de-terminal")
        || app_cfg.matchers.iter().any(|m| {
            m.eq_ignore_ascii_case("dev.malus.terminal")
                || m.eq_ignore_ascii_case("malus-de-terminal")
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

    let active_now = is_running && animations_enabled();
    area.set_visible(active_now);
    static_icon.set_opacity(if active_now { 0.0 } else { 1.0 });

    area.set_draw_func(move |_, cr, width, height| {
        if width <= 0 || height <= 0 {
            return;
        }
        let t = elapsed_secs();
        match kind {
            LiveIconKind::Terminal => {
                let frame = TerminalLiveFrame::at(t);
                draw_terminal_live_icon(cr, width as f64, height as f64, frame);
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
    STORE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.slots.retain(|slot| slot.area.upgrade().is_some());
        st.slots.push(LiveIconSlot {
            matchers,
            area: area_weak,
            static_icon: static_weak,
            is_running,
        });
    });

    ensure_animation_timer_state();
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
            let show_live = running && anim_ok;
            if let Some(area) = slot.area.upgrade() {
                if area.is_visible() != show_live {
                    area.set_visible(show_live);
                }
                if show_live {
                    area.queue_draw();
                }
            }
            if let Some(img) = slot.static_icon.upgrade() {
                let target_op = if show_live { 0.0 } else { 1.0 };
                if (img.opacity() - target_op).abs() > 0.01 {
                    img.set_opacity(target_op);
                }
            }
        }
    });

    ensure_animation_timer_state();
}

/// Arranca o detiene el temporizador compartido: solo corre mientras haya al menos un icono vivo
/// activo (`is_running && animations_enabled()`). Si no, no consume CPU ni despierta el bucle.
fn ensure_animation_timer_state() {
    let should_run = animations_enabled()
        && STORE.with(|cell| {
            let mut st = cell.borrow_mut();
            st.slots.retain(|slot| slot.area.upgrade().is_some());
            st.slots.iter().any(|slot| slot.is_running)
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
        let keep_running = STORE.with(|cell| {
            let mut st = cell.borrow_mut();
            st.slots.retain(|slot| slot.area.upgrade().is_some());

            let mut any_active = false;
            for slot in &st.slots {
                let show_live = slot.is_running && anim_ok;
                if let Some(area) = slot.area.upgrade() {
                    if area.is_visible() != show_live {
                        area.set_visible(show_live);
                    }
                    if show_live {
                        any_active = true;
                        // Solo repintar si el Dock está visible/mapeado (pausa gratis en auto-hide)
                        if area.is_mapped() {
                            area.queue_draw();
                        }
                    }
                }
                if let Some(img) = slot.static_icon.upgrade() {
                    let target_op = if show_live { 0.0 } else { 1.0 };
                    if (img.opacity() - target_op).abs() > 0.01 {
                        img.set_opacity(target_op);
                    }
                }
            }

            if !any_active {
                st.timer_active = false;
                st.started_at = None;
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
/// - Squircle oficial `n = 4.2` con pantalla grafito oscura y brillo cenital muy sutil.
/// - Franja gruesa uniforme de flickering / efecto muaré, bien marcada y apenas más clara
///   que el resto de la pantalla, desplazándose suavemente de arriba a abajo.
/// - Prompt blanco puro `>_` con parpadeo real del cursor `_`.
pub fn draw_terminal_live_icon(cr: &Context, width: f64, height: f64, frame: TerminalLiveFrame) {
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

    // 2. Fondo totalmente negro (idéntico a data/icons/terminal-logo.svg)
    cr.set_source_rgb(0.0, 0.0, 0.0);
    cr.rectangle(0.0, 0.0, side, side);
    let _ = cr.fill();

    // 3. Efecto muaré / flickering: franja alta, uniforme y apenas un punto más clara que el negro
    if let Some(center_norm) = frame.band_center_y {
        let band_h = side * FLICKER_BAND_HEIGHT_NORM;
        let cy = center_norm * side;
        let y0 = cy - band_h * 0.5;
        let y1 = cy + band_h * 0.5;

        // Meseta completamente uniforme, bien marcada pero muy sutil sobre negro puro (#000000 -> ~#121418).
        let plateau_alpha = (0.072 + 0.007 * frame.flicker_shimmer).clamp(0.058, 0.088);
        let band = LinearGradient::new(0.0, y0, 0.0, y1);
        band.add_color_stop_rgba(0.00, 0.88, 0.92, 0.98, 0.0);
        band.add_color_stop_rgba(0.09, 0.88, 0.92, 0.98, plateau_alpha);
        band.add_color_stop_rgba(0.91, 0.88, 0.92, 0.98, plateau_alpha);
        band.add_color_stop_rgba(1.00, 0.88, 0.92, 0.98, 0.0);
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
            cr.set_source_rgba(0.88, 0.93, 1.0, alpha);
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
    cr.set_source_rgba(0.973, 0.980, 0.988, 1.0);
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
        cr.set_source_rgba(0.973, 0.980, 0.988, frame.cursor_alpha);
        let _ = cr.fill();
    }

    // 5. Filo fino diagonal característico de la Terminal en el borde squircle
    let rim_main = LinearGradient::new(0.0, 0.0, side, side);
    rim_main.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, 0.74);
    rim_main.add_color_stop_rgba(0.22, 0.894, 0.925, 1.0, 0.22);
    rim_main.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.055);
    rim_main.add_color_stop_rgba(0.78, 0.863, 0.910, 1.0, 0.19);
    rim_main.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, 0.58);
    super::squircle_path(cr, side, side, squircle_r);
    let _ = cr.set_source(&rim_main);
    cr.set_line_width((5.5 * s).max(1.2));
    let _ = cr.stroke();

    let rim_soft = LinearGradient::new(side, 0.0, 0.0, side);
    rim_soft.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, 0.15);
    rim_soft.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.0);
    rim_soft.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, 0.13);
    super::squircle_path(cr, side, side, squircle_r);
    let _ = cr.set_source(&rim_soft);
    cr.set_line_width((3.0 * s).max(0.8));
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

        let branches = sample_app(
            "Branches",
            "dev.malus.Branches",
            "malus-de-branches",
            &["dev.malus.Branches"],
        );
        assert_eq!(detect_live_icon(&branches, "dev.malus.Branches"), None);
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
